//! Rotas through the database: made from a template, read back, and changed straight away.

mod common;

use common::{cluster, driver, error, household, instant, user};
use laravel::event;
use laravel::time::civil::{Weekday, date, time};
use laravel_rota::events::{RotaChanged, RotaCreated};
use laravel_rota::prelude::*;
use laravel_rota::{Change, Swap};

/// Every other weekend in London from Monday 4 January 2027: Jordan's from Friday 17:00 to
/// Monday 08:30, Park Road the rest.
fn every_other_weekend(park_road: &impl HasRotas, jordans: &impl HasRotas) -> Pattern {
    Pattern::every_other_weekend(park_road, jordans)
        .starting(date(2027, 1, 4))
        .handover_at(time(17, 0, 0, 0))
        .handover_on(Weekday::Monday, time(8, 30, 0, 0))
}

#[tokio::test]
async fn a_rota_from_a_template_says_who_has_each_day_and_hour() {
    let cluster = cluster(1).await;
    cluster
        .on(0, async || {
            let (park_road, jordans) = (household("Park Road").await, household("Jordan's").await);
            let rota = Rota::create()
                .name("Maya and Leo")
                .time_zone("Europe/London")
                .meta(serde_json::json!({ "kids": [7, 8] }))
                .by(&park_road)
                .pattern(every_other_weekend(&park_road, &jordans))
                .await?;

            let rota = Rota::find_in_organization(rota.id).await?.expect("found");
            assert_eq!(rota.name.as_deref(), Some("Maya and Leo"));
            assert_eq!(rota.meta["kids"][1], 8);
            assert_eq!(rota.version, 1);
            assert!(
                rota.on(date(2027, 1, 9))
                    .await?
                    .is_some_and(|member| member.is(&jordans))
            );
            assert!(
                rota.on(date(2027, 1, 16))
                    .await?
                    .is_some_and(|member| member.is(&park_road))
            );
            assert_eq!(rota.on(date(2027, 1, 3)).await?, None);

            let weekend = rota
                .at(instant("2027-01-09T12:00:00Z"))
                .await?
                .expect("someone");
            assert!(weekend.member.is(&jordans));
            assert_eq!(weekend.starts_at, instant("2027-01-08T17:00:00Z"));
            assert_eq!(weekend.ends_at, Some(instant("2027-01-11T08:30:00Z")));
            let home = weekend.member.find_in(common::Household::query()).await?;
            assert_eq!(home.map(|home| home.name).as_deref(), Some("Jordan's"));

            let fortnight = rota
                .between(
                    instant("2027-01-04T00:00:00Z"),
                    instant("2027-01-18T00:00:00Z"),
                )
                .await?;
            assert_eq!(fortnight.len(), 3);
            Ok(())
        })
        .await
        .unwrap();
}

#[tokio::test]
async fn members_may_be_any_model_with_any_key() {
    let cluster = cluster(1).await;
    cluster
        .on(0, async || {
            let (sam, kim) = (user("Sam").await, user("Kim").await);
            let alex = driver("alex@example.com").await;
            let rota = Rota::create()
                .name("The car")
                .pattern(
                    Pattern::cycle([Member::of(&sam), Member::of(&kim), Member::of(&alex)])
                        .starting(date(2027, 1, 4)),
                )
                .await?;

            let days = [
                date(2027, 1, 4),
                date(2027, 1, 5),
                date(2027, 1, 6),
                date(2027, 1, 7),
            ];
            let mut who = Vec::new();
            for day in days {
                who.push(rota.on(day).await?.expect("someone"));
            }
            assert!(who[0].is(&sam) && who[1].is(&kim) && who[2].is(&alex) && who[3].is(&sam));
            assert_eq!(who[0], Member::new("user", sam.id.to_string()));
            assert_eq!(
                who[2]
                    .find_in(common::Driver::query())
                    .await?
                    .map(|alex| alex.email)
                    .as_deref(),
                Some("alex@example.com")
            );
            assert_eq!(
                who[2]
                    .find_in(common::User::query())
                    .await?
                    .map(|user| user.id),
                None,
                "another kind of model"
            );
            Ok(())
        })
        .await
        .unwrap();
}

