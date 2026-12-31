# The visual shell

The visual shell is paapeOS's desktop and phone: a home, a dock, windows, a
launcher, search, a folder of the tools, a notification centre, a control
centre and Settings. It is the fifth step of the roadmap, decided in
[ADR 27](../adr/0027-visual-shell.md), and it is off by default:

```toml
[server]
shell = true
```

Then open `/shell`. The current pages stay where they are; the shell is a
second front end over the same API, like the terminal interface.

## It draws the API, and keeps only your preferences

Everything the shell shows comes from the API: the places are the sections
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

Four themes are one glass on one picture, each in a light of its own:
**Cyberpunk**, the default; **Clear**, the city by day; **Deep blue**; and
**Graphite**, where only the icons have a colour. The control centre offers these
four, and Settings every theme. What is lit in a figure has the colour of the moon of
the picture.

The desktop and phone share the server's theme for the signed-in profile.
Change it in Settings under Appearance.

## The home screen

Little information per screen, more one layer at a time:

- **At rest** the screen shows the bar, the wordmark, the search, up to four
  glasses and the dock. Nothing is there twice: the groups are the shelves of the
  launcher and stand only there, unless you made something of one; the state of the
  system is the ring, and in the bar only where the ring is not in sight; what plays
  is a glass on the home, and a line of the bar over a window.
- **The glasses** carry one thing each that was read, and lead to where it is told
  whole: what plays now, how many machines answer and what is worst among them, then
  the first number of the apps of every day that say one, those with a figure before
  the rest. The number is the first fact of the app's first screen, so an installed
  app has its glass with no change to the shell. An app with nothing to say, one that
  takes more than a second, and a number that is zero have no glass. They are read
  again every 45 seconds (`GET /shell/figure?home=glasses`).
- **The bar** is two pieces of glass. At the left the mark, which opens the system's
  menu, the name of the window in front, and **Window**, with the places it may
  stand in. At the right what plays, the state, the control centre, the bell, the day
  and the hour. The bell is drawn only for a person who has a notification centre (a
  person signed in, with events on); nobody else's shell asks for notifications.
