use std::future::{Future, IntoFuture};
use std::pin::Pin;

use laravel::db;
use laravel::model::create;
use laravel::str::Uuid;
use laravel::time::Timestamp;
use laravel::time::civil::Date;

use crate::events::RotaChanged;
use crate::models::history::{self, Action};
use crate::models::rota::{ATTEMPTS, add_members, bump, lock, set_pattern};
use crate::models::rows::SwapRow;
use crate::schedule::Schedule;
use crate::{Change, Error, Member, Pattern, Proposal, ProposalStatus, Rota, Swap};

/// A change on its way, which [`Rota::change`] returns: days to swap or a new pattern. Await it
/// to make it.
#[derive(Clone, Debug)]
#[must_use = "a change is made when it's awaited"]
pub struct PendingChange {
    rota: Uuid,
    by: Member,
    swaps: Vec<Swap>,
    pattern: Option<Pattern>,
}

impl PendingChange {
    pub(crate) fn new(rota: Uuid, by: Member) -> Self {
        Self {
            rota,
            by,
            swaps: Vec::new(),
            pattern: None,
        }
    }

    /// `from` to `until`, both included, go to `to`. Call it again for more days, such as the
    /// weekend given back in a trade.
    ///
    /// ```no_run
    /// # use laravel::time::civil::date;
    /// # async fn example(rota: laravel_rota::Rota, lead: impl laravel_rota::HasRotas, sam: impl laravel_rota::HasRotas, kim: impl laravel_rota::HasRotas) -> laravel::Result<()> {
    /// rota.change(&lead)
    ///     .swap(date(2027, 1, 16), date(2027, 1, 17), &sam)
    ///     .swap(date(2027, 1, 23), date(2027, 1, 24), &kim)
    ///     .await?;
    /// # Ok(()) }
    /// ```
    pub fn swap(mut self, from: Date, until: Date, to: impl Into<Member>) -> Self {
        self.swaps.push(Swap::new(from, until, to));
        self
    }

    /// A new pattern from its start, in place of any that starts on or after it. The days
    /// before keep the pattern they had.
    ///
    /// ```no_run
    /// # use laravel::time::civil::date;
    /// # use laravel_rota::{HasRotas, Member, Pattern, Rota};
    /// # async fn example(rota: Rota, lead: impl HasRotas, sam: impl HasRotas, kim: impl HasRotas) -> laravel::Result<()> {
    /// let pattern = Pattern::cycle([Member::of(&sam), Member::of(&kim)]).starting(date(2027, 2, 1));
    /// rota.change(&lead).pattern(pattern).await?;
    /// # Ok(()) }
    /// ```
    pub fn pattern(mut self, pattern: Pattern) -> Self {
        self.pattern = Some(pattern);
        self
    }

    /// The change it holds: swaps or a pattern, each valid.
    pub(crate) fn into_change(self) -> Result<Change, Error> {
        match (self.swaps.is_empty(), self.pattern) {
            (false, None) => {
                for swap in &self.swaps {
                    swap.check()?;
                }
                Ok(Change::Swap { swaps: self.swaps })
            }
            (true, Some(pattern)) => {
                pattern.check()?;
                Ok(Change::Pattern { pattern })
            }
            _ => Err(Error::EmptyChange),
        }
    }

    async fn make(self) -> laravel::Result<Proposal> {
        let (rota, by) = (self.rota, self.by.clone());
        let change = self.into_change()?;
        db::transaction_with_attempts(ATTEMPTS, async |_| {
            let rota = lock(rota).await?;
            let schedule = rota.schedule().await?;
            check(&rota, &schedule, &change)?;
            let now: Timestamp = laravel::now().into();
            let proposal = create!(Proposal {
                id: laravel::str::uuid7(),
                rota_id: rota.id,
                status: ProposalStatus::Accepted,
                change: change.clone(),
                expires_at: now,
                proposed_by_type: &by.member_type,
                proposed_by_id: &by.member_id,
                answered_by_type: Some(by.member_type.clone()),
                answered_by_id: Some(by.member_id.clone()),
                answered_at: Some(now),
            })
            .await?;
            let version = apply(&rota, &proposal).await?;
            history::record(
                rota.id,
                Some(proposal.id),
                Action::Changed,
                Some(&by),
                version,
            )
            .await?;
            Ok(proposal)
        })
        .await
    }
}

impl IntoFuture for PendingChange {
    type Output = laravel::Result<Proposal>;
    type IntoFuture = Pin<Box<dyn Future<Output = Self::Output> + Send>>;

    fn into_future(self) -> Self::IntoFuture {
        Box::pin(self.make())
    }
}

/// Why `change` can't be made to `rota` now: it starts before today in the rota's zone, or it
/// swaps days before the first pattern starts.
pub(crate) fn check(rota: &Rota, schedule: &Schedule, change: &Change) -> laravel::Result<()> {
    let today = laravel::now().with_time_zone(rota.zone()?).date();
    if let Some(day) = change.starts_on().filter(|day| *day < today) {
        return Err(Error::InPast { day }.into());
    }
    if let Change::Swap { swaps } = change {
        let first = schedule.starts_on();
        if let Some(swap) = swaps
            .iter()
            .find(|swap| first.is_none_or(|first| swap.starts_on < first))
        {
            return Err(Error::InvalidSwap {
                reason: format!(
                    "{} is before the rota's first pattern starts",
                    swap.starts_on
                ),
            }
            .into());
        }
    }
    Ok(())
}

/// Puts `proposal`'s change in the locked rota and takes its next version: for a straight change
/// and an accepted proposal alike.
pub(crate) async fn apply(rota: &Rota, proposal: &Proposal) -> laravel::Result<i64> {
    match &proposal.change {
        Change::Swap { swaps } => {
            for swap in swaps {
                create!(SwapRow {
                    rota_id: rota.id,
                    proposal_id: proposal.id,
                    starts_on: swap.starts_on,
                    ends_on: swap.ends_on,
                    member_type: &swap.member.member_type,
                    member_id: &swap.member.member_id,
                })
                .await?;
            }
            let members: Vec<Member> = swaps.iter().map(|swap| swap.member.clone()).collect();
            add_members(rota.id, &members).await?;
        }
        Change::Pattern { pattern } => set_pattern(rota.id, Some(proposal.id), pattern).await?,
    }
    let version = bump(rota).await?;
    RotaChanged {
        organization_id: rota.organization_id,
        rota_id: rota.id,
        proposal_id: proposal.id,
        version,
    }
    .dispatch()
    .await?;
    Ok(version)
}
