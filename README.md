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

## Clock changes

Handovers are times of day in the rota's time zone, turned into instants with laravel-calendar's rule: a time the clocks skip keeps the offset from before the change (a 02:30 handover on the night New York goes forward happens at 03:30 EDT), and a time that happens twice is the first.

## License

MIT
