//! What happens to rotas, as events that carry IDs, never names or notes, so they're safe to
//! queue. Each is dispatched inside the transaction that made the change, and runs its listeners as
//! it's dispatched (`#[event(at_dispatch)]`). A queued listener's job is made then and pushed once
//! the transaction commits, or dropped if it rolls back, so with the `organization` feature,
//! laravel-organization's `InOrganization` runs it in the rota's organization. A listener that
//! isn't queued runs under the rota's lock, and its error undoes the change. A listener reads what
//! it needs again, such as [`Rota::find_in_organization`](crate::Rota::find_in_organization).

use laravel::event::Event;
use laravel::queue::Queueable;
use laravel::str::Uuid;

use crate::ProposalStatus;

/// A rota was made.
#[derive(Clone, Debug, Event, Queueable)]
#[event(at_dispatch)]
pub struct RotaCreated {
    pub organization_id: i64,
    pub rota_id: Uuid,
}

/// Who has which days changed: a straight change was made, or a proposal was accepted.
#[derive(Clone, Debug, Event, Queueable)]
#[event(at_dispatch)]
pub struct RotaChanged {
    pub organization_id: i64,
    pub rota_id: Uuid,
    /// The proposal whose change it was.
    pub proposal_id: Uuid,
    /// The rota's version after it.
    pub version: i64,
}

/// A member proposed a change, for another to answer.
#[derive(Clone, Debug, Event, Queueable)]
#[event(at_dispatch)]
pub struct ProposalMade {
    pub organization_id: i64,
    pub rota_id: Uuid,
    pub proposal_id: Uuid,
}

/// A proposal was accepted, declined or withdrawn, or expired unanswered.
#[derive(Clone, Debug, Event, Queueable)]
#[event(at_dispatch)]
pub struct ProposalAnswered {
    pub organization_id: i64,
    pub rota_id: Uuid,
    pub proposal_id: Uuid,
    pub status: ProposalStatus,
}

/// A rota was renamed or given new `meta`.
#[derive(Clone, Debug, Event, Queueable)]
#[event(at_dispatch)]
pub struct RotaUpdated {
    pub organization_id: i64,
    pub rota_id: Uuid,
    /// The rota's version after it.
    pub version: i64,
}

/// A rota was deleted, with its members, patterns, swaps, proposals and history.
#[derive(Clone, Debug, Event, Queueable)]
#[event(at_dispatch)]
pub struct RotaDeleted {
    pub organization_id: i64,
    pub rota_id: Uuid,
}
