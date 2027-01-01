# How to build an app served over HTTP

An app served over HTTP is a program of your own, in any language, that
speaks the paapeOS app protocol (`paapeos-app/1`): paapeOS asks it for its
manifest, its screens, its events and its search results, and asks it to
carry out actions it has already checked and audited. This guide builds
one step by step. The contract is the
[app manifest and protocol reference](../reference/app-manifest.md); why it
works this way is [ADR 14](../adr/0014-app-protocol.md). In Rust, the
app SDK does steps 1 to 5 for you: see
[write an app from zero](write-an-app-from-zero.md).

## 1. Serve the manifest

Write the manifest as TOML, then serve the same structure as JSON at
`GET /.well-known/paapeos/manifest`, without asking for a secret. A
complete example is
[`examples/widgets/personal-finance/paapeos-app.toml`](../../examples/widgets/personal-finance/paapeos-app.toml).
Declare only what you serve: every level needs its declaration, and every
declaration its level.

## 2. Check the secret

Every other call carries `Authorization: Bearer <secret>`. The secret is
made by paapeOS when an operator installs your app, and shown to them once;
they give it to your app (an environment variable or a file). Refuse any
call without it with `401`.

## 3. Serve screens as blocks

For each widget, serve `GET /paapeos/v1/screens/{screen}` as
`{"blocks": [...]}` in the language of `Accept-Language`. Blocks are the
core's [screen blocks](../reference/blocks.md): `hero`, `table`, `cards`,
`notice`, `chart` and `form`. paapeOS keeps only the types the widget declares
and drops anything that is neither data nor a button or a form of your own
actions (other commands, links that are not `http` or `https`), so send data,
not markup.

A detail may also carry `"title"`, in place of the widget's title in the
manifest:

```json
{"title": "Add account", "blocks": [
  {"type": "notice", "title": "", "tone": "good",
   "text": "Ready to add the account.", "detail": null, "code": null}
]}
```

paapeOS cleans it as other texts and cuts it to 120 characters; without it, the
manifest's title stands. An older paapeOS ignores the field.

```json
{"blocks": [
  {"type": "notice", "title": "", "tone": "good",
   "text": "Nothing is overdue.", "detail": null, "code": null}
]}
```

