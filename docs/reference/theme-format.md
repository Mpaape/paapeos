# Shell themes and preferences: format 1

A theme of the visual shell ([ADR 27](../adr/0027-visual-shell.md)) is a
JSON document, never code. The built-in themes are such documents, read
only: editing one makes a copy. The reader is
`paapeos_core::shell::theme::Theme::from_value`; the server reads every
theme through it, whether it comes from an import, a person's own themes or
the store.

## Fields

Only `format`, `version`, `name` and `base` are required. What a theme
leaves out comes from the built-in theme of its base (Light for `light`,
Dark for `dark`).

| Field | Type and range | When missing | What it does |
|---|---|---|---|
| `format` | `"paapeos.theme"` | refused | Says the document is a theme |
| `version` | whole number, `1` | refused | Version of the format; a newer one is refused as "from a newer version" |
| `name` | text, 1 to 24 characters once cleaned | refused | Shown as text, never as markup. Control and hidden direction characters become spaces; runs of spaces become one |
| `base` | `"light"` or `"dark"` | refused | Shadows, highlights and the wallpaper's variant |
| `colors.*` | `"#rrggbb"` | from the base | See below |
| `transparency` | number, 0 to 100 | from the base (50) | The glass: 0 is opaque, 100 the most transparent |
| `corners` | number, 0 to 150 | from the base (100) | % of the normal radius; 0 is square |
| `glow.strength` | number, 0 to 100 | 0 | A thread of light inside the glass's edge and a halo; 0 is off |
| `glow.color`, `glow.color2` | `"#rrggbb"` | `colors.accent_glow`, `colors.accent` | The halo and the thread |
| `motion` | `"spring"`, `"smooth"`, `"glitch"`, `"none"` | from the base (`spring`) | How things open and close. With `none` every change is its last state at once, that of a [figure](../explanation/visual-shell.md#what-moves-and-when) too. A device that asks for less motion gets `none` |
| `wallpaper` | object | from the base (Tide) | See below |

Numbers with decimals are rounded.

### Colours

| Field | Where it shows |
|---|---|
| `accent` | Main button, switches that are on, the mark of what is chosen |
| `on_accent` | Text and icons on the accent |
| `accent_text` | Links |
| `accent_glow` | Selection highlight, the dot of something new |
| `surface` | The glass: windows, dock, popovers, notification centre |
| `background` | The opaque background of apps on a phone |
| `text`, `text_secondary` | Text on glass and on the background |
| `text_on_wallpaper` | The bar and the names drawn straight on the wallpaper |
| `attention` | Badge and indicator of something that needs attention |
| `focus` | Keyboard focus ring |

App icons are never recoloured: a theme only changes their frame.

### Wallpaper

| `kind` | Fields |
|---|---|
| `"built_in"` | `name`: `"horizon"`, `"city"`, `"tide"`, `"dune"`, `"mist"`, `"circuit"`, `"pane"`, `"orbit"`, each with a light and a dark variant, by `base`; and `"city-day"`, `"city-blue"`, `"city-graphite"`, the painted city in one light on any base |
| `"gradient"` | `colors`: 2 or 3 colours; `angle`: 0 to 360 (180) |

Both take `veil`, 0 to 80 (0): a plain layer over the wallpaper, white on a
light base and black on a dark one, so names on it can be read.

## Untrusted by default

1. Text longer than 32 768 bytes, or not JSON, is refused.
2. A new value is built from the known fields only; an unknown field is
   dropped, never kept.
3. A known field with a wrong value refuses the whole document, with a
   sentence and a `code` naming the field. Nothing is corrected in silence.
4. A colour is only `^#[0-9a-fA-F]{6}$`: names, `var()`, `url()`, `rgb()`
   and three digits are refused.
5. A number is a finite JSON number within its range; text with a number in
   it is refused.
6. There is no field for CSS, HTML, fonts or addresses, and there must
   never be one. What reaches a page is the variables the server computes,
   made only of numbers and colours.

## Contrast

`paapeos_core::shell::theme::measure` uses the WCAG 2 formula and asks
4.5:1 of five pairs:

| Pair | Backgrounds |
|---|---|
| `text`, `text_secondary`, `accent_text` (as shown on glass) | `background`; the glass over an app all dark (`#14171b`) and all light (`#f1f3f4`); the glass over the wallpaper |
| `on_accent` | `accent` |
| `text_on_wallpaper` | the wallpaper under its veil, in the bands where text sits (the bar and the names) |

On the wallpaper the 5th percentile of its colours counts, not the worst:
one lit window in a drawing does not fail a theme. What the glass does to the
colours behind it is counted, and its blur is not. `fix` changes, in this order: the lightness of the failing
colour, keeping its hue; then less transparency or more veil, five at a
time; and when glass and background share no readable text colour, the
background moves towards the glass.

The more transparent the glass, the closer secondary text and links come to
the main text (`t = transparency / 100`, `x = max(0, t − 0.5) × 130`):
the tint of a window is `1 − 0.62 t` opaque, that of a sheet 0.08 more, that
of the bar and the dock `1 − 0.8 t`; the blur is `8 + 30 t` px, secondary
text mixes `x`% of `text`, and links `min(100, 22 + x)`%.

The glass also changes what it lets through, so that a text is read wherever
it stands (`curve`): on a dark theme the contrast of the picture is brought to
0.55 and its brightness to 0.70, on a light one to 0.48 and 1.35. That is part
of the measure above.

## Pages with a navigation, and before the sign-in

The pages of tables and forms, and those of the sign-in, are drawn from the
same theme, served as `GET /theme.css`: the signed-in person's, and for
anybody else the server's default (`[interface] theme`). Their surfaces are
opaque steps from `background` towards `text`; `accent`, `accent_text`
(links) and `focus` are the theme's; the colours of a state (well, warning,
failure) go by its `base`. A theme that fails the check above is fixed
before it is drawn there, and every text reaches 4.5:1 on every surface.

