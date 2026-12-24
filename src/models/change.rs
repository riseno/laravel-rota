use std::future::{Future, IntoFuture};
use std::pin::Pin;

use laravel::db;
use laravel::model::create;
use laravel::str::Uuid;
use laravel::time::Timestamp;
use laravel::time::civil::Date;

use crate::events::{ProposalMade, RotaChanged};
use crate::models::history::{self, Action};
use crate::models::proposal::Proposals;
use crate::models::rota::{ATTEMPTS, bump, is_member, lock, set_pattern};
use crate::models::rows::SwapRow;
use crate::schedule::Schedule;
use crate::{Change, Error, HasRotas, Member, Pattern, Proposal, ProposalStatus, Rota, Swap};

impl Rota {
    /// Start a change that `by`, a member, proposes, for another member to
    /// [`accept`](Proposal::accept) or [`decline`](Proposal::decline): days to swap or a new
    /// pattern. Await it for its [`Proposal`], open until the handover of its first day.
    ///
    /// ```no_run
    /// # use laravel::time::civil::date;
    /// # async fn example(rota: laravel_rota::Rota, park_road: impl laravel_rota::HasRotas, jordans: impl laravel_rota::HasRotas) -> laravel::Result<()> {
    /// let proposal = rota
    ///     .propose(&park_road)
    ///     .swap(date(2027, 1, 16), date(2027, 1, 17), &jordans)    // these days go to Jordan's
    ///     .swap(date(2027, 1, 23), date(2027, 1, 24), &park_road)  // and these back: one answer
    ///     .note("Grandma's birthday")
    ///     .await?;
    /// # Ok(()) }
    /// ```
    pub fn propose<M: HasRotas>(&self, by: &M) -> PendingChange {
        PendingChange {
            propose: true,
            ..PendingChange::new(self.id, Member::of(by))
        }
    }
}

/// A change on its way, which [`Rota::change`] and [`Rota::propose`] return: days to swap or a
/// new pattern. Await it to make it, or to propose it.
#[derive(Clone, Debug)]
#[must_use = "a change is made when it's awaited"]
pub struct PendingChange {
    rota: Uuid,
    by: Member,
    swaps: Vec<Swap>,
    pattern: Option<Pattern>,
    /// Whether it waits for another member's answer, rather than being made straight away.
    propose: bool,
    note: Option<String>,
    id: Option<Uuid>,
    expires_at: Option<Timestamp>,
}

impl PendingChange {
    pub(crate) fn new(rota: Uuid, by: Member) -> Self {
        Self {
            rota,
            by,
            swaps: Vec::new(),
            pattern: None,
            propose: false,
            note: None,
            id: None,
            expires_at: None,
        }
    }

    /// `from` to `until`, both included, go to `to`. Call it again for more days, such as the
    /// weekend given back in a trade. A swap gives days, not membership: `to` may be someone
    /// outside the rota, such as a grandparent, who has the days and no say in its changes.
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

    /// What its proposer says about it, such as why, kept as the proposal's
    /// [`note`](Proposal::note).
    ///
    /// ```no_run
    /// # use laravel::time::civil::date;
    /// # async fn example(rota: laravel_rota::Rota, park_road: impl laravel_rota::HasRotas, jordans: impl laravel_rota::HasRotas) -> laravel::Result<()> {
    /// rota.propose(&park_road)
    ///     .swap(date(2027, 1, 16), date(2027, 1, 17), &jordans)
    ///     .note("Grandma's birthday")
    ///     .await?;
    /// # Ok(()) }
    /// ```
    pub fn note(mut self, note: impl Into<String>) -> Self {
        self.note = Some(note.into());
        self
    }

    /// The client's own ID for it, a new UUID for each change: a retry with the same ID, from
    /// the same member to the same rota, returns what the first try made, whatever it's become
    /// since, rather than making it twice. Anyone else's is refused with [`Error::IdTaken`].
    ///
    /// ```no_run
    /// # use laravel::time::civil::date;
    /// # async fn example(rota: laravel_rota::Rota, park_road: impl laravel_rota::HasRotas, jordans: impl laravel_rota::HasRotas, client_id: laravel::str::Uuid) -> laravel::Result<()> {
    /// let proposal = rota
    ///     .propose(&park_road)
    ///     .swap(date(2027, 1, 16), date(2027, 1, 17), &jordans)
    ///     .id(client_id)
    ///     .await?;
    /// # Ok(()) }
    /// ```
    pub fn id(mut self, id: Uuid) -> Self {
        self.id = Some(id);
        self
    }

