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

## License

MIT
