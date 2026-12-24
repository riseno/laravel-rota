use std::fmt;

use laravel::Enum;
use laravel::db;
use laravel::model::{Model, model, update};
use laravel::str::Uuid;
use laravel::time::Timestamp;
use serde::{Deserialize, Serialize};

use crate::events::ProposalAnswered;
use crate::models::change::{apply, check, label, membership};
use crate::models::history::{self, Action};
use crate::models::rota::{ATTEMPTS, bump, lock};
use crate::{Error, HasRotas, Member, Pattern, Rota, Swap};

/// What a proposal changes: days that go to another member, or a new pattern from a day.
///
/// ```
/// # use laravel::time::civil::date;
/// # use laravel_rota::{Change, Member, Swap};
/// # let jordans = Member::new("household", "2");
/// let change = Change::Swap {
///     swaps: vec![Swap::new(date(2027, 1, 16), date(2027, 1, 17), &jordans)],
/// };
/// ```
///
/// It's stored, and serialized, as `{"kind": "swap", "swaps": [..]}` or
/// `{"kind": "pattern", "pattern": {..}}`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, db::Json)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[non_exhaustive]
pub enum Change {
    /// These days go to these members, a later swap winning over an earlier one.
    Swap { swaps: Vec<Swap> },
    /// This pattern from its start, in place of any that starts on or after it.
    Pattern { pattern: Pattern },
}

impl Change {
    /// The first day it changes.
    #[must_use]
    pub fn starts_on(&self) -> Option<laravel::time::civil::Date> {
        match self {
            Self::Swap { swaps } => swaps.iter().map(|swap| swap.starts_on).min(),
            Self::Pattern { pattern } => pattern.starts_on(),
        }
    }
}

/// Where a proposal stands. Only an `open` one may be answered.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum ProposalStatus {
    /// Waiting for an answer.
    Open,
    /// The other side said yes, and the change is in the rota. A change made straight away is
    /// one that's accepted as it's made.
    Accepted,
    /// The other side said no.
    Declined,
    /// The proposer took it back.
    Withdrawn,
    /// No one answered before it was due to start.
    Expired,
}

impl fmt::Display for ProposalStatus {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::Open => "open",
            Self::Accepted => "accepted",
            Self::Declined => "declined",
            Self::Withdrawn => "withdrawn",
            Self::Expired => "expired",
        })
    }
}

/// A change to a rota that one member proposes and another answers: a swap of days, or a new
/// pattern from a day. A change made straight away, with [`Rota::change`](crate::Rota::change),
/// is a proposal accepted as it's made, so every change has one, and the history points to it.
#[cfg_attr(
    feature = "organization",
    laravel_organization::belongs_to_organization
)]
#[model(table = "rota_proposals")]
#[non_exhaustive]
pub struct Proposal {
    pub id: Uuid,
    #[serde(skip)]
    #[default]
    pub organization_id: i64,
    pub rota_id: Uuid,
    pub status: ProposalStatus,
    pub change: Change,
    /// What the proposer said about it, such as why.
    pub note: Option<String>,
    /// When it expires unanswered: by default, the first handover it changes.
    pub expires_at: Timestamp,
    pub proposed_by_type: String,
    pub proposed_by_id: String,
    pub answered_by_type: Option<String>,
    pub answered_by_id: Option<String>,
    pub answered_at: Option<Timestamp>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

impl Proposal {
    /// Who proposed it.
    #[must_use]
    pub fn proposer(&self) -> Member {
        Member::new(&self.proposed_by_type, &self.proposed_by_id)
    }

    /// Whether `model` proposed it.
    pub fn is_by<M: Model>(&self, model: &M) -> bool {
        self.proposer().is(model)
    }

    /// Who answered it, once someone has: the proposer, for one they withdrew.
    #[must_use]
    pub fn answerer(&self) -> Option<Member> {
        Some(Member::new(
            self.answered_by_type.as_deref()?,
            self.answered_by_id.as_deref()?,
        ))
    }

    /// Whether it may still be answered: open, and not past [`expires_at`](Self::expires_at),
    /// whether or not `rota:expire` has marked it yet.
    ///
    /// ```no_run
    /// # async fn example(proposal: laravel_rota::Proposal) {
    /// if proposal.is_open() { /* show Accept and Decline */ }
    /// # }
    /// ```
    #[must_use]
    pub fn is_open(&self) -> bool {
        self.status == ProposalStatus::Open && Timestamp::from(laravel::now()) < self.expires_at
    }

