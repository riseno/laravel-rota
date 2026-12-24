//! The `organization` feature: each organization has rotas of its own, behind
//! laravel-organization's guard, a queued listener runs in its rota's organization, and an
//! organization's export and purge take its rota rows.

#![cfg(feature = "organization")]

mod common;

use std::sync::Mutex;

use common::{
    User, application, base, cluster, cluster_with, error, household, instant, organization,
    postgres, rows,
};
use laravel::db;
use laravel::event::{Event, listener};
use laravel::model::create;
use laravel::storage;
use laravel::time::civil::date;
use laravel_organization::{InOrganization, Organization, OrganizationServiceProvider};
use laravel_rota::events::RotaChanged;
use laravel_rota::prelude::*;

laravel::db::migrations!(fn rls_migrations = "tests/rls-migrations");

/// A home that belongs to an organization, as Housebell's households do.
#[laravel_organization::belongs_to_organization]
#[laravel::model::model]
pub struct Home {
    pub id: i64,
    pub organization_id: i64,
    pub name: String,
    pub created_at: laravel::time::Timestamp,
    pub updated_at: laravel::time::Timestamp,
}

impl HasRotas for Home {}

/// Week on, week off from Monday 4 January 2027, `a` first.
fn fortnightly(a: &impl HasRotas, b: &impl HasRotas) -> Pattern {
    Pattern::week_on_week_off(a, b).starting(date(2027, 1, 4))
}

/// Acme's rota of `a` and `b`, with `a`'s open proposal to give `b` the weekend of the 9th.
async fn proposed(a: &impl HasRotas, b: &impl HasRotas) -> laravel::Result<(Rota, Proposal)> {
    let rota = Rota::create().pattern(fortnightly(a, b)).await?;
    let proposal = rota
        .propose(a)
        .swap(date(2027, 1, 9), date(2027, 1, 10), b)
        .await?;
    Ok((rota, proposal))
}

/// With another organization's rota in hand, every call finds nothing and changes nothing.
#[tokio::test]
async fn another_organizations_rota_is_out_of_reach() {
    let cluster = cluster(1).await;
    let (rota, proposal, a, b) = cluster
        .on(0, async || {
            let (a, b) = (household("Park Road").await, household("Jordan's").await);
            let (rota, proposal) = proposed(&a, &b).await?;
            Ok((rota, proposal, a, b))
        })
        .await
        .unwrap();
    let globex = cluster
        .app()
        .scope(async || organization("Globex").await)
        .await;

    cluster
        .app()
        .scope(async || {
            globex
                .execute(async || {
                    let missing = Error::RotaNotFound { rota: rota.id };
                    assert!(Rota::find_in_organization(rota.id).await?.is_none());
                    assert!(a.rotas().get().await?.is_empty());
                    assert_eq!(error(a.rotas().find_or_fail(rota.id).await), missing);
                    assert!(!rota.has_member(&a).await?);
                    assert!(rota.members().await?.is_empty());
                    assert!(rota.patterns().await?.is_empty());
                    assert!(rota.swaps().await?.is_empty());
                    assert!(rota.history().get().await?.is_empty());
                    assert_eq!(rota.on(date(2027, 1, 4)).await?, None);
                    assert_eq!(rota.at(instant(common::NOW)).await?, None);
                    assert!(
                        rota.between(instant(common::NOW), instant("2027-01-18T00:00:00Z"))
                            .await?
                            .is_empty()
                    );
                    assert!(rota.proposals().get().await?.is_empty());
                    assert_eq!(
                        error(rota.proposals().find_or_fail(proposal.id).await),
                        Error::ProposalNotFound {
                            proposal: proposal.id
                        }
                    );
                    assert_eq!(
                        error(
                            rota.change(&b)
                                .swap(date(2027, 1, 5), date(2027, 1, 6), &b)
                                .await
                        ),
                        missing
                    );
                    assert_eq!(
                        error(rota.change(&b).pattern(fortnightly(&b, &a)).await),
                        missing
                    );
                    assert_eq!(
                        error(
                            rota.propose(&b)
                                .swap(date(2027, 1, 16), date(2027, 1, 16), &b)
                                .await
                        ),
                        missing
                    );
                    assert_eq!(error(proposal.accept(&b).await), missing);
                    assert_eq!(error(proposal.decline(&b).await), missing);
                    assert_eq!(error(proposal.withdraw(&a).await), missing);
                    assert_eq!(error(rota.clone().rename(&a, "Ours").await), missing);
                    assert_eq!(
                        error(rota.clone().update_meta(&a, serde_json::json!({})).await),
                        missing
                    );
                    assert_eq!(error(rota.clone().delete(&a).await), missing);
                    assert_eq!(
                        error(Rota::create().id(rota.id).await),
                        Error::IdTaken { id: rota.id },
                        "its ID, even with no creator"
                    );
                    assert_eq!(rota.fresh().await?, None);
                    Ok(())
                })
                .await
        })
        .await
        .unwrap();

    cluster
        .on(0, async || {
            let kept = Rota::find_in_organization(rota.id)
                .await?
                .expect("Acme's rota");
            assert_eq!(kept.version, 2);
            assert!(
                kept.on(date(2027, 1, 5))
                    .await?
                    .is_some_and(|member| member.is(&a))
            );
            assert!(kept.proposals().find_or_fail(proposal.id).await?.is_open());
            Ok(())
        })
        .await
        .unwrap();
}

