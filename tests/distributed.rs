//! Many servers changing one rota at once: every change takes the rota's lock, so its versions are
//! unique and gap-free whichever server makes them, no swap is lost, and the last to commit wins
//! the days it shares. Of two answers to one proposal, or two proposals of one day, one wins and
//! the other is refused, and retries of one ID make one proposal.

mod common;

use common::{Household, cluster, error, household};
use laravel::testing::prelude::*;
use laravel::time::ToSpan;
use laravel::time::civil::{Date, date};
use laravel_rota::prelude::*;
use laravel_rota::{Action, Change};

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

    // 24 swaps, each of a day of its own to C, who isn't a member, and of the shared day, and 6 new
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
            let history = rota.history().get().await?;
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
            // ...each pattern replaced the one before it, and each member joined once: C has days
            // and no say.
            assert!(
                rota.on(date(2027, 2, 8))
                    .await?
                    .is_some_and(|member| member.is(&a))
            );
            assert_eq!(rota.members().await?, [Member::of(&a), Member::of(&b)]);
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

/// A rota of A and B, week on, week off from Monday 4 January 2027, with C a member too.
async fn shared() -> laravel::Result<(Rota, Household, Household, Household)> {
    let (a, b, c) = (
        household("A").await,
        household("B").await,
        household("C").await,
    );
    let rota = Rota::create()
        .members([&a, &b, &c])
        .pattern(Pattern::week_on_week_off(&a, &b).starting(date(2027, 1, 4)))
        .await?;
    Ok((rota, a, b, c))
}

/// [`shared`], with A's open proposal to give B the weekend of the 9th, A's week.
async fn proposed() -> laravel::Result<(Rota, Proposal, Household, Household, Household)> {
    let (rota, a, b, c) = shared().await?;
    let proposal = rota
        .propose(&a)
        .swap(date(2027, 1, 9), date(2027, 1, 10), &b)
        .await?;
    Ok((rota, proposal, a, b, c))
}

/// Of two results at once, the one that won, and the package's error the other had.
fn won(results: Vec<laravel::Result<Proposal>>) -> (Proposal, Error) {
    let [first, second]: [_; 2] = results.try_into().expect("two results");
    match (first, second) {
        (Ok(won), lost) | (lost, Ok(won)) => (won, error(lost)),
        (first, second) => panic!("neither won: {first:?}, {second:?}"),
    }
}

/// The rota as it is now, and what its history says happened.
async fn now(rota: &Rota) -> laravel::Result<(Rota, Vec<Action>)> {
    let rota = Rota::find_in_organization(rota.id)
        .await?
        .expect("the rota");
    let history = rota.history().get().await?;
    let actions = history.iter().map(|entry| entry.action).collect();
    Ok((rota, actions))
}

#[tokio::test]
async fn two_accepts_on_two_servers_at_once_put_the_change_in_once() {
    let cluster = cluster(2).await;
    let (rota, proposal, _, b, c) = cluster.on(0, proposed).await.unwrap();

    let results = cluster
        .race(2, |i| {
            let (proposal, by) = (proposal.clone(), if i == 0 { b.clone() } else { c.clone() });
            Box::pin(async move { proposal.accept(&by).await })
        })
        .await;
    let (accepted, closed) = won(results);
    assert_eq!(accepted.status, ProposalStatus::Accepted);
    assert_eq!(
        closed,
        Error::ProposalClosed {
            proposal: proposal.id,
            status: ProposalStatus::Accepted
        }
    );

    cluster
        .on(1, async || {
            let (rota, actions) = now(&rota).await?;
            assert_eq!(rota.version, 3);
            assert_eq!(
                actions,
                [Action::Created, Action::Proposed, Action::Accepted]
            );
            assert_eq!(rota.swaps().await?.len(), 1, "put in once");
            Ok(())
        })
        .await
        .unwrap();
}

#[tokio::test]
async fn an_accept_and_a_withdrawal_at_once_end_as_the_first_to_commit() {
    let cluster = cluster(2).await;
    let (rota, proposal, a, b, _) = cluster.on(0, proposed).await.unwrap();

    let results = cluster
        .race(2, |i| {
            let (proposal, a, b) = (proposal.clone(), a.clone(), b.clone());
            Box::pin(async move {
                if i == 0 {
                    proposal.accept(&b).await
                } else {
                    proposal.withdraw(&a).await
                }
            })
        })
        .await;
    let (first, closed) = won(results);
    assert_eq!(
        closed,
        Error::ProposalClosed {
            proposal: proposal.id,
            status: first.status
        }
    );

    cluster
        .on(1, async || {
            let (rota, actions) = now(&rota).await?;
            let answer = match first.status {
                ProposalStatus::Accepted => Action::Accepted,
                _ => Action::Withdrawn,
            };
            assert_eq!(rota.version, 3);
            assert_eq!(actions, [Action::Created, Action::Proposed, answer]);
            let weekend = if answer == Action::Accepted { &b } else { &a };
            assert!(
                rota.on(date(2027, 1, 9))
                    .await?
                    .is_some_and(|member| member.is(weekend))
            );
            Ok(())
        })
        .await
        .unwrap();
}

