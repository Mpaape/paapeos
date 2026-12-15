# Blocks reference

Every type of the screen contract, exactly as paapeOS 0.9 defines it in
`crates/paapeos-core/src/presentation/ui.rs`, with its JSON and how each
front end draws it. Why the contract exists is in
[UI in blocks](../explanation/ui-blocks.md).

> **Status: stable in 0.9.** The types, fields and drawing rules on this page
> are the code that ships today. Two JSON examples, the `table` and
> [A whole screen](#a-whole-screen), show the "News · Feeds" table of the
> `rss-reader` widget: that output comes from a build with the patch of
> [Build a native widget](../how-to/build-a-native-widget.md) applied. Plain
> 0.9 has no `feeds` capability and no `rss-reader` adapter, so it never
> returns them. The app protocol of 0.10 reuses these types unchanged; see
> [the widget manifest draft](widget-manifest.md).

## Where screens come from

| What | Where |
|---|---|
| The types | `paapeos_core::presentation::ui` |
| The builders, one per module | `paapeos_app::screens` (`overview`, `apps`, `media`, ...) |
| Building one screen | `paapeos_app::Service::screen(module, &texts)` |
| The JSON | `GET /api/v1/ui/{module}`, translated by `Accept-Language` (`en`, `es`, `pt`) |
| The web pages | `crates/paapeos-web/src/render.rs` |
| The command line and the TUI | `crates/paapeos-cli/src/render.rs`, then the TUI theme |

Every text in a screen is already translated. A front end never translates,
formats a number or names a service.

## Serialization rules

These rules come from the `serde` attributes in `ui.rs`. They hold for every
type on this page.

| Rule | Detail |
|---|---|
| Blocks and cells are tagged | Each carries its kind in a `type` field, in `snake_case`: `{"type": "table", ...}`. |
| Commands are tagged by `action` | `{"action": "restart_workload", ...}`. |
| Enums of words are `snake_case` | `CardStyle`, `Tone`, `Health`, `Module`. |
| `WorkloadKind` keeps the cluster's spelling | `"Deployment"`, `"StatefulSet"`, `"DaemonSet"`. |
| `None` is `null` | No field is skipped. `Option` fields are written as `null` when empty. |
| Lists are always written | An empty `Vec` is `[]`. |
| Reading back | A missing `Option` field reads as `null`. A missing list is an **error**: send `[]`. |
| Unknown kinds, in Rust | `Block`, `Cell`, `Command`, `CardStyle` and `Tone` are `#[non_exhaustive]`. Rust code that matches on them in the same process, such as the web renderer, needs a wildcard arm and draws an unknown kind as nothing or as `–`. |
| Unknown kinds, in JSON | `#[non_exhaustive]` does not reach `serde`, and no enum here has a `#[serde(other)]` fallback. Deserializing a screen with an unknown `type`, `style`, `tone` or `action` into these types is an error (`unknown variant`), and the whole screen fails. This is what `paapeos-client` 0.9 does, and so the CLI and the TUI. |

## Shared values

### `Health`

From `paapeos_core::model`. Exhaustive: every screen colours these four.

| JSON | Meaning | Web | Text and TUI |
|---|---|---|---|
| `"up"` | Working as expected | green pill, class `up` | `●`, good colour |
| `"degraded"` | Working, not fully | amber pill, class `degraded` | `▲`, warning colour |
| `"down"` | Not working | red pill, class `down` | `✖`, bad colour |
| `"unknown"` | Nothing says either way | grey pill, class `unknown` | `○`, muted |

A state is never shown by colour alone: the web pill carries its label, the
terminal its symbol.

### `Module`

`"overview"`, `"apps"`, `"media"`, `"code"`, `"agents"`, `"infra"`,
`"storage"`, `"network"`, `"monitoring"`, `"ml"`, `"vault"`, `"services"`.
Exhaustive: adding one is a kernel change.

## `Screen`

Everything one module shows, in one language.

| Field | Type | Meaning |
|---|---|---|
| `module` | `Module` | The module this is the screen of. |
| `title` | `String` | The page title, translated. |
| `blocks` | `Vec<Block>` | What the screen shows, top to bottom. |

```json
{
  "module": "media",
  "title": "Media",
  "blocks": []
}
```

| Front end | Drawing |
|---|---|
| Web | The page layout. When the first block is not a `hero`, the title is drawn as the page heading. |
| Text | The title as a heading line, a blank line, then the blocks, with one blank line between blocks. |
| TUI | The module is selected in the sidebar; the blocks fill the panel as the same lines as the text output. |

## `Block`

One piece of a screen. A block with an empty `title` has no heading.

### `hero`

The headline of a screen: one sentence, a state and a few numbers.

| Field | Type | Meaning |
|---|---|---|
| `eyebrow` | `String` | A short label above the headline, such as the site's name. |
| `headline` | `String` | One sentence that says how things are. |
| `health` | `Health` | The overall state, which colours the hero. |
| `facts` | `Vec<Fact>` | A few numbers worth seeing first. |

`Fact` is `{ "value": String, "label": String }`: a number already formatted
and what it counts.

```json
{
  "type": "hero",
  "eyebrow": "Home lab",
  "headline": "Every machine is up",
  "health": "up",
  "facts": [
    { "value": "3/3", "label": "machines up" },
    { "value": "0", "label": "need attention" }
  ]
}
```

| Front end | Drawing |
|---|---|
| Web | `<header class="hero up">`: eyebrow, `<h1>` headline, a list of facts with the value in bold. |
| Text and TUI | Eyebrow (muted), then the health symbol and the headline (bold), then `value label · value label`. |

### `table`

Rows and columns.

| Field | Type | Meaning |
|---|---|---|
| `title` | `String` | The heading. Empty means none. |
| `note` | `Option<String>` | A sentence that explains how to read the table. |
| `columns` | `Vec<Column>` | The columns, in order. |
| `rows` | `Vec<Vec<Cell>>` | One cell per column; the first cell names the row. |

`Column` is `{ "label": String, "numeric": bool }`. Numeric columns are
aligned to the right. In Rust, `Column::text(label)` and
`Column::number(label)` build them.

This example comes from a build with the `rss-reader` patch of
[Build a native widget](../how-to/build-a-native-widget.md); plain 0.9 has
no such table.

```json
{
  "type": "table",
  "title": "News · Feeds",
  "note": "15 unread entries in all",
  "columns": [
    { "label": "Feed", "numeric": false },
    { "label": "Category", "numeric": false },
    { "label": "Unread", "numeric": true }
  ],
  "rows": [
    [
      { "type": "link", "text": "Release notes", "url": "https://releases.example.com" },
      { "type": "text", "text": "Software" },
      { "type": "text", "text": "12" }
    ],
    [
      { "type": "link", "text": "Example blog", "url": "https://blog.example.com" },
      { "type": "empty" },
      { "type": "text", "text": "3" }
    ]
  ]
}
```

| Front end | Drawing |
|---|---|
| Web | `<section class="shelf">`, `<h2>` title, `<p class="note">`, then `<table class="stack">`. The first cell of a row is a `<th scope="row">`. Other cells carry `data-label` with their column, so a phone stacks each row as a card. Numeric cells get class `num`, meters `wide`, commands `act`. |
| Text and TUI | Heading, note (muted), a muted header row, then aligned rows separated by two spaces. Each column is at most 48 columns wide (`MAX_COLUMN`) and cut with `…`; the last column is never cut. Numeric columns are padded on the left. |

A row that holds a `command` cell carries that action in the terminal: the
TUI runs it with Enter.

### `cards`

A set of cards in one style.

| Field | Type | Meaning |
|---|---|---|
| `title` | `String` | The heading. Empty means none. |
| `style` | `CardStyle` | How the cards look. |
| `cards` | `Vec<Card>` | The cards, in order. |

```json
{
  "type": "cards",
  "title": "Apps",
  "style": "poster",
  "cards": [
    {
      "title": "Wiki",
      "eyebrow": "docs",
      "subtitle": "wiki.homelab.example",
      "lines": [],
      "status": { "health": "up", "label": "Up" },
      "meters": [],
      "footer": null,
      "url": "https://wiki.homelab.example",
      "module": null,
      "action": null
    }
  ]
}
```

| Front end | Drawing |
|---|---|
| Web | `poster` in a `posters` grid, `panel` in a `grid`, `alert` in an `alerts` list. An unknown style draws as `panel`. |
| Text and TUI | Heading, then each card. Panels and alerts are separated by a blank line; posters are not. |

### `notice`

Text in place of data: nothing to show, all good, not configured, failed.

| Field | Type | Meaning |
|---|---|---|
| `title` | `String` | The heading of what would have been there. |
| `tone` | `Tone` | Which of those it is. |
| `text` | `String` | The sentence to show. |
| `detail` | `Option<String>` | A second sentence with more detail. |
| `code` | `Option<String>` | Something to copy: a configuration snippet or an error. |

What 0.9 returns as the Media screen's only block when no media source is
configured:

```json
{
  "type": "notice",
  "title": "",
  "tone": "not_configured",
  "text": "Not configured",
  "detail": "To show this, add to the configuration file:",
  "code": "[[services]]\nid = \"media\"\nadapter = \"plex\""
}
```

The `code` of a `not_configured` notice is built from the adapter registry
(`Texts::hint_for`), so it names the adapters this build ships. When several
adapters provide the capability, the line reads
`adapter = "first"   # or: second, third`.

| Front end | Drawing |
|---|---|
| Web | `<section class="shelf">` with a state box: class `state failed` (icon `alert`, `role="alert"`), `state good` (icon `check`), `state unset` (icon `plug`) or `state empty` (icon `inbox`). `code` is a `<pre>`. |
| Text and TUI | Heading, then the tone symbol and the text, the detail indented (muted), the code indented four spaces, one line per line. |

## `Tone`

What a `notice` stands for.

| JSON | Meaning | Web class | Text and TUI |
|---|---|---|---|
| `"empty"` | The provider answered with nothing to show. | `state empty` | `○`, muted |
| `"good"` | Nothing needs attention. | `state good` | `●`, good colour |
| `"not_configured"` | No provider is configured; the notice says how to add one. | `state unset` | `○`, muted |
| `"failed"` | The provider failed; the notice carries its error. | `state failed` | `✖`, bad colour |

## `CardStyle`

| JSON | Use it for | Web | What the web draws of the card |
|---|---|---|---|
| `"poster"` | A tile to open or recognise: an app, a library. | `poster` with a monogram and a colour from the title | `title`, `eyebrow`, `subtitle`, `status`; the whole tile links to `url` or `module`. |
| `"panel"` | A panel with text and numbers: a machine, an agent. | `article.card` | Every field. |
| `"alert"` | Something that needs a person; `status` says how serious. | `card attention <health>` with an alert icon | `title`, `eyebrow`, `subtitle`, `lines`; `status` sets the colour. |

The terminal draws every field of every style (see `Card` below).

## `Card`

Only `title` is required in meaning. In JSON, `lines` and `meters` must be
present (use `[]`); the `Option` fields may be `null` or left out.

| Field | Type | Meaning |
|---|---|---|
| `title` | `String` | What the card is about. |
| `eyebrow` | `Option<String>` | A short label above the title: a category, a kind, a severity. |
| `subtitle` | `Option<String>` | One line under the title. |
| `lines` | `Vec<String>` | Lines of text in the body, in order. |
| `status` | `Option<Status>` | A state, drawn as a coloured label. |
| `meters` | `Vec<Meter>` | Bars, in order. |
| `footer` | `Option<String>` | A last line in a smaller face. |
| `url` | `Option<String>` | Where the whole card leads. |
| `module` | `Option<Module>` | The module the card leads to, inside paapeOS. `url` wins when both are set. |
| `action` | `Option<Action>` | A button inside the card. |

```json
{
  "title": "node-1",
  "eyebrow": "Debian 13",
  "subtitle": "10.0.0.11",
  "lines": ["4 cores", "Up 12 days"],
  "status": { "health": "degraded", "label": "Degraded" },
  "meters": [
    { "label": "CPU", "percent": 37.5 },
    { "label": "Disk", "percent": null }
  ],
  "footer": "rack A",
  "url": null,
  "module": "infra",
  "action": { "label": "Open console", "url": "https://console.homelab.example/node-1" }
}
```

| Front end | Drawing |
|---|---|
| Web | See `CardStyle`. Poster and panel links (the whole poster tile, the panel title and the panel `action` button) open with `rel="noopener noreferrer"`; alert cards link without `rel`. A card with `module` and no `url` links to that module's page. |
| Text and TUI | `symbol title  eyebrow  status-label` on the first line (symbol from `status`, else `▲` for alerts, `•` otherwise). Then subtitle, lines, one bar per meter with aligned labels, footer (muted), `url` (code colour), and `↗ label: url` for the action. In the TUI, a card with `module` and no `url` opens that module with Enter. |

### `Status`

`{ "health": Health, "label": String }`: a state and its translated name.

### `Meter`

`{ "label": String, "percent": Option<f64> }`: a bar from 0 to 100; `null`
when the provider did not say. The web draws the label with a percentage and
a band word (such as "high") above a bar, and `–` without a bar for `null`;
the terminal draws `–`.

### `Action`

`{ "label": String, "url": String }`: a link drawn as a button. It only
opens an address. It never changes anything; changes go through
`Cell::Command`.

## `Cell`

One cell of a table. Every cell has a `type`.

| `type` | Fields | Meaning | Web | Text and TUI |
|---|---|---|---|---|
| `text` | `text: String` | Plain text. | Escaped text | Plain |
| `code` | `text: String` | A path, an address, an identifier. | `<code>` | Code colour |
| `link` | `text: String`, `url: String` | Text that leads somewhere. | `<a href rel="noopener noreferrer">` | The text only, accent colour; the URL is not printed |
| `status` | `health: Health`, `label: String` | A state as a coloured label. | Pill | `● label`, `▲ label`, ... |
| `meter` | `percent: f64`, `label: String` | How full, as a bar. Always finite, 0 to 100. | Usage bar and percentage (the column heading names it) | `███░░░░░░░  30%`; amber from 75, red from 90 |
| `tags` | `tags: Vec<String>` | A few short words. | One `span.tag` each | Joined with `, `, muted |
| `warning` | `text: String` | Something missing or wrong in this cell. | Alert icon and text | `▲ text`, warning colour |
| `command` | `label: String`, `command: Command` | A button that asks the server to carry out an action. | A confirmation (`<details>`) with a form that posts with the session's CSRF token; `–` without a session | `↻ label`; the TUI asks to confirm, then calls the API |
| `trend` | `points: Vec<Option<f64>>`, `label: String` | Values over time, oldest first, each 0 to 1; `null` where unknown. | An inline SVG sparkline with the label for screen readers | The last 24 points as `▁▂▃▄▅▆▇█`, a space for `null` |
| `empty` | none | Nothing to show. | `–` | `–`, muted |

Every text from a provider is escaped on the web (`maud`) and cleaned in the
terminal (`text::clean`): control characters and bidirectional overrides are
shown, not obeyed.

### JSON of every cell

```json
[
  { "type": "text", "text": "node-1" },
  { "type": "code", "text": "10.0.0.11" },
  { "type": "link", "text": "wiki", "url": "https://wiki.homelab.example" },
  { "type": "status", "health": "degraded", "label": "Degraded" },
  { "type": "meter", "percent": 42.5, "label": "CPU" },
  { "type": "tags", "tags": ["web", "public"] },
  { "type": "warning", "text": "no address" },
  {
    "type": "command",
    "label": "Restart",
    "command": {
      "action": "restart_workload",
      "kind": "Deployment",
      "namespace": "web",
      "name": "site"
    }
  },
  { "type": "trend", "points": [1.0, 1.0, null, 0.5, 1.0], "label": "Up 90% of the last hour" },
  { "type": "empty" }
]
```

### Rust helpers

| Helper | Result |
|---|---|
| `Cell::text(t)` | `Cell::Text` |
| `Cell::code(t)` | `Cell::Code` |
| `Cell::link(t, Some(url))` | `Cell::Link`; with `None`, `Cell::Text` |
| `Cell::optional(Some(t))` | `Cell::Text`; `None` or `""` give `Cell::Empty` |

## `Command`

An action a `command` cell asks for. Tagged by `action`.

| `action` | Fields | What it does | Who may |
|---|---|---|---|
| `restart_workload` | `kind: WorkloadKind`, `namespace: String`, `name: String` | Rolling restart of a cluster workload, one replica at a time. | An `operator`, in a namespace listed in `[actions] restart_namespaces`. |

The kernel only puts a command on a screen built for a caller who may carry
it out. The server checks again when it is pressed, and writes the request
and its outcome to the audit log before it answers
([ADR 4](../adr/0004-actions-with-tokens-and-audit.md)).

| Front end | How it sends the command |
|---|---|
| Web | `POST /actions/restart` (form, with the CSRF token) |
| JSON clients, CLI, TUI | `POST /api/v1/actions/restart` with `{"namespace", "kind", "name"}` and an operator token |
| MCP | The `restart_workload` tool |

`Command` is the only list of actions. A new action is a kernel change: a
variant here, a use case that checks the role and audits, a route, and a case
in each front end's command handler.

## A whole screen

A complete answer of `GET /api/v1/ui/media` with one RSS reader configured
and no other media source. It needs a build with the patch of
[Build a native widget](../how-to/build-a-native-widget.md) applied; plain
0.9 has no `rss-reader` adapter:

```json
{
  "module": "media",
  "title": "Media",
  "blocks": [
    {
      "type": "table",
      "title": "News · Feeds",
      "note": "15 unread entries in all",
      "columns": [
        { "label": "Feed", "numeric": false },
        { "label": "Category", "numeric": false },
        { "label": "Unread", "numeric": true }
      ],
      "rows": [
        [
          { "type": "link", "text": "Release notes", "url": "https://releases.example.com" },
          { "type": "text", "text": "Software" },
          { "type": "text", "text": "12" }
        ],
        [
          { "type": "link", "text": "Example blog", "url": "https://blog.example.com" },
          { "type": "text", "text": "All" },
          { "type": "text", "text": "3" }
        ]
      ]
    }
  ]
}
```

## Drawing blocks in a new front end

1. Read `GET /api/v1/ui/{module}` with `Accept-Language` and, when sign-in is
   on, `Authorization: Bearer <token>`. In Rust, `paapeos-client` returns a
   `Screen`.
2. Match on `type`. Draw the four blocks and ten cells above.
3. Draw an unknown `type`, `style` or `tone` as nothing, or as `–`. Never
   fail the whole screen. This needs a parser of your own that tolerates
   unknown tags. `paapeos-client` 0.9 does not: it deserializes into the
   `paapeos-core` types and refuses the whole screen (see
   [Serialization rules](#serialization-rules)).
4. Show `status` and `health` with a word or a symbol, not colour alone.
5. Treat every string as untrusted text. Escape it; never interpret it as
   markup or terminal codes.
6. Send a `command` only through the API, never by building your own request
   from the cell's text.
