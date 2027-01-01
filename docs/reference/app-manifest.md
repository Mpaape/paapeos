# App manifest and app protocol

This page is the contract of an app: the manifest (`paapeos-app.toml`,
`manifest_version = 1`) and the paapeOS app protocol (`paapeos-app/1`) that
an app served over HTTP speaks. The decisions behind it are
[ADR 13](../adr/0013-app-manifest.md) (the manifest) and
[ADR 14](../adr/0014-app-protocol.md) (the protocol and its threat model).
To install one, see [install your first app](../tutorials/install-an-app.md);
to write one, [build an app served over HTTP](../how-to/build-an-http-app.md).

The rules on this page are the core's (`paapeos_core::apps::Manifest`), and
a refusal names the field and the rule, such as
`manifest field app.section is not a section of this installation`. The
JSON Schema [`schema/app-manifest.schema.json`](../../schema/app-manifest.schema.json)
describes the same shape for editors; where it says less, the core decides.
Three complete manifests are in [`examples/widgets/`](../../examples/widgets/).

## A manifest at a glance

```toml
manifest_version = 1

[app]
id = "personal-finance"
version = "1.2.0"
name = "Personal finance"
names = { es = "Finanzas personales", pt = "Finanças pessoais" }
section = "finance"
icon = "wallet"
levels = ["shortcut", "health", "screen", "actions", "notifications"]
paapeos = ">=0.10.0, <0.11"

[entry]
kind = "http"
protocol = "paapeos-app/1"

[permissions]
notify = true

[health]
path = "/paapeos/v1/health"

[[widgets]]
id = "bills"
placement = "screen"
title = "Bills"
screen = "bills"
blocks = ["hero", "table", "notice"]

[[actions]]
id = "mark_paid"
label = "Mark as paid"
role = "operator"
confirm = "Mark {bill} as paid?"
audit = { verb = "bill.mark_paid", target = "bill {bill}" }

[[actions.params]]
name = "bill"
type = "string"
max_length = 64

[[events]]
id = "bill_due"
title = "A bill is due in three days"
severity = "warning"
notify = "opt_in"
```

## General rules

- `manifest_version` comes first and is `1`. A core refuses a version it
  does not read.
- Every table is closed: an unknown key is an error.
- A manifest is at most 64 KiB.
- Texts have no control characters, no invisible direction marks
  (bidirectional overrides, embeddings and isolates, zero-width space, byte
  order mark) and are not only blanks.
- Addresses are `http://` or `https://`, with a host, without a user name
  or password, at most 2048 bytes.
- **Slugs** (`app.id`, `app.section`, `app.icon`): a lowercase letter, then
  lowercase letters, digits and `-`, 2 to 32 characters, not ending in `-`.
- **Local ids** (widgets, screens, actions, parameters, choices, events,
  kinds of search result): a lowercase letter, then lowercase letters,
  digits and `_`, at most 32 characters, unique where they are listed.
- **Translations** (`names`, `titles`, `labels`, `summaries`, `confirms`)
  are tables with `es` and `pt` only; English is the key without `s`.

## `[app]`

