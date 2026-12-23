#![doc = include_str!("../README.md")]

mod console;
mod error;
pub mod events;
mod integrations;
mod models;
mod schedule;
mod service_provider;

pub use error::Error;
pub use models::Proposals;
pub use models::{
    Action, Change, HasRotas, HistoryEntry, Member, PendingChange, PendingRota, Proposal,
    ProposalStatus, Rota,
};
pub use models::{History, Rotas};
pub use schedule::{MAX_DAYS, Pattern, Span, Swap};
pub use service_provider::RotaServiceProvider;

/// The package's tables, for an application's migration that names them, such as one turning on
/// laravel-organization's row-level security:
///
/// ```no_run
/// # #[cfg(feature = "organization")]
/// pub async fn migrate(tx: &mut laravel::db::Transaction<'_>) -> laravel::Result<()> {
///     for table in laravel_rota::TABLES {
///         laravel_organization::rls::enable(tx, table).await?;
///     }
///     Ok(())
/// }
/// ```
pub const TABLES: [&str; 6] = [
    "rota_rotas",
    "rota_members",
    "rota_patterns",
    "rota_swaps",
    "rota_proposals",
    "rota_history",
];

/// What most code needs: `use laravel_rota::prelude::*;`.
pub mod prelude {
    pub use crate::{
        Error, HasRotas, Member, Pattern, Proposal, ProposalStatus, Rota, RotaServiceProvider, Span,
    };
}
