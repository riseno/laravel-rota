use laravel::errors::Status;
use laravel::str::Uuid;
use laravel::time::civil::Date;

use crate::ProposalStatus;

/// Why a rota call was refused. Its `Display` is a short message a client may see, such as
/// `Rota not found`; [`code`](Self::code) is a stable name to match on, and [`hint`](Self::hint)
/// says what to do next, for the developer.
///
/// The package's async calls return a `laravel::Error` that carries it, so a handler that returns
/// it with `?` answers its status: `403` for someone who isn't a member or may not answer, `404`
/// for a rota or proposal that isn't there, `409` for a proposal that's answered, expired or in
/// the way, and `422` for a rota or change that can't be made. A JSON request gets
/// `{"message": "Rota not found", "code": "rota.not_found"}`, and the hint as `"hint"` while
/// `APP_DEBUG` is on. [`Error::from_laravel`] gets it back to match on:
///
/// ```no_run
/// use laravel::time::civil::date;
/// use laravel_rota::prelude::*;
///
/// # async fn example(rota: Rota, lead: impl HasRotas, sam: impl HasRotas) -> laravel::Result<()> {
/// match rota.change(&lead).swap(date(2027, 1, 16), date(2027, 1, 17), &sam).await {
///     Ok(_) => { /* tell Sam */ }
///     Err(error) if matches!(Error::from_laravel(&error), Some(Error::InPast { .. })) => { /* say it's too late */ }
///     Err(error) => return Err(error),
/// }
/// # Ok(()) }
/// ```
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error, Status)]
#[non_exhaustive]
pub enum Error {
    /// No rota has the ID in the current organization, or none the member is in, when it was
    /// looked up through [`HasRotas::rotas`](crate::HasRotas).
    #[error("Rota not found")]
    #[status(404)]
    RotaNotFound { rota: Uuid },

    /// No proposal has the ID in the rota.
    #[error("Proposal not found")]
    #[status(404)]
    ProposalNotFound { proposal: Uuid },

    /// Proposing, answering, changing, renaming or deleting needs a member of the rota.
    #[error("Not a member of this rota")]
    #[status(403)]
    NotAMember { rota: Uuid, member: String },

    /// The member may not answer the proposal: by default, the one who proposed it may only
    /// withdraw it, and only they may.
    #[error("You may not {action} this proposal")]
    #[status(403)]
    NotAllowed {
        action: &'static str,
        proposal: Uuid,
        member: String,
    },

    /// The proposal was answered already, or withdrawn.
    #[error("This proposal is {status}")]
    #[status(409)]
    ProposalClosed {
        proposal: Uuid,
        status: ProposalStatus,
    },

    /// The proposal wasn't answered before it was due to start.
    #[error("This proposal has expired")]
    #[status(409)]
    ProposalExpired { proposal: Uuid },

    /// The change shares days with a proposal that's still open: answer or withdraw that first.
    #[error("These days are in another open proposal")]
    #[status(409)]
    Overlaps { proposal: Uuid },

    /// A client's ID names a proposal someone else made, or another rota's. Nothing changed.
    #[error("This ID is taken")]
    #[status(409)]
    IdTaken { id: Uuid },

    /// The time zone isn't one the time zone database knows, such as `Europe/London`.
    #[error("Unknown time zone")]
    #[status(422)]
    InvalidTimeZone { time_zone: String },

    /// The pattern can't be saved.
    #[error("This pattern can't be used: {reason}")]
    #[status(422)]
    InvalidPattern { reason: String },

    /// The swap can't be made.
    #[error("This swap can't be made: {reason}")]
    #[status(422)]
    InvalidSwap { reason: String },

    /// A change is swaps or a new pattern: it had neither, or both.
    #[error("A change needs days to swap or a new pattern")]
    #[status(422)]
    EmptyChange,

    /// A change starts before today in the rota's time zone: past days keep what they had.
    #[error("A change can't start before today")]
    #[status(422)]
    InPast { day: Date },
}

