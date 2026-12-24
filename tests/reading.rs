//! Reading rotas: a member's rotas and the one a route asks for, what a phone works from, and who
//! has it over months and across clock changes.

mod common;

use common::{cluster, driver, error, household, instant};
use laravel::time::civil::{Weekday, date, time};
use laravel::time::{ToSpan, Unit};
use laravel_rota::prelude::*;
use laravel_rota::{Rota, Swap};
use serde_json::json;

#[tokio::test]
async fn a_member_reads_its_rotas_and_a_route_finds_one_for_members_alone() {
    let cluster = cluster(1).await;
    cluster
        .on(0, async || {
            let (park_road, jordans, nana) = (
                household("Park Road").await,
                household("Jordan's").await,
                household("Nana's").await,
            );
            let alex = driver("alex@example.com").await;
            let custody = Rota::create()
                .name("Maya and Leo")
                .members([&park_road, &jordans])
                .await?;
            let car = Rota::create()
                .name("The car")
                .pattern(
                    Pattern::cycle([Member::of(&park_road), Member::of(&alex)])
                        .starting(date(2027, 1, 4)),
                )
                .await?;

            // Oldest first, by their time-ordered IDs...
            let mut both = vec![custody.clone(), car.clone()];
            both.sort_by_key(|rota| rota.id);
            assert_eq!(park_road.rotas().get().await?, both);
            assert_eq!(park_road.rotas().limit(1).get().await?, both[..1]);
            assert_eq!(park_road.rotas().first().await?.as_ref(), both.first());
            assert_eq!(nana.rotas().first().await?, None);
            assert_eq!(jordans.rotas().get().await?, std::slice::from_ref(&custody));
            assert_eq!(
                alex.rotas().get().await?,
                std::slice::from_ref(&car),
                "a string key"
            );
            assert!(nana.rotas().get().await?.is_empty());

            assert_eq!(jordans.rotas().find_or_fail(custody.id).await?, custody);
            assert_eq!(jordans.rotas().find(car.id).await?, None);
            assert_eq!(
                error(nana.rotas().find_or_fail(custody.id).await),
                Error::RotaNotFound { rota: custody.id },
                "a 404 for someone outside it"
            );
            assert!(custody.has_member(&jordans).await?);
            assert!(!custody.has_member(&nana).await?);
            assert!(custody.has_member(&Member::of(&park_road)).await?);

            let page = park_road.rotas().paginate(1).await?;
            assert_eq!(page.items()[0].id, both[0].id);
            assert_eq!((page.total(), page.last_page()), (2, 2));

            let (custody_id, held) = (custody.id, custody.clone());
            assert_eq!(held.fresh().await?, Some(custody.clone()));
            custody.delete(&park_road).await?;
            assert_eq!(held.fresh().await?, None, "gone");
            assert_eq!(
                error(jordans.rotas().find_or_fail(custody_id).await),
                Error::RotaNotFound { rota: custody_id },
                "a removed rota"
            );
            assert_eq!(park_road.rotas().get().await?.len(), 1);
            Ok(())
        })
        .await
        .unwrap();
}

