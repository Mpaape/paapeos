# Build a client app (Android, desktop, Windows, Linux)

How to build a paapeOS front end for a phone or a computer: what the
server gives it, in which order to call it, and what the app must never
decide by itself. [Português](build-a-client-app.pt-BR.md).

A runnable starting point is `crates/paapeos-client/examples/shell.rs`: it
signs in by device approval, reads the navigation, draws a screen as text,
opens the places it leads to and runs its buttons and forms. Every step
below is in it.

```sh
cargo run -p paapeos-client --example shell -- http://192.0.2.10:8080 pool
```

## The contract in one paragraph

The app draws; the server decides. Every screen comes from the server as
generic blocks, already translated and already filtered for the person
signed in (a viewer gets no buttons). The app draws them, and sends back
what they carry: a **place** to open (`POST /api/v1/ui/open`) or a
**command** to run (`POST /api/v1/commands`). Who may do what, what is
shown, and every text are the server's. So a new module, service or app
on the server appears in your app with no update of the app.
See [UI in blocks](../explanation/ui-blocks.md) and the
[blocks reference](../reference/blocks.md).

## 1. Choose the stack

paapeOS is Rust (`AGENTS.md`), and its front ends are too. Build on two
crates of this repository:

- `paapeos-core`: every type the server sends (`Screen`, `Block`, `Cell`,
  `Command`, `Target`, sections, events, notifications), with their JSON.
- `paapeos-client`: a typed client of the whole API, over `reqwest` and
  rustls (no OpenSSL). CI builds it for Linux, macOS, Windows and Android
  (`aarch64-linux-android`, `x86_64-linux-android`).

For the interface, pick a Rust toolkit that targets both phones and
computers, and record the choice in an ADR. Slint, Dioxus and egui
(`eframe`) all build one code base for Android, Windows, macOS and Linux.
Whichever you choose, keep the rules below in the app's core, not in its
widgets: they are what makes the app thin.

On Android you need the NDK (rustls's crypto, `ring`, compiles C); the
usual route is `cargo ndk -t arm64-v8a -t x86_64 build`, or the toolkit's
own Android tooling. The CI job `client for Android` in
`.github/workflows/ci.yml` shows the environment it needs.

## 2. Connect

```rust,no_run
use paapeos_client::{Client, ClientConfig};
use paapeos_core::presentation::i18n::Lang;

# async fn run() -> Result<(), paapeos_client::ClientError> {
let config = ClientConfig::new("https://paapeos.example.org")?
    .with_lang(Lang::Pt); // the person's language: en, es or pt
let client = Client::new(config)?;
let version = client.version().await?; // needs no sign-in
# let _ = version;
# Ok(())
# }
```

A server with a private certificate authority: add it with
`ClientConfig::extra_ca_pem`. Check `version` once at start; an app newer
than the server keeps working, as the next sections say.

## 3. Sign in without typing a token

Use the device grant ([sign in on a new device](sign-in-on-a-new-device.md)):

1. `client.device_code("Ana's phone")` gives a short `user_code` and a
   `verification_uri_complete`. Show both, and the link as a QR code.
   `verification()` is the verification code, `47` or `482 913`: show it
   large, since whoever approves chooses or types it
   ([ADR 86](../adr/0086-signing-in-without-a-token.md)). A server older than
   it sends none. When a person types their name in your program,
   `client.device_code_for("Ana's phone", "Ana")` asks for them.
2. The person approves it from a device already signed in.
3. Poll `client.device_token(&device_code)` every `interval` seconds (five
   more after `slow_down`) until `DevicePoll::Approved(credential)`. A
   refusal whose `mismatch` is true was no refusal: another code was given.
4. Keep `credential.access_token` in the system's key store (Android
   Keystore; the keyring of Windows, macOS or Linux), never in a plain file
   or a log, and build a new client `with_token`.

`client.whoami()` says who is signed in and with which role. Signing out
revokes the session on the server (`DELETE /api/v1/sessions/{id}`, with
`credential.session`) before forgetting the token.

### Use an invitation on the first device

A program with the operator's own configured bearer token calls
`POST /api/v1/device/invite` with JSON `{"name":"Pocket","role":"viewer"}`.
The response contains `url`, `id` (which names the invitation in the
audit log; not secret) and `expires_in` in seconds. Display the URL
privately. Never log it or record it in analytics.

For a browser, open the URL directly: the page `/device/enrol` reads the
ticket from the fragment and posts it when the person presses the
button. For a native client, verify that the HTTPS origin and base path
match the intended server. Take the ticket from the fragment, after
`/device/enrol#`, **without opening the URL**.
Send `POST /api/v1/device/enrol` with JSON `{"ticket":"…"}` to that same
server without a bearer. Store the returned `access_token` in the system
credential store, as with `POST /api/v1/device/token`. The Rust client
provides `invite_device` and `enrol_device`. Either exchange spends the
ticket. On HTTP 410 ask for a new invitation.

### Approve a waiting device

