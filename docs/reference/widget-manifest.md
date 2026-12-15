# Widget manifest and app protocol (draft)

> **Status: Draft. Target: paapeOS 0.10. Not implemented.**
>
> paapeOS 0.9 does not read manifests, does not install apps and does not
> speak this protocol. Everything on this page can change before 0.10. To
> build a widget today, follow
> [Build a native widget](../how-to/build-a-native-widget.md).
>
> What is **not** draft on this page: the `Screen`, `Block` and `Cell` JSON in
> the protocol examples. Those are the 0.9 types, documented in the
> [blocks reference](blocks.md).

This page specifies two things:

1. **The manifest**: a TOML file, `paapeos-app.toml`, that describes one app
   (a widget): who it is, where it shows, what it may do.
2. **The paapeOS app protocol** (`paapeos-app/1`): the HTTP routes an app
   serves when it runs as its own program.

The machine-readable form of the manifest is the JSON Schema
[`schema/widget-manifest.schema.json`](../../schema/widget-manifest.schema.json)
(JSON Schema 2020-12). Three complete manifests are in
[`examples/widgets/`](../../examples/widgets/).

## Terms

| Term | Meaning |
|---|---|
| App | One integration, described by one manifest. |
| Widget | One thing an app shows: an overview card, blocks in a section, or a screen. An app has zero or more. |
| Section | A group in the navigation. The built-in ones are the 0.9 modules. |
| Core | paapeOS itself: `paaped` and its crates. |
| Owner | The person who runs the paapeOS installation. |
| Entry | How the core reaches the app: `native`, `http` or `link`. |

## A manifest at a glance

```toml
manifest_version = 1

[app]
id = "rss-reader"
version = "0.1.0"
name = "RSS reader"
names = { es = "Lector RSS", pt = "Leitor de RSS" }
summary = "Unread entries per feed of an RSS reader with the Miniflux API."
section = "media"
icon = "icon.svg"
levels = ["shortcut", "health", "overview", "screen"]
paapeos = ">=0.10.0"

[entry]
kind = "native"
adapter = "rss-reader"

[permissions]
provides = ["feeds"]
secrets = ["api_token"]

[health]
path = "/healthcheck"

[[widgets]]
id = "unread"
placement = "section"
title = "Feeds"
capability = "feeds"
blocks = ["table", "notice"]

[[widgets]]
id = "unread_total"
placement = "overview"
title = "Unread"
capability = "feeds"
blocks = ["cards"]
```

