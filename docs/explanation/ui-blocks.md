# UI in blocks

Every paapeOS screen, on every front end, is built by the kernel as a list of
generic blocks. This page explains that contract and why it exists.

## The problem it solves

A homelab panel grows by services: a media server today, a download client
next month. If each front end (web pages, a phone app, a TV app, a terminal)
had a view per module, every new service would mean a change, a test and a
release in every front end, and the front ends would slowly disagree.

paapeOS turns it around. The kernel (`paapeos-app::screens`) knows the data
and builds each screen as blocks, already translated into the reader's
language. Front ends know only how to draw blocks. A new service, adapter or
even module needs no change in any front end.

```mermaid
flowchart LR
    data["Module data<br/>(Sections from the adapters)"] --> screens["paapeos-app::screens<br/>builds blocks, translated"]
    screens --> screen["Screen { module, title, blocks }"]
    screen --> html["paapeos-web: render.rs → HTML"]
    screen --> json["/api/v1/ui/{module} → JSON"]
    json --> tui["paapeos-cli: text and TUI"]
    json --> other["any other front end"]
```

## The contract

The types live in `paapeos_core::presentation::ui` and are served as JSON at
`GET /api/v1/ui/{module}` (with `Accept-Language: en`, `es` or `pt`).

A **screen** is `{ module, title, blocks }`. A **block** is one of:

| Block | What it is |
|---|---|
| `hero` | The screen's headline: an eyebrow, a sentence, a health and a few facts (value and label). |
| `table` | A titled table with typed columns and rows of cells, and an optional note. |
| `cards` | A titled group of cards (an app tile, a module or a place that leads elsewhere), each with a style and a tone. |
| `notice` | A message: not configured (with the configuration that would fill it), failed (with the reason), or empty. |
| `form` | Fields to fill in, and the command its submit runs. |
| `log` | Lines of program output. |
| `chart` | Values over time, as lines or bars on one scale, always with the same content in words. |

A table **cell** is one of `text`, `code` (fixed-width), `link`, `status` (a
health with its label), `meter` (how full, drawn as a bar), `tags`,
`warning`, `command` (an action button, only on screens built for a caller
who may carry it out), `open` (leads to a place inside paapeOS), `trend`
(values over time, drawn as a sparkline) or `empty`.

A front end never needs an address of its own to act: it sends back what
the screen carried. A place (a card's or an `open` cell's `target`) goes to
`POST /api/v1/ui/open`, which answers that place's screen; a command (a
button, or a form's submit with its fields) goes to `POST /api/v1/commands`,
which answers the place to show next or a screen (the form again with what
is wrong, a result, a refusal). The use case checks the role and audits
([ADR 19](../adr/0019-screens-are-the-front-end-contract.md)).

Health is always one of `up`, `degraded`, `down` or `unknown`, next to a label
in the reader's language, so colour is never the only sign.

In JSON, blocks and cells carry their kind in a `type` field. `Block`,
`Cell`, `Command`, `CardStyle`, `ChartStyle` and `Tone` are `#[non_exhaustive]`, and each
reads a kind it does not know into its `Unknown` variant instead of failing
the whole screen. A front end draws an unknown block as nothing, an unknown
cell as a dash and an unknown tone as plain text, and keeps working when the
server is newer than the front end.

## Who draws them

- **The web interface**: `paapeos-web` has one renderer, `render.rs`, and no
  module-specific view. Every page is `screen → HTML`.
- **The terminal**: `paapeos-cli` reads the same JSON through
  `paapeos-client` and draws it as aligned text, bars and symbols, both for
  `paapeos <module>` and in `paapeos tui`.
- **Anything else**: a phone, TV or desktop app that can draw these
  blocks, open places and run commands can draw and use every module,
  including the ones added later. See
  [build a client app](../how-to/build-a-client-app.md).

The Networking screen shows the contract at work: its built-in speed test
is a table with its schedule, state, kept count and, in the last cell of the
row, a `command` of kind `call` (`{"action": "call", "id":
"networking_speedtest", "confirm": "..."}`) only for an operator. The web
page and the visual shell draw it as a button, `paapeos tui` draws it as an
action line that asks the same question before sending, and a phone or
desktop client reads the same `Cell::Command` and posts it to
`POST /api/v1/commands`; history is a second table in the same screen. No
front end knows what a speed test is.

## Consequences

- Front ends are thin and stay in step: the same text, the same order, the
  same states everywhere.
- Translations live in one place (`locales/{en,es,pt}.toml`), applied by the
  kernel. A test fails when a key is missing in one language.
- A front end cannot show data the kernel did not put on the screen, and the
  kernel only puts what a service reported ([sections](architecture.md#the-rule-that-keeps-it-honest)).
- The price: a front end that wants a custom layout for one module has to
  build it from the module's JSON (`/api/v1/<module>`) itself.

The decision is recorded in [ADR 3](../adr/0003-core-as-a-stable-api.md).
