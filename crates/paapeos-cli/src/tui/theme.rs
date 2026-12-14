//! Colours of the terminal interface, as semantic tokens.
//!
//! The palette is the Charm one of `ratatui-bubbletea-theme`; without colour
//! (`NO_COLOR`, `--no-color`, `color = false`) every token keeps only its
//! weight, underline or reverse video, and the symbols carry the meaning.

use crate::render::Role;
use ratatui::style::{Modifier, Style};
use ratatui_bubbletea_theme::Theme as Bubble;

/// The styles of the interface.
#[derive(Debug, Clone, Copy)]
pub struct Theme {
    bubble: Bubble,
    color: bool,
}

impl Theme {
    /// The theme, with or without colour.
    #[must_use]
    pub fn new(color: bool) -> Theme {
        Theme {
            bubble: Bubble::default(),
            color,
        }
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
