# laravel-rota

Rotas for [Laravel Rust](https://github.com/laravel/rust-framework): who has it when, from a repeating cycle of days with handovers at a time of day, swaps and rota changes that one side proposes and the other confirms, a plain history, and events, for any model and across clock changes.

> Pass 1 is being built, and nothing is on crates.io yet. This README covers what's on `main`; proposals and the `organization` feature's guide come with their steps.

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

## Rotas and members

```rust,no_run
# use laravel_rota::prelude::*;
# #[laravel::model::model] pub struct Household { pub id: laravel::str::Uuid }
# impl HasRotas for Household {}
# async fn example(park_road: Household, jordans: Household, id: laravel::str::Uuid) -> laravel::Result<()> {
// Two homes, and no pattern yet: the first one can be proposed
let rota = Rota::create()
    .name("Maya and Leo")
    .time_zone("Europe/London")
    .meta(serde_json::json!({ "kids": [7, 8] }))    // the application's own details
    .by(&park_road)                                 // its creator, in the history
    .members([&park_road, &jordans])
    .await?;

// A route finds it through the member asking: a 404 for anyone outside it
let mut rota = park_road.rotas().find_or_fail(id).await?;
let all = park_road.rotas().get().await?;           // oldest first; also .limit(n) and .paginate(n)
let theirs = rota.has_member(&jordans).await?;      // true
let members = rota.members().await?;                // Vec<Member>

// Each takes the next version, as `by`, kept in the history
rota.rename(&park_road, "Maya, Leo and Sam").await?;
rota.update_meta(&park_road, serde_json::json!({ "kids": [7, 8, 9] })).await?;
rota.delete().await?;                               // with its patterns, swaps, proposals and history
# Ok(()) }
```

- **Members** are any model with any key, kept as its morph name and its key as text. They're those given with `.members([..])`, and everyone a pattern or a swap gives days to. In 0.1 a member stays one.
- **`by`** is who did it, for the history. The package doesn't check that they're a member: an on-call rota's lead may run it from outside. The application decides who may rename, change or delete a rota.
- **`version`** goes up by one with every change, a new name and new `meta` too, so it makes an ETag.
- **Events:** `RotaCreated`, `RotaUpdated { version }` and `RotaDeleted`, each with `organization_id` and `rota_id`.

## Reading who has it

```rust,no_run
# use laravel::time::civil::date;
# use laravel_rota::prelude::*;
# #[laravel::model::model] pub struct Household { pub id: laravel::str::Uuid }
# impl HasRotas for Household {}
# async fn example(rota: Rota, from: laravel::time::Timestamp, until: laravel::time::Timestamp) -> laravel::Result<()> {
let saturday = rota.on(date(2027, 1, 9)).await?;     // Option<Member>: who has the day after its handover

if let Some(span) = rota.at(laravel::now()).await? { // who has it now, since when and until when
    let home: Option<Household> = span.member.model().await?;
    let ends_at = span.ends_at;                      // None when nobody else ever has a day
}

let week = rota.between(from, until).await?;         // every span overlapping, whole, for a calendar

// What's in effect, for a phone that works the days out itself
let body = serde_json::json!({
    "rota": rota,
    "patterns": rota.patterns().await?,
    "swaps": rota.swaps().await?,
});
# Ok(()) }
```

- **A day belongs to the member who has it after that day's handover.** They take over at its handover time and keep it until the handover of the next day that's someone else's.
- **`between`** gives whole spans: the first may start before `from`, and the last end after `until`. A span is exact however long, across pattern changes and swaps.
- **`patterns()`** come earliest first, each in effect until the next one starts. **`swaps()`** come in the order they were agreed, and a later one wins on the days they share.
- **The JSON is compact,** so a phone can do the same sum offline. A pattern is `{starts_on, anchor_on, members: [{member_type, member_id}], days: [0, 0, 1, ..], handover_at: "17:00:00", handover_on: {"monday": "08:30:00"}}`, and a swap is `{starts_on, ends_on, member}`. Both read back with serde.

## History

```rust,no_run
# async fn example(rota: laravel_rota::Rota) -> laravel::Result<()> {
let recent = rota.history().latest().limit(20).get().await?;   // newest first
let page = rota.history().paginate(25).await?;                 // oldest first, from ?page=

for line in recent {
    let what = line.action;          // Created, Updated, Changed, Proposed, Accepted, ..
    let who = line.by();             // Option<Member>: None for what the package did itself
    let change = line.proposal_id;   // the proposal it was about: None for a rota made or updated
    let version = line.version;      // the rota's version after it
}
# Ok(()) }
```

- **One line per thing that happened,** with who and when. There are no counts or tallies of who did what.
- **A deleted rota's history goes with it.**

## Proposals

```rust,no_run
# use laravel::time::civil::date;
# use laravel_rota::prelude::*;
# async fn example(rota: Rota, park_road: impl HasRotas, jordans: impl HasRotas, client_id: laravel::str::Uuid) -> laravel::Result<()> {
// Park Road asks for Jordan's to have the weekend of the 16th, and to take the 23rd back
let proposal = rota
    .propose(&park_road)
    .swap(date(2027, 1, 16), date(2027, 1, 17), &jordans)
    .swap(date(2027, 1, 23), date(2027, 1, 24), &park_road)    // a trade: one answer for both
    .note("Grandma's birthday")
    .id(client_id)                                             // a retry returns the same proposal
    .await?;                                                   // open until the 16th's handover

// Jordan's answers: accepting puts it in the rota, as a straight change does
proposal.accept(&jordans).await?;      // or .decline(&jordans), or Park Road's .withdraw(&park_road)

// What's waiting for an answer, newest first
let waiting = rota.proposals().open().get().await?;
let one = rota.proposals().find_or_fail(proposal.id).await?;  // a 404 for another rota's
# Ok(()) }
```

- **Proposing** needs a member of the rota, or it's `NotAMember`. A new pattern is proposed the same way, with `.pattern(..)`, and so can a rota's first: make it with `.members([..])` and no pattern.
- **Answering.** Accepting and declining are for another member by default: override `HasRotas::can_answer` to say who, such as a lead. Only the proposer may withdraw. Anyone else is `NotAllowed`, and a proposal answered already is `ProposalClosed`.
- **Accepting** checks again that the change starts today or later in the rota's time zone (`InPast`), then puts it in the rota under the rota's lock, so two answers at once can't both win.
- **Overlaps.** A swap that shares a day with another open swap proposal is refused, and so is a new pattern while another is open (`Overlaps`): answer or withdraw that first. Accepted swaps don't count, as a later swap wins on the days they share, so a swap can be swapped back. A straight change isn't held up by open proposals.
- **Retries.** `.id(uuid)` with a new UUID for each change makes a retry, from the same member to the same rota, return what the first try made. Anyone else's is `IdTaken`.
- **Every step** takes the rota's next version, a line of history and an event: `ProposalMade`, then `ProposalAnswered` with the answer, and `RotaChanged` too when it's accepted.

## Expiry and the schedule

```rust,no_run
# use laravel::time::ToSpan;
# use laravel::time::civil::date;
# use laravel_rota::prelude::*;
# async fn example(rota: Rota, park_road: impl HasRotas, jordans: impl HasRotas) -> laravel::Result<()> {
let proposal = rota
    .propose(&park_road)
    .swap(date(2027, 1, 16), date(2027, 1, 17), &jordans)
    .expires_at(laravel::now().checked_add(2.days())?)      // sooner than the default only
    .await?;

if proposal.is_open() { /* show Accept and Decline */ }
# Ok(()) }
```

- **When.** A proposal expires at the handover of its first day, when that day's member would take over, or sooner with `.expires_at(at)`. One that no one could answer in time is refused with `InPast`, such as a swap of today after today's handover.
- **`rota:expire`** runs every minute in the scheduler, so run `schedule:run` every minute from cron, or `schedule:work` in development. It marks the proposals no one answered expired, in every organization, each under its rota's lock, with a line of history and `ProposalAnswered { status: Expired }`. It's safe on every server at once.
- **An answer that comes too late,** after `expires_at` but before the command ran, marks the proposal expired, as the command would, and is refused with `ProposalExpired`. `is_open()` and `proposals().open()` leave such a proposal out either way.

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