    /// `by`, a member, says yes: the change goes into the rota as a straight change's does, the
    /// rota takes the next version, and [`RotaChanged`](crate::events::RotaChanged) and
    /// [`ProposalAnswered`] are dispatched. By default anyone but the proposer may, as
    /// [`HasRotas::can_answer`] says.
    ///
    /// ```no_run
    /// # async fn example(proposal: laravel_rota::Proposal, jordans: impl laravel_rota::HasRotas) -> laravel::Result<()> {
    /// let accepted = proposal.accept(&jordans).await?;
    /// # Ok(()) }
    /// ```
    ///
    /// # Errors
    ///
    /// [`Error::NotAMember`], [`Error::NotAllowed`] when `can_answer` says no,
    /// [`Error::ProposalClosed`] for one answered already, [`Error::ProposalExpired`] for one past
    /// [`expires_at`](Self::expires_at), which changes nothing as `rota:expire` marks it, and
    /// [`Error::InPast`] once its first day has gone by in the rota's time zone.
    pub async fn accept<M: HasRotas>(&self, by: &M) -> laravel::Result<Self> {
        answer(self, by, ProposalStatus::Accepted, "accept").await
    }

    /// `by`, a member, says no: nothing in the rota changes but its version, and
    /// [`ProposalAnswered`] is dispatched. By default anyone but the proposer may, as
    /// [`HasRotas::can_answer`] says.
    ///
    /// ```no_run
    /// # async fn example(proposal: laravel_rota::Proposal, jordans: impl laravel_rota::HasRotas) -> laravel::Result<()> {
    /// proposal.decline(&jordans).await?;
    /// # Ok(()) }
    /// ```
    ///
    /// # Errors
    ///
    /// As [`accept`](Self::accept)'s, but [`Error::InPast`].
    pub async fn decline<M: HasRotas>(&self, by: &M) -> laravel::Result<Self> {
        answer(self, by, ProposalStatus::Declined, "decline").await
    }

    /// `by`, its proposer, takes it back: nothing in the rota changes but its version, and
    /// [`ProposalAnswered`] is dispatched. No one else may.
    ///
    /// ```no_run
    /// # async fn example(proposal: laravel_rota::Proposal, park_road: impl laravel_rota::HasRotas) -> laravel::Result<()> {
    /// proposal.withdraw(&park_road).await?;
    /// # Ok(()) }
    /// ```
    ///
    /// # Errors
    ///
    /// As [`decline`](Self::decline)'s, with [`Error::NotAllowed`] for anyone but its proposer.
    pub async fn withdraw<M: HasRotas>(&self, by: &M) -> laravel::Result<Self> {
        answer(self, by, ProposalStatus::Withdrawn, "withdraw").await
    }
}

/// `by`'s answer to `proposal`, `status`, under its rota's lock.
async fn answer<M: HasRotas>(
    proposal: &Proposal,
    by: &M,
    status: ProposalStatus,
    action: &'static str,
) -> laravel::Result<Proposal> {
    let (rota, id, member) = (proposal.rota_id, proposal.id, Member::of(by));
    db::transaction_with_attempts(ATTEMPTS, async |_| {
        let rota = lock(rota).await?;
        let proposal = Proposals::of(rota.id).find_or_fail(id).await?;
        membership(rota.id, &member).await?;
        if proposal.status != ProposalStatus::Open {
            return Err(Error::ProposalClosed {
                proposal: id,
                status: proposal.status,
            }
            .into());
        }
        // Too late: refused with nothing written, so a caller's transaction that rolls back with
        // the refusal, as a request's under row-level security does, loses nothing.
        // `rota:expire` marks it...
        if !proposal.is_open() {
            return Err(Error::ProposalExpired { proposal: id }.into());
        }
        let allowed = match status {
            ProposalStatus::Withdrawn => proposal.proposer() == member,
            _ => by.can_answer(&proposal).await?,
        };
        if !allowed {
            return Err(Error::NotAllowed {
                action,
                proposal: id,
                member: label(&member),
                proposer: label(&proposal.proposer()),
            }
            .into());
        }
        let version = if status == ProposalStatus::Accepted {
            check(&rota, &rota.schedule().await?, &proposal.change)?;
            apply(&rota, &proposal).await?
        } else {
            bump(&rota).await?
        };
        close(&rota, &proposal, status, Some(&member), version).await
    })
    .await
}

/// Marks proposal `id` of `rota` expired if it's open past its expiry, under the rota's lock, as
/// `rota:expire` does: whether it did.
pub(crate) async fn expire(rota: Uuid, id: Uuid) -> laravel::Result<bool> {
    db::transaction_with_attempts(ATTEMPTS, async |_| {
        let rota = lock(rota).await?;
        let proposal = Proposals::of(rota.id).find_or_fail(id).await?;
        if proposal.status != ProposalStatus::Open || proposal.is_open() {
            return Ok(false);
        }
        let version = bump(&rota).await?;
        close(&rota, &proposal, ProposalStatus::Expired, None, version).await?;
        Ok(true)
    })
    .await
}

/// Closes the locked rota's `proposal` as `status`, answered by `by`, `None` for an expiry, at
/// the rota's `version`: its row, a line of history and [`ProposalAnswered`].
async fn close(
    rota: &Rota,
    proposal: &Proposal,
    status: ProposalStatus,
    by: Option<&Member>,
    version: i64,
) -> laravel::Result<Proposal> {
    let now: Timestamp = laravel::now().into();
    update!(Proposal::in_organization()?.filter(Proposal::id.eq(proposal.id)) {
        status,
        answered_by_type: by.map(|by| by.member_type.clone()),
        answered_by_id: by.map(|by| by.member_id.clone()),
        answered_at: Some(now),
    })
    .await?;
    let action = match status {
        ProposalStatus::Open => Action::Proposed,
        ProposalStatus::Accepted => Action::Accepted,
        ProposalStatus::Declined => Action::Declined,
        ProposalStatus::Withdrawn => Action::Withdrawn,
        ProposalStatus::Expired => Action::Expired,
    };
    history::record(rota.id, Some(proposal.id), action, by, version).await?;
    ProposalAnswered {
        organization_id: rota.organization_id,
        rota_id: rota.id,
        proposal_id: proposal.id,
        status,
    }
    .dispatch()
    .await?;
    Proposals::of(rota.id).find_or_fail(proposal.id).await
}

impl Rota {
    /// Its proposals, the latest first: every change has one, a straight change too. Narrow them
    /// with [`open`](Proposals::open), for those waiting for an answer.
    ///
    /// ```no_run
    /// # async fn example(rota: laravel_rota::Rota, id: laravel::str::Uuid) -> laravel::Result<()> {
    /// let waiting = rota.proposals().open().get().await?;
    /// let proposal = rota.proposals().find_or_fail(id).await?;   // a 404 for another rota's
    /// # Ok(()) }
    /// ```
    pub fn proposals(&self) -> Proposals {
        Proposals::of(self.id)
    }
}

/// A rota's proposals, which [`Rota::proposals`] returns, the latest first: narrow them, then
/// [`get`](Self::get) them, or find one with [`find_or_fail`](Self::find_or_fail).
#[derive(Clone, Debug)]
#[must_use = "proposals are read with get or find_or_fail"]
pub struct Proposals {
    rota: Uuid,
    open: bool,
    limit: Option<u64>,
}

impl Proposals {
    pub(crate) fn of(rota: Uuid) -> Self {
        Self {
            rota,
            open: false,
            limit: None,
        }
    }

