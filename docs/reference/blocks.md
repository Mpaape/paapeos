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
> returns them. The app protocol of 0.10 reuses these types unchanged, and reads what an
> app sends as untrusted data; see [the app manifest and protocol](app-manifest.md).
> Of the commands on this page an app may send one, a `call` of its own declared
> actions, and the core writes its label and its question
> ([buttons of an app](app-manifest.md#buttons)). It may send a `form` for one
> too, and the core writes its fields ([forms of an app](app-manifest.md#forms)).
>
> **Added after 0.9, not released yet:** the `form` and `log` blocks, the
> `open` cell, `Card::target`, the `Target`, `Field`, `FieldKind`, `Choice`,
> `LogLine` and `Stream` types, the module `pool` and the commands
> `create_enrolment`, `submit_task`, `cancel_task`, `retry_task` and
> `drain_machine`. The machine pool's page is built from them. Later, the
> `secret` block, `Card::image`, the commands `network` and `network_form` and the places
> `network_filter`, `network_access` and `network_firewall` (ADR 28), and
> `settings` (ADR 30), the `chart` block with `ChartStyle` and `Series`, the
> `countdown` block, and the `reading` block.

## Where screens come from

| What | Where |
|---|---|
| The types | `paapeos_core::presentation::ui` |
| The builders, one per module | `paapeos_app::screens` (`overview`, `apps`, `media`, ...); the machine pool's in `paapeos_app::screens::pool` (`overview`, `task`, `task_form`, `enrolment_form`, `enrolment`) |
| Reading and checking what a form sent | `paapeos_core::presentation::forms` (`enrolment::read`, `task::read`) |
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
| Targets are tagged by `kind`, field kinds by `type` | `{"kind": "task", "task": 7}`, `{"type": "number", "min": 1, "max": null}`. |
| Identifiers of the pool are numbers | `TaskId` and `MachineId` are written as plain integers: `"task": 7`. |
| Enums of words are `snake_case` | `CardStyle`, `ChartStyle`, `Tone`, `Health`, `Module`. |
| `WorkloadKind` is a neutral word | `"service"`, `"replicated"`, `"per_machine"`, `"unit"`, `"virtual_machine"`; the older `"Deployment"`, `"StatefulSet"` and `"DaemonSet"` are still read ([ADR 24](../adr/0024-neutral-workloads.md)). |
| `None` is `null` | No field is skipped. `Option` fields are written as `null` when empty. |
| Lists are always written | An empty `Vec` is `[]`. |
| Reading back | A missing `Option` field reads as `null`. A missing list is an **error**: send `[]`. `Card::target` and `Card::image` were added later: a card without them reads as `null`. |
| Unknown kinds, in Rust | `Block`, `Cell`, `Command`, `Target`, `FieldKind`, `Stream`, `CardStyle`, `ChartStyle`, `Tone`, `Mark`, `DayState` and `Every` are `#[non_exhaustive]`. Rust code that matches on them in the same process, such as the web renderer, needs a wildcard arm and draws an unknown kind as nothing or as `–`. |
| Unknown kinds, in JSON | Each of those enums has an `Unknown` variant marked `#[serde(other)]`. A screen with an unknown `type`, `style`, `tone`, `action`, `kind` or `stream` still reads: the unknown piece becomes `Unknown` and its fields are dropped. A front end draws an unknown block as nothing, an unknown cell as `–`, an unknown command as its label without a button, an unknown target as plain text, an unknown field kind as a line of text and an unknown stream as output. |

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
`"pool"`, `"storage"`, `"network"`, `"monitoring"`, `"ml"`, `"vault"`,
`"services"`. Exhaustive: adding one is a kernel change.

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
| TUI | The title is in the bar. The first `hero` is the answer at the top, the [`figure`](#figure) is drawn under it, and the other blocks are the list, one key behind, as the same lines as the text output. |

## `Block`

One piece of a screen. A block with an empty `title` has no heading.

### `hero`

The headline of a screen: one sentence, a state and a few numbers.

| Field | Type | Meaning |
|---|---|---|
| `eyebrow` | `String` | A short label above the headline, such as the site's name. |
| `headline` | `String` | One sentence that says how things are. |
| `health` | `Health` | The overall state, which colours the hero. On a screen with a figure the words say it. |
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
| Web and visual shell, on a screen with a [`figure`](#figure) | The answer under the figure: the first fact is the value and its label the unit (a second fact makes a pair), the headline the sentence, the eyebrow the note. In the shell `8.1 TB` of `free` is written 8.1 large and "TB free" small, and what is after the second fact is in the list. |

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
| Web | `<section class="shelf">`, `<h2>` title, `<p class="note">`, then `<table class="stack">`. The first cell of a row is a `<th scope="row">`. Other cells carry `data-label` with their column, so a phone stacks each row as a card; a table with a state column adds class `state` and marks that cell `st`, so the name and state share the first line and the rest come below. Numeric cells get class `num`, meters `wide`, commands `act`. |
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
      "target": null,
      "action": null,
      "image": null
    }
  ]
}
```

| Front end | Drawing |
|---|---|
| Web | `poster` in a `posters` grid, `panel` in a `grid`, `alert` in an `alerts` list; a `feature` large, with its picture wide; `shelf` and `still` in one row that slides sideways; `row` cards one under another, a small picture at the side; `news` a line each, one under another. An unknown style draws as `panel`. |
| Shell | The same, by the class `c-<style>`. A poster of a film or a series that has its picture is not named in words under it: the title is its accessible name, and shows when the picture does not load. The card of a row that leads to all of it stands at the end of the row's heading. |
| Text and TUI | Heading, then each card. Cards are separated by a blank line, except the ones of `poster` and `shelf`. |

**A row that says it at a glance** ([ADR 87](../adr/0087-the-screen-language-of-an-app.md)).
When a card of style `row` has an `icon`, a `mark` or a `value`, the list is
drawn as rows. No other style draws the three.

| Front end | Drawing of a row |
|---|---|
| Shell | No box: one sign (the mark, or else the icon), the title, the `value` at the end of its line, the other words under it, and the first `meter` as a line the width of the row, read as its `label` and its percentage. A row that leads somewhere is one button or link, at least 56 high. When the mark is `todo` or `done` and the card has a `command`, that mark itself is a button named by the command's label, at least 44 pixels to touch; pressing it sends the command, asking first when it asks. |
| Web | The mark as its word before the title, the `value` at the end, each `meter` as a bar. No icon. When the mark is `todo` or `done` and the card has a `command`, the mark is a round button instead, named by the command's label and at least 44 pixels to touch; pressing it sends the command, asking first when it asks. |
| Text and TUI | `○` to do, `●` done, `◉` active, `◌` waiting, each with its word, the title, and the values in one column at the end of the first line. Enter on a row whose mark is `todo` or `done` and which has a `command` runs that command, asking first when it asks. |

The marks differ by shape as well as by tone: an empty ring, a ring with a
check, with a dot, and with two bars. A mark is not a `status`: a thing in
order has no status, and one that degraded, stopped or has no data has one,
drawn as on any card.

### `notice`

Text in place of data: nothing to show, all good, not configured, failed.

| Field | Type | Meaning |
|---|---|---|
| `title` | `String` | The heading of what would have been there. |
| `tone` | `Tone` | Which of those it is. |
| `text` | `String` | The sentence to show. |
| `detail` | `Option<String>` | A second sentence with more detail. |
| `code` | `Option<String>` | Something to copy: a configuration snippet, a command to run or an error. |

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
| Web | `<section class="shelf">` with a state box: class `state failed` (icon `alert`, `role="alert"`), `state good` (icon `check`), `state unset` (icon `plug`) or `state empty` (icon `inbox`). `code` is a `<pre><code>` in a `div.code-box`, with a copy button that the page's script shows when the browser can copy ([ADR 11](../adr/0011-copy-buttons.md)); without script the button stays hidden. |
| Text and TUI | Heading, then the tone symbol and the text, the detail indented (muted), the code indented four spaces, one line per line. |

### `form`

Fields a person fills in, and a button that sends them: a `Command` whose
arguments the fields are. The kernel only puts a form on a screen built for
a caller who may carry the command out; the server reads the fields back,
checks every one again and audits the command. When the command is a `call` with
a `confirm`, the button asks that question and the answer sends the form. A page
sends its own `csrf` and `command` before the fields, and a request with a second
one of either is refused.

| Field | Type | Meaning |
|---|---|---|
| `title` | `String` | The heading. |
| `note` | `Option<String>` | A sentence that says what sending it does. |
| `command` | `Command` | What sending it asks for, such as `{"action": "submit_task"}`. |
| `fields` | `Vec<Field>` | The fields, in order. |
| `submit` | `String` | What the button that sends it says. |
| `error` | `Option<String>` | Why the last time it was sent was refused, as a whole. Each field carries its own error. When no field has one, draw it above the button. |

The form that creates an enrolment token, as the pool's page builds it in
English (shortened):

```json
{
  "type": "form",
  "title": "Enrol a machine",
  "note": "Creates a single-use token. Whoever has it can join one machine to the pool until it expires. The creation is recorded in the audit log.",
  "command": { "action": "create_enrolment" },
  "fields": [
    {
      "name": "ttl",
      "label": "Valid for",
      "kind": {
        "type": "choice",
        "options": [
          { "value": "900", "label": "15 minutes" },
          { "value": "3600", "label": "1 hour" },
          { "value": "86400", "label": "1 day" }
        ]
      },
      "required": true,
      "value": "900",
      "hint": null,
      "error": null,
      "group": null
    },
    {
      "name": "note",
      "label": "Note",
      "kind": { "type": "text" },
      "required": false,
      "value": "",
      "hint": "What the token is for; kept in the audit log.",
      "error": null,
      "group": null
    }
  ],
  "submit": "Create the token",
  "error": null
}
```

| Front end | Drawing |
|---|---|
| Web | `<section class="shelf">`, `<h2>` title, note, then `<form class="form" method="post" action="/actions/command">` with two hidden inputs, `csrf` (the session's token) and `command` (the command as JSON), and the fields. Consecutive fields with the same `group` are a `<fieldset>` with that `<legend>`. Each field has its `<label for>`; its hint and error are tied to the control with `aria-describedby`, and a field with an error has `aria-invalid="true"`; the first one has the focus. `error` is a `p.notice-inline.failed` with `role="alert"`, above the fields when one of them has an error and above the button when none has. When the command has a `confirm`, the button opens it as a question (`<details>`) with the button that sends inside. Without a session (a token-only client) the form is a link to sign in. |
| Text and TUI | A form of an app: its heading, its note and the `paapeos actions run` that asks for the same, which asks the question. Other forms are not drawn in this build: the CLI has its own commands for what the pool's do (`paapeos pool enroll`, `paapeos tasks run`). |

The web sends what the person typed, field by field, as
`application/x-www-form-urlencoded`, together with `csrf` and `command`;
see [`POST /actions/command`](api.md). The server answers a refused form
with the same form, filled with what was sent and an error on each field
that is wrong (HTTP 422), or with the result: a page that says what
happened, or a redirect (`303`) to the new task's page.

### `log`

Lines a program wrote, oldest first: the output of a task.

| Field | Type | Meaning |
|---|---|---|
| `title` | `String` | The heading. |
| `note` | `Option<String>` | How to read it, such as which lines were left out. |
| `lines` | `Vec<LogLine>` | The lines, oldest first. |

```json
{
  "type": "log",
  "title": "Output of attempt 1",
  "note": "Sensitive values are hidden where they appear as they were sent. This is best-effort: a program that transforms a secret can still reveal it.",
  "lines": [
    { "stream": "output", "text": "building..." },
    { "stream": "error", "text": "warning: something to look at" },
    { "stream": "system", "text": "[paapeos-agent] its lease ran out before the agent could renew it: killed" }
  ]
}
```

| Front end | Drawing |
|---|---|
| Web | `<section class="shelf">`, `<h2>` title, note, then one `<pre class="log" tabindex="0">` that scrolls by itself, one `span.line` per line: `line err` (bad colour) for `error`, `line sys` (muted, italic) for `system`. No lines is `–`. |
| Text and TUI | Not drawn in this build: `paapeos tasks logs` prints a task's output. |

### `chart`

Values over time, drawn as lines or bars, with the same content in words.

| Field | Type | Meaning |
|---|---|---|
| `title` | `String` | The heading. Empty means none. |
| `note` | `Option<String>` | A sentence that explains how to read it. |
| `unit` | `String` | What the values are counted in, such as `Mbit/s` or `queries`; empty for a plain count. |
| `style` | `ChartStyle` | `"line"` or `"bars"`. |
| `start` | `u64` | When the first point was measured, seconds since 1970, UTC. |
| `step` | `u32` | Seconds between two points, at least 1. |
| `series` | `Vec<Series>` | 1 to 4 series of the same times. |
| `summary` | `String` | The same content in words. |
| `range` | two numbers | Where the values usually are, the lower first. Left out when absent ([ADR 88](../adr/0088-one-figure-a-screen.md)). |
| `named` | `Vec<Named>` | `{ "at": index of a point, "text": String }`: what happened there, at most three, each of at most 16 characters. Left out when empty (ADR 88). |

`Series` is `{ "label": String, "points": [number or null] }`: the values,
oldest first, `null` where nothing is known. Its `kind` says what it is:
`"measured"`, left out of the JSON, `"plan"` or `"estimate"` (ADR 88). This
version keeps `kind`, `range` and `named` and draws none of them.

```json
{
  "type": "chart",
  "title": "Added per day",
  "note": null,
  "unit": "",
  "style": "bars",
  "start": 1798761600,
  "step": 86400,
  "series": [{ "label": "Bookmarks", "points": [2, 0, null, 3] }],
  "summary": "Now 3, average 1.7, peak 3."
}
```

**Cleaning.** The server builds every chart through one constructor
(`presentation::chart::Chart::block`, or `block_by` for one with an `axis`), which refuses nothing and cleans: a
number that is not finite becomes `null`, series after the 4th are dropped,
only the newest 360 points are kept (and `start` moves to match), a `step`
of 0 becomes 1, and an empty `summary` is written from the points, in the
reader's language: for each series the newest known value with the unit, the
average and the peak of the known values ("Now 12 Mbit/s, average 8, peak
40."), "Last known" instead of "Now" when the newest point is `null` or
the series ends before the others, and the series' name before each sentence when there are several. A chart an app
sends is cleaned the same way, its texts cut as every other (the unit at 32
bytes).

**Calendar periods.** A chart may carry an `axis`
([ADR 87](../adr/0087-the-screen-language-of-an-app.md)): its points are then
days, weeks or months one after another, not instants. It is left out of the
JSON when there is none.

```json
"axis": { "every": "day", "first": "2027-01-17", "labels": ["17 Jan", "18 Jan"] }
```

| Field | Type | Meaning |
|---|---|---|
| `every` | `Every` | `"day"`, `"week"` or `"month"`. |
| `first` | `String` | The first day of the first period, `YYYY-MM-DD`; for a month, any day of it. |
| `labels` | `Vec<String>` | The names of the points in the reader's language, written by the server: one for each up to 14 points, otherwise the first and the last. Up to seven days have the name of the day of the week; more, and weeks, the day and the month; months their name, with the year on the first and where a year begins. |

The server also writes `start` and `step` again, so that a front end which does
not know `axis` prints a date in the right day or month. With an `every` it does
not know, or a `first` that is no day, the chart is kept as it was sent, without
the axis. A front end prints the labels in the place of the first and the last
time, each under its point when there is one for each, and no zone.

**Scale.** One scale for the whole block, never one per series. It starts at
zero, except for lines whose every value is far from zero (all on one side
of it, and the nearest more than half as far as the farthest), which span
from the lowest to the highest value. Bars always start at zero, since their
length is what is read.

A front end always shows the summary, and draws no picture without it.

Bars go up or down from zero: those below zero have another colour and an
outlined, dashed fill, so the sign is read without colour. When values lie on
both sides of zero, a visible line at zero carries its value as a label.

| Front end | Drawing |
|---|---|
| Web | `<section class="shelf">`, `<h2>` title, note, then a `<figure class="chart">`: a legend when there are several series, the top of the scale, an SVG made by the server (`role="img"`, the summary as its label; one `path` per series, broken at each `null`), the bottom of the scale and the first and last time, which the page's script shows in the reader's zone; then the summary. The chart itself holds no script. |
| Visual shell | The same drawing as SVG nodes, the full width of the window and 150 pixels high. |
| Text and TUI | Heading, note (muted), the summary, then one line per series of block characters (`▁` to `█`, a space where nothing is known) on the common scale, as wide as the terminal allows and at most 60 characters (fewer beside a long label): longer series are averaged into that many. Bars with values below zero are drawn in rows around a labelled zero line, those below with a hatched fill and the bad role. `--json` prints the block as it is. |

### `places`

Whose screen this is and the places of its app
([ADR 87](../adr/0087-the-screen-language-of-an-app.md)): the first block of
every screen of an app's own. Only the core writes it; one an app sends is
dropped. A front end takes it out of the flow and draws it as the frame of the
screen.

| Field | Type | Meaning |
|---|---|---|
| `app` | `String` | The app's id. |
| `name` | `String` | Its name, in the reader's language. |
| `icon` | `String` | Its icon, a name of the front end's set. |
| `section` | `String` | The section it is listed in: where the way back leads. |
| `places` | `Vec<PlaceLink>` | `{ "title", "target", "current" }` of each place, from none to four. The title has at most 16 characters. On a detail none is `current`. |

```json
{ "type": "places", "app": "bookmarks", "name": "Bookmarks", "icon": "apps", "section": "apps",
  "places": [ { "title": "All", "target": { "kind": "app_screen", "app": "bookmarks", "screen": "all", "item": null }, "current": true } ] }
```

A bar is drawn for two places or more. A screen that `places` does not list is a
**detail**: a row leads to it, and back goes up exactly one level, to that row.

| Front end | Drawing |
|---|---|
| Web | The app's name over the title, a link to its section's page (from a detail, to the first place); the bar as a `<nav>` named "Screens of {app}" with `aria-current="page"`; the blocks in two balanced columns from 900 pixels. A detail is a page of its own. The page does not load itself again. |
| Visual shell | A window with the app's name. On a phone the bar is at the foot and a detail is a sheet over the list. In a window of 900 pixels or more the bar is on the heading's line and a detail stands beside the list, whose first row is opened with the place. |
| Text and TUI | The app's name, then the places on one line with the current one in brackets (`[All]  By site`). In the TUI `1` to `4` open them, Enter opens a detail and Esc goes back to its row. |
| Television | Opens no screen of an app. |

### `main`

`{"type": "main"}` and nothing more: the `form` directly after it is the
screen's main button, at most one a screen of an app. A front end keeps it in
reach; one that does not know the mark draws the form where it stands. A screen
of the core with a [`figure`](#figure) may mark a second one, a lesser button
beside it, and one that opens the pages of a program: `cards` of one card with
nothing but a title and an `action`.

| Front end | Drawing |
|---|---|
| Web | The fields where the form stands, and its button held at the foot of the window until the page ends. |
| Visual shell | The same: on a phone the button is above the bar, or above the keyboard while one is open; in a window, at the end of the first column. Pressed with a required field empty, it goes to that field. On a screen with a [`figure`](#figure) it is at the foot, or under the answer on a computer, and what it asks opens in a sheet. |
| Text and TUI | The first line under the places, `▶ Add a bookmark`: Enter presses it, or, when it has fields, it says the `paapeos actions run` that asks the same. |

### `switches`

`{"type": "switches"}` and nothing more: the `form` directly after it only
turns things on and off. Its fields are choices between `yes` and `no` and
[`many`](#fieldkind), with hidden ones beside them; its command is a `call`
without a question. Only the kernel builds one: what a person is told of, and
the channels of each kind of message in Settings, Communications. A front end
that does not know the mark draws the form as it is, with its button, and the
same command is sent.

| Front end | Drawing |
|---|---|
| Web | The form as it is: each choice and each option, and the button that sends them. |
| Visual shell | One line for each choice and for each option of a `many`, its words at the left and a switch (`role="switch"`) at the end; the whole line is its target. A change is sent at once with the other fields as they stand, the view is read again where the person is, and a refusal puts the switch back and says why. No button. A form with any other field is drawn as a form. |
| Text and TUI | The form as it is. |
| Television | Draws no form. |

### `figure`

The one picture that answers the screen's question, said as data
([ADR 88](../adr/0088-one-figure-a-screen.md)): at most one a screen, directly
after `places` when there is one, else first. Only the core writes it; one an
app sends is dropped. It says a kind of thing and its numbers, never a colour, a
size or a place, and the blocks after it hold the same content as a list.

| Field | Type | Meaning |
|---|---|---|
| `summary` | `String` | The figure in words, in the reader's language, for who cannot see it; at most 240 bytes. |
| `figure` | `Figure` | What it shows, by its `kind`. |

| `kind` | What it is | Members |
|---|---|---|
| `gauges` | Things, each with the same few measures against a limit | `measures` (1 to 4 names); `things`: `name`, `state`, `target`, `values` (`percent`, `limit`; `null` where not read), at most 60 |
| `load` | One measure of one thing, and what fills it or how it went | `measure`, `unit`, `percent`, `limit`, `before`; `parts` (`name`, `share`, `value`, `state`, `target`), 12 and the rest as one without a name; or `history` (`every` in seconds, `points`, at most 96, `full_in`); `others` (`id`, `name`, `percent`, `limit`) |
| `links` | Things joined by paths that carry something | `nodes` (`id`, `name`, `role`: `outside`, `router`, `resolver`, `machine` or `service`; `count`, `state`), at most 12; `links` (`from`, `to`, `rate`, `state`); `received`, `sent` (the last hour, a point a minute); `disagree` (ids) |
| `map` | Where each thing of the network is joined, and what runs on it ([ADR 92](../adr/0092-one-place-each.md)) | `spots`, what one is joined to before it: `id`, `name`, `what` (`outside`, `router`, `switch`, `wireless`, `point`: a switch or the ports of the router, `network`, `machine`, `storage`, `printer`, `media`, `console`, `phone` or `devices`), `to` (an id), `by` (`cable`, `wireless` or `measured`: [as the network measured](../how-to/measure-the-network.md); absent when it is not known), `label`, `address`, `count`, `state`, `runs` (`name`, `service`, `state`, `address`, the host that opens it; at most 24), `target`; at most 48 |
| `store` | Pools of room, and the devices under them | `pools` (`name`, `capacity`, `parts`: `name`, `bytes`; `limit`, `before`, `state`), at most 4; `devices` (`machine`, `devices`: `state`, `life` from 0 to 1), at most 64 devices |
| `day` | The last 24 hours, and what failed in them | `now`; `since`, from when anything is known of them, when that is later than they began; `program`, the kind of program they are of, for its mark; `slots`, one a quarter of an hour, or `null`; `spans` (`name`, `from`, `to`, absent while it lasts, `solved`, `target`), at most 24 |
| `reach` | Things by how far they can be reached from | `things` (`name`, `reach`: `server`, `network`, `vpn` or `outside`; `within`, the reach declared when the thing answers beyond it; `declared`, `measured`, `target`), at most 60; `refused` |
| `playing` | A title in play, and what arrives | `title`, `picture`, `where`, `position` from 0 to 1, `left` in minutes; `arriving` (`title`, `picture`, `share`, `target`), at most 4 |
| `phase` | How much of a set is behind | `total`, `behind`, `urgent`; `job` (`name`, `steps`, `at`, `failed`) |
| `tasks` | Things a person does today | `tasks` (`name`, `share`, `value`, `mark`), at most 8; `week` (seven days, each the shares of that day, or `null`) |
| `trace` | A value over days, against a plan or within a range | `points`, `plan`, `range`, `target`, `days`, `whole`, `axis`, `named`, `over`; at most 92 points |
| `workers` | Agents, and the job each has in hand | `workers` (`name`, `state`, `step`, `steps`, `waits`, `note`: what it is there for, `value`: how it is, in words, `opens`: whether its row leads to its own pages), at most 6 |
| `queue` | What a pool is committed to | `capacity`, `running` (`name`, `amount`), `waiting`, `done`, `failed`, `providers` (`name`, `amount`, `free`, `accepting`) |
| `decks` | Sets of things due today, and how far each was done | `decks` (`name`, `due`, `done`), `ahead` (counts of the next days) |
| `board` | Things by the steps that what they hold is in, and what of it waits for somebody | `steps` (at most 5 names, the last one the end); `things` (`name`, `note` of at most 48 bytes, `counts`, one a step, `waiting`, `failing`, `state`, `target`), at most 12 |

A `state` is a [`Health`](#health), left out when in order. Every optional member
is left out when it is not known: never a zero. The server cleans each figure
(`Figure::clean`) and refuses none: lists are cut to the numbers above, a
`share` is within 0 to 1, a percent within 0 to 999, a name has at most 128
bytes, and a picture is a path on this server.

```json
{ "type": "figure", "summary": "1 of 2 machines out of its limits: gama.",
  "figure": { "kind": "gauges", "measures": ["Processor", "Memory"], "things": [
    { "name": "alfa", "values": [{ "percent": 38, "limit": 90 }, { "percent": 52, "limit": 85 }] },
    { "name": "gama", "state": "degraded", "values": [{ "percent": 57, "limit": 90 }, { "percent": 94, "limit": 85 }] } ] } }
```

| Front end | Drawing |
|---|---|
| Web | Under the title, with `summary` as its caption; then the `hero` as its answer and the other blocks. |
| Visual shell | [The frame of the screen](../explanation/visual-shell.md#the-frame): the figure, the answer, and the other blocks one step behind, in the list. |
| TUI, and `paapeos status` on a terminal | In cells, every kind ([design](../explanation/tui-design.md#a-screen)): the `hero` as its answer over it, the other blocks one key behind, in the list. |
| Text, television, and a kind a front end does not know | The other blocks. |

The server draws it as SVG at [`GET /shell/figure`](api.md). One with nothing in
it is drawn hollow and dashed; with a `hero` of health `down`, with the cut and
the "×" of what does not answer. The `hero` has then no fact, and the notices
after it say what is missing, or what the program answered.

### `days`

Days one after another, each done, of rest, or without a record
([ADR 87](../adr/0087-the-screen-language-of-an-app.md)). They are calendar
days of a person, with no hour and no zone.

| Field | Type | Meaning |
|---|---|---|
| `title` | `String` | The heading. Empty means none. |
| `note` | `Option<String>` | A sentence that explains how to read it. |
| `first` | `String` | The first day, `YYYY-MM-DD`. |
| `series` | `Vec<DaySeries>` | One series, drawn as weeks from Monday, or two to eight, a line each. All begin on `first`. |
| `summary` | `String` | The same content in words. |

`DaySeries` is `{ "label": String, "days": [DayState] }`, and `DayState` is
`"done"`, `"rest"` or `"none"`. Any other word reads as `"none"`: there is none
for a day missed, since what was not said was not said.

```json
{
  "type": "days",
  "title": "Last days",
  "note": null,
  "first": "2027-04-12",
  "series": [{ "label": "Walk", "days": ["done", "rest", "none", "done"] }],
  "summary": "2 of 4 days done, 1 of rest, 1 without a record."
}
```

**Cleaning.** `presentation::days::Days::block` refuses nothing: one series
keeps its newest 92 days and several their newest seven, with `first` moved to
match; series after the 8th are dropped; an empty `summary` is written in the
reader's language, a sentence for each series. A `first` that is no day makes
the block a `notice` that says the app sent a block that could not be read.

A front end tells the three states apart by shape, and always shows the summary.

| Front end | Drawing |
|---|---|
| Web | A `<table class="days">` of seven columns, headed by the short names of the days, each cell with its word for a reader; then what each shape is, and the summary. |
| Visual shell | A grid of discs, `role="img"` named by the summary and not focusable: full, with a line through it, and an outline; then what each is, and the summary. |
| Text and TUI | `■` done, `▬` rest, `□` no record, seven to a line; then what each is, and the summary. |

### `countdown`

A countdown to a moment: the rest between sets. It carries the moment it ends
as RFC 3339 and how long it lasts, never a number the server updates: each
front end counts by its own clock from the time of the answer, so a telephone
that was locked is right when it opens. At the end it says so in words, and
`action`, when present, is offered then. A front end that does not know it
draws nothing.

| Field | Type | Meaning |
|---|---|---|
| `title` | `String` | The heading. |
| `ends_at` | `String` | When it ends, RFC 3339; a moment to come for what lasts until then. |
| `seconds` | `u32` | How long it lasts, in seconds, from 1 to 86 400. |
| `action` | `Option<Action>` | What can be done once it ends, offered then; left out of the JSON when there is none. |

```json
{
  "type": "countdown",
  "title": "Rest",
  "ends_at": "2027-01-01T00:01:30Z",
  "seconds": 90,
  "action": { "label": "Next set", "url": "https://gym.example.org/next", "target": null }
}
```

An app lists `countdown` in a widget's `blocks` for a `section` or a `screen`.
The core checks that `ends_at` is RFC 3339, writes it in UTC, clamps `seconds`
to 1 to 86 400, cleans the texts, and keeps `action` only when it is a web
address or a place of the app; an `ends_at` that is no moment becomes a failed
`notice` saying the block could not be read.

| Front end | Drawing |
|---|---|
| Web | `<section class="shelf countdown">`, `<h2>` title, the figures counted from `ends_at` by the device's clock while the page is open, the end moment as text (`countdown.ends` in the reader's language, UTC without script), `countdown.done` at the end, then the action as a link. |
| Visual shell | A ring that empties with the time left, drawn in large figures; it counts by the device's clock every tick, so a telephone that was locked is right when it opens. With reduced motion only the figures change. At the end it says `countdown.done` in words and offers the action; it plays a sound or vibrates only when the person touched the screen before. |
| Text and TUI | The heading, the figures counted from `ends_at` by the computer's clock while the screen is open, the end moment on the reader's clock, `countdown.done` when it has passed, and the action; `--json` prints the block as it is. |
| Television | A band with the title, the ring and the figures, the end moment and the action at the end; it counts by the television's own clock, and with reduced motion only the figures change. |

### `reading`

Running text to read, for a language: a title, the language as a BCP 47 tag,
and sentences in order. Each sentence has pieces in order; each piece has its
text, an optional reading (pinyin, kana or phonetics) and an optional place to
open when the word is touched. A sentence may have a sense (a translation),
shown below it. No space is added between pieces: the application puts the
spaces in their texts. A piece that is only punctuation stays joined to the
word before it.

| Field | Type | Meaning |
|---|---|---|
| `title` | `String` | The heading. |
| `language` | `String` | The language of the text, as a BCP 47 tag; set as `lang` on the element that holds it. |
| `sentences` | `Vec<ReadingSentence>` | The sentences, in order. |

`ReadingSentence` is `{ "pieces": [ReadingPiece], "sense": String? }`, and
`ReadingPiece` is `{ "text": String, "reading": String?, "target": Target? }`.
`target` is the same place a row opens; a target that is not a screen of the
app itself is dropped, and the word stays.

```json
{
  "type": "reading",
  "title": "Lesson",
  "language": "ja",
  "sentences": [
    {
      "pieces": [
        { "text": "こんにちは", "reading": "konnichiwa",
          "target": { "kind": "app_screen", "app": "language", "screen": "word", "item": "hello" } },
        { "text": "。" }
      ],
      "sense": "Hello."
    }
  ]
}
```

An app lists `reading` in a widget's `blocks` for a `section` or a `screen`.
The core cleans the texts, keeps at most 60 sentences of 60 pieces, cuts a
piece's text and reading to 200 bytes and a sense to 500, and keeps a piece's
`target` only where a row would keep it.

| Front end | Drawing |
|---|---|
| Web | `<section class="shelf reading">`, `<h2>` title, one `<p class="reading-sentence" lang="...">` per sentence: running text at 26 px on a computer and 24 px on a telephone, `<ruby>word<rt>reading</rt></ruby>` over a word, no space added between pieces and punctuation joined; a word with a target is a link without a box, underlined discreetly and at least 44 px high, marked while its place is open. The whole sentence is read by a screen reader; a sense is below it. |
| Visual shell | The same text in one block: a paragraph per sentence with `lang`, ruby over a word, a target word as a button without a box, underlined discreetly and 44 px high, marked while its place is open; a sense below. Same 26 px on a computer and 24 px on a telephone. |
| Text and TUI | The heading, each sentence as running text with each reading in parentheses after its word, punctuation joined, and the sense on the next line. `--json` prints the block as it is. |
| Television | A band with the title, the sentence in running text with each reading in parentheses (no touch) and the sense below. |

### `secret`

Something shown once and never kept, such as a new device's configuration
with its private key ([ADR 28](../adr/0028-network-services.md)). A front
end shows it, offers to copy it, draws it as a QR code when `qr` is set,
and stores it nowhere: no cache, no history, no log.

A front end that draws screens itself asks the server for the code
(`POST /api/v1/qr`, [the API](api.md)) and draws the squares it answers;
it needs no library for it. It never reads such a screen again by itself,
and drops it when the person leaves it.

| Field | Type | Meaning |
|---|---|---|
| `title` | `String` | The heading. |
| `note` | `String` | What it is, and that it is shown once. |
| `text` | `String` | The text itself. |
| `qr` | `bool` | Whether a phone may read it as a QR code. |

```json
{ "type": "secret", "title": "Configuration for ana-phone", "note": "Shown once: paapeOS keeps no copy.", "text": "[Interface]\nPrivateKey = ...", "qr": true }
```

| Front end | Drawing |
|---|---|
| Web | `<section class="shelf">`, `<h2>` title, the note, the QR code (an SVG drawn by the server, dark on light whatever the theme) and the text with a copy button. The page is served `Cache-Control: no-store`, as every page. |
| Visual shell | The title, the note, the QR code on white, a warning that it shows only now, and the text with a copy button, folded when it is a whole file. A screen that is only a secret ends with one button, and leaving it before that button or a copy asks first. |
| Text and TUI | The heading, the note as a warning, then the text indented. |

## A command's sentence

A command that names a place to go to (`then`) is answered `done` with that
place and, when the action said something of what it did, `message`
([the API](api.md)). A front end goes to the place and says the sentence
once; without one it says that it was done. It does so for an action still
under way too (`202`): the place shows how it goes.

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
| `"poster"` | A tile to open or recognise: an app, a library. | `poster` with a monogram and a colour from the title | `title`, `eyebrow`, `subtitle`, `status`, and `image` behind them; the whole tile links to `url` or `module`. |
| `"panel"` | A panel with text and numbers: a machine, an agent. | `article.card` | Every field. |
| `"feature"` | One thing presented large: its picture wide, its words where the picture ends. | `article.card` in a `feature` | Every field. |
| `"shelf"` | Posters in one row that slides sideways: a few of many. | `poster` | As `poster`. |
| `"still"` | Wide pictures in one row that slides sideways: a frame of a film, with how much of it was watched. | `article.card` | Every field. |
| `"row"` | Cards one under another, each a small picture (or a drawn tile) with its words beside it: a request, a title found. | `article.card` in `rows` | Every field; the bars are not coloured as full. |
| `"news"` | What happened, a line each: `title` says it and `subtitle` when; `status` marks what is new, and what needs a person. | `article.card` in `rows` | Every field. |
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
| `target` | `Option<Target>` | A more precise place inside paapeOS the card leads to, such as a form. It wins over `module`; `url` wins over both. A front end that does not know the target falls back to `module`. |
| `action` | `Option<Action>` | A button inside the card. |
| `command` | `Option<CardCommand>` | A button beside the card that asks for something about it: `{ "label": String, "command": Command }`, drawn and confirmed as a `command` cell. Left out when there is none. On a `row` whose `mark` is `todo` or `done`, the round mark itself is that button, named by the command's label and at least 44 pixels to touch; Enter runs it in the terminal interface. An app's card keeps it only when the action may run, by the same checks and count as a `command` cell, and drops it otherwise; the card stays. |
| `more` | `Vec<CardCommand>` | Other buttons beside it, after `command`. Left out when there are none. An app's card keeps each one by the same checks and count as `command`, and drops it otherwise; the card stays. |
| `since` | `Option<Since>` | Since when it is so: `{ "at": String, "pattern": String, "text": String }`. `at` is RFC 3339; `pattern` is the sentence with `{time}` for how far that is from now and `{at}` for the moment, which a front end writes in the reader's time zone and counts again while it is shown; `text` is the sentence as the server wrote it, for one that counts nothing. Left out when there is none; an app's card loses it. |
| `image` | `Option<String>` | A picture of what the card is about: a path on this server, such as `/api/v1/games/games/7/cover`, never another site's address. A front end ignores anything else (`Card::own_image`), and draws a card without one as before. |
| `icon` | `Option<String>` | Of a [row](#cards): one of the [names below](#the-icons-of-a-row), drawn before the title; the core also names the kind of a program there, whose own mark a front end that has it draws. Left out when there is none, as the three that follow. |
| `mark` | `Option<Mark>` | Of a row: `"todo"`, `"done"`, `"active"` or `"waiting"`, the state of something a person does, in the place of the icon. The front end writes its name. |
| `value` | `Option<String>` | Of a row: its number or word, at the end, at most 48 bytes. |
| `picture` | `Option<Picture>` | A picture an app shows, with its words ([`Picture`](#picture)). Left out when there is none. |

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
  "target": null,
  "action": { "label": "Open console", "url": "https://console.homelab.example/node-1" },
  "image": null
}
```

| Front end | Drawing |
|---|---|
| Web | See `CardStyle`. Poster and panel links (the whole poster tile, the panel title and the panel `action` button) open with `rel="noopener noreferrer"`; alert cards link without `rel`. A card with `target` and no `url` links to that place's page (see `Target`); one with only `module`, to that module's page. `image` fills a poster and heads a panel; an alert does not draw it. |
| Television | Does not draw `image`. |
| Text and TUI | `symbol title  eyebrow  status-label` on the first line (symbol from `status`, else `▲` for alerts, `•` otherwise). Then subtitle, lines, one bar per meter with aligned labels, footer (muted), `url` (code colour), and `↗ label: url` for the action. In the TUI, a card with `module` and no `url` opens that module with Enter. |

### `Picture`

A picture of an app on a card ([bytes](app-manifest.md#bytes)).

| Field | Type | Meaning |
|---|---|---|
| `id` | `Option<String>` | The app's own name for it. Only an app sends it; paapeOS leaves it out. |
| `path` | `Option<String>` | Where this server serves it, written by paapeOS: the only address a front end reads. |
| `alt` | `String` | What it shows, in words. |
| `private` | `bool` | Whether others in the room should not see it. |

`image` of the card is the same path unless the picture is private, so a front end that
does not know `picture` draws a private one not at all. The shell and the classic pages
draw a private one as a cover named "Covered picture: {alt}", which asks for the bytes
only when pressed; on the pages it is a link to the same page with `?shown=<app id>.<id>`. The
terminal prints `alt`. The television draws none.

### `Status`

`{ "health": Health, "label": String }`: a state and its translated name.

### `Meter`

`{ "label": String, "percent": Option<f64> }`: a bar from 0 to 100; `null`
when the provider did not say. Two members may follow (ADR 88), each left out
when absent: `limit`, the percent from 1 to 999 from which it asks for
attention, and `usual`, the two percents it usually is between. Without
`limit` it is progress: no alert word or colour, even at 100%. With one, the
web draws the label with a percentage and a band word (such as "high") above
the bar; `null` is `–` without a bar, and the terminal draws `–`.

### `Action`

`{ "label": String, "url": String }`: a link drawn as a button. It only
opens an address. It never changes anything; changes go through
`Cell::Command`.

### The icons of a row

The set is `paapeos_core::presentation::icons::ROW_ICONS`. A name is added, never
removed; one that is not in it is drawn as a neutral shape.

`agents`, `app`, `apps`, `art`, `board`, `book`, `books`, `calendar`, `camera`, `chat`,
`clock`, `code`, `create`, `creative`, `display`, `documents`, `drive`,
`education`, `family`, `feed`, `file`, `files`, `finance`, `finances`,
`fitness`, `folder`, `gallery`, `game`, `gamepad`, `games`, `gaming`,
`graduation`, `group`, `health`, `heart`, `history`, `home`, `house`,
`household`, `infra`, `interface`, `kanban`, `language`, `launcher`, `learning`,
`library`, `lock`, `log`, `machines`, `mail`, `meal`, `media`, `message`,
`messages`, `milestone`, `milestones`, `ml`, `models`, `money`, `monitoring`,
`network`, `networking`, `news`, `newspaper`, `overview`, `paint`, `palette`,
`passwords`, `patch`, `people`, `person`, `photo`, `photos`, `picture`,
`pictures`, `pool`, `project`, `projects`, `pulse`, `reading`, `requests`,
`roadmap`, `rss`, `ruler`, `scale`, `school`, `screen`, `search`, `security`,
`server`, `services`, `settings`, `sleep`, `smart-home`, `smart_home`,
`smarthome`, `storage`, `studio`, `study`, `target`, `time`, `tool`,
`training`, `update`, `updates`, `upgrade`, `upgrades`, `users`, `vault`,
`wallet`, `window`

`board` (or `kanban`) is a board of tasks, columns of cards; `projects` is a
plan with its lanes, and `code` a terminal.

## `Cell`

One cell of a table. Every cell has a `type`.

| `type` | Fields | Meaning | Web | Text and TUI |
|---|---|---|---|---|
| `text` | `text: String` | Plain text. | Escaped text | Plain |
| `code` | `text: String` | A path, an address, an identifier. | `<code>` | Code colour |
| `link` | `text: String`, `url: String` | Text that leads somewhere. | `<a href rel="noopener noreferrer">` | The text only, accent colour; the URL is not printed |
| `status` | `health: Health`, `label: String` | A state as a coloured label. | Pill | `● label`, `▲ label`, ... |
| `meter` | `percent: f64`, `label: String`; `limit`, `usual` as a [`Meter`](#meter) | How full, as a bar. Always finite, 0 to 100. | Usage bar and percentage (the column heading names it); a band word and alert colour only with a `limit` | `███░░░░░░░  30%`; `│` at the limit and `▓` past it, plain without one |
| `tags` | `tags: Vec<String>` | A few short words. | One `span.tag` each | Joined with `, `, muted |
| `warning` | `text: String` | Something missing or wrong in this cell. | Alert icon and text | `▲ text`, warning colour |
| `command` | `label: String`, `command: Command` | A button that asks the server to carry out an action. | A confirmation (`<details>`) with a form that posts with the session's CSRF token; `–` without a session | `↻ label`; the TUI asks to confirm, then calls the API |
| `open` | `text: String`, `target: Target` | Text that leads to another place inside paapeOS, such as a task's page. | `<a href>` to that place's page (see `Target`); plain text for a target it does not know | `–` in this build |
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
      "kind": "service",
      "source": "cluster",
      "scope": "web",
      "namespace": "web",
      "name": "site"
    }
  },
  { "type": "trend", "points": [1.0, 1.0, null, 0.5, 1.0], "label": "Up 90% of the last hour" },
  { "type": "open", "text": "#7 build", "target": { "kind": "task", "task": 7 } },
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
| `restart_workload` | `kind: WorkloadKind` (`service`, `replicated`, `per_machine`, `unit`, `virtual_machine`), `source: String`, `scope: String`, `namespace: String` (the same as `scope`, still written for clients of 0.9), `name: String` | Rolling restart of a workload, one instance at a time. A command with only `namespace`, and the older kinds (`Deployment`), are still read. | An `operator`, in a scope allowed for that source in `[actions.allowed_scopes]`. |
| `create_enrolment` | none; its arguments are the fields of a `form` | Creates a single-use token for a machine to join the pool. | An `operator`, with `[pool] enabled = true`. |
| `submit_task` | none; its arguments are the fields of a `form` | Submits a task under a profile of `[pool.profiles]`; the scheduler picks the machine. | An `operator`, under a profile that allows what the task asks for. |
| `cancel_task` | `task: TaskId` | Cancels a task; one that runs stops when its machine confirms. | An `operator`. |
| `retry_task` | `task: TaskId` | Runs again a task whose last attempt's outcome is not known, knowing that it may then have run twice. | An `operator`. |
| `drain_machine` | `machine: MachineId`, `drain: bool` | Drains a machine (it finishes what it runs and takes nothing new), or lets it take work again. | An `operator`. |
| `network` | `act: NetworkAction` (as `POST /api/v1/network/actions` takes it) | Acts on a network service: pause or resume filtering, remove a local record, take a name off the lists. The button's confirmation is the person's. | An `operator` ([ADR 28](../adr/0028-network-services.md)). |
| `network_form` | `source: String`, `form: add_record \| list_name \| enrol_device`; its arguments are the fields of a `form` (`name` and `answer`, `name` and `list`, or `device`) | Adds a local record, allows or blocks a name, or lets a device in (answered with a `secret` block). Sending the form is the confirmation. | An `operator`; enrolling only with `[network] remote_access = true`. |
| `call` | `id: String` (an action of the catalog), `arguments` (fixed by the screen; a `form`'s fields are added), `confirm: String?` (the question to ask first, already translated), `danger: bool` (absent when false), `then: Target?` (where to go once it succeeded) | Runs the action through the catalog (ADR 23). Without `confirm` a button sends it when pressed; with it, the front end asks first. `danger` is true for what the catalog calls `destructive` and for an app's action with `danger = true`: only then is the question drawn as a warning, in red and with a line about the audit log; otherwise its button says the command's own label. The question is asked either way, and the server does not read `danger` back. A front end that does not know `then` says it was done ([ADR 32](../adr/0032-outbox-and-section-buttons.md)). | Whoever the action's use case allows: the home's `home_act`, a person's own `messages_*` and `study_*`, an operator's `comms_retry`, an installed app's own (`app.<app>.<action>`). |
| `open` | `target: Target` (the place, before a form's fields are added to it: a field's `name` is a field of the target's JSON, an empty field is left out) | Opens a place, such as a search's results. Nothing changes on the server and nothing is audited: it is a reading, and `action_id` is none. | Whoever may open the place, with the reader's own rights. |

The kernel only puts a command on a screen built for a caller who may carry
it out. The server checks again when it is pressed, and writes the request
and its outcome to the audit log before it answers
([ADR 4](../adr/0004-actions-with-tokens-and-audit.md)).

| Front end | How it sends the command |
|---|---|
| Web | `restart_workload`: `POST /actions/restart` (form, with the CSRF token). Every other command: `POST /actions/command`, with `csrf`, `command` (the command as JSON) and, for a form, its fields. A `call` without `confirm` is a plain button; with it, a confirmation that shows the question |
| Shell, native clients | `POST /api/v1/commands` with `{command, fields}`; a browser session sends its CSRF token in `X-CSRF-Token`. A `call` with `then` answers `{"outcome": "done", "target"}` |
| Terminal interface | A `call` is a line Enter runs, after a yes when it has `confirm` |
| JSON clients, CLI, TUI | `POST /api/v1/actions/restart` with `{"namespace", "kind", "name"}` and an operator token; for the pool, `POST /api/v1/pool/enrolments`, `POST /api/v1/tasks`, `POST /api/v1/tasks/{id}/cancel`, `POST /api/v1/tasks/{id}/retry` and `POST /api/v1/pool/machines/{id}/drain` |
| MCP | The `restart_workload` tool. The pool's commands have no MCP tool: an agent reads the pool, it does not run tasks |

`Command` is the only list of actions. A new action is a kernel change: a
variant here, a use case that checks the role and audits, a route, and a case
in each front end's command handler.

On the web, the confirmation of a `command` cell names what it acts on: the
task's number for `cancel_task` and `retry_task`, the text of the row's first
cell (the machine's name) for `drain_machine`.

## `Target`

A place inside paapeOS that an `open` cell or a card leads to. Tagged by
`kind`. Each front end turns it into its own kind of link, so the kernel
never writes a route.

| `kind` | Fields | Place | Web page |
|---|---|---|---|
| `module` | `module: Module` | A module's screen. | `/{module}` |
| `task` | `task: TaskId` | One task of the pool: its attempts and its output. | `/pool/tasks/{task}` |
| `task_form` | none | The form that submits a task. | `/pool/tasks/new` |
| `enrolment_form` | none | The form that creates an enrolment token. | `/pool/enrol` |
| `studio` | `part`: `photos`, `images`, `videos` or `games` | One part of the Studio, with its details ([ADR 29](../adr/0029-studio.md)). | `/studio/{part}` |
| `app_screen` | `app: String`, `screen: String`, `item: String?` | A screen of an installed app's own ([ADR 87](../adr/0087-the-screen-language-of-an-app.md)): `screen` is the id of a widget with `placement = "screen"`, `item` one thing of a list, 1 to 64 of `A-Z a-z 0-9 _ . -`. Whoever may see the app; to anybody else it is a place that is not there. | `/apps/{app}/screens/{screen}[?item=]` |
| `network_filter` | `source: String` | One DNS filter: what it blocks most, its local records, its lists, its leases, and forms for operators. | `/network/filters/{source}` |
| `network_access` | `source: String` | One way in from outside: whether it can work, its devices, and the enrol form for operators. | `/network/access/{source}` |
| `network_firewall` | `source: String` | One firewall, read only: what is open to the outside, its certificates, zones, rules, forwards and leases. | `/network/firewalls/{source}` |
| `machine` | `machine: String`, `measure: String?` | One machine: its processor, memory or disk against its limit, the memory when `measure` is absent, with what fills it, or how it went ([ADR 88](../adr/0088-one-figure-a-screen.md)). Viewers. | `/infra/machines/{machine}[?measure=]` |
| `topology` | none | The lab's topology as tables: its links and devices, the textual equivalent of the diagram. Viewers. | `/infra/topology` |
| `network` | `tab: NetworkTab?` | The network in one place ([ADR 92](../adr/0092-one-place-each.md)), one tab of it: `map` (when absent), `machines`, `addresses`, `connection` or `alerts`. Its first block is the bar of the tabs. Viewers. | `/infra/topology`, `/infra`, `/network`, `/networking`, `/monitoring` |
| `checks` | `group: String?` | The health checks of one group, or every one when absent; a group count in Monitoring opens it. Viewers. | `/monitoring/checks[?group=]` |
| `code` | `tab: CodeTab?`, `q: String?` | The code in one place: the owner's active projects (`projects`, when absent) or every repository (`repositories`), filtered by `q`. Its first block is the bar of the tabs. The projects are for members, the repositories for viewers. | `/code`, `/code/repositories[?q=]` |
| `trust` | none | Trust this house: the house's authority and the step for each system ([ADR 33](../adr/0033-certificates-and-reach.md)). Members too. | `/trust` |
| `programs` | none | Get the applications: the program for the device that asks, by its `User-Agent`, then every one the server keeps ([ADR 59](../adr/0059-updates-of-apps-and-programs.md)). Members too. | `/get` |
| `project` | `project: String` (`service/owner/name`) | One project: what waits for the owner, its roadmap, what is in progress and to do, its pull requests and releases ([ADR 37](../adr/0037-projects.md)). | `/projects/{service}/{owner}/{name}` |
| `packages` | `repository: String?`, `package: String?` | Packages and images ([ADR 91](../adr/0091-packages-and-images.md)): every repository, one by its service id, or one thing of it, as `kind:name`, with its versions. Viewers. | `/packages`, `/packages/{repository}[?package=]` |
| `package_ways` | `repository: String`, `package: String?` | The exact lines a device uses that repository with, for each system; with `package`, for that thing. Viewers. | `/packages/{repository}/use[?package=]` |
| `media_home` | none | Films and series: what the reader was watching, then a row for each library of the media sources they browse ([ADR 64](../adr/0064-films-and-series-in-the-browser.md)). | `/media/titles` |
| `media_library` | `source: String`, `library: String`, `offset: usize?` | One library, a page at a time. | `/media/titles/{source}/{library}[?offset=]` |
| `media_title` | `source: String`, `item: String` | One film, series, season or episode. | `/media/title/{source}/{item}` |
| `media_requests` | none | What was asked of the request managers, each followed to where it is now. Members too. | `/media/requests` |
| `media_ask` | `q: String?` | One search over what the house has and what can be asked for, with the button that asks. Members too. | `/media/ask[?q=]` |
| `media_wanted` | `source: String`, `item: String` | One title of a request manager (`movie-<id>` or `tv-<id>`), with the seasons and the subtitle to choose before asking for it. Members too. | `/media/ask/{source}/{item}` |
| `conversation` | `inbox: String`, `conversation: String` | One conversation of the reader's own inbox: its messages, mark read, reply ([ADR 32](../adr/0032-outbox-and-section-buttons.md)). | `/messages/{inbox}/thread?conversation=` |
| `study_deck` | `deck: u64` | One of the reader's decks: what is due, add a card, its cards and the way to its menu. | `/study/decks/{deck}` |
| `study_deck_manage` | `deck: u64` | One of the reader's decks in its own menu: remove it, asked first. | `/study/decks/{deck}/manage` |
| `study_card` | `deck: u64`, `card: u64` | One card of the reader's deck: its front and back, change it or remove it. | `/study/decks/{deck}/cards/{card}` |
| `study_review` | `deck: u64`, `card: u64?` | Reviewing: the next due card's front; with `card`, its answer and the grades. | `/study/decks/{deck}/review[?card=]` |
| `game_library` | `search: String?`, `platform: String?`, `favourites: bool`, `playable: bool`, `offset: u64?` | The games of the libraries that match, for whom the Games section is shown to ([ADR 50](../adr/0050-playing-games.md)). | `/games/library[?search=&platform=&favourites=true&playable=true&offset=]` |
| `converter` | `converter: String` | One video converter, for whom the Games section is shown to: what it says of itself, its consoles and, for an operator, its settings ([ADR 61](../adr/0061-consoles-through-a-converter.md)). | `/games/converters/{converter}` |
| `game_play` | `game: String`, `computer: String?` | One game of the gaming computers, by the `id` of `GET /api/v1/games/play`: the computer it is played on and why, playing it, giving the computer back, and the other computers that have it ([ADR 50](../adr/0050-playing-games.md)). | `/games/play?game=[&computer=]` |
| `game_send` | `source: String`, `game: u64?`, `app: usize?` | One game of a library or one application of a gaming computer: this device, a button for each television the reader may send it to, and what became of the last time ([ADR 50](../adr/0050-playing-games.md)). | `/games/send?source=[&game=&app=]` |
| `file_search` | `q: String`, `source: String?` | What the reader's sources of files hold by that name, in one source when named ([ADR 36](../adr/0036-files.md)). | `/files/search[?q=&source=]` |
| `updates` | none | The updates of the lab: what is old or vulnerable and what is planned ([ADR 34](../adr/0034-updates.md)). | `/updates` |
| `notifications` | none | The reader's own notifications, each leading to its place, and the form that chooses what they are told of ([ADR 63](../adr/0063-what-is-told-without-being-looked-at.md#what-a-person-is-told-of-their-own-doing)). Members too. | `/notifications` |
| `outbox` | `state: String?` | The outbox of communications, filtered by state. | `/outbox[?state=]` |
| `settings` | `part: String`, `item: String?` | A part of the settings (ADR 30): `services`, `network`, `certificates`, `people`, `comms`, `interface` or `history`; `item` is a service's id, a route's number under `comms`, or `new:<adapter>` for the form that adds one. Viewers and operators who signed in. | `/settings/{part}`, `/settings/{part}/{item}` |

```json
[
  { "kind": "module", "module": "pool" },
  { "kind": "task", "task": 7 },
  { "kind": "task_form" },
  { "kind": "enrolment_form" },
  { "kind": "studio", "part": "videos" },
  { "kind": "conversation", "inbox": "ana-matrix", "conversation": "!family:example.org" },
  { "kind": "study_review", "deck": 3, "card": 12 },
  { "kind": "outbox", "state": "dead" }
]
```

`paapeos_web::routes::target_path` is the web's list. A target a front end
does not know is drawn as plain text, never as a broken link.

## `Field`

One field of a `form`.

| Field | Type | Meaning |
|---|---|---|
| `name` | `String` | The name it is sent under. `csrf` and `command` are never used: the web sends them itself. |
| `label` | `String` | What it asks for, already translated. |
| `kind` | `FieldKind` | What kind of value it takes. |
| `required` | `bool` | Whether it must be filled in. |
| `value` | `String` | What it holds now: a default, or what the person sent last time. |
| `hint` | `Option<String>` | A sentence that helps fill it in. |
| `error` | `Option<String>` | What is wrong with the value it holds. |
| `group` | `Option<String>` | The heading of the group of fields it belongs to; consecutive fields with the same group are drawn together. |
| `when` | `Option<FieldWhen>` | When it is shown; left out of the JSON when it always is. Since 0.28.0. |

In Rust, `Field::new(name, label, kind)` builds an empty, optional field
with no hint.

`FieldWhen` is `{ "field": String, "is": [String] }`: the field is shown only while
the field named `field`, a `choice` of the same form, holds one of the values in `is`.
While it is not shown its value is not sent, and `required` does not apply:

```json
{ "name": "p.days", "label": "Days", "kind": { "type": "many", "options": [] },
  "required": true, "value": "", "hint": null, "error": null, "group": null,
  "when": { "field": "p.repeat", "is": ["weekly"] } }
```

The server decides: a front end that does not know `when` shows the field always, and
what it sends for a field that is not asked for is dropped. Only a form of
[an app's action](app-manifest.md#forms) has it.

| Front end | A field with `when` |
|---|---|
| Web | The field is in a `<div class="when wN">`, and each option of the other field that shows it has `data-shows="wN"`. The stylesheet hides it with `:has()` while no such option is chosen, without a script; a browser without `:has()` shows every field. The control has no `required`: the server asks for it. |
| Visual shell | Shown and hidden as the other field changes, without moving the focus. While hidden its controls are disabled: it is not required and not sent. |
| Text and TUI | A line under the command: `days: only when repeat is weekly.` |

### `FieldKind`

Tagged by `type`.

| `type` | Fields | Value | Web control |
|---|---|---|---|
| `text` | none | One line of text. | `<input type="text">` |
| `number` | `min: Option<u64>`, `max: Option<u64>` | A whole number. | `<input type="number" step="1" inputmode="numeric">` with `min` and `max` |
| `lines` | none | Several lines, one item on each (arguments, `NAME=value` pairs). | `<textarea>`, as wide as the form |
| `choice` | `options: Vec<Choice>` | One of a few values. | At most 8 options of at most 24 characters each: a group of buttons (`<input type="radio">`), one pressed at a time, with `–` first when it may be left out. Otherwise a `<select>`; a value that is none of the options shows as `–` |
| `many` | `options: Vec<Choice>` | Any of a few values, none included: one text with those chosen separated by commas, such as `2,4`. A parameter of an action that is a list gets a list; a [`many` of an app](app-manifest.md#what-a-person-gives) gets the text. | One `<input type="checkbox">` each; the server joins them. In the shell, at most 8 options of at most 24 characters each are buttons in one row, several pressed at once |
| `date` | `min`, `max: Option<String>` | A day, `YYYY-MM-DD`, without an hour or a zone. | `<input type="date">` with `min` and `max` |
| `decimal` | `min`, `max`, `step`, `unit: Option<String>`, `places: u8` | An exact number, as text with a dot. | A field with the decimal keyboard and the unit beside it. In the shell, one with `min`, `max`, `step`, a value and at most 5 000 steps is a ruler, moved by a finger or the keys, with **Type the value** under it |
| `amount` | `currency: String`, `min`, `max: Option<String>`, `places: u8` | An exact amount of money, as text with a dot. | The same field, with `R$`, `US$`, `€` or the currency's code before it |
| `file` | `kinds: Vec<FileKind>` (`image`, `pdf`, `text`), `max_bytes: u64`, `camera: bool` | The app's name for a file it was sent. | In the shell, buttons that take or choose the file, which is sent at once ([`PUT /api/v1/files/sent`](api.md#put-apiv1filessent)), and its state in words. On the pages, `<input type="file">` in a form sent as `multipart/form-data` |
| `hidden` | none | A value sent back as it is, without showing it, such as a task's idempotency key. | `<input type="hidden">` |

`Choice` is `{ "value": String, "label": String }`: what is sent and what a
person reads. In Rust, `Choice::new(value, label)`.

The numbers of `decimal` and `amount` are shown with the reader's decimal mark and may
be written with a comma or a dot. The terminal says the form of each field in the
command it prints: `read_by=YYYY-MM-DD minutes=0.0 --file cover=…`.

The browser's checks (`required`, `min`, `max`) only help the person: the
server checks every field again, with the same rules, in
`paapeos_core::presentation::forms`, and draws the form back with an error
on each field that is wrong.

## `LogLine` and `Stream`

`LogLine` is `{ "stream": Stream, "text": String }`: one line, without its
line break. `Stream` says where it came from.

| JSON | Meaning | Web class |
|---|---|---|
| `"output"` | What the program wrote to its output. | `line` |
| `"error"` | What the program wrote to its error output. | `line err` |
| `"system"` | What paapeOS, or the agent that ran the program, says about it. | `line sys` |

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
2. Match on `type`. Draw the six blocks and eleven cells above. A front end
   that cannot send a form may leave `form` out, as the terminal does.
3. Draw an unknown `type`, `style` or `tone` as nothing, or as `–`. Never
   fail the whole screen. A parser of your own must tolerate unknown tags;
   the `paapeos-core` types already do, by their `Unknown` variants (see
   [Serialization rules](#serialization-rules)).
4. Show `status` and `health` with a word or a symbol, not colour alone.
5. Treat every string as untrusted text. Escape it; never interpret it as
   markup or terminal codes.
6. Send a `command` only through the API, never by building your own request
   from the cell's text.
7. Turn a `target` into a link only through your own list of places, and
   draw one you do not know as plain text.