#[tokio::test]
async fn patterns_and_swaps_read_as_the_json_a_phone_works_from() {
    let cluster = cluster(1).await;
    cluster
        .on(0, async || {
            let (park_road, jordans) = (household("Park Road").await, household("Jordan's").await);
            let rota = Rota::create()
                .time_zone("Europe/London")
                .pattern(
                    Pattern::every_other_weekend(&park_road, &jordans)
                        .starting(date(2027, 1, 4))
                        .handover_at(time(17, 0, 0, 0))
                        .handover_on(Weekday::Monday, time(8, 30, 0, 0)),
                )
                .await?;
            rota.change(&jordans)
                .pattern(Pattern::two_two_three(&jordans, &park_road).starting(date(2027, 3, 3)))
                .await?;
            rota.change(&park_road)
                .swap(date(2027, 1, 16), date(2027, 1, 17), &jordans)
                .swap(date(2027, 1, 23), date(2027, 1, 24), &park_road)
                .await?;

            let (p, j) = (
                json!({ "member_type": "household", "member_id": park_road.id.to_string() }),
                json!({ "member_type": "household", "member_id": jordans.id.to_string() }),
            );
            let patterns = rota.patterns().await?;
            assert_eq!(
                serde_json::to_value(&patterns)?,
                json!([
                    {
                        "starts_on": "2027-01-04",
                        "anchor_on": "2027-01-04",
                        "members": [p, j],
                        "days": [0, 0, 0, 0, 1, 1, 1, 0, 0, 0, 0, 0, 0, 0],
                        "handover_at": "17:00:00",
                        "handover_on": { "monday": "08:30:00" },
                    },
                    {
                        "starts_on": "2027-03-03",
                        "anchor_on": "2027-03-01",
                        "members": [j, p],
                        "days": [0, 0, 1, 1, 0, 0, 0, 1, 1, 0, 0, 1, 1, 1],
                        "handover_at": "00:00:00",
                    },
                ])
            );
            let swaps = rota.swaps().await?;
            assert_eq!(
                serde_json::to_value(&swaps)?,
                json!([
                    { "starts_on": "2027-01-16", "ends_on": "2027-01-17", "member": j },
                    { "starts_on": "2027-01-23", "ends_on": "2027-01-24", "member": p },
                ])
            );

            // ...from which a phone works out the same days as the server.
            let sent: Vec<Pattern> = serde_json::from_value(serde_json::to_value(&patterns)?)?;
            assert_eq!(sent, patterns);
            let sent: Vec<Swap> = serde_json::from_value(serde_json::to_value(&swaps)?)?;
            assert_eq!(sent, swaps);
            assert_eq!(
                patterns[1].member_on(date(2027, 3, 3)),
                rota.on(date(2027, 3, 3)).await?.as_ref()
            );
            Ok(())
        })
        .await
        .unwrap();
}

#[tokio::test]
async fn spans_follow_a_pattern_change_and_swaps_over_months() {
    let cluster = cluster(1).await;
    cluster
        .on(0, async || {
            let (a, b) = (household("A").await, household("B").await);
            let rota = Rota::create()
                .time_zone("Europe/London")
                .pattern(
                    Pattern::week_on_week_off(&a, &b)
                        .starting(date(2027, 1, 4))
                        .handover_at(time(17, 0, 0, 0)),
                )
                .await?;
            // A has B's weekend in February, B starts the new pattern from March with the week
            // it has, and has A's weekend in April...
            rota.change(&a)
                .swap(date(2027, 2, 13), date(2027, 2, 14), &a)
                .await?;
            rota.change(&a)
                .pattern(
                    Pattern::week_on_week_off(&b, &a)
                        .starting(date(2027, 3, 1))
                        .handover_at(time(17, 0, 0, 0)),
                )
                .await?;
            rota.change(&b)
                .swap(date(2027, 4, 10), date(2027, 4, 11), &b)
                .await?;

            let spans = rota
                .between(
                    instant("2027-01-04T00:00:00Z"),
                    instant("2027-05-03T00:00:00Z"),
                )
                .await?;

            // 17:00 in London is 16:00 UTC from 28 March.
            let expected = [
                (&a, "2027-01-04T17:00:00Z"),
                (&b, "2027-01-11T17:00:00Z"),
                (&a, "2027-01-18T17:00:00Z"),
                (&b, "2027-01-25T17:00:00Z"),
                (&a, "2027-02-01T17:00:00Z"),
                (&b, "2027-02-08T17:00:00Z"),
                (&a, "2027-02-13T17:00:00Z"),
                (&b, "2027-02-22T17:00:00Z"),
                (&a, "2027-03-08T17:00:00Z"),
                (&b, "2027-03-15T17:00:00Z"),
                (&a, "2027-03-22T17:00:00Z"),
                (&b, "2027-03-29T16:00:00Z"),
                (&a, "2027-04-05T16:00:00Z"),
                (&b, "2027-04-10T16:00:00Z"),
                (&a, "2027-04-19T16:00:00Z"),
                (&b, "2027-04-26T16:00:00Z"),
            ];
            let read: Vec<_> = spans
                .iter()
                .map(|span| (span.member.clone(), span.starts_at))
                .collect();
            let expected: Vec<_> = expected
                .iter()
                .map(|(member, at)| (Member::of(*member), instant(at)))
                .collect();
            assert_eq!(read, expected);
            for pair in spans.windows(2) {
                assert_eq!(pair[0].ends_at, Some(pair[1].starts_at), "end to end");
            }
            assert_eq!(
                spans.last().and_then(|span| span.ends_at),
                Some(instant("2027-05-03T16:00:00Z")),
                "whole"
            );
            Ok(())
        })
        .await
        .unwrap();
}

