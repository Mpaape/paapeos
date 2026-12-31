# 42. The desktop client: the system's webview, the shell through a local scheme, the credential in the system's vault

Date: 2026-12-18. Status: accepted, amended by
[ADR 89](0089-a-name-and-a-password.md) (a name and a password first).

## Context

The visual shell (ADR 27) is served at `/shell` and works in any browser,
but a browser is not an application: the shell shares a window with tabs
and an address bar, a service the shell opens lands in yet another tab,
and signing in means a session cookie in the browser's profile. The owner
asked for the program that opens paapeOS as an application of its own on
Linux, Windows and macOS (issue 52, its desktop half), signs in without a
typed token, and wraps the services the lab already runs, some of them web
applications, in windows of their own.

Premises 1 to 3 bound the answer. It is Rust. It holds no rule about the
lab: the shell already draws the API, and this program only gives it a
window. What differs between systems (the webview, the vault, the menu
entry) stays inside the program and is said plainly where it is missing.

## Decision

**A window and the system's webview, with `tao` and `wry`.** A new crate,
`paapeos-desktop`, opens a window with `tao` and draws the shell in the
webview the system already has, through `wry`: WebKitGTK on Linux, WebView2
on Windows (present on Windows 10 and 11), WKWebView on macOS. Both crates
are Apache-2.0 or MIT, need no build tool of their own, and add no licence
to `deny.toml`. The window is behind the crate's `window` feature, which
the binary requires: the rest of the crate (the rules below) builds and is
tested anywhere, without the system libraries of a webview, so the other
jobs of the workspace do not need them.

**The shell is loaded through a local scheme, never directly.** The
webview opens `paapeos://localhost/shell` (`http://paapeos.localhost/shell`
on Windows, where WebView2 maps custom schemes so). Every request the page
makes to that origin, the page, its style, its script and its calls to the
API, is answered by the program, which forwards it to the server with
`reqwest`:

- it adds `Authorization: Bearer` with the device's credential, so the
  credential never enters the webview: no cookie, nothing a script can
  read;
- it trusts the certificate authority given with `--ca-cert` (or `ca_cert`
  in the configuration file), as the `paapeos` command does, which a
  webview alone cannot do without changing the trust of the whole system;
- it forwards only the headers a page needs (`accept`, `content-type`,
  `accept-language`), drops cookies, `origin` and `referer`, never follows
  a redirect itself, and maps a redirect to the server back to the local
  origin;
- a `401` with the stored credential makes the program ask the server
  who it is; only when the server no longer accepts the credential is it
  forgotten and the person asked to sign in again;
- it forwards only for the shell's own web view (it has an id, and any
  other web view is answered `403`), and requires the exact local request
  origin, rejecting a foreign `Origin` or `Referer`. Every method other
  than `GET` or `HEAD` also requires a local `Origin`. On Windows, wry
  delivers the request URI with the custom scheme restored and its headers
  with the browser's HTTP origin. Both are checked. The services' windows
  live in a web context of their own, where the local scheme is not even
  registered: on Linux a scheme belongs to the context, and a service page
  on the shell's context could otherwise send requests the program would
  forward with the credential;
- bodies are bounded both ways (64 MiB), and messages name an address by
  its origin only, since a path or a query can carry a secret;
- it forwards a `Range` (and its `If-Range`) bounded to 8 MiB, giving an
  open one an end, and refuses a part that is not the one asked for. The
  engine asks for the next part by itself, so a film of any size plays
  while one piece at most is held.

The shell has one private webview profile per server address, under the
user's local data directory. When the window changes server it clears
the previous profile's browsing data and withdraws that webview's proxy
slot. Even a late request from a retired service worker cannot acquire
the next server's credential. The shell and service windows deny webview
permission requests.

**Only `https`, except on the same machine.** A plain `http://` address is
refused: the credential, the device code and every request of the shell
would cross the network in clear. A server on the same machine
(`localhost`, `127.0.0.0/8`, `::1`) is accepted over `http`, and is then
reached directly, never through the system's proxy.

**The program's own pages** (the address, the code, a problem) are a
document of the program's own, `about:blank`. A message from a page counts
only when it comes from that document and after it has finished loading,
so the shell's document it replaces can never speak for it.
WebView2 reports the native HTML as a base64 data URL during navigation;
only the exact document the program generated is admitted, once.

**Signing in is a name and a password, or the device approval of ADR 12**
(amended by ADR 89). Where the server announces the feature `password`, the
program asks for both on a page of its own window, which shows the server's
address, sends them once and keeps neither: what it keeps is the credential the
server gives it, as after an approval. One button below, and on any other
server, the program asks for a code (`POST /api/v1/device/code`, through
`paapeos-client`), shows the short code and the server's QR code in its
own window, and polls as the standard says (the interval, five seconds
more after `slow_down`). The person approves it from a phone or a browser
where they are signed in, and names it (`desktop`, `work-laptop`); the
program then acts as `<them>/<name>`, an actor of its own in the audit log
(ADR 22), listed under Devices and revoked there.

**The credential is kept in the system's vault.** The Secret Service on
Linux (spoken over D-Bus in Rust, no C library), the Credential Manager on
Windows (local persistence), the Keychain on macOS, through the `keyring` crate, under the
service `paapeos-desktop` and the server's address. The program never
writes it to a file. On a system with no vault (a Linux desktop with no
Secret Service running) it says so, keeps the credential for that run
only, and asks again next time. The vault sits behind a trait, so the
rules are tested with a vault in memory.

**A server with no sign-in is opened as it is.** When `whoami` answers
`open`, the program asks for nothing and opens the shell.

