# laravel-rota API reference

Every public item, by type. `M` is any model that implements `HasRotas`. Async calls return `laravel::Result<..>`; the package's refusals are an [`Error`](#error) inside it. Dates are `laravel::time::civil::Date`, instants `laravel::time::Timestamp`, IDs `laravel::str::Uuid`.

## Setup

| Item | What it does |
| --- | --- |
| `RotaServiceProvider::new()` | Registers the `rota_*` migrations, `rota:expire` every minute, and the JSON body of an [`Error`](#error) |
| `TABLES` | `["rota_rotas", "rota_members", "rota_patterns", "rota_swaps", "rota_proposals", "rota_history"]`, for a migration of yours, such as one that runs `laravel_organization::rls::enable` on each |
| `MAX_DAYS` | `28`: the longest cycle a pattern may have |
| `prelude::*` | `Error`, `HasRotas`, `Member`, `Pattern`, `Proposal`, `ProposalStatus`, `Rota`, `RotaServiceProvider`, `Span` |

## `HasRotas`

A model that has days in rotas, with an empty `impl`. Its key may be `i64`, `u64`, `Uuid` or `String`: rows keep the model's morph name and its key as text.

| Method | Returns |
| --- | --- |
| `rotas()` | [`Rotas`](#rotas): the rotas it's a member of, the oldest first |
| `can_answer(&Proposal)` | `bool`, by default whether someone else proposed it, so with more than two members, any of the others. Override it to say who may accept or decline, such as a lead. Asked of members only |

### `Rotas`

| Method | Returns |
| --- | --- |
| `.limit(n)` | At most `n` |
| `.get()` | `Vec<Rota>` |
| `.first()` | `Option<Rota>`: the oldest |
| `.find(id)` | `Option<Rota>`, while it's a member of the rota |
| `.find_or_fail(id)` | `Rota`, or `Error::RotaNotFound` (`404`) for a rota it isn't in: where a route starts |
| `.paginate(per_page)` | `laravel::pagination::Paginator<Rota>`, from the request's `page` |

Ordered by ID. IDs are UUIDv7, so that's the order they were made, but for two made in the same millisecond.

## `Member`

Who has days: `member_type` (the morph name, such as `household`) and `member_id` (the key as text). It serializes as `{"member_type", "member_id"}`, and `&M` and `&Member` convert into it, so a swap or a pattern takes either.

| Item | Returns |
| --- | --- |
| `Member::new(member_type, member_id)` | The member, as a row names one |
| `Member::of(&model)` | Any `#[model]` as a member |
| `is(&model)` | `bool`: whether it's that model |
| `find_in(query)` | `Option<T>`: the model, read with `query`, a `laravel::db::Builder<T>`, such as `Household::scoped()` for a model that belongs to a laravel-organization organization (the current organization's alone, and `NoCurrentOrganization` outside one) or `User::query()` for one that doesn't. `None` for another kind of model, or one that's gone or out of the query's reach; only the model whose key is exactly `member_id`. A scoped model's unscoped `query()` is refused by laravel-organization's guard (`UnscopedQuery`) |

## `Rota`

Fields: `id: Uuid`, `name: Option<String>`, `time_zone: String` (IANA), `meta: Value` (`{}` for none), `version: i64` (up by one with every change; a `Rota` in hand keeps the version it was read at, so `fresh()` reads it again), `created_by_type` and `created_by_id: Option<String>`, `created_at`, `updated_at`; `organization_id` isn't serialized. It serializes for a response as it is.

| Method | Returns |
| --- | --- |
| `Rota::create()` | [`PendingRota`](#pendingrota); await it for the `Rota` |
| `Rota::find_in_organization(id)` | `Option<Rota>` in the current organization, whoever asks: for jobs and admin screens; a route uses `member.rotas().find_or_fail(id)` |
| `fresh()` | `Option<Rota>`: it again, as the database has it now, such as at the version a proposal or an answer took; `None` once it's deleted |
| `members()` | `Vec<Member>`, in the order they joined: those it was made with and those its patterns name. A swap's member isn't one by that |
| `has_member(&M or &Member)` | `bool` |
| `on(day)` | `Option<Member>`: who has the day after its handover, with the agreed swaps; `None` before the first pattern starts |
| `at(instant)` | `Option<Span>`: who has it then, from the handover that gave it to them to the next; `None` before the first handover |
| `between(from, until)` | `Vec<Span>`: every span that overlaps, whole, so the first may start before `from` and the last end after `until` |
| `patterns()` | `Vec<Pattern>`: every pattern row, the earliest start first, each in effect until the next starts |
| `swaps()` | `Vec<Swap>`: every agreed swap, in the order they were made; a later one wins on shared days |
| `change(&M)` | [`PendingChange`](#pendingchange) made straight away, as `by`; await it for its `Proposal`, accepted as it's made |
| `propose(&M)` | [`PendingChange`](#pendingchange) that waits for another member's answer; await it for its open `Proposal` |
| `proposals()` | [`Proposals`](#proposals), the latest first |
| `history()` | [`History`](#history), oldest first |
| `rename(&M, name)` | Renames it under its lock, as `by`: the next version, a history line (`Updated`) and `RotaUpdated`; reloads `self` |
| `update_meta(&M, json)` | Replaces `meta` the same way, stored as given |
| `delete(&M)` | Deletes it, as `by`, and through the foreign keys its members, patterns, swaps, proposals and history; `RotaDeleted`. A second delete is `RotaNotFound` |

`by` in `change`, `propose`, `rename`, `update_meta` and `delete` must be a member, or it's `Error::NotAMember`, and it's kept in the history. A lead who runs a rota without days in it is named with `.members([&lead])` when it's made.

### `PendingRota`

| Method | Sets |
| --- | --- |
| `.id(uuid)` | The client's ID, a new random UUID for each rota: a retry with the same ID and the same `by`, on any server, returns the rota the first try made, whatever it's become since; anyone else's, or another organization's, is `Error::IdTaken` |
| `.name(name)` | Its name |
| `.time_zone(name)` | An IANA time zone, `UTC` by default; an unknown one is `Error::InvalidTimeZone` |
| `.meta(json)` | The application's own details, stored as given |
| `.by(&M)` | Its creator, kept on the row and in the history; not a member by that |
| `.members([&a, &b])` | Members before any pattern gives them days, of one type per call; a pattern's members join by themselves, and a swap's don't |
| `.pattern(Pattern)` | Its first pattern, which may start in the past. A proposed pattern, a rota's first too, starts today or later |

Awaiting it makes the rota at version 1, with a history line (`Created`) and `RotaCreated`.

## `Pattern`

A cycle of 1 to 28 days, each with its member, from an anchor, and the time of day each day's member takes over. It serializes as `{starts_on, anchor_on, members: [{member_type, member_id}], days: [0, 0, 1, ..], handover_at: "17:00:00", handover_on: {"monday": "08:30:00"}}` and reads back the same way, refusing a stray member index or weekday, and keeping only the members it gives days to, each once.

| Template | The cycle |
| --- | --- |
| `Pattern::cycle([a, b, ..])` | A member a day, 1 to 28 days, from the start |
| `Pattern::blocks([(a, 2), (b, 2), ..])` | Runs of days, from the start |
| `Pattern::weekly([a; 7])` | A week, Monday first |
| `Pattern::week_on_week_off(a, b)` | `blocks([(a, 7), (b, 7)])` |
| `Pattern::every_other_weekend(home, weekend)` | Two weeks from a Monday: `weekend` has the first Friday to Sunday, `home` the rest |
| `Pattern::fixed_weekday(home, weekday, member)` | A week: `member` on `weekday`, `home` the rest |
| `Pattern::two_two_three(a, b)` | Two weeks from a Monday: `aabbaaa bbaabbb` |

Each takes `&M`, `&Member` or `Member`. The member with the rest of the days comes first in `every_other_weekend` and `fixed_weekday`. `weekly`, `every_other_weekend`, `fixed_weekday` and `two_two_three` are weekly: their cycle starts on the Monday on or before the start.

| Method | Sets or returns |
| --- | --- |
| `.starting(day)` | The first day it's in effect: required, or it's `Error::InvalidPattern` |
| `.anchored_on(day)` | The cycle's first day, when it isn't the start (or its Monday) |
| `.handover_at(time)` | Every handover's time of day, midnight by default |
| `.handover_on(weekday, time)` | That weekday's handovers' own time |
| `starts_on()` | `Option<Date>` |
| `anchor_on()` | `Option<Date>`: the anchor, or the start, or a weekly pattern's Monday |
| `cycle_length()` | `usize` |
| `members()` | `&[Member]`: each once, in the order they first have a day |
| `member_on(day)` | `Option<&Member>` by the cycle alone, before or after the start |
| `handover_time(day)` | `Time`: that day's handover time |

## `Swap` and `Span`

`Swap { starts_on, ends_on, member }`: days that go to `member` in place of the pattern's, both included. It gives days and no say: its member isn't a member of the rota by that. `Swap::new(from, until, &M or &Member)`. It serializes as `{starts_on, ends_on, member}`. `starts_on` after `ends_on` is `Error::InvalidSwap`.

`Span { member, starts_at, ends_at: Option<Timestamp> }`: a run of days one member has, from the handover that gives it to them to the next. `ends_at` is `None` only when nobody else ever has a day; a long single-member stretch is jumped to the next pattern or swap, so a span is exact however long.

## `PendingChange`

What `rota.change(&by)` and `rota.propose(&by)` return: swaps or a new pattern, not both. Awaiting it locks the rota.

| Method | Sets |
| --- | --- |
| `.swap(from, until, &M or &Member)` | These days, both included, go to that member; call it again for more, such as a trade |
| `.pattern(Pattern)` | A new pattern from its start, in place of those that start on or after it |
| `.note(text)` | What the proposer says about it, kept as `Proposal::note` |
| `.id(uuid)` | The client's ID, a new UUID for each change: a retry from the same member to the same rota, on any server, returns what the first try made, whatever it's become since; anyone else's, or another rota's, is `Error::IdTaken` |
| `.expires_at(instant)` | A proposal's expiry, when it's sooner than the default: the handover of its first day, or a new pattern's own handover on its start |

Refused with `EmptyChange` (neither or both), `InvalidSwap` (one that ends before it starts, or starts before the first pattern), `InvalidPattern`, `InPast` (a first day before today in the rota's time zone, or a proposal no one could answer before it expires), `NotAMember` (a `by` who isn't one), `Overlaps` (a proposal sharing a day with an open swap proposal, or a pattern while another is open) and `RotaNotFound`.

A straight change is stored as a proposal accepted as it's made: it applies the change, takes the next version, adds a history line (`Changed`) and dispatches `RotaChanged`. A proposal takes the next version, adds a line (`Proposed`) and dispatches `ProposalMade`. Open proposals don't hold a straight change up.

## `Proposal`

A model of `rota_proposals`. Fields: `id: Uuid`, `rota_id`, `status: ProposalStatus`, `change: Change`, `note: Option<String>`, `expires_at: Timestamp`, `proposed_by_type`, `proposed_by_id`, `answered_by_type` and `answered_by_id: Option<String>`, `answered_at: Option<Timestamp>`, `created_at`, `updated_at`; `organization_id` isn't serialized.

| Method | Returns |
| --- | --- |
| `proposer()` | `Member` |
| `is_by(&model)` | `bool`: whether that model proposed it |
| `answerer()` | `Option<Member>`: who answered it, the proposer for one they withdrew, `None` while open or for one that expired |
| `is_open()` | `bool`: `Open` and not past `expires_at`, whether or not `rota:expire` has marked it |
| `accept(&M)` | The `Proposal` after it: the change goes into the rota under its lock, the next version, a history line (`Accepted`), `RotaChanged` and `ProposalAnswered` |
| `decline(&M)` | The same without the change: a line (`Declined`) and `ProposalAnswered` |
| `withdraw(&M)` | The same, for the proposer alone: a line (`Withdrawn`) and `ProposalAnswered` |

An answer is checked in this order: `RotaNotFound`, `ProposalNotFound`, `NotAMember`, `ProposalClosed` (answered before), `ProposalExpired` (past `expires_at`: refused with nothing written, so it's the same when the caller's transaction rolls back with the refusal, as a request's does under `row_level_security()`; `rota:expire` marks it expired within the minute), `NotAllowed` (`can_answer` says no, or a withdrawal by anyone but the proposer), then `InPast` again for an accept.

`Proposal` is a `#[model]`, so it has `create`, `update` and `delete`: don't write with them. Write through `Rota` and `Proposal`'s answers, which lock the rota, take the version, record the history and dispatch the events.

### `Change`

`Change::Swap { swaps: Vec<Swap> }` or `Change::Pattern { pattern: Pattern }`, stored and serialized as `{"kind": "swap", "swaps": [..]}` or `{"kind": "pattern", "pattern": {..}}`. `starts_on()` is the first day it changes.

### `ProposalStatus`

`Open`, `Accepted`, `Declined`, `Withdrawn`, `Expired`; serialized and displayed in snake case.

### `Proposals`

| Method | Returns |
| --- | --- |
| `.open()` | Only those that may still be answered, as `is_open()` says. It changes at each `expires_at`, and the rota's version when `rota:expire` marks the proposal, within the minute, so an ETag from `version` lags it by up to a minute |
| `.limit(n)` | At most `n` |
| `.get()` | `Vec<Proposal>`, the latest first |
| `.first()` | `Option<Proposal>`: the latest |
| `.find_or_fail(id)` | `Proposal` of this rota, or `Error::ProposalNotFound` (`404`): where a route that answers one starts |

## `History`

| Method | Returns |
| --- | --- |
| `.latest()` | Newest first |
| `.oldest()` | Oldest first, as it is without `latest()` |
| `.limit(n)` | At most `n` |
| `.get()` | `Vec<HistoryEntry>` |
| `.first()` | `Option<HistoryEntry>`: the oldest, or with `latest()` the newest |
| `.paginate(per_page)` | `laravel::pagination::Paginator<HistoryEntry>`, from the request's `page` |

### `HistoryEntry`

A model of `rota_history`: one line per thing that happened, with no counts or tallies. Fields: `rota_id`, `proposal_id: Option<Uuid>` (every change of days has one, a straight change's too; `None` for a rota made, renamed or given new `meta`), `action: Action`, `by_type` and `by_id: Option<String>` (`None` for an expiry), `version` (the rota's after it), `created_at`; `id` and `organization_id` aren't serialized. `by()` is `Option<Member>`.

`Action` is `Created`, `Updated`, `Changed`, `Proposed`, `Accepted`, `Declined`, `Withdrawn` or `Expired`, serialized in snake case.

## Events

In `laravel_rota::events`; each derives `Event` and `Queueable`, carries `organization_id` and `rota_id`, and IDs only, never names or notes. Each is dispatched inside the transaction that made the change and heard once it commits.

| Event | Other fields | Dispatched by |
| --- | --- | --- |
| `RotaCreated` | — | `Rota::create()` |
| `RotaUpdated` | `version` | `rename`, `update_meta` |
| `RotaDeleted` | — | `delete` |
| `RotaChanged` | `proposal_id`, `version` | A straight change, an accept |
| `ProposalMade` | `proposal_id` | `propose` |
| `ProposalAnswered` | `proposal_id`, `status` | `accept`, `decline`, `withdraw`, an expiry |

With the `organization` feature, `events::InRotaOrganization(event.organization_id)` is a queued listener's `middleware`: the job runs in the event's organization, wherever the event was dispatched (inside `organization.execute(..)` too, where laravel-organization's `InOrganization` finds none), and fails for good once the organization is trashed, deleted or suspended.

## Commands

| Command | Schedule | What it does |
| --- | --- | --- |
| `rota:expire` | Every minute | Marks expired the open proposals past `expires_at`, in every organization, each in its own organization, under its rota's lock and in a transaction of its own: the next version, a history line (`Expired`, by no one) and `ProposalAnswered { status: Expired }`. It prints `Proposals expired: n.` as a status line, to stderr (`assert_error_output_contains` in a test), and is safe on every server at once |

## `Error`

`Error::from_laravel(&laravel::Error)` gets it back. A handler that returns it with `?` answers its status. Its `Display` is the short message below, for the user; `code()` is stable, for a client to match on; `hint()` says what to do next, for the developer. To a JSON request, the provider renders `{"message", "code"}`, and `"hint"` while `APP_DEBUG` is on.

| Variant | Status | `code()` | Message | When |
| --- | --- | --- | --- | --- |
| `RotaNotFound { rota }` | 404 | `rota.not_found` | Rota not found | No such rota in the current organization, or, from `member.rotas()`, none the member is in |
| `ProposalNotFound { proposal }` | 404 | `rota.proposal_not_found` | Proposal not found | No such proposal in the rota |
| `NotAMember { rota, member }` | 403 | `rota.not_a_member` | Not a member of this rota | Proposing, answering, changing, renaming or deleting by someone who isn't a member |
| `NotAllowed { action, proposal, member, proposer }` | 403 | `rota.not_allowed` | You may not accept (decline, withdraw) this proposal | `can_answer` says no, by default to the proposer; a withdrawal by anyone else |
| `ProposalClosed { proposal, status }` | 409 | `rota.proposal_closed` | This proposal is accepted (declined, ..) | Answering one that was answered, withdrawn or expired |
| `ProposalExpired { proposal }` | 409 | `rota.proposal_expired` | This proposal has expired | Answering one past `expires_at`; nothing changes, and `rota:expire` marks it expired |
| `Overlaps { proposal }` | 409 | `rota.overlaps` | These days are in another open proposal | A swap proposal sharing a day with an open one, or a pattern proposal while another is open |
| `IdTaken { id }` | 409 | `rota.id_taken` | This ID is taken | A client's ID that's another member's, another rota's or another creator's, in any organization: make each a new random UUID |
| `InvalidTimeZone { time_zone }` | 422 | `rota.invalid_time_zone` | Unknown time zone | A time zone that isn't IANA's |
| `InvalidPattern { reason, next }` | 422 | `rota.invalid_pattern` | This pattern can't be used: .. | No start, or a cycle of 0 or more than 28 days |
| `InvalidSwap { reason, next }` | 422 | `rota.invalid_swap` | This swap can't be made: .. | A swap that ends before it starts, or starts before the first pattern |
| `EmptyChange` | 422 | `rota.empty_change` | A change needs days to swap or a new pattern | Neither, or both |
| `InPast { day }` | 422 | `rota.in_past` | A change can't start before today | A first day before today in the rota's time zone (a proposed pattern, a rota's first too), or a proposal no one could answer before it expires |

With the `organization` feature, every call outside an organization fails with laravel-organization's `NoCurrentOrganization`.

## Tables

| Table | Rows |
| --- | --- |
| `rota_rotas` | A rota: name, time zone, meta, version, creator |
| `rota_members` | A member of a rota, once: unique (`rota_id`, `member_type`, `member_id`) |
| `rota_patterns` | A pattern in effect from `starts_on`, as JSON, and the proposal that made it (`NULL` for the first): unique (`rota_id`, `starts_on`) |
| `rota_swaps` | Days an accepted proposal gave to a member |
| `rota_proposals` | `Proposal`: open, accepted, declined, withdrawn or expired, with its change as JSON |
| `rota_history` | `HistoryEntry`: one line per thing that happened |

Every table has `organization_id`, `0` without the feature, and every `rota_id` is a foreign key that cascades on delete. On MySQL the tables' text is `utf8mb4_0900_bin`, so keys compare as written. The rows of `rota_rotas`, `rota_members`, `rota_patterns` and `rota_swaps` are the package's own; write them through `Rota`.

## Features

| Feature | Adds |
| --- | --- |
| `organization` | laravel-organization 0.4: rotas per organization, behind its guard and, with `rls::enable` on `TABLES`, its row-level security; `events::InRotaOrganization`. Nothing is sealed: names, `meta`, notes and keys are stored as given, and exported and purged with the organization |

## Testing the crate

Builds go on the T9 drive: `export CARGO_TARGET_DIR=/Volumes/T9/tmp/laravel-rota-target TMPDIR=/Volumes/T9/tmp CARGO_PROFILE_DEV_DEBUG=0`, `-j2`.

- SQLite: `cargo test --all-features` (unit, `tests/rotas.rs`, `reading.rs`, `history.rs`, `proposals.rs`, `expiry.rs`, `organizations.rs`, `rls.rs`, `http.rs`, `distributed.rs`, and the doctests, the README's included). `cargo test` runs them without the feature.
- PostgreSQL, as a role that row-level security holds: `docker run -d --rm --name lrota-pg -e POSTGRES_PASSWORD=password -p 55531:5432 postgres:16`, then `docker exec lrota-pg psql -U postgres -c "CREATE ROLE rota LOGIN PASSWORD 'password' CREATEDB"` and `docker exec lrota-pg psql -U postgres -c "CREATE DATABASE rota OWNER rota"`, then `TEST_DATABASE_URL=postgres://rota:password@127.0.0.1:55531/rota cargo test --all-features --features laravel/database-postgres --lib --tests`.
- MySQL: `docker run -d --rm --name lrota-mysql -e MYSQL_ROOT_PASSWORD=password -e MYSQL_DATABASE=rota -p 55532:3306 mysql:8.4`, then the same with `TEST_DATABASE_URL=mysql://root:password@127.0.0.1:55532/rota` and `laravel/database-mysql`.
- Run each without `--all-features` too. Each test creates a database of its own on the server, and drops it.