    /// When a proposal expires unanswered, if that's sooner than its default, the handover of
    /// its first day. A later time keeps the default, and a change made straight away has
    /// nothing to expire.
    ///
    /// ```no_run
    /// # use laravel::time::ToSpan;
    /// # use laravel::time::civil::date;
    /// # async fn example(rota: laravel_rota::Rota, park_road: impl laravel_rota::HasRotas, jordans: impl laravel_rota::HasRotas) -> laravel::Result<()> {
    /// rota.propose(&park_road)
    ///     .swap(date(2027, 1, 16), date(2027, 1, 17), &jordans)
    ///     .expires_at(laravel::now().checked_add(2.days())?)
    ///     .await?;
    /// # Ok(()) }
    /// ```
    pub fn expires_at(mut self, at: impl Into<Timestamp>) -> Self {
        self.expires_at = Some(at.into());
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
        let id = self.id.unwrap_or_else(laravel::str::uuid7);
        let (rota, by, propose) = (self.rota, self.by.clone(), self.propose);
        let (note, expires_at) = (self.note.clone(), self.expires_at);
        let change = self.into_change()?;
        let made = db::transaction_with_attempts(ATTEMPTS, async |_| {
            let rota = lock(rota).await?;
            // A retry that waited for the lock behind its first try...
            if Proposal::in_organization()?
                .filter(Proposal::id.eq(id))
                .exists()
                .await?
            {
                return Ok(None);
            }
            membership(rota.id, &by).await?;
            let schedule = rota.schedule().await?;
            check(&rota, &schedule, &change)?;
            let now: Timestamp = laravel::now().into();
            if !propose {
                let proposal = create!(Proposal {
                    id,
                    rota_id: rota.id,
                    status: ProposalStatus::Accepted,
                    change: change.clone(),
                    note: note.clone(),
                    expires_at: now,
                    proposed_by_type: &by.member_type,
                    proposed_by_id: &by.member_id,
                    answered_by_type: Some(by.member_type.clone()),
                    answered_by_id: Some(by.member_id.clone()),
                    answered_at: Some(now),
                })
                .await?;
                let version = apply(&rota, &proposal).await?;
                history::record(rota.id, Some(id), Action::Changed, Some(&by), version).await?;
                return Ok(Some(proposal));
            }

            let Some(day) = change.starts_on() else {
                return Err(Error::EmptyChange.into());
            };
            // Open until the handover of its first day, or sooner if asked; one that no one could
            // answer in time, such as today's after today's handover, is too late...
            let first = handover(&rota, &schedule, &change, day)?;
            let Some(expires_at) = first
                .map(|first| expires_at.map_or(first, |at| at.min(first)))
                .filter(|at| *at > now)
            else {
                return Err(Error::InPast { day }.into());
            };
            overlaps(rota.id, &change).await?;
            let proposal = create!(Proposal {
                id,
                rota_id: rota.id,
                status: ProposalStatus::Open,
                change: change.clone(),
                note: note.clone(),
                expires_at,
                proposed_by_type: &by.member_type,
                proposed_by_id: &by.member_id,
            })
            .await?;
            let version = bump(&rota).await?;
            history::record(rota.id, Some(id), Action::Proposed, Some(&by), version).await?;
            ProposalMade {
                organization_id: rota.organization_id,
                rota_id: rota.id,
                proposal_id: id,
            }
            .dispatch()
            .await?;
            Ok(Some(proposal))
        })
        .await;
        match made {
            Ok(Some(proposal)) => Ok(proposal),
            // Made already, by an earlier try on this server or another, or it's someone else's
            // ID...
            Ok(None) => made_already(id, rota, &by).await,
            Err(error) if db::is_unique_violation(&error) => made_already(id, rota, &by).await,
            Err(error) => Err(error),
        }
    }
}

impl IntoFuture for PendingChange {
    type Output = laravel::Result<Proposal>;
    type IntoFuture = Pin<Box<dyn Future<Output = Self::Output> + Send>>;

    fn into_future(self) -> Self::IntoFuture {
        Box::pin(self.make())
    }
}

/// The change `id`, when `by` made it in `rota` before: a retry. Another's is refused.
async fn made_already(id: Uuid, rota: Uuid, by: &Member) -> laravel::Result<Proposal> {
    let made = Proposal::in_organization()?
        .filter(Proposal::id.eq(id))
        .first()
        .await?;
    match made {
        Some(proposal) if proposal.rota_id == rota && proposal.proposer() == *by => Ok(proposal),
        _ => Err(Error::IdTaken { id }.into()),
    }
}

/// When `day`'s member takes over under `change`: the handover of a swap's first day, or a new
/// pattern's own on its start.
fn handover(
    rota: &Rota,
    schedule: &Schedule,
    change: &Change,
    day: Date,
) -> laravel::Result<Option<Timestamp>> {
    Ok(match change {
        Change::Swap { .. } => schedule.handover(day),
        Change::Pattern { pattern } => rota
            .zone()?
            .to_timestamp(day.to_datetime(pattern.handover_time(day)))
            .ok(),
    })
}

/// Refuses a proposal of `change` that shares days with an open swap proposal of the rota, or is
/// a new pattern while another one is open. Accepted swaps don't count: a later one wins on the
/// days they share.
async fn overlaps(rota: Uuid, change: &Change) -> laravel::Result<()> {
    let open = Proposals::of(rota).open().get().await?;
    let shared = open.iter().find(|open| match (change, &open.change) {
        (Change::Swap { swaps }, Change::Swap { swaps: theirs }) => swaps.iter().any(|swap| {
            theirs
                .iter()
                .any(|their| swap.starts_on <= their.ends_on && their.starts_on <= swap.ends_on)
        }),
        (Change::Pattern { .. }, Change::Pattern { .. }) => true,
        _ => false,
    });
    match shared {
        Some(open) => Err(Error::Overlaps { proposal: open.id }.into()),
        None => Ok(()),
    }
}

/// Refuses `member` unless they're in `rota`.
pub(crate) async fn membership(rota: Uuid, member: &Member) -> laravel::Result<()> {
    if !is_member(rota, member).await? {
        return Err(Error::NotAMember {
            rota,
            member: label(member),
        }
        .into());
    }
    Ok(())
}

/// How an error names `member`: its morph name and key, such as `household 7`.
pub(crate) fn label(member: &Member) -> String {
    format!("{} {}", member.member_type, member.member_id)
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
            let (reason, next) = match first {
                Some(first) => (
                    format!(
                        "{} is before the rota's first pattern starts, on {first}",
                        swap.starts_on
                    ),
                    format!("start it on or after {first}"),
                ),
                None => (
                    "the rota has no pattern yet".to_owned(),
                    "give it one with .pattern(..) first, then swap days from its start".to_owned(),
                ),
            };
            return Err(Error::InvalidSwap { reason, next }.into());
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
