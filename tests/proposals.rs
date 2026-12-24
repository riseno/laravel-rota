//! Changes one member proposes and another answers: accepted, declined or withdrawn, each with
//! its version, history and events, and the proposals refused.

mod common;

use common::{cluster, error, household, instant, user};
use laravel::event;
use laravel::model::model;
use laravel::time::civil::{Weekday, date, time};
use laravel_rota::events::{ProposalAnswered, ProposalMade, RotaChanged};
use laravel_rota::prelude::*;
use laravel_rota::{Action, Change, Swap};

/// Every other weekend in London from Monday 4 January 2027: Jordan's from Friday 17:00 to
/// Monday 08:30, Park Road the rest.
fn every_other_weekend(park_road: &impl HasRotas, jordans: &impl HasRotas) -> Pattern {
    Pattern::every_other_weekend(park_road, jordans)
        .starting(date(2027, 1, 4))
        .handover_at(time(17, 0, 0, 0))
        .handover_on(Weekday::Monday, time(8, 30, 0, 0))
}

/// Park Road and Jordan's custody rota, every other weekend.
async fn custody(park_road: &impl HasRotas, jordans: &impl HasRotas) -> laravel::Result<Rota> {
    Rota::create()
        .time_zone("Europe/London")
        .by(park_road)
        .pattern(every_other_weekend(park_road, jordans))
        .await
}

/// The rota's history: what happened, who did it, and the version after.
async fn history(rota: &Rota) -> laravel::Result<Vec<(Action, Option<Member>, i64)>> {
    Ok(rota
        .history()
        .get()
        .await?
        .iter()
        .map(|entry| (entry.action, entry.by(), entry.version))
        .collect())
}

async fn version(rota: &Rota) -> laravel::Result<i64> {
    Ok(rota.fresh().await?.expect("found").version)
}

#[tokio::test]
async fn an_accepted_proposal_changes_the_rota_as_a_straight_change_does() {
    let cluster = cluster(1).await;
    cluster
        .on(0, async || {
            let events = event::fake();
            let (park_road, jordans) = (household("Park Road").await, household("Jordan's").await);
            let rota = custody(&park_road, &jordans).await?;

            let proposal = rota
                .propose(&park_road)
                .swap(date(2027, 1, 16), date(2027, 1, 17), &jordans)
                .note("Grandma's birthday")
                .await?;

            assert_eq!(proposal.status, ProposalStatus::Open);
            assert!(proposal.is_open());
            assert!(proposal.is_by(&park_road));
            assert_eq!(proposal.note.as_deref(), Some("Grandma's birthday"));
            assert_eq!(proposal.answerer(), None);
            assert_eq!(
                proposal.expires_at,
                instant("2027-01-16T17:00:00Z"),
                "the handover of its first day"
            );
            assert!(
                rota.on(date(2027, 1, 16))
                    .await?
                    .is_some_and(|member| member.is(&park_road)),
                "nothing changes until it's accepted"
            );
            assert_eq!(rota.version, 1, "the rota in hand is as it was read");
            assert_eq!(version(&rota).await?, 2);
            let waiting = rota.proposals().open().first().await?;
            assert_eq!(waiting.map(|waiting| waiting.id), Some(proposal.id));
            events.assert_dispatched_where::<ProposalMade>(|made| {
                made.proposal_id == proposal.id
                    && made.rota_id == rota.id
                    && made.organization_id == rota.organization_id
            });
            events.assert_not_dispatched::<RotaChanged>();

            let accepted = proposal.accept(&jordans).await?;

            assert_eq!(accepted.id, proposal.id);
            assert_eq!(accepted.status, ProposalStatus::Accepted);
            assert!(!accepted.is_open());
            assert_eq!(accepted.answerer(), Some(Member::of(&jordans)));
            assert!(accepted.answered_at.is_some());
            assert!(
                rota.on(date(2027, 1, 16))
                    .await?
                    .is_some_and(|member| member.is(&jordans))
            );
            assert_eq!(version(&rota).await?, 3);
            events.assert_dispatched_where::<RotaChanged>(|changed| {
                changed.proposal_id == proposal.id && changed.version == 3
            });
            events.assert_dispatched_where::<ProposalAnswered>(|answered| {
                answered.proposal_id == proposal.id
                    && answered.status == ProposalStatus::Accepted
                    && answered.organization_id == rota.organization_id
            });
            assert_eq!(
                history(&rota).await?,
                [
                    (Action::Created, Some(Member::of(&park_road)), 1),
                    (Action::Proposed, Some(Member::of(&park_road)), 2),
                    (Action::Accepted, Some(Member::of(&jordans)), 3),
                ]
            );
            let last = rota.history().latest().first().await?.expect("a line");
            assert_eq!((last.action, last.version), (Action::Accepted, 3));
            assert!(rota.proposals().open().first().await?.is_none());
            Ok(())
        })
        .await
        .unwrap();
}

