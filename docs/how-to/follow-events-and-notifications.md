# How to follow events and notifications

paapeOS records what changes as events: a service or an app whose health
changed, something that began to need attention or is over, an audited action
that ran (refusals included), an app installed,
updated, removed, enabled or disabled, a task of the pool that finished,
a film or a series that was asked for, arrived or got stuck, and an app's own
declared events. The design is
[ADR 15](../adr/0015-event-bus.md); when a change is told is
[ADR 63](../adr/0063-what-is-told-without-being-looked-at.md).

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

Notifications are yours alone. Whoever asked for a film or a series is told
when it arrives or gets stuck, without choosing anything: it is the answer to
what they asked. So are you of a device let in for you, and when your password is
created, changed or taken back. Of everything else you are told nothing until you
choose it.

On a screen, open the bell and press **Choose notifications** (on the classic
pages, **Notifications** at the foot). The page lists what you were told, each
line leading to its place, and under it one question for each subject you may
follow. Members have it too, with only the subjects whose news they could read:
**Films and series** when they read a request manager.

A device approved with a code has notifications of its own: what you asked for
is told where you are signed in as yourself. Sign the device in with an
invitation to have it there.

From a terminal:

```sh
paapeos notifications subscribe health attention app:personal-finance
paapeos notifications                 # newest first, with how many are unread
paapeos notifications read            # mark every one read
paapeos notifications subscribe       # subscribe to nothing again
```

| Topic | What it brings |
|---|---|
| `health` | a service or an app changed health |
| `attention` | something on the overview's "needs attention" list began, got worse, or is over: an alert, a check, a machine, a disk or a pool, a job, a workload, DNS, a certificate about to end, an app or a data source that does not answer |
| `actions` | an audited action ended: succeeded, failed or refused |
| `apps` | an app was installed, updated, removed, enabled or disabled |
| `tasks` | a task of the pool finished |
| `media` | a film or a series was asked for through paapeOS, arrived, in part or whole, got stuck, was declined or failed; it never says who asked. For who may read that request manager |
| `app:<id>` | that app's events, when it was granted `notify` and declares the event `opt_in` |
| `mine:<id>` | what that app tells you alone |

A topic whose events you could not read is refused by name: `health`,
`attention`, `actions`, `apps` and `tasks` are for who reads the lab (viewers
and operators), `app:<id>` and `mine:<id>` for who reads that app.

Services and what needs attention are sampled only while `[state] history_days`
is above `0`, the app platform is on, or a rule of `[[comms.events]]` sends
`health` or `attention`. Then:

- A service's change, or an item of the list, is told once `[events] confirm`
  samples in a row show it (2 by default), recoveries included.
- An item is over only when the source that reported it answers and no longer
  lists it. While the source is away nothing is told of its items.
- A service that is down is told as `health`, not as `attention` as well.
- You are told once of one failure: when a service is down, its check fails and
  an alert fires for it, the first is told, and that it is over once all are.
- What says that it is over goes wherever what said that it began went.
- With a `[state] path`, a restart repeats nothing and tells what changed while
  the server was off.

### Something you stopped on purpose

A service under maintenance is no alarm. On the alert itself, in Monitoring or in
the overview, an operator presses **Stopped on purpose** (until it is back),
**Stopped for 1 hour** or **Stopped for 1 day**. It then stands in a group of its own, with who said so,
out of the headline, and nobody is told of it. **Alarm again** takes it back. The
same from a program or a terminal, also before you stop the service:

```sh
curl -s -X POST -H "Authorization: Bearer $PAAPEOS_TOKEN" -H 'content-type: application/json' \
  -d '{"arguments": {"id": "service:films", "hours": 4}}' \
  https://paapeos.example.org/api/v1/actions/attention_stop
```

### What an app tells you

Your notifications screen has, under the topics, each installed app that tells of
something:

- **News of this app**: what it tells everybody who may see it.
- **Notices for me**: what it tells you alone, such as a payment of yours that
  is due. It is there when an operator let the app notify, and off until you
  turn it on.

A notice for you is in your notifications and in nobody else's. No operator can
read it, in the event log, the audit log or the outbox. When a route of
`[comms]` takes it to your telephone or your mail, that message says the app's
name and what kind of notice it is, and to open paapeOS to read it. An app may
give you 20 a day.

A device approved with a code has notifications of its own: turn this on where
you are signed in as yourself. Quiet hours are the server's, not yours.

## What the rules of access leave out

With rules under [`[access]`](../reference/configuration.md#access), nobody is
told of what is hidden from them, in the log, the stream, the notifications and
the messages of `[[comms.events]]`:

| Event | Who is told |
|---|---|
| a service or an app changed health; an app was installed, updated, removed, enabled or disabled | who may `discover` it |
| something needs attention, or is over | who may `read` the service that reported it; when no one service did (DNS, a link), those from whom nothing is hidden |
| an app's own event | who may `read` the app |
| a title was asked for, arrived or got stuck | who may `read` the request manager |
| an audited action ended | who carried it out, and those from whom nothing is hidden |
| a task of the pool finished | who reads the lab |

- The rules are those of the moment. After a change, a stream already open stops
  naming the service, and so do the notifications you already had.
- A page may hold fewer events than you asked for, or none: go on from its
  `next`.
- Somebody who signs in with the identity provider and is not in `[people]` is
  notified of what has a rule only when the rule names them; `household` is not
  enough. An e-mail address in `[[comms.events]]` is told of nothing that has a
  rule, nor of any action once there are rules.
- Without rules, the only change is that a member, who sees no service, is not
  told of theirs, and that an app is not named to whom its audience leaves out.
- An app that was removed has no audience any more: unless a rule still names
  it, only operators are told of it, of its removal too. An address in
  `[[comms.events]]` is not.

## Read them

Each person keeps their 500 newest notifications. An AI agent reads them
with the MCP tools `notifications` and `notifications_read`, and changes what
you are told of with `notifications_choose` and `notifications_choose_app`, when
you ask it to.
