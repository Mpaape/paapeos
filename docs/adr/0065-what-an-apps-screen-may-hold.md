# 65. What an app's screen may hold

Date: 2026-12-23. Status: proposed. Amends [ADR 14](0014-app-protocol.md)
(an app's screen holds no command).

## Context

An app's screen was data only: everything in it that could act was dropped,
and [ADR 14](0014-app-protocol.md) left buttons out of the first version of
the protocol. An app's declared actions ran from the command line, the API and
MCP, so a person reading a list on a telephone could not tick, remove or pay
anything in it ([#130](https://github.com/Mpaape/paapeos/issues/130)).

Two things that a button needs exist since then. The core knows for which
person a screen is built, and tells the app
([ADR 14](0014-app-protocol.md#who-the-person-is)); and an action may be
declared for the household, with one answer to who may run it and what is
asked first ([ADR 22](0022-credentials-and-audience.md)). The block contract
has the rest: a `command` cell with a `call`, drawn by every front end
([ADR 19](0019-screens-are-the-front-end-contract.md)).

What must not be lost is that a person can trust a button. An app is written
by somebody else. Its button could say "Details" and remove something, ask
nothing, name an action of the core, or sit in a table that looks like the
system's.

## Decision

**An app may name its own declared actions, and nothing else. The words on a
button and its question are the ones the operator saw at install. A person can
always tell an app's button from the system's.**

There is no new wire type: the app sends the contract's own `command` cell,
and the core keeps it only when every line here holds.

1. **Whose action.** The command is a `call` whose id is
   `app.<this app>.<an action of its manifest>`. An action of the core, another
   app's, or one that was never declared is dropped.
2. **For whom.** The caller the screen is built for may run the action now, by
   the same function that decides when it is pressed: the app is enabled and
   was granted the action, and the caller's role, the audiences and the rules
   of `[access]` admit them. A screen built for nobody has no button.
3. **With what.** Each argument is a declared parameter, of its type and within
   its bounds, and no required one is missing. So an argument is never a list
   nor an object. A text with a character that cannot be seen drops the button:
   cleaning the text could make it name another thing.
4. **What it says.** The core writes the button again: the label is the one the
   action declares, in the reader's language, whatever the app sent. The
   question is the core's too: the declared one, with its placeholders filled,
   or one made from the label, after the app's name ("Bookmarks: Remove
   Docs?"). Only a personal action of the household that can be undone asks
   nothing. Where to go afterwards is not the app's to say.
5. **Whose it says it is.** A table that keeps a button has the app's name in
   front of its title ("Bookmarks: Addresses"), wherever it is shown: on the
   app's own screen, in a section or on the page of a module, among the core's
   own blocks.
6. **How many.** At most 64 buttons a screen; the rest are dropped.

A dropped button leaves an empty cell, and the rest of the screen stands. The
app's author learns why from `paapeos app check`, which reads each screen as a
person would and applies the same rules.

Pressing a button is a command like any other: the front end sends it to the
catalog, the use case checks everything again and audits it, and the screens
kept for that app are forgotten. Every press is a call of its own, with its own
`request_id`. The core does not know that two presses are one, so what must
happen once carries a token of the app's in its arguments.

What an answer is kept under ([ADR 14](0014-app-protocol.md)) has one more
part: what a rule of `[access]` says of the app for the caller. A device may be
ruled apart from its person, and must not be shown the person's buttons.

This record is where what an app's screen may hold is decided. A `chart` block
is data, and is kept and cleaned as the other blocks are
([ADR 19](0019-screens-are-the-front-end-contract.md#a-chart-block-issue-130)).
Forms, places, a secret shown once and personal events are added to it by the
changes that bring them; until then the core drops them. A `form` block is
still dropped.

## Consequences

- An app for the household is usable where the household is: in the shell, on
  the pages, in the terminal and in the native clients, with no change to any
  of them.
- A table's button says "Remove" and not what it removes: that is in the row's
  other cells and, when the declared question names the parameter, in the
  question.
- A change of a label or a question drops the action's grant until an operator
  grants it again, so what is read on a button was always seen by one.
- An app that lies in its data still can: a row may say one thing and its
  button's argument name another. The question shows the argument when the
  manifest's `confirm` names it; an operator who installs an app should prefer
  one that does.

## Alternatives

- **A new kind of cell for apps.** Every front end would need to learn it, to
  draw what it already draws.
- **Letting an app send any command, checked when it is pressed.** The check
  would hold, and the app would put the core's own buttons on a screen, with
  its own words, for an operator to press.
- **Letting an app write the label and the question.** The grant would mean
  little: the operator agreed to "Remove", and the person would read "Details".
- **Drawing the actions from the manifest alone**, as a list beside the
  screen. The person would have to type which row they mean.