**Services open in windows of their own, only when the server declares
them.** A link the shell would open in another tab (`target=_blank`,
`window.open`) is decided by one pure function: when its address is one of
the services the server lists (`GET /api/v1/services`, their `url`) or one
of its web apps (`GET /api/v1/apps`), same scheme, host and port, under
that address's path, it opens in a window of paapeOS titled with the
service's name, with its logo from the shell when the server has one, and
no address bar. Every other address opens in the system's browser. A
service window cancels navigation out of its own origin. Only a new window
confirmed by the engine as user-initiated can open elsewhere. Where the
engine does not expose the gesture, new windows are denied. The service's
own sign-in is the service's: its window
keeps its cookies in the program's data directory, and paapeOS's
credential is never sent to it. An application behind the server's own sign-in
(ADR 85) asks for none: the program answers for the window, which is given a
ticket for that application alone. When the server refuses, the page the person
asked for opens in the system's browser and the empty window closes; a window
that already showed a page opens nothing by itself.
A service's window has no address bar, so the person cannot see where it
is: a service, or a page it lets in, can draw a screen that imitates a
sign-in, paapeOS's own included. The window holds two web views: a slim one of the client with a bar 44 pixels
high, with **Back to paapeOS** and **Close**, and the service's own under it.
They are placed at their bounds and resized with the window, so the bar takes
its own room, never covers the service's page and cannot be removed by it.
Linux, Windows and macOS place the two views so, and none keeps a native title
or menu; a system whose engine could not place child web views at bounds would
keep the bar as a native title or menu with the same two actions. paapeOS asks
for a password in its own window
alone, before the shell opens, never in a service's, and the how-to
says so. Windows and browser tabs open at a bounded pace (five in ten
seconds), counted separately for the shell and service windows. Opening
Moonlight asks for no gesture either: only the server's own pages can do it,
never a service's window, and it starts one known program with checked values.

**What the shell asks of the program itself.** For a bearer credential the
server draws, in place of the form that ends a browser's session, two links
to fixed paths, `/shell/client/sign-out` and `/shell/client/server`. The
server serves nothing there: the clients answer them, on the desktop and on
the phone, and never forward them. An address of one of the server's
downloads is not left to the engine either, since the engines differ in what
they do with an attachment a program answers, and the proxy's bound would cut
a large one: the program fetches the file itself, straight to the disk, under
a cleaned name that never replaces a file. A redirect of a download is not
followed. A service's window can ask for none of these.

**The window is remembered.** Its size, position, maximised and full-screen
state are kept in `desktop.toml` next to the configuration file of the
`paapeos` command, and restored only when the position is still on a
screen.

**Configuration is the command's.** The server's address comes from
`--url`, then `PAAPEOS_URL`, then `url` in the same configuration file the
`paapeos` command reads, and is asked for in the window on the first run
and written there. The certificate authority comes the same way
(`--ca-cert`, `PAAPEOS_CA_CERT`, `ca_cert`).

**The program installs its own menu entry.** `paapeos-desktop install`
writes, for the person running it, a `.desktop` entry and its icon on
Linux (under `$XDG_DATA_HOME`), a shortcut in the Start menu on Windows (a
`.lnk` written in Rust), and an application bundle in `~/Applications` on
macOS whose executable is a link to the binary; `uninstall` removes what
`install` wrote and nothing else. Each is a pure plan of files per system,
tested on every system, and an executor that writes it.

## Consequences

- paapeOS opens as an application on the three systems, from the menu, and
  stays signed in until its credential is revoked or expires, without a
  token being typed or a cookie living in a browser profile.
- The desktop is a device of its own: what the shell keeps per person (ADR
  27: theme, arrangement) is kept under the program's name
  (`<them>/desktop`), not under the person's, so it starts with the
  defaults. Letting an approved device read and write its approver's
  preferences is a change to the server, left for its own decision.
- A section's command (a button of a screen) runs under the desktop client
  as in a browser. A request with a bearer credential carries no CSRF token
  and needs none, so the server marks the page it draws for such a person
  (`<meta name="paapeos-bearer">`, which holds no secret) and the shell's
  script sends the command without a token. A browser session's writes
  still need theirs.
- Building the window on Linux needs the development files of WebKitGTK 4.1
  and GTK 3, and Rust 1.92 (the GTK crates ask for it; the rest of the
  crate builds on the workspace's `rust-version`); running it needs
  WebKitGTK 4.1, which every current desktop distribution packages.
  Windows needs the WebView2 runtime; macOS nothing. The crate's tests
  need none of them.
- Every request of the shell takes one more hop inside the program. It is a
  local call; the server sees the same requests it sees from the command
  line, now with `via` `api`.
- A webview that renders one service badly is the system's: the program
  cannot ship a newer engine. That is the price of a small program.

## Alternatives

- **Tauri.** It wraps the same `tao` and `wry`, and adds a build tool, a
  configuration format, a bundler, an IPC layer and its permissions
  system. Nothing here needs them; the shell is already served, and the
  program's rules fit in a few hundred lines. Tauri's bundler would also
  bring installers per system that premise 2 asks to keep as wrappings,
  not features.
- **Drawing without a webview** (`egui`, `iced`, `slint`). The shell would
  be written twice, once in the server and once here, and drift; and the
  services that are web applications could not be wrapped at all.
- **Electron or a bundled Chromium.** Not Rust, and a hundred megabytes for
  each install.
- **Letting the webview talk to the server itself**, signed in with the
  browser flow of `/login/device`. The credential would be a rotating
  cookie in the webview's profile, out of reach of the system's vault, and
  an internal certificate authority would have to be trusted by the whole
  system for the webview to accept it.
- **Keeping the credential in a file** when there is no vault. A file
  readable by its owner is what the command line does, and is right for a
  terminal; a desktop program has a vault to use and is better off asking
  again than leaving a long-lived credential in a file the person did not
  choose.