A trusted program holding a personal API token may first see what waits
with a code, as the approval page shows it: `POST /api/v1/device/lookup`
with `{"code":"BCDF-GHJK"}` answers `user_code`, `kind`, `device`,
`from`, `requested_at` and `expires_at` (404 when nothing waits), and
spends nothing. Show it to the person and ask before approving. It then
sends `POST /api/v1/device/approve` with that bearer token and a JSON body
such as `{"code":"BCDF-GHJK","role":"viewer","remember":true}`.
Only `code` is required. The role defaults to viewer, capped at the
holder's own role. Set `remember` for a browser or `name` for a program.
A cookie or delegated bearer cannot grant operator access. On
`{"approved":true}` the waiting client collects its credential as usual.
List devices with `GET /api/v1/sessions` and revoke one with
`DELETE /api/v1/sessions/{id}`.

## 4. Draw the navigation

`client.sections()` lists every section in order: its `names` in the three
languages, an `icon` name and, for a built-in one, its `module`.

- A section with a `module`: its screen is `client.screen(module)`
  (`GET /api/v1/ui/{module}`).
- A declared section: `client.section_apps(id)`, the apps placed in it.

## 5. Draw a screen

A screen is a title and blocks: `hero`, `table`, `cards`, `notice`, `form`,
`log`, `chart`. Table cells are `text`, `code`, `link`, `status`, `meter`, `tags`,
`warning`, `command`, `open`, `trend` or `empty`.

- **Unknown is normal.** Every enum the server sends has an `Unknown`
  variant. Draw an unknown block as nothing, an unknown cell as a dash, an
  unknown tone as plain text. Never fail a screen because of one item.
- **Health is never only a colour.** A status carries a label in the
  person's language; show it.
- **Texts are already translated.** Do not translate, shorten or rewrite
  them. The few texts that belong to the app itself (its own menu, "retry")
  are the app's, in its own files.
- **A `link` cell's URL leaves paapeOS:** open it in the system browser.

## 6. Open a place

A card's `target` (or `module`) and an `open` cell lead to a place. Send it
back as it came:

```rust,no_run
# use paapeos_client::Client;
# use paapeos_core::presentation::ui::Target;
# async fn run(client: &Client, target: &Target) -> Result<(), paapeos_client::ClientError> {
let opened = client.open(target).await?; // POST /api/v1/ui/open
// opened.status: 200, or 403/404 with a screen that says why
// draw opened.screen
# Ok(())
# }
```

## 7. Run a button or a form

A `command` cell is a button; a `form` block carries the `command` its
submit runs and its `fields` (with their kind, whether required, their
current value and their error). Send the command back with the fields by
name:

```rust,no_run
# use paapeos_client::Client;
# use paapeos_core::api::commands::CommandAnswer;
# use paapeos_core::presentation::ui::Command;
# use std::collections::BTreeMap;
# async fn run(client: &Client, command: &Command, fields: BTreeMap<String, String>) -> Result<(), paapeos_client::ClientError> {
let ran = client.run_command(command, &fields).await?; // POST /api/v1/commands
match ran.answer {
    CommandAnswer::Done { target } => { /* open `target`: it shows what changed */ }
    CommandAnswer::Screen { screen } => { /* draw it: the form again (422), a result, a refusal */ }
    _ => { /* a newer answer: reload the current screen */ }
}
# Ok(())
# }
```

Ask before a destructive command, as the web and the terminal do. The
server checks the role and audits every command; the app never hides a
refusal.

## 8. Stay up to date

- **While the app is open:** follow `GET /api/v1/events/stream`
  (server-sent events, resumes with `Last-Event-ID`), or poll
  `client.events(after, limit)`. When an event arrives, reload the screen
  on view. Without events, reload it every 15 to 60 seconds.
- **Notifications:** `client.notifications(unread)` lists the person's own,
  with how many are unread (a badge); `client.mark_read(id)` marks them.
  People choose their topics (`client.subscribe(...)`); nobody gets
  anything by default.
- **When the app is closed (phones):** the server pushes through the
  communications layer: a `push` channel to an ntfy-style server and its
  phone app, or e-mail ([set up e-mail, push and webhooks](set-up-communications.md)).
  The app does not need to stay awake to receive alerts.

## 9. Offline and errors

Every call returns a `ClientError` with a stable `kind()` (`unreachable`,
`timeout`, `unauthorized`, `forbidden`, `not_found`, `refused`...).
`unauthorized` means the token was revoked: sign in again. Show the last
screen you drew as stale rather than an empty one, and never store data the
server did not send.

## Checklist

- [ ] Built on `paapeos-core` and `paapeos-client`; no copy of their types.
- [ ] Signs in by device grant; the token is in the system's key store.
- [ ] Draws every block and cell, and an unknown one as nothing or a dash.
- [ ] Opens places with `/api/v1/ui/open` and runs commands with
      `/api/v1/commands`, sending back what the screen carried.
- [ ] Sends `Accept-Language` (`with_lang`).
- [ ] Reloads on events, shows unread notifications.
- [ ] No rule of its own: no role check, no hidden button, no invented value.

## See also

- [The core in one page](../explanation/the-core-in-one-page.md)
- [HTTP API reference](../reference/api.md), in particular
  "Places and commands of screens"
- [Follow events and notifications](follow-events-and-notifications.md)
- [Security model](../explanation/security.md)
