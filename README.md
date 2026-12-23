# laravel-rota

Rotas for [Laravel Rust](https://github.com/laravel/rust-framework): who has it when, from a repeating cycle of days with handovers at a time of day, swaps and rota changes that one side proposes and the other confirms, a plain history, and events, for any model and across clock changes.

> Pass 1 is being built, and nothing is on crates.io yet. This README covers what's on `main`; proposals, the history and the `organization` feature's guide come with their steps.

## Why

Two homes sharing children, an on-call rotation, shift crews, a shared car or a holiday home all need the same thing: a pattern that repeats (week on, week off; every other weekend; 2-2-3), handovers at a time of day, one-off swaps both sides agree to, and a straight answer to "who has it now, and until when?". This package is that, as Laravel-style models and events, worked out on the rota's wall clock so a 17:00 handover stays at 17:00 when the clocks change.

## Installation

Requires Rust 1.99 or newer and `laravel-rust` 0.4.0, on SQLite, PostgreSQL or MySQL.

```toml
[dependencies]
laravel-rota = { git = "https://github.com/riseno/laravel-rota" }
# laravel-rota = { git = "https://github.com/riseno/laravel-rota", features = ["organization"] }   # laravel-organization 0.4
```

## At a glance

```rust,no_run
# use laravel::time::civil::{Weekday, date, time};
# use laravel_rota::prelude::*;
# #[laravel::model::model] pub struct Household { pub id: laravel::str::Uuid }
# async fn example(providers: &mut laravel::foundation::Providers, park_road: Household, jordans: Household) -> laravel::Result<()> {
// Setup: src/app.rs and src/models/household.rs
providers.add(RotaServiceProvider::new());                   // the rota_* tables, JSON errors
impl HasRotas for Household {}                               // any model, any key

// A rota from a template, on a time zone's wall clock
let rota = Rota::create()
    .name("Maya and Leo")
    .time_zone("Europe/London")
    .pattern(
        Pattern::every_other_weekend(&park_road, &jordans)  // Friday to Monday, every other week
            .starting(date(2027, 1, 4))
            .handover_at(time(17, 0, 0, 0))                 // after school
            .handover_on(Weekday::Monday, time(8, 30, 0, 0)),
    )
    .await?;

// Who has it: on a day, at an instant, over a week
let saturday = rota.on(date(2027, 1, 9)).await?;             // Some(Jordan's)
let now = rota.at(laravel::now()).await?;                    // who, since when, until when
# let (from, until) = (laravel::now().timestamp(), laravel::now().timestamp());
let week = rota.between(from, until).await?;                 // spans for a calendar

// A change made straight away, for a rota one side runs
rota.change(&park_road).swap(date(2027, 1, 16), date(2027, 1, 17), &jordans).await?;
# Ok(()) }
```

The templates are `week_on_week_off`, `every_other_weekend`, `two_two_three`, `fixed_weekday`, `weekly([..; 7])`, `blocks([(&a, 2), (&b, 2), (&a, 5), (&b, 5)])` and `cycle([..])`, any cycle of 1 to 28 days.

## Clock changes

Handovers are times of day in the rota's time zone, turned into instants with laravel-calendar's rule: a time the clocks skip keeps the offset from before the change (a 02:30 handover on the night New York goes forward happens at 03:30 EDT), and a time that happens twice is the first.

## Organizations

With the `organization` feature, each laravel-organization `Organization` has rotas of its own.

```toml
laravel-rota = { git = "https://github.com/riseno/laravel-rota", features = ["organization"] }
```

- **Rotas live in an organization:** a request behind `IdentifyOrganization`, a job with `InOrganization` (a rota event's queued listener with `InRotaOrganization`, below), or `organization.execute(..)`. Outside one, every call fails with `NoCurrentOrganization`, so nothing is read or written without one. A rota of another organization's is `Error::RotaNotFound` to a change, and reads as empty: no members, days or spans.
- **Row-level security** on PostgreSQL: the tables are scoped, so turn it on for them in a migration of yours, and put `row_level_security()` on laravel-organization's provider:

```rust,no_run
// database/migrations/2027_01_01_000000_secure_rota_tables.rs
# #[cfg(feature = "organization")]
pub async fn migrate(tx: &mut laravel::db::Transaction<'_>) -> laravel::Result<()> {
    for table in laravel_rota::TABLES {
        laravel_organization::rls::enable(tx, table).await?;
    }
    Ok(())
}
```

- **Queued listeners** of the package's events run in the rota's organization with `InRotaOrganization`, not laravel-organization's `InOrganization`. An event dispatched inside `organization.execute(..)`, as a scheduled command's is, reaches its queued listeners without the organization, as laravel-rust 0.4 runs after-commit work in a task of its own, outside `execute`. `InRotaOrganization` takes the organization from the event, wherever it was dispatched, and fails the job for good once the organization is trashed, deleted or suspended. Without the feature, leave `middleware` out.

```rust,no_run
# #[cfg(feature = "organization")]
# mod example {
use laravel::event::{Event, listener};
use laravel_rota::Rota;
use laravel_rota::events::{InRotaOrganization, RotaChanged};

pub struct PushHandover;

#[listener(queued)]
impl PushHandover {
    fn middleware(event: &RotaChanged) -> InRotaOrganization {
        InRotaOrganization(event.organization_id)
    }

    async fn handle(event: Event<RotaChanged>) -> laravel::Result<()> {
        // Loaded in the job, so names and meta never sit in the queue...
        let rota = Rota::find_in_organization(event.rota_id).await?;
        Ok(())
    }
}
# }
```

- **Exports and purges** need nothing of yours: every table is a scoped model's, so `acme.export()` has each one's rows as they're stored, and `acme.purge()` deletes them.
- **Nothing is sealed:** names, `meta`, notes and members' keys are stored as given. Keep what needs sealing out of `meta`, or seal it with `laravel_organization::encrypter()` first.

## Many servers

Every change to a rota locks its row, so its changes happen one at a time whichever server makes them: each takes the next `version`, none skipped or shared, a member joins once, and of two swaps of the same days, the one that committed last wins. On PostgreSQL and MySQL that's `SELECT .. FOR UPDATE`; SQLite takes its write lock when the transaction begins. Deadlock victims are retried up to five times. On MySQL the tables compare text as it's written (`utf8mb4_0900_bin`), not as its default collation does, so the keys `Kim` and `kim` are two members. CI runs the suite on SQLite, PostgreSQL 16 (as a role without `BYPASSRLS`) and MySQL 8.4, with tests that race changes and creates from three servers at once.

## Errors

A refusal is a `laravel_rota::Error` inside the `laravel::Error` the call returns, so a handler that returns it with `?` answers its status, and `Error::from_laravel` gets it back to match on. To a JSON request, `RotaServiceProvider` renders it with a short message and a code to match on:

```json
{ "message": "Not a member of this rota", "code": "rota.not_a_member" }
```

With `APP_DEBUG` on, the body also has a `"hint"` for the developer, which names keys and says what to do next, such as `household 0193… isn't a member of rota 0194…`; `error.hint()` gives it too. A page never shows it.

| Error | Status | Code |
| --- | --- | --- |
| `RotaNotFound` | 404 | `rota.not_found` |
| `ProposalNotFound` | 404 | `rota.proposal_not_found` |
| `NotAMember` | 403 | `rota.not_a_member` |
| `NotAllowed` | 403 | `rota.not_allowed` |
| `ProposalClosed` | 409 | `rota.proposal_closed` |
| `ProposalExpired` | 409 | `rota.proposal_expired` |
| `Overlaps` | 409 | `rota.overlaps` |
| `IdTaken` | 409 | `rota.id_taken` |
| `InvalidTimeZone` | 422 | `rota.invalid_time_zone` |
| `InvalidPattern` | 422 | `rota.invalid_pattern` |
| `InvalidSwap` | 422 | `rota.invalid_swap` |
| `EmptyChange` | 422 | `rota.empty_change` |
| `InPast` | 422 | `rota.in_past` |

## License

MIT
