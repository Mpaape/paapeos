# 87. One screen language for apps: places, fields and marks

Date: 2026-12-23. Status: proposed; amended by [ADR 88](0088-one-figure-a-screen.md) (how its pieces are drawn, and
four members of them). Amends [ADR 13](0013-app-manifest.md) (new optional keys),
[ADR 14](0014-app-protocol.md) (two routes that carry bytes, a query, three members of an event),
[ADR 19](0019-screens-are-the-front-end-contract.md) (new members of the contract) and
[ADR 65](0065-what-an-apps-screen-may-hold.md) (its point 5, its forms, and the places it left open). Builds on
[ADR 21](0021-public-contract-and-extension.md), [ADR 22](0022-credentials-and-audience.md),
[ADR 63](0063-what-is-told-without-being-looked-at.md) and
[ADR 67](0067-apps-live-in-repositories-of-their-own.md).

## Context

An app is a program of its own. It sends blocks and paapeOS draws them (ADR 14, 19). ADR 65 let an app's screen
hold buttons and forms of its own declared actions, and left places, pictures and personal events "to the changes
that bring them". ADR 67 says how the contract grows: by a neutral addition any app may use, never a special case.

What an app cannot say today:

- It has one page in practice: what it places in its section. A widget with `placement = "screen"` is reached only
  through the API. A row opens nothing of the app: an `open` cell and a card's `target` are dropped.
- A choice is a list fixed in the manifest and drawn as a drop-down. A day, an amount of money and a measure are
  free text, checked by each app in its own way.
- No byte passes either way: an app cannot be sent a photograph or a file, and has no picture paapeOS serves.
- A chart's axis is instants, printed in UTC. A person's day is not an instant.
- An event tells everybody who subscribed. Nothing can be said to one person.
- A table with a button, and a form, are titled "App: …" also on the app's own page, under the app's name.

Apps that keep a person's own records were drawn for a telephone and for a computer, more than one way each. Every
drawing needs the same pieces. They are decided here once, as one language, so that no app gets a piece of its own.

## Decision

**An app says what a thing is. paapeOS decides how it is drawn on each device, writes every word a person presses,
and carries bytes without keeping them.** The language has three parts: places, fields and marks. It adds to
`paapeos-app/1` and to `manifest_version = 1`; neither gets a new number.

### Rules of every piece

1. **What, never how.** No colour, size, position, address of the server, markup or script comes from an app. An
   icon is a name. A picture is an id. A place is an id.
2. **Additive.** A new member of a block is optional and reads as absent; a new kind has the `Unknown` fallback of
   ADR 21. The manifest is closed (ADR 13): an older paapeOS refuses a manifest with a key or a value it does not
   know, and names it. So an app that uses a new manifest key says `paapeos = ">=0.16.0"`, and one that only sends
   new members is installed by an older paapeOS, which drops them and draws the rest.
3. **Whose words.** What a person presses, and what they are asked, is the manifest's (seen by the operator at
   install) or paapeOS's own, in English, Spanish and Portuguese. The app's words are data: cleaned and cut.
4. **For everybody.** A state is never said by colour alone. Everything that acts is reached with a keyboard and
   has a name a screen reader says. Nothing moves when the system asks for reduced motion.
5. **One person's.** What is built for a person is kept for that person, never reused for another, and never sent
   to a television.

### The front ends

| Front end | What it is here |
|---|---|
| Shell, telephone | The visual shell in a window narrower than 900 pixels: one column, touch. |
| Shell, computer | The same in a window of 900 pixels or more. |
| Classic pages | Drawn whole by the server. They work with scripts off. |
| Terminal | `paapeos` and its interface. |
| Television | **Opens no place of an app in this version.** It is a shared screen, and no piece here was drawn for it. It reads every new member as absent and asks for no picture of an app. |

The measures are the shell's own: a margin of 24, controls 56 high, 12 between two controls, the bar 72 high; on a
computer two columns of 428 with 24 between them.

### Part 1: places

