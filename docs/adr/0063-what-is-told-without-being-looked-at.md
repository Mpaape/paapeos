# 63. What is told without being looked at

Date: 2026-12-23. Status: proposed. Amends
[ADR 15](0015-event-bus.md) and [ADR 18](0018-communications.md).

## Context

The overview gathers what needs attention: firing alerts, failing checks,
machines down, degraded storage pools, failing disks, failed jobs. It is
gathered when somebody opens a page, so a disk that fails at night is told to
nobody until somebody looks.

What was told, was told badly:

- A change of health was published after one sample. One lost probe sent
  "down" and the next one "up".
- The first sample after a start only set where each service began. One that
  went down while the server was off was never told.
- A message about what came back was as loud as one about what went down, in
  English whatever the server's language.
- With no history kept and no app platform nothing sampled the health, so a
  rule on `health` never sent anything, and `--check` was silent about it.

## Decision

1. **What needs attention is an event.** `attention_changed`, topic
   `attention`, says that a condition began, got worse, or is over. It is
   named by a key that stays the same while the condition lasts. The sampler
   reads the overview's own list, from the same answers a page uses, so no
   service is asked twice.
2. **A change is confirmed before it is told.** The same new state has to be
   seen in `[events] confirm` samples in a row, 2 by default, and that goes
   for a recovery too. A reading that is reused from a cache counts once. The
   price is one sample of delay: a minute by default.
3. **What was told is remembered.** One small record for each subject, under
   `events/told/` in the state store, says what people were last told. Samples
   are compared with it, not with the sample before. So a restart neither
   repeats an outage nor misses one that began meanwhile. A service nobody was
   told of yet is told when it is down. Without a `[state] path` nothing
   outlives a restart: how things are at the first samples is then where they
   start, and is told to nobody.
4. **Silence is not an all-clear.** Each condition belongs to one part of one
   source, such as the disks of a metrics server. It is over only when that
   part answered in each of the samples and no longer spoke of it. While the
   part is away, or answers without saying (a disk with no SMART result, a
   workload nobody diagnosed), the condition stays as it was told. So does a
   disk or a pool that left the answer with its machine: while the same source
   says that machine is down, no longer lists it or does not answer for its
   machines, the condition is neither over nor told again. The machine is
   remembered only when that source lists one by that name as the condition is
   told; without one, the answer of the part decides alone. A source taken out
   of the configuration ends nothing either: its records are forgotten without
   a word.
5. **One outage, one message.** A service that is down is told as its health.
   The list holds the same outage again, as an app, an agent or a data source
   that fails; those are not published when they are about a service whose
   health is sampled. A data source that fails while the sampled health of its
   service is up is the exception: a metrics server whose health page answers
   and that refuses every query is told as that source, since its health tells
   nobody. A data source is told once, however many of its parts fail.
6. **What is down is louder than what came back.** The `priority` of a rule is
   the loudest its messages about `health` and `attention` get. Down takes it;
   degraded goes one step below; recovered or over is a `notice` of priority
   `low`, whatever the rule says. A condition that gets worse is told again;
   one that gets better waits for its end.
7. **In the server's language.** Messages about events are written in
   `[server] default_lang`, from the same `locales/` as every screen.
8. **Told to who may know.** An item names the service that reported it, and
   only who may read that service is told ([ADR 49](0049-access-to-services.md)).
   One that no single service reports is told only to those from whom nothing
   is hidden, as audited actions are.
9. **Still nobody by default.** Nobody is subscribed to `attention`, and no
   rule sends it, until a person or the operator says so. The sampler runs
   when something could be told: a history is kept, the app platform is on, or
   a rule of `[[comms.events]]` sends `health` or `attention`. `paaped --check`
   warns about a rule with a topic nothing publishes.

### What a person is told of their own doing

A person who asks for a film used to hear nothing more of it unless they
looked. The end of what they asked is an **answer**, so it is told without a
subscription, to them alone:

1. **What is remembered.** A request made through paapeOS leaves one record
   under `media/asked/<source>/<request>`: the notification centre of who
   asked, film or series, the title, when, and the steps already told. A
   request made by a program, or by a device approved with a code, is its
   person's. At most 500 are kept, the oldest go first; one goes when its end
   was told, when the request is cancelled in paapeOS, after 90 days, and when
   its person leaves the house. A title
   somebody else had asked for before makes no request, and so no record.
2. **What is told.** That it is available, that the first episodes are, that it
   is stuck (once for each reason), declined, or could not be sent on. Not that
   it is being searched for or downloaded: nothing follows from it. Each step
   is told once. The requests are looked at every two minutes, and only while
   something is remembered.
