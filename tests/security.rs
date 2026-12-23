//! The security review's attacks, each as a test: someone outside a rota, or with days and no
//! say in it, trying to change or answer for it, and input that names members or days it
//! shouldn't.

mod common;

use std::time::{Duration, Instant};

use common::{Household, cluster, error, household, instant};
use laravel::time::civil::{Weekday, date, time};
use laravel_rota::prelude::*;
use serde_json::json;

/// Park Road and Jordan's, every other weekend in London from Monday 4 January 2027: Jordan's has
/// the weekends of 8 and 22 January, from Friday 17:00 to Monday 08:30.
async fn custody() -> laravel::Result<(Rota, Household, Household)> {
    let (park_road, jordans) = (household("Park Road").await, household("Jordan's").await);
    let rota = Rota::create()
        .time_zone("Europe/London")
        .members([&park_road, &jordans])
        .pattern(
            Pattern::every_other_weekend(&park_road, &jordans)
                .starting(date(2027, 1, 4))
                .handover_at(time(17, 0, 0, 0))
                .handover_on(Weekday::Monday, time(8, 30, 0, 0)),
        )
        .await?;
    Ok((rota, park_road, jordans))
}

/// Nana is given one weekend. Were that to make her a member, she could say yes to Park Road
/// taking Jordan's next weekend, which Jordan's never agreed to.
#[tokio::test]
async fn a_swap_gives_its_member_days_and_no_say() {
    let cluster = cluster(1).await;
    cluster
        .on(0, async || {
            let (rota, park_road, jordans) = custody().await?;
            let nana = household("Nana's").await;
            rota.propose(&park_road)
                .swap(date(2027, 1, 16), date(2027, 1, 17), &nana)
                .await?
                .accept(&jordans)
                .await?;
            assert!(
                rota.on(date(2027, 1, 16))
                    .await?
                    .is_some_and(|member| member.is(&nana))
            );

            let grab = rota
                .propose(&park_road)
                .swap(date(2027, 1, 22), date(2027, 1, 24), &park_road)
                .await?;
            let outsider = Error::NotAMember {
                rota: rota.id,
                member: format!("household {}", nana.id),
            };
            assert_eq!(error(grab.accept(&nana).await), outsider);
            assert_eq!(error(grab.decline(&nana).await), outsider);
            assert_eq!(
                error(
                    rota.propose(&nana)
                        .swap(date(2027, 1, 30), date(2027, 1, 31), &nana)
                        .await
                ),
                outsider
            );
            assert!(rota.proposals().find_or_fail(grab.id).await?.is_open());
            assert!(!rota.has_member(&nana).await?);
            assert!(nana.rotas().get().await?.is_empty());
            assert_eq!(
                rota.members().await?,
                [Member::of(&park_road), Member::of(&jordans)]
            );
            Ok(())
        })
        .await
        .unwrap();
}

/// A rota found by its ID, as a job or an admin screen finds one, in the hands of someone who
/// isn't in it.
#[tokio::test]
async fn only_a_member_changes_renames_or_deletes_a_rota() {
    let cluster = cluster(1).await;
    cluster
        .on(0, async || {
            let (rota, park_road, _) = custody().await?;
            let next_door = household("Next door").await;
            let mut found = Rota::find_in_organization(rota.id)
                .await?
                .expect("the rota");
            let outsider = Error::NotAMember {
                rota: rota.id,
                member: format!("household {}", next_door.id),
            };

            assert_eq!(
                error(
                    found
                        .change(&next_door)
                        .swap(date(2027, 1, 16), date(2027, 1, 17), &next_door)
                        .await
                ),
                outsider
            );
            assert_eq!(
                error(
                    found
                        .change(&next_door)
                        .pattern(Pattern::cycle([&next_door]).starting(date(2027, 2, 1)))
                        .await
                ),
                outsider
            );
            assert_eq!(error(found.rename(&next_door, "Ours").await), outsider);
            assert_eq!(
                error(found.update_meta(&next_door, json!({ "kids": [] })).await),
                outsider
            );
            assert_eq!(error(found.clone().delete(&next_door).await), outsider);

            let found = Rota::find_in_organization(rota.id)
                .await?
                .expect("still there");
            assert_eq!((found.version, found.name.as_deref()), (1, None));
            assert!(
                found
                    .on(date(2027, 1, 16))
                    .await?
                    .is_some_and(|member| member.is(&park_road))
            );
            found.delete(&park_road).await?;
            assert!(Rota::find_in_organization(rota.id).await?.is_none());
            Ok(())
        })
        .await
        .unwrap();
}

/// A phone sends a pattern of the two homes' days, with a third member in its list who has none:
/// the homes agree to the days they see, and the third member mustn't come with them.
#[tokio::test]
async fn a_pattern_read_from_json_names_only_the_members_it_gives_days_to() {
    let cluster = cluster(1).await;
    cluster
        .on(0, async || {
            let (rota, park_road, jordans) = custody().await?;
            let mallory = household("Mallory").await;
            let pattern: Pattern = serde_json::from_value(json!({
                "starts_on": "2027-02-01",
                "anchor_on": "2027-02-01",
                "members": [Member::of(&mallory), Member::of(&park_road), Member::of(&jordans), Member::of(&park_road)],
                "days": [1, 1, 1, 1, 1, 1, 1, 2, 2, 2, 2, 2, 2, 3],
                "handover_at": "17:00:00",
            }))?;
            assert_eq!(
                pattern.members(),
                [Member::of(&park_road), Member::of(&jordans)]
            );

            rota.propose(&park_road)
                .pattern(pattern)
                .await?
                .accept(&jordans)
                .await?;
            assert!(!rota.has_member(&mallory).await?);
            assert_eq!(
                rota.members().await?,
                [Member::of(&park_road), Member::of(&jordans)]
            );
            assert!(
                rota.on(date(2027, 2, 14))
                    .await?
                    .is_some_and(|member| member.is(&park_road))
            );
            Ok(())
        })
        .await
        .unwrap();
}

/// A swap of every day to the calendar's end, made straight away or accepted unread, mustn't make
/// every read of the rota walk the years a day at a time.
#[tokio::test]
async fn a_swap_to_the_end_of_the_calendar_is_read_as_quickly_as_a_short_one() {
    let cluster = cluster(1).await;
    cluster
        .on(0, async || {
            let (rota, park_road, jordans) = custody().await?;
            rota.change(&park_road)
                .swap(date(2027, 1, 5), date(9999, 12, 30), &jordans)
                .await?;

            let started = Instant::now();
            let now = rota.at(instant(common::NOW)).await?.expect("someone");
            let week = rota
                .between(instant(common::NOW), instant("2027-01-11T09:00:00Z"))
                .await?;
            let took = started.elapsed();

            assert!(now.member.is(&park_road));
            assert_eq!(now.ends_at, Some(instant("2027-01-05T17:00:00Z")));
            assert_eq!(week.len(), 2);
            assert!(week[1].member.is(&jordans));
            assert!(took < Duration::from_secs(1), "{took:?}");
            Ok(())
        })
        .await
        .unwrap();
}
