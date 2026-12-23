# Install your first app

In this tutorial you declare a section, turn on apps, install a link app
from its manifest, subscribe to notifications, and watch the event log
record what you did. It takes about ten minutes and needs no other program.

You need a paapeOS 0.10 server you can restart, signed in by token
([turn on token sign-in](../how-to/enable-token-login.md)), an operator's
token, and the `paapeos` command ([use the command line](../how-to/use-the-cli.md)).
The examples use `https://paapeos.example.org`.

## 1. Declare a section and turn on apps

Apps are off by default. Add this to the server's configuration file:

```toml
[app_platform]
enabled = true
# The only hosts paapeOS contacts for an app: health checks, and apps served
# over HTTP. Leave a host out and nothing is ever sent to it.
allowed_hosts = ["wiki.example.com"]

[[sections]]
id = "docs"
icon = "code"
order = 45
names = { en = "Documents", es = "Documentos", pt = "Documentos" }
```

Check it, then restart the server:

```sh
paaped --config /etc/paapeos/config.toml --check
```

The section is now in the catalog and in the web navigation, between Code
and Agents:

```sh
paapeos sections
```

## 2. Write a manifest

Save this as `wiki.toml`:

```toml
manifest_version = 1

[app]
id = "wiki"
version = "1.0.0"
name = "Wiki"
names = { es = "Wiki", pt = "Wiki" }
summary = "The team's notes."
section = "docs"
icon = "code"
levels = ["shortcut", "health"]

[entry]
kind = "link"
url = "https://wiki.example.com"

[health]
path = "/healthz"
```

A link app is a tile that opens an address, with a health check. Every rule
of the file is in the [manifest reference](../reference/app-manifest.md).

## 3. Install it

```sh
paapeos app install --manifest wiki.toml
```

paapeOS prints the app's secret: a link app has no use for it, but an app
served over HTTP checks it on every call. Try a mistake, to see how a
refusal reads: change `section = "docs"` to `section = "games"` and install
again.

```text
refused (invalid): manifest field app.section is not a section of this installation that takes apps: it does once it is declared in [[sections]], as do "updates" and "projects", which the server adds by itself (see GET /api/v1/sections)
```

## 4. See it

```sh
paapeos app list
paapeos sections docs
```

Open `https://paapeos.example.org/sections/docs` in a browser: the Wiki
card is there, and within a minute or two its health, checked by the server.

## 5. Subscribe and watch

Nobody is notified of anything until they choose. Subscribe to app changes
and to health changes:

```sh
paapeos notifications subscribe apps health
```

Disable the app, then enable it again:

```sh
paapeos app disable wiki
paapeos app enable wiki
paapeos notifications
```

At least two notifications are waiting (and one more if the wiki's health changed meanwhile). The event log has them too, with the
actions that changed the app:

```sh
paapeos events
```

Each change was also written to the audit log, before anything changed:

```sh
paapeos audit --limit 10
```

## 6. Clean up

```sh
paapeos notifications read
paapeos app remove wiki
```

## Next

- [Build an app served over HTTP](../how-to/build-an-http-app.md): screens,
  actions, events and search of your own.
- [Follow events and notifications](../how-to/follow-events-and-notifications.md).
- [Widgets and apps](../explanation/widgets-and-apps.md): how far an app can
  go.
