# 88. One figure a screen: the server reads what a screen holds and draws it

Date: 2026-12-24. Status: proposed; amended by [ADR 92](0092-one-place-each.md). Amends [ADR 19](0019-screens-are-the-front-end-contract.md) (one new block, four
optional members) and [ADR 87](0087-the-screen-language-of-an-app.md) (how its pieces are drawn). Builds on
[ADR 21](0021-public-contract-and-extension.md), [ADR 63](0063-what-is-told-without-being-looked-at.md),
[ADR 65](0065-what-an-apps-screen-may-hold.md) and [ADR 66](0066-modules-are-neutral-apis.md).

## Context

Inside paapeOS every screen is a table, a card or a paragraph. A person must read to learn whether the machines are
well, and reads the same shape on every screen. The home, which is a picture, is the one screen people like. The owner
asked for an operating system that is seen: little on a screen, one question each, sober words, the approved night
city kept.

A screen is blocks (ADR 19). A block says what a thing is; a front end decides how it is drawn. That rule is what lets
a telephone, a computer, a classic page, a terminal and a television show the same screen, and what lets an app be
drawn without sending a look (ADR 87). A figure must not break it: if a module or an app could say "draw a dial", the
next device would need another word.

Some figures need what a table of words cannot carry: which machine a path leads to, how long a failure lasted, what a
limit is.

## Decision

**Every screen has at most one figure. The server decides which, from what the screen holds, and says it as data. Each
front end draws that data in its own material: SVG, cells, or not at all.**

1. **A figure is data.** No colour, size, position or markup is in it. It says a kind of thing (things against their
   limits; a whole and its parts; a day and what failed in it) and the numbers.
2. **Only the core writes it.** A module's use case builds its figure with its screen. For an app, the core reads the
   app's own pieces into a figure (the table below). A `figure` an app sends is dropped, as `places` is.
3. **The pieces stay.** The blocks of the screen follow the figure unchanged: they are the list, one step behind it. A
   front end that does not know `figure` draws the screen as it does today.
4. **A state is a shape.** In order is silence. Attention is a hatch and "!", stopped is a cut and "×", no reading is
   hollow and dashed. Colour comes second and is never alone (ADR 87, rule 4).
5. **The figure never waits.** It is whole with the present reading. A mark that needs a stored series (the value a
   day before, the level a month ago) is drawn when the series exists and left out when it does not. A reading older
   than two of its periods is "no reading".

6. **A place always opens as its figure.** With nothing to show it is hollow: its outline, dashed, a sentence that says
   what is missing, and the one action that changes it. When what it reads from does not answer, the same outline has
   the cut and the "×", and the sentence says which thing does not answer, in the reader's words; what the program
   itself answered is one step behind. While it is read, the outline has an arc that moves. A failure is said once.

### The block

Directly after `places` when there is one, else first:

```json
{ "type": "figure", "summary": "2 of 5 machines out of their limits: gama, delta.",
  "figure": { "kind": "gauges", "measures": ["Processor", "Memory", "Disk"],
              "things": [ { "name": "gama", "state": "degraded", "target": { "kind": "module", "module": "infra" },
                            "values": [ { "percent": 57, "limit": 90 }, { "percent": 94, "limit": 85 }, { "percent": 63, "limit": 90 } ] } ] } }
```

`summary` is the figure in words, in the reader's language, written by the server and always shown to who cannot see
the figure. `state` is the `Health` of ADR 19; absent means in order. A `target` is where the part leads.

