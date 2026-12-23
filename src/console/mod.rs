//! The scheduled command: `rota:expire`, every minute.

mod expire;

use std::future::IntoFuture;

use laravel::container::Registrar;

/// Register the command and its schedule.
pub(crate) fn register(app: &mut Registrar) {
    expire::register(app);
}

/// Run `work` across organizations: past row-level security and laravel-organization's guard, as
/// `rls::bypass` does, for a command's read of every organization's proposals.
#[cfg(feature = "organization")]
async fn across<T, F>(work: impl FnOnce() -> F) -> laravel::Result<T>
where
    F: IntoFuture<Output = laravel::Result<T>>,
{
    laravel_organization::rls::bypass(work).await
}

#[cfg(not(feature = "organization"))]
async fn across<T, F>(work: impl FnOnce() -> F) -> laravel::Result<T>
where
    F: IntoFuture<Output = laravel::Result<T>>,
{
    work().await
}

/// Run `work` in organization `id`, as `execute` does, so its rows are in reach and its listeners
/// hear it there: `None` when the organization is gone.
#[cfg(feature = "organization")]
async fn within<T, F>(id: i64, work: impl FnOnce() -> F) -> laravel::Result<Option<T>>
where
    F: IntoFuture<Output = laravel::Result<T>>,
{
    let organization = laravel_organization::Organization::query().find(id).await?;
    match organization {
        Some(organization) => organization.execute(work).await.map(Some),
        None => Ok(None),
    }
}

#[cfg(not(feature = "organization"))]
async fn within<T, F>(_: i64, work: impl FnOnce() -> F) -> laravel::Result<Option<T>>
where
    F: IntoFuture<Output = laravel::Result<T>>,
{
    work().await.map(Some)
}
