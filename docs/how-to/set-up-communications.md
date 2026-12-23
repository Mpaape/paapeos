# Set up e-mail, push and webhooks

How to send paapeOS's messages by e-mail, to phones and to other systems,
choose what goes where, keep the night quiet, and handle a delivery that
did not go. Every key is in [the configuration reference](../reference/configuration.md#comms).

## Keep credentials in files

Every credential is read from a file that the configuration names, never
from the configuration itself. Make each file readable only by the user
paapeOS runs as:

```sh
install -m 600 -o paapeos /dev/null /run/secrets/smtp-password
printf '%s\n' 'the password' > /run/secrets/smtp-password
```

On Kubernetes, mount a Secret as files and point the `*_file` keys at them.
`paaped --check` reads every file, so a missing one stops the start, not
the first alert.

## E-mail

```toml
[comms]
enabled = true

[comms.channels.mail]
adapter = "smtp"
host = "mail.example.com"
tls = "starttls"                  # port 587; "implicit" for port 465
from = "paapeos@example.com"
from_name = "Homelab"
username = "paapeos"
password_file = "/run/secrets/smtp-password"

[comms.users.ana]
email = "ana@example.com"
```

With `tls = "starttls"` a server that does not offer `STARTTLS` fails the
delivery as `tls`; paapeOS never falls back to clear text. A server with a
private certificate authority: add it with `ca_file`, or to
`[http] extra_ca_files` for every adapter.

## Push to phones

For an [ntfy](https://ntfy.sh)-style server:

```toml
[comms.channels.phone]
adapter = "push"
url = "https://push.example.com/"
topic = "homelab"                 # for recipients without a push_topic
token_file = "/run/secrets/push-token"

[comms.users.ana]
email = "ana@example.com"
push_topic = "ana-phone"
```

## Webhooks

```toml
[comms.channels.hook]
adapter = "webhook"
url = "https://hooks.example.com/paapeos"
secret_file = "/run/secrets/webhook-hmac"   # at least 16 characters
```

Check every request on the receiving side:

1. Read `X-Paapeos-Timestamp` and refuse one older than a few minutes.
2. Compute the hex HMAC-SHA256 of `<timestamp>.<raw body>` with the shared
   secret and compare it, in constant time, with `X-Paapeos-Signature`
   (after its `v1=`).
3. Drop a request whose `X-Paapeos-Delivery` you already handled: an
   operator may have sent an uncertain delivery again.

A target on your own network (a private address, `localhost`) is refused
unless the channel says `allow_private = true`, and `http` unless it says
`allow_http = true`. Redirects are never followed.

## Choose what goes where

```toml
[[comms.routes]]                  # anything urgent or high: phone and mail
min_priority = "high"
channels = ["phone", "mail"]

[[comms.routes]]                  # sign-in links and receipts: mail, at once
kinds = ["transactional"]
channels = ["mail"]

[[comms.routes]]                  # the rest: one mail a day
kinds = ["notice", "digest"]
channels = ["mail"]
digest = true

[comms.digest]
every_seconds = 86400
offset_seconds = 28800            # 08:00 UTC
```

A message goes to every channel of every route it matches, each once; a
channel reached by a route that sends at once is sent at once.

## Change the routes without a restart

**Settings, Communications** lists the routes by number. Add one with the
form, open a number to change it, or remove it; "Test, change nothing"
checks first. A change applies to the next message, is written down in
Settings, History, which also brings the earlier one back, and leaves the
configuration file as it is. From the terminal:

```sh
paapeos comms routes
paapeos comms routes set --kind alert --min-priority high --channel phone
paapeos comms routes set --index 1 --channel mail --channel phone
paapeos comms routes remove 2
```

A route is replaced whole: what you leave out takes its default (every
kind, priority `low`, sent at once). Without any route nothing can be sent.
The same page sends a test through each channel. Channels, their
credentials, users and quiet hours are only set in the file.

## Keep the night quiet

```toml
[comms.quiet_hours]
start = "22:00"
end = "07:00"
utc_offset_minutes = -180         # read on UTC-3
bypass_priority = "urgent"
```

What can wait is held until 07:00; urgent messages and transactional ones
go at once. A `high` message waits too: what must wake somebody has to be
`urgent`, as in the next section.

## Turn events into messages

```toml
[[comms.events]]                  # wakes ana when something goes down
topics = ["health", "attention"]
kind = "alert"
priority = "urgent"
to = ["ana"]

[[comms.events]]
topics = ["app:finance"]          # only events the app may notify about
kind = "notice"
to = ["ana"]
```

`health` is a service or an app that changed health. `attention` is the
overview's "needs attention" list: a firing alert, a failing check or disk, a
machine down, a degraded pool, a failed job, a certificate about to end. With
both, a service that is down still sends one message.

The rule's `priority` is the loudest its messages get:

| What happened | Kind and priority | In quiet hours |
|---|---|---|
| down | the rule's: `alert`, `urgent` | goes at once |
| degraded, or a problem that is not an outage | the rule's kind, one step below: `high` | waits until they end |
| recovered, or over | `notice`, `low` | waits until they end |

So keep a route that takes notices, or you hear of what goes down and never of
what comes back:

```toml
[[comms.routes]]
kinds = ["notice"]
channels = ["mail"]
```

A change is told once two samples in a row show it, so one lost probe wakes
nobody; with `[state] sample_seconds = 60` that is a minute or two. Ask for
more samples with [`[events] confirm`](../reference/configuration.md#events).
Give `[state]` a `path`: what was told is remembered there, so a restart does
not repeat it, and tells what went down while the server was off.

`paaped --check` warns about a rule whose topic nothing can publish, such as
`tasks` with the pool off.

An app's events give messages only while it is enabled, was granted
`notify`, and declares the event `notify = "opt_in"`.

## Check a channel

```sh
paapeos comms test mail --to ana
paapeos comms                     # delivered, deferred, failed, last outcome
paapeos comms outbox --state dead
```

## Handle a dead or uncertain delivery

- **Dead**: it failed for good (`auth`, `recipient_rejected`...) or on its
  last attempt. Read its last outcome in `paapeos comms outbox`, fix the
  cause, then send it again: `paapeos comms retry <id>`.
- **Uncertain**: the server stopped, or the far end went silent, while it
  was being handed over. It may have arrived. paapeOS never sends it again
  by itself; if it did not arrive, `paapeos comms retry <id>`. The copy
  carries the same `Message-ID` or `X-Paapeos-Delivery`, so a system that
  checks them drops a duplicate.

Both are in the audit log as `comms.delivery`.

The **Outbox** (`/outbox`, the account links of the web pages, or "Outbox"
in the shell's launcher) shows the same: first whether anything needs you,
then each delivery's channel, state and why it failed, filtered by state.
An operator sees the subjects and a "Send again" button on what is dead or
uncertain; it asks first, and says when a copy may arrive twice
([ADR 32](../adr/0032-outbox-and-section-buttons.md)).

## Keep the outbox small

A message leaves the outbox 30 days after every delivery of it settled
(delivered, sent in a digest, or dead). What is still on its way, or
uncertain and waiting for you, stays however old. Change it in `[comms]`:

```toml
[comms]
outbox_days = 90   # 0 keeps everything
```