#[tokio::test]
async fn a_rotas_members_are_those_it_was_given_and_those_its_patterns_name() {
    let cluster = cluster(1).await;
    cluster
        .on(0, async || {
            let (park_road, jordans, nana) = (
                household("Park Road").await,
                household("Jordan's").await,
                household("Nana's").await,
            );
            let rota = Rota::create().members([&park_road, &jordans]).await?;
            assert_eq!(
                rota.members().await?,
                [Member::of(&park_road), Member::of(&jordans)]
            );

            rota.change(&park_road)
                .pattern(Pattern::cycle([&jordans, &park_road, &nana]).starting(date(2027, 1, 4)))
                .await?;

            assert_eq!(
                rota.members().await?,
                [
                    Member::of(&park_road),
                    Member::of(&jordans),
                    Member::of(&nana)
                ],
                "each once"
            );
            Ok(())
        })
        .await
        .unwrap();
}

#[tokio::test]
async fn a_rota_needs_a_time_zone_the_database_knows_and_a_pattern_that_can_be_used() {
    let cluster = cluster(1).await;
    cluster
        .on(0, async || {
            let (a, b) = (household("A").await, household("B").await);

            assert_eq!(
                error(Rota::create().time_zone("Europe/Atlantis").await),
                Error::InvalidTimeZone {
                    time_zone: "Europe/Atlantis".to_owned()
                }
            );
            let unstarted = error(
                Rota::create()
                    .pattern(Pattern::week_on_week_off(&a, &b))
                    .await,
            );
            assert!(matches!(unstarted, Error::InvalidPattern { .. }));
            assert!(
                unstarted
                    .hint()
                    .ends_with("say when it starts with .starting(date)")
            );
            assert!(matches!(
                error(
                    Rota::create()
                        .pattern(Pattern::blocks([(&a, 20), (&b, 20)]).starting(date(2027, 1, 4)))
                        .await
                ),
                Error::InvalidPattern { .. }
            ));
            let empty = Rota::create().await?;
            assert_eq!(empty.time_zone, "UTC");
            assert_eq!(
                empty.at(instant(common::NOW)).await?,
                None,
                "no pattern yet"
            );
            Ok(())
        })
        .await
        .unwrap();
}

#[tokio::test]
async fn a_straight_swap_gives_its_days_to_its_member_and_takes_the_next_version() {
    let cluster = cluster(1).await;
    cluster
        .on(0, async || {
            let events = event::fake();
            let (park_road, jordans) = (household("Park Road").await, household("Jordan's").await);
            let rota = Rota::create()
                .time_zone("Europe/London")
                .pattern(every_other_weekend(&park_road, &jordans))
                .await?;

            let change = rota
                .change(&park_road)
                .swap(date(2027, 1, 16), date(2027, 1, 17), &jordans)
                .await?;

            assert_eq!(change.status, ProposalStatus::Accepted);
            assert!(change.is_by(&park_road));
            assert_eq!(change.answerer(), Some(Member::of(&park_road)));
            assert_eq!(
                change.change,
                Change::Swap {
                    swaps: vec![Swap::new(date(2027, 1, 16), date(2027, 1, 17), &jordans)]
                }
            );
            assert!(
                rota.on(date(2027, 1, 16))
                    .await?
                    .is_some_and(|member| member.is(&jordans))
            );
            let saturday = rota
                .at(instant("2027-01-16T18:00:00Z"))
                .await?
                .expect("someone");
            assert_eq!(saturday.starts_at, instant("2027-01-16T17:00:00Z"));
            assert_eq!(saturday.ends_at, Some(instant("2027-01-18T08:30:00Z")));
            let rota = Rota::find_in_organization(rota.id).await?.expect("found");
            assert_eq!(rota.version, 2);

            events.assert_dispatched_where::<RotaCreated>(|created| created.rota_id == rota.id);
            events.assert_dispatched_where::<RotaChanged>(|changed| {
                changed.rota_id == rota.id
                    && changed.proposal_id == change.id
                    && changed.version == 2
                    && changed.organization_id == rota.organization_id
            });
            Ok(())
        })
        .await
        .unwrap();
}

#[tokio::test]
async fn a_new_pattern_takes_over_from_its_start_and_the_days_before_keep_theirs() {
    let cluster = cluster(1).await;
    cluster
        .on(0, async || {
            let (a, b) = (household("A").await, household("B").await);
            let rota = Rota::create()
                .pattern(Pattern::week_on_week_off(&a, &b).starting(date(2027, 1, 4)))
                .await?;
            let later = Pattern::two_two_three(&a, &b).starting(date(2027, 3, 1));
            rota.change(&a).pattern(later).await?;

            // A pattern from an earlier day replaces the one that starts after it...
            let sooner =
                Pattern::fixed_weekday(&a, Weekday::Wednesday, &b).starting(date(2027, 2, 1));
            rota.change(&a).pattern(sooner).await?;

            assert!(
                rota.on(date(2027, 1, 13))
                    .await?
                    .is_some_and(|member| member.is(&b)),
                "the fortnight"
            );
            assert!(
                rota.on(date(2027, 2, 3))
                    .await?
                    .is_some_and(|member| member.is(&b)),
                "a Wednesday"
            );
            assert!(
                rota.on(date(2027, 3, 2))
                    .await?
                    .is_some_and(|member| member.is(&a)),
                "no 2-2-3"
            );
            Ok(())
        })
        .await
        .unwrap();
}