| Key | Type | Required | Rule |
|---|---|---|---|
| `id` | slug | yes | Unique in an installation. |
| `version` | text | yes | Semantic Versioning 2.0 (`1.2.0`, `2.0.0-rc.1`). |
| `name` | text | yes | 1 to 120 characters. |
| `names` | translations | no | Same rule. |
| `summary` | text | no | 1 to 200 characters. |
| `summaries` | translations | no | Same rule. |
| `section` | slug | yes | A section of the installation (`GET /api/v1/sections`): a built-in one or one in `[[sections]]`. In a built-in section the app's card and section widgets follow the module's own blocks on its page (`/media` for `media`); in a declared one they make the page `/sections/{id}`. |
| `icon` | slug | yes | A name of the front end's [icon set](blocks.md#the-icons-of-a-row), such as `board` for a board of tasks; an unknown name is drawn as a neutral shape. Name what the app is: `code`, the terminal, is also the icon of the place Code. |
| `places` | list of local ids | no | The app's [places](#places): 1 to 4 widgets with `placement = "screen"`, no repeats, in the order of the bar. The first is where the app opens. A paapeOS older than 0.16.0 refuses a manifest with this key: say so in `paapeos`. |
| `levels` | list | yes | Not empty, no repeats; see [levels](#levels). |
| `paapeos` | text | no | The core versions it works with: comparators `>=`, `>`, `<=`, `<`, `=` separated by commas (`>=0.10.0, <0.11`). |
| `homepage` | address | no | |
| `license` | text | no | An SPDX expression, at most 64 characters. |
| `authors` | list of text | no | At most 16, each 1 to 120 characters. |
| `audience` | `member`, `viewer`, `operator` | no | Who sees the app ([ADR 22](../adr/0022-credentials-and-audience.md)): `viewer` when absent. `member` shows it to the household too; `operator` to operators only. Who is not in its audience, or in its section's, finds it in no section, search or screen, and the app is never asked to search for them. |

## `[entry]`: the service it talks to

| `kind` | Other keys | What it is | Levels it may offer |
|---|---|---|---|
| `http` | `protocol = "paapeos-app/1"` | A program that speaks [the protocol](#the-app-protocol-paapeos-app1). Installed from its address; it serves this manifest. | all |
| `link` | `url` | A tile that opens an address. | `shortcut`, `health` |
| `native` | `adapter` | An adapter of this build (`paaped --adapters`). Its data shows in the built-in modules; the manifest places it. The operator may name the `[[services]]` entry it talks to at install. | `shortcut` |

## Levels

| Level | Needs | And back |
|---|---|---|
| `shortcut` | nothing | |
| `health` | `[health]` | `[health]` needs `health` |
| `overview` | a widget with `placement = "overview"` | such a widget needs `overview` |
| `screen` | a widget with `placement = "section"` or `"screen"` | such a widget needs `screen` |
| `actions` | an `[[actions]]` entry | `[[actions]]` needs `actions` |
| `notifications` | an `[[events]]` entry | `[[events]]` needs `notifications` |
| `search` | `[search]` | `[search]` needs `search` |

## `[permissions]`: what the app asks for

| Key | Type | For | Meaning |
|---|---|---|---|
| `provides` | capabilities | `native` | Exactly the capabilities of its adapter. |
| `reads` | capabilities | `http` | Capabilities of the core it asks to read back, at most 16. |
| `notify` | boolean | `http` | Whether its events may become notifications. |

A capability is one of `machines`, `alerts`, `checks`, `cluster`,
`volumes`, `models`, `vault`, `code`, `media`, `downloads`, `wanted`,
`requests`. Asking is not having: the operator **grants** at install
(`grants.reads`, `grants.actions`, `grants.notify`), nothing by default and
never more than asked, and an update keeps only what the new manifest still
asks for.

## `[health]`

| Key | Default | Rule |
|---|---|---|
| `path` | the address itself | Starts with `/`; no `..`, `//`, `?`, `#`, `\` or spaces; at most 200 bytes. |
| `expect_status` | any `2xx` | Each from 100 to 599, at most 16, no repeats. |
| `interval_seconds` | 60 | 15 to 3600. |
| `timeout_seconds` | 5 | 1 to 30. |

The host of the checked address must be in `[app_platform] allowed_hosts`.
A change of health is an event (`health_changed`, subject `app:<id>`).

## `[[widgets]]`

At most 16.

| Key | Required | Rule |
|---|---|---|
| `id` | yes | Local id. |
| `placement` | yes | `overview` (one block, `cards` or `notice`), `section` (after the section's own blocks) or `screen` (a [screen of its own](#places)). |
| `title`, `titles` | yes, no | 1 to 120 characters. |
| `blocks` | yes | The block types it may send: `hero`, `table`, `cards`, `notice`, `chart` ([cleaned and limited](blocks.md#chart) as the core's own) and, for `section` and `screen`, [`form`](#forms), [`days`](blocks.md#days), [`countdown`](blocks.md#countdown) and [`reading`](blocks.md#reading). Not empty, no repeats. Any other block is dropped. A paapeOS older than 0.15.1 refuses a manifest that lists `form`, one older than 0.17.0 a manifest that lists `days`, and one older than 0.31.0 a manifest that lists `countdown` or `reading`: say so in `app.paapeos`. |
| `screen` | yes | The local id the app serves at `GET /paapeos/v1/screens/{screen}`. |
| `refresh_seconds` | no | 10 to 86 400; 30 by default. How long the core reuses the answer, for the person it was given to: another person, or the same one with another role, makes the core ask again. |

## `[[actions]]`

At most 32.

| Key | Required | Rule |
|---|---|---|
| `id` | yes | Local id; the app serves it at `POST /paapeos/v1/actions/{id}`. |
| `label`, `labels` | yes, no | 1 to 60 characters. |
| `role` | yes | `operator`, or `member` for [an action of the household](#actions-of-the-household). |
| `confirm`, `confirms` | see the rule, no | The question a person answers first: 1 to 200 characters; `{param}` placeholders name declared parameters. An action that names its `undo` may leave it out; one with `danger = true` may not. |
| `undo` | no | The id of another action of this manifest, the one that takes this one back. For an action with `role = "member"`, that one is for members too. |
| `personal` | no | `true` when it is about the caller's own data; only with `role = "member"`. `false` by default. |
| `audit.verb` | yes | Dotted lowercase words (`bill.mark_paid`), at most 64 bytes. Recorded as `app.<app id>.<verb>`. |
| `audit.target` | no | What it acts on, with `{param}` placeholders; 1 to 200 characters. |
| `danger` | no | Drawn as a destructive button, and always asked first. |
| `audience` | no | `member`, `viewer` or `operator`. When absent it follows the role: `operator` for one, `member` for the other, which may say nothing narrower. It only narrows who the role is for; a rule of [`[access]`](configuration.md#access) that names the app for somebody replaces both audiences. |
| `params` | no | At most 8. |

`[[actions.params]]`:

| Key | Required | Rule |
|---|---|---|
| `name` | yes | Local id; not `command`, `csrf` or `dry_run`, which the forms of paapeOS use for themselves. |
| `type` | yes | `string`, `integer`, `boolean`, `choice`, `many`, `date`, `decimal`, `amount`, `photo` or `file` ([what each sends](#what-a-person-gives)). |
| `label`, `labels` | no | 1 to 60 characters. |
| `required` | no | `true` by default. |
| `max_length` | `string` only | 1 to 1024; 256 by default. |
| `minimum`, `maximum` | `integer` only | `minimum` ≤ `maximum`. |
| `choices` | `choice` and `many` only, required without `options` | 1 to 32 local ids, no repeats. |
| `options` | `choice` only | `"app"`, in place of `choices`: the app offers the values in its form. |
| `from`, `to` | `date`, `decimal` and `amount` only | The first and the last value, as text: a day or a number by the type; `from` ≤ `to`. |
| `places` | `decimal` and `amount` only | The most digits after the decimal mark, 0 to 6; 2 by default. |
| `step` | `decimal` only | The distance between two values, as text, above zero and within `places`; counted from `from`, or from zero. |
| `unit` | `decimal` only | What it is counted in, 1 to 16 characters, shown beside it. |
| `currency` | `amount` only, required | Three capital letters, such as `EUR`. |
| `kinds` | `file` only, required | 1 to 3 of `image`, `pdf` and `text`, no repeats. |
| `max_megabytes` | `photo` and `file` only | 1 to 16; 8 by default. |
| `audited` | no | `true` by default; `false` keeps the value out of the audit log. Of a `photo` or a `file` nothing is ever written there. |
| `when` | no | `{ param = "repeat", is = ["weekly"] }`: the parameter is asked for only while another one has one of some values. `param` names a `choice` with `choices` (not `options = "app"`) that the same action declares before this one and that has no `when` itself; `is` is 1 or more of its choices, no repeats. |

A parameter with `when` is asked for only while its condition holds. While it does
not, its field is not shown, paapeOS drops its value whatever was sent, the app does
not receive it, and `required` does not apply:

```toml
[[actions.params]]
name = "repeat"
type = "choice"
choices = ["never", "weekly"]

[[actions.params]]
name = "days"
type = "many"
choices = ["mon", "wed", "fri"]
when = { param = "repeat", is = ["weekly"] }
```

A manifest with `when` or with the type `many` is refused by a paapeOS older than
0.28.0, so the app says `paapeos = ">=0.28.0"`. The server announces them as
`app_field_when` and `app_field_many` in
[`GET /api/v1/version`](compatibility.md#version-and-features).

An action has at most one `photo` or `file`, and none with `danger = true`. A
`{param}` of `confirm`, `confirms` or `audit.target` may not name one, nor a `choice`
with `options = "app"`: its value is an id and not words. A manifest with any type or
key added after 0.16.0 (`date`, `decimal`, `amount`, `photo`, `file` and their keys) is
refused by an older paapeOS, so the app says `paapeos = ">=0.17.0"`. The server
announces them as `app_fields` in
[`GET /api/v1/version`](compatibility.md#version-and-features).

#### What a person gives

The value in `params` is text for every type below, and a JSON number is refused: a
number of JSON is not exact.

| `type` | Value | Rule |
|---|---|---|
| `date` | `"2027-01-31"` | A day that exists. No hour and no zone: whose day it is, the app decides. |
| `decimal` | `"70.2"` | At most 12 digits before the dot and `places` after it, compared exactly. `places` is a limit, not a format: `"12"` is good. |
| `amount` | `"1234.50"` | A decimal of `currency`. |
| `choice` with `options = "app"` | `"savings"` | 1 to 64 of `A-Z a-z 0-9 _ . -`. paapeOS checks that form; the app, which knows whose things they are, refuses one that is not the person's. |
| `many` | `"mon,wed,fri"` | One text: the ids of the chosen `choices`, in the declared order, with a comma between them and no space. Each is a declared choice, none twice; paapeOS puts them in order. With none chosen the parameter is absent, which `required = true` refuses. `ActionRequest::text` of the kit reads it. |
| `photo`, `file` | `"scan-12"` | The name the app gave what it was sent: 1 to 128 of the same characters ([bytes](#bytes)). |

A person may write a comma or a dot as the decimal mark; the app always gets a dot. A
second mark, or a mark of thousands, is refused with a sentence, and nothing is
guessed.

### Actions of the household

An action with `role = "member"` is for the people of the house, not only for
its operators. The role is a request: like any action, it runs only once an
operator granted it at install.

```toml
[[actions]]
id = "tick"
label = "Done"
role = "member"
undo = "untick"
personal = true
audit = { verb = "quest.tick" }
```

**Who runs it.** First, the app is enabled and was granted the action. Then a
rule of [`[access]`](configuration.md#access) that names the app for the
caller decides alone: `operate` allows it, anything less refuses it.
Otherwise an operator runs any action, and somebody else runs one for members
when the app's `audience`, its section's and the action's admit them. `app.audience`
is `viewer` when absent, so an app for the household says `member` there too.
A program runs one only for a person who let it open their apps: its own role,
`member` or `viewer`, is not enough.

**What is asked first.** paapeOS decides, not the app. An action runs at one tap
only when it is for members, `personal`, not `danger`, and its `undo` was
granted as well. Any other is asked: with its `confirm`, or, when it has none,
with a question made from its `label`.

**What is kept of a personal one.** The audit log says who used the app, when
and how it ended, as `app.<app id>.personal`; not the action, its parameters
(whatever `audited` says), the reason given nor the app's own words when it
fails, which go only to the caller. A refused attempt is recorded the same way.
Only an operator and whoever ran it read that entry, and no event is published.
Each person may run 60 a minute in each app, apart from the 10 a minute of
every other action.

## `[[events]]`

At most 32.

| Key | Required | Rule |
|---|---|---|
| `id` | yes | Local id. |
| `title`, `titles` | yes, no | 1 to 120 characters. |
| `severity` | yes | `info`, `warning` or `critical`. |
| `notify` | no | `off` (the default: recorded only) or `opt_in` (a person may subscribe, and [one person may be told](#a-notice-for-one-user)), which needs `permissions.notify = true`. |
| `attention` | no | Whether an unresolved event is a request that waits for the person: it appears in the panel of app requests on the overview, in the shell and in `paapeos requests`, until an event with the same `id` and `key` (and `person`, when it was for one) is sent with `resolved = true`. A program's credential reads none. |

## `[search]`

| Key | Required | Rule |
|---|---|---|
| `kinds` | yes | 1 to 8 local ids. |
| `min_query` | no | 1 to 16; 2 by default. |
| `max_results` | no | 1 to 50; 10 by default. |

## Versions

- `manifest_version` is the format. Within version 1 a release may add
  optional keys; it never adds a required key, changes a default or removes
  a key.
- `app.version` is the app's. An update replaces the installed manifest only
  with a **newer** version; the same version may only change the grants; a
  manifest that changed without a new version is refused.
- An update keeps the grant of an action only while everything about it is the
  same: its role, label, question, parameters, audit name, `danger`, `undo`,
  `personal`, its audience and the app's. Otherwise an operator grants it
  again; the audit entry of the update names the actions left ungranted.
- Every manifest an app was installed or updated with is kept, with its
  revision and time (`GET /api/v1/apps/installed/{id}`).

An app installed from [an index](../how-to/install-apps-from-an-index.md) has
an `origin` in its record, which is not part of the manifest: the `index`'s
id, the `address` it was read from and the `digest` of
[the entry's files](update-index.md#a-newer-index). Only that index, at that
address, offers it newer versions. An app installed by hand has none, and no
index updates it.

## The app protocol (`paapeos-app/1`)

What an `http` app serves, relative to the address the operator installed it
at. The core asks; the app answers. Every answer with a body is
`application/json`, at most 256 KiB, but for [a picture](#bytes); redirects are followed only on the same
scheme, host and port.

### Requests from the core

| Header | Value |
|---|---|
| `Authorization` | `Bearer <secret>`: the app's secret, made by the core at install and shown once to the operator. Not sent for the manifest. The app refuses any other call without it (`401`). |
| `Accept-Language` | `en`, `es` or `pt`. |
| `X-Paapeos-Version` | The core's version. |
| `X-Paapeos-Request` | A unique id of the call. |
| `X-Paapeos-Actor`, `X-Paapeos-Role` | For a call made for a caller who signed in: the name they sign in with (`ana`, or `ana/phone` for a program of hers) and their role, for the app's records only. The core already decided what is allowed. |
| `X-Paapeos-Person` | For a screen, an action or a search asked by a person: an opaque key of them, 32 hexadecimal digits. See [one person's data](#one-persons-data). |

### One person's data

Key what belongs to a person by `X-Paapeos-Person`, never by
`X-Paapeos-Actor`, which names a browser and a telephone of one person
differently.

- The key is the same on every device of theirs, and in every call made for
  them: screens, actions and searches.
- It is this app's alone: another app knows the same person by another key,
  and no app can guess the key of somebody who never opened it.
- Removed from the house and added again, even under the same name, they
  have another key: what was kept under the old one is not theirs.
- Without the header, show nothing personal. It is absent for a program that
  was not granted its person's apps
  ([ADR 52](../adr/0052-what-a-program-of-ones-own-reads.md)), when nobody is
  signed in, and on calls made for no one, such as events.
- It is no name: do not show it, and do not write it in an event.

A screen is kept for `refresh_seconds` for whoever it was asked for: the
devices of one person share it, and nobody else does.

### Routes

| Method and path | Level | Answer |
|---|---|---|
| `GET /.well-known/paapeos/manifest` | always | The manifest as JSON: the same keys as the TOML file. |
| `GET <health.path>` | `health` | A status in `expect_status`; the body is not read. |
| `GET /paapeos/v1/screens/{screen}[?item={item}]` | `overview`, `screen` | `{"title"?, "blocks": [...]}`: [screen blocks](blocks.md). `title` is optional: the title of this screen, in place of the widget's manifest title, cleaned and cut to 120 characters; without it the manifest's title stands, and an older paapeOS ignores it. `item` is [which thing of a list](#places) it is about; answer without one too. Anything else in the object (`module`) is ignored. |
| `POST /paapeos/v1/actions/{id}` | `actions` | Body `{"request_id", "params"}`; answer `{"outcome": "succeeded" \| "failed", "message", "param"?}`; `param` is [the parameter a failure is about](#forms). Carry out one `request_id` at most once; [two presses have two](#buttons). |
| `POST /paapeos/v1/files/{action}/{param}` | `actions` | A file a person sends for a `photo` or a `file`, [before the action](#bytes); the bytes are the body. Answer `{"file": "<your name for it>"}`. |
| `GET /paapeos/v1/pictures/{id}` | `overview`, `screen` | The bytes of [a picture a card names](#bytes). |
| `GET /paapeos/v1/events?after={cursor}` | `notifications` | `{"events": [{"id", "key", "text", "at"?, "url"?, "resolved"?, "person"?, "screen"?, "item"?}], "next": "<cursor>"}`. `at` is when it began, in RFC 3339; absent, when the server read it. Honour `after`: what was sent before it is not sent again. `next` is printable text of at most 512 bytes and, with events, differs from `after`: a page of events without such a cursor is not published. |
| `GET /paapeos/v1/search?q={query}&limit={n}` | `search` | `{"results": [{"kind", "title", "subtitle"?, "url"?, "screen"?, "item"?}]}`. One whose `screen` is a [screen of the app's own](#places) opens it, about `item`. |

### What the core does with an answer

Everything is untrusted data:

- **Screens.** An optional `title` is cleaned as other texts and cut to 120
  characters; without one the widget's manifest title stands. Each block is
  read on its own; one that cannot be read becomes a notice. Only the widget's
  declared block types are kept, at most
  32 blocks, 200 rows and 16 columns per table (cells cut or padded to the
  columns), 64 cards per block, 16 facts, lines, meters or tags, 64 trend
  points, 4 series of 360 points per chart (and 32 bytes of its unit), 92 days
  of one series or 7 of eight per board of days, 60 sentences of 60 pieces per
  reading block (200 bytes of a piece's text or reading, 500 of a sense),
  48 bytes of a row's `value`,
  2 KiB per text, control characters removed. A row's `icon` is kept when it
  has the form of a name, its `mark` when it is one of the four. The labels of
  a chart's `axis` are the core's, whatever the app sent. A link, a card's
  address or a card's action is kept only when `http` or `https`. Of the
  commands only [the app's own buttons](#buttons) are kept, and of the forms
  only [the ones for its own actions](#forms), written again. An internal
  target (an `open` cell, a card's `target`, a reading piece's `target`) is
  kept when it is
  [a screen of the app's own](#places); any other becomes text. Logs, module
  links and a `places` block are dropped. Of a card's `picture` the `id`, `alt`
  and `private` are read, at most 12 a screen; `path` and `image` are the
  core's. An overview widget keeps one block.
- **Actions.** The core checks the grant, who asks and every parameter
  against its declaration (no unknown name, every required one, its type and
  bounds), writes `requested` to the audit log, calls the app, and writes the
  outcome: `succeeded`, or `failed` with the app's message (cut to 500
  characters), or with why the app could not be asked or understood. Of a
  [personal action](#actions-of-the-household) it writes less.
- **Events.** Read at most once a minute, at most 100 a call; an undeclared
  id is dropped; the severity is the declaration's; texts cut to 500
  characters, keys to 128; an address only when `http` or `https`. The
  cursor is kept before the events are published. One with a `person` is
  published to nobody: see [below](#a-notice-for-one-user).
- **Search.** Only declared kinds, at most `max_results`; an address only
  when `http` or `https`; a screen only when the app declares it.

### Bytes

A photograph or a file goes to the app before the form that needs it, and a picture
comes back when somebody looks at it
([ADR 87](../adr/0087-the-screen-language-of-an-app.md)). They pass through paapeOS:

| | Rule |
|---|---|
| Who may | A person who is signed in and whom the action admits, as for its [button](#buttons). Never nobody, and never a program that its person did not let open their apps. |
| Kind | Told by the first 512 bytes, never by the name or the type a device claims. `image` is JPEG, PNG or WebP; `pdf` is PDF; `text` is none of those, no other known kind, no archive, no program, no page of markup, and holds no NUL byte. Anything else is refused before a byte reaches the app. A `photo` takes `image`. |
| Size | `max_megabytes`, checked before and while it is read: past it the call is cut. |
| Memory | Pieces of at most 256 KiB. One file at a time for a person, 4 for the server, 30 an hour for a person and an app. |
| Kept by paapeOS | **Nothing**: no byte, no name, no sum and no handle, in a store, a log or a cache. The bytes go as the device made them, with what a camera wrote in them. The file's name is not sent. |
| Audit | `app.<app id>.file`: who, the action, the kind, the size and how it ended. For a [personal action](#actions-of-the-household) only what is kept of one. |

**A file in.** `POST /paapeos/v1/files/{action}/{param}` has the bytes as its body, the
`Content-Type` the core found (`image/jpeg`, `image/png`, `image/webp`,
`application/pdf` or `text/plain`), the `Content-Length` when the device gave it, and
the headers of every call, the person's key among them. Answer
`{"file": "<handle>"}` within two minutes. The form is then sent with the handle as the
value of that parameter. What the app must do:

- keep the file for `X-Paapeos-Person`, and refuse in the action a handle that is not
  theirs: paapeOS checks its form and nothing else;
- drop what no action claimed within an hour, and a file whose body ended early;
- say in its own page what it keeps, for how long, and that a photograph may hold the
  place and the hour a camera wrote in it.

**A picture out.** A card names one by an id of the app's:

```json
{"title": "Dune", "lines": [], "meters": [],
 "picture": {"id": "cover-7", "alt": "The cover", "private": false}}
```

`id` is 1 to 64 of `A-Z a-z 0-9 _ . -`, and `alt`, at most 120 bytes, says what it
shows. paapeOS asks `GET /paapeos/v1/pictures/{id}` with the key of the person who
looks, each time, and serves at most 2 MiB of JPEG, PNG or WebP. Answer `404` for one
that is not theirs. With `private` it is drawn covered until the person asks for it, and
nothing of it is asked before.

In Rust, `App::file` and `App::picture` answer the two routes, and
`picture("cover-7", "The cover")` names one, `.private()` covered. `paapeos app check`
asks for every picture a screen names.

### Places

A widget with `placement = "screen"` is a screen of the app's own
([ADR 87](../adr/0087-the-screen-language-of-an-app.md)): a page, a window of the
shell or a place of the terminal, under the app's name. The ones listed in
`app.places` are its **places**: the bar of the app, whose first one its icon
opens. Any other is a **detail**, which a row opens. Whoever may see the app may
open them all.

```toml
[app]
places = ["all", "by_site"]

[[widgets]]
id = "all"
placement = "screen"
title = "All"
screen = "all"
blocks = ["cards", "form"]
```

A place is named by a [target](blocks.md#target), in a card's `target`, an `open`
cell, a [`reading`](blocks.md#reading) piece's `target`, or the `then` of a
button or a form, which is where to go once it is done:

```json
{"kind": "app_screen", "app": "bookmarks", "screen": "one", "item": "b1"}
```

`item` says which thing of a list is meant, in the app's own words for it: 1 to 64
of `A-Z a-z 0-9 _ . -`. The app is asked with `?item=`, and each answer is kept per
person, screen, item and language. An app names its own screens and nothing else:
a target of another app, of paapeOS or of a widget placed elsewhere becomes text,
and an `item` that is not well formed is left out.

**The main button** is the form directly after a `{"type": "main"}` block, at most
one a screen, kept wherever `form` is. It is a [form](#forms) of the app or, only
here, one without fields that opens a screen of the app and says its title:

```json
[{"type": "main"},
 {"type": "form", "title": "", "note": null, "fields": [], "submit": "", "error": null,
  "command": {"action": "open", "target": {"kind": "app_screen", "app": "bookmarks", "screen": "one"}}}]
```

paapeOS draws the frame: the app's name with the way back, the bar when there are
two places or more, and where a detail stands on each device. A place's name in the
bar is its widget's title, cut at 16 characters. Inside the frame a table and a form
keep the title the app gave them, without the app's name before it.

In the app's section, its card opens the first place, and a screen that is not in
`app.places` is a row after the cards of the apps.

### A notice for one user

An event may be for one person
([ADR 87](../adr/0087-the-screen-language-of-an-app.md)):

```json
{ "id": "due", "key": "lease", "text": "The lease ends on Friday.",
  "person": "4f1c...", "screen": "unread", "item": "lease" }
```

| Member | Meaning |
|---|---|
| `person` | The key the app was given for them in `X-Paapeos-Person`. An event that has the member at all, also as `null`, is for one person and is never published: leave it out of an event for everybody. |
| `screen` | The id of a widget with `placement = "screen"`, where the notice leads. Any other is dropped. |
| `item` | Which thing of that screen: 1 to 64 of `A-Z a-z 0-9 _ . -`; dropped otherwise. |

- **It reaches them only after their own yes.** The event is declared with
  `notify = "opt_in"` and the operator granted `notify`: that lets the app
  speak. Whether anybody is told is each person's to say, under **Notices for
  me** on their notifications screen, off until then.
- **Nobody else reads it**, an operator included. It is in that person's
  notifications and nowhere else: not in the event log, its stream, the audit
  log or the server's own log. A message that leaves the server by a route of
  [`[comms]`](configuration.md#comms) says the app's name, the event's declared
  title and "Open paapeOS to read it."; the outbox shows operators that one was
  sent, with those words.
- **The app is not told what became of it.** A key it guessed, a person who
  left, one who may no longer open the app and one who did not say yes get the
  same answer: none.
- `resolved` marks the notice with the same `id` and `key` as read, and tells
  nothing. Sent again with the same `key`, it takes the place of the one before.
- At most 20 a day (UTC) for one person and one app. The rest are dropped, and
  the operators are told once that day that the app sent too many, without its
  words or the person's name.
- **A paapeOS older than 0.17.0 would publish it to every subscriber.** Send one
  only to a server whose `X-Paapeos-Version` is 0.17.0 or newer. The router of
  the kit leaves them out for an older one, and moves the cursor past them.

### Buttons

A cell of a table may be a button for one of the app's own actions: a
[`command` cell](blocks.md#cell) with a `call`. A card may carry the same
button in its `command` and `more`, drawn as every other `CardCommand`
([ADR 65](../adr/0065-what-an-apps-screen-may-hold.md)).

```json
{"type": "command", "label": "Remove", "command": {
  "action": "call", "id": "app.bookmarks.remove",
  "arguments": {"title": "Docs"}}}
```

```json
{"title": "Docs", "lines": [], "meters": [], "mark": "todo",
 "command": {"label": "Remove", "command": {
   "action": "call", "id": "app.bookmarks.remove", "arguments": {"title": "Docs"}}}}
```

It is kept when all of this holds; what is refused becomes an empty cell, or
is dropped from the card and the card stays:

- `id` is `app.<this app's id>.<an action of its manifest>`;
- the person the screen is built for
  [may run the action](#actions-of-the-household), and an operator granted it.
  When nobody is signed in there is no button;
- every argument is a declared parameter, of its type and within its bounds,
  without characters that cannot be seen, and no required one is missing. A
  `many` is one text, as `"mon,fri"`; an argument whose `when` does not hold with
  the other arguments is dropped;
- it is one of the first 64 kept on the screen, counting table cells and
  cards' `command` and `more` together.

What a person reads is the core's, whatever the app sent as `label` or `confirm`:

- the label is the action's declared `label`. What the button is about belongs
  in the row's other cells, or in the card's title;
- the question starts with the app's name: "Bookmarks: Remove Docs?". It is
  the declared `confirm`, with its placeholders filled, or one made from the
  label. An action that [runs at one tap](#actions-of-the-household) has none;
- the title of its table or card list starts with the app's name, "Bookmarks:
  Addresses", except on [a screen of the app's own](#places), which says whose
  it is.

On a card of style `row` whose `mark` is `todo` or `done`, its `command` is
the round mark itself, with the command's label as its accessible name and at
least 44 pixels to touch. A command that asks first still asks.

After a press the person reads the `message` of the answer (500 characters)
and the screen is asked for again, or the screen of the app that `then` names is
opened. The classic pages say only whether it was
done, and show the screen again.

Every press is a call of its own with its own `request_id`: somebody who
presses twice sends two ids, so a new `request_id` is not proof that the person
asked for a second one. What must happen once needs a token of the app's own
among the arguments, which the app takes only once.

`paapeos app check --person KEY --role member` says which buttons and forms
that person would be left with, and why each other one is dropped
([the command](cli.md)).

### Forms

A widget that lists `form` in its `blocks` may ask a person for the parameters
of one of the app's own actions: a [`form` block](blocks.md#form) whose command
is a `call` ([ADR 65](../adr/0065-what-an-apps-screen-may-hold.md#forms)).

```json
{"type": "form", "title": "Add a bookmark", "note": null, "error": null,
 "submit": "", "command": {"action": "call", "id": "app.bookmarks.add", "arguments": {}},
 "fields": [{"name": "url", "label": "", "kind": {"type": "text"}, "required": true,
             "value": "https://", "hint": "The whole address", "error": null, "group": null}]}
```

It is kept when its action may be a [button](#buttons) for that person, except
that required arguments may be missing, and the action is not declared with
`danger = true`. At most 4 are kept on a screen.

paapeOS writes the fields: one for each declared parameter the command does not
fix in `arguments`, in the declared order, with the declared `label` (or the
`name` when there is none), kind, bounds and `required`. A `string` is a line
of text; an `integer` a number, or text when it may be negative; a `boolean`
yes or no; a `choice` its `choices`; a `many` its `choices`, any of them at once; a
`date`, a `decimal`, an `amount`, a `photo`
and a `file` the control of a device for each
([how they are drawn](blocks.md#fieldkind)). A parameter with `when` has a field that
says so ([`when`](blocks.md#field)): a front end shows it only while the other field
has one of the values, and does not send it otherwise. When the command fixes the
parameter it depends on, the field is always there or never. paapeOS writes `when`
from the manifest and reads none from the app; `form()` of the kit writes the same.
Of the app's field with the parameter's
name it takes:

| Key | What is kept |
|---|---|
| `value` | What the field is filled with: of a `string`, its first `max_length` characters; otherwise only a value the parameter takes; of a `photo` or a `file`, nothing. A `decimal` with `from`, `to`, `step` and a value may be set on a ruler that starts there: send the last one. |
| `hint` | At most 200 bytes. |
| the labels in `kind.options` | For a `choice` and a `many`, the words shown for each declared choice, at most 60 bytes. One without words shows its id; one that is not declared is dropped. |
| `kind.options` | For a `choice` with `options = "app"`, the choices themselves: at most 32, each value of the form of an id and no two alike, the words at most 60 bytes. A form without any, for a parameter that is required, is dropped. |

There is no hidden field: what the person must not change goes in the command's
`arguments`. The button says the action's `label`, the title starts with the
app's name (except on [a screen of the app's own](#places)), and the [question](#buttons) is asked when the button is pressed. A
`confirm` that names a parameter the person writes is replaced by a question made
from the label.

The fields are sent as `p.<parameter>`, which is only for who sends a
[command](blocks.md#command) without a front end; the app receives `params` by
their own names. A form that is refused is drawn again where it was sent from, with
its title, its hints, its words for the choices and what was written:

- **a value that its declaration does not take** has the reason beside its field,
  and the action is not sent to the app;
- **when the app answers `failed`**, its `message` stands above the button, or
  under the field of the parameter that the answer names in `param`, which gets
  the focus. `param` is optional: one that is not a string, that the action does
  not declare or that the form does not ask for is ignored, and the message
  stands above the button;
- **when the app could not be asked or understood**, a notice says that the action
  failed, and no form is drawn: the action may have been carried out.

`ActionAnswer::failed_at("url", "...")` of the kit writes `param`. paapeOS 0.15.0 and
older ignore it and show the message in a notice.
`paapeos app check` does not run an action, so it cannot see a wrong `param`.

### Reading back

With `reads` granted, the app reads a capability's data at
`GET /api/v1/apps/self/capabilities/{capability}` on the core, with
`Authorization: Bearer <secret>`. The answer is the capability's part of
its module, each piece a [section](api.md#sections) (`ready`,
`not_configured` or `failed`). The secret reaches no other route.