To keep something for each person, key it by `caller.person` (the header
`X-Paapeos-Person`), the same on every device of theirs. When it is `None`,
show nothing personal; `caller.actor` is a name for your records, not a
person ([one person's data](../reference/app-manifest.md#one-persons-data)).

A row of a table may end in a button for one of your
[actions](../reference/app-manifest.md#actions):

```json
{"type": "command", "label": "Mark as paid", "command": {
  "action": "call", "id": "app.personal-finance.mark_paid",
  "arguments": {"bill": "power"}}}
```

paapeOS keeps it for whoever may run the action, writes its label and its
question from your manifest, and puts your app's name in front of the table's
title, so say what the button is about in the row's other cells
([the rules](../reference/app-manifest.md#buttons)). In Rust,
`button(&manifest, "mark_paid", [("bill", "power")])` builds it. See what a
person is left with, and why a button or a form is missing, with:

```sh
paapeos app check http://127.0.0.1:8080 --person anyone --role operator --expect-buttons
```

To ask for values, list `form` in the widget's `blocks` and send a form:
`form(&manifest, "add_bill", "A new bill", [("day", "5")])` builds one, with the
day filled in. paapeOS draws a field for each parameter the action declares, so
give each a `label` in the manifest, and brings the form back with what is wrong
when a value is out of its bounds
([the rules](../reference/app-manifest.md#forms)).

### Ask for a date, a number, a file

Say what a parameter is, and paapeOS draws the control of each device for it:

```toml
[[actions.params]]
name = "due"
type = "date"

[[actions.params]]
name = "sum"
type = "amount"
currency = "EUR"

[[actions.params]]
name = "account"
type = "choice"
options = "app"

[[actions.params]]
name = "receipt"
type = "file"
kinds = ["image", "pdf"]
max_megabytes = 5
```

1. **A day, a number, an amount** arrive as text (`"2027-01-31"`, `"12.50"`), checked
   against the declaration. Read them with an exact type, never as floating point.
2. **A choice of the person's own things** (`options = "app"`): send its options in the
   form's field, for the person the screen is for, and check in the action that the
   value is one of theirs.
3. **A photograph or a file** comes first, by itself, at
   `POST /paapeos/v1/files/{action}/{param}`. Keep it for `X-Paapeos-Person`, answer
   `{"file": "<your name for it>"}`, and take it when the action names it. Drop what no
   action claimed within an hour. paapeOS keeps nothing of it: say in your app what you
   keep, and for how long ([the rules](../reference/app-manifest.md#bytes)).
4. **To show a picture**, name it in a card (`"picture": {"id", "alt", "private"}`) and
   serve it at `GET /paapeos/v1/pictures/{id}`, only to the person whose it is.

An app that uses these says `paapeos = ">=0.17.0"` in its manifest.

### A list a person reads at a glance

Send `cards` of style `row`, and say of each what it is, not how it looks:

```json
{ "type": "cards", "title": "Today", "style": "row", "cards": [
  { "title": "Walk", "mark": "active", "value": "3 of 5 km",
    "meters": [{ "label": "How far", "percent": 60 }] },
  { "title": "Read", "mark": "todo" }
] }
```

- `mark` is the state of something a person does: `todo`, `done`, `active` or
  `waiting`. `icon` is what the row is about, one of
  [the names](../reference/blocks.md#the-icons-of-a-row). One of the two is drawn.
- `value` is the number or the word at the end, at most 48 bytes.
- The first of `meters` is how far it is.
- Send a `status` only when something degraded, stopped or has no data. A thing
  in order says nothing.

For days, list `days` in the widget's `blocks` and send
[a board](../reference/blocks.md#days): `done`, `rest` or `none`, never "missed".
For a chart of a person's days, weeks or months, give it an
[`axis`](../reference/blocks.md#chart) with the first day: paapeOS writes the
names under the points. In Rust: `row("Walk").mark(Mark::Active)`, `days(..)` and
`chart_by(Every::Day, "2027-01-17", ..)`. `paapeos app check` says which icon,
value, board or axis would be cut or dropped.

### Places

An app with more than one screen lists them in the manifest, from one to four, and
its icon opens the first:

```toml
[app]
places = ["all", "by_site"]
paapeos = ">=0.16.0"
```

Each is a widget with `placement = "screen"`. A row opens a detail when its card has
a `target` that names another such widget and, in `item`, which thing it is about:

```json
{"title": "Docs", "lines": [], "meters": [],
 "target": {"kind": "app_screen", "app": "bookmarks", "screen": "one", "item": "b1"}}
```

You are then asked `GET /paapeos/v1/screens/one?item=b1`. Answer without `item` as
well: the detail is listed in the app's section. Put `{"type": "main"}` directly
before the form of what the screen is for, and its button stays in reach. paapeOS
draws the bar, the way back and where a detail stands on each device
([the rules](../reference/app-manifest.md#places)); `paapeos app check` says which
target or main button it would drop, and why.

## 4. Carry out actions

For each action, accept `POST /paapeos/v1/actions/{id}` with
`{"request_id", "params"}` and answer
`{"outcome": "succeeded" | "failed", "message": "..."}`. paapeOS has already
checked that the caller may run it (an operator, or somebody of the house when
you declare it [for members](../reference/app-manifest.md#actions-of-the-household)),
that the operator granted your app this action, and every parameter against its
declaration. Carry out one
`request_id` at most once. Two presses of one button are two calls with two
ids: for what must happen once, put a token of your own in the button's
arguments and take it once. The person reads your `message`. `X-Paapeos-Actor`
names the person, for your records.

## 5. Report events

Serve `GET /paapeos/v1/events?after={cursor}` as
`{"events": [{"id", "key", "text", "url", "resolved"}], "next": "<cursor>"}`.
paapeOS asks at most once a minute and keeps `next`; send only what came
after `after`. An event notifies people only if your manifest says
`notify = "opt_in"` and `permissions.notify = true`, the operator granted
`notify`, and the person subscribed to `app:<your id>`.

### Telling one person

Everybody who follows your app reads an event. For what is one person's, add
`"person"`, with the key their call carried in `X-Paapeos-Person`, and the
`screen` it leads to:

```json
{ "id": "due", "key": "lease", "text": "The lease ends on Friday.",
  "person": "4f1c...", "screen": "unread" }
```

They read it when they turned **Notices for me** on for your app, and nobody
else does; you are not told whether they did. Its text stays inside paapeOS: a
message to their telephone says only your app's name and the event's `title`, so
write a title that says what kind of thing it is and nothing of the person. Send
it only when `X-Paapeos-Version` is 0.17.0 or newer, since an older server
publishes it to everybody
([the rules](../reference/app-manifest.md#a-notice-for-one-user)).

## 6. Read back what you were granted

With `permissions.reads` asked and granted, read the core's data with your
secret:

```sh
curl -H "Authorization: Bearer $PAAPEOS_APP_SECRET" \
  https://paapeos.example.org/api/v1/apps/self/capabilities/machines
```

Each piece is a section: `ready`, `not_configured` or `failed`.

## 7. Install it

On the server, allow your app's host and turn apps on:

```toml
[app_platform]
enabled = true
allowed_hosts = ["192.0.2.40:8080"]
```

Then, as an operator, install it from its address, granting only what it
needs:

```sh
paapeos app install --endpoint http://192.0.2.40:8080 \
  --grant-action mark_paid --grant-notify
```

Give the secret it prints to your app, then check a widget:

```sh
paapeos app screen personal-finance bills
```

## 8. Release a new version

Raise `app.version` in the manifest your app serves, then:

```sh
paapeos app update personal-finance
```

An update keeps the grants the new manifest still asks for, and grants
nothing new unless the operator names it (`--grant-...`). It names the actions
left without a grant and the line that grants them; the app's screen lists
them with one button that grants them, and a form or button dropped for want
of a grant says the action waits for the permission of the administrator.

## Troubleshooting

| Refusal | Means |
|---|---|
| `host_not_allowed` | the address's host is not in `[app_platform] allowed_hosts` |
| `unreachable` | the app did not answer in time, answered something other than JSON, more than 256 KiB, or redirected to another host |
| `invalid`, with a `field` | the manifest breaks a rule; the field says where |
| `not_granted` | the operator did not grant this action or capability |
| `conflict` | the version is not newer, or the manifest changed without a new version |
