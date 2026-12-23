//! The `organization` feature: each laravel-organization `Organization` has rotas of its own.
//! Without the feature, everything is organization `0`.

/// The current organization's id. Rotas live in an organization, so none fails closed.
#[cfg(feature = "organization")]
pub(crate) fn organization() -> laravel::Result<i64> {
    laravel_organization::Organization::current()
        .map(|organization| organization.id)
        .ok_or_else(|| laravel_organization::Error::NoCurrentOrganization.into())
}

/// Runs a queued listener of a rota event in the event's organization: return it from the
/// listener's `middleware`, with the event's `organization_id`.
///
/// ```no_run
/// use laravel::event::{Event, listener};
/// use laravel_rota::Rota;
/// use laravel_rota::events::{InRotaOrganization, RotaChanged};
///
/// pub struct PushHandover;
///
/// #[listener(queued)]
/// impl PushHandover {
///     fn middleware(event: &RotaChanged) -> InRotaOrganization {
///         InRotaOrganization(event.organization_id)
///     }
///
///     async fn handle(event: Event<RotaChanged>) -> laravel::Result<()> {
///         let rota = Rota::find_in_organization(event.rota_id).await?;
///         // ...
///         Ok(())
///     }
/// }
/// ```
///
/// laravel-organization's `InOrganization` runs a job in the organization it was dispatched in,
/// but an event dispatched inside `organization.execute(..)`, as a scheduled command's is,
/// reaches its queued listeners without it: laravel-rust 0.4 runs a transaction's after-commit
/// work in a task of its own, outside `execute`. This takes the organization from the event
/// instead, wherever it was dispatched. Each attempt loads the organization again, and fails for
/// good when it's trashed, deleted or suspended, as `InOrganization` does.
#[cfg(feature = "organization")]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InRotaOrganization(pub i64);

#[cfg(feature = "organization")]
impl laravel::queue::Middleware for InRotaOrganization {
    async fn handle(
        self,
        attempt: &laravel::queue::Attempt,
        next: laravel::queue::Next,
    ) -> laravel::Result<()> {
        use laravel_organization::{Organization, central};

        let found = central(|| {
            Organization::query()
                .filter(Organization::id.eq(self.0))
                .first()
        })
        .await?;
        let Some(organization) = found.filter(|organization| !organization.trashed()) else {
            attempt.fail(laravel_organization::Error::TenantGone {
                level: "organization",
                id: self.0,
            });
            return Ok(());
        };
        if organization.suspended() {
            attempt.fail(laravel_organization::Error::Suspended {
                organization: organization.name,
            });
            return Ok(());
        }
        organization.execute(|| next.run()).await
    }
}

#[cfg(not(feature = "organization"))]
#[expect(
    clippy::unnecessary_wraps,
    reason = "fails without a current organization under the feature"
)]
pub(crate) fn organization() -> laravel::Result<i64> {
    Ok(0)
}