#[tokio::test]
async fn declining_or_withdrawing_changes_nothing_but_the_version() {
    let cluster = cluster(1).await;
    cluster
        .on(0, async || {
            let events = event::fake();
            let (park_road, jordans) = (household("Park Road").await, household("Jordan's").await);
            let rota = custody(&park_road, &jordans).await?;
            let weekend = rota
                .propose(&park_road)
                .swap(date(2027, 1, 16), date(2027, 1, 17), &jordans)
                .await?;
            let wednesday = rota
                .propose(&park_road)
                .swap(date(2027, 1, 20), date(2027, 1, 20), &jordans)
                .await?;

            let declined = weekend.decline(&jordans).await?;
            let withdrawn = wednesday.withdraw(&park_road).await?;

            assert_eq!(declined.status, ProposalStatus::Declined);
            assert_eq!(declined.answerer(), Some(Member::of(&jordans)));
            assert_eq!(withdrawn.status, ProposalStatus::Withdrawn);
            assert_eq!(
                withdrawn.answerer(),
                Some(Member::of(&park_road)),
                "the proposer"
            );
            for day in [date(2027, 1, 16), date(2027, 1, 20)] {
                assert!(
                    rota.on(day)
                        .await?
                        .is_some_and(|member| member.is(&park_road))
                );
            }
            assert_eq!(version(&rota).await?, 5);
            events.assert_not_dispatched::<RotaChanged>();
            events.assert_dispatched_where::<ProposalAnswered>(|answered| {
                answered.proposal_id == weekend.id && answered.status == ProposalStatus::Declined
            });
            events.assert_dispatched_where::<ProposalAnswered>(|answered| {
                answered.proposal_id == wednesday.id && answered.status == ProposalStatus::Withdrawn
            });
            let actions: Vec<_> = history(&rota)
                .await?
                .into_iter()
                .map(|(action, _, version)| (action, version))
                .collect();
            assert_eq!(
                actions,
                [
                    (Action::Created, 1),
                    (Action::Proposed, 2),
                    (Action::Proposed, 3),
                    (Action::Declined, 4),
                    (Action::Withdrawn, 5),
                ]
            );
            Ok(())
        })
        .await
        .unwrap();
}

#[tokio::test]
async fn another_member_answers_and_only_the_proposer_withdraws() {
    let cluster = cluster(1).await;
    cluster
        .on(0, async || {
            let (park_road, jordans, nana) = (
                household("Park Road").await,
                household("Jordan's").await,
                household("Nana's").await,
            );
            let rota = custody(&park_road, &jordans).await?;
            let proposal = rota
                .propose(&park_road)
                .swap(date(2027, 1, 16), date(2027, 1, 17), &jordans)
                .await?;

            // Each refusal's hint says what to do instead...
            for (refused, action, next) in [
                (proposal.accept(&park_road).await, "accept", "take it back with .withdraw"),
                (proposal.decline(&park_road).await, "decline", "take it back with .withdraw"),
                (proposal.withdraw(&jordans).await, "withdraw", "answers it with .accept"),
            ] {
                let refused = error(refused);
                assert!(
                    matches!(refused, Error::NotAllowed { action: refusal, .. } if refusal == action),
                    "{refused:?}"
                );
                assert!(refused.hint().contains(next), "{}", refused.hint());
            }
            assert_eq!(
                error(proposal.accept(&nana).await),
                Error::NotAMember {
                    rota: rota.id,
                    member: format!("household {}", nana.id)
                }
            );
            assert!(matches!(
                error(
                    rota.propose(&nana)
                        .swap(date(2027, 1, 23), date(2027, 1, 23), &nana)
                        .await
                ),
                Error::NotAMember { .. }
            ));
            assert_eq!(version(&rota).await?, 2, "nothing refused took a version");

            proposal.accept(&jordans).await?;
            assert_eq!(
                error(proposal.decline(&jordans).await),
                Error::ProposalClosed {
                    proposal: proposal.id,
                    status: ProposalStatus::Accepted
                }
            );
            assert_eq!(
                error(proposal.withdraw(&park_road).await),
                Error::ProposalClosed {
                    proposal: proposal.id,
                    status: ProposalStatus::Accepted
                }
            );

            let other = custody(&park_road, &jordans).await?;
            assert_eq!(
                error(other.proposals().find_or_fail(proposal.id).await),
                Error::ProposalNotFound {
                    proposal: proposal.id
                }
            );
            assert_eq!(
                rota.proposals().find_or_fail(proposal.id).await?.status,
                ProposalStatus::Accepted
            );
            Ok(())
        })
        .await
        .unwrap();
}

