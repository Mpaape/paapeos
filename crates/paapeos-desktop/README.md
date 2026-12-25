# paapeos-desktop

The paapeOS desktop client: the visual shell (`/shell`) in a window of its
own on Linux, Windows and macOS, drawn by the webview the system already
has. It signs in with a name and a password or by device approval, keeps its
credential in the system's vault, and opens the services the server declares in
windows of their own.
The design is [ADR 42](../../docs/adr/0042-desktop-client.md); how to use
it is [run paapeOS as a desktop application](../../docs/how-to/run-the-desktop-client.md).

The library holds the rules, and builds and is tested on any system: which
address opens where ([`links`]), the vault ([`vault`]), signing in
([`signin`]), the requests the window forwards to the server ([`proxy`]),
the remembered window ([`place`]), the configuration ([`config`]) and the
menu entry ([`install`]). The window itself is the binary, behind the
`window` feature, which needs the system's webview to build:

```sh
cargo build --release -p paapeos-desktop --features window
```
