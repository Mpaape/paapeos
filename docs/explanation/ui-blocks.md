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
| `cards` | A titled group of cards (an app tile, a module that leads elsewhere), each with a style and a tone. |
| `notice` | A message: not configured (with the configuration that would fill it), failed (with the reason), or empty. |

A table **cell** is one of `text`, `code` (fixed-width), `link`, `status` (a
health with its label), `meter` (how full, drawn as a bar), `tags`,
`warning`, `command` (an action button, only on screens built for a caller
who may carry it out), `trend` (values over time, drawn as a sparkline) or
`empty`.

Health is always one of `up`, `degraded`, `down` or `unknown`, next to a label
in the reader's language, so colour is never the only sign.

In JSON, blocks and cells carry their kind in a `type` field. `Block`,
`Cell`, `Command`, `CardStyle` and `Tone` are `#[non_exhaustive]`, and each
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
- **Anything else**: a phone, TV or desktop app that can draw these four
  blocks can draw every module, including the ones added later.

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
