use laravel::Enum;
use laravel::model::{create, model};
use laravel::str::Uuid;
use laravel::time::Timestamp;
use serde::{Deserialize, Serialize};

use crate::Member;

/// What happened to a rota, as a line of its history.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Action {
    /// The rota was made, with its first pattern if it had one.
    Created,
    /// A change was made straight away, with [`Rota::change`](crate::Rota::change).
    Changed,
    /// A member proposed a change.
    Proposed,
    /// Another member accepted it, and it's in the rota.
    Accepted,
    /// Another member declined it.
    Declined,
    /// Its proposer withdrew it.
    Withdrawn,
    /// No one answered it before it was due to start.
    Expired,
}

/// A line of a rota's history: what happened, who did it, and when, with the proposal it was
/// about. It's a plain record, with no counts or tallies of who did what.
#[cfg_attr(
    feature = "organization",
    laravel_organization::belongs_to_organization
)]
#[model(table = "rota_history")]
#[non_exhaustive]
pub struct HistoryEntry {
    #[serde(skip)]
    pub id: i64,
    #[serde(skip)]
    #[default]
    pub organization_id: i64,
    pub rota_id: Uuid,
    /// The proposal it was about: every change has one, a straight change too.
    pub proposal_id: Option<Uuid>,
    pub action: Action,
    /// Who did it, `None` for what the package did itself, such as an expiry.
    pub by_type: Option<String>,
    pub by_id: Option<String>,
    /// The rota's version after it.
    pub version: i64,
    pub created_at: Timestamp,
}

impl HistoryEntry {
    /// Who did it.
    #[must_use]
    pub fn by(&self) -> Option<Member> {
        Some(Member::new(
            self.by_type.as_deref()?,
            self.by_id.as_deref()?,
        ))
    }
}

/// Adds a line to `rota`'s history, inside the change's transaction.
pub(crate) async fn record(
    rota: Uuid,
    proposal: Option<Uuid>,
    action: Action,
    by: Option<&Member>,
    version: i64,
) -> laravel::Result<()> {
    create!(HistoryEntry {
        rota_id: rota,
        proposal_id: proposal,
        action,
        by_type: by.map(|by| by.member_type.clone()),
        by_id: by.map(|by| by.member_id.clone()),
        version,
    })
    .await?;
    Ok(())
}
