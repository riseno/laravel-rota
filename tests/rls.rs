//! PostgreSQL's row-level security, as an application's role that isn't a superuser and has no
//! BYPASSRLS: the package reads and changes a rota through the policies, they keep one
//! organization's rota rows from another's even where the guard is off, and an export and a purge
//! work through them. Elsewhere `rls::enable` does nothing, and there's nothing to prove.

#![cfg(feature = "organization")]

mod common;

use common::{User, base, cluster_with, household, instant, organization, postgres};
use laravel::db;
use laravel::storage;
use laravel::time::civil::date;
use laravel_organization::{OrganizationServiceProvider, rls, without_organization_scope};
use laravel_rota::prelude::*;

laravel::db::migrations!(fn rls_migrations = "tests/rls-migrations");

/// The rows of each of the package's tables that the database shows, with the guard off, so
/// row-level security alone decides.
async fn rows() -> laravel::Result<Vec<u64>> {
    without_organization_scope(async {
        let mut rows = Vec::new();
        for table in laravel_rota::TABLES {
            rows.push(db::table(table).count().await?);
        }
        Ok(rows)
    })
    .await
}

#[tokio::test]
async fn row_level_security_keeps_each_organizations_rotas_apart() {
    if !postgres() {
        return;
    }
    let cluster = cluster_with(1, |url, _| {
        base(url)
            .with_migrations(rls_migrations())
            .with_providers(|providers| {
                providers.add(OrganizationServiceProvider::<User>::new().row_level_security());
                providers.add(RotaServiceProvider::new());
            })
    })
    .await;
    let acme = cluster.organization.clone();
    let globex = cluster
        .app()
        .scope(async || organization("Globex").await)
        .await;

    cluster
        .app()
        .scope(async || {
            let bypasses: Option<bool> = db::query!(
                "select rolsuper or rolbypassrls from pg_roles where rolname = current_user"
            )
            .scalar()
            .await?;
            assert_eq!(
                bypasses,
                Some(false),
                "connect as a role row-level security holds"
            );
            let (park_road, jordans, nana) = (
                household("Park Road").await,
                household("Jordan's").await,
                household("Nana's").await,
            );
            acme.execute(async || {
                let rota = Rota::create()
                    .time_zone("Europe/London")
                    .members([&park_road, &jordans])
                    .pattern(
                        Pattern::week_on_week_off(&park_road, &jordans).starting(date(2027, 1, 4)),
                    )
                    .await?;
                rota.change(&park_road)
                    .swap(date(2027, 1, 9), date(2027, 1, 10), &nana)
                    .await?;
                let saturday = rota.at(instant("2027-01-09T12:00:00Z")).await?;
                assert!(saturday.is_some_and(|span| span.member.is(&nana)));
                assert_eq!(rota.members().await?.len(), 3);
                Ok::<_, laravel::Error>(())
            })
            .await?;
            globex
                .execute(async || {
                    Rota::create()
                        .pattern(Pattern::cycle([&jordans]).starting(date(2027, 1, 4)))
                        .await
                })
                .await?;

            assert_eq!(acme.execute(rows).await?, [1, 3, 1, 1, 1, 2]);
            assert_eq!(
                globex.execute(rows).await?,
                [1, 1, 1, 0, 0, 1],
                "the guard is off, and the policies still hide Acme's rows"
            );
            let refused = rows().await.expect_err("no organization set");
            assert!(
                refused
                    .to_string()
                    .contains("No organization is set for row-level security"),
                "{refused}"
            );

            // The export and the purge set the organization they're for...
            let export = acme.export().await?;
            let exported: Vec<usize> = laravel_rota::TABLES
                .iter()
                .map(|table| export[*table].as_array().map_or(0, Vec::len))
                .collect();
            assert_eq!(exported, [1, 3, 1, 1, 1, 2]);
            let _disk = storage::fake("local")?;
            acme.purge().await?;
            assert_eq!(rls::bypass(rows).await?, [1, 1, 1, 0, 0, 1]);
            Ok::<_, laravel::Error>(())
        })
        .await
        .unwrap();
}
