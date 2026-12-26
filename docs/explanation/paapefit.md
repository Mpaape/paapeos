# PaapeFit: the plan for the Health module, and a brief for agents

Status: plan. Not a decision (a decision is an ADR) and not a promise (see the
[roadmap](../roadmap.md)). Written 2026-12-26.

**PaapeFit** is the name chosen for the Health module of
[ADR 25](../adr/0025-personal-modules.md). It follows the plan that module
already has; it is not a new product and has nothing to do with Finance. The
name changes what people call it, not the architecture.

The shape of its richer screen comes from a prompt written for another
product, kept in [PaapeFit: a training dashboard (inspiration)](paapefit-inspiration.md).
Read that page for the prompt and for what was left out. This page turns it
into work an agent can pick up.

## Today

| | |
|---|---|
| Section | `[[sections]]` with `shows = "fitness"`, usually `id = "health"` ([how to set it up](../how-to/set-up-personal-sections.md)) |
| Port | `FitnessProvider::fitness()` in `crates/paapeos-core/src/ports.rs`, read only |
| Domain | `Fitness { unit, weighings, workouts }` in `crates/paapeos-core/src/personal/fitness.rs`. A `Workout` is only `date` and `impression` |
| Adapter | `wger` (`crates/paapeos-providers/src/wger.rs`): 30 newest weighings, 20 newest workouts. Fixtures in `crates/paapeos-providers/tests/fixtures/wger/` |
| Shows | The newest weight and its change, then weighings and workouts. Notes are never read |
| Missing | Plan, comparison with what was done, zones, readiness, a chosen period, a goal, sleep, food, measurements |

## Rules that bind every change

These come from [ADR 25](../adr/0025-personal-modules.md) and from `AGENTS.md`.
They are not up for discussion in a feature branch.

1. **Read only.** Nothing here changes a workout or a weighing.
2. **Private by default.** A health section admits nobody until the owner names
   someone, is never shown without sign-in, and is read by an agent only with
   `agents = true` and a token of someone the section admits. The context for
   agents never carries it. An installed app never reads it.
3. **No values in logs or in the audit text.** An adapter's error names the
   product and what was wrong, never a number, a name or a body.
4. **Exact numbers.** Weights and sums are `Decimal`, written as text, never
   floating point. A screen rounds only the text it shows.
5. **Free-text notes are never read.**
6. **Do not invent.** A figure without a source is not shown. A missing source
   says plainly that it is missing (rule 6 of `AGENTS.md`: nothing mocked).
7. **The core never names a product.** `paapeos-core` gets neutral types; each
   product is one adapter, written from its official API documentation
   ([ADR 66](../adr/0066-modules-are-neutral-apis.md)).
8. **Rust, always.** No shell or Python glue in the product, and no downloading
   and running of markup from the network.
9. **Nothing private in the repository.** Documentation ranges and
   `example.org` in examples. A token goes in `token_file`, never in a URL.
10. **Use the module's words in the UI**, with the three languages of the other
    sections.

## Features

Each feature says what a person sees, what it needs, and how to know it works.
Order is a suggestion: F1 and F2 need no new data source.

### F1. Connection check

*A person sees:* which source feeds the section, whether it answers, and since
when there are records ("records since 2024-03-02"). When the source does not
answer, one plain sentence and the one step that fixes it.

*Needs:* the oldest weighing and the oldest workout. wger can order ascending
with `limit=1`; confirm in its API documentation before coding.

*Done when:* a test per state (answers with records, answers empty, does not
answer, token refused) and none of them shows a value in an error.

### F2. Period and goal as settings

*A person sees:* the last 30 days by default, all sports. They can choose
another period and name a goal (an event or a date, and a sport to follow
closely).

*Needs:* keys on the section, with those defaults. The prompt asks the
questions in one message and offers "skip"; paapeOS has no conversation, so
the same idea is settings with defaults. The names of the keys are not decided.

*Done when:* an unknown key is refused with the field named, as the section
declaration does for `shows`; the defaults are documented in the how-to.

### F3. Planned against done

*A person sees:* what was planned for the period beside what was done, and the
difference.

*Needs:* a plan. wger has routines; the current port reads none. Find the
endpoints in the official API documentation (this page did not verify them), add
a neutral `Plan` type, extend the port, parse in the adapter with fixtures.

*Done when:* fixtures of a real wger answer parse; a plan with no days says so;
the comparison counts each workout once.

### F4. Totals checked, nothing counted twice

*A person sees:* totals that match the source.

*Needs:* a stable key per workout from the product, and a rule that two reads of
the same key are one workout. A test with a fixture that repeats a session.

*Done when:* the same session twice yields one workout, and the sum of a period
equals the source's own count for the same period.

### F5. Zones and readiness

*A person sees:* time by heart-rate zone, and how readiness moved over the
period.

*Needs:* a source. wger records neither. Gadgetbridge is listed as a wearable
source in [modules](modules.md) but has no API; it writes to the phone's health
store. **Do not start this feature without a source that has an API and a
licence that allows it.** If none is found, the section says "no zone data from
this source" and nothing is drawn.

*Owner's note (2026-12-26):* the owner will have a source of this kind. Which
device or service it is has **not** been named yet, so the feature stays
blocked on that name. When it is named: check its official API documentation
and licence, then write the adapter and its fixture.

*Done when:* the adapter is written from the product's official documentation,
with a fixture, and a section without the data says so.

### F6. One private file (open)

The prompt ends with an interactive HTML file for the person alone. A section
screen is already built from blocks and needs no file to be read. Whether an
export is worth having is a question for the owner, not for a branch.

## Out of scope

- Writing: logging a workout or a weight, editing a plan.
- Giving the data to an agent by default.
- Sleep, food and measurements (listed as missing in [modules](modules.md);
  their own plans).
- Anything that makes a person's health visible on the overview or in
  notifications.

## Expected review

The owner expects paapeOS to need a lot of review as these plans are worked
through (2026-12-26). This page lists only what PaapeFit needs; it does not
review the rest. Anything an agent finds on the way that is outside Health goes
into its own note or issue, not into this branch.

## Open questions for the owner

1. Is the plan read from wger routines, or from a second source?
2. Where do zones and readiness come from? Answered in part: the owner will
   have a source. **Which one is still to be named.**
3. Is an export a part of the section or a command?
4. Is PaapeFit only a name, or does it also name the section and the
   command (`paapeos sections health`)? Until answered, ids stay `health` and
   `fitness`.

## How an agent works on this

1. Read ADR 25, this page and the code in the table above.
2. One feature per branch and per pull request, in small commits.
3. Write the adapter part from the product's official API documentation and
   add a fixture before the code that reads it.
4. A decision that is more than a detail (a new port, a new key on the
   section) gets an ADR first, from `docs/adr/template.md`.
5. Before pushing: `cargo fmt --all -- --check`, `cargo clippy --workspace
   --all-targets --locked -- -D warnings`, `cargo test --workspace --locked`,
   and `RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps --locked`.
6. Update the docs and the `[Unreleased]` entry of `CHANGELOG.md` in the same
   pull request. CI must pass before anything reaches `main`.
