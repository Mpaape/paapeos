//! Colours of the terminal interface, as semantic tokens.
//!
//! The palette is the Charm one of `ratatui-bubbletea-theme`, or a theme's
//! ([`crate::themes`]), in as many colours as the terminal has; without colour
//! (`NO_COLOR`, `--no-color`, `color = false`) every token keeps only its
//! weight, underline or reverse video, and the symbols carry the meaning.

use crate::render::Role;
use crate::themes::Depth;
use paapeos_core::presentation::palette::{Palette, Rgb};
use ratatui::style::{Color, Modifier, Style};
use ratatui_bubbletea_theme::{Palette as BubblePalette, Symbols, Theme as Bubble};

/// The styles of the interface.
#[derive(Debug, Clone, Copy)]
pub struct Theme {
    bubble: Bubble,
    color: bool,
    base: Style,
    keys: Style,
    ramp: Ramp,
    console: bool,
}

/// What a measure is painted with: from one colour to another along it, on
/// a track.
#[derive(Debug, Clone, Copy)]
enum Ramp {
    /// No colour: length and texture carry it.
    Plain,
    /// The sixteen of the terminal.
    Few,
    /// A colour of its own for each cell.
    Fine {
        low: Rgb,
        high: Rgb,
        depth: Depth,
        track: Color,
        /// A solid colour behind a whole line: the bar, and the chosen row.
        grounds: Option<(Color, Color)>,
    },
}

/// The two ends of paapeOS's own look, without a theme.
const OWN_RAMP: (Rgb, Rgb) = (Rgb(0x27, 0xe3, 0xff), Rgb(0xff, 0x2f, 0x92));

/// The colour `t` of the way from `a` to `b`.
fn mix(a: Rgb, b: Rgb, t: f64) -> Rgb {
    let t = t.clamp(0.0, 1.0);
    // Between two bytes, so the cast cannot truncate.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let one = |a: u8, b: u8| (f64::from(a) + (f64::from(b) - f64::from(a)) * t).round() as u8;
    Rgb(one(a.0, b.0), one(a.1, b.1), one(a.2, b.2))
}

/// A colour as this terminal can show it.
fn shown(Rgb(r, g, b): Rgb, depth: Depth) -> Color {
    if depth == Depth::True {
        Color::Rgb(r, g, b)
    } else {
        Color::Indexed(Rgb(r, g, b).to_256())
    }
}

/// The sixteen colours by what they mean, for a terminal with no more. On
/// the Linux console a theme redefines them.
fn sixteen(accent: Color) -> BubblePalette {
    BubblePalette {
        foreground: Color::Reset,
        muted: Color::DarkGray,
        accent,
        success: Color::Green,
        warning: Color::Yellow,
        error: Color::Red,
        border: Color::DarkGray,
        focused_border: accent,
        selected_background: Color::Reset,
    }
}

impl Theme {
    /// The theme, with or without colour.
    #[must_use]
    pub fn new(color: bool) -> Theme {
        Theme {
            bubble: Bubble::default(),
            color,
            base: Style::new(),
            keys: Bubble::default().help_key,
            ramp: if color { Ramp::Few } else { Ramp::Plain },
            console: false,
        }
    }

    /// The same for a terminal that shows this many colours, where only the
    /// Linux console draws with fewer characters.
    #[must_use]
    pub fn on(mut self, depth: Depth) -> Theme {
        self.console = depth == Depth::Console;
        self
    }

    /// A theme's colours, or paapeOS's own look without one, in as many
    /// colours as the terminal has.
    #[must_use]
    pub fn of(palette: Option<&Palette>, depth: Depth) -> Theme {
        let few = matches!(depth, Depth::Basic | Depth::Console);
        let (colours, base) = match palette {
            _ if few => (sixteen(Color::Cyan), Style::new()),
            None => {
                let own = |colour| match colour {
                    Color::Rgb(r, g, b) => shown(Rgb(r, g, b), depth),
                    other => other,
                };
                let charm = BubblePalette::CHARM;
                let colours = BubblePalette {
                    foreground: own(charm.foreground),
                    muted: own(charm.muted),
                    accent: own(charm.accent),
                    success: own(charm.success),
                    warning: own(charm.warning),
                    error: own(charm.error),
                    border: own(charm.border),
                    focused_border: own(charm.focused_border),
                    selected_background: own(charm.selected_background),
                };
                (colours, Style::new())
            }
            Some(p) => {
                let colours = BubblePalette {
                    foreground: shown(p.text(), depth),
                    muted: shown(p.muted(), depth),
                    accent: shown(p.title(), depth),
                    success: shown(p.success(), depth),
                    warning: shown(p.warning(), depth),
                    error: shown(p.error(), depth),
                    border: shown(p.border(), depth),
                    focused_border: shown(p.title(), depth),
                    selected_background: shown(p.selection, depth),
                };
                let base = Style::new()
                    .bg(shown(p.background, depth))
                    .fg(shown(p.text(), depth));
                (colours, base)
            }
        };
        let ramp = match palette {
            _ if few => Ramp::Few,
            Some(p) => Ramp::Fine {
                low: p.ansi[6],
                high: p.accent,
                depth,
                track: shown(p.selection, depth),
                grounds: Some((
                    shown(mix(p.background, p.selection, 0.3), depth),
                    shown(mix(p.background, p.selection, 0.6), depth),
                )),
            },
            None => Ramp::Fine {
                low: OWN_RAMP.0,
                high: OWN_RAMP.1,
                depth,
                track: colours.selected_background,
                grounds: None,
            },
        };
        let mut bubble = Bubble::new(colours, Symbols::default());
        if few {
            bubble.selected = Style::new().add_modifier(Modifier::REVERSED | Modifier::BOLD);
        }
        // A key is what a finger holds: the theme's cyan, as far as it is read.
        let keys = match palette {
            Some(p) if !few => Style::new()
                .fg(shown(p.readable(p.ansi[6]), depth))
                .add_modifier(Modifier::BOLD),
            _ => bubble.help_key,
        };
        Theme {
            bubble,
            color: true,
            base,
            keys,
            ramp,
            console: depth == Depth::Console,
        }
    }