#[tokio::test]
async fn a_change_starts_today_or_later_on_days_the_rota_has() {
    let cluster = cluster(1).await;
    cluster
        .on(0, async || {
            let (a, b) = (household("A").await, household("B").await);
            let rota = Rota::create()
                .time_zone("Pacific/Auckland")
                .pattern(Pattern::week_on_week_off(&a, &b).starting(date(2027, 1, 4)))
                .await?;

            // 09:00 UTC on Monday 4 January is 22:00 in Auckland, still Monday there...
            assert_eq!(
                error(
                    rota.change(&a)
                        .swap(date(2027, 1, 3), date(2027, 1, 5), &b)
                        .await
                ),
                Error::InPast {
                    day: date(2027, 1, 3)
                }
            );
            rota.change(&a)
                .swap(date(2027, 1, 4), date(2027, 1, 4), &b)
                .await?;
            assert_eq!(error(rota.change(&a).await), Error::EmptyChange);
            // Each swap refused, with what to do instead in its hint...
            let unstarted = Rota::create()
                .pattern(Pattern::week_on_week_off(&a, &b).starting(date(2027, 2, 1)))
                .await?;
            let unpatterned = Rota::create().members([&a, &b]).await?;
            let swap = |rota: &Rota, from, until| rota.change(&a).swap(from, until, &b);
            for (refused, next) in [
                (
                    swap(&rota, date(2027, 1, 9), date(2027, 1, 8)).await,
                    "give .swap(from, until, &member) its first day, then its last",
                ),
                (
                    swap(&unstarted, date(2027, 1, 20), date(2027, 1, 21)).await,
                    "start it on or after 2027-02-01",
                ),
                (
                    swap(&unpatterned, date(2027, 1, 20), date(2027, 1, 21)).await,
                    "give it one with .pattern(..) first",
                ),
            ] {
                let refused = error(refused);
                assert!(matches!(refused, Error::InvalidSwap { .. }));
                assert!(refused.hint().contains(next), "{}", refused.hint());
            }
            Ok(())
        })
        .await
        .unwrap();
}

#[tokio::test]
async fn handovers_keep_their_wall_clock_time_across_a_clock_change() {
    let cluster = cluster(1).await;
    cluster
        .on(0, async || {
            let (a, b) = (household("A").await, household("B").await);
            let rota = Rota::create()
                .time_zone("America/New_York")
                .pattern(
                    Pattern::cycle([&a, &b])
                        .starting(date(2027, 3, 1))
                        .handover_at(time(2, 30, 0, 0)),
                )
                .await?;

            // New York skips 02:00 to 03:00 on Sunday 14 March 2027: 02:30 EST is 03:30 EDT.
            let sunday = rota
                .at(instant("2027-03-14T12:00:00Z"))
                .await?
                .expect("someone");
            assert_eq!(sunday.starts_at, instant("2027-03-14T07:30:00Z"));
            assert_eq!(sunday.ends_at, Some(instant("2027-03-15T06:30:00Z")));
            Ok(())
        })
        .await
        .unwrap();
}

/// A create sent again with its ID, as a phone retries one, returns the rota the first try made.
#[tokio::test]
async fn a_retried_create_returns_the_rota_its_id_made() {
    let cluster = cluster(1).await;
    cluster
        .on(0, async || {
            let (park_road, jordans) = (household("Park Road").await, household("Jordan's").await);
            let id = laravel::str::uuid7();
            let create = || {
                Rota::create()
                    .id(id)
                    .by(&park_road)
                    .members([&park_road, &jordans])
            };
            let mut rota = create().await?;
            assert_eq!(rota.id, id);
            rota.rename(&park_road, "Maya and Leo").await?;

            assert_eq!(create().await?, rota, "whatever it's become since");
            assert_eq!(park_road.rotas().get().await?.len(), 1);
            assert_eq!(rota.history().get().await?.len(), 2, "made once");
            for theirs in [Rota::create().id(id).by(&jordans), Rota::create().id(id)] {
                assert_eq!(error(theirs.await), Error::IdTaken { id });
            }
            Ok(())
        })
        .await
        .unwrap();
}