3. **How.** One private message, in the server's language, that leads to its
   place: the title, or Requests. It is always in the person's notification
   centre, and leaves by the routes of `[comms]` as any other notice. It is
   never in the event log.
4. **The house's event is another thing.** `request_changed`, topic `media`,
   says that a title was asked for, arrived or stopped. It names no person and
   is told to who subscribed and may read that request manager. Who was told in
   private is not told the same step again by it.
5. **A message has a place.** `place` is one of the places a screen leads to.
   The notification centre opens it; a channel that carries only text writes
   its address under it, when `[server] public_url` is known.
6. **Everybody chooses, within what they may read.** Members choose too, on the
   place **Notifications**. A topic is refused by name to who could not read
   its events: `media` needs a request manager they read, `app:<id>` that app,
   and the others the lab. Each event is still asked about when it is told, so
   a right that is lost takes its news with it.
7. **A device approved with a code keeps notifications of its own.** It has a
   name of its own ([ADR 42](0042-desktop-client.md)), so the answer goes to
   its person and not to it. The device says so. Whose list such a device
   should read is left for another decision.

Without a `[state] path` the records do not outlive a restart: who asked before
it is then not told, and `paaped --check` says so.

### What is old is not told as of now

Amended 2026-12-31. An alert said "failing the health check for 3 min" six hours
after it began: the words are those its source wrote when it was born. And a
disk was in the headline for 16 pending sectors that had not changed in three
days, on a pool without errors.

1. **A reading knows when it was taken.** Every module of the API says it
   (`read`), and so do an app, an agent, a service, a check and a disk. Past its
   period a screen says how old it is beside its headline, which is a verdict of
   that reading. A value kept from before is given while another is loaded only
   for a minute past its period: after that the reader waits.
2. **How long is counted here.** The durations in an alert's text are taken out,
   and it says what stopped, by its labels, since the start its source gives. The
   moment is written in the reader's time zone by what shows it. A message, which
   is written before anybody reads it, has the server's clock with its offset,
   and never how long something lasts so far.
3. **Not known is a state.** The alerts of a source that does not answer, a
   check that has not run for two of its periods and a disk whose report is older
   than two hours are "not known since": neither failing nor fine.
4. **The overview and the alerts are one reading**, so what is over leaves both
   at once.
5. **One failure is one item, and one notice for each person.** What several
   sources say stopped has one id (`service:films`), found from the labels of the
   alert among the services, the checks and the machines. An alert counts as the
   same failure only when its words say that the thing stopped or fails: a full
   disk is not its machine being down. Each source's event is still published,
   since a person may read only one of them; who gets several is told the first,
   and that it is over when all are. After a day another source is told again.
6. **What was stopped on purpose does not alarm**: an operator says it on the
   item, for a time or until it is back. "Back" is a minute without failing, when
   every source answered. It is audited, and kept under `attention/on_purpose/`.
7. **A count of pending sectors that stands still is a line of its disk.** It
   needs attention while it grew within a day, when sectors were replaced, when
   the disk fails its own test or when a pool of its machine is not well. The
   last count of each disk is kept under `storage/pending/`.
8. **That it passed is told where it was told**, through the routes of the
   message that said it began, as quiet as before.

## Consequences

- An owner can be woken by a failing disk, with one rule, and is not woken by
  one lost packet or by a recovery.
- A server that keeps a history (the default) now also reads the overview's
  sources once per sample, whether or not a page is open.
- The first start after the upgrade writes how every service is. What is down
  then is told once to whoever follows `health`.
- A route that takes only alerts also carries the quiet word that one passed.
- Monitoring loads what the overview loads, and so waits for the slowest of its
  sources, each under the time limit.
- An outage shorter than two samples is never told. The history still has it.
- A condition whose source never answers again stays told until the source is
  taken out of the configuration. So does the one of a machine that is never
  up again.
- The installed apps' own health checks keep their own interval and are
  published as they change: they do not go through the confirmation yet.

## Alternatives

- **A delay instead of a count** ("down for two minutes"). It reads better,
  but means nothing when samples are further apart than the delay.
- **Remembering in memory only.** Simpler; every restart would then repeat
  every outage or, as before, miss those that began meanwhile.
- **Telling that a source went away, for each of its conditions.** One lost
  server would send as many messages as it had conditions. Its own health is
  told instead.
- **A priority for each state in the rule.** Three keys where one says enough,
  and the wrong default for whoever sets only one.
- **Subscribing operators to `attention` by default.** ADR 15 promised that
  nobody is told what they did not ask for.