/// A user on call, as the tests' `users` table has them, whose lead is the only one who may
/// answer a proposal.
#[model(table = "users")]
pub struct Crew {
    pub id: u64,
    pub name: String,
}

impl HasRotas for Crew {
    async fn can_answer(&self, proposal: &Proposal) -> laravel::Result<bool> {
        Ok(self.name.starts_with("Lead") && !proposal.is_by(self))
    }
}

async fn crew(name: &str) -> laravel::Result<Crew> {
    let id = user(name).await.id;
    Ok(Crew::query()
        .filter(Crew::id.eq(id))
        .first()
        .await?
        .expect("found"))
}

#[tokio::test]
async fn can_answer_says_who_may_accept_or_decline() {
    let cluster = cluster(1).await;
    cluster
        .on(0, async || {
            let (lead, sam, kim) = (
                crew("Lead Alex").await?,
                crew("Sam").await?,
                crew("Kim").await?,
            );
            let rota = Rota::create()
                .name("Platform on call")
                .members([&lead])
                .pattern(Pattern::cycle([&sam, &kim]).starting(date(2027, 1, 4)))
                .await?;
            let proposal = rota
                .propose(&sam)
                .swap(date(2027, 1, 6), date(2027, 1, 6), &kim)
                .await?;

            let refused = error(proposal.accept(&kim).await);
            assert!(matches!(refused, Error::NotAllowed { .. }));
            assert!(
                refused.hint().starts_with("HasRotas::can_answer says"),
                "{}",
                refused.hint()
            );
            let accepted = proposal.accept(&lead).await?;
            assert_eq!(accepted.answerer(), Some(Member::of(&lead)));
            assert!(
                rota.on(date(2027, 1, 6))
                    .await?
                    .is_some_and(|member| member.is(&kim))
            );
            Ok(())
        })
        .await
        .unwrap();
}

#[tokio::test]
async fn a_trade_is_one_answer() {
    let cluster = cluster(1).await;
    cluster
        .on(0, async || {
            let events = event::fake();
            let (park_road, jordans) = (household("Park Road").await, household("Jordan's").await);
            let rota = custody(&park_road, &jordans).await?;

            // Jordan's takes Park Road's weekend of the 15th and gives theirs of the 22nd...
            let trade = rota
                .propose(&jordans)
                .swap(date(2027, 1, 15), date(2027, 1, 17), &jordans)
                .swap(date(2027, 1, 22), date(2027, 1, 24), &park_road)
                .await?;
            assert_eq!(
                trade.expires_at,
                instant("2027-01-15T17:00:00Z"),
                "the first day's handover"
            );
            trade.accept(&park_road).await?;

            assert!(
                rota.on(date(2027, 1, 16))
                    .await?
                    .is_some_and(|member| member.is(&jordans))
            );
            assert!(
                rota.on(date(2027, 1, 23))
                    .await?
                    .is_some_and(|member| member.is(&park_road))
            );
            assert_eq!(version(&rota).await?, 3, "one version for both");
            events.assert_dispatched_times::<RotaChanged>(1);
            Ok(())
        })
        .await
        .unwrap();
}