The `overview` level needs the `unread_total` widget and the `screen` level
needs the `unread` one (see [levels](#levels)). The full file, with the
translations, is
[`examples/widgets/rss-reader/paapeos-app.toml`](../../examples/widgets/rss-reader/paapeos-app.toml).

## Fields

TOML requires top-level keys before the first table, so `manifest_version`
comes first. Every table and key below is closed: an unknown key is an error.

### Top level

| Key | Type | Required | Meaning |
|---|---|---|---|
| `manifest_version` | integer | yes | The manifest format. Only `1` exists. |
| `[app]` | table | yes | Identity and placement. |
| `[entry]` | table | yes | How the core reaches the app. |
| `[permissions]` | table | no | What the app asks for. Absent means nothing. |
| `[health]` | table | when `levels` has `health` | How the core checks the app answers. |
| `[[widgets]]` | array of tables | no | What the app shows. At most 16. |
| `[[actions]]` | array of tables | no | What a person can ask the app to do. At most 32. |
| `[[events]]` | array of tables | no | What the app reports. At most 32. |
| `[search]` | table | no | What the app answers in search. |

### `[app]`

| Key | Type | Required | Rule |
|---|---|---|---|
| `id` | string | yes | `^[a-z][a-z0-9-]{1,31}$`. Unique in an installation. Never reused for another app. |
| `version` | string | yes | Semantic Versioning 2.0, such as `1.2.0`. |
| `name` | string | yes | English, 1 to 120 characters. |
| `names` | table | no | Other languages: `{ es = "...", pt = "..." }`. Keys are `xx` or `xx-YY`. |
| `summary` | string | no | One sentence, English, at most 200 characters. |
| `summaries` | table | no | `summary` in other languages. |
| `section` | string | yes | A built-in section (`apps`, `media`, `code`, `agents`, `infra`, `storage`, `network`, `monitoring`, `ml`, `vault`) or a new id with the same rule as `id`. Never `overview`, `services`, `settings`, `admin`, `api`, `assets`, `login` or `logout`. |
| `icon` | string | yes | A relative path to an `.svg` file, without `..` and not starting with `/`. See [the icon rules](#icon). |
| `levels` | array | yes | What the app offers; see [levels](#levels). |
| `paapeos` | string | no | The core versions it works with, as a Cargo requirement: `">=0.10.0, <0.11"`. |
| `homepage` | string | no | `http` or `https` URL. |
| `license` | string | no | An SPDX expression. |
| `authors` | array | no | Names, at most 16. |

The name and summary a person reads follow their language: `names.<lang>`
when present, `name` otherwise. This is the same fallback the core's
translations use.

### `[entry]`

Exactly one of three shapes:

| `kind` | Other keys | Meaning |
|---|---|---|
| `"native"` | `adapter` (required) | An adapter compiled into paapeOS, listed in `ADAPTERS` in `crates/paapeos-providers/src/registry.rs`. |
| `"http"` | `protocol = "paapeos-app/1"` (required) | A program that serves [the app protocol](#the-paapeos-app-protocol-paapeos-app1). The owner gives its address when installing it, never the manifest. |
| `"link"` | `url` (required, `http` or `https`) | A tile that opens an address. Nothing else. |

```toml
[entry]
kind = "http"
protocol = "paapeos-app/1"
```

### Levels

| Level | What it gives | Needs |
|---|---|---|
| `shortcut` | A tile with the icon and the name in the section. | Nothing. |
| `health` | Up or down on the tile and on the Services map, with a sparkline. | `[health]`. |
| `overview` | One card block on the overview. | A widget with `placement = "overview"`. |
| `screen` | Blocks in the section's screen, or a screen of its own. | A widget with `placement = "section"` or `"screen"`. |
| `actions` | Buttons that change something, confirmed and audited. | `[[actions]]`. |
| `notifications` | Events a person may subscribe to. | `[[events]]`. |
| `search` | Results in the global search. | `[search]`. |

A `link` entry offers `shortcut` and `health` only.

### `[permissions]`

| Key | Type | Default | Meaning |
|---|---|---|---|
| `provides` | array of capabilities | `[]` | Capabilities the app fills. For a `native` entry, exactly the capabilities its adapter declares. |
| `reads` | array of capabilities | `[]` | Capabilities of the core an `http` app may read back through `/api/v1/`, with a token scoped to them. |
| `secrets` | array of ids | `[]` | Secrets the owner gives at install time, each as a file path. At most 8. |
| `notify` | boolean | `false` | Whether events may become notifications. |

A capability is a slug as `paapeos_core::service::Capability::slug` writes
it: `machines`, `alerts`, `checks`, `cluster`, `volumes`, `models`, `vault`,
`code`, `media`, `downloads`, `wanted`, `requests`, and any capability a
later release adds. The core refuses a slug it does not know.

Granting is explicit. At install time the core shows the owner every
permission and installs nothing the owner did not accept. An update that asks
for more permissions waits for the owner again.

### `[health]`

| Key | Type | Default | Rule |
|---|---|---|---|
| `path` | string | the address itself | Starts with `/`. |
| `expect_status` | array of integers | any `2xx` | Each from 100 to 599. |
| `interval_seconds` | integer | 60 | 15 to 3600. |
| `timeout_seconds` | integer | 5 | 1 to 30. |

The result feeds the same health history (`HealthHistory` port) and
sparkline as a `[[services]]` entry does in 0.9.

### `[[widgets]]`

| Key | Type | Required | Rule |
|---|---|---|---|
| `id` | string | yes | `^[a-z][a-z0-9_]{0,31}$`, unique in the manifest. |
| `placement` | string | yes | `overview`, `section` or `screen`. |
| `title` | string | yes | English. |
| `titles` | table | no | Other languages. |
| `blocks` | array | yes | Every block `type` the widget may return: `hero`, `table`, `cards`, `notice`. The core drops any other. |
| `capability` | string | `native` only | The capability whose data the core turns into blocks. |
| `screen` | string | `http` only | The id in `GET /paapeos/v1/screens/{id}`. |
| `refresh_seconds` | integer | no | How long the core reuses an answer. 10 to 86400, default 30. |

| Placement | Where it shows | Block limit |
|---|---|---|
| `overview` | The overview, after "needs attention". | One block, `cards` or `notice`. |
| `section` | The section's screen, after the built-in blocks. | Any declared blocks. |
| `screen` | A screen of its own, listed under the section. | Any declared blocks. |

### `[[actions]]`

| Key | Type | Required | Rule |
|---|---|---|---|
| `id` | string | yes | Local id. The route is `POST /paapeos/v1/actions/{id}`. |
| `label` | string | yes | The button's text, English. |
| `labels` | table | no | Other languages. |
| `role` | string | yes | `"operator"`. No other role may act (as `Role::may_act` in 0.9). |
| `confirm` | string | yes | The question a person answers first. `{param}` placeholders allowed. |
| `confirms` | table | no | `confirm` in other languages. |
| `audit` | table | yes | `verb` (required): a dotted verb such as `bill.mark_paid`. `target` (optional): what it acts on, with `{param}` placeholders. |
| `danger` | boolean | no | Drawn as a destructive button. Default `false`. |
| `params` | array of tables | no | At most 8. See below. |

The core records every action as an `AuditEvent` (0.9 type) with
`action = "app.<app id>.<verb>"`, `actor` the person or token name, and
`target` filled from `audit.target`.

`[[actions.params]]`:

| Key | Type | Required | Rule |
|---|---|---|---|
| `name` | string | yes | Local id. |
| `type` | string | yes | `string`, `integer`, `boolean` or `choice`. |
| `label`, `labels` | string, table | no | What the form shows. |
| `required` | boolean | no | Default `true`. |
| `max_length` | integer | no | For `string`. 1 to 1024, default 256. |
| `minimum`, `maximum` | integer | no | For `integer`. |
| `choices` | array of ids | for `choice` | The allowed values. |
| `audited` | boolean | no | Whether the value goes into the audit log. Default `true`. Set `false` for a value that must not be stored. |

### `[[events]]`

| Key | Type | Required | Rule |
|---|---|---|---|
| `id` | string | yes | Local id. |
| `title`, `titles` | string, table | yes, no | What the event is. |
| `severity` | string | yes | `info` (shown as `up`), `warning` (`degraded`) or `critical` (`down`). |
| `notify` | string | no | `off` (default): recorded only. `opt_in`: a person may subscribe. `opt_in` needs `permissions.notify = true`. |
| `attention` | boolean | no | An unresolved event shows under "needs attention" on the overview. Default `false`. |

There is no `notify = "on"`: nobody receives a notification they did not
ask for.

### `[search]`

| Key | Type | Required | Rule |
|---|---|---|---|
| `kinds` | array of ids | yes | The kinds of result, such as `bill`. |
| `min_query` | integer | no | Shortest query sent to the app. 1 to 16, default 2. |
| `max_results` | integer | no | 1 to 50, default 10. |

## Versioning

- `manifest_version` is the format, not the app. It changes only when a
  manifest that was valid stops meaning the same thing.
- Within one `manifest_version`, a release of paapeOS may add optional keys.
  It never adds a required key, never changes a default and never removes a
  key.
- A core refuses a `manifest_version` it does not know, naming the file and
  the versions it reads.
- `app.version` is the app's own version. An update installs only a version
  greater than the installed one, by Semantic Versioning order.
- `app.paapeos` lets an app refuse a core it was not built for. The core
  checks it at install and at every start.
- The protocol has its own version, in `entry.protocol` (`paapeos-app/1`)
  and in the route prefix (`/paapeos/v1/`).

## Validation rules

The JSON Schema enforces the shape. The core also checks, at install and at
every start:

1. `app.id` is not used by another installed app, and `app.section` does not
   clash with a reserved route.
2. A `native` entry names an adapter this build ships, and
   `permissions.provides` equals that adapter's `capabilities`.
3. Every capability in `provides` and `reads` exists in this build.
4. Every `secrets` entry has a file configured by the owner, and the file can
   be read. Its content is never logged.
5. The icon passes [the icon rules](#icon).
6. Every level has what it needs (the table under [levels](#levels)).
7. Widget, action and event ids are unique within the manifest.
8. `{param}` placeholders in `confirm` and `audit.target` name declared
   params.
9. Every text is valid UTF-8 with no control characters.

A manifest that fails a rule is not installed, and the error names the file,
the key and the rule. As with `[[services]]` in 0.9, paapeOS never starts
half-working.

### Icon

- An SVG file of at most 32 KiB, with a `viewBox`.
- No `<script>`, `<foreignObject>`, `<iframe>`, `<image>`, `<use>` that
  points outside the file, `on*` attributes, `style` with `url(...)`, or any
  `href` that is not a `#fragment`.
- The core sanitises the icon, stores it, and serves it from its own origin.
  It never links to the app for an icon.
- Draw with `currentColor`, so the icon follows the light and dark themes.

## Security: what paapeOS never allows

These rules hold for every entry kind. They extend the 0.9 security model
(read-only by default, tokens in files, every action audited).

| Never | Why |
|---|---|
| An app sends HTML, CSS or script to a front end. | An app returns blocks. Each front end draws them with its own code and escapes every string. |
| A link in a block that is not `http` or `https`. | The core turns any other `link` cell, card `url` or `action.url` into plain text. |
| An action without a confirmation, a role check and an audit record. | The core checks the role, writes `requested` to the audit log, then calls the app, then writes the outcome. An action that cannot be audited is not carried out, as in 0.9. |
| An app acting as a person. | The core calls the app; the app never receives the person's session or token. It receives the actor's name and role, for its own records only. |
| An app reading secrets. | Secrets are files the core reads. The app gets only its own `secrets`, and the vault capability never carries secrets. |
| An app calling another app or the core's write routes. | An app's token, when `reads` is not empty, is scoped to `GET` on those capabilities. |
| A widget that hides a failure. | A widget that fails or times out shows as a `failed` notice with the reason, as a `Section::Failed` does in 0.9. |
| A notification nobody asked for. | Only `opt_in`, per person. |
| Exposing anything to the internet. | Installing an app opens no port and creates no route outside `/apps/<id>/` on the core. |
| A command for another app, or a core command. | An app may put only its own declared actions in `command` cells. The core drops `restart_workload` and any other app's actions from an app's screens. |
| Unbounded answers. | Each answer is cut at 256 KiB, 200 rows per table, 64 cards per block and 2 KiB per string. Each call has the time limit of `[http]`. Redirects are followed only to the same host and never from `https` to `http`, as the 0.9 HTTP client does. |

## The paapeOS app protocol (`paapeos-app/1`)

The protocol is what an `http` entry serves. Every route is relative to the
address the owner gave when installing the app, such as
`http://10.0.0.40:8080`.

### Requests the core sends

Every request carries:

| Header | Value |
|---|---|
| `Authorization` | `Bearer <secret>`, the content of the app's first secret file. The app must refuse any request without it. |
| `Accept-Language` | `en`, `es` or `pt`: the reader's language. |
| `X-Paapeos-Version` | The core's version, such as `0.10.0`. |
| `X-Paapeos-Request` | A unique id for the request, for logs. |

Requests made for a person also carry `X-Paapeos-Actor` (the name the audit
log records) and `X-Paapeos-Role` (`viewer` or `operator`). The app uses them
for its own records. It must not use them to decide what is allowed; the core
already decided.

### Routes

| Method and path | Level | Answer |
|---|---|---|
| `GET /.well-known/paapeos/manifest` | always | The manifest as JSON. |
| `GET <health.path>` | `health` | Any status in `expect_status`. |
| `GET /paapeos/v1/screens/{id}` | `overview`, `screen` | A `Screen`. |
| `POST /paapeos/v1/actions/{id}` | `actions` | The outcome of the action. |
| `GET /paapeos/v1/events?after={cursor}` | `notifications` | Events since the cursor. |
| `GET /paapeos/v1/search?q={query}&limit={n}` | `search` | Results. |

An app answers `404` for an id it did not declare, `401` without a valid
token, and `application/json` for every JSON answer. The core treats any
other status as the failure of that widget only.

### `GET /.well-known/paapeos/manifest`

The manifest file, parsed from TOML and served as JSON: same keys, same
schema, nothing left out. For
[`examples/widgets/personal-finance/paapeos-app.toml`](../../examples/widgets/personal-finance/paapeos-app.toml)
the answer is:

```json
{
  "manifest_version": 1,
  "app": {
    "id": "personal-finance",
    "version": "1.2.0",
    "name": "Personal finance",
    "names": {"es": "Finanzas personales", "pt": "Finanças pessoais"},
    "summary": "Bills due, account balances and the month's budget.",
    "summaries": {
      "es": "Facturas por pagar, saldos y el presupuesto del mes.",
      "pt": "Contas a pagar, saldos e o orçamento do mês."
    },
    "section": "finance",
    "icon": "static/icon.svg",
    "levels": ["shortcut", "health", "overview", "screen", "actions", "notifications", "search"],
    "paapeos": ">=0.10.0, <0.11",
    "homepage": "https://finance.example.com",
    "license": "MIT"
  },
  "entry": {"kind": "http", "protocol": "paapeos-app/1"},
  "permissions": {
    "provides": [],
    "reads": [],
    "secrets": ["app_token"],
    "notify": true
  },
  "health": {
    "path": "/paapeos/v1/health",
    "expect_status": [200],
    "interval_seconds": 60,
    "timeout_seconds": 3
  },
  "widgets": [
    {
      "id": "bills",
      "placement": "screen",
      "title": "Bills",
      "titles": {"es": "Facturas", "pt": "Contas"},
      "screen": "bills",
      "blocks": ["hero", "table", "notice"],
      "refresh_seconds": 60
    },
    {
      "id": "budget",
      "placement": "section",
      "title": "Budget",
      "titles": {"es": "Presupuesto", "pt": "Orçamento"},
      "screen": "budget",
      "blocks": ["cards", "notice"],
      "refresh_seconds": 300
    },
    {
      "id": "due_soon",
      "placement": "overview",
      "title": "Bills due soon",
      "titles": {"es": "Facturas por vencer", "pt": "Contas a vencer"},
      "screen": "due_soon",
      "blocks": ["cards"],
      "refresh_seconds": 300
    }
  ],
  "actions": [
    {
      "id": "mark_paid",
      "label": "Mark as paid",
      "labels": {"es": "Marcar como pagada", "pt": "Marcar como paga"},
      "role": "operator",
      "confirm": "Mark {bill} as paid?",
      "confirms": {
        "es": "¿Marcar {bill} como pagada?",
        "pt": "Marcar {bill} como paga?"
      },
      "audit": {"verb": "bill.mark_paid", "target": "bill {bill}"},
      "params": [
        {
          "name": "bill",
          "type": "string",
          "label": "Bill",
          "max_length": 64
        }
      ]
    }
  ],
  "events": [
    {
      "id": "bill_due",
      "title": "A bill is due in three days",
      "titles": {
        "es": "Una factura vence en tres días",
        "pt": "Uma conta vence em três dias"
      },
      "severity": "warning",
      "notify": "opt_in",
      "attention": true
    },
    {
      "id": "budget_exceeded",
      "title": "A budget category is over its limit",
      "titles": {
        "es": "Una categoría superó su límite",
        "pt": "Uma categoria passou do limite"
      },
      "severity": "info",
      "notify": "opt_in"
    }
  ],
  "search": {"kinds": ["bill", "account"], "min_query": 2, "max_results": 10}
}
```

The core reads it at install and on every update. If the served manifest and
the installed one differ, the core keeps the installed one and shows an
update to the owner.

### `GET /paapeos/v1/screens/{id}`

Returns a `ui::Screen`, the 0.9 type, exactly as `GET /api/v1/ui/{module}`
serves it. Every text is already in the language of `Accept-Language`.

```http
GET /paapeos/v1/screens/bills HTTP/1.1
Host: 10.0.0.40:8080
Authorization: Bearer <secret>
Accept-Language: en
X-Paapeos-Version: 0.10.0
X-Paapeos-Role: viewer
```

```json
{
  "module": "apps",
  "title": "Bills",
  "blocks": [
    {
      "type": "hero",
      "eyebrow": "December 2026",
      "headline": "Two bills are due this week",
      "health": "degraded",
      "facts": [
        { "value": "2", "label": "due this week" },
        { "value": "5", "label": "paid this month" }
      ]
    },
    {
      "type": "table",
      "title": "Due",
      "note": "Sorted by due date",
      "columns": [
        { "label": "Bill", "numeric": false },
        { "label": "Due", "numeric": false },
        { "label": "Amount", "numeric": true },
        { "label": "State", "numeric": false },
        { "label": "Last 12 months", "numeric": false }
      ],
      "rows": [
        [
          { "type": "link", "text": "Electricity", "url": "https://finance.example.com/bills/electricity" },
          { "type": "text", "text": "2026-12-18" },
          { "type": "text", "text": "84.20" },
          { "type": "status", "health": "degraded", "label": "Due in 3 days" },
          { "type": "trend", "points": [0.6, 0.55, 0.5, 0.48, 0.5, 0.62, 0.8, 0.9, 0.75, 0.6, 0.58, 0.7], "label": "Between 60 and 95 a month" }
        ],
        [
          { "type": "link", "text": "Internet", "url": "https://finance.example.com/bills/internet" },
          { "type": "text", "text": "2026-12-20" },
          { "type": "text", "text": "45.00" },
          { "type": "status", "health": "up", "label": "Scheduled" },
          { "type": "empty" }
        ]
      ]
    },
    {
      "type": "notice",
      "title": "Overdue",
      "tone": "good",
      "text": "Nothing is overdue.",
      "detail": null,
      "code": null
    }
  ]
}
```

Rules for the screen:

- `module`: in 0.9 the field is a closed list. The app sends the built-in
  module of its section, or `"apps"` for a new section. The core overwrites
  it before serving the screen, so its value is never trusted.
- Only the block types the widget declares are kept.
- `command` cells may only carry the app's own actions (below).
- The limits in [security](#security-what-paapeos-never-allows) apply.

An `overview` widget returns a `Screen` with one block, `cards` or `notice`:

```json
{
  "module": "apps",
  "title": "Bills due soon",
  "blocks": [
    {
      "type": "cards",
      "title": "Bills due soon",
      "style": "alert",
      "cards": [
        {
          "title": "Electricity",
          "eyebrow": "Bill",
          "subtitle": "Due 2026-12-18 · 84.20",
          "lines": [],
          "status": { "health": "degraded", "label": "Due in 3 days" },
          "meters": [],
          "footer": null,
          "url": "https://finance.example.com/bills/electricity",
          "module": null,
          "action": null
        }
      ]
    }
  ]
}
```

### Action buttons in a screen

**Not in 0.9.** 0.9 has one `Command`, `restart_workload`. The draft adds a
second variant, `app_action`:

```json
{
  "type": "command",
  "label": "Mark as paid",
  "command": {
    "action": "app_action",
    "app": "personal-finance",
    "id": "mark_paid",
    "params": { "bill": "electricity-2026-12" }
  }
}
```

The core keeps such a cell only when `app` is the app that served the
screen, `id` is a declared action, every param matches its declaration, and
the reader's role may carry it out. Otherwise the core replaces the cell with
`{"type": "empty"}`.

A client built from 0.9 that reads screens from a 0.10 core must never
receive `app_action`. `#[non_exhaustive]` on
`Command` only affects `match` in Rust code; it does nothing for JSON. The
0.9 command line and TUI read screens through `paapeos-client`, which
deserializes them into the `paapeos-core` types, and those enums have no
`#[serde(other)]` fallback. An unknown `action` is a `serde` error
(`unknown variant`), and the whole screen fails to load, not just the cell.
The 0.9 web front end is not affected only because it draws a `Screen` built
in its own process and never reads this JSON. How 0.10 avoids this is
[open question 6](#open-questions).

### `POST /paapeos/v1/actions/{id}`

The core sends this only after it has checked the role, asked the person to
confirm, and written `requested` to the audit log.

```http
POST /paapeos/v1/actions/mark_paid HTTP/1.1
Host: 10.0.0.40:8080
Authorization: Bearer <secret>
Content-Type: application/json
Accept-Language: en
X-Paapeos-Actor: phone
X-Paapeos-Role: operator
X-Paapeos-Request: 01JF8Q4Z6Y7W3V2T1S0R9P8N7M
```

```json
{
  "request_id": "01JF8Q4Z6Y7W3V2T1S0R9P8N7M",
  "params": { "bill": "electricity-2026-12" }
}
```

The app answers `200` with the outcome, in the reader's language:

```json
{ "outcome": "succeeded", "message": "Electricity marked as paid." }
```

```json
{ "outcome": "failed", "message": "That bill is already paid." }
```

| `outcome` | Audit record | Shown to the person |
|---|---|---|
| `succeeded` | `AuditOutcome::Succeeded` | `message` |
| `failed` | `AuditOutcome::Failed(message)` | `message` |
| no answer, timeout, other status | `AuditOutcome::Failed` with the transport error | A failed notice |

`request_id` is the same on a retry. The app must carry out one request id
at most once.

The audit record the core writes for this call, as the 0.9 `AuditEvent`
serializes it:

```json
{
  "at": "2026-12-15T18:42:07Z",
  "actor": "phone",
  "action": "app.personal-finance.bill.mark_paid",
  "target": "bill electricity-2026-12",
  "outcome": { "result": "succeeded" }
}
```

### `GET /paapeos/v1/events?after={cursor}`

The core asks; the app never calls the core. `after` is empty on the first
call.

```json
{
  "events": [
    {
      "id": "bill_due",
      "key": "electricity-2026-12",
      "at": "2026-12-15T09:00:00Z",
      "text": "Electricity is due on 2026-12-18.",
      "url": "https://finance.example.com/bills/electricity",
      "resolved": false
    }
  ],
  "next": "c-000183"
}
```

| Field | Meaning |
|---|---|
| `id` | A declared event id. Unknown ids are dropped. |
| `key` | What the event is about. A later event with the same `id`, the same `key` and `resolved: true` clears it from "needs attention". |
| `at` | RFC 3339, UTC. |
| `text` | One sentence in the reader's language. |
| `url` | Optional, `http` or `https`. |
| `resolved` | Whether the condition is over. |
| `next` | The cursor for the next call. |

The core asks at most once a minute and keeps at most 100 events per call.

### `GET /paapeos/v1/search?q={query}&limit={n}`

```json
{
  "results": [
    {
      "kind": "bill",
      "title": "Electricity",
      "subtitle": "Due 2026-12-18 · 84.20",
      "url": "https://finance.example.com/bills/electricity"
    },
    {
      "kind": "account",
      "title": "Checking",
      "subtitle": "Balance 1,204.50",
      "screen": "bills"
    }
  ]
}
```

Each result has `kind` (declared in `[search]`), `title`, and either `url`
(`http` or `https`) or `screen` (one of the app's screen ids).

## Installing an app

**Draft.** The configuration format for installed apps is an open question.
One candidate, a new table that does not reuse the 0.9 `[[apps]]` list of
shortcuts:

```toml
[[installed_apps]]
manifest = "/etc/paapeos/apps/personal-finance/paapeos-app.toml"
url = "http://10.0.0.40:8080"
secrets = { app_token = "/run/secrets/finance-app-token" }
granted = ["notify"]
```

Install, update and remove are recorded in the audit log as
`app.install`, `app.update` and `app.remove`.

## Open questions

1. `Screen.module` is a closed enum in 0.9. 0.10 needs either an open string
   or a `section` field next to it.
2. Whether an `http` app may also *provide* a core capability (for example
   `checks`) through a typed route, so its data shows in built-in screens.
3. Push delivery of events, for apps that cannot keep a cursor.
4. How native apps declare actions, events and search: new traits in
   `paapeos-core::ports`, or a single `App` trait.
5. Signing manifests and icons for apps installed from a URL.
6. Unknown variants in screen JSON. A 0.9 client that reads screens through
   `paapeos-client` (the CLI and the TUI) refuses the whole screen when a
   `Block`, `Cell`, `Command`, `CardStyle` or `Tone` tag is unknown, such as
   `"action": "app_action"`. Candidates: the core sends `app_action` cells
   (and any later new variant) only to clients that announce support, for
   example by a request header or a version in the API path, and replaces
   them with `{"type": "empty"}` for the others; or 0.10 adds a fallback
   unit variant with `#[serde(other)]` to each enum, which helps only clients
   built from 0.10 on.

## See also

- [Widgets and apps](../explanation/widgets-and-apps.md): the layers and the
  levels, today and in 0.10.
- [Blocks reference](blocks.md): every type a screen is made of.
- [Build a native widget](../how-to/build-a-native-widget.md): what works
  today.
- [ADR 4](../adr/0004-actions-with-tokens-and-audit.md): actions, tokens and
  audit.
