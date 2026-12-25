# 19. Front ends open places and run commands as the screen carried them

Date: 2026-12-17. Status: proposed; amended by
[ADR 65](0065-what-an-apps-screen-may-hold.md) (an installed app's screen
carries commands too, only for its own actions and in the core's words),
[ADR 87](0087-the-screen-language-of-an-app.md) (new members of the contract) and
[ADR 88](0088-one-figure-a-screen.md) (one block, `figure`, and four members).

## Context

Every screen is built by the kernel as generic blocks (ADR 3), so a front
end draws every module without knowing it. But until now a front end could
only *read*: a screen's buttons (`Command`s) and forms ran only through the
web's HTML form route, with a browser session, and the places cards lead
to (a task, the task form, the enrolment form) were served only as HTML
pages. A phone or desktop app would have had to know each action's own
route and each place's address, which is exactly the per-front-end logic
the blocks were meant to remove. The visual shell (roadmap) and the apps
for Android, desktop, Windows and Linux need the same contract for acting
as for reading.

## Decision

1. **Open a place:** `POST /api/v1/ui/open` takes a `Target` exactly as a
   card or cell carried it and answers that place's `Screen`, translated,
   with a status that says how it went (`403` for a form the caller may
   not use, `404` for what does not exist, both still with a screen). A
   place this build does not know is `404` with `{"error"}`. It is a read
   route (`POST` only because the place is a JSON value).
2. **Run a command:** `POST /api/v1/commands` takes `{"command", "fields"}`,
   the command exactly as the screen carried it and a form's fields by
   name, with a bearer token (or a session and its CSRF header). It answers
   a `CommandAnswer`: `done` with the place to show next, or `screen` with a
   screen to draw (the form again with what is wrong and `422`, a result to
   read once, a refusal). The use case checks the role and audits, as for
   every action.
3. **One implementation.** The web's form route and pages call the same
   functions (`run_command`, `place_screen`) and only turn their answer into
   HTML, so the web and every other front end cannot drift apart.
4. **Rust clients.** `paapeos-client` has `open` and `run_command`, which
   return the answer whatever its status; CI builds the client for Android.
   `crates/paapeos-client/examples/shell.rs` is a complete, minimal front end.
5. **A search is a form that opens a place.** The command `open` carries a
   `Target`, and the form's filled fields are fields of that target's JSON.
   The front end opens the result itself (`POST /api/v1/ui/open`, or a `GET`
   page on the web): nothing is run or audited, and the place shows or
   refuses by its own rules. An older front end reads the command as
   `Unknown`.

## A chart block (issue 130)

Values over time are one more kind of block, `chart`, which an older front
end reads as unknown and draws as nothing. Its numbers never depend on the
picture: the block carries them in words (`summary`), the server writes that
sentence when whoever built the chart did not, and no front end draws a chart
without it. The server cleans every chart (finite numbers, at most 4 series
of 360 points) and each front end draws all series on one scale, by the rule
of the [blocks reference](../reference/blocks.md#chart). The web pages and the
visual shell draw it as SVG without a library or a script of another origin,
and the terminal as block characters.

## Consequences

- A new module, screen, form or button reaches every front end with no
  change to any of them; a front end has no route table of its own.
- `CommandAnswer` and `Target` are `#[non_exhaustive]` with an `Unknown`
  variant, so an older app keeps working against a newer server.
- The terminal interface still runs the restart through its own dialog
  and opens tasks with its own panel; both routes are reachable with
  `paapeos open` and `paapeos command`.
- Reading a place with `POST` is unusual; a `GET` would need the place in
  the query string, where a nested value does not fit cleanly.

## Alternatives

- **One route per action and per place, known by each front end.** The
  current specific routes stay (`/api/v1/tasks/...`), but making them the
  only way would put routing logic in every app.
- **Hypermedia links in the blocks** (each button carries a URL and a
  method). The kernel would then write routes, which ADR 3 forbids; a
  command is a value, and the web layer decides where it goes.
