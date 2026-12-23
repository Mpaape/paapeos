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

## Consequences

- An owner can be woken by a failing disk, with one rule, and is not woken by
  one lost packet or by a recovery.
- A server that keeps a history (the default) now also reads the overview's
  sources once per sample, whether or not a page is open.
- The first start after the upgrade writes how every service is. What is down
  then is told once to whoever follows `health`.
- A recovery needs a route that takes notices of priority `low`. A house that
  only routes alerts hears of what goes down and not of what comes back.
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
