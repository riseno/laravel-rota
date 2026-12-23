//! Many servers changing one rota at once: every change takes the rota's lock, so its versions are
//! unique and gap-free whichever server makes them, no swap is lost, and the last to commit wins
//! the days it shares.

mod common;

use common::{cluster, household};
use laravel::time::ToSpan;
use laravel::time::civil::{Date, date};
use laravel_rota::prelude::*;
use laravel_rota::{Change, HistoryEntry};

/// The day every swap also gives away, to A or B by turns.
const SHARED: Date = date(2027, 2, 14);

/// The `i`th day after Tuesday 5 January 2027.
fn day(i: usize) -> Date {
    let days = i64::try_from(i).expect("a few days");
    date(2027, 1, 5).checked_add(days.days()).expect("a day")
}

#[tokio::test]
async fn straight_changes_from_three_servers_each_take_the_next_version() {
    let cluster = cluster(3).await;
    let (rota, a, b, c) = cluster
        .on(0, async || {
            let (a, b, c) = (
                household("A").await,
                household("B").await,
                household("C").await,
            );
            let rota = Rota::create()
                .pattern(Pattern::week_on_week_off(&a, &b).starting(date(2027, 1, 4)))
                .await?;
            Ok((rota, a, b, c))
        })
        .await
        .unwrap();

    // 24 swaps, each of a day of its own to C, a new member, and of the shared day, and 6 new
    // patterns from one day, all at once...
    let results = cluster
        .race(30, |i| {
            let (rota, a, b, c) = (rota.clone(), a.clone(), b.clone(), c.clone());
            Box::pin(async move {
                let change = if i % 5 == 0 {
                    rota.change(&a)
                        .pattern(Pattern::cycle([&b, &a]).starting(date(2027, 2, 1)))
                } else {
                    let shared = if i % 2 == 0 { &a } else { &b };
                    rota.change(&b)
                        .swap(day(i), day(i), &c)
                        .swap(SHARED, SHARED, shared)
                };
                change.await
            })
        })
        .await;
    let changes: Vec<Proposal> = results
        .into_iter()
        .map(|result| result.expect("made"))
        .collect();

    cluster
        .on(1, async || {
            let rota = Rota::find_in_organization(rota.id)
                .await?
                .expect("the rota");
            assert_eq!(rota.version, 31, "the first and 30 changes");
            let history = HistoryEntry::query()
                .filter(
                    HistoryEntry::organization_id.eq(rota.organization_id)
                        & HistoryEntry::rota_id.eq(rota.id),
                )
                .order_by(HistoryEntry::version)
                .get()
                .await?;
            let versions: Vec<i64> = history.iter().map(|entry| entry.version).collect();
            assert_eq!(versions, (1..=31).collect::<Vec<_>>(), "each version once");

            for i in (0..30).filter(|i| i % 5 != 0) {
                assert!(
                    rota.on(day(i)).await?.is_some_and(|member| member.is(&c)),
                    "day {i}"
                );
            }
            // The swap that committed last has the shared day...
            let last = history
                .iter()
                .rev()
                .find_map(|entry| {
                    let change = changes
                        .iter()
                        .find(|change| Some(change.id) == entry.proposal_id)?;
                    match &change.change {
                        Change::Swap { swaps } => Some(swaps[1].member.clone()),
                        _ => None,
                    }
                })
                .expect("a swap");
            assert_eq!(rota.on(SHARED).await?, Some(last));
            // ...each pattern replaced the one before it, and each member joined once.
            assert!(
                rota.on(date(2027, 2, 8))
                    .await?
                    .is_some_and(|member| member.is(&a))
            );
            assert_eq!(
                rota.members().await?,
                [Member::of(&a), Member::of(&b), Member::of(&c)]
            );
            Ok(())
        })
        .await
        .unwrap();
}

#[tokio::test]
async fn rotas_made_on_three_servers_at_once_are_each_whole() {
    let cluster = cluster(3).await;
    let (a, b) = cluster
        .on(0, async || Ok((household("A").await, household("B").await)))
        .await
        .unwrap();

    let results = cluster
        .race(12, |i| {
            let (a, b) = (a.clone(), b.clone());
            Box::pin(async move {
                Rota::create()
                    .name(format!("Rota {i}"))
                    .by(&a)
                    .members([&a, &b])
                    .pattern(Pattern::week_on_week_off(&b, &a).starting(date(2027, 1, 4)))
                    .await
            })
        })
        .await;
    let rotas: Vec<Rota> = results
        .into_iter()
        .map(|result| result.expect("made"))
        .collect();

    cluster
        .on(2, async || {
            for (i, rota) in rotas.iter().enumerate() {
                let found = Rota::find_in_organization(rota.id)
                    .await?
                    .expect("the rota");
                assert_eq!(found.name, Some(format!("Rota {i}")));
                assert_eq!(found.version, 1);
                assert_eq!(found.members().await?, [Member::of(&a), Member::of(&b)]);
                assert!(
                    found
                        .on(date(2027, 1, 4))
                        .await?
                        .is_some_and(|member| member.is(&b))
                );
            }
            Ok(())
        })
        .await
        .unwrap();
}
