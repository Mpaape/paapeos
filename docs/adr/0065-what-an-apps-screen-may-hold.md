# 65. What an app's screen may hold

Date: 2026-12-23. Status: proposed. Amends [ADR 14](0014-app-protocol.md)
(an app's screen holds no command); amended by
[ADR 87](0087-the-screen-language-of-an-app.md) (its point 5, its forms, and
the places it left open).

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
Places, a secret shown once and personal events are added to it by the changes
that bring them; until then the core drops them.

### Forms

**The app says which form and which values; the core writes the form, its field
names and its question.** The app sends the contract's own `form` block. It is
kept when its widget lists `form`, which only one in a section or with a
screen of its own may do, and when its command holds to lines 1 to 3 above, a
required parameter aside: the fields bring those.

1. **The fields are the declared parameters**, in the declared order, without
   the ones the command fixes. The label, the kind, the bounds and whether it
   must be filled in come from the manifest. From the app's field of the same
   name three things are taken, cleaned and cut: the value it is filled with,
   when the parameter takes it; a hint; and the app's own words for a declared
   choice. Anything else in the app's list is dropped. What the app wants fixed
   goes in the command's arguments, where it is checked; there is never a
   hidden field.
2. **A field's name is the core's**: the parameter's, after `p.`. A front end
   has names of its own (`command`, `csrf`, `dry_run`), and a field of an app
   can be none of them. The prefix is taken off in the one place that reads a
   sent form, and a field without it is refused.
3. **Whose and what.** The title starts with the app's name and the button says
   the action's declared label. The question is asked as a button's is, also
   when the app filled in every value. One that names a value the person has
   yet to write is replaced by the one made from the label: what they wrote is
   above it.
4. **No dangerous action has a form.** With `danger = true` the form is dropped:
   a thing that cannot be taken back is asked about a row the person sees.
5. **At most 4 a screen.** The rest are dropped.

Sending one is a call like a button's, and every parameter is checked again.
When one is refused, the core draws the form again as it was, the app's title,
hints and words for the choices included, with what was written and what is wrong
beside each field. When it is on no screen of the app any more, it is drawn from
the declaration. The `error` of an app's block is never shown: an app does not say
what paapeOS refused.

What the app itself refuses is read in the same place. When it answers `failed` to
a form, the form comes back with the app's sentence above its button. The answer may
name the parameter it is about, in `param`: the sentence then stands under that
field. This is an addition within `paapeos-app/1`: an app that does not send it, and
a server that does not know it, work as before. The sentence is outside text,
cleaned and cut like any other, and a `param` that the action does not declare or
the form does not ask for is ignored. An app that did not answer said nothing, so
there is no form to send again: the action may have been carried out.

This asks something of every form, the core's own too: a page takes one
`command` and one `csrf` and refuses a request with a second one, and a form
whose command has a question is sent by the answer to it, not by its button.

What a form cannot do yet is offer a person's own things as options: `choices`
are fixed in the manifest. An app shows those things as rows, each with a
button, and fixes the chosen one in the command.

#### Amendment of 2026-12-31: a field asked for only sometimes, and several of a few

Two things a form could not say made an app ask in two steps, or accept what it
then had to refuse: that a field is only for some answers to another one, and
that a person may choose several of a few.

1. **A parameter may say when it is asked for**: `when`, which names a `choice`
   of the same action, declared before it and with `choices` of its own, and
   some of those choices. The core writes the same on the field
   (`when: { field, is }`), as it writes the rest of the field: an app sends
   none. While the condition does not hold, the field is not shown, the value
   is not sent to the app and `required` does not apply.
2. **The server decides, not the front end.** Whatever arrives for a parameter
   that is not asked for is dropped before anything is checked, and the app
   never receives it. So a front end that does not know `when` shows every
   field and still works, the member is left out of the JSON of a field that
   has none, and a page hides the field with the stylesheet alone, where the
   browser can.
3. **One step and no chain.** The parameter it depends on has no `when` itself,
   and only a `choice` decides: what is shown is then known from one control,
   in every front end, without an order of evaluation.
4. **`many` is several of the declared `choices`**, drawn with the `many`
   field the contract already had. The app receives one text, the chosen ids in
   the declared order with a comma between them, as `"mon,wed,fri"`: the
   parameters of an app stay text, numbers and yes or no, and no list is added
   to `paapeos-app/1`. The core checks each id and puts them in order; with none
   chosen the parameter is absent.

A paapeOS older than 0.28.0 refuses a manifest with either, so such an app
declares `paapeos = ">=0.28.0"`; the server announces `app_field_when` and
`app_field_many`.

## Consequences

- An app for the household is usable where the household is: in the shell, on
  the pages, in the terminal and in the native clients, with no change to any
  of them.
- A table's button says "Remove" and not what it removes: that is in the row's
  other cells and, when the declared question names the parameter, in the
  question.
- A change of a label or a question drops the action's grant until an operator
  grants it again, so what is read on a button was always seen by one.
- A form's hints, and its words for a choice, are the app's. The label, the
  question and the audit log say what is really asked for.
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
