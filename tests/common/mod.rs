//! A cluster of application instances in one process, sharing one database the way separate
//! servers do: each `Application` has its own connection pool, container and clock, and the
//! database is the only thing they share. Every test gets a database of its own, migrated and
//! committed for real, so concurrent transactions meet as they do in production.
//!
//! The database is SQLite in a file, or the server `TEST_DATABASE_URL` names, as CI's PostgreSQL
//! and MySQL jobs do: each test creates its own database there.
//!
//! With the `organization` feature, rotas live in an organization, so each cluster makes Acme and
//! runs `on` and `race` inside it: the same tests prove both modes.
//!
//! Every instance's clock stands at [`NOW`], a Monday, so "today" is the same on every run.

#![allow(dead_code, reason = "each test file uses some of these")]

use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};

use laravel::auth::{Authenticatable, RememberToken};
use laravel::db;
use laravel::foundation::ApplicationBuilder;
use laravel::hash::PasswordHash;
use laravel::model::{create, model};
use laravel::str::Uuid;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use laravel_rota::prelude::*;

laravel::db::migrations!(fn migrations = "tests/migrations");

/// Where every instance's clock stands: Monday 4 January 2027, 09:00 UTC.
pub const NOW: &str = "2027-01-04T09:00:00Z";

/// The key `laravel new` generates is a `u64`, so the tests' user has one.
#[model]
#[derive(Authenticatable)]
pub struct User {
    pub id: u64,
    pub name: String,
    pub email: String,
    #[serde(skip)]
    pub password: PasswordHash,
    #[serde(skip)]
    pub remember_token: Option<RememberToken>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

impl HasRotas for User {}

#[cfg(feature = "organization")]
impl laravel_organization::HasOrganizations for User {}

/// A home a custody rota shares days between, with a UUID key, as Housebell's are.
#[model]
pub struct Household {
    pub id: Uuid,
    pub name: String,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

impl HasRotas for Household {}

/// A shared car's driver, keyed by their email.
#[model]
pub struct Driver {
    #[key]
    pub email: String,
    pub name: String,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

impl HasRotas for Driver {}

/// Several instances of one application on one database.
pub struct Cluster {
    pub apps: Vec<Application>,
    pub url: String,
    /// The organization `on` and `race` run in, with the `organization` feature.
    #[cfg(feature = "organization")]
    pub organization: laravel_organization::Organization,
    database: Database,
}

/// Where a test's database lives, to delete it afterwards.
enum Database {
    File(String),
    /// The server's URL and the database's name.
    Server(String, String),
}

impl Cluster {
    /// The first instance, for work that any instance could do.
    pub fn app(&self) -> &Application {
        &self.apps[0]
    }

    /// Every instance's clock to `at`, such as `"2027-01-09T12:00:00Z"`.
    pub fn travel_to(&self, at: &str) {
        let at: Timestamp = at.parse().expect("an instant");
        for app in &self.apps {
            app.travel_to(at);
        }
    }

    /// Run `work` on instance `i`, as a request to that server would, in the cluster's
    /// organization with the `organization` feature.
    pub async fn on<T>(
        &self,
        i: usize,
        work: impl AsyncFnOnce() -> laravel::Result<T>,
    ) -> laravel::Result<T> {
        #[cfg(feature = "organization")]
        let organization = self.organization.clone();
        self.apps[i % self.apps.len()]
            .scope(async move || {
                #[cfg(feature = "organization")]
                return organization.execute(|| work()).await;
                #[cfg(not(feature = "organization"))]
                work().await
            })
            .await
    }