impl Error {
    /// The package's error inside a `laravel::Error`, as the async calls return it.
    ///
    /// ```
    /// use laravel_rota::Error;
    ///
    /// let error: laravel::Error = Error::EmptyChange.into();
    ///
    /// assert_eq!(Error::from_laravel(&error), Some(&Error::EmptyChange));
    /// ```
    #[must_use]
    pub fn from_laravel(error: &laravel::Error) -> Option<&Self> {
        error.downcast_ref::<Self>()
    }

    /// A stable name for clients to match on, such as `rota.not_found`.
    ///
    /// ```
    /// assert_eq!(laravel_rota::Error::EmptyChange.code(), "rota.empty_change");
    /// ```
    #[must_use]
    pub fn code(&self) -> &'static str {
        match self {
            Self::RotaNotFound { .. } => "rota.not_found",
            Self::ProposalNotFound { .. } => "rota.proposal_not_found",
            Self::NotAMember { .. } => "rota.not_a_member",
            Self::NotAllowed { .. } => "rota.not_allowed",
            Self::ProposalClosed { .. } => "rota.proposal_closed",
            Self::ProposalExpired { .. } => "rota.proposal_expired",
            Self::Overlaps { .. } => "rota.overlaps",
            Self::IdTaken { .. } => "rota.id_taken",
            Self::InvalidTimeZone { .. } => "rota.invalid_time_zone",
            Self::InvalidPattern { .. } => "rota.invalid_pattern",
            Self::InvalidSwap { .. } => "rota.invalid_swap",
            Self::EmptyChange => "rota.empty_change",
            Self::InPast { .. } => "rota.in_past",
        }
    }

    /// What went wrong and what to do next, for the developer: never in a response while
    /// `APP_DEBUG` is off, as it names keys and the package's calls.
    ///
    /// ```
    /// let hint = laravel_rota::Error::EmptyChange.hint();
    ///
    /// assert!(hint.contains(".swap(from, until, &member)"));
    /// ```
    #[must_use]
    pub fn hint(&self) -> String {
        match self {
            Self::RotaNotFound { rota } => format!(
                "No rota {rota} is in reach: it isn't in the current organization, or, found through member.rotas(), the member isn't in it"
            ),
            Self::ProposalNotFound { proposal } => {
                format!("No proposal {proposal} is in this rota")
            }
            Self::NotAMember { rota, member } => format!(
                "{member} isn't a member of rota {rota}: a member is one named when it was made or in a pattern, as a swap gives days and no say"
            ),
            Self::NotAllowed {
                action,
                proposal,
                member,
            } => format!(
                "{member} may not {action} proposal {proposal}: only its proposer may withdraw it, and only another member may accept or decline it, unless HasRotas::can_answer says otherwise"
            ),
            Self::ProposalClosed { proposal, status } => format!(
                "Proposal {proposal} is {status}, so it can't be answered again: propose the change again if it's still wanted"
            ),
            Self::ProposalExpired { proposal } => format!(
                "Proposal {proposal} wasn't answered before it was due to start: propose it again with later days"
            ),
            Self::Overlaps { proposal } => format!(
                "Open proposal {proposal} has some of these days, or is another new pattern: accept, decline or withdraw it first"
            ),
            Self::IdTaken { id } => format!(
                "The ID {id} is taken by another proposal: a client makes a new UUID for each one, and sends the same one only to retry it"
            ),
            Self::InvalidTimeZone { time_zone } => format!(
                "`{time_zone}` isn't an IANA time zone: use a name such as Europe/London or America/New_York"
            ),
            Self::InvalidPattern { reason } => format!("The pattern can't be used: {reason}"),
            Self::InvalidSwap { reason } => format!("The swap can't be made: {reason}"),
            Self::EmptyChange => "A change is days to swap, .swap(from, until, &member), or a new pattern, .pattern(Pattern::..), not neither or both".to_owned(),
            Self::InPast { day } => format!(
                "The change starts on {day}, before today in the rota's time zone: past days keep what they had, so start it today or later"
            ),
        }
    }
}
