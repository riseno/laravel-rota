# laravel-rota

Rotas for [Laravel Rust](https://github.com/laravel/rust-framework): who has it when, from a repeating cycle of days with handovers at a time of day, swaps and pattern changes that one member proposes and another accepts, a plain history, and events, for any model and across clock changes. Custody between two homes, on-call and shift rotas, a shared car, a holiday home or chore turns. With the `organization` feature, each laravel-organization organization has rotas of its own.

> 0.1.0 is unreleased: nothing is on crates.io yet, so depend on the Git repository.

## At a glance

```rust,no_run
# use laravel::time::civil::{Weekday, date, time};
# use laravel_rota::prelude::*;
# #[laravel::model::model] pub struct Household { pub id: laravel::str::Uuid }
# async fn example(providers: &mut laravel::foundation::Providers, park_road: Household, jordans: Household) -> laravel::Result<()> {
// Setup: src/app.rs and src/models/household.rs
providers.add(RotaServiceProvider::new());          // the rota_* tables, rota:expire, JSON errors
impl HasRotas for Household {}                      // any model, any key

// Two homes, every other weekend, on London's wall clock
let rota = Rota::create()
    .time_zone("Europe/London")
    .members([&park_road, &jordans])
    .pattern(
        Pattern::every_other_weekend(&park_road, &jordans)  // Jordan's: Friday to Monday, every other week
            .starting(date(2027, 1, 4))
            .handover_at(time(17, 0, 0, 0))                 // after school
            .handover_on(Weekday::Monday, time(8, 30, 0, 0)),
    )
    .await?;

// Who has it: on a day, or now and until when
let saturday = rota.on(date(2027, 1, 9)).await?;    // Some(Jordan's)
let now = rota.at(laravel::now()).await?;           // Span { member, starts_at, ends_at }

// Park Road asks Jordan's to have the weekend of the 16th too, and Jordan's says yes
let proposal = rota.propose(&park_road).swap(date(2027, 1, 16), date(2027, 1, 17), &jordans).await?;
proposal.accept(&jordans).await?;                   // in the rota: version 3, RotaChanged
# Ok(()) }
```

Every type, method, event, table and message is in the [reference](docs/api.md).

## Contents

- [Install](#install)
- [Make a rota](#make-a-rota)
- [Read who has it](#read-who-has-it)
- [Propose a change](#propose-a-change)
- [Expiry and the schedule](#expiry-and-the-schedule)
- [Change it straight away](#change-it-straight-away)
- [Find a member's rotas](#find-a-members-rotas)
- [Rename, meta and delete](#rename-meta-and-delete)
- [Who may do what](#who-may-do-what)
- [History](#history)
- [Events](#events)
- [When a call is refused](#when-a-call-is-refused)
- [Clock changes](#clock-changes)
- [Test your app](#test-your-app)
- [Organizations](#organizations)
- [Many servers at once](#many-servers-at-once)
- [Not supported yet](#not-supported-yet)
- [Testing the crate](#testing-the-crate)

## Install

```toml
[dependencies]
laravel-rota = { git = "https://github.com/riseno/laravel-rota" }
# laravel-rota = { git = "https://github.com/riseno/laravel-rota", features = ["organization"] }
```

laravel-rota 0.1 is for laravel-rust 0.4.0 and, with the feature, laravel-organization 0.4. It needs Rust 1.99 or newer. `laravel new app --rust` makes a laravel-rust 0.5 app, so pin its `laravel-rust` line to 0.4.0 and keep the features it has:

```toml
laravel-rust = { version = "=0.4.0", features = ["database-postgres"] }   # the starter's features
```

```rust,no_run
# use laravel::Application;
// src/app.rs
Application::configure().with_providers(|providers| {
    providers.add(laravel_rota::RotaServiceProvider::new());
});
```

```rust,no_run
// src/models/household.rs: a model that has days in rotas
use laravel::model::model;
use laravel_rota::HasRotas;

#[model]
pub struct Household {
    pub id: laravel::str::Uuid,
    pub name: String,
}

impl HasRotas for Household {}
```

Any model has days the same way, whatever its key: an `i64`, a `u64`, a `Uuid` or a `String`. Then `cargo run -- migrate`: the package keeps six tables, `rota_rotas`, `rota_members`, `rota_patterns`, `rota_swaps`, `rota_proposals` and `rota_history`, on SQLite, PostgreSQL or MySQL. Proposals expire on a schedule the package registers itself, so add the scheduler's cron entry:

```text
* * * * * cd /path/to/your-app && ./your-app schedule:run >> /dev/null 2>&1
```

## Make a rota

```rust,no_run
# use laravel::time::civil::{date, time};
# use laravel_rota::prelude::*;
# async fn example<H: HasRotas>(park_road: H, jordans: H) -> laravel::Result<()> {
let rota = Rota::create()
    .name("Maya and Leo")
    .time_zone("Europe/London")                     // UTC by default
    .meta(serde_json::json!({ "kids": [7, 8] }))    // the application's own details
    .by(&park_road)                                 // its creator, in the history
    .members([&park_road, &jordans])                // before any pattern gives them days
    .pattern(                                       // optional, and may start in the past
        Pattern::week_on_week_off(&park_road, &jordans)
            .starting(date(2027, 1, 4))
            .handover_at(time(17, 0, 0, 0)),
    )
    .await?;
# Ok(()) }
```

| Template | The cycle |
| --- | --- |
| `Pattern::week_on_week_off(&a, &b)` | Seven days each, from the anchor |
| `Pattern::every_other_weekend(&home, &weekend)` | `weekend` has Friday to Sunday of the start's week and of every other week after it |
| `Pattern::two_two_three(&a, &b)` | `aabbaaa bbaabbb`, from a Monday |
| `Pattern::fixed_weekday(&home, Weekday::Wednesday, &b)` | `b` every Wednesday, `home` the rest |
| `Pattern::weekly([&a, &a, &a, &b, &b, &b, &b])` | A week, Monday first |
| `Pattern::blocks([(&a, 2), (&b, 2), (&a, 5), (&b, 5)])` | Runs of days: 2-2-5-5 |
| `Pattern::cycle([&sam, &kim, &alex])` | Any cycle of 1 to 28 days, a member a day |

- **`.starting(day)`** is required: the first day the pattern is in effect. The weekly templates' cycle starts on the Monday on or before it. `.anchored_on(day)` starts the cycle elsewhere, to keep a rotation's turn across a change that starts mid-cycle.
- **Handovers** happen at midnight unless `.handover_at(time)` says otherwise, and `.handover_on(weekday, time)` gives a weekday its own time, such as Monday's school drop-off.
- **A day belongs to the member who has it after that day's handover.** They take over at its handover time and keep it until the handover of the next day that's someone else's.
- **Members** are the models given with `.members([..])`, of one type per call, and everyone a pattern gives days to. Each is kept as its morph name and its key as text. In 0.1 a member stays one.
- **A swap gives days, not a say:** its member, such as a grandparent given a weekend, has those days and isn't a member by that, so they can't propose, answer or change the rota.
- **The member with the rest of the days comes first** in `every_other_weekend` and `fixed_weekday`, and the one with the first days in the others.
- **A rota may start with members and no pattern,** so its first pattern can be proposed by one member and accepted by another, as two homes sharing children agree on one. A proposed pattern starts today or later, a rota's first too: only the one a rota is made with, `.pattern(..)` here, may start in the past. To keep a cycle that began before, anchor it there: `.anchored_on(date(2027, 1, 4)).starting(today)`.
- **`.id(uuid)`,** a new random UUID from the client, makes a retried create, from the same `by`, return the rota the first try made, on any server. Anyone else's is `IdTaken`.
- **`by`** is kept as the creator and in the history. It doesn't make them a member.
- **Refused:** an unknown time zone (`InvalidTimeZone`), and a pattern with no start, or a cycle of more than 28 days (`InvalidPattern`).

## Read who has it

```rust,no_run
# use laravel::time::civil::date;
# use laravel_rota::prelude::*;
# #[laravel::model::model] pub struct Household { pub id: laravel::str::Uuid }
# impl HasRotas for Household {}
# async fn example(rota: Rota, from: laravel::time::Timestamp, until: laravel::time::Timestamp) -> laravel::Result<()> {
let saturday = rota.on(date(2027, 1, 9)).await?;     // Option<Member>: who has the day after its handover

if let Some(span) = rota.at(laravel::now()).await? { // who has it now, since when and until when
    let home: Option<Household> = span.member.find_in(Household::query()).await?;  // Household::scoped() in an organization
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

- **`on(day)`** is `None` before the first pattern starts, and **`at(instant)`** before the first handover.
- **`between`** gives whole spans: the first may start before `from`, and the last end after `until`. A span is exact however long, across pattern changes and swaps.
- **`span.member.is(&model)`** says whether it's that model, and **`find_in(query)`** loads it with the query your application reads that model with: `None` for another kind of model, or one that's gone or out of the query's reach. A model that belongs to a laravel-organization organization is read with `Household::scoped()`, so it's found in the current organization alone, and outside one it fails closed; its unscoped `Household::query()` is refused by the guard.
- **`patterns()`** come earliest first, each in effect until the next one starts. **`swaps()`** come in the order they were agreed, and a later one wins on the days they share.
- **The JSON is compact,** so a phone can do the same sum offline. A pattern is `{starts_on, anchor_on, members: [{member_type, member_id}], days: [0, 0, 1, ..], handover_at: "17:00:00", handover_on: {"monday": "08:30:00"}}`, and a swap is `{starts_on, ends_on, member}`. Both read back with serde, and `rota.version` makes an ETag.
- **The `Rota` in hand keeps the version it was read at:** a proposal, an answer or a change takes the next one, so `rota.fresh().await?` reads it again, as for a response after `propose`. `rename` and `update_meta` reload it themselves.
- **An ETag from `version` misses an expiry for up to a minute:** `is_open()` and `proposals().open()` drop a proposal at its `expires_at`, and the version moves when `rota:expire` marks it, within the minute. A client that shows open proposals checks `expires_at` itself, or keeps its cached copy for less than a minute.

## Propose a change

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

- **Proposing** needs a member of the rota, or it's `NotAMember`. A new pattern is proposed the same way, with `.pattern(..)`, and so can a rota's first.
- **Answering.** Accepting and declining are for another member by default, which suits two sides. With more members, any of them but the proposer may answer, so override `HasRotas::can_answer` to say who, such as a lead. Only the proposer may withdraw. Anyone else is `NotAllowed`, someone who isn't a member is `NotAMember`, and a proposal answered already is `ProposalClosed`.
- **Accepting** checks again that the change starts today or later in the rota's time zone (`InPast`), then puts it in the rota under the rota's lock, so of two answers at once, one wins and the other is `ProposalClosed`.
- **Overlaps.** A swap that shares a day with another open swap proposal is refused, and so is a new pattern while another is open (`Overlaps`): answer or withdraw that first. Accepted swaps don't count, as a later swap wins on the days they share, so a swap can be swapped back.
- **Retries.** `.id(uuid)` with a new UUID for each change makes a retry, from the same member to the same rota, on any server, return what the first try made, whatever it's become since. Anyone else's, or another rota's, is `IdTaken`, in another organization's too, so a client makes each ID a new random UUID (v4 or v7), never one worked out from the change.
- **Every step** takes the rota's next version, a line of history and an event: `ProposalMade`, then `ProposalAnswered` with the answer, and `RotaChanged` too when it's accepted.

```rust,no_run
use laravel::model::model;
use laravel_rota::{HasRotas, Proposal};

#[model]
pub struct User {
    pub id: i64,
    pub lead: bool,
}

// A crew's lead answers its proposals, and no one answers their own
impl HasRotas for User {
    async fn can_answer(&self, proposal: &Proposal) -> laravel::Result<bool> {
        Ok(self.lead && !proposal.is_by(self))
    }
}
```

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

- **When.** A proposal expires at the handover of its first day, when that day's member would take over, or a new pattern's own handover on its start, or sooner with `.expires_at(at)`. One that no one could answer in time is refused with `InPast`, such as a swap of today after today's handover.
- **`rota:expire`** runs every minute in the scheduler, so run `schedule:run` every minute from cron, or `schedule:work` in development. It marks the proposals no one answered expired, in every organization, each under its rota's lock, with a line of history and `ProposalAnswered { status: Expired }`. It's safe on every server at once.
- **An answer that comes too late,** after `expires_at` but before the command ran, is refused with `ProposalExpired` and changes nothing, so it's the same in a request that rolls back with the refusal, as one does under `row_level_security()`. The command marks the proposal expired within the minute, with its history line and event, and `is_open()` and `proposals().open()` leave it out already.

## Change it straight away

```rust,no_run
# use laravel::time::civil::date;
# use laravel_rota::prelude::*;
# async fn example(rota: Rota, lead: impl HasRotas, sam: impl HasRotas, kim: impl HasRotas) -> laravel::Result<()> {
// An on-call rota its lead runs: no one is asked
rota.change(&lead).swap(date(2027, 1, 16), date(2027, 1, 17), &sam).await?;
rota.change(&lead)
    .pattern(Pattern::cycle([Member::of(&sam), Member::of(&kim)]).starting(date(2027, 2, 1)))
    .await?;
# Ok(()) }
```

- **A straight change is a proposal accepted as it's made,** so it returns a `Proposal`, its history line points to it, and `RotaChanged` is dispatched. `.note(..)` and `.id(..)` work as they do for a proposal.
- **`by` must be a member** (`NotAMember`): a lead who runs a rota without days in it is named with `.members([&lead])` when it's made. The application decides which members may change it straight away, and open proposals don't hold a straight change up.
- **A change starts today or later** in the rota's time zone (`InPast`): past days keep what they had. A swap needs a pattern from its first day (`InvalidSwap`).
- **A new pattern** replaces the patterns that start on or after it. The days before keep theirs.

## Find a member's rotas

```rust,no_run
# use laravel_rota::prelude::*;
# async fn example(park_road: impl HasRotas, jordans: impl HasRotas, id: laravel::str::Uuid) -> laravel::Result<()> {
// Where a route starts: a 404 for anyone who isn't in the rota
let rota = park_road.rotas().find_or_fail(id).await?;

let all = park_road.rotas().get().await?;           // oldest first; also .first(), .limit(n) and .find(id)
let page = park_road.rotas().paginate(25).await?;   // from the request's ?page=
let theirs = rota.has_member(&jordans).await?;      // true
let members = rota.members().await?;                // Vec<Member>, in the order they joined
# Ok(()) }
```

- **`find_or_fail`** is `RotaNotFound`, a `404`, for a rota the member isn't in, so a route that starts from the signed-in member never shows another's rota.
- **`Rota::find_in_organization(id)`** finds a rota whoever asks, for jobs and admin screens.

## Rename, meta and delete

```rust,no_run
# use laravel_rota::prelude::*;
# async fn example(mut rota: Rota, park_road: impl HasRotas) -> laravel::Result<()> {
rota.rename(&park_road, "Maya, Leo and Sam").await?;                          // RotaUpdated
rota.update_meta(&park_road, serde_json::json!({ "kids": [7, 8, 9] })).await?;
rota.delete(&park_road).await?;               // with its members, patterns, swaps, proposals and history
# Ok(()) }
```

- **`rename` and `update_meta`** take the next version, add a history line as `by` and reload `rota`. `meta` is stored as given.
- **`delete`** takes every row of the rota with it, and dispatches `RotaDeleted`. A second delete is `RotaNotFound`.
- **`by` must be a member** here too, or it's `NotAMember`: the application decides which members may.

## Who may do what

```rust,no_run
# use laravel_rota::prelude::*;
# async fn example(home: impl HasRotas, rota_id: laravel::str::Uuid, proposal_id: laravel::str::Uuid) -> laravel::Result<()> {
// POST /custody/{rota}/proposals/{proposal}/accept, by a parent of `home`
let rota = home.rotas().find_or_fail(rota_id).await?;              // a 404 unless the home is in it
let proposal = rota.proposals().find_or_fail(proposal_id).await?;  // a 404 for another rota's
proposal.accept(&home).await?;                                     // a 403 for its proposer
# Ok(()) }
```

- **The package checks** the organization, that `by` is a member for every change, proposal, answer, rename and delete (`NotAMember`), that only the proposer withdraws, and `can_answer` for accepts and declines.
- **Your application checks** that the signed-in user may act as `by`, such as a parent of that home, and starts each route from `member.rotas().find_or_fail(id)`.
- **Members come from your models,** as `&model` or `Member::of(&model)`. A `Member`, `Swap` or `Pattern` read from a request's JSON names whoever the client wrote, so check who it names before passing it on.
- **Sizes are yours to limit:** names, notes and `meta` are stored as given, and `between(from, until)` returns every span in the window, so keep the window a calendar's.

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

- **One line per thing that happened,** with who and when: created, updated, changed, proposed, accepted, declined, withdrawn and expired. There are no counts or tallies of who did what.
- **Every change of days points to its proposal,** a straight change's too, so `rota.proposals().find_or_fail(id)` says what it was.
- **A deleted rota's history goes with it.**

## Events

```rust,no_run
use laravel::event::{Event, listener};
use laravel_rota::Rota;
use laravel_rota::events::ProposalMade;

pub struct AskTheOtherHome;

#[listener(queued)]
impl AskTheOtherHome {
    async fn handle(event: Event<ProposalMade>) -> laravel::Result<()> {
        // Loaded in the job, so names, notes and meta never sit in the queue...
        let Some(rota) = Rota::find_in_organization(event.rota_id).await? else {
            return Ok(());
        };
        let proposal = rota.proposals().find_or_fail(event.proposal_id).await?;
        // ...tell every member but proposal.proposer()
        Ok(())
    }
}
```

| Event | Fields, with `organization_id` and `rota_id` | When |
| --- | --- | --- |
| `RotaCreated` | | `Rota::create()` |
| `RotaUpdated` | `version` | `rename`, `update_meta` |
| `RotaDeleted` | | `delete` |
| `RotaChanged` | `proposal_id`, `version` | A straight change, or a proposal accepted |
| `ProposalMade` | `proposal_id` | `propose` |
| `ProposalAnswered` | `proposal_id`, `status` | Accepted, declined, withdrawn or expired |

- **They're in `laravel_rota::events`,** and carry IDs, never names or notes, so they're safe to queue.
- **Each is dispatched inside the transaction that made the change,** and heard once it commits, never for one that rolled back.
- **With the `organization` feature,** a queued listener runs in its rota's organization with `InRotaOrganization`, as [Organizations](#organizations) shows.

## When a call is refused

A refusal is a `laravel_rota::Error` inside the `laravel::Error` the call returns, so a handler that returns it with `?` answers its status, and `Error::from_laravel` gets it back to match on. To a JSON request, `RotaServiceProvider` renders it with a short message and a code to match on:

```json
{ "message": "Not a member of this rota", "code": "rota.not_a_member" }
```

With `APP_DEBUG` on, the body also has a `"hint"` for the developer, which names keys and says what to do next, such as `household 0193… isn't a member of rota 0194…`; `error.hint()` gives it too. A page never shows it.

```rust,no_run
# use laravel::time::civil::date;
# use laravel_rota::prelude::*;
# async fn example(rota: Rota, park_road: impl HasRotas, jordans: impl HasRotas) -> laravel::Result<()> {
match rota.propose(&park_road).swap(date(2027, 1, 16), date(2027, 1, 17), &jordans).await {
    Ok(proposal) => { /* tell Jordan's */ }
    Err(error) if matches!(Error::from_laravel(&error), Some(Error::Overlaps { .. })) => { /* show the open one */ }
    Err(error) => return Err(error),
}
# Ok(()) }
```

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

## Clock changes

```rust,no_run
# use laravel::time::civil::{date, time};
# use laravel_rota::prelude::*;
# async fn example<H: HasRotas>(day: H, night: H) -> laravel::Result<()> {
// A 02:30 handover in New York: on the night the clocks go forward, it happens at 03:30 EDT
let rota = Rota::create()
    .time_zone("America/New_York")
    .pattern(Pattern::cycle([&day, &night]).starting(date(2027, 3, 1)).handover_at(time(2, 30, 0, 0)))
    .await?;
# Ok(()) }
```

Handovers are times of day on the rota's wall clock, so a 17:00 handover stays at 17:00 when the clocks change. They become instants by laravel-calendar's rule:

- **A time the clocks skip keeps the offset from before.** London's 01:30 on 28 March 2027 happens at 02:30 BST.
- **A time that happens twice is the first.** London's 01:30 on 31 October 2027 is 00:30 UTC, in BST.
- **`at(instant)` compares instants, not clock times.** At 02:15 BST on the night the clocks go forward, a 01:30 handover hasn't happened yet; at the second 01:15 on the night they go back, it has.
- **A skipped midnight moves to the end of the gap:** Santiago's midnight handover on Sunday 5 September 2027 is at 01:00 that day.

## Test your app

```rust,no_run
# use laravel::testing::prelude::*;
# use laravel::time::civil::date;
# use laravel_rota::events::ProposalMade;
# use laravel_rota::prelude::*;
# async fn example(app: laravel::Application, rota: Rota, park_road: impl HasRotas, jordans: impl HasRotas) -> laravel::Result<()> {
let events = laravel::event::fake();
let proposal = rota.propose(&park_road).swap(date(2027, 1, 16), date(2027, 1, 17), &jordans).await?;
events.assert_dispatched::<ProposalMade>();

// Past its first handover, nobody having answered
app.travel_to("2027-01-16T17:00:00Z".parse::<laravel::time::Timestamp>().expect("an instant"));
app.command("rota:expire")
    .await
    .assert_successful()
    .assert_error_output_contains("Proposals expired: 1.");   // a status line, on stderr
# Ok(()) }
```

- **The package reads `laravel::now()`,** so `app.travel_to(..)` and `app.travel(..)` move today, `at` and expiry. Pin the clock in tests that use dates: a change before today is `InPast`.
- **`laravel::event::fake()`** records the events, once their transaction commits, and runs none of your listeners.

## Organizations

With the `organization` feature, each laravel-organization `Organization` has rotas of its own.

```rust,no_run
// database/migrations/2027_01_01_000000_secure_rota_tables.rs: row-level security on PostgreSQL
# #[cfg(feature = "organization")]
pub async fn migrate(tx: &mut laravel::db::Transaction<'_>) -> laravel::Result<()> {
    for table in laravel_rota::TABLES {
        laravel_organization::rls::enable(tx, table).await?;
    }
    Ok(())
}
```

- **Rotas live in an organization:** a request behind `IdentifyOrganization`, a job with `InOrganization` (a rota event's queued listener with `InRotaOrganization`, below), or `organization.execute(..)`. Outside one, every call fails with `NoCurrentOrganization`, so nothing is read or written without one.
- **Another organization's rota is out of reach.** Held from before, it's `RotaNotFound` to a change, a proposal, an answer, a rename or a delete, and reads as empty: no members, days, spans, proposals or history. `member.rotas()` lists the current organization's alone.
- **A member that belongs to the organization,** such as a `#[belongs_to_organization]` `Household`, is loaded through its scope: `span.member.find_in(Household::scoped())` finds it in the current organization alone, and fails closed outside one.
- **Row-level security** on PostgreSQL: the tables are scoped, so turn it on for them in a migration of yours, as above, and put `row_level_security()` on laravel-organization's provider. `rota:expire` reads every organization's due proposals past it and expires each in its own.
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
        let rota = Rota::find_in_organization(event.rota_id).await?;
        Ok(())
    }
}
# }
```

- **Exports and purges** need nothing of yours: every table is a scoped model's, so `acme.export()` has each one's rows as they're stored, and `acme.purge()` deletes them.
- **Nothing is sealed:** names, `meta`, notes and members' keys are stored as given. Keep what needs sealing out of `meta`, or seal it with `laravel_organization::encrypter()` first.

## Many servers at once

- **Every change to a rota locks its row,** so its changes happen one at a time whichever server makes them: each takes the next `version`, none skipped or shared, a member joins once, and of two swaps of the same days, the one that committed last wins. On PostgreSQL and MySQL that's `SELECT .. FOR UPDATE`; SQLite takes its write lock when the transaction begins. Deadlock victims are retried up to five times.
- **Of two answers to one proposal at once,** one wins and the other is `ProposalClosed`; of two proposals of one day, one is open and the other is `Overlaps`; an accept as `rota:expire` runs records the expiry once. Retries of one `.id(..)` make one proposal, and the same ID sent to another rota at the same moment is `IdTaken`; retries of a create with its `.id(..)` make one rota.
- **On MySQL the tables compare text as it's written** (`utf8mb4_0900_bin`), not as its default collation does, so the keys `Kim` and `kim` are two members.
- **`tests/distributed.rs`** races these on two and three servers, on SQLite, PostgreSQL 16 (as a role without `BYPASSRLS`) and MySQL 8.4, as CI does.

## Not supported yet

- Changing a rota's time zone.
- Removing a member: in 0.1 a member stays one.
- Holidays as a layer of their own: swap their days.
- Changes that start before today: past days keep what they had. Only the pattern a rota is made with, `Rota::create().pattern(..)`, may start in the past; a proposed one, a rota's first too, starts today or later.
- Swaps of part of a day: a swap is whole days, from handover to handover.
- Reminders before a handover: schedule them from `at` and `between`.
- Handing spans to laravel-calendar's feeds.
- Reading a window of swaps: `swaps()` and every read of who has it load all of a rota's swaps, which is fine for years of a custody rota, not for one that collects thousands.

## Testing the crate

`cargo test --all-features` runs everything on SQLite. [docs/api.md](docs/api.md#testing-the-crate) says how to run it on PostgreSQL and MySQL, as CI does.

## License

MIT