    /// Whether the terminal has only the characters of a text console: no
    /// braille, no eighths of a cell, no rounded corners.
    #[must_use]
    pub fn console(&self) -> bool {
        self.console
    }

    /// Whether a solid colour behind a cell can be seen, so that the track
    /// of a bar may be one.
    #[must_use]
    pub fn grounds(&self) -> bool {
        matches!(self.ramp, Ramp::Fine { .. })
    }

    /// A measure, `t` of the way along its scale from 0 to 1.
    #[must_use]
    pub fn measure(&self, t: f64) -> Style {
        match self.ramp {
            Ramp::Plain => Style::new(),
            Ramp::Few if t < 0.4 => Style::new().fg(Color::Cyan),
            Ramp::Few if t < 0.7 => Style::new().fg(Color::Blue),
            Ramp::Few => Style::new().fg(Color::Magenta),
            Ramp::Fine {
                low, high, depth, ..
            } => Style::new().fg(shown(mix(low, high, t), depth)),
        }
    }

    /// What a measure has not reached, as a line.
    #[must_use]
    pub fn track(&self) -> Style {
        match self.ramp {
            Ramp::Plain => Style::new().add_modifier(Modifier::DIM),
            Ramp::Few => Style::new().fg(Color::DarkGray),
            Ramp::Fine { track, .. } => Style::new().fg(track),
        }
    }

    /// The same as the colour behind a bar, where one can be seen.
    #[must_use]
    pub fn track_ground(&self) -> Style {
        match self.ramp {
            Ramp::Fine { track, .. } => Style::new().bg(track),
            _ => Style::new(),
        }
    }

    /// Now: the end of a scale of time.
    #[must_use]
    pub fn now(&self) -> Style {
        let bold = Style::new().add_modifier(Modifier::BOLD);
        self.pick(self.measure(0.0).patch(bold), bold)
    }

    /// Behind the bar at the top.
    #[must_use]
    pub fn bar(&self) -> Style {
        match self.ramp {
            Ramp::Fine {
                grounds: Some((bar, _)),
                ..
            } => Style::new().bg(bar),
            _ => Style::new(),
        }
    }

    /// Behind the row that is chosen in a figure; the mark at its start says
    /// it without colour.
    #[must_use]
    pub fn chosen(&self) -> Style {
        match self.ramp {
            Ramp::Fine {
                grounds: Some((_, row)),
                ..
            } => Style::new().bg(row),
            _ => Style::new(),
        }
    }

    /// The name of the system in the bar.
    #[must_use]
    pub fn brand(&self) -> Style {
        let style = Style::new().add_modifier(Modifier::BOLD | Modifier::ITALIC);
        match self.ramp {
            Ramp::Plain => style,
            _ => self
                .measure(0.0)
                .patch(style)
                .add_modifier(Modifier::REVERSED),
        }
    }

    /// Behind everything.
    #[must_use]
    pub fn base(&self) -> Style {
        self.base
    }

    fn pick(&self, colored: Style, plain: Style) -> Style {
        if self.color {
            colored
        } else {
            plain
        }
    }

    /// The style of a piece of text.
    #[must_use]
    pub fn role(&self, role: Role) -> Style {
        let b = &self.bubble;
        match role {
            Role::Plain => self.pick(b.text, Style::new()),
            Role::Muted => self.pick(b.muted, Style::new().add_modifier(Modifier::DIM)),
            Role::Heading => self.pick(
                b.title.add_modifier(Modifier::UNDERLINED),
                Style::new().add_modifier(Modifier::BOLD | Modifier::UNDERLINED),
            ),
            Role::Strong => self.pick(
                b.text.add_modifier(Modifier::BOLD),
                Style::new().add_modifier(Modifier::BOLD),
            ),
            Role::Good => self.pick(b.success, Style::new()),
            Role::Warn => self.pick(b.warning, Style::new()),
            Role::Bad => self.pick(
                b.error.add_modifier(Modifier::BOLD),
                Style::new().add_modifier(Modifier::BOLD),
            ),
            Role::Accent => self.pick(b.focused_border, Style::new()),
            Role::Code => self.pick(b.accent, Style::new()),
        }
    }

    /// The highlighted line or module.
    #[must_use]
    pub fn selected(&self) -> Style {
        self.pick(
            self.bubble.selected,
            Style::new().add_modifier(Modifier::REVERSED | Modifier::BOLD),
        )
    }

    /// A border, focused or not.
    #[must_use]
    pub fn border(&self, focused: bool) -> Style {
        match (self.color, focused) {
            (true, true) => self.bubble.focused_border,
            (true, false) => self.bubble.border,
            (false, true) => Style::new().add_modifier(Modifier::BOLD),
            (false, false) => Style::new().add_modifier(Modifier::DIM),
        }
    }

    /// A key in the footer.
    #[must_use]
    pub fn key(&self) -> Style {
        self.pick(
            self.keys,
            Style::new().add_modifier(Modifier::BOLD),
        )
    }

    /// A key's description in the footer.
    #[must_use]
    pub fn key_description(&self) -> Style {
        self.pick(self.bubble.help_desc, Style::new())
    }

    /// The title of a panel or a dialog.
    #[must_use]
    pub fn title(&self) -> Style {
        self.pick(self.bubble.title, Style::new().add_modifier(Modifier::BOLD))
    }
}