**1.1 The places of an app.** `[app] places = ["today", "year"]`: one to four ids of widgets with
`placement = "screen"`, in order, without repeats. The first is where the app opens. A place is a `Target`:

```json
{ "kind": "app_screen", "app": "bookmarks", "screen": "by_site", "item": null }
```

`screen` is the widget's id. `item` says which thing of a list is meant: at most 64 of `A-Z a-z 0-9 _ . -`,
handed to the app as `GET /paapeos/v1/screens/{screen}?item=`. An answer is kept per person, place, item and
language. Whoever may see the app may open its places (its audience, its section's, a rule of `[access]`); for
anybody else, for an unknown app and for a widget that is no screen, the answer is "not found" in the same words.

An app names its own places and no other: in a card's `target`, an `open` cell, the `then` of a button or form the
core keeps, and the main button (1.3). A target of another app, of a module or of an undeclared screen becomes
plain text. Under its section, the app's card leads to its first place, and a widget with
`placement = "screen"` that is not in `places` is listed as a card after it, which is what the manifest's
reference promised.

The screen of a place says whose it is in its first block, `places`, which only the core writes (one an app
sends is dropped, and no widget lists it):

```json
{ "type": "places", "app": "bookmarks", "name": "Bookmarks", "icon": "apps", "section": "apps",
  "places": [ { "title": "All", "target": { "kind": "app_screen", "app": "bookmarks", "screen": "all", "item": null }, "current": true } ] }
```

A front end takes it out of the flow and draws it as the place's frame: the app's name with the way back, and the
bar.

**The bar** is drawn when there are two places or more. A place's name in it is its widget's title, cut at 16
characters. `paapeos app check` warns of a longer one.

**1.2 A row that opens.** A card whose `target` is a place of its app (style `row` for a list), or an `open` cell.
A place of the bar opens as a place. Any other screen of the app opens as a **detail** of the place under it. Back
goes up exactly one level, and focus returns to the row. At most four views are stacked.

**1.3 The main button.** A block that says only `{"type": "main"}`, directly before a `form`: that form is the
screen's main button. It needs no line in a widget's `blocks`: it is kept wherever `form` is, when the form after
it is. The first is the screen's; a second is dropped and its form stands in place, as any form. The form is one
of ADR 65 (an action of the app, never one with
`danger`), or, **only as the main button**, a form without fields whose command is `open` with a place of the app:
it then says that place's title. Without fields it is the button alone. With one field that is a photograph or a
file (2.4), pressing it asks the device for the picture and sends the form.

**1.4 Two columns.** No key. On a computer, a place whose rows open details is drawn as the list and, beside it,
the detail: the first row that opens one is opened when the place is. A place without such rows has its blocks in
two balanced columns, a block never split, a `hero` across both.

**1.5 The reader's theme, and whose screen it is.** A place is drawn with the reader's own theme and wallpaper.
The app's name stands over the place, with the way back. So, inside a place of the app, a table with a button and
a form keep the title the app gave them: the "App:" of ADR 65 (point 5, and point 3 of its forms) is written only
where an app's block stands among the core's own, in a section or on a module's page. The question of a button
keeps the app's name everywhere.

| Piece | Shell, telephone | Shell, computer | Classic pages | Terminal |
|---|---|---|---|---|
| Places | The app's icon opens its first place, which fills the screen. The bar is at the foot. | The app's window. The bar is on the line of the place's heading. | `GET /apps/{id}/screens/{widget}[?item=]`. The bar is a list of links under the app's name; a link leads back to the section. | The places are one line under the title; `1` to `4` open them. `paapeos open` takes the target. |
| Detail | A sheet from below, over the list. Back, the close button, a pull down or Esc closes it. | A panel beside the list. The row stays marked. Esc closes it. | A page of its own, with a link back to the list. | It takes the panel's place; Esc goes back. |
| Main button | Above the bar, the width of the content. It stands above the keyboard while one is open, and clear of the device's own gesture area. | At the end of the first column. It stays in view while the column scrolls. | Where the form stands, held at the foot of the window by the style sheet. | The first line under the title: Enter runs it, or it prints the `paapeos actions run` that asks the same when it has fields. |
| Two columns | One column. | As 1.4. | Two balanced columns by the style sheet; a detail is a page. | One column. |
| Theme | The reader's. | The reader's. | The reader's, as every page ([ADR 86](0086-signing-in-without-a-token.md)). | The terminal's own. |

Reader and keyboard: the bar is a navigation named "Screens of {app}", its current place marked
(`aria-current`) and underlined, each place a link. A sheet is a dialog named by its title that holds focus; what
is under it cannot be reached until it closes. A panel is a region named by its title and holds nothing captive.
The main button is reached after the place's blocks and before the bar, where it is drawn.

### Part 2: fields

A form's fields are still the declared parameters, written by the core (ADR 65). New parameter types, and their
keys in `[[actions.params]]`:

| `type` | Keys | Value in `params` | Field |
|---|---|---|---|
| `choice` | `options = "app"` in place of `choices` | one of the values the app offered | 2.1 |
| `date` | `from`, `to` | `"2027-01-31"` | 2.2 |
| `decimal` | `from`, `to`, `places` (0 to 6, 2 when absent), `step`, `unit` (1 to 16 characters) | `"70.2"`: text, a dot, never a JSON number | 2.3 |
| `amount` | `currency` (three capital letters, required), `from`, `to`, `places` | `"1234.50"` | 2.3 |
| `photo` | `max_megabytes` (1 to 16, 8 when absent) | the handle the app gave | 2.4 |
| `file` | `kinds` (of `image`, `pdf`, `text`; required), `max_megabytes` | the handle the app gave | 2.4 |

**2.1 A choice.** In every form, the core's own too, a choice of at most eight options whose words are at most 24
characters each is drawn as buttons, one pressed at a time; a longer one stays a list. With `options = "app"` the
options are the ones the app sends in its form's field: at most 32, a value of at most 64 of `A-Z a-z 0-9 _ . -`,
words of at most 60 bytes. The core checks the value's form; the app, which knows whose things they are, refuses
one that is not the person's. A `confirm` may not name such a parameter: its value is an id, not words.

**2.2 A date.** A calendar day, `YYYY-MM-DD`, that exists. It has no hour and no zone: the app decides whose day
it is.

**2.3 A number that is exact.** At most 12 digits before the mark and `places` after it, compared as whole
numbers, never as floating point. A person may write a comma or a dot as the mark; the app gets a dot. A second
mark, or a thousands mark, is refused with a sentence. An `amount` is a decimal shown with its currency: `R$`,
`US$` and `€` for `BRL`, `USD` and `EUR`, the code for any other. **A ruler**: a `decimal` with `from`, `to` and
`step`, at most 5 000 steps apart, whose form the app filled with a value (the last one), may be set by sliding a
ruler that starts at that value. The ruler sets the field; the form's button sends it.

**2.4 A photograph or a file, sent to an app.** At most one such parameter an action.

| | Rule |
|---|---|
| Who may | A person who is signed in and whom the action admits (ADR 22, 65). Never nobody, never a program without its person's `apps` grant (ADR 52). |
| Kind | Told by the first 512 bytes, never by the name or the type the device claims. `image` is JPEG, PNG or WebP. `pdf` is PDF. `text` is none of those, no archive, no program, and holds no NUL. Anything else is refused before a byte reaches the app. A `photo` takes `image`. |
| Size | `max_megabytes`, 16 at most. The length is checked before and while it is read. |
| Memory | paapeOS holds one piece of at most 256 KiB at a time. One file at a time for a person, four for the server, 30 an hour for a person and an app. |
| Kept | **Nothing**: no byte, no name, no sum and no handle is written by paapeOS, in a store, a log or a cache. The bytes go as the device made them, with what a camera wrote in them. The file's name is not sent. |
| Audit | That a file was sent: who, to which app and action, its kind and size, how it ended. For a personal action only what ADR 22 keeps of one: who, the app, when, how it ended. |
| To the app | `POST /paapeos/v1/files/{action}/{param}`: the bytes as the body, the type the core found, the length when the device gave it, and the person's key. It answers `{"file": "<handle>"}`: at most 128 of `A-Z a-z 0-9 _ . -`, its own name for what it now holds. The form is then sent with the handle as the field's value. An app drops what no action claimed within an hour. |

**2.5 A picture an app shows.** A card may name one: `"picture": {"id": "cover-7", "alt": "The cover", "private": false}`.
The core writes the address, never the app. It asks the app at `GET /paapeos/v1/pictures/{id}` with the key of the
person who looks, and serves at most 2 MiB of JPEG, PNG or WebP, told by its bytes, with `no-store`, `nosniff`,
a policy that runs nothing, and no use from another site. It is asked again for every person and kept for none.
Never a PDF, an SVG or a page: nothing an app shows can run. At most 12 a screen, eight at a time for the server.
`private` says that others in the room should not see it: it is drawn covered until the person asks, and a front
end that does not know the word draws no picture at all.

| Piece | Shell, telephone and computer | Classic pages | Terminal |
|---|---|---|---|
| Choice as buttons | A group of buttons, two to a row on a telephone. | Radio inputs drawn as buttons, in a `fieldset`. | Unchanged: the values are listed by `paapeos actions`. |
| Date | The device's own date control. | `input type="date"`. | Text, `YYYY-MM-DD`. |
| Decimal, amount | A field with the decimal keyboard, its unit or currency beside it. | The same input. | Text with a dot. |
| Ruler | The ruler, with "Type the value" beside it. | The field alone. | Text. |
| Photograph, file | "Take a photograph" and "Choose a picture", or "Choose a file"; then its state in words. Sent with `PUT /api/v1/files/sent`. | A file input in a form sent as `multipart/form-data`. | `paapeos actions run … --file param=path`. |
| Picture | Drawn in the card. A private one is a cover with its words and "Show". | The same; "Show" is a link that draws the page with that one uncovered. | Its words, never the picture. |

Reader and keyboard: the buttons of a choice are one radio group named by the field's label; arrows move, space
chooses. The ruler is a slider that says its value with its unit; arrows move one step, Page Up and Page Down ten,
Home and End go to the bounds. A file's state ("Sending the file.", "File received.") is announced. A cover is a
button named "Covered picture: {alt}".

### Part 3: marks

**3.1 On a row.** Four optional members of a card:

| Member | What it is | Drawn |
|---|---|---|
| `icon` | A name of the front end's own set (ADR 13, point 5). | Before the title. An unknown name is the neutral shape. |
| `mark` | The state of something a person does: `todo`, `done`, `active` or `waiting`. | Before the title, in place of the icon, as a shape and a tone; its name is paapeOS's. |
| `value` | The row's number or word, at most 48 bytes. | At the end of the row. |
| `picture` | 2.5. | |

Progress is the card's first `meter`, which exists: on a row it is a line under the words, named by its `label`.
A thing that degraded, stopped or has no data is said with the card's `status`, which exists. **A thing in order
says nothing:** an app sends no status for it.

**3.2 A board of days.** A block, `days` (a widget lists it in `blocks`):

```json
{ "type": "days", "title": "Last four weeks", "note": null, "first": "2027-04-12",
  "series": [ { "label": "Walk", "days": ["done", "rest", "none", "done"] } ], "summary": "" }
```

A day is `done`, `rest` or `none` (nothing said); any other word reads as `none`. There is no word for a day
missed: what was not said was not said. One series is drawn as weeks, Monday first, at most 92 days. Two to eight
series are one line each, at most seven days. The three differ by shape as well as tone: full, a line through,
an outline. The server writes `summary` when it is empty ("18 of 28 days done, 4 of rest, 6 without a record.") and
a front end always shows it.

**3.3 A chart's axis in days.** A `chart` may carry `"axis": {"every": "day", "first": "2027-01-01"}`, with
`every` one of `day`, `week`, `month`. Its points are then calendar periods the app names. No instant, no zone
and no UTC is in it: they are the person's days because the app, which keeps them, says so. The server writes
`axis.labels` in the reader's language (one for each point up to 14 points, else the first and the last) and
rewrites `start` and `step` so that a front end which does not know `axis` prints dates that fall in the right
day or month.

**3.4 A notice for one user.** An event may carry `person` (the key the app was told for that person), `screen`
and `item` (a place of the app). Then:

- it is never published, logged or shown to a subscriber, and no operator reads its text on any route;
- it reaches that person's notifications only when they turned "Notices for me" on for that app, themselves, on
  their notifications screen; it is off until then, and the app gets the same answer either way;
- an unknown key, a person who left or one who may no longer see the app: dropped and counted;
- whatever leaves the server (a message to a telephone, a mail) says the app's name and the event's declared title
  and nothing else: the app's text is read inside paapeOS;
- the whole notice leads to the place. There is no button in a notice;
- at most 20 a day for a person and an app. Beyond that they are dropped and the operators are told the app is
  noisy, without any of its text.

| Piece | Shell | Classic pages | Terminal |
|---|---|---|---|
| Icon, mark, value | As the table of 3.1. | The mark as its word before the title; no icon; the value at the end. | The mark as `○ ● ◉ ◌` with its word; the value at the end of the line. |
| Progress | A line under the row's words. | A bar, as a card's meter is today. | A bar with its percentage. |
| Board of days | A grid, not focusable, with its key and the summary. | A table of seven columns, each cell holding its word, and the summary. | `■ ▬ □`, seven to a line, and the summary. |
| Axis | The labels under the plot. | The same, in the server's SVG. | The first and the last label under the line. |
| Notice | In the person's list; it opens the place. | On `/notifications`. | In the list of the person's notifications. |

Reader and keyboard: a mark is said by its name before the row's title. A row that opens is one link or button,
at least 56 high. The board is one picture named by its summary, and nothing in it takes focus. The labels of an
axis are text. A notice is one link.

### Limits

| What | Limit |
|---|---|
| Places in the bar; a name in it | 4; 16 characters |
| `item`; views stacked | 64 bytes; 4 |
| Main buttons a screen | 1 |
| A choice as buttons; options from an app | 8 options of 24 characters; 32 options |
| A decimal or an amount | 12 digits before the mark, 6 after |
| A ruler | 5 000 steps |
| A file sent | 16 MiB; one parameter an action; one at a time a person, four the server; 30 an hour |
| A picture shown | 2 MiB; 12 a screen; `alt` of 120 bytes |
| A row's `value`; an icon's name | 48 bytes; 32 |
| A board of days | 8 series; 92 days for one, 7 for several |
| Personal notices | 20 a day for a person and an app; text of 500 characters |

### What an older paapeOS, and an older front end, does

| Piece | Where it is said | Older paapeOS (0.15) | Older front end of a new server |
|---|---|---|---|
| `app.places`, the new parameter types and keys, the block `days` | Manifest | Refuses the manifest, naming the key: the app says `paapeos = ">=0.16.0"`. | |
| A target of the app's own | Block | Plain text, as today. | Plain text for a target it does not know. |
| `main` | Block | Dropped: the form stands in place. | Draws nothing for it: the form stands in place. |
| `places` | Block, the core's | | Draws nothing for it: the place is read, without its bar. |
| `icon`, `mark`, `value` | Block | Dropped: title, subtitle, status and meters are drawn. An app that is unreadable without them says `>=0.16.0`. | The same. |
| `picture` | Block | Dropped. | Draws it by `image` when it is not private; a private one not at all. |
| `axis` | Block | Dropped: the chart is drawn by the `start` and `step` the app sent. | Prints the dates the server rewrote. |
| `person` of an event | Protocol | **Would publish it to subscribers.** An app sends `person` only to a server that says `X-Paapeos-Version` 0.16.0 or newer; the kit refuses to do otherwise. | |

The server says what it has in `GET /api/v1/version`: `app_places`, `app_fields`, `app_marks`.

### Words

Every sentence below is paapeOS's own, in `locales/`.

| For | English | Spanish | Portuguese |
|---|---|---|---|
| The bar's name | Screens of {app} | Pantallas de {app} | Telas de {app} |
| Marks | To do · Done · Active · Waiting | Pendiente · Hecho · Activo · En espera | A fazer · Feito · Ativo · Aguardando |
| Days | Done · Rest · No record | Hecho · Descanso · Sin registro | Feito · Folga · Sem registro |
| A board in words | {done} of {days} days done, {rest} of rest, {none} without a record. | {done} de {days} días hechos, {rest} de descanso, {none} sin registro. | {done} de {days} dias feitos, {rest} de folga, {none} sem registro. |
| A date that does not exist | Write a date that exists, such as 2027-01-31. | Escriba una fecha que exista, por ejemplo 2027-01-31. | Escreva uma data que exista, por exemplo 2027-01-31. |
| A date out of bounds | Choose a date from {from} to {to}. | Elija una fecha entre {from} y {to}. | Escolha uma data entre {from} e {to}. |
| Too many decimals | Write a number with at most {places} digits after the decimal mark. | Escriba un número con {places} decimales como máximo. | Escreva um número com até {places} algarismos depois da vírgula. |
| A thousands mark | Write the number without a thousands mark. | Escriba el número sin separador de miles. | Escreva o número sem separador de milhar. |
| Off the step | Use steps of {step}. | Use intervalos de {step}. | Use intervalos de {step}. |
| Beside the ruler | Type the value | Escribir el valor | Digitar o valor |
| A photograph | Take a photograph · Choose a picture | Tomar una fotografía · Elegir una imagen | Tirar uma fotografia · Escolher uma imagem |
| A file | Choose a file · Remove the file | Elegir un archivo · Quitar el archivo | Escolher um arquivo · Remover o arquivo |
| Its state | Sending the file. · File received. · The file was not sent. | Enviando el archivo. · Archivo recibido. · El archivo no se envió. | Enviando o arquivo. · Arquivo recebido. · O arquivo não foi enviado. |
| A kind refused | This file is not accepted. Accepted: {kinds}. | Este archivo no se acepta. Se aceptan: {kinds}. | Este arquivo não é aceito. Aceitos: {kinds}. |
| The kinds | picture · PDF · text file | imagen · PDF · archivo de texto | imagem · PDF · arquivo de texto |
| Too large | The file is larger than {max} MB. | El archivo supera los {max} MB. | O arquivo tem mais de {max} MB. |
| One at a time | Another file is being sent. Wait for it to end. | Se está enviando otro archivo. Espere a que termine. | Outro arquivo está sendo enviado. Aguarde o término. |
| Too many | {max} files were sent in the last hour. Try again later. | Se enviaron {max} archivos en la última hora. Inténtelo más tarde. | {max} arquivos foram enviados na última hora. Tente mais tarde. |
| At install, beside the action | Receives a picture or a file of up to {max} MB. | Recibe una imagen o un archivo de hasta {max} MB. | Recebe uma imagem ou um arquivo de até {max} MB. |
| A private picture | Covered picture · Show · Cover | Imagen cubierta · Mostrar · Cubrir | Imagem coberta · Mostrar · Cobrir |
| A picture that failed | The picture could not be read. | No se pudo leer la imagen. | Não foi possível ler a imagem. |
| A person's choices | News of this app · Notices for me | Novedades de esta aplicación · Avisos para mí | Novidades deste aplicativo · Avisos para mim |
| What leaves the server | {app}: {title} · Open paapeOS to read it. | {app}: {title} · Abra paapeOS para leerlo. | {app}: {title} · Abra o paapeOS para ler. |
| A noisy app | {app} sent more than {max} personal notices to one user today. The others were dropped. | {app} envió hoy más de {max} avisos personales a un usuario. Los demás se descartaron. | {app} enviou hoje mais de {max} avisos pessoais a um usuário. Os demais foram descartados. |

Short names of the days of the week and of the months are added for the axis of 3.3.

### Left out, because it cannot yet be made well for all

- **Sending on release of the ruler.** A slip of a finger would record a value, and a keyboard has no release. One
  press of the main button sends it.
- **A document an app gives back** (the original of what was sent). A PDF can run script, and where a telephone
  keeps a personal document it downloaded is not decided. Pictures only.
- **A file's name, a second file in one action, archives, office documents, video and sound.**
- **Taking what a camera wrote out of a photograph** (its place and hour). paapeOS would have to decode and write
  the picture again. An app says in its own page what it keeps.
- **A word for a missed day, a streak or a score** on the board of days.
- **"Today" and "four weeks ago" on an axis.** They need the reader's zone, which the server does not know until
  it has one, which is a later record on date and region. Dates are written whole.
- **The first day of the week by region.** Monday, until the same record.
- **A place of an app on a television**, and anything personal there.
- **A second line under a headline.** A `hero` has its `eyebrow` and its `facts`.
- **A button inside a notice**, a quiet period of one's own, and a notice to several named people.
- **An app's own icon, colour or font.** By rule 1, not for lack of time.
- **A figure that passes from one app to another.** It needs consent by name, which is another record.

## Consequences

- An app for a person's own records can be built with the kit alone: several screens, rows that open, one button
  under the thumb, exact numbers, a photograph in and a picture out, and a notice nobody else reads.
- Two things change for an app written for 0.15.0, both in how it is drawn: a choice of up to eight options is
  buttons, and a screen of its own (`placement = "screen"`) is now a page, listed under its section, without
  "App:" in its titles. Its manifest, its answers and its grants are read as before.
- The core's own forms change with 2.1: a short choice is buttons everywhere.
- paapeOS now passes bytes it did not make. It never keeps them, and the limits above bound what a call can cost:
  about 1 MiB of memory for files and 16 MiB for pictures at the worst moment.
- A picture is asked of the app each time it is looked at. That is the price of keeping none.
- An app must keep, and one day drop, what it was sent. paapeOS cannot do it for it, and a person who removes an
  app must be told by that app what stays on its disk.
- The set of icons becomes part of what apps rely on: a name is never removed, only added.
- The television shows none of it, and a person who wants their records there cannot have them yet.

## Alternatives

- **A web view of the app inside paapeOS.** Any look at once, and the end of every promise: the app's own markup
  and script in the reader's session, nothing for the terminal, no words of the operator's on a button.
- **Layout hints from the app** ("sheet", "two columns", "buttons"). Each is a look, and the next device would need
  another. The same is decided here from what the thing is: a detail, a list with details, a short choice.
- **A new block for a list of rows.** Every older paapeOS would refuse the manifest and every older front end would
  draw nothing. A card of style `row` is already a row; it lacked four members.
- **The main button as a member of the screen.** A front end that does not know it would lose the one thing the
  screen is for. A form with a mark before it is still a form to it.
- **A new member of `form`, or of the screen, for the mark and the frame.** Every program that builds one in Rust,
  the kit's users among them, would stop compiling for a member most never set. A block of its own costs nobody
  anything. A card is built from its defaults, so it takes its four members; a chart is built by one function.
- **paapeOS keeps the files** and hands apps a reference. One place to copy and to clear, and paapeOS would hold
  every person's photographs and statements, in its state file, for every app, for ever.
- **The file inside the action's JSON**, as text. A third larger, whole in memory twice, and in the way of every
  log that prints a body.
- **A chart in the server's zone.** There is no zone yet, and with one the days would be the server's, not the
  person's.
- **Personal notices by subscription**, as events are. A subscription is to a topic, and what is published to a
  topic is in the log that operators read. A notice for one person is for no topic and in no log.
