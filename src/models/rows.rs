//! The rows the schedule is read from: the patterns in effect, and the swaps accepted.

use laravel::db::Json;
use laravel::model::model;
use laravel::str::Uuid;
use laravel::time::Timestamp;
use laravel::time::civil::Date;
use serde_json::Value;

use crate::integrations::organization::organization;
use crate::{Member, Pattern, Swap};

/// A row of `rota_rotas`, which [`Rota`](crate::Rota) reads.
#[cfg_attr(
    feature = "organization",
    laravel_organization::belongs_to_organization
)]
#[model(table = "rota_rotas")]
pub(crate) struct RotaRow {
    pub id: Uuid,
    #[default]
    pub organization_id: i64,
    pub name: Option<String>,
    pub time_zone: String,
    pub meta: Value,
    pub version: i64,
    pub created_by_type: Option<String>,
    pub created_by_id: Option<String>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

/// A row of `rota_patterns`: a pattern in effect from `starts_on`, until the next one starts.
#[cfg_attr(
    feature = "organization",
    laravel_organization::belongs_to_organization
)]
#[model(table = "rota_patterns")]
pub(crate) struct PatternRow {
    pub id: i64,
    #[default]
    pub organization_id: i64,
    pub rota_id: Uuid,
    /// The proposal that made it, `None` for the rota's first.
    pub proposal_id: Option<Uuid>,
    pub starts_on: Date,
    pub pattern: Json<Pattern>,
    pub created_at: Timestamp,
}

/// A row of `rota_swaps`: days an accepted proposal gave to a member.
#[cfg_attr(
    feature = "organization",
    laravel_organization::belongs_to_organization
)]
#[model(table = "rota_swaps")]
pub(crate) struct SwapRow {
    pub id: i64,
    #[default]
    pub organization_id: i64,
    pub rota_id: Uuid,
    pub proposal_id: Uuid,
    pub starts_on: Date,
    pub ends_on: Date,
    pub member_type: String,
    pub member_id: String,
    pub created_at: Timestamp,
}

impl SwapRow {
    pub(crate) fn swap(&self) -> Swap {
        Swap::new(
            self.starts_on,
            self.ends_on,
            Member::new(&self.member_type, &self.member_id),
        )
    }
}

/// Each model's query in the current organization, which laravel-organization's guard asks of
/// every read and write of a scoped table.
macro_rules! in_organization {
    ($($model:ty),*) => {$(
        impl $model {
            pub(crate) fn in_organization() -> laravel::Result<laravel::db::Builder<Self>> {
                Ok(Self::query().filter(Self::organization_id.eq(organization()?)))
            }
        }
    )*};
}

in_organization!(
    RotaRow,
    crate::models::member::RotaMember,
    PatternRow,
    SwapRow,
    crate::Proposal
);

in_organization!(crate::HistoryEntry);
