# How to stay signed in on your devices

In token mode, a browser signs in with an API token and gets a session
cookie. This guide makes that session last on a phone or computer you use
every day, across restarts of the server, and shows how to sign a device
out. Why it works this way is in [ADR 12](../adr/0012-remembered-devices.md).

## 1. Keep sessions in the state file

Sessions survive a restart only when paapeOS has a state file:

```toml
[state]
path = "/var/lib/paapeos/state.redb"
```

Without `[state] path`, sessions live in memory: each lasts
`session_hours` or until the server restarts, and the sign-in page says so
instead of offering to remember the device. On Kubernetes, put the file on
a persistent volume. A state file from an earlier release opens as it is
and gains the sessions table.

## 2. Choose how long a device stays signed in

```toml
[auth]
mode = "token"
session_hours = 12        # a session that is not remembered
remember_idle_days = 30   # a remembered device unused this long signs out, and comes back with one button
remember_max_days = 90    # and signs out after this long in any case
```

`remember_max_days` goes from 1 to 400 (browsers keep a cookie 400 days at
most), `remember_idle_days` from 1 to `remember_max_days`, and
`session_hours` from 1 to 9600. Check the file and restart:

```sh
paaped --config config.toml --check
```

## 3. Sign in

A browser that signs in is remembered: let in from another device
([how](sign-in-on-a-new-device.md)), with the identity provider, or with a
token (**Sign in with a token** on the sign-in page). On a shared computer, let
it in from your own device and choose **Today only**: the session then ends
after `session_hours`. Or choose **Sign out and forget this device** when you
are done: after **Sign out** alone, whoever sits there comes back as you with
one button.

A remembered session renews itself as it is used, so opening paapeOS from
the home screen at least once every `remember_idle_days` keeps it signed
in, up to `remember_max_days`. Its secret is replaced every 15 minutes of
use; several tabs and a slow network are fine, but a copy of an old cookie
used elsewhere ends the session (the audit log records it as
`session.use`).

## 4. See and revoke devices

**Devices** (`/sessions`), next to your name at the top of every page, and in
the shell in **All apps** and under your name in **Settings**,
lists the browsers and programs signed in: the device, who signed in, when
it was last used and when it ends unless it is used again. "This device" marks the one you are using.

- **Sign out** on a remembered browser keeps the device known: its sign-in page
  shows who and which device, and **Sign in** opens it again, until
  `remember_max_days`. **Sign out and forget this device** ends it for good, as
  signing out does where the browser is not remembered.
- **Revoke** on another row asks first, naming the device, and signs it out at
  its next request. The others stay signed in.

An operator sees every session; a viewer sees those of their own token.
From a terminal:

```sh
paapeos sessions list
paapeos sessions revoke 3f9c0d2a7b1e4c58a6d90e1f2b3c4d5e
```

Revoking is audited as `session.revoke`.

## A lost or stolen device

Revoke it from any other device or with `paapeos sessions revoke`. To end
every session of a token at once, replace the token: remove its
`[[auth.tokens]]` entry (or give it a new hash) and restart. Sessions
opened with a token end as soon as the token leaves the configuration,
changes its hash or changes role, and so do the devices it approved.

**A new hash does not end the credentials of programs** that were issued with
the old token: they belong to the person, not to the token. After a leak, open
**Programs** (`/credentials`, or `paapeos agents list`) and revoke whatever you
do not recognise, or everything issued since the leak. Removing the entry
altogether does end them.

## Behind a reverse proxy

The session cookie is `Secure`, so browsers keep it only over HTTPS (or on
`localhost`): put paapeOS behind a proxy that terminates TLS. It is also
`SameSite=Strict`, so a link to paapeOS followed from another site, such
as a chat, shows the sign-in page; opening paapeOS from the home screen, a
bookmark or the address bar is not affected.
