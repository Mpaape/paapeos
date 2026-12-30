# 27. The visual shell draws the API, keeps only each person's preferences

Date: 2026-12-17. Status: proposed. Amended by [ADR 86](0086-signing-in-without-a-token.md): the default theme is the approved one, and the pages outside the shell take the same theme. Amended by [ADR 92](0092-one-place-each.md): what the home and "All apps" hold. Amended 2026-12-30: [the shell in glass](#amendment-the-shell-in-glass).

## Context

The roadmap's fifth step is the visual shell: a desktop and a phone, drawn
from the API (premise 3: the shell holds no logic of its own). The owner
approved a working prototype: one icon per group, never fanned nor
overlapping; the real logos of real apps; little information per screen,
with more revealed one layer at a time; a launcher grouped by function with
A to Z beside it; a Services explorer (by function or by machine, then the
sheet of one service); editable themes, the neon ones among them, with
wallpapers and transparency. The prototype held example data and computed
everything in the browser. The current interface (server-rendered pages,
ADR 2) must stay as it is until the shell is ready.

## Decision

1. **Behind a setting.** `[server] shell = false` by default. While it is
   off every shell route answers `404` and nothing else changes. On, the
   shell is served at `/shell`; the current pages stay where they are.
2. **Drawn from the API only.** The home screen's groups are the sections
   the API announces (`GET /api/v1/sections`), so a new section reaches the
   shell with no code change; a group's apps are the section's own screen,
   the registry's services that feed it, the web apps of that category and
   the installed apps placed in it. Windows draw module screens
   (`/api/v1/ui/{module}`), places (`/api/v1/ui/open`) and run commands
   (`/api/v1/commands`). The health indicator, the notification centre and
   the "no data since HH:MM" state come from the overview, notifications
   and events. What a service needs and what uses it is only what the API
   knows; nothing is guessed.
3. **Rust renders, the browser only interacts.** The server draws the page
   in Rust, the theme as a stylesheet of variables, and the wallpapers as
   SVG. One static script (`/shell/assets/shell.js`), under the existing
   content security policy (no inline script or style, no request to any
   other origin), opens and closes things, moves windows and draws the
   blocks of a screen with DOM text nodes, never markup.
4. **Themes are documents validated in the core.** A theme is JSON
   (`paapeos.theme`, version 1), read by `paapeos_core::shell::theme`
   strictly: known fields only, `#rrggbb` colours, numbers in range, a
   closed list of wallpapers, the whole document refused with the field
   named. The WCAG 2 contrast of five pairs (text, secondary text, links,
   text on the accent, names on the wallpaper) is measured there, and
   "fix" changes the least it can. The built-in Cyberpunk and Tokyo Night
   are derived from the terminal's palettes, which now live in the core
   (`palette::BUILT_IN`), so the two interfaces share one source.
5. **The only state is each person's preferences.** Their theme, their own
   themes (at most 30), quick changes (accent, wallpaper, transparency) and
   the arrangement of their home screen (pages, dock, own groups, names,
   places, order, hidden apps) are kept on the server per person, under
   `shell.prefs/<person>` in the state store, written with a browser
   session's CSRF token and read back through the same strict reader. In
   open mode nobody keeps anything; the defaults are drawn.
6. **The logos are the dashboard-icons collection's** (Apache-2.0), served
   by the server, with the attribution in `crates/paapeos-web/assets/shell/logos/NOTICE.md`.
   An app without a logo gets the glyph of its group; a section icon the
   shell does not know is a neutral shape.

When the shell is on it is the installed application: the manifest starts
at `/shell` (its `id` stays `/`, so an installation already made is the same
application), a person who signs in with no page asked for lands there, and
the shell's script registers the worker of [ADR 5](0005-installable-app-and-service-worker.md).
It does not register one when the page came with a program's own credential
(the desktop and Android applications load it through their proxy).

## Consequences

- A section, a service, a web app or an installed app appears in the shell
  without any change to it; nothing the prototype showed as an example
  remains.
- The shell adds no rule about the lab: it can only do what a screen's
  commands let any front end do.
- A person's arrangement follows them across devices. It names groups and
  apps; one that disappears is simply not drawn, and comes back if it
  returns.
- The prototype's image wallpaper (a photo kept on one device) is left out:
  there is nowhere to keep a photo per device on the server yet.
- The shell needs JavaScript for windows, menus and edit mode; without it
  the page still shows the groups and links to the current interface.

## Alternatives

- **A single-page app built with a framework and a bundler.** It would
  bring a build step outside Rust and move rendering to the browser.
- **The browser computing themes and contrast, as the prototype did.** Two
  implementations of the same rules would drift; the core already has the
  palette and the contrast formula.
- **Keeping preferences in the browser.** They would not follow a person
  to another device, and a shared computer would mix people's screens.

## Amendment: the shell in glass

2026-12-30. The owner found the desktop poor: small windows over the home, flat dark boxes, the same things on the home,
in the dock and in "All apps". The new drawing was shown to them, and this is what it decides.

1. **One material, computed.** The glass blurs, brings the contrast and the brightness of what is behind it to a band, and
   carries a tint. The core holds that curve and counts it in the measure of contrast, so a thinner tint is still read. The
   four themes on the city are one glass in four lights; the default stays the approved one.
2. **A window takes the width there is**, between the bar and the dock, and two share it. This replaces the small window over
   the home, and the screen with a figure that left its window ([ADR 88](0088-one-figure-a-screen.md)). A screen
   arranges itself by the width of its window: a page in a wide one says its first number large at the left, as the answer
   of a figure does, and its lists stand beside it. The map of the network is laid out by the server for the box the shell
   tells it, so that all of it is in sight; the shell still decides nothing about the network.
3. **Each thing is in one of the home, the bar and "All apps".** The groups were the shelves of "All apps" again: the home
   shows those a person made something of, which stay where they put them. The dock has the places of every day. The home has
   glasses, each with one number that was read. Nothing is drawn as an example.
4. **The lens is an extra.** It is on where an SVG filter applies to what is behind an element, and is never what makes a text readable.
   Phones have the blur, weak devices a tint, and each person may choose the tint for a device.
5. **What belongs to a device is kept by it.** Less motion and no blur, chosen in the control centre, are of that browser. The rest
   is kept by the server, as before.

### Consequences

- `transparency` of a theme covers a wider range than before: the same number is a thinner tint, and as readable.
- An arrangement has `undocked`, and its dock up to 16 apps. A document from before is read as it was.
- The painted city is served in four files, 100 to 200 kB each; a browser loads the one of its theme.
- What has neither a logo of the collection nor a figure of what it does wears its first letter, on a plate of one of eight
  colours chosen by its name. No mark of a product is drawn from memory, and no two things share one grey square.

### Alternatives

- **A theme that only changes colours over the night picture.** A light glass over a dark city is grey: the picture has to change with it.
- **A filter over the picture in the page.** It costs a phone at each repaint, and Safari draws it otherwise. The pictures are graded once.
- **Pieces of the dock that merge when touched.** Drawn, and left out: it needs a new outline at each frame.
- **To store "no blur" with the person.** A person has a strong computer and a weak television.