| `kind` | What it is | Members |
|---|---|---|
| `gauges` | Things, each with the same few measures against a limit | `measures` (1 to 4 names); `things`: `name`, `state`, `target`, `values` (`percent`, `limit`; null where not read) |
| `load` | One measure of one thing, and what fills it or how it went | `measure`, `unit`, `percent`, `limit`, `before`; `parts` (`name`, `share`, `value`, `state`, `target`) or `history` (`every` in seconds, `points`, `full_in` periods when it is a store that fills); `others` (the measures one may choose: `id`, `name`, `percent`, `limit`) |
| `links` | Things joined by paths that carry something | `nodes` (`id`, `name`, `role`: `outside`, `router`, `resolver`, `machine`, `service`; `count`; `state`); `links` (`from`, `to`, `rate`, `state`); `received`, `sent` (the last hour, a point a minute); `disagree` (ids of resolvers that answer differently) |
| `store` | Pools of room, and the devices under them | `pools` (`name`, `capacity`, `parts`: `name`, `bytes`; `limit`; `before`; `state`); `devices` grouped by `machine` (`state`, `life` 0 to 1) |
| `day` | A period, and what failed in it | `now`, `since` (from when anything is known of it), `program` (whose day it is, when it is of one program: its mark), `slots` (96 values or null), `spans` (`name`, `from`, `to` or null while it lasts, `solved`, `target`) |
| `reach` | Things by how far they can be reached | `things` (`name`, `reach`: `server`, `network`, `vpn`, `outside`; `within`: the reach declared, when what answers goes beyond it; `declared`; `measured`; `target`); `refused` (counts by direction, or empty) |
| `playing` | A title in play, and what arrives | `title`, `picture`, `where`, `position` 0 to 1, `left` in minutes; `arriving` (`title`, `picture`, `share`, `target`) |
| `phase` | How much of a set is behind | `total`, `behind`, `urgent`; `job` (`name`, `steps`, `at`, `failed`) |
| `tasks` | Things a person does today | `tasks` (`name`, `share`, `value`, `mark`); `week` (seven days, each the shares of that day, or null) |
| `trace` | A value over days, against a plan or within a range | `points`, `plan`, `range`, `target`, `days` (a second series as bars), `whole`, `axis` (ADR 87, 3.3), `named` (index and word), `over` (a name past its own limit) |
| `workers` | Agents, and the job each has in hand | `workers` (`name`, `state`, `step`, `steps`, `waits`, `note`: what it is there for, `value`: how it is in words, `opens`: its row leads to its own pages) |
| `queue` | What a pool is committed to | `capacity`, `running` (`name`, `amount`), `waiting`, `done`, `failed`, `providers` (`name`, `amount`, `free`: what may still be given out, `accepting`) |
| `decks` | Sets of things due, and how far each was done | `decks` (`name`, `due`, `done`), `ahead` (counts for the next days) |
| `board` | Things by the steps that what they hold is in, and what of it waits for somebody | `steps` (3 to 5 names, the last one the end); `things` (`name`, `note`, `counts`: one a step, `waiting`, `failing`, `state`, `target`) |

A kind a front end does not know is `Unknown` (ADR 21): it draws no figure and the blocks that follow.

### Four members added to pieces that exist

| Where | Member | Means | Read by an older front end as |
|---|---|---|---|
| a `meter` (a card's, a cell's) | `limit` | the percent from which it asks for attention | absent: no mark |
| a `meter` | `usual` | two percents: where it usually is | absent |
| a series of a `chart` | `kind`: `measured`, `plan` or `estimate` | what the series is; a plan is drawn dotted, an estimate dashed | a line |
| a `chart` | `range` | two values: where the measure usually is | absent |
| a `chart` | `named` | up to three of its points with a word each (`at`, `text` of at most 16 characters): what happened there | absent |

All optional, left out of the JSON when absent. They say what a thing is, never how it looks.

### What the core makes of an app's pieces

In order, the first that fits; at most one figure a screen.

| The screen holds | Figure |
|---|---|
| `cards` of style `row`, 1 to 8, each with a `mark` | `tasks`; a `days` block of one series directly after is its `week` |
| a `chart` of lines with an `axis` in days and a series of `kind` `plan`, more than one value | `trace` with `plan`; a `chart` of bars with the same axis directly after is its `days`; the first row after them whose `meter` is past its `limit` is its `over` |
| a `chart` of lines with an `axis` in days and a `range` | `trace` with `range`; a `plan` series of one value is its `target` |
| `cards` of style `panel`, exactly one card with exactly one `meter` | `store` with one pool |
| a card with a `picture` and a `meter`, before `cards` of style `poster` | `playing` |
| anything else | no figure: the blocks are the screen, drawn as rows |

`hero` is the answer of the screen everywhere: its first fact is the value, its headline the sentence, its eyebrow the
note. `main` and its form (ADR 87, 1.3) are the one action; a form whose one field is a ruler stands under a `trace`
as its control. A button that opens the pages of a program is a card with nothing but its `action` after a `main`.

Three kinds have their list in sight, since it is the place itself: under the figure or beside it what was added lately
(`playing`) and the repositories (`trace` of `days` alone), and under the answer what waits (`board`) and what the
services say (`playing`). The rows that lead to the lanes of a board are not drawn beside it again.

What an app has when it is not begun, one notice of tone `empty` and one form, is drawn as a place with nothing in it: a
hollow disc, the notice as its sentence, and the form behind its button, whether or not the app wrote `main`. A form
opened that way shows what is `required` and its first choice; the others are folded under one line.

### The front ends

