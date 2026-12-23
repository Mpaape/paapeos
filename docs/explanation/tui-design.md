# Terminal interface design

`paapeos tui` is a front end like the web pages: it draws the screens the kernel builds (`/api/v1/ui/{module}`) and knows nothing about the services behind them. This document is the contract the code keeps; tests in `crates/paapeos-cli/src/tui/` check most of it with ratatui's `TestBackend`.

It is built on [ratatui](https://ratatui.rs) 0.30 with the crossterm backend, so one code path serves Linux, macOS and Windows, and its colours are the semantic tokens of [ratatui-bubbletea-theme](https://crates.io/crates/ratatui-bubbletea-theme) (the Charm palette), or those of [a theme](../reference/terminal-theme.md).

## Layout

```
 paapeOS ▸ https://paapeos.homelab.example  │  laptop · operator  │  updated 4s ago     header (1 line)
┌ Modules ─────────────┐┌ Infrastructure ─────────────────────────────────────────┐
│  Overview            ││  Home lab                                               │
│  Apps                ││  ● Every machine is up                                  │
│▸ Infrastructure      ││  3 machines · 12 workloads                              │   body
│  Storage             ││                                                         │
│  …                   ││▸ web/site      1/1  ● Up    ↻ Restart                   │
└──────────────────────┘└─────────────────────────────────────────────────────────┘
● Restarted: Deployment web/site                                                       status (1 line)
 q quit • ↑↓ move • tab module • enter open or act • r refresh • / filter • y copy …    keys (1 line)
```

- **Header**: the product, the server, who the server says you are (`/api/v1/whoami`) and how long ago the open module was loaded (`Loading…` while it loads). The time lives in the header, not in the footer, so a narrow terminal does not cut it.
- **Modules**: a sidebar of 24 columns from 96 columns on; below that, one line of tabs. The open module is marked by `▸` in the sidebar and by `[brackets]` in the tabs, not by colour alone.
- **Panel**: the screen's blocks, drawn by the same layout as the command line (`paapeos_cli::render`), with the screen's title on the border. The highlighted line has a `▸` and reverse video.
- **Status line**: the result of the last action, a copied command or a failed load: what happened, and its code.
- **Keys**: the main keys, cut at the terminal's width; `?` shows all of them.
- Below **60×15** the interface draws only a message with the size it needs and the size it has.

## Keys

| Key | What it does |
|---|---|
| `q`, `Esc`, `Ctrl-C` | Quit. `Esc` first closes the help, the dialog or clears the filter; `q` types into the filter while it is being edited; `Ctrl-C` always quits. |
| `↑` `↓`, `j` `k` | In the module list, open the previous or next module; in the panel, move the highlight. |
| `←` `→`, `h` `l` | Move the focus to the module list or to the panel. |
| `Tab`, `Shift-Tab` | Next or previous module, wherever the focus is. |
| `Enter` | In the module list, move to the panel. In the panel: on a row with `↻`, open the restart dialog; on a card that leads to another module, open it; on a conversation or a deck, open it over the tab. When the module could not be loaded and the line does nothing of its own: what to do about it, the code and the cause (`r` tries again). |
| `Esc`, `Backspace` | From a task, a machine, a conversation or a deck: back to where it was opened, the highlight where it was. |
| `PgUp` `PgDn`, `g` `G`, `Home` `End` | Move the highlight by ten lines, to the top, to the bottom. |
| `r` | Load the open module again. |
| `R` | Load every module already opened, and who you are, again. |
| `/` | Filter the panel: only lines that hold the text (any case) stay, with the headings of their blocks. `Enter` keeps the filter, `Esc` clears it. |
| `y` | Copy the command that shows what is highlighted (`paapeos infra`, `paapeos restart web/deployment/site`) with the terminal's clipboard sequence (OSC 52), and show it on the status line, for terminals that do not support it. |
| `?` | Show every key; any key closes it. |
| mouse | With `--mouse`: a click on a module or a tab opens it, a click on a line highlights it, the wheel moves the highlight. |

The keys are also listed in the `//!` documentation of `paapeos_cli::tui`.

## Opened places

A conversation, a deck and a review are screens the server draws for a place (`POST /api/v1/ui/open`), stacked over their tab: `Enter` goes on, `Esc` goes back one, `r` loads again and `y` copies `paapeos messages show` or `paapeos study cards` or `review`. A button that says where to go once done leads there, so a review runs card by card; one that leads nowhere, such as deleting the deck, goes back to where the place was opened; on a card's front the highlight starts on the way to the answer. A row with several buttons, such as the grades, is drawn one button a line. An answer that arrives for a place already left is ignored. A line longer than the panel, such as a message or a card's answer, goes on in the rows below it, between words, and again when the terminal is resized; in the tabs a line still ends at the edge. The interface has no text box: writing a reply or a card stays a command.

## Invariants

1. **Never blocks on the network.** Keys are read on a thread of their own; every request (a screen, `whoami`, a restart) runs in a task and comes back as a message on a channel. The open module is refreshed every `--interval` seconds (15), and a module already loading is not asked again.
2. **A failure keeps what was there.** When a load fails, the lines already shown stay and the status line says what happened and its code (`✖ The server is not answering. · C-NET-000`), in the words every client uses ([ADR 60](../adr/0060-failures-and-reports.md)). When a refresh works again the line goes away by itself. A failure that is not a refusal is kept for `paapeos report`; so is where the interface ended, when it ends by itself.
3. **Nothing changes without a yes.** A button that asks a question opens a dialog with it; a restart always opens one that names the kind, the namespace and the name; only `y` or `Enter` confirms, and `n`, `Esc` or `q` cancel. The server checks the role and audits the attempt either way; the outcome (`Restarted`, `Refused`, `Failed`) shows on the status line and the module is loaded again.
4. **Actions come only from the screen.** A row can restart only when the kernel put a `↻` command on it, which it does only for an operator and an allowed namespace. The interface adds no action of its own.
5. **Colour is never the only sign.** Every state has its symbol: `●` up, `▲` degraded, `✖` down or failed, `○` unknown, empty or not configured, `↻` an action. With `--no-color`, `NO_COLOR` or `color = false`, the interface keeps weight, underline, dim and reverse video, and the symbols.
6. **Text from the server is cleaned.** Control characters and bidirectional overrides from providers are shown escaped, never sent to the terminal.
7. **No half interface.** With `TERM=dumb`, or when the input or output is not a terminal, `paapeos tui` refuses with a message and suggests `paapeos ui <module>` or `--json`. The terminal is always restored on exit, also after a panic.
8. **Same words as the command line.** Every text comes from `locales/{en,es,pt}.toml` (keys `tui.*`, `cli.*`, `nav.*`) in the language of `--lang`, and the screens come from the server in the same language.

## Colours

| Token | Charm colour | Used for |
|---|---|---|
| success | green | `●`, healthy, a meter below 75% |
| warning | amber | `▲`, degraded, a meter from 75%, the restart dialog |
| error | red, bold | `✖`, down, failed, a meter from 90% |
| muted | grey | notes, column headings, footers, `○` |
| accent | pink, bold | titles, keys in the footer, codes and addresses |
| focused border | blue | the focused pane, links and `↻` actions |
| selected | bold on dark grey | the highlighted line and the open module |

## Testing

- `tui::app` is pure: a key, an answer or a tick is a `Msg`, and `App::update` returns the effects to carry out. Tests drive keys and answers and check the state and the effects.
- `tui::view` draws on ratatui's `TestBackend`: tests check the header, the sidebar and tabs at both widths, the size message, the dialog, the help and mouse hits.
- `render` has a snapshot of a screen drawn as plain text.
