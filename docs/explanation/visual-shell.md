# The visual shell

The visual shell is paapeOS's desktop and phone: a home screen of groups, a
dock, windows, a launcher, search, a Services explorer, a notification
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
the same name.