#[tokio::test]
async fn the_first_pattern_may_be_proposed_and_one_pattern_is_open_at_a_time() {
    let cluster = cluster(1).await;
    cluster
        .on(0, async || {
            let (park_road, jordans) = (household("Park Road").await, household("Jordan's").await);
            let rota = Rota::create()
                .time_zone("Europe/London")
                .by(&park_road)
                .members([&park_road, &jordans])
                .await?;
            let template = Pattern::two_two_three(&park_road, &jordans)
                .starting(date(2027, 1, 11))
                .handover_at(time(17, 0, 0, 0))
                .handover_on(Weekday::Monday, time(8, 30, 0, 0));

            let first = rota.propose(&park_road).pattern(template).await?;
            let Change::Pattern { pattern } = &first.change else {
                panic!("a pattern");
            };
            assert_eq!(pattern.starts_on(), Some(date(2027, 1, 11)));
            assert_eq!(
                pattern.member_on(date(2027, 1, 13)),
                Some(&Member::of(&jordans))
            );
            assert_eq!(
                first.expires_at,
                instant("2027-01-11T08:30:00Z"),
                "the new pattern's handover on its start, a Monday"
            );
            assert_eq!(
                error(
                    rota.propose(&jordans)
                        .pattern(
                            Pattern::week_on_week_off(&jordans, &park_road)
                                .starting(date(2027, 2, 1))
                        )
                        .await
                ),
                Error::Overlaps { proposal: first.id }
            );
            assert_eq!(rota.on(date(2027, 1, 11)).await?, None, "no pattern yet");

            first.accept(&jordans).await?;
            assert!(
                rota.on(date(2027, 1, 13))
                    .await?
                    .is_some_and(|member| member.is(&jordans)),
                "2-2-3's Wednesday"
            );
            rota.propose(&jordans)
                .pattern(Pattern::week_on_week_off(&jordans, &park_road).starting(date(2027, 2, 1)))
                .await?;
            Ok(())
        })
        .await
        .unwrap();
}

#[tokio::test]
async fn a_swap_sharing_days_with_an_open_proposal_waits_for_its_answer() {
    let cluster = cluster(1).await;
    cluster
        .on(0, async || {
            let (park_road, jordans) = (household("Park Road").await, household("Jordan's").await);
            let rota = custody(&park_road, &jordans).await?;
            let open = rota
                .propose(&park_road)
                .swap(date(2027, 1, 16), date(2027, 1, 17), &jordans)
                .await?;

            assert_eq!(
                error(
                    rota.propose(&jordans)
                        .swap(date(2027, 1, 13), date(2027, 1, 14), &jordans)
                        .swap(date(2027, 1, 17), date(2027, 1, 18), &jordans)
                        .await
                ),
                Error::Overlaps { proposal: open.id }
            );
            // Other days, and a pattern, are free...
            rota.propose(&jordans)
                .swap(date(2027, 1, 18), date(2027, 1, 19), &jordans)
                .await?;
            rota.propose(&jordans)
                .pattern(Pattern::week_on_week_off(&jordans, &park_road).starting(date(2027, 3, 1)))
                .await?;
            assert_eq!(rota.proposals().open().get().await?.len(), 3);

            // ...and so are the days of an accepted swap, so it can be swapped back.
            open.accept(&jordans).await?;
            let back = rota
                .propose(&jordans)
                .swap(date(2027, 1, 17), date(2027, 1, 17), &park_road)
                .await?;
            back.accept(&park_road).await?;
            assert!(
                rota.on(date(2027, 1, 17))
                    .await?
                    .is_some_and(|member| member.is(&park_road)),
                "the later swap wins"
            );
            assert_eq!(rota.proposals().open().get().await?.len(), 2);
            assert_eq!(rota.proposals().limit(1).get().await?.len(), 1);
            assert_eq!(rota.proposals().get().await?.len(), 4);
            Ok(())
        })
        .await
        .unwrap();
}

