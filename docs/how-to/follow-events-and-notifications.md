# How to follow events and notifications

paapeOS records what changes as events: a service or an app whose health
changed, an audited action that ran (refusals included), an app installed,
updated, removed, enabled or disabled, a task of the pool that finished,
and an app's own declared events. The design is
[ADR 14](../adr/0014-event-bus.md).

## Read the event log

```sh
paapeos events                  # oldest first
paapeos events --after 120      # what came after event 120
paapeos events --follow         # keep printing as they come
```

Over HTTP, page with `GET /api/v1/events?after=<next>`. The log keeps
`[events] retention` events (10 000 by default); a page says in `missed` how
many were dropped before you read them.

## Stream them

`GET /api/v1/events/stream` sends server-sent events: the `id` is the
event's sequence number and the `event` its kind. Reconnect with
`Last-Event-ID` to miss nothing the log still keeps:

```sh
curl -N -H "Authorization: Bearer $PAAPEOS_TOKEN" \
  https://paapeos.example.org/api/v1/events/stream
```

## Get notifications

Notifications are yours alone, and you get nothing until you subscribe:

```sh
paapeos notifications subscribe health tasks app:personal-finance
paapeos notifications                 # newest first, with how many are unread
paapeos notifications read            # mark every one read
paapeos notifications subscribe       # subscribe to nothing again
```

| Topic | What it brings |
|---|---|
| `health` | a service or an app changed health (services are sampled only while `[state] history_days` is above `0` or the app platform is on) |
| `actions` | an audited action ended: succeeded, failed or refused |
| `apps` | an app was installed, updated, removed, enabled or disabled |
| `tasks` | a task of the pool finished |
| `app:<id>` | that app's events, when it was granted `notify` and declares the event `opt_in` |

Each person keeps their 500 newest notifications. An AI agent reads them
with the MCP tools `notifications` and `notifications_read`.
