# 32. The outbox as a screen, its retention, and buttons where a section asked for a command

Date: 2026-12-17. Status: proposed.

## Context

ADR 18 gave paapeOS a durable outbox and left two gaps: no screen showed
it (only `/api/v1/comms/outbox`, `paapeos comms` and MCP), and nothing was
ever removed from it, so a busy server's state file grew with every
message it sent. ADR 26 left the screens of the home, messages and study
read-only: "buttons on these screens come with the shell". The shell is
there (ADR 27) and draws whatever a screen carries, and the action catalog
(ADR 23) already runs every action of those sections, checked and audited,
through `Command::Call`. What was missing was a way for a screen to say
"ask first" and "then go there", and the places to put the buttons on.

## Decision

### Buttons

1. **`Command::Call` gains two optional fields** (additive, ADR 21):
   `confirm`, the question a front end asks before sending, already
   translated, and `then`, the place to show once the call succeeded. A
   call without a question is sent when pressed; a call with one is asked
   first. The classic pages draw it as a form with the session's CSRF
   token (and a `<details>` confirmation when it asks); the shell sends it
   through `POST /api/v1/commands` with the token in `X-CSRF-Token`; the
   terminal interface runs it on Enter, after a yes when it asks. Every
   path ends in `Service::call`, whose use cases check and audit, so a
   button can do nothing its action cannot.
2. **The home**: one button per device the caller may act on, doing the
   obvious thing (turn on what is off, lock what is unlocked, close what
   is open, run a scene). What opens or guards the house (a lock, an
   alarm, a door or garage cover) always asks first, and only then sends
   `confirm: true`. Dimming and temperatures stay with the API, the
   command line and MCP.
3. **Messages**: each conversation is a place
   (`Target::Conversation`, `/messages/{inbox}/thread?conversation=`) with
   its messages, a "mark read" button when something is unread, and a
   reply form, unless it is encrypted.
4. **Study**: the deck list makes decks; each deck is a place
   (`Target::StudyDeck`, `/study/decks/{deck}`) with what is due, an
   "add a card" form, its cards (fronts only, each opening its card), and
   the way to a separate menu (`Target::StudyDeckManage`,
   `/study/decks/{deck}/manage`) whose remove button asks first. A card is
   a place too (`Target::StudyCard`, `/study/decks/{deck}/cards/{card}`):
   its front and back, a form that changes them (keeping its schedule and
   history) and a remove button that asks first. Reviewing is a place
   (`Target::StudyReview`, `/study/decks/{deck}/review`): the front of the
   next due card, then (`?card=`) its answer and the four grades, each
   going on to the next. Nothing is given away before it is asked for.
5. **What changes a person's decks is audited** (`study.deck.create`,
   `study.deck.delete`, `study.card.add`, `study.card.update`,
   `study.card.review`, `study.card.delete`, by number, refusals
   included), never what a card says. The other buttons' actions already
   were.

### The outbox

6. **A place for readers of the lab** (`Target::Outbox`, `/outbox`,
   `GET /api/v1/comms/outbox/ui?state=`, the shell's launcher and the
   account's links): first whether anything needs a person (dead or
   uncertain deliveries), then a filter by state, then each delivery: when
   it last changed, its channel, its state and why it failed (the reason
   in words, then what the far end said). As ADR 18 says, subjects are
   shown to operators only (the use case does not give them to anyone
   else), and only an operator gets the button that sends a dead or
   uncertain delivery again: it asks first, and for an uncertain one says
   plainly that it may then arrive twice. Members never see it.
7. **Retention**: `[comms] outbox_days`, 30 by default, 0 to keep
   everything, at most 3650. A message leaves the outbox, with its
   deliveries and their indexes, once every one of its deliveries has
   settled (delivered, merged into a digest, or dead) and none changed in
   that many days. A message with a delivery pending, batched, sending or
   uncertain is never removed, however old. The worker prunes hourly, at
   most 1000 messages at a time (a full batch is followed by another), in
   one transaction each; a deduplication key goes with its message, so a
   repeat after the retention is a new message.

## Consequences

- The household acts from the screens on every front end; a client built
  before a button existed draws it from the screen.
- `Command::Call` with `confirm` and `then` is new contract: a client that
  does not know the fields sends the call without asking, which is what it
  did before, and shows a notice instead of going on.
- The terminal interface presses the buttons of the screens it shows (the
  home); conversations and decks are places it does not open, and stay
  with `paapeos messages` and `paapeos study`.
- A dead delivery leaves after the retention like a delivered one; an
  operator who needs it longer raises `outbox_days`. An uncertain one
  waits for a decision forever.
- The channels' counters (`/api/v1/comms/channels`) are not pruned: they
  count what each channel did since it existed.

## Alternatives

- **A separate confirmation command** (send, get `needs_confirmation`,
  send again with `confirm`), as the home's API does. Kept for the API;
  for a button it is two round trips for one question the screen already
  knows to ask.
- **Pruning by delivery instead of by message.** A message whose deliveries
  went partly would lose its record while one delivery still waits.
- **Removing dead deliveries never.** They are final; an outbox that keeps
  every failure forever is the growth ADR 18 left to fix.
- **A settings screen for the retention.** Another branch builds settings
  in the interface (ADR 30); the value is in the file until then.

## Defaults chosen without asking

Chosen as the recommended default while building this record: 30 days of
retention, settled meaning delivered, merged or dead; uncertain never
pruned; hourly pruning, 1000 at a time; one button per device, the
obvious action, a question for what opens the house; study reviews audited
like the other study writes; the outbox for viewers and operators, never
members.
