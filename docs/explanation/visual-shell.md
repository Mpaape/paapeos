# The visual shell

The visual shell is paapeOS's desktop and phone: a home screen of groups, a
dock, windows, a launcher, search, a folder of the tools, a notification
centre and Settings. It is the fifth step of the roadmap, decided in
[ADR 27](../adr/0027-visual-shell.md), and it is off by default:

```toml
[server]
shell = true
```

Then open `/shell`. The current pages stay where they are; the shell is a
second front end over the same API, like the terminal interface.

## It draws the API, and keeps only your preferences

Everything the shell shows comes from the API: the groups are the sections
the server announces, a window is a module's screen, a button is a screen's
command. A section declared in the configuration, or an app installed into
one, appears with no change to the shell. When a module is not configured
the window says so, as every front end does; nothing is made up.

The one thing the shell keeps is each person's preferences: their theme,
their own themes and how they arranged their home screen. They are kept on
the server, per person, so they follow you from one device to the next. In
open mode (nobody signs in) the defaults are drawn and nothing is kept.

## Themes

A theme is a JSON document (see [the theme format](../reference/theme-format.md)),
read strictly by the core: a wrong colour or number refuses the whole
document and names the field. The core also measures, by the WCAG 2
formula, whether the text of a theme can be read on everything it is drawn
on, including the wallpaper, and offers to fix it with the least change.
Cyberpunk and Tokyo Night share their colours with the terminal's themes of
the same name. Cyberpunk uses the same night city illustration as the TV.
The desktop and phone share the server's theme for the signed-in profile.
Change it in Settings under Appearance.

## The home screen

Little information per screen, more one layer at a time:

- **At rest** the screen shows the bar (the paapeOS mark for the system
  menu, search, one health indicator, notifications, the clock), the groups
  on pages of at most six, each with its name, and the dock. The dock holds
  All apps, the apps you pinned and the windows that are open, never the
  groups: each of its icons says its name in a tooltip when the mouse is
  over it or the keyboard reaches it, and to a screen reader by its label.
  With many windows open its icons shrink so that every one stays in sight.
  On a desktop the wheel or the dots turn the pages. The bell is drawn only
  for a person who has a notification centre (a person signed
  in, with events on); nobody else's shell asks for notifications.
- **The ring** goes round the moon of the approved wallpaper and is the state of
  the home. It has one piece for each thing the home watches, in the order of
  its groups and apps, which changes only when you move something; past sixty
  things, one a group. In order, a piece is a thin light line; one that needs
  attention is thick and amber; one that stopped is missing, with "×" in its
  place; one without a reading is grey and dashed. A module is watched when a
  service feeds it, and has the worst state of what needs attention in it,
  unless the service's own app says it already. With another wallpaper there is
  no moon, and the indicator of the bar says the state. While the page is open
  the ring is asked for again (`GET /shell/figure?home=ring`), and when a state
  changed the tiles are drawn again with it.
- **A small dial** is the icon of an app whose screen has a figure: that figure
  in 40 units, from the same readings
  (`crates/paapeos-web/src/shell/figures/mini.rs`). An app without a figure, or
  one whose screen takes more than a second, keeps its icon, and another
  program its logo.
- **A group** shows the small dial of its first app, or of the first one in the
  worst state, with the mark of that state at its corner; without a dial, the
  symbol of its subject. Clicking it opens a panel in the place of the groups,
  that grows from its tile, with its apps: at most eight, then "See all". A
  group of one app opens the app. Back, or Esc, goes from the app to its group,
  and from the group to the home.