#[tokio::test]
async fn outside_an_organization_every_call_fails_closed() {
    let cluster = cluster(1).await;
    let (rota, proposal, a, b) = cluster
        .on(0, async || {
            let (a, b) = (household("Park Road").await, household("Jordan's").await);
            let (rota, proposal) = proposed(&a, &b).await?;
            Ok((rota, proposal, a, b))
        })
        .await
        .unwrap();

    cluster
        .app()
        .scope(async || {
            let refusals = [
                Rota::create().members([&a, &b]).await.map(drop),
                Rota::find_in_organization(rota.id).await.map(drop),
                a.rotas().get().await.map(drop),
                a.rotas().find_or_fail(rota.id).await.map(drop),
                rota.has_member(&a).await.map(drop),
                rota.members().await.map(drop),
                rota.patterns().await.map(drop),
                rota.swaps().await.map(drop),
                rota.history().get().await.map(drop),
                rota.on(date(2027, 1, 4)).await.map(drop),
                rota.at(instant(common::NOW)).await.map(drop),
                rota.between(instant(common::NOW), instant("2027-01-18T00:00:00Z"))
                    .await
                    .map(drop),
                rota.proposals().get().await.map(drop),
                rota.proposals().find_or_fail(proposal.id).await.map(drop),
                rota.change(&a)
                    .swap(date(2027, 1, 5), date(2027, 1, 6), &b)
                    .await
                    .map(drop),
                rota.change(&a).pattern(fortnightly(&b, &a)).await.map(drop),
                rota.propose(&b)
                    .swap(date(2027, 1, 16), date(2027, 1, 16), &b)
                    .await
                    .map(drop),
                proposal.accept(&b).await.map(drop),
                proposal.decline(&b).await.map(drop),
                proposal.withdraw(&a).await.map(drop),
                rota.clone().rename(&a, "Ours").await,
                rota.clone().update_meta(&a, serde_json::json!({})).await,
                rota.clone().delete(&a).await,
            ];
            for (i, refused) in refusals.into_iter().enumerate() {
                let refused = refused.expect_err("fails closed");
                assert!(
                    refused.to_string().contains("No organization is current"),
                    "call {i}: {refused}"
                );
            }
        })
        .await;

    cluster
        .on(0, async || {
            assert_eq!(rows().await?, [1, 2, 1, 0, 1, 2], "nothing written");
            Ok(())
        })
        .await
        .unwrap();
}

#[tokio::test]
async fn an_export_has_an_organizations_rota_rows_and_a_purge_takes_them() {
    let cluster = cluster(1).await;
    let acme = cluster.organization.clone();
    let globex = cluster
        .app()
        .scope(async || organization("Globex").await)
        .await;
    cluster
        .app()
        .scope(async || {
            let (a, b) = (household("A").await, household("B").await);
            globex
                .execute(async || Rota::create().pattern(fortnightly(&a, &b)).await)
                .await
        })
        .await
        .unwrap();

    cluster
        .on(0, async || {
            let _disk = storage::fake("local")?;
            let (park_road, jordans, nana) = (
                household("Park Road").await,
                household("Jordan's").await,
                household("Nana's").await,
            );
            let rota = Rota::create()
                .name("Maya and Leo")
                .meta(serde_json::json!({ "kids": ["Maya", "Leo"] }))
                .by(&park_road)
                .members([&park_road, &jordans])
                .pattern(fortnightly(&park_road, &jordans))
                .await?;
            rota.change(&park_road)
                .swap(date(2027, 1, 9), date(2027, 1, 10), &nana)
                .await?;

            // Every table's rows, as they're stored: nothing is sealed...
            let export = acme.export().await?;
            for (table, rows) in laravel_rota::TABLES.into_iter().zip([1, 2, 1, 1, 1, 2]) {
                assert_eq!(
                    export[table].as_array().map(Vec::len),
                    Some(rows),
                    "{table}"
                );
            }
            assert_eq!(export["rota_rotas"][0]["name"], "Maya and Leo");
            assert_eq!(export["rota_rotas"][0]["meta"]["kids"][1], "Leo");

            acme.clone().purge().await?;

            assert_eq!(rows().await?, [1, 2, 1, 0, 0, 1], "Globex's rota alone");
            Ok(())
        })
        .await
        .unwrap();
}