/// Havana's clocks go back from 01:00 to midnight on Sunday 7 November 2027, so midnight happens
/// twice: a midnight handover is the first, and that day lasts 25 hours.
#[tokio::test]
async fn havanas_doubled_midnight_hands_over_at_the_first() {
    let cluster = cluster(1).await;
    cluster
        .on(0, async || {
            let (a, b) = (household("A").await, household("B").await);
            let rota = Rota::create()
                .time_zone("America/Havana")
                .pattern(Pattern::cycle([&a, &b]).starting(date(2027, 11, 1)))
                .await?;

            let saturday = rota
                .at(instant("2027-11-07T03:59:59Z"))
                .await?
                .expect("someone");
            assert!(saturday.member.is(&b));
            assert_eq!(saturday.ends_at, Some(instant("2027-11-07T04:00:00Z")));

            // 00:30 CDT, then 00:30 CST an hour later...
            for at in ["2027-11-07T04:30:00Z", "2027-11-07T05:30:00Z"] {
                let sunday = rota.at(instant(at)).await?.expect("someone");
                assert!(sunday.member.is(&a), "{at}");
                assert_eq!(sunday.starts_at, instant("2027-11-07T04:00:00Z"));
                assert_eq!(sunday.ends_at, Some(instant("2027-11-08T05:00:00Z")));
            }
            Ok(())
        })
        .await
        .unwrap();
}

/// London's clocks go back an hour on Sunday 31 October 2027: a week of daily 17:00 handovers
/// has one span of 25 hours, Saturday's.
#[tokio::test]
async fn between_gives_a_week_an_hour_long_across_the_clocks_going_back() {
    let cluster = cluster(1).await;
    cluster
        .on(0, async || {
            let (a, b) = (household("A").await, household("B").await);
            let rota = Rota::create()
                .time_zone("Europe/London")
                .pattern(
                    Pattern::cycle([&a, &b])
                        .starting(date(2027, 10, 25))
                        .handover_at(time(17, 0, 0, 0)),
                )
                .await?;

            let week = rota
                .between(
                    instant("2027-10-25T00:00:00Z"),
                    instant("2027-11-01T00:00:00Z"),
                )
                .await?;

            let hours: Vec<f64> = week
                .iter()
                .map(|span| {
                    let ends_at = span.ends_at.expect("an end");
                    span.starts_at
                        .until(ends_at)
                        .and_then(|length| length.total(Unit::Hour))
                })
                .collect::<Result<_, _>>()?;
            assert_eq!(hours, [24.0, 24.0, 24.0, 24.0, 24.0, 25.0, 24.0]);
            assert_eq!(week[0].starts_at, instant("2027-10-25T16:00:00Z"));
            assert_eq!(
                week[6].starts_at,
                instant("2027-10-31T17:00:00Z"),
                "17:00 GMT"
            );
            let total = week[0].starts_at.checked_add(169.hours())?;
            assert_eq!(week[6].ends_at, Some(total));
            Ok(())
        })
        .await
        .unwrap();
}
