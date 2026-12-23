//! PostgreSQL's row-level security, as an application's role that isn't a superuser and has no
//! BYPASSRLS: the package reads and changes a rota through the policies, they keep one
//! organization's rota rows from another's even where the guard is off, and an export and a purge
//! work through them. Elsewhere `rls::enable` does nothing, and there's nothing to prove.

#![cfg(feature = "organization")]

mod common;

use common::{Cluster, User, base, cluster_with, household, instant, organization, postgres, rows};
use laravel::db;
use laravel::storage;
use laravel::testing::prelude::*;
use laravel::time::civil::date;
use laravel_organization::{OrganizationServiceProvider, rls};
use laravel_rota::Action;
use laravel_rota::prelude::*;

laravel::db::migrations!(fn rls_migrations = "tests/rls-migrations");

/// One server, with row-level security on the package's tables.
async fn secured() -> Cluster {
    cluster_with(1, |url, _| {
        base(url)
            .with_migrations(rls_migrations())
            .with_providers(|providers| {
                providers.add(OrganizationServiceProvider::<User>::new().row_level_security());
                providers.add(RotaServiceProvider::new());
            })
    })
    .await
}

#[tokio::test]
async fn row_level_security_keeps_each_organizations_rotas_apart() {
    if !postgres() {
        return;
    }
    let cluster = secured().await;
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
                assert_eq!(
                    rota.members().await?.len(),
                    2,
                    "a swap gives days, not membership"
                );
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

            assert_eq!(acme.execute(rows).await?, [1, 2, 1, 1, 1, 2]);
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
            assert_eq!(exported, [1, 2, 1, 1, 1, 2]);
            let _disk = storage::fake("local")?;
            acme.purge().await?;
            assert_eq!(rls::bypass(rows).await?, [1, 1, 1, 0, 0, 1]);
            Ok::<_, laravel::Error>(())
        })
        .await
        .unwrap();
}

/// `rota:expire` reads every organization's due proposals past the policies, and expires each in
/// its own organization, where they let it write.
#[tokio::test]
async fn rota_expire_reaches_every_organizations_proposals_through_row_level_security() {
    if !postgres() {
        return;
    }
    let cluster = secured().await;
    let globex = cluster
        .app()
        .scope(async || organization("Globex").await)
        .await;
    let mut due = Vec::new();
    for organization in [cluster.organization.clone(), globex] {
        let proposal = cluster
            .app()
            .scope(async || {
                let (a, b) = (household("A").await, household("B").await);
                organization
                    .execute(async || {
                        let rota = Rota::create()
                            .pattern(Pattern::week_on_week_off(&a, &b).starting(date(2027, 1, 4)))
                            .await?;
                        rota.propose(&a)
                            .swap(date(2027, 1, 9), date(2027, 1, 9), &b)
                            .await
                    })
                    .await
            })
            .await
            .unwrap();
        due.push((organization, proposal));
    }

    cluster.travel_to("2027-01-10T00:00:00Z");
    cluster
        .app()
        .command("rota:expire")
        .await
        .assert_successful()
        .assert_error_output_contains("Proposals expired: 2.");

    for (organization, proposal) in due {
        cluster
            .app()
            .scope(async || {
                organization
                    .execute(async || {
                        let rota = Rota::find_in_organization(proposal.rota_id)
                            .await?
                            .expect("its rota");
                        let expired = rota.proposals().find_or_fail(proposal.id).await?;
                        assert_eq!(expired.status, ProposalStatus::Expired);
                        let last = rota.history().latest().limit(1).get().await?;
                        assert_eq!(last[0].action, Action::Expired);
                        Ok(())
                    })
                    .await
            })
            .await
            .unwrap();
    }
}