- **The control centre** comes down from the bar: the full screen, [two-step
  verification](../how-to/sign-in-on-a-new-device.md#with-a-code-of-an-authenticator-app-too),
  adding a device, inviting a user, what plays, the four themes, less motion and no blur. The last two
  are kept by the browser, for that device alone. It has only what does something in a
  browser: there is no volume, no brightness and no radio in it.
- **The dock** is a drop for all the apps, a capsule and a drop for the search. The
  capsule holds the places of every day, in the order of their shelf and ten at most,
  then what you put there, and after a line what is open. Take a place off it and it
  stays off; put one among them, or drag one elsewhere, and the whole order is yours.
  Each icon says its name in a tooltip when the mouse is over it or the keyboard
  reaches it, and to a screen reader by its label. With many windows open its icons
  shrink so that every one stays in sight.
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
  changed the home is drawn again with it.
- **A small dial** is the icon of an app whose screen has a figure: that figure
  in 40 units, from the same readings
  (`crates/paapeos-web/src/shell/figures/mini.rs`). An app without a figure, or
  one whose screen takes more than a second, keeps its icon, and another
  program its logo.
- **A group** is on the home once you gave it a name, put an app in it, ordered its
  icons, made it, or put the pages in an order of your own. Then the glasses are one
  row, and the groups stand under them, on pages of at most six. It shows the small dial of its first app, or of the first one in the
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
- **Search** (its field on the home, the dock, Ctrl K or `/`) opens where its field
  stands and finds apps, machines, storage
  pools, groups and actions: three of a kind, at most eight rows, the best
  already chosen. A row has its small dial or its sign, its name and where it
  is; a machine and a pool have a bar with their limit. Empty, it shows what you
  opened last and a few suggestions.
- **The state in sentences** opens from the ring, or from the indicator of the
  bar: a check in a neutral ring when all is well, an amber triangle with `!`
  when something needs attention, `×` on a dark disc when something stopped, a
  dashed grey ring when nothing is known. On the home the indicator shows in
  words how many need attention and opens the same list with one tap. Three
  sentences at first, what stopped before the rest, each saying what it is and
  since when, with items of one kind counted on one line, and each leading to
  where to look; then how many more. When the server stops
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

### The glass

One material in every theme (`glass.css`). It blurs what is behind it, lifts its
blacks and holds its whites, so that a text is read wherever the glass stands, and
carries a tint of the theme and a thread of light on its edge. The core computes that
curve with the contrast of the theme ([the measure](../reference/theme-format.md#contrast)).
It has three depths: the bar and the dock, a window, a sheet. The same transparency
reaches the bar, the dock, the windows, the home cards, a group's panel, All apps and
its search.

| This device | What it has |
|---|---|
| A computer with a browser that applies an SVG filter to what is behind an element (Chrome, Edge) | The lens: the edges bend the picture, the middle is matt |
| Any other browser, a phone, or less motion asked for | The blur alone |
| Two processors or two gigabytes of memory or less, a television, a browser without `backdrop-filter`, less transparency asked for, or **No blur** in the control centre | A tint that is nearly full, with the same edge |

The lens (`lens.js`) is one filter a size of glass, over eight small pictures that
hold the curve of a pane, worked out once (`assets/shell/lens`, with its licence).
Nothing is drawn while the page runs. A piece of glass is two elements: the outer one has
the shadow, and its first child, `.gl`, blurs. A shadow on what blurs would move the lens.

A phone blurs only the glasses of its home, its dock and its sheets. An app over the
whole screen stands on the picture blurred beforehand, one kilobyte, so nothing is
blurred while it scrolls.

### The glass of the launcher

The controls of the launcher (its search, the choice of a part, the empty
result) are those of [GlassKit](https://github.com/JUNGHERZ/GlassKit), a
stylesheet under the MIT License, kept whole in
`crates/paapeos-web/assets/shell/glasskit` with its licence. `launcher.css` gives
it the colours of the theme by the tokens it offers. Its ground, shelves, folder,
search and results take the tint and blur of the theme's transparency, with the
wallpaper blurred behind each; in Glass and Crystal the picture shows through.
Whoever asks for less motion gets it at once, and whoever asks for less
transparency gets a plain ground.

## On a phone

The same page, drawn for a narrow screen: the bar keeps the time, the state of
the system (over an app always; on the home the ring says it, or without the ring
the bar when something needs attention), the control centre
and the bell (the system menu is not there: Settings holds what it
offers, in About). Signing out is the person's: it is in the control centre and
in Settings, at every size, and never among the applications; the search finds
it. The first eight places of every day are on the
home, over the dock, which therefore holds only what you put there, between search and
All apps; with nothing of yours in it, the search takes its room. A screen under 780
high has one row of glasses. Groups of your own stand in the place of the places, on
pages of six, and of four on a screen up to 700 high. A swipe
up opens All apps, a pull of the bar brings the notices from the top, a
pull of the wallpaper opens search, and the phone's back gesture closes
whatever is on top, one step at a time.

## Windows and Services

An app of paapeOS opens in a window drawn from the API: the module's screen
as generic blocks (ADR 19), with its buttons and forms. A button asks first,
with the consequence written, and runs through the same route as every
other front end; the use case checks the role and audits.

On a computer a window opens over the whole width, between the bar and the dock, and
grows from what was touched. It may stand in four places: the whole width, the left
half, the right half, or loose.

| To place a window | How |
|---|---|
| Take it by its bar | It comes off its place and goes where it is let go. At the left or the right edge a pane shows the half it would take, and at the top the whole width |
| Its controls | Minimize, half, whole width (again: loose), close |
| The keys | Ctrl Alt and an arrow: left, right, up for the whole width, down for loose. Alt and an arrow moves it |
| **Window** in the bar | The same, in words |

A window put on one half gives the other half to the one that was under it. While a
half stands free, the next window that opens takes it. A window that another one covers whole, and the
home under a covered width, are not drawn. Each screen arranges itself by the width of its
window, not of the display: in a window of 1100 pixels or more a page says its first
number large at the left, as the answer of a figure does, with its other numbers and its
sentence under it, and its lists stand beside it; narrower, it is one column. A loose
window stays where it can be taken again: by the pointer or by the keys its bar stops under
the bar of the system and over the dock. A window comes forward when clicked, minimizes to the dock
and goes back one view at a time. On a computer the open windows come back after a reload in the
same place and size, the minimized ones still in the dock; no more than six, never another
person's, and never a form with a password or a code. A place that is gone is skipped, and an address
that opens a place wins. A menu is of the glass of a sheet. On a phone the same
app fills the screen: the icon of its app and its name at the top, in 52 pixels, and at the foot,
under the thumb, a back button of 56, which goes up one view or, at the first,
closes the app; the back gesture does the same. On a phone a table with a
state column puts the name and the state together on the first line and the
other fields below; another table wider than the phone scrolls sideways, with
a shade on the edge that hides columns.
On a computer the column of the sections of Settings stays beside the one
that is open, and the window is called Settings. On a phone, Settings opens
with its sections in a vertical list in groups, and each opens as a page with
a way back to the list; the filters of Services are a row of chips above what
they show.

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
turned on. A place shown from an earlier reading while the server reads it
again (Security, which takes seconds) says how long ago that was, and is
asked for every 3 seconds until the new one is there. The home says no age:
the small dial and the number of such a place stand there only from a
reading of the last two minutes, and are read again behind it. The foot of
the window says when it was read; when reading again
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
and the section's applications are the first one, the filter slides, and at the foot
are the recent files, the folders, the search and the button that adds. One file
downloads as it is; a folder or several chosen ones are one zip made as it is sent,
never kept on disk.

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

An installed app may have a site of its own behind the server's sign-in:
[`[forward_auth.apps]`](../reference/configuration.md#forward_auth) names its host
with `app`. A link or a service at that host with a `place` is the app: it stands
there, whatever section its manifest names, and its icon opens the site, signed in.

```toml
[[apps]]
name = "Tasks"
url = "https://tasks.home.example.org"
place = "everyday"

[forward_auth.apps.tasks]
host = "tasks.home.example.org"
app = "tasks"

[access.apps.tasks]   # who may open it
household = "open"
```

Without the `place`, the app stays in its section and opens its screen in paapeOS.
Another page of the same host, declared with a longer path, is a link of its own.
How the sign-in of an application stands is said in Security and in Settings, and
not on its icon.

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
`/networking` and `/monitoring` are their pages, with the same tabs. On a
computer the tabs stand on the line of the window's title, whichever tab is
read, and a page that scrolls does not take them along.

In a wide window the map is laid out for the room it has (the shell tells the
server the box, `&w=&h=` of [`GET /shell/figure`](../reference/api.md)): the
whole way from the internet to the machines is in sight at once. A machine is
a line as tall as its share of the height, down to 44 pixels, where its name,
what runs on it and its address stand on one line; with more machines than
that they stand in two columns, and a line to the second column passes between
two cards of the first. Only beyond that does the map scroll. No text of it is
under 12 pixels. A machine that only its address names stands after those that
have a name.

The map draws what paapeOS already knows: the inventory, the machines of the
pool, those a monitoring service or a cluster reports, and on each what runs
there. It goes from the internet to the router, to what joins the cables, to
the machines.

| On the map | Where it comes from |
|---|---|
| The router | A machine of the inventory with a `role` that says router, gateway or firewall, a service with a firewall, or the gateway the machines go out by |
| A switch, a wireless point | The `role` of a machine of the inventory |
| A cable | `[[topology.links]]`, or a neighbour reported by LLDP |
| A measured line, a switch detected, a meeting point | What the machines of the pool [measured](../how-to/measure-the-network.md) of the network they are on |
| A printer, a television, a console | A device that announces itself on the network, once its place is measured |
| Wi-Fi | A cable whose `label` says Wi-Fi or a frequency, or one that starts at a wireless point |
| What runs on a machine | The services and the links, each on the machines [it was found on](#where-a-service-runs), with the host that opens it; `runs_on` of a service when that names a machine and nothing was found; `runs` of the inventory |
| Other devices | The devices that answer and have no place on the drawing; without a measurement, the DHCP leases of no known machine |

A dashed line is a place that is not known. The list behind the map says of each
device found on the network where it is joined, how sure that is, and what no
measurement sees, then what moved lately. It ends with what is missing, and with nothing connected the screen says what to
connect first. See [the topology in the configuration](../reference/configuration.md#topologylinks).

### Where a service runs

paapeOS follows the address of each service and each link to the machine it is
on now, and reads that again every few seconds:

| The address | Leads to |
|---|---|
| A name (`*.svc`) or an address that a cluster gives a service, a load balancer's, a port of every machine | The machines of the pods behind that service: several when there are several |
| A host | The service of the ingress that names it, or the address that the route of a proxy (Traefik, Caddy, a tunnel) sends to |
| A service of the cluster without a selector | The address outside that it sends to, when the [role allows reading it](../reference/adapters.md#kubernetes) or a proxy that is read says where it sends the same host |
| An address of a machine | The machine of the inventory, of the pool or of the cluster that holds it |
| A name that the DNS filter or the name servers resolve | The machine that holds its address, unless a proxy may answer there |

What nobody tells is **Not known**, and never the machine of the proxy in front.
So is what the sources contradict each other about, or may:

- A name at port 80 or 443 of an address that has other names too, or while a
  proxy does not answer: who answers there may pass each name on. The machine's
  own name (`nas.example.org` of `nas`) is of the machine.
- A name of a cluster (`*.svc`) that two clusters have, or that one of them may
  have while it does not answer. When paapeOS runs in one of them, it is that
  one's.
- An address that two machines have.

An ingress whose host the name servers send to another machine is not believed:
it stayed behind when the program moved.

The machine and the host that opens the service are in its sheet, in Tools and
on the map. `runs_on` stays as you wrote it. When it names a machine and the
service was found on another, the one that was found is shown, and Settings >
Services lists the difference.

An icon opens an address that your browser reaches: the host of the entry of
[`[forward_auth.apps]`](../reference/configuration.md) that names the service,
else the host of the ingress or of the proxy's route that leads to it, else its
own address. A service that only a cluster reaches opens its sheet. A host
counts only when it leads to the same program: the port tells apart two programs
of one pod or on the network of one machine, and a route of some paths alone
does not make its host a way in.

Machines are told to viewers and operators, and to a member whom a rule lets
read the machines or the cluster. Any other member who may open a service has
its address and nothing of where it runs.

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
draws the home again; the core keeps the limits (six groups a page, sixteen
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
  A list whose heading says its own count ("6 volumes") is called by it, with the next one where both
  fit; its first block has the rows the others leave it, and the others three.
- **The action** is sent by its button. One that has something to fill in opens a sheet
  with its fields. Under 380 wide the button says its short form: the text of
  `<key>.short` in `locales/`, or else its first word.
  A second `main` form is a lesser button beside it on a computer, and words under the note
  on a phone. On a phone with a list that says its count, both are at the head of the list,
  which has the foot.
- **Nothing yet, and no answer.** An answer without a number is one of the two: the figure is
  its outline, dashed, and in the second case a part is cut from it, with the "×". How to write
  what is missing in the configuration file is for the terminal and the classic pages; what a
  program answered is behind **Details**.
- **While it is read**, the window has its name and its icon at once, a dashed disc with an arc
  that goes round (still with less motion), and what is being read, from `shell.reading.<place>`
  in `locales/`.
- **On a computer** it is in a window as any other, and the width of the window decides.
  From 1240: the answer in 400 at the left with the action under it, both in the middle
  of the height, the figure, and the list open in 340 at the right. From 980: a column of
  340, and the list is a button that opens a panel of 420 at the right. From 640, a half
  of a display: a column of up to 300. Narrower, as on a phone. A kind with a wide form
  (`figures::WIDE`) is drawn in it from 1100; it takes the middle and the right, and its
  list is always a button. The title, and the tabs of the network, are on the line of the
  window's bar.
- **The parts of a figure that lead somewhere** are controls that the server
  writes over the drawing, in the group `alvos`: a role, a name, and in
  `data-open` where it leads, as an icon of the home says it (`module:infra`), or
  in `data-target` a place as the API writes it (`{"kind":"network_filter","source":"dns"}`),
  which opens over this screen, in the same window; the way back leads to the part.
  `machine:<name>` is a machine, `part:<n>` the sheet of the row `n` of the list,
  `list` the list itself.
  The figure is one stop of Tab, the arrows go from part to part, and Enter or
  Space follows one.
- **The colours** are the theme's. The painters write one palette, the night's, and
  `glass.css` gives each of its colours the one of the theme: what is lit has the colour
  of the moon, a word the colour of the text, what is missing a shade of both.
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

No style of the shell has `:has()` on `#os`: with one, a browser styles the whole page
again at each change in a window, and a movement stops for two or three frames. The bar
and the home ask what stands beside them (`#bar:has(~#wins>.mapp)`), or the script sets a
class on `#os`, as `told` while a line stands under the home, and `covered` while windows
stand over the whole width.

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
