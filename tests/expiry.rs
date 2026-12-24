//! Proposals no one answers in time: when they expire, `rota:expire` marking them in every
//! organization, and an answer that comes too late.

mod common;

use common::{Cluster, cluster, error, household, instant};
use laravel::testing::prelude::*;
use laravel::time::civil::{Weekday, date, time};
use laravel::{db, event};
use laravel_rota::Action;
use laravel_rota::events::ProposalAnswered;
use laravel_rota::prelude::*;

/// Park Road and Jordan's custody rota in London, every other weekend from Monday 4 January
/// 2027: Jordan's from Friday 17:00 to Monday 08:30.
async fn custody(park_road: &impl HasRotas, jordans: &impl HasRotas) -> laravel::Result<Rota> {
    Rota::create()
        .time_zone("Europe/London")
        .pattern(
            Pattern::every_other_weekend(park_road, jordans)
                .starting(date(2027, 1, 4))
                .handover_at(time(17, 0, 0, 0))
                .handover_on(Weekday::Monday, time(8, 30, 0, 0)),
        )
        .await
}

/// The rota's latest line of history: what happened, who did it, and the version after.
async fn last_entry(rota: &Rota) -> laravel::Result<(Action, Option<Member>, i64)> {
    let latest = rota.history().latest().limit(1).get().await?;
    let entry = latest.first().expect("a line");
    Ok((entry.action, entry.by(), entry.version))
}

/// Run `work` in a second organization, Globex, with the `organization` feature, and as
/// [`Cluster::on`] does without it.
async fn in_globex<T>(
    cluster: &Cluster,
    work: impl AsyncFnOnce() -> laravel::Result<T>,
) -> laravel::Result<T> {
    #[cfg(feature = "organization")]
    {
        let globex = cluster
            .app()
            .scope(async || common::organization("Globex").await)
            .await;
        cluster
            .app()
            .scope(async || globex.execute(|| work()).await)
            .await
    }
    #[cfg(not(feature = "organization"))]
    cluster.on(0, work).await
}

#[tokio::test]
async fn a_proposal_is_open_until_its_first_handover_or_sooner_if_asked() {
    let cluster = cluster(1).await;
    cluster
        .on(0, async || {
            let (park_road, jordans) = (household("Park Road").await, household("Jordan's").await);
            let rota = custody(&park_road, &jordans).await?;
            let propose = |day| rota.propose(&park_road).swap(day, day, &jordans);

            let by_default = propose(date(2027, 1, 16)).await?;
            let sooner = propose(date(2027, 1, 23))
                .expires_at(instant("2027-01-10T12:00:00Z"))
                .await?;
            let later = propose(date(2027, 1, 30))
                .expires_at(instant("2027-02-28T00:00:00Z"))
                .await?;

            assert_eq!(by_default.expires_at, instant("2027-01-16T17:00:00Z"));
            assert_eq!(sooner.expires_at, instant("2027-01-10T12:00:00Z"));
            assert_eq!(
                later.expires_at,
                instant("2027-01-30T17:00:00Z"),
                "never later than its first handover"
            );

            // It's 09:00 on Monday: today's 08:30 handover is too late to answer, tomorrow's
            // isn't...
            assert_eq!(
                error(propose(date(2027, 1, 4)).await),
                Error::InPast {
                    day: date(2027, 1, 4)
                }
            );
            assert_eq!(
                error(
                    propose(date(2027, 1, 6))
                        .expires_at(instant("2027-01-04T08:00:00Z"))
                        .await
                ),
                Error::InPast {
                    day: date(2027, 1, 6)
                },
                "an expiry that has passed"
            );
            let tomorrow = propose(date(2027, 1, 5)).await?;
            assert_eq!(tomorrow.expires_at, instant("2027-01-05T17:00:00Z"));
            Ok(())
        })
        .await
        .unwrap();
}