#[tokio::test]
async fn proposals_of_one_day_from_two_servers_at_once_leave_one_open() {
    let cluster = cluster(2).await;
    let (rota, a, b, c) = cluster.on(0, shared).await.unwrap();

    let results = cluster
        .race(2, |i| {
            let (rota, by, c) = (
                rota.clone(),
                if i == 0 { a.clone() } else { b.clone() },
                c.clone(),
            );
            let day = date(2027, 1, 9 + i8::try_from(i).expect("a day"));
            Box::pin(async move { rota.propose(&by).swap(day, date(2027, 1, 10), &c).await })
        })
        .await;
    let (open, refused) = won(results);
    assert_eq!(refused, Error::Overlaps { proposal: open.id });

    cluster
        .on(1, async || {
            let (rota, actions) = now(&rota).await?;
            assert_eq!(rota.version, 2);
            assert_eq!(actions, [Action::Created, Action::Proposed]);
            let waiting = rota.proposals().open().get().await?;
            assert_eq!(waiting.iter().map(|p| p.id).collect::<Vec<_>>(), [open.id]);
            Ok(())
        })
        .await
        .unwrap();
}

#[tokio::test]
async fn an_accept_as_rota_expire_runs_on_another_server_records_the_expiry_once() {
    let cluster = cluster(2).await;
    let (rota, proposal, _, b, _) = cluster.on(0, proposed).await.unwrap();
    assert_eq!(proposal.expires_at, common::instant("2027-01-09T00:00:00Z"));

    cluster.travel_to("2027-01-09T00:00:00Z");
    let (accepted, expired) = tokio::join!(
        cluster.on(0, async || proposal.accept(&b).await),
        cluster.apps[1].command("rota:expire"),
    );
    expired.assert_successful();
    let refused = error(accepted);
    assert!(
        matches!(
            refused,
            Error::ProposalExpired { .. }
                | Error::ProposalClosed {
                    status: ProposalStatus::Expired,
                    ..
                }
        ),
        "{refused:?}"
    );

    cluster
        .on(1, async || {
            let (rota, actions) = now(&rota).await?;
            assert_eq!(rota.version, 3);
            assert_eq!(
                actions,
                [Action::Created, Action::Proposed, Action::Expired]
            );
            assert!(rota.swaps().await?.is_empty());
            Ok(())
        })
        .await
        .unwrap();
}

/// Retries of one ID from two servers at once: those to its rota return the one proposal, as
/// each waits for the rota's lock behind the first, and the same ID sent to another rota at the
/// same moment is refused, whether it sees the first proposal or the database refuses its insert.
#[tokio::test]
async fn retries_of_one_id_on_two_servers_at_once_make_one_proposal() {
    let cluster = cluster(2).await;
    let (ours, theirs, a, b) = cluster
        .on(0, async || {
            let (a, b) = (household("A").await, household("B").await);
            let pattern = || Pattern::week_on_week_off(&a, &b).starting(date(2027, 1, 4));
            let ours = Rota::create().pattern(pattern()).await?;
            let theirs = Rota::create().pattern(pattern()).await?;
            Ok((ours, theirs, a, b))
        })
        .await
        .unwrap();
    let id = laravel::str::uuid7();
    // Tries 0 and 1, 4 and 5 to one rota, the rest to the other, each pair on both servers...
    let rota = |i: usize| if i % 4 < 2 { &ours } else { &theirs };

    let results = cluster
        .race(8, |i| {
            let (rota, a, b) = (rota(i).clone(), a.clone(), b.clone());
            Box::pin(async move {
                rota.propose(&a)
                    .swap(date(2027, 1, 9), date(2027, 1, 10), &b)
                    .id(id)
                    .await
            })
        })
        .await;
    let made = results
        .iter()
        .find_map(|result| result.as_ref().ok().map(|proposal| proposal.rota_id))
        .expect("one rota has it");
    for (i, result) in results.into_iter().enumerate() {
        if rota(i).id == made {
            let proposal = result.expect("a retry");
            assert_eq!((proposal.id, proposal.status), (id, ProposalStatus::Open));
        } else {
            assert_eq!(error(result), Error::IdTaken { id }, "try {i}");
        }
    }

    cluster
        .on(1, async || {
            for rota in [&ours, &theirs] {
                let (rota, actions) = now(rota).await?;
                let proposals = rota.proposals().get().await?;
                if rota.id == made {
                    assert_eq!((rota.version, proposals.len()), (2, 1));
                    assert_eq!(actions, [Action::Created, Action::Proposed]);
                } else {
                    assert_eq!((rota.version, proposals.len()), (1, 0));
                }
            }
            Ok(())
        })
        .await
        .unwrap();
}

/// Retries of one rota's create, with its ID, on two servers at once: one rota, made once.
#[tokio::test]
async fn retries_of_one_create_on_two_servers_at_once_make_one_rota() {
    let cluster = cluster(2).await;
    let (a, b) = cluster
        .on(0, async || Ok((household("A").await, household("B").await)))
        .await
        .unwrap();
    let id = laravel::str::uuid7();

    let results = cluster
        .race(6, |_| {
            let (a, b) = (a.clone(), b.clone());
            Box::pin(async move { Rota::create().id(id).by(&a).members([&a, &b]).await })
        })
        .await;
    for result in results {
        assert_eq!(result.expect("a retry").id, id);
    }

    cluster
        .on(1, async || {
            let rotas = a.rotas().get().await?;
            assert_eq!(rotas.iter().map(|rota| rota.id).collect::<Vec<_>>(), [id]);
            let (rota, actions) = now(&rotas[0]).await?;
            assert_eq!((rota.version, actions), (1, vec![Action::Created]));
            assert_eq!(rota.members().await?, [Member::of(&a), Member::of(&b)]);
            Ok(())
        })
        .await
        .unwrap();
}
