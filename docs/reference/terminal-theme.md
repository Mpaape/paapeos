# Terminal themes

A theme is a TOML file of colours. `paapeos theme` manages them
([command line](cli.md#paapeos-theme-listuseaddremove)); a person's own are
the `.toml` files in `themes/` beside the configuration file, so writing one
there is enough.

## The file

```toml
background = "#08070f"     # required
foreground = "#f0f4ff"     # required
accent = "#ff2f92"         # titles, and where a meter ends
selection = "#2a1640"      # behind the highlighted line, the track of a bar
muted = "#7d86b5"          # text of less importance, borders

red = "#ff4d5e"            # failures
green = "#5dfc8b"          # what works
yellow = "#ffb52e"         # what needs attention
blue = "#4d8dff"
magenta = "#ff2f92"
cyan = "#27e3ff"           # keys, now, and where a meter begins
# also black, white, and bright_ before each of the eight
```

Colours are `#rrggbb`. `color0` to `color15` are accepted in place of the
names, and so is an Alacritty theme (`[colors.primary]`, `[colors.normal]`,
`[colors.bright]`). What a theme leaves out is filled in, and keys that are
not colours of this list are ignored: this is the `colors.toml` of
[Omarchy](https://omarchy.org)'s themes, and those work as they are.

## What a theme cannot change

- Text, states and keys are moved towards the text colour until their
  contrast with the background is at least 4.5:1.
- A failure is red even in a theme of a single hue, and every state also has
  a symbol.
- `--no-color` and `NO_COLOR` turn every theme off.

## What a figure takes from it

A meter goes from `cyan` to `accent` along its length, on a track of
`selection`. `yellow` and `red` are only for what is wrong: past a limit, and
stopped. The bar at the top and the chosen row are `background` with some of
`selection` in it. See [the terminal interface](../explanation/tui-design.md).

## Motion

A meter moves to its new value in a few frames when a reading changes, and
nothing moves at rest. To stop that too, in `config.toml`, beside `theme`:

```toml
theme = "tokyo-night"
motion = false        # true when absent
```

It is no key of a theme file: a theme changes colours and nothing else.

## Terminals with fewer colours

| Terminal | What it shows |
|---|---|
| `COLORTERM=truecolor`, Windows Terminal, kitty, Ghostty | the theme |
| `TERM` with `256color` | the closest of the 256 |
| the Linux console (`TERM=linux`), a screen without a graphical system | its sixteen colours, redefined to the theme's; they go back on leaving. Figures in half cells, with square corners |
| any other | its own sixteen |

## Built in

`paapeos` (the look without a theme), `cyberpunk`, and the themes that ship
with Omarchy, under its MIT license. Themes of its community are not
included, because many declare no license; add the ones you want:

```sh
paapeos theme add https://github.com/someone/omarchy-ash-theme
paapeos theme use ash
```
