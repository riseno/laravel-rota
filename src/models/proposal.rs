use std::fmt;

use laravel::Enum;
use laravel::db;
use laravel::model::{Model, model};
use laravel::str::Uuid;
use laravel::time::Timestamp;
use serde::{Deserialize, Serialize};

use crate::{Member, Pattern, Swap};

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
}