## Built-in themes

| Id | Name | Colours from | Wallpaper |
|---|---|---|---|
| `cyberpunk` | Cyberpunk | the terminal's `cyberpunk` palette, with the amber of a figure's marks (`#ffc24b`) | City |
| `clear` | Clear | paapeOS | City by day |
| `deep-blue` | Deep blue | paapeOS | City in blue |
| `graphite` | Graphite | paapeOS | City in graphite |
| `light` | Light | paapeOS | Tide |
| `dark` | Dark | paapeOS | Tide |
| `synthwave` | Synthwave | Synthwave '84 (MIT) | Horizon |
| `cyberdream` | Cyberdream | Cyberdream (MIT) | Circuit |
| `tokyo-night` | Tokyo Night | the terminal's `tokyo-night` palette (Omarchy, MIT) | Pane |
| `fluoromachine` | Fluoromachine | Fluoromachine (MIT) | Orbit |

The first four are one material on one picture, each in a light of its own: the
control centre offers them. Only colours come from elsewhere; wallpapers, frames and the rest are
paapeOS's own. Every built-in passes the contrast check (a test enforces
it).

## A person's preferences

`GET` and `PUT /api/v1/shell/prefs` read and replace one document per
person:

```json
{
  "version": 2,
  "theme": "default",
  "auto": { "light": "light", "dark": "cyberpunk" },
  "accent": null,
  "wallpaper": "horizon",
  "transparency": 65,
  "themes": [{ "id": "t1", "doc": { "format": "paapeos.theme", "version": 1, "name": "Mine", "base": "dark" } }],
  "arrangement": {
    "pages": [["media", "own:1"], ["monitoring"]],
    "dock": ["svc:plex", "m:monitoring"],
    "undocked": ["s:games"],
    "groups": [{ "id": "own:1", "name": "Family" }],
    "names": { "media": "Films" },
    "places": { "svc:seerr": "own:1" },
    "order": { "media": ["svc:plex", "m:media"] },
    "hidden": ["web:old-wiki"],
    "menu": {
      "groups": ["personal", "media"],
      "places": { "m:vault": "personal" },
      "order": { "work": ["s:projects", "m:code"] },
      "off": ["m:ml"]
    }
  }
}
```

- `theme` is `default`, `auto` or a theme's id: a built-in one, or `t1`...
  `t999` for the person's own (at most 30). `default`, which a new document
  holds, is the server's default theme (`[interface] theme`), whatever it is
  at the time. `auto` follows the device's light or dark preference with the
  two themes in `auto`. A document of version 1 that says `auto` is read as
  `default`: there it was also what a person who had chosen nothing held.
- The answer also says `server_theme`, the id of the server's default theme.
  It is not part of the document: a `PUT` ignores it.
- `accent`, `wallpaper` and `transparency` are quick changes over the
  chosen theme; `null` keeps the theme's own.
- `arrangement` names groups (a section's id, or `own:<n>`) and apps by key:
  `m:<module>`, `s:<section>`, `svc:<service>`, `web:<name>`, `app:<app>`,
  `sys:<name>`. At most 8 pages of 6 groups, 16 apps in the dock, 24 own
  groups, 512 entries in each list; group names have 1 to 24 characters.
  A group or app that no longer exists is kept and simply not drawn.
- `arrangement.menu` is how the person arranged the menu
  ([ADR 92](../adr/0092-one-place-each.md)): `groups`, the groups in their
  order (`media`, `files`, `personal`, `work`, `network`, `system`; one that is
  not named comes after, in this order); `places`, the group a place was moved
  to; `order`, the places of a group in their order; and `off`, the modules
  turned off, each out of the menu, of the search and of the home until it is
  on again. `sys:settings` is never off: a document that says so is refused. A
  document without `menu` is one that arranged nothing, and stays so. What it
  gives for the caller is `GET /api/v1/shell/menu`.

The smallest valid theme:

```json
{ "format": "paapeos.theme", "version": 1, "name": "Minimal", "base": "dark" }
```