#[tokio::test]
async fn a_retry_with_the_same_id_returns_what_the_first_try_made() {
    let cluster = cluster(1).await;
    cluster
        .on(0, async || {
            let events = event::fake();
            let (park_road, jordans) = (household("Park Road").await, household("Jordan's").await);
            let rota = custody(&park_road, &jordans).await?;
            let id = laravel::str::uuid7();
            let propose = || {
                rota.propose(&park_road)
                    .swap(date(2027, 1, 16), date(2027, 1, 17), &jordans)
                    .id(id)
            };

            let first = propose().await?;
            let retry = propose().await?;
            assert_eq!(first.id, id);
            assert_eq!((retry.id, retry.status), (first.id, ProposalStatus::Open));
            assert_eq!(version(&rota).await?, 2, "made once");
            events.assert_dispatched_times::<ProposalMade>(1);

            first.accept(&jordans).await?;
            assert_eq!(
                propose().await?.status,
                ProposalStatus::Accepted,
                "as it is now"
            );

            assert_eq!(
                error(
                    rota.propose(&jordans)
                        .swap(date(2027, 1, 23), date(2027, 1, 23), &jordans)
                        .id(id)
                        .await
                ),
                Error::IdTaken { id }
            );
            let other = custody(&park_road, &jordans).await?;
            assert_eq!(
                error(
                    other
                        .propose(&park_road)
                        .swap(date(2027, 1, 16), date(2027, 1, 17), &jordans)
                        .id(id)
                        .await
                ),
                Error::IdTaken { id }
            );

            let straight = laravel::str::uuid7();
            let change = || {
                rota.change(&park_road)
                    .swap(date(2027, 1, 30), date(2027, 1, 30), &jordans)
                    .id(straight)
            };
            assert_eq!(change().await?.id, change().await?.id);
            assert_eq!(version(&rota).await?, 4, "one straight change");
            Ok(())
        })
        .await
        .unwrap();
}

#[tokio::test]
async fn accepting_checks_again_that_the_change_starts_today_or_later() {
    let cluster = cluster(1).await;
    cluster
        .on(0, async || {
            let (a, b) = (household("A").await, household("B").await);
            // Nuuk's clocks go from 23:00 to midnight on Saturday 27 March 2027, so its 23:30
            // handover is at 00:30 on Sunday...
            let rota = Rota::create()
                .time_zone("America/Nuuk")
                .members([&a, &b])
                .pattern(
                    Pattern::cycle([&a, &b])
                        .starting(date(2027, 1, 4))
                        .handover_at(time(23, 30, 0, 0)),
                )
                .await?;
            let saturday = rota
                .propose(&a)
                .swap(date(2027, 3, 27), date(2027, 3, 27), &b)
                .await?;
            assert_eq!(saturday.expires_at, instant("2027-03-28T01:30:00Z"));

            // ...and at 00:15 that Sunday the proposal is open, but Saturday has gone by.
            cluster.travel_to("2027-03-28T01:15:00Z");
            assert!(saturday.is_open());
            assert_eq!(
                error(saturday.accept(&b).await),
                Error::InPast {
                    day: date(2027, 3, 27)
                }
            );
            Ok(())
        })
        .await
        .unwrap();
}

#[tokio::test]
async fn a_straight_change_still_needs_no_answer() {
    let cluster = cluster(1).await;
    cluster
        .on(0, async || {
            let (park_road, jordans) = (household("Park Road").await, household("Jordan's").await);
            let rota = custody(&park_road, &jordans).await?;
            let open = rota
                .propose(&jordans)
                .swap(date(2027, 1, 16), date(2027, 1, 16), &jordans)
                .await?;

            let change = rota
                .change(&park_road)
                .swap(date(2027, 1, 16), date(2027, 1, 17), &jordans)
                .note("Swim meet")
                .await?;

            assert_eq!(change.status, ProposalStatus::Accepted);
            assert_eq!(change.note.as_deref(), Some("Swim meet"));
            assert_eq!(
                change.change,
                Change::Swap {
                    swaps: vec![Swap::new(date(2027, 1, 16), date(2027, 1, 17), &jordans)]
                }
            );
            assert!(
                rota.proposals()
                    .open()
                    .get()
                    .await?
                    .iter()
                    .any(|proposal| proposal.id == open.id),
                "an open proposal doesn't hold up a straight change"
            );
            Ok(())
        })
        .await
        .unwrap();
}
