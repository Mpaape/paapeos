# 15. A typed event bus over a durable log

Date: 2026-12-15. Status: proposed. What an app tells one
person is in no log and in no message: [ADR 87](0087-the-screen-language-of-an-app.md), 3.4.

## Context

Apps and built-in modules need to say that something happened (a health
changed, an action ran, an app was installed, a task finished, an app's own
event), and people and clients need to follow it: a notification centre with
read state, and a live stream. The audit log already records every action
with its outcome and keeps everything, but it is not a feed, and no
notification may cost an audit record.

## Decision

1. **Typed.** `paapeos_core::events::EventKind` is a closed, typed enum;
   `Event` adds a sequence number and a time. Topics (`health`, `actions`,
   `apps`, `tasks`, `app:<id>`) group them for people.
2. **Ports in the core, the bus in the use cases.** `EventLog` (append,
   read from a cursor), `EventSink` (publish) and `NotificationStore` are
   ports of `paapeos-core`; `paapeos_app::events::Bus` implements
   `EventSink` over the store's log.
3. **The log is the queue.** A publish takes one of a bounded number of
   places (back-pressure: a publisher waits rather than piling up work),
   appends to the durable log, then moves a watch. A subscriber keeps its
   own cursor and reads pages from the log when the watch moves; it holds
   one page at most, so a slow subscriber costs no memory and loses nothing
   the log still keeps. The log keeps `[events] retention` events (10 000 by
   default); a reader behind it is told how many it missed.
4. **Audit first.** Every use case writes its audit record before it
   publishes, and a publish that fails is counted, never undoing or hiding
   an audited action.
5. **Notifications are delivered once.** The notification centre is a
   subscriber whose delivery of an event and move of its cursor are one
   store transaction, so a delivery retried after a crash never doubles a
   notification. Each person keeps their 500 newest, with read state.
   Nobody is subscribed to anything by default.
6. **Clients follow it** as pages (`GET /api/v1/events?after=`) or as
   server-sent events (`GET /api/v1/events/stream`) that resume from
   `Last-Event-ID`.
7. **The pool is watched, not changed.** A wrapper of the pool's store
   notes when a commit moves a task into a final state, and a wrapper of
   its audit log publishes `task_finished` once the pool's next audit
   record is written, so the event never comes before the record of what
   ended the task. When the stored task cannot be read to tell, the event
   is published anyway. A crash between the commit and that record loses
   the event, never the record. The pool's logic and its acceptance tests
   are untouched.

## Consequences

- A 0.9 installation gains an event log that fills to its retention, and
  notifies nobody.
- Every new kind of event is a variant: `EventKind` is not
  `#[non_exhaustive]`, so the compiler points at every match of the
  workspace that must learn it. A kind this build does not know (from a
  newer server, or a state file written by one) reads as
  `EventKind::Unknown`, which notifies nobody, so one such event never stops
  a page, a stream or the notification centre; an unknown topic reads as
  `Topic::Unknown`, to which nobody can subscribe.
- Delivery to channels other than the in-app list (e-mail, push, webhooks)
  is phase 4 of 0.10: one more subscriber of the same log.

## Alternatives

- **A broadcast channel in memory.** Rejected: it drops events for a slow
  subscriber and loses everything on a restart.
- **The audit log as the feed.** Rejected: it is not bounded, holds no
  health or app events, and mixing the two would let a feed problem cost an
  audit record.