/// What [`Handover`] found, in the organization it ran in.
static FOUND: Mutex<Vec<(Option<i64>, Option<i64>)>> = Mutex::new(Vec::new());

/// A queued listener as an app writes one: it loads the rota its event names.
pub struct Handover;

#[listener(queued)]
impl Handover {
    fn middleware(_: &RotaChanged) -> InOrganization {
        InOrganization
    }

    async fn handle(event: Event<RotaChanged>) -> laravel::Result<()> {
        let rota = Rota::find_in_organization(event.rota_id).await?;
        let organization = Organization::current().map(|organization| organization.id);
        FOUND
            .lock()
            .unwrap()
            .push((organization, rota.map(|rota| rota.version)));
        Ok(())
    }
}

/// A rota event's queued listener, discovered as an app's is, runs in its rota's organization
/// with `InOrganization`: the events run their listeners as they're dispatched, inside
/// `organization.execute(..)`, so the job is made there. Held until the commit, it would run in
/// none, or in the outer organization when an outer transaction holds it, as Acme's holds
/// Globex's here. On PostgreSQL, with row-level security.
#[tokio::test]
async fn a_queued_listener_runs_in_its_rotas_organization_wherever_it_was_dispatched() {
    let cluster = cluster_with(1, |url, _| {
        let app = if postgres() {
            base(url)
                .with_migrations(rls_migrations())
                .with_providers(|providers| {
                    providers.add(OrganizationServiceProvider::<User>::new().row_level_security());
                })
        } else {
            application(url)
        };
        app.with_providers(|providers| {
            providers.add(RotaServiceProvider::new());
        })
        .with_events(|events, _| {
            events.discover(env!("CARGO_CRATE_NAME"));
        })
    })
    .await;
    let acme = cluster.organization.clone();
    let globex = cluster
        .app()
        .scope(async || organization("Globex").await)
        .await;

    cluster
        .on(0, async || {
            let (a, b) = (household("A").await, household("B").await);
            let rota = Rota::create().pattern(fortnightly(&a, &b)).await?;
            rota.change(&a)
                .swap(date(2027, 1, 5), date(2027, 1, 5), &b)
                .await
        })
        .await
        .unwrap();
    cluster
        .app()
        .scope(async || {
            let (a, b) = (household("C").await, household("D").await);
            let rota = globex
                .execute(async || Rota::create().pattern(fortnightly(&a, &b)).await)
                .await?;
            acme.make_current();
            db::transaction(async |_| {
                globex
                    .execute(async || {
                        rota.change(&a)
                            .swap(date(2027, 1, 6), date(2027, 1, 6), &b)
                            .await
                    })
                    .await
            })
            .await
        })
        .await
        .unwrap();

    assert_eq!(
        *FOUND.lock().unwrap(),
        [(Some(acme.id), Some(2)), (Some(globex.id), Some(2))]
    );
}

/// A member that belongs to an organization is read through its scope: in its own organization
/// alone, and outside one, not at all.
#[tokio::test]
async fn a_scoped_member_is_found_in_its_own_organization_alone() {
    use laravel_organization::BelongsToTenant;

    let cluster = cluster(1).await;
    let park_road = cluster
        .on(0, async || {
            let park_road = create!(Home { name: "Park Road" }).await?;
            let jordans = create!(Home { name: "Jordan's" }).await?;
            let rota = Rota::create()
                .pattern(fortnightly(&park_road, &jordans))
                .await?;

            let span = rota.at(instant(common::NOW)).await?.expect("someone");
            let home = span.member.find_in(Home::scoped()).await?;
            assert_eq!(home.map(|home| home.name).as_deref(), Some("Park Road"));
            // Its unscoped query is the guard's to refuse...
            let unscoped = span
                .member
                .find_in(Home::query())
                .await
                .expect_err("refused");
            assert!(
                matches!(
                    unscoped.downcast_ref(),
                    Some(laravel_organization::Error::UnscopedQuery { .. })
                ),
                "{unscoped}"
            );
            Ok(park_road)
        })
        .await
        .unwrap();

    let globex = cluster
        .app()
        .scope(async || organization("Globex").await)
        .await;
    let elsewhere = cluster
        .app()
        .scope(async || {
            globex
                .execute(async || Member::of(&park_road).find_in(Home::scoped()).await)
                .await
        })
        .await
        .unwrap();
    assert!(elsewhere.is_none(), "another organization's");

    let outside = cluster
        .app()
        .scope(async || Member::of(&park_road).find_in(Home::scoped()).await)
        .await
        .expect_err("no organization");
    assert!(
        matches!(
            outside.downcast_ref(),
            Some(laravel_organization::Error::NoCurrentOrganization)
        ),
        "{outside}"
    );
}