#[tokio::test]
async fn rota_expire_marks_the_unanswered_ones_expired_in_every_organization() {
    let cluster = cluster(1).await;
    let (events, rota, due, later, declined) = cluster
        .on(0, async || {
            let events = event::fake();
            let (park_road, jordans) = (household("Park Road").await, household("Jordan's").await);
            let rota = custody(&park_road, &jordans).await?;
            let propose = |day| rota.propose(&park_road).swap(day, day, &jordans);
            let due = propose(date(2027, 1, 23))
                .expires_at(instant("2027-01-10T12:00:00Z"))
                .await?;
            let later = propose(date(2027, 1, 16)).await?;
            let declined = propose(date(2027, 1, 20))
                .expires_at(instant("2027-01-10T12:00:00Z"))
                .await?
                .decline(&jordans)
                .await?;
            Ok((events, rota, due, later, declined))
        })
        .await
        .unwrap();
    let elsewhere = in_globex(&cluster, async || {
        let (a, b) = (household("A").await, household("B").await);
        let rota = custody(&a, &b).await?;
        rota.propose(&a)
            .swap(date(2027, 1, 9), date(2027, 1, 9), &a)
            .await
    })
    .await
    .unwrap();
    assert_eq!(elsewhere.expires_at, instant("2027-01-09T17:00:00Z"));
    #[cfg(feature = "organization")]
    assert_ne!(elsewhere.organization_id, rota.organization_id);

    cluster.travel_to("2027-01-10T12:00:00Z");
    cluster
        .app()
        .command("rota:expire")
        .await
        .assert_successful()
        .assert_error_output_contains("Proposals expired: 2.");
    cluster
        .app()
        .command("rota:expire")
        .await
        .assert_successful()
        .assert_error_output_contains("Proposals expired: 0.");

    cluster
        .on(0, async || {
            let proposals = rota.proposals();
            let expired = proposals.clone().find_or_fail(due.id).await?;
            assert_eq!(expired.status, ProposalStatus::Expired);
            assert!(!expired.is_open());
            assert_eq!(expired.answerer(), None);
            assert!(expired.answered_at.is_some());
            assert_eq!(
                proposals.clone().find_or_fail(later.id).await?.status,
                ProposalStatus::Open
            );
            assert_eq!(
                proposals.clone().find_or_fail(declined.id).await?.status,
                ProposalStatus::Declined
            );
            assert_eq!(last_entry(&rota).await?, (Action::Expired, None, 6));
            assert_eq!(
                Rota::find_in_organization(rota.id)
                    .await?
                    .expect("found")
                    .version,
                6
            );
            events.assert_dispatched_where::<ProposalAnswered>(|answered| {
                answered.proposal_id == due.id
                    && answered.status == ProposalStatus::Expired
                    && answered.organization_id == rota.organization_id
            });
            events.assert_dispatched_where::<ProposalAnswered>(|answered| {
                answered.proposal_id == elsewhere.id
                    && answered.status == ProposalStatus::Expired
                    && answered.organization_id == elsewhere.organization_id
            });
            Ok(())
        })
        .await
        .unwrap();

    cluster.travel_to("2027-01-16T17:00:00Z");
    cluster
        .app()
        .command("rota:expire")
        .await
        .assert_successful()
        .assert_error_output_contains("Proposals expired: 1.");
}

/// A late answer is refused and changes nothing, so it's the same whether the caller's
/// transaction commits or rolls back with the refusal, as a request's does under
/// laravel-organization's `row_level_security()`: `rota:expire` records the expiry.
#[tokio::test]
async fn an_answer_that_comes_too_late_is_refused_and_rota_expire_records_it() {
    let cluster = cluster(1).await;
    let (park_road, jordans) = cluster
        .on(0, async || {
            Ok((household("Park Road").await, household("Jordan's").await))
        })
        .await
        .unwrap();
    let (rota, late, in_a_transaction) = cluster
        .on(0, async || {
            let rota = custody(&park_road, &jordans).await?;
            let propose = |from, until| rota.propose(&park_road).swap(from, until, &jordans);
            let late = propose(date(2027, 1, 16), date(2027, 1, 17)).await?;
            let in_a_transaction = propose(date(2027, 1, 23), date(2027, 1, 24))
                .expires_at(instant("2027-01-16T17:00:00Z"))
                .await?;
            Ok((rota, late, in_a_transaction))
        })
        .await
        .unwrap();

    cluster.travel_to("2027-01-16T17:00:00Z");
    let events = cluster.app().scope(async || event::fake()).await;
    cluster
        .on(0, async || {
            assert!(!late.is_open());
            assert!(rota.proposals().open().get().await?.is_empty());
            let expired = |proposal: &Proposal| Error::ProposalExpired {
                proposal: proposal.id,
            };
            assert_eq!(error(late.accept(&jordans).await), expired(&late));
            let refused = db::transaction(async |_| in_a_transaction.decline(&jordans).await).await;
            assert_eq!(error(refused), expired(&in_a_transaction));
            assert_eq!(error(late.withdraw(&park_road).await), expired(&late));

            // Neither changed a thing: each is open in its row, and the version is as it was...
            for proposal in [&late, &in_a_transaction] {
                let stored = rota.proposals().find_or_fail(proposal.id).await?;
                assert_eq!(stored.status, ProposalStatus::Open);
            }
            let proposed = (Action::Proposed, Some(Member::of(&park_road)), 3);
            assert_eq!(last_entry(&rota).await?, proposed);
            events.assert_not_dispatched::<ProposalAnswered>();
            Ok(())
        })
        .await
        .unwrap();

    // ...until the command marks both, as it does every minute
    cluster
        .app()
        .command("rota:expire")
        .await
        .assert_successful()
        .assert_error_output_contains("Proposals expired: 2.");
    cluster
        .on(0, async || {
            assert_eq!(last_entry(&rota).await?, (Action::Expired, None, 5));
            events.assert_dispatched_times::<ProposalAnswered>(2);
            assert_eq!(
                error(late.withdraw(&park_road).await),
                Error::ProposalClosed {
                    proposal: late.id,
                    status: ProposalStatus::Expired
                }
            );
            assert!(
                rota.on(date(2027, 1, 16))
                    .await?
                    .is_some_and(|member| member.is(&park_road))
            );
            Ok(())
        })
        .await
        .unwrap();
}

#[tokio::test]
async fn rota_expire_is_scheduled_every_minute() {
    let cluster = cluster(1).await;
    cluster
        .app()
        .command("schedule:list --json")
        .await
        .assert_successful()
        .assert_output_contains("rota:expire")
        .assert_output_contains("* * * * *");
}