    /// Every result of `work`, run once for each of `n` requests, spread over the servers, all
    /// at once.
    pub async fn race<T: Send + 'static>(
        &self,
        n: usize,
        work: impl Fn(usize) -> Pin<Box<dyn Future<Output = laravel::Result<T>> + Send>>,
    ) -> Vec<laravel::Result<T>> {
        let tasks: Vec<_> = (0..n)
            .map(|i| {
                let app = self.apps[i % self.apps.len()].clone();
                let job = work(i);
                #[cfg(feature = "organization")]
                let organization = self.organization.clone();
                tokio::spawn(async move {
                    app.scope(async move || {
                        #[cfg(feature = "organization")]
                        return organization.execute(|| job).await;
                        #[cfg(not(feature = "organization"))]
                        job.await
                    })
                    .await
                })
            })
            .collect();
        let mut results = Vec::with_capacity(n);
        for task in tasks {
            results.push(task.await.expect("a request panicked"));
        }
        results
    }
}

impl Drop for Cluster {
    fn drop(&mut self) {
        match &self.database {
            Database::File(file) => {
                for suffix in ["", "-wal", "-shm"] {
                    let _ = std::fs::remove_file(format!("{file}{suffix}"));
                }
            }
            // A runtime of its own, as `Drop` can't await, connected to the server's own
            // database, as a database can't be dropped from inside it...
            Database::Server(server, name) => {
                let (server, name) = (server.clone(), name.clone());
                let dropped = std::thread::spawn(move || {
                    let (maintenance, sql) = if server.starts_with("postgres") {
                        (
                            "postgres",
                            format!("DROP DATABASE IF EXISTS \"{name}\" WITH (FORCE)"),
                        )
                    } else {
                        ("mysql", format!("DROP DATABASE IF EXISTS `{name}`"))
                    };
                    let app = Application::configure()
                        .for_testing(env!("CARGO_MANIFEST_DIR"))
                        .with_env("DATABASE_URL", format!("{server}/{maintenance}"))
                        .create();
                    let runtime = tokio::runtime::Builder::new_current_thread()
                        .enable_all()
                        .build()
                        .expect("a runtime to drop the database");
                    runtime.block_on(app.scope(async || {
                        db::default_connection()?
                            .query(db::AssertSqlSafe(sql))
                            .statement()
                            .await
                    }))
                });
                if let Ok(Err(error)) = dropped.join() {
                    eprintln!("couldn't drop the test database: {error}");
                }
            }
        }
    }
}

static DATABASES: AtomicU64 = AtomicU64::new(0);

/// A new database's URL: a file for SQLite, or a database on `TEST_DATABASE_URL`'s server.
fn new_database() -> (String, Database) {
    let name = format!(
        "rota_{}_{}",
        std::process::id(),
        DATABASES.fetch_add(1, Ordering::Relaxed)
    );
    match std::env::var("TEST_DATABASE_URL") {
        Ok(url) => {
            let (server, _) = url
                .rsplit_once('/')
                .expect("TEST_DATABASE_URL names a database");
            (
                format!("{server}/{name}"),
                Database::Server(server.to_owned(), name),
            )
        }
        Err(_) => {
            let file = std::env::temp_dir().join(format!("{name}.sqlite"));
            let file = file.to_string_lossy().into_owned();
            (
                format!("sqlite://{file}?mode=rwc&journal_mode=wal&busy_timeout=20000"),
                Database::File(file),
            )
        }
    }
}

/// Whether the tests run on PostgreSQL.
pub fn postgres() -> bool {
    std::env::var("TEST_DATABASE_URL").is_ok_and(|url| url.starts_with("postgres"))
}

/// An instance's settings and the tests' own migrations, with no provider.
pub fn base(url: &str) -> ApplicationBuilder {
    Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs([
            ("DATABASE_URL", url),
            ("DB_MAX_CONNECTIONS", "4"),
            (
                "APP_KEY",
                "base64:MDEyMzQ1Njc4OWFiY2RlZjAxMjM0NTY3ODlhYmNkZWY=",
            ),
        ])
        .with_migrations(migrations())
}

/// [`base`], with laravel-organization's provider under the feature, and without the rota
/// provider.
pub fn application(url: &str) -> ApplicationBuilder {
    let builder = base(url);
    #[cfg(feature = "organization")]
    let builder = builder.with_providers(|providers| {
        providers.add(laravel_organization::OrganizationServiceProvider::<User>::new());
    });
    builder
}

/// `n` instances on a new, migrated database, their clocks at [`NOW`].
pub async fn cluster(n: usize) -> Cluster {
    cluster_with(n, |url, _| {
        application(url).with_providers(|providers| {
            providers.add(RotaServiceProvider::new());
        })
    })
    .await
}

/// `n` instances on a new, migrated database, each made by `make` from the database's URL and
/// the instance's number, their clocks at [`NOW`].
pub async fn cluster_with(n: usize, make: impl Fn(&str, usize) -> ApplicationBuilder) -> Cluster {
    let (url, database) = new_database();
    let apps: Vec<Application> = (0..n).map(|i| make(&url, i).create()).collect();
    apps[0]
        .command("migrate:fresh --force")
        .await
        .assert_successful();
    #[cfg(feature = "organization")]
    let organization = apps[0].scope(async || organization("Acme").await).await;
    let cluster = Cluster {
        apps,
        url,
        #[cfg(feature = "organization")]
        organization,
        database,
    };
    cluster.travel_to(NOW);
    cluster
}

/// A new organization, owned by a new user.
#[cfg(feature = "organization")]
pub async fn organization(name: &str) -> laravel_organization::Organization {
    use laravel_organization::{HasOrganizations, Organization};

    let owner = user(&format!("{name} owner")).await;
    create!(Organization {
        name,
        owner_id: owner.user_id(),
    })
    .await
    .unwrap()
}

/// The rows of each of the package's tables, every organization's: with the guard off, so on
/// PostgreSQL row-level security alone decides which it shows.
#[cfg(feature = "organization")]
pub async fn rows() -> laravel::Result<Vec<u64>> {
    laravel_organization::without_organization_scope(async {
        let mut rows = Vec::new();
        for table in laravel_rota::TABLES {
            rows.push(db::table(table).count().await?);
        }
        Ok(rows)
    })
    .await
}

static USERS: AtomicU64 = AtomicU64::new(0);

pub async fn user(name: &str) -> User {
    let n = USERS.fetch_add(1, Ordering::Relaxed);
    create!(User {
        name,
        email: format!("{}{n}@example.com", name.to_lowercase().replace(' ', ".")),
        password: "password",
    })
    .await
    .unwrap()
}

pub async fn household(name: &str) -> Household {
    create!(Household {
        id: laravel::str::uuid7(),
        name
    })
    .await
    .unwrap()
}

pub async fn driver(email: &str) -> Driver {
    create!(Driver { email, name: email }).await.unwrap()
}

/// The package's error inside a `laravel::Error`, or a panic naming the error that isn't one.
pub fn error<T: std::fmt::Debug>(result: laravel::Result<T>) -> Error {
    let error = result.expect_err("refused");
    Error::from_laravel(&error)
        .cloned()
        .unwrap_or_else(|| panic!("not the package's error: {error}"))
}

/// The instant `at`, such as `"2027-01-08T17:00:00Z"`.
pub fn instant(at: &str) -> Timestamp {
    at.parse().expect("an instant")
}
