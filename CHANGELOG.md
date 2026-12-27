# Changelog

## 0.3.0

Released on 2026-12-27, for `laravel-rust` 0.7.0 and laravel-organization 0.6.

For `laravel-rust` 0.7.0, skipping 0.6. 0.2.x stays the line for `laravel-rust` 0.5.0. No migrations, and the package's API is unchanged: it built on 0.7.0 as it was.

- Requires `laravel-rust` 0.7.0 and, with the `organization` feature, laravel-organization 0.6.

### Upgrading

Move the application to `laravel-rust` 0.7.0 with its upgrade guide, its 0.6.0 section first, and laravel-organization 0.6, and set `laravel-rota = "0.3"`.

## 0.2.0

Released on 2026-12-24, for `laravel-rust` 0.5.0 and laravel-organization 0.5.

For `laravel-rust` 0.5.0. 0.1.x stays the line for `laravel-rust` 0.4.0. No migrations.

- Requires `laravel-rust` 0.5.0 and, with the `organization` feature, laravel-organization 0.5.
- The package's events run their listeners as they're dispatched (`#[event(at_dispatch)]`), inside the change's transaction. A queued listener's job is made then, in the rota's organization, and pushed once the transaction commits, so laravel-organization's `InOrganization` runs it in the rota's organization wherever the event was dispatched: inside `organization.execute(..)`, and inside another organization's `execute` within an outer transaction, whose commit ran a held listener in the outer organization.
- A listener that isn't queued now runs under the rota's lock, and its error undoes the change, where it came back as an `AfterCommitError` after the commit.
- `events::InRotaOrganization` is gone: laravel-organization's `InOrganization` does its work now.

### Upgrading

Move the application to `laravel-rust` 0.5.0 and laravel-organization 0.5 with their upgrade notes, and set `laravel-rota = "0.2"`.

- In a rota event's queued listener, replace `InRotaOrganization(event.organization_id)` with `laravel_organization::InOrganization`.
- Queue a listener that's slow, or that calls another service, as one that isn't queued holds the rota's lock while it runs.
- Writes after a dropped connection: laravel-rust 0.5 runs a write outside a transaction again when the connection drops. Every write the package makes is in a transaction, so none is repeated.

## 0.1.0

Released on 2026-12-24, for `laravel-rust` 0.4.0 and laravel-organization 0.4.

The first version, for Laravel Rust 0.4, on SQLite, PostgreSQL and MySQL. The [README](README.md) shows each part and [docs/api.md](docs/api.md) lists every item.

- Rotas of any model with any key (`HasRotas`): `i64`, `u64`, `Uuid` or `String`. `Rota::create()` with a name, an IANA time zone, the application's `meta`, a creator, members, an optional first pattern that may start in the past, and `.id(uuid)` so a retried create returns the rota it made.
- Patterns: a cycle of 1 to 28 days from an anchor, with templates for week on, week off, every other weekend, 2-2-3, a fixed weekday, a week, blocks and any cycle (the member with the rest of the days first), and a handover time of day with an optional time per weekday.
- Who has it: `rota.on(day)`, `rota.at(instant)` with the span's start and end, and `rota.between(from, until)`, exact however long a span is. `patterns()` and `swaps()` give the compact JSON a phone can work the days out from. `member.find_in(query)` loads a member's model with the application's own query, `Household::scoped()` for one in an organization.
- Clock changes by laravel-calendar's rule: a skipped time keeps the offset from before, a repeated time is the first, and `at` compares instants. Tested for London, New York, Santiago, Havana and Nuuk.
- Proposals: `rota.propose(&member)` swaps days, a trade in one answer, or proposes a new pattern, a rota's first too, from today on. `accept`, `decline` and `withdraw`, with `HasRotas::can_answer` for who may answer; overlapping open proposals refused; `.id(uuid)` retries that make one proposal on any server; `.note(..)`; `proposals().open()`.
- Expiry at a proposal's first handover, or sooner with `.expires_at(..)`, marked by `rota:expire` every minute across organizations. A late answer is refused and changes nothing, so a request that rolls back with it loses nothing.
- Straight changes for a rota one side runs (`rota.change(&by)`), each a proposal accepted as it's made, so every change of days has a proposal and the history points to it.
- `member.rotas()` with `find_or_fail` (a `404` for non-members), `first`, `limit`, `find` and `paginate`; `rota.has_member`, `members()`, `fresh()`, `rename`, `update_meta` and `delete(&by)`.
- Who may: every change, proposal, answer, rename and delete is by a member (`NotAMember`), and members are those a rota was made with and its patterns name. A swap gives days and no say, so a grandparent given a weekend can't answer for the homes, and a pattern read from JSON keeps only the members it gives days to.
- A plain history, one line per thing that happened (`rota.history()`, with `latest`, `first`, `limit` and `paginate`), and a `version` every change takes, for ETags.
- Events carrying IDs alone: `RotaCreated`, `RotaUpdated`, `RotaDeleted`, `RotaChanged`, `ProposalMade` and `ProposalAnswered`.
- Refusals as `laravel_rota::Error`, each with its status, a short message, a stable `code()` and a developer's `hint()` that says what to do next, rendered as JSON by the provider.
- Every change locks the rota's row, so versions are unique and gap-free on many servers at once, tested with races on two and three servers.
- The `organization` feature: rotas per laravel-organization organization, behind its guard and row-level security (`TABLES`), with `events::InRotaOrganization` for queued listeners, and exports and purges that take the rota rows.