- **Groups are the sections** the server announces, what is used every day
  first and then the system. A section holds its own screen (the module, or a
  declared section's apps) and the apps installed into it; one that would only
  name its one app is that app. The programs behind it are among the tools,
  and what fails there still marks the group. The overview, the apps and the
  services sections are parts of the shell instead: the state of the system,
  "All apps" and the tools. The four sections of the network are one group.
- **"All apps"** covers the whole screen, over the wallpaper blurred: what is
  used every day, the system, and at its end the folder of the tools, each with
  its mark. The folder opens in its own place, with the programs behind the
  places by what they are for; **All tools** there opens the window that says
  where each one runs. The arrows go from icon to icon, Enter opens, a letter
  goes to its search, and Esc steps back: the search, the folder, the launcher.
  The search shows the best result first, then apps, actions, places inside
  other places, machines and storage pools. On a computer the bar and the dock
  stay at hand and a click between the icons closes it; on a phone the search
  and the way out are at the foot. What stands on which shelf is told in
  [Where a thing stands](#where-a-thing-stands).
- **Search** (the magnifier, Ctrl K or `/`) finds apps, machines, storage
  pools, groups and actions: three of a kind, at most eight rows, the best
  already chosen. A row has its small dial or its sign, its name and where it
  is; a machine and a pool have a bar with their limit. Empty, it shows what you
  opened last and a few suggestions.
- **The state in sentences** opens from the ring, or from the indicator of the
  bar: a check in a neutral ring when all is well, an amber triangle with `!`
  when something needs attention, `×` on a dark disc when something stopped, a
  dashed grey ring when nothing is known. Three sentences at first, what
  stopped before the rest, each with the hour it began when you were told of it,
  and each leading to where to look; then how many more. When the server stops
  answering, the shell says "No data since HH:MM", and the whole ring is grey.
- **The notices** are five at first, a panel at the right. Under each, a line of
  the last 24 hours ends now: a red line from when something stopped until now,
  an amber hatch for what needs attention, a short grey stretch for what is
  over. What began, got worse and ended is one row, with the newest of its
  notices.
- **The icons are one family**: a rounded plate of glass in the colours of the
  thing, whatever the theme, with a figure of its own in layers.
  **Real apps keep their logos** (the dashboard-icons collection,
  Apache-2.0), each on a plate of its own.
  A service whose logo is not in the collection wears the glyph of what it
  does (a VPN the network's, a smart home's the house's), never a mark
  drawn from memory. An icon name the shell does not know is drawn as a
  neutral shape.

### The glass of the launcher

The controls of the launcher (its search, the choice of a part, the empty
result) are those of [GlassKit](https://github.com/JUNGHERZ/GlassKit), a
stylesheet under the MIT License, kept whole in
`crates/paapeos-web/assets/shell/glasskit` with its licence. `launcher.css` gives
it the colours of the theme by the tokens it offers. Nothing blurs what is behind
it while it is drawn: the ground is a small picture blurred beforehand, or the
wallpaper with one filter that stays the same, so a browser without
`backdrop-filter` shows the same and a phone has nothing to compute. Whoever asks
for less motion gets it at once, and whoever asks for less transparency gets a
plain ground.

## On a phone

The same page, drawn for a narrow screen: the bar keeps the time, the state of
the system (over an app always; on the home the ring says it, or without the ring
the bar when something needs attention)
and the bell (the system menu is not there: Settings holds what it
offers, Sign out included, in About); the groups sit on pages of at most six, with their numbers to
turn them; a screen up to 700 high has the same groups on pages of four, and no
wordmark; the dock holds search, the apps you pinned and All apps. A swipe
up opens All apps, a pull of the bar brings the notices from the top, a
pull of the wallpaper opens search, and the phone's back gesture closes
whatever is on top, one step at a time.

## Windows and Services

An app of paapeOS opens in a window drawn from the API: the module's screen
as generic blocks (ADR 19), with its buttons and forms. A button asks first,
with the consequence written, and runs through the same route as every
other front end; the use case checks the role and audits. A window moves by
its title bar (or with Alt and the arrows), comes forward when clicked,
minimizes to the dock and goes back one view at a time. On a phone the same
app fills the screen: its name alone at the top, in 52 pixels, and at the foot,
under the thumb, a back button of 56, which goes up one view or, at the first,
closes the app; the back gesture does the same. A table wider than
the phone scrolls sideways, with a shade on the edge that hides columns.
On a phone, the parts of Settings and the filters of Services are a row of
chips above what they show.

An installed app that has [places](../reference/app-manifest.md#places) opens from
its own icon at the first one, in a window with its name (ADR 87). On a phone the bar
of its places is at the foot, beside the back button, with the screen's main button above it, and a row opens
its detail as a sheet: back, its close button, Esc or a pull down by its top edge
closes it, and the focus returns to the row. In a window of 900 pixels or more the bar
is on the heading's line, and the detail stands beside the list, the first one already
open. While a keyboard is open on a phone, the bar is away and the main button stands
above the keys. The app says which screens it has and which row opens what; where each
is drawn is the shell's.

A window stays true. What it read from the server is read again when the
window comes to the front and is older than 15 seconds, every 30 seconds
while it is in front and the page is visible, and at once after a button
that names no other place, so a light turned on shows as on where it was
turned on. The foot of the window says when it was read; when reading again
fails, what is shown stays and the foot says so. It is never read again
while a form in it has been touched, while a question is open, or when it
holds a secret. The scroll and the focus stay where they were.

A notification is a button when it leads somewhere: a finished task to the
task, a change of health to the service in Services, what needs attention to
the module that shows it, an app's event to the app's section, and a notice
that names a place to that place.

An app with an interface of its own (a service of the registry with an
address, a web app) opens that interface in a new tab.

The folder of the tools lists the services of the registry and the links, by
function (the sections their data shows in) or by the machine they run on, as
icons or a list. The sheet of one service says only what the API knows:
whether it answers, where it runs and where its data shows. What a service
needs, and what uses it, are not known to the registry, so the shell does not
say.

## The files

The files are one icon and one window ([ADR 93](../adr/0093-writing-files.md)). At
the left is one tree, whose first level is the shared folders, the person's own
first; a folder is read when it is opened. In the middle is the folder, as a grid
with small pictures or as a list whose columns sort, with the way to it above and
the filter of folders, photos, videos and documents. At the right is what is known
of the one that is chosen. On a phone each has the whole screen: the shared folders
are the first one, the filter slides, and at the foot are the recent files, the
folders, the search and the button that adds.

What the person may not do in a folder is not drawn: in one they only read there is
no button to send, and its menu opens, downloads and copies away. What they may do is
in four places at once: the menu of the right button, the panel at the right, the bar
that comes when several are chosen, and the keys.

| Key | Does |
|---|---|
| Arrows, Home, End, letters | Go to another; with Shift they choose all between, with Control they only go |
| Enter, Space | Opens; shows a file over the window |
| Control A, C, X, V, Z | Chooses all there is in the folder, copies, cuts, pastes, takes back what was done last |
| F2, Delete, Control I | The name in its place, the trash, the details |
| Alt and an arrow, Backspace | Back, forward, up |
| Control F | The search |

What is dragged goes to a folder of the list, of the tree or of the path: within a
shared folder it is moved, to another one it is copied, and with Control always
copied. Files and whole folders come from the computer the same way. A name that is
taken is asked about: keep both, replace, or skip, for one or for all. A long press
on a phone chooses, as elsewhere on it.

Two files are sent at a time. One panel says how far each is and stops it, also after
the window was closed. When the connection falls, every file waits for it and goes on
from where the server says it got to; those that were refused are sent again with one
press. Many things moved or thrown away have the same panel, and stop at the one they
are at. A picture, a video, sound, a PDF and text open over the window, from
the storage as they are, with the others of the folder one key or one finger away.

## Where a thing stands

An icon is a place of the system ([ADR 92](../adr/0092-one-place-each.md)). The
rule is by kind:

| What it is | Where it stands |
|---|---|
| Media, code, a section you declared, an installed app | Every day |
| The network, storage, security, the vault, agents, models, tasks, updates, settings | System |
| A service of the registry, a link, an address that a cluster has | Tools, in one folder |
| A source of files | A folder inside the section `files`, which the server adds when nobody declared it: the first level of its tree |
| Films and series, requests | Inside the media |
| Devices, approving a device | Inside the settings |

A link with the address or the name of a service is that service, and is told
once; under one host, another path is another program. Services of one name say
their machine or their id. The search finds everything, with the place it is in.

To move one, write `place` on the [service](../reference/configuration.md#services)
or on the [link](../reference/configuration.md#apps), or choose it in Settings >
Services:

```toml
[[services]]
id = "films"
adapter = "plex"
url = "http://192.0.2.20:32400"
place = "everyday"   # or system, tools, hidden
```

What you arranged by hand on your home screen stays where you put it. A tool
goes to the dock or to a group from its menu, by a right click, Shift F10 or a
long press.

## The network

One window with five tabs: the map, the machines, the addresses, the
connection and the alerts. `/infra/topology`, `/infra`, `/network`,
`/networking` and `/monitoring` are their pages, with the same tabs.

The map draws what paapeOS already knows: the inventory, the machines of the
pool, those a monitoring service or a cluster reports, and on each what runs
there. It goes from the internet to the router, to what joins the cables, to
the machines.

| On the map | Where it comes from |
|---|---|
| The router | A machine of the inventory with a `role` that says router, gateway or firewall, or a service with a firewall |
| A switch, a wireless point | The `role` of a machine of the inventory |
| A cable | `[[topology.links]]`, or a neighbour reported by LLDP |
| Wi-Fi | A cable whose `label` says Wi-Fi or a frequency, or one that starts at a wireless point |
| What runs on a machine | `runs_on` of a service, or the address it answers at; `runs` of the inventory |
| Other devices | The DHCP leases of no known machine |

A dashed line is a machine whose cable nobody told. The list behind the map
ends with what is missing, and with nothing connected the screen says what to
connect first. See [the topology in the configuration](../reference/configuration.md#topologylinks).

## Settings and the theme editor

Settings > Appearance chooses a theme (or Automatic, which follows the
device's light or dark preference), an accent, a wallpaper and how
transparent the glass is; each change applies at once and is kept on the
server. When the theme in use is hard to read, Appearance says which text
and offers to fix it, which keeps a corrected copy among your own themes.

The theme editor starts from any theme (editing a built-in one makes a
copy) or from a document you paste, shows a live preview with the contrast
of each pair, fixes what cannot be read, exports the document and saves it.
The browser computes nothing: the server reads every value through the core
and sends back the variables to draw.

## Arranging the home screen

Nothing moves by itself: you arrange the home screen in edit mode, from the
system menu, search, Settings or a long press on an icon. Drag a group to
reorder it or to another page; drag an app into a group, into the dock or
out of it. Every move can also be made from the icon's menu (Shift F10, or
a right click), so the keyboard and a screen reader reach all of it. "New
group" adds a group of your own, its name is edited in place, "−" hides an
app from the home screen (the search still finds it), and Done or Esc leaves.

Each change is kept at once on the server, for you alone, and the server
draws the home again; the core keeps the limits (six groups a page, four
apps in the dock). Settings > Home screen and Dock puts it back as it came.

## Who sees what

The shell draws only what the person signed in may see (ADR 22): sections
and installed apps outside their audience are not drawn, and the
registry, the web apps, Services and the lab's health are for viewers and
operators. A member of the household sees their sections, keeps their own
arrangement and theme, and sees the health of their own apps; their shell
asks for neither the lab's health nor its events, only whether the server
answers. The server's settings are listed in Settings only to a viewer or
an operator who signed in.

## One figure a screen

Decided in [ADR 88](../adr/0088-one-figure-a-screen.md) and being built: the data,
the marks, the server's drawing, the frame and the home are in place, and the
machines have theirs. The other screens follow.

1. One figure answers the screen's question before a word is read. It is drawn
   from readings and moves only when a reading moves.
2. What exists is lit; what is missing, free or still to do is dark.
3. In order is silence: no colour, no mark, no "ok".
4. Cyan is now, and what the finger holds. Magenta is only the person's action.
   A dotted line is a plan, a dashed line an estimate.
5. Words come after: one value, one sentence, one note. The list is one step
   behind the figure.

A state is a shape first and a colour second, so it is read in grey too:

| State | On a figure | Mark |
|---|---|---|
| In order | lit | none |
| Needs attention | hatched at 45 degrees, amber | a triangle with "!" |
| Stopped | the part is cut out | "×" on a dark disc with a light rim |
| No reading | hollow, grey, dashed | a dashed grey ring |
| Solved, for 24 hours | as in order | a thin grey ring with a tick |

A reading older than two of its periods is no reading, never a zero. The server
draws the figure (`crates/paapeos-web/src/shell/figures/`): one painter a kind,
the marks in `mark.rs`, the paths and the text in `svg.rs`. The same data gives
the same text, byte for byte, and a drawing has no script, no `style` attribute
and no address outside the server.

### The frame

A screen that holds a figure is not a column of blocks. Its `hero` is the
answer, its `main` form the action, and every other block the list, one step
behind. The measures are in pixels; a margin is 24, a control 56 high and 12 from
the next.

| On a phone, from the top | Height | Holds |
|---|---|---|
| Bar | 48 | the time, the health indicator, the bell |
| Title | 52; 44 on a screen under 760 high | the title alone; for an app with two places or more, their names on that line, the current one as the title |
| Figure | what is left | the drawing, in a box of 390 by 476 units, scaled to fit |
| Answer | its content | the value (92, 78 or 60 by its length), the sentence, the note |
| Foot | 56, then 24 and the device's own margin | back, the list and the action |

- **The list** is called by what it counts ("5 machines"). Beside an action its
  button is a square with the sign of a list. It opens as a sheet, with eight rows
  of each block and a button for all of them. Its close button, Esc, the back gesture,
  a touch outside it or 70 pixels down by its handle close it, and the focus goes back to its button.
- **The action** is sent by its button. One that has something to fill in opens a sheet
  with its fields. Under 380 wide the button says its short form: the text of
  `<key>.short` in `locales/`, or else its first word.
- **On a computer** there is no window round it. From 1280 wide: margins of 96, the
  title and the answer in 400 with the action under them, the figure in the middle, the
  list open in 320 at the right. Under 1280: margins of 48, a column of 360, and
  the list is a button that opens a panel of 420 at the right. A kind with a wide form
  (`figures::WIDE`) takes the middle and the right, and its list is always a button.
  While it is in front, the bar has the wordmark at the left, which opens the system's
  menu, and the dock holds All apps alone.
- **The parts of a figure that lead somewhere** are controls that the server
  writes over the drawing, in the group `alvos`: a role, a name, and in
  `data-open` where it leads, as an icon of the home says it (`module:infra`), or
  in `data-target` a place as the API writes it (`{"kind":"network_filter","source":"dns"}`),
  which opens over this screen, in the same window; the way back leads to the part.
  `machine:<name>` is a machine, `part:<n>` the sheet of the row `n` of the list,
  `list` the list itself.
  The figure is one stop of Tab, the arrows go from part to part, and Enter or
  Space follows one.
- **The wallpaper** is the theme's, dark enough to read on. A figure is the
  night's: under a light theme its screen is dark, with the theme's colour on
  the action.
- **A screen without a figure** is drawn as before, on a phone with the back
  button at the foot.

- **A row of the list** is drawn: the name, the mark when it is not in order, the last
  text of the row as its value, and under them, the full width, each `meter` as a bar
  with a tick at its `limit`, hatched past it, over the band of its `usual`, and a
  `trend` as a line. It leads where its first cell, or its card, does. What else it holds
  is in a sheet of its own, which stands over the list.

### The machines

Infrastructure draws a sector a machine and in it a blade a measure: the processor
(its limit is 90%), the memory (85%) and the disk (90%, as the share in use). The rim is
the limit. Past eight machines each has one blade, of its worst measure, and only those
out of the ordinary are named. The answer is the worst of all: one that does not answer,
then one past a limit with for how long, then "within the limit". For how long, and
since when one is silent, is known to a quarter of an hour, from the
[numbers that are kept](architecture.md); on a new server it is left out.

One machine has a scale from 0 to 100 with the value, the limit and the value a day
before. In its memory each service is a hollow as large as its share, up to eleven and
the rest as one, where a cluster says what each has in use; past the limit, one that
holds over 30% of the limit is what asks for attention. The processor is the last 24
hours cut into the disc, once two hours of them are known. The disk is the last month,
and at the pace of the last seven days the line goes on, dashed, to where it is full.
The tapes under the answer choose the measure and read the same view again. On a
computer the figure is wide: the machines at the left, the open one at the right.

### What moves, and when

Nothing moves unless a reading or a person moved it, and nothing repeats without end.

| What happened | What moves | Time |
|---|---|---|
| A new reading, and the new drawing has the same elements in the same order | the numbers of the shapes, from the old to the new; the words of the drawing change at once, the answer when the movement ends | 520 ms, slowing down |
| A new reading with other elements | the new drawing fades in, from a quarter | 420 ms |
| Any reading, on a path with the class `flui` | its dashes run three times, and stop | 5.1 s |
| An app is opened from its icon | the icon grows into the figure, and the rest fades | 360 ms; the rest 240 ms |
| A part of a figure is opened | the figure grows from the place of the part | 360 ms |
| Back | the same, reversed; the focus returns to the icon or the part | 360 ms |
| The next thing of the same kind | one fade | 240 ms |
| The list | from the foot of a phone, from the right on a computer | 260 ms to open, 200 ms to close |

A painter therefore writes the same elements in the same order for the same kind of
data, and may write in `data-ox` and `data-oy`, in percent of the drawing's box, the
place its part grows from; without them it is the middle of the part. The shell asks for
a screen while the icon is still shown, for 300 ms at most. A screen that is not
there by then, or that has no figure, opens as every other window.

With **Motion** at none, on a device that asks for less motion, in a page nobody looks at,
and in a browser without `document.startViewTransition` for what opens and goes back, every
change is its last state at once.

No rule of `shell.css` has `:has()` on `#os`: with one, a browser styles the whole page
again at each change in a window, and a movement stops for two or three frames. The bar
and the home ask what stands beside them (`#bar:has(~#wins>.fw.on)`), or the script sets a
class on `#os`, as `told` while a line stands under the home.

What a finger does has a button too:

| On a phone | Does | Its button |
|---|---|---|
| From the left edge, 60 pixels along | back | back, at the foot |
| The bar pulled down 40 pixels | the notifications | the bell |
| The handle of the list or of a layer | the sheet follows the finger, and closes past 70 pixels | its close button |
| Sideways on a figure that was opened from a part of another, 70 pixels | the next thing of that kind, or the one before | the list; Page Down and Page Up |
| The wallpaper pulled down | the search | the search field |

The classic pages draw the title, the figure with its words under it, the
answer and then the blocks, in one column of at most 480 pixels for the figure
and its answer, with no script.

## Looking at it, and its test

`cargo run -p paaped --example shell_lab -- <dir>` starts a server with
every module full: one fake service on the loopback interface answers as
the products behind the adapters do, from the adapters' own fixtures, and
the real adapters read it. It prints the shell's address and a token to
sign in with. CI walks the shell in Chrome on the same lab, at a desktop's
and a phone's size, in light and dark (`crates/paaped/tests/shell_browser.rs`):
the home screen and the dock's tooltip, a group, search, edit mode, every
part of Settings, the window of every module and section All apps lists,
the tabs of the network and its map, All apps, the ring and the state, notifications, the system menu, the
folder of the tools and a service's sheet; the code that enrols a phone, a
form's headings, a window read again and a form left alone, a network
action's question, a finished task's notice, and the page as the desktop
application opens it, with a bearer credential and no cookie. It fails on a console
error, a script error, a request that fails or answers `4xx` or `5xx`, and a
window that never draws its screen, and keeps the screenshots with the run. The audit of December 2026 is in
[docs/design/audit](../design/audit/shell-2026-12.md).

## As an application

On a computer, `paapeos-desktop` opens the shell in a window of its own,
without tabs or an address bar, and opens the services the server lists in
windows of their own ([ADR 42](../adr/0042-desktop-client.md),
[how to](../how-to/run-the-desktop-client.md)). It draws the same page
from the same server: the program only gives it a window, a credential
from the system's vault and the rules of which address opens where.
