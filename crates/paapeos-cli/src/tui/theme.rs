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
        }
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
        let mut bubble = Bubble::new(colours, Symbols::default());
        if few {
            bubble.selected = Style::new().add_modifier(Modifier::REVERSED | Modifier::BOLD);
        }
        Theme {
            bubble,
            color: true,
            base,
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
            self.bubble.help_key,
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