| Front end | The figure | The list |
|---|---|---|
| Shell, telephone | SVG written by the server (`GET /shell/figure?…`, the same screen as the API gives), in a box of 390 by 476 units; one small script moves it from one drawing to the next | a sheet from the foot |
| Shell, computer | the same SVG, larger, or its wide form of 824 by 680 units | open, beside the figure |
| Classic pages | the same SVG inside the page; it does not move | the blocks under it, as today |
| Terminal | cells: blocks and braille; `×`, `▲`, `┄` | one key behind |
| Television | none in this version; it keeps the marks | |

The server's SVG has no script, no `style` attribute, no address outside the server. A part that acts is a real
control over the drawing: a button or a slider with a name.

### Limits

| What | Limit |
|---|---|
| Figures a screen | 1 |
| `summary` | 240 bytes |
| Things of `gauges`; parts of `load`; nodes of `links` | 60 (above 8, one measure each); 12 and "others"; 12, equals as one with a count |
| Pools of `store`; devices | 4 and the rest in the list; 64 |
| `slots` of `day`; spans | 96; 24 |
| Things of `reach`; tasks of `tasks`; workers | 60; 8; 6 |
| Things of `board`; steps; a note | 12; 5; 48 bytes |
| Points of `trace`; of `history` | 92; 96 |
| A figure as SVG | 12 KB, 150 elements; `map` and `board`, one thing after another, 32 KB |
| Drawing one, on the server | 1 millisecond; 5 for the parts of `load`, remembered by their values |

### Words

paapeOS's own, in `locales/`, in English, Spanish and Portuguese. The names of the kinds are never shown.

| For | English | Spanish | Portuguese |
|---|---|---|---|
| The marks | Needs attention · Stopped · No reading · Solved | Requiere atención · Detenido · Sin lectura · Resuelto | Pede atenção · Parado · Sem leitura · Resolvido |
| On a line | plan · estimate · before · now | previsto · estimación · antes · ahora | previsto · estimativa · antes · agora |
| Stale | No reading since {time}. | Sin lectura desde las {time}. | Sem leitura desde {time}. |
| The list | {n} {things}, open the list | {n} {things}, abrir la lista | {n} {things}, abrir a lista |
| More | {n} more need attention | {n} más requieren atención | Mais {n} pedem atenção |
| The state | State of the system: {stopped} stopped, {attention} need attention, {fine} in order · State of the system: all in order | Estado del sistema: {stopped} detenidos, {attention} requieren atención, {fine} en orden · Estado del sistema: todo en orden | Estado do sistema: {stopped} parados, {attention} pedem atenção, {fine} em ordem · Estado do sistema: tudo em ordem |

### Left out

- **A figure on the television**, and any figure in a notice.
- **A figure an app names.** An app that needs one says what its things are with the pieces of ADR 87.
- **A second figure, a figure beside a figure, a widget of a figure on the home.** The home has its ring and the small
  dials of its apps.
- **Sound, vibration, and motion at rest.**
- **A theme of figures.** The moon is the approved picture's; a wallpaper of the reader's own keeps the same figures.

## Consequences

- A module's use case now builds a figure beside its blocks. It costs each module one function and its tests.
- The shell asks the server for a drawing where it drew blocks itself. The painters are Rust, tested as text, and one
  for all web front ends; the script only moves what was drawn.
- Two drawings of the same kind must have the same structure, or the passage between them is a fade. That is a rule
  the painters' tests hold.
- The terminal and the classic pages get every figure, in their own material, from the same data.
- Four optional members are added to pieces apps use. An app written for 0.16.0 is drawn as before, and gets a
  figure when its screen fits the table.
- Series must be collected and kept for some marks. Until they are, those marks are absent and nothing else changes.
- The contract of ADR 19 has thirteen new shapes to keep. A kind is never removed, only added.

## Alternatives

- **The front end chooses the figure from the blocks.** Five front ends would each guess, and guess differently; a
  terminal and a telephone would call the same screen different things.
- **A block for each figure** (`turbine`, `tank`). Those are looks. The next device has no turbine.
- **The figure as SVG inside the screen's JSON.** The terminal and the television cannot use it, and the contract would
  carry markup.
- **Painters in the script.** Twice the code (the classic pages need them on the server), a larger script on a
  telephone, and nothing to see with scripts off.
- **A canvas scene.** Nothing without a script, nothing for a reader, an engine of our own to keep, and it stuttered
  in the trial of the three directions.
- **Charts everywhere.** A chart answers "how did it go"; most screens ask "how is it" and "is something wrong", which
  a chart answers only after it is read.