    /// Only those that may still be answered, as [`Proposal::is_open`] says.
    ///
    /// ```no_run
    /// # async fn example(rota: laravel_rota::Rota) -> laravel::Result<()> {
    /// let waiting = rota.proposals().open().get().await?;
    /// # Ok(()) }
    /// ```
    pub fn open(mut self) -> Self {
        self.open = true;
        self
    }

    /// At most `count` of them.
    ///
    /// ```no_run
    /// # async fn example(rota: laravel_rota::Rota) -> laravel::Result<()> {
    /// let recent = rota.proposals().limit(20).get().await?;
    /// # Ok(()) }
    /// ```
    pub fn limit(mut self, count: u64) -> Self {
        self.limit = Some(count);
        self
    }

    /// The first of them, the latest: `None` for none.
    ///
    /// ```no_run
    /// # async fn example(rota: laravel_rota::Rota) -> laravel::Result<()> {
    /// let waiting = rota.proposals().open().first().await?;
    /// # Ok(()) }
    /// ```
    ///
    /// # Errors
    ///
    /// As [`get`](Self::get)'s.
    pub async fn first(self) -> laravel::Result<Option<Proposal>> {
        Ok(self.limit(1).get().await?.pop())
    }

    /// The proposal `id` of the rota, or [`Error::ProposalNotFound`], a `404`: where a route that
    /// answers one starts.
    ///
    /// ```no_run
    /// # async fn example(rota: laravel_rota::Rota, id: laravel::str::Uuid, jordans: impl laravel_rota::HasRotas) -> laravel::Result<()> {
    /// rota.proposals().find_or_fail(id).await?.accept(&jordans).await?;
    /// # Ok(()) }
    /// ```
    ///
    /// # Errors
    ///
    /// [`Error::ProposalNotFound`], and [`get`](Self::get)'s.
    pub async fn find_or_fail(self, id: Uuid) -> laravel::Result<Proposal> {
        self.query()?
            .filter(Proposal::id.eq(id))
            .first()
            .await?
            .ok_or_else(|| Error::ProposalNotFound { proposal: id }.into())
    }

    /// The proposals.
    ///
    /// # Errors
    ///
    /// When the database can't be read, and with the `organization` feature, when no
    /// organization is current.
    pub async fn get(self) -> laravel::Result<Vec<Proposal>> {
        let mut query = self.query()?;
        if let Some(limit) = self.limit {
            query = query.limit(limit);
        }
        query.get().await
    }

    fn query(&self) -> laravel::Result<db::Builder<Proposal>> {
        let mut query = Proposal::in_organization()?.filter(Proposal::rota_id.eq(self.rota));
        if self.open {
            let now: Timestamp = laravel::now().into();
            query = query
                .filter(Proposal::status.eq(ProposalStatus::Open) & Proposal::expires_at.gt(now));
        }
        Ok(query
            .order_by(Proposal::created_at.desc())
            .order_by(Proposal::id.desc()))
    }
}
