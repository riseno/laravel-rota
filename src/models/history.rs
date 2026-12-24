use laravel::Enum;
use laravel::db;
use laravel::model::{create, model};
use laravel::pagination::Paginator;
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
    /// It was renamed or given new `meta`.
    Updated,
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
    /// The proposal it was about: every change of days has one, a straight change too. `None`
    /// for a rota made, renamed or given new `meta`.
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

/// A rota's history, which [`Rota::history`](crate::Rota::history) returns: oldest first, in the
/// order it happened.
///
/// ```no_run
/// # async fn example(rota: laravel_rota::Rota) -> laravel::Result<()> {
/// let recent = rota.history().latest().limit(20).get().await?;
/// let page = rota.history().latest().paginate(25).await?;
/// # Ok(()) }
/// ```
#[derive(Clone, Debug)]
#[must_use = "history is read when `get` or `paginate` is awaited"]
pub struct History {
    rota: Uuid,
    latest: bool,
    limit: Option<u64>,
}

impl History {
    pub(crate) fn of(rota: Uuid) -> Self {
        Self {
            rota,
            latest: false,
            limit: None,
        }
    }

    /// Newest first.
    pub fn latest(mut self) -> Self {
        self.latest = true;
        self
    }

    /// Oldest first, as it is unless [`latest`](Self::latest) was called.
    pub fn oldest(mut self) -> Self {
        self.latest = false;
        self
    }

    /// At most `count` lines.
    pub fn limit(mut self, count: u64) -> Self {
        self.limit = Some(count);
        self
    }

    /// The lines.
    ///
    /// # Errors
    ///
    /// When the database can't be read, and with the `organization` feature, when no
    /// organization is current.
    pub async fn get(self) -> laravel::Result<Vec<HistoryEntry>> {
        let mut query = self.query()?;
        if let Some(limit) = self.limit {
            query = query.limit(limit);
        }
        query.get().await
    }

    /// The first line, the oldest, or with [`latest`](Self::latest) the newest: `None` for none.
    ///
    /// ```no_run
    /// # async fn example(rota: laravel_rota::Rota) -> laravel::Result<()> {
    /// let last = rota.history().latest().first().await?;
    /// # Ok(()) }
    /// ```
    ///
    /// # Errors
    ///
    /// As [`get`](Self::get)'s.
    pub async fn first(self) -> laravel::Result<Option<HistoryEntry>> {
        Ok(self.limit(1).get().await?.pop())
    }

    /// A page of `per_page` lines, from the request's `page` parameter.
    ///
    /// # Errors
    ///
    /// As [`get`](Self::get)'s.
    pub async fn paginate(self, per_page: u64) -> laravel::Result<Paginator<HistoryEntry>> {
        self.query()?.paginate(per_page).await
    }

    fn query(&self) -> laravel::Result<db::Builder<HistoryEntry>> {
        let query = HistoryEntry::in_organization()?.filter(HistoryEntry::rota_id.eq(self.rota));
        Ok(if self.latest {
            query.order_by(HistoryEntry::id.desc())
        } else {
            query.order_by(HistoryEntry::id)
        })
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
