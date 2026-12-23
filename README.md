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

## License

MIT
