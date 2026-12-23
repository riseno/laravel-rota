//! A rota's name, meta and deletion, each with its version, and its history: one line per thing
//! that happened, read in order or a page at a time.

mod common;

use common::{cluster, error, household, user};
use laravel::event;
use laravel::time::civil::date;
use laravel_rota::events::{RotaDeleted, RotaUpdated};
use laravel_rota::prelude::*;
use laravel_rota::{Action, Rota};
use serde_json::json;

#[tokio::test]
async fn a_new_name_or_meta_takes_the_next_version_and_a_line_of_history() {
    let cluster = cluster(1).await;
    cluster
        .on(0, async || {
            let events = event::fake();
            let (park_road, jordans) = (household("Park Road").await, household("Jordan's").await);
            let lead = user("Lead").await;
            let mut rota = Rota::create()
                .name("Maya")
                .meta(json!({ "kids": [7] }))
                .by(&park_road)
                .members([&park_road, &jordans])
                .members([&lead])
                .await?;

            rota.rename(&jordans, "Maya and Leo").await?;
            assert_eq!(rota.name.as_deref(), Some("Maya and Leo"));
            assert_eq!(rota.version, 2);
            events.assert_dispatched_where::<RotaUpdated>(|updated| {
                updated.rota_id == rota.id
                    && updated.version == 2
                    && updated.organization_id == rota.organization_id
            });

            // A member of another kind, such as a lead with no days...
            rota.update_meta(&lead, json!({ "kids": [7, 8] })).await?;
            assert_eq!(rota.meta, json!({ "kids": [7, 8] }), "replaced");
            assert_eq!(rota.version, 3);
            assert_eq!(
                Rota::find_in_organization(rota.id).await?,
                Some(rota.clone())
            );

            let lines = rota.history().get().await?;
            let read: Vec<_> = lines
                .iter()
                .map(|line| (line.action, line.by(), line.version, line.proposal_id))
                .collect();
            assert_eq!(
                read,
                [
                    (Action::Created, Some(Member::of(&park_road)), 1, None),
                    (Action::Updated, Some(Member::of(&jordans)), 2, None),
                    (Action::Updated, Some(Member::of(&lead)), 3, None),
                ]
            );
            Ok(())
        })
        .await
        .unwrap();
}

#[tokio::test]
async fn a_deleted_rota_takes_its_members_patterns_swaps_and_history_with_it() {
    let cluster = cluster(1).await;
    cluster
        .on(0, async || {
            let events = event::fake();
            let (a, b) = (household("A").await, household("B").await);
            let rota = Rota::create()
                .pattern(Pattern::week_on_week_off(&a, &b).starting(date(2027, 1, 4)))
                .await?;
            rota.change(&a)
                .swap(date(2027, 1, 16), date(2027, 1, 17), &a)
                .await?;
            let other = Rota::create().members([&a]).await?;
            let mut stale = rota.clone();

            rota.clone().delete(&a).await?;

            events.assert_dispatched_where::<RotaDeleted>(|deleted| {
                deleted.rota_id == rota.id && deleted.organization_id == rota.organization_id
            });
            assert_eq!(Rota::find_in_organization(rota.id).await?, None);
            assert!(rota.members().await?.is_empty());
            assert!(rota.patterns().await?.is_empty());
            assert!(rota.swaps().await?.is_empty());
            assert!(rota.history().get().await?.is_empty());
            assert_eq!(rota.on(date(2027, 1, 4)).await?, None);
            assert_eq!(other.history().get().await?.len(), 1, "another rota's stay");

            assert_eq!(
                error(rota.delete(&a).await),
                Error::RotaNotFound { rota: stale.id }
            );
            assert_eq!(
                error(stale.rename(&a, "Gone").await),
                Error::RotaNotFound { rota: stale.id }
            );
            Ok(())
        })
        .await
        .unwrap();
}

#[tokio::test]
async fn history_reads_in_the_order_it_happened_and_a_page_at_a_time() {
    let cluster = cluster(1).await;
    cluster
        .on(0, async || {
            let (park_road, jordans) = (household("Park Road").await, household("Jordan's").await);
            let mut rota = Rota::create()
                .by(&park_road)
                .pattern(Pattern::week_on_week_off(&park_road, &jordans).starting(date(2027, 1, 4)))
                .await?;
            let swap = rota
                .change(&park_road)
                .swap(date(2027, 1, 16), date(2027, 1, 17), &jordans)
                .await?;
            let pattern = rota
                .change(&jordans)
                .pattern(Pattern::two_two_three(&jordans, &park_road).starting(date(2027, 2, 1)))
                .await?;
            rota.rename(&park_road, "Maya and Leo").await?;
            Rota::create().by(&jordans).await?;

            let lines = rota.history().get().await?;
            let read: Vec<_> = lines
                .iter()
                .map(|line| (line.action, line.version, line.proposal_id))
                .collect();
            assert_eq!(
                read,
                [
                    (Action::Created, 1, None),
                    (Action::Changed, 2, Some(swap.id)),
                    (Action::Changed, 3, Some(pattern.id)),
                    (Action::Updated, 4, None),
                ]
            );
            assert_eq!(lines[2].by(), Some(Member::of(&jordans)));
            assert_eq!(
                serde_json::to_value(&lines[1])?,
                json!({
                    "rota_id": rota.id,
                    "proposal_id": swap.id,
                    "action": "changed",
                    "by_type": "household",
                    "by_id": park_road.id.to_string(),
                    "version": 2,
                    "created_at": lines[1].created_at,
                })
            );

            let versions = |lines: &[laravel_rota::HistoryEntry]| -> Vec<i64> {
                lines.iter().map(|line| line.version).collect()
            };
            assert_eq!(
                versions(&rota.history().latest().get().await?),
                [4, 3, 2, 1]
            );
            assert_eq!(
                versions(&rota.history().latest().limit(2).get().await?),
                [4, 3]
            );
            assert_eq!(
                versions(&rota.history().latest().oldest().limit(1).get().await?),
                [1]
            );

            let page = rota.history().paginate(3).await?;
            assert_eq!(versions(page.items()), [1, 2, 3]);
            assert_eq!((page.total(), page.last_page()), (4, 2));
            let newest = rota.history().latest().paginate(3).await?;
            assert_eq!(versions(newest.items()), [4, 3, 2]);
            Ok(())
        })
        .await
        .unwrap();
}
