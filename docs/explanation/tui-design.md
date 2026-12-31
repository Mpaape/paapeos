# Terminal interface design

`paapeos tui` is a front end like the web pages: it draws the screens the kernel builds (`/api/v1/ui/{module}`) and knows nothing about the services behind them. This document is the contract the code keeps; the tests in `crates/paapeos-cli/src/tui/` check most of it, with drawings kept as text in `view/snapshots/`.

It speaks the same language as the shell ([ADR 88](../adr/0088-one-figure-a-screen.md)) in the material of a terminal: **one figure a screen answers its question, the list is one key behind it, and a state is a character before it is a colour.** It is built on [ratatui](https://ratatui.rs) 0.30 with the crossterm backend, so one code path serves Linux, macOS and Windows, and its colours are those of [a theme](../reference/terminal-theme.md).

## The overview

```
  paapeOS   Overview                               × 2   ▲ 3      22:16      the bar

▀▀▀▀█ █   █   ▄▀█ ▄▀▀▀▄                                                      the value
  ▄▀  █▄▄▄█ ▄▀  █ █ ▄▀█      Photos does not answer                          one sentence
▄   █ █   █ ▀▀▀█▀ █▀  █      since 18:36                                     one note
 ▀▀▀  ▀   ▀    ▀   ▀▀▀
                                                               ███████████
▁▂▁▁▂▂▁▁▁▂▁▁▁▂▂▁▁▁▁▁▂▂▁▁▁▁▁▁▂▂▁▁▁▂▁▁█▂▁▁▂▂▁▁▁▂▁▁▁▂▂▁▁▁▁▁▂▂▁▁▁▁▁███████████     the day
22 h              4 h               10 h              16 h             now

1 Machines       ▲  ▄▆▅  ▃▅▇  ▆█▆  ▇▅▄  ▂▄▆   gama 94%                       one area
2 Network        ×  ▄▄▄▃▅▆█▇▅▄▄▅▆▇▅▄▅█▇▅▄▅▆▅  DNS 2 ×                        a module
…
/ search applications, machines, actions
0-9 open   / search   x actions   ? keys                                     the foot
```

- **The bar** says the system, the screen, how many areas have stopped (`×`) and how many ask for attention (`▲`), and the hour. In order it says neither. It says `Loading…` while a screen is awaited, and how old a reading is when it is older than 45 seconds.
- **The answer** is the screen's `hero`: its first fact is the value, drawn four rows tall when it starts with a figure and has at most six characters; its headline is the sentence and its eyebrow the note. On the overview it is the answer of the worst area: what has stopped before what asks for attention, and among those the one that says since when. When all is in order it is the overview's own.
- **The day** is the strip of the last 24 hours, when a screen has that figure: a failure is two rows tall, a solved one a row and a half.
- **An area** is a module that has a figure: up to ten, in the order of the home's groups (`/api/v1/sections`), in one to four rows each, with its key, its name, its mark, its own drawing and the one word that matters. Their screens are read four at a time when the overview opens, and those with a figure again at every refresh. One that cannot be read is only not there.
- **The picture.** From 120 columns, and only in a terminal that takes pixels (kitty's protocol or sixel: kitty, Ghostty, foot, Windows Terminal 1.22 or later), the left third is the night city with one arc an area round its moon. The environment says which terminal may take one, and the terminal itself is then asked. Never in half blocks, inside tmux, on another screen or without colour. While something is open over the overview the picture goes, since cells cannot be written over it.
- While no screen has a figure, the overview is its answer and its list.

## A screen

- With a figure: its answer, the figure and, from **120 columns**, a second pane beside it: the chosen thing in a frame, with its name in the border, one number at the right and what may be done about it in the lower edge. What is drawn there is the figure of the thing's own screen, read when it is chosen. Without one, the pane is the list.
- Under 120 columns there is one column, and `Tab` puts the list in the place of the figure. Under the figure one line says the chosen thing: its history and what fills it most.
- The list is the screen's blocks as the command line prints them (`paapeos_cli::render`), without the answer that is drawn over it. A screen without a figure is its answer and its list.
- A countdown counts by the computer's clock while its screen is open.
- At most three frames a screen, and never one round a paragraph.

| Figure (`kind`) | On its screen | As an area |
|---|---|---|
| `gauges` | One row a thing: name, mark, one meter a measure. Above 12 things one cell each, with the exceptions named under them | Three columns a thing, as tall as their share of the limit |
| `load` | The history in braille with the limit as a dotted row, and one bar a part; without a history, one meter | One meter |
| `links` | Received above a middle line and sent below it, on one scale; one row a node with what its path carries. A path that fails is dashed, with `×` in its middle | The same in three rows |
| `store` | One bar a pool, as long as its capacity beside the largest, `╵` where it was a month before, and what is in it; one cell a device | The same bars; under 120 columns the first pool |
| `day` | The strip, and one row a failure with how long it lasted | One cell an hour |
| `reach` | One cell a service: `·` this server, `■` local network, `▌` declared to the internet, `▲` open and not declared, `□` not measured. The names stand under them, the open ones first | The cells |
| `playing` | The title, a bar of its time, one bar an arrival. Never the picture | The bar of its time |
| `phase` | One cell an item: `▲` urgent, `□` behind, `■` in order; the steps of the job as `●──●──◉┄┄○` | The cells |
| `tasks` | One bar a task, and the week | One short bar a task |
| `trace` | The line in braille, the plan or the range dotted, the days as bars under it; of a whole, a bar of what is left with `▴` at the plan | That bar, or the line as columns |
| `workers` | One row each, with the steps of the job in hand | One cell each: `■` at work, `□` at rest |
| `queue` | A bar of what is committed, `○○` for who waits, one bar a job; who offers the capacity, dashed when it takes no work | The bar |
| `decks` | One bar a set, as long as what is due in it; the days ahead | One short bar a set |
| `board` | One row a thing: its name, `▲` when something waits and `×` when a check failed, and what it holds by step: `█` ended, `▓` under way, `░` to begin; dashed when it was not read | One short bar a thing |

A kind this build does not know draws nothing, and the list is the screen.

## Marks

| State | Mark | And |
|---|---|---|
| In order | none | the drawing is quiet |
| Attention | `▲`, the theme's yellow | past a limit a bar goes on in `▓`, in yellow; before it the limit is `│` |
| Stopped | `×`, the theme's red, bold | |
| No reading | `·` or `┄`, muted | never drawn as zero |
| Solved | `✓`, muted | |
| Plan | `▴` or `·` | |
| Earlier value | `╵` | |
| Chosen | `▌` before the row | |

A measure goes from the theme's `cyan` to its `accent` along its length; yellow and red are only for what is wrong. Without colour (`NO_COLOR`, `--no-color`, `color = false`) the length, the texture and the character say the same.

In the list, states keep the symbols of the command line: `●` up, `▲` degraded, `✖` down or failed, `○` unknown, empty or not configured, `↻` and `▶` an action.

## Sizes

- **132 by 40** is what it was drawn for, **80 by 24** the least at which everything is whole. Below 80 by 24 the value is a word rather than a drawing; below 60 by 15 the interface says the size it needs and the size it has.
- On the Linux console (`TERM=linux`) there is no braille, no eighth of a cell and no round corner: half cells, square corners and the sixteen colours.
- Nothing is stretched to fill a screen: a strip stops at 84 columns, and the areas keep their columns.

## Keys

The foot shows five at most, those that act where one is.

| Key | What it does |
|---|---|
| `0` to `9` | Open an area, from any screen: `1` to `9`, then `0` for the tenth. While none has a figure, the first ten tabs. |
| `1` to `4` | On a screen of an app with places: its places ([ADR 87](../adr/0087-the-screen-language-of-an-app.md)). On a study review: grade the card again, hard, good or easy. |
| `Space` | On a study review card's front: show the answer. |
| `↑` `↓`, `j` `k` | Choose an area, a thing of the figure or a line of the list. |
| `Enter` | Open what is chosen. On a line with `↻` or `▶`, do it, after the question when it asks one. When the screen could not be loaded and the line does nothing of its own: what to do about it, the code and the cause (`r` tries again). |
| `Tab`, `←` `→`, `h` `l` | From the figure to the list and back. |
| `[` `]` | The thing before or after the chosen one; on a screen that has none, the tab before or after. |
| `Esc`, `Backspace` | Up one level: from the list to the figure, from what `Enter` opened to where it was opened, with what was chosen there, and from a tab to the overview. `Esc` first closes what is open over the screen or clears the filter, and on the overview it leaves. |
| `/` | Search: the groups of the home before anything is typed, then the tabs, the things of the figures already read and the actions of the open screen. |
| `f` | Filter the list: only lines that hold the text (any case) stay, with the headings of their blocks. `Enter` keeps the filter, `Esc` clears it. |
| `x` | What may be done here: the actions of the chosen thing and of the open screen. |
| `PgUp` `PgDn`, `g` `G`, `Home` `End` | Move the highlight of the list by ten lines, to the top, to the bottom. |
| `r` | Load the open screen again. |
| `R` | Load every screen already read, and who you are, again. |
| `y` | Copy the command that shows what is chosen (`paapeos machines`, `paapeos restart web/deployment/site`) with the terminal's clipboard sequence (OSC 52), and show it, for terminals that do not support it. |
| `t` | The themes, each shown as one moves. |
| `?` | Every key, the server's address and who it says you are; any key closes it. |
| `q`, `Ctrl-C` | Leave. `q` types into the filter and the search while they are open; `Ctrl-C` always leaves. |
| mouse | With `--mouse`: a click opens an area, chooses a thing or highlights a line; the wheel moves the list. |

The keys are also listed in the `//!` documentation of `paapeos_cli::tui`.

## Motion

When a reading changes, a meter goes to its new value in four frames of 80 milliseconds; a history moves one place with each sample. Nothing moves at rest, nothing blinks and nothing turns while one waits. `motion = false` in the [configuration](../reference/terminal-theme.md#motion) stops it.

## `paapeos status`

On a terminal `paapeos status` prints the overview once: the answer, the day and the areas, as wide as the terminal up to 132 columns, on the terminal's own ground when no theme is in use. Into a pipe or a file it prints lines of text, as every other command does: **a pipe never gets a drawing.** So does a server whose screens have no figure.

## Opened places

A conversation, a deck and a review are screens the server draws for a place (`POST /api/v1/ui/open`), stacked over their tab: `Enter` goes on, `Esc` goes back one, `r` loads again and `y` copies `paapeos messages show` or `paapeos study cards` or `review`. A package, a package's ways, an update item, a project and Code open in the same place, with Code's tabs and its filter. A button that says where to go once done leads there, so a review runs card by card; one that leads nowhere, such as deleting the deck, goes back to where the place was opened; on a card's front the highlight starts on the way to the answer. A row with several buttons, such as the grades, is drawn one button a line. An answer that arrives for a place already left is ignored. A line longer than the panel, such as a message or a card's answer, goes on in the rows below it, between words, and again when the terminal is resized; in the tabs a line still ends at the edge. The interface has no text box: writing a reply or a card stays a command.

## Invariants

1. **Never blocks on the network.** Keys are read on a thread of their own; every request (a screen, `whoami`, a restart) runs in a task and comes back as a message on a channel. The open screen is refreshed every `--interval` seconds (15), and one already loading is not asked again. What the overview looks at waits for its own turns, so that a screen a person opened does not wait behind them.
2. **A failure keeps what was there.** When a load fails, what was already shown stays and the status line says what happened and its code (`✖ The server is not answering. · C-NET-000`), in the words every client uses ([ADR 60](../adr/0060-failures-and-reports.md)). When a refresh works again the line goes away by itself. A failure that is not a refusal is kept for `paapeos report`; so is where the interface ended, when it ends by itself.
3. **Nothing changes without a yes.** A button that asks a question opens a dialog with it; a restart always opens one that names the kind, the namespace and the name; only `y` or `Enter` confirms, and `n`, `Esc` or `q` cancel. The server checks the role and audits the attempt either way; the outcome (`Restarted`, `Refused`, `Failed`) shows on the status line and the screen is loaded again.
4. **Actions come only from the screen.** A row can restart only when the kernel put a `↻` command on it, which it does only for an operator and an allowed namespace. The interface adds no action of its own.
5. **Colour is never the only sign** (see [Marks](#marks)).
6. **Text from the server is cleaned.** Control characters and bidirectional overrides from providers are shown escaped, never sent to the terminal.
7. **No half interface.** With `TERM=dumb`, or when the input or output is not a terminal, `paapeos tui` refuses with a message and suggests `paapeos ui <module>` or `--json`. The terminal is always restored on exit, also after a panic.
8. **Same words as the command line.** Every text comes from `locales/{en,es,pt}.toml` (keys `tui.*`, `cli.*`) in the language of `--lang`, the names of the groups come from the server, and so do the screens, in the same language.

## Testing

- `tui::app` is pure: a key, an answer or a tick is a `Msg`, and `App::update` returns the effects to carry out. Tests drive keys and answers and check the state and the effects.
- `tui::figures` draws on a buffer: every kind without colour, in places too small for it, with nothing in it, and with the characters of a text console only.
- `tui::view` draws on ratatui's `TestBackend`. The drawings are kept in `view/snapshots/`, of an invented day with two things stopped and of the same day in order, which must have no mark and no state colour. After a change that is meant, `PAAPEOS_SNAPSHOTS=write cargo nextest run -p paapeos-cli tui` writes them again, and beside each one its colours (`.ans`, which `cat` shows).
- `render` has a snapshot of a screen drawn as plain text.
