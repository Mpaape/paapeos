//! The colours of a terminal theme, as data.
//!
//! [`Palette::parse`] reads the two files theme collections publish: a flat
//! `colors.toml` (`background = "#1a1b26"`, `red = ...` or `color1 = ...`),
//! the format of Omarchy's themes, and Alacritty's `[colors.primary]`,
//! `[colors.normal]` and `[colors.bright]`. A theme is untrusted: only
//! colours are read from it, and anything else is ignored.
//!
//! What people must be able to read is not left to the theme: the semantic
//! colours ([`Palette::error`], [`Palette::muted`]...) are moved towards the
//! text colour until they stand out from the background, and an error never
//! looks like a success.

use std::fmt;

macro_rules! omarchy {
    ($name:literal) => {
        (
            $name,
            include_str!(concat!("../../themes/omarchy/", $name, ".toml")),
        )
    };
}

/// The built-in themes, as `(name, colors.toml)`: the terminal's themes and
/// the source of the visual shell's own (see `themes/README.md` in this
/// crate). One list, so the two interfaces cannot drift apart.
pub const BUILT_IN: &[(&str, &str)] = &[
    ("cyberpunk", include_str!("../../themes/cyberpunk.toml")),
    omarchy!("anduril-bluechip"),
    omarchy!("catppuccin"),
    omarchy!("catppuccin-latte"),
    omarchy!("ethereal"),
    omarchy!("everforest"),
    omarchy!("flexoki-light"),
    omarchy!("gruvbox"),
    omarchy!("hackerman"),
    omarchy!("jade-horse"),
    omarchy!("kanagawa"),
    omarchy!("last-horizon"),
    omarchy!("lumon"),
    omarchy!("lupine"),
    omarchy!("matte-black"),
    omarchy!("miasma"),
    omarchy!("nord"),
    omarchy!("retro-82"),
    omarchy!("ristretto"),
    omarchy!("rose-pine"),
    omarchy!("solitude"),
    omarchy!("starship"),
    omarchy!("tokyo-night"),
    omarchy!("vantablack"),
    omarchy!("white"),
];

/// The `colors.toml` of a built-in theme.
#[must_use]
pub fn built_in(name: &str) -> Option<&'static str> {
    BUILT_IN
        .iter()
        .find(|(known, _)| *known == name)
        .map(|(_, text)| *text)
}

/// The largest theme file read, in bytes.
pub const MAX_THEME_BYTES: usize = 64 * 1024;

/// The least contrast (WCAG) of anything meant to be read.
const READABLE: f64 = 4.5;

/// A colour.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Rgb(pub u8, pub u8, pub u8);

impl fmt::Display for Rgb {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "#{:02x}{:02x}{:02x}", self.0, self.1, self.2)
    }
}

impl Rgb {
    /// Reads `#rrggbb`, `0xrrggbb` or `rrggbb`.
    #[must_use]
    pub fn parse(text: &str) -> Option<Rgb> {
        let text = text.trim();
        let hex = text
            .strip_prefix('#')
            .or_else(|| text.strip_prefix("0x"))
            .unwrap_or(text);
        if hex.len() != 6 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let value = u32::from_str_radix(hex, 16).ok()?;
        let [_, r, g, b] = value.to_be_bytes();
        Some(Rgb(r, g, b))
    }

    /// Relative luminance, from 0 (black) to 1 (white).
    #[must_use]
    pub fn luminance(self) -> f64 {
        let channel = |value: u8| {
            let value = f64::from(value) / 255.0;
            if value <= 0.040_45 {
                value / 12.92
            } else {
                ((value + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * channel(self.0) + 0.7152 * channel(self.1) + 0.0722 * channel(self.2)
    }

    /// The contrast between two colours, from 1 to 21.
    #[must_use]
    pub fn contrast(self, other: Rgb) -> f64 {
        let (a, b) = (self.luminance(), other.luminance());
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    /// This colour with `tenths` tenths of another mixed in.
    fn mix(self, other: Rgb, tenths: u16) -> Rgb {
        let channel = |a: u8, b: u8| {
            let mixed = (u16::from(a) * (10 - tenths) + u16::from(b) * tenths) / 10;
            u8::try_from(mixed).unwrap_or(u8::MAX)
        };
        Rgb(
            channel(self.0, other.0),
            channel(self.1, other.1),
            channel(self.2, other.2),
        )
    }

    fn distance(self, other: Rgb) -> u32 {
        let square = |a: u8, b: u8| u32::from(a.abs_diff(b)).pow(2);
        square(self.0, other.0) + square(self.1, other.1) + square(self.2, other.2)
    }

    /// The closest of the 240 fixed colours of a 256-colour terminal.
    #[must_use]
    pub fn to_256(self) -> u8 {
        const STEPS: [u8; 6] = [0, 95, 135, 175, 215, 255];
        let mut best = (u32::MAX, 16);
        for index in 16..=255u8 {
            let colour = if index < 232 {
                let cube = usize::from(index - 16);
                Rgb(STEPS[cube / 36], STEPS[cube / 6 % 6], STEPS[cube % 6])
            } else {
                let grey = 8 + 10 * (index - 232);
                Rgb(grey, grey, grey)
            };
            let distance = self.distance(colour);
            if distance < best.0 {
                best = (distance, index);
            }
        }
        best.1
    }
}

/// Why a theme file was refused.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum PaletteError {
    /// It is larger than [`MAX_THEME_BYTES`].
    #[error("the theme file is too large")]
    TooLarge,
    /// It is not TOML.
    #[error("the theme file is not TOML: {0}")]
    Syntax(String),
    /// It has no background or text colour.
    #[error("the theme has no colour {0}")]
    Missing(&'static str),
    /// A colour is not written `#rrggbb`.
    #[error("the colour {0} is not written as #rrggbb")]
    Colour(String),
}

/// The colours of a theme: a terminal's sixteen, and the few beside them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Palette {
    /// Behind everything.
    pub background: Rgb,
    /// Text.
    pub foreground: Rgb,
    /// What the theme is known by.
    pub accent: Rgb,
    /// Behind the highlighted line.
    pub selection: Rgb,
    /// The sixteen colours every terminal program knows by number.
    pub ansi: [Rgb; 16],
}

/// The names of the sixteen colours in a flat `colors.toml`.
const NAMES: [&str; 16] = [
    "black",
    "red",
    "green",
    "yellow",
    "blue",
    "magenta",
    "cyan",
    "white",
    "bright_black",
    "bright_red",
    "bright_green",
    "bright_yellow",
    "bright_blue",
    "bright_magenta",
    "bright_cyan",
    "bright_white",
];

/// The colours a theme that leaves some out gets: xterm's.
const FALLBACK: [Rgb; 8] = [
    Rgb(0, 0, 0),
    Rgb(205, 49, 49),
    Rgb(13, 160, 90),
    Rgb(200, 150, 20),
    Rgb(60, 120, 220),
    Rgb(188, 63, 188),
    Rgb(17, 150, 185),
    Rgb(229, 229, 229),
];

impl Palette {
    /// Reads a theme file, in either format.
    ///
    /// # Errors
    ///
    /// Any [`PaletteError`].
    pub fn parse(text: &str) -> Result<Palette, PaletteError> {
        if text.len() > MAX_THEME_BYTES {
            return Err(PaletteError::TooLarge);
        }
        let table: toml::Table = text
            .parse()
            .map_err(|e: toml::de::Error| PaletteError::Syntax(e.message().to_string()))?;
        match table.get("colors").and_then(toml::Value::as_table) {
            Some(colors) if !table.contains_key("background") => Self::nested(colors),
            _ => Self::flat(&table),
        }
    }

    fn flat(table: &toml::Table) -> Result<Palette, PaletteError> {
        let get = |names: &[&str]| first(table, names);
        let background = get(&["background"])?.ok_or(PaletteError::Missing("background"))?;
        let foreground = get(&["foreground"])?.ok_or(PaletteError::Missing("foreground"))?;
        let mut ansi = [None; 16];
        for (index, name) in NAMES.iter().enumerate() {
            ansi[index] = get(&[name, &format!("color{index}")])?;
        }
        ansi[8] = match ansi[8] {
            Some(colour) => Some(colour),
            None => get(&["muted", "dark_foreground"])?,
        };
        ansi[15] = match ansi[15] {
            Some(colour) => Some(colour),
            None => get(&["bright_foreground"])?,
        };
        let accent = get(&["accent"])?;
        let selection = get(&["selection", "selection_background"])?;
        Ok(Self::complete(
            background, foreground, accent, selection, ansi,
        ))
    }

    fn nested(colors: &toml::Table) -> Result<Palette, PaletteError> {
        let empty = toml::Table::new();
        let part = |name: &str| {
            colors
                .get(name)
                .and_then(toml::Value::as_table)
                .unwrap_or(&empty)
        };
        let primary = part("primary");
        let background =
            first(primary, &["background"])?.ok_or(PaletteError::Missing("primary.background"))?;
        let foreground =
            first(primary, &["foreground"])?.ok_or(PaletteError::Missing("primary.foreground"))?;
        let mut ansi = [None; 16];
        for index in 0..8 {
            ansi[index] = first(part("normal"), &[NAMES[index]])?;
            ansi[index + 8] = first(part("bright"), &[NAMES[index]])?;
        }
        // Alacritty lets a selection name a cell's own colour, which is no
        // colour of the theme.
        let selection = first(part("selection"), &["background"]).unwrap_or_default();
        Ok(Self::complete(
            background, foreground, None, selection, ansi,
        ))
    }

    /// Fills in what a theme left out.
    fn complete(
        background: Rgb,
        foreground: Rgb,
        accent: Option<Rgb>,
        selection: Option<Rgb>,
        ansi: [Option<Rgb>; 16],
    ) -> Palette {
        let mut full = [background; 16];
        for index in 0..8 {
            let normal = ansi[index].unwrap_or(match index {
                0 => background,
                7 => foreground,
                _ => FALLBACK[index],
            });
            full[index] = normal;
            full[index + 8] = ansi[index + 8].unwrap_or(match index {
                0 => background.mix(foreground, 4),
                7 => foreground,
                _ => normal,
            });
        }
        Palette {
            background,
            foreground,
            accent: accent.unwrap_or(full[4]),
            selection: selection.unwrap_or_else(|| background.mix(foreground, 2)),
            ansi: full,
        }
    }

    /// Whether the background is lighter than the text.
    #[must_use]
    pub fn is_light(&self) -> bool {
        self.background.luminance() > self.foreground.luminance()
    }

    /// A colour moved towards the text, and then towards black or white,
    /// until it can be read on the background.
    #[must_use]
    pub fn readable(&self, colour: Rgb) -> Rgb {
        let end = if self.background.luminance() > 0.18 {
            Rgb(0, 0, 0)
        } else {
            Rgb(255, 255, 255)
        };
        (0..=10)
            .map(|tenths| colour.mix(self.foreground, tenths))
            .chain((1..=10).map(|tenths| self.foreground.mix(end, tenths)))
            .find(|colour| colour.contrast(self.background) >= READABLE)
            .unwrap_or(end)
    }

    /// Text.
    #[must_use]
    pub fn text(&self) -> Rgb {
        self.readable(self.foreground)
    }

    /// Text of less importance.
    #[must_use]
    pub fn muted(&self) -> Rgb {
        self.readable(self.ansi[8])
    }

    /// Titles, keys and the border in focus.
    #[must_use]
    pub fn title(&self) -> Rgb {
        self.readable(self.accent)
    }

    /// A border out of focus: decoration, left as the theme has it.
    #[must_use]
    pub fn border(&self) -> Rgb {
        self.ansi[8]
    }

    /// Something works.
    #[must_use]
    pub fn success(&self) -> Rgb {
        self.readable(self.ansi[2])
    }

    /// Something needs attention.
    #[must_use]
    pub fn warning(&self) -> Rgb {
        self.readable(self.ansi[3])
    }

    /// Something failed. Some themes paint every colour in one hue: there,
    /// a red of our own, so a failure never looks like a success.
    #[must_use]
    pub fn error(&self) -> Rgb {
        let red = self.ansi[1];
        let reddish = red.0 > red.1 && red.0 >= red.2;
        self.readable(if reddish && red.distance(self.ansi[2]) > 60 * 60 {
            red
        } else if self.is_light() {
            Rgb(190, 20, 40)
        } else {
            Rgb(255, 95, 95)
        })
    }
}

/// The first of some keys that is there, as a colour.
fn first(table: &toml::Table, names: &[&str]) -> Result<Option<Rgb>, PaletteError> {
    for name in names {
        if let Some(value) = table.get(*name) {
            return value
                .as_str()
                .and_then(Rgb::parse)
                .map(Some)
                .ok_or_else(|| PaletteError::Colour((*name).to_string()));
        }
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;

    const FLAT: &str = r##"
        mode = "dark"
        accent = "#7aa2f7"
        selection = "#292e42"
        muted = "#414868"
        background = "#1a1b26"
        foreground = "#a9b1d6"
        red = "#f7768e"
        green = "#9ece6a"
        hyprland_active_border = "rgba(26a269ee) 45deg"
    "##;

    #[test]
    fn a_flat_file_is_read_and_completed() {
        let palette = Palette::parse(FLAT).unwrap();
        assert_eq!(palette.background, Rgb(0x1a, 0x1b, 0x26));
        assert_eq!(palette.ansi[1].to_string(), "#f7768e");
        assert_eq!(palette.ansi[9], palette.ansi[1]);
        assert_eq!(palette.ansi[7], palette.foreground);
        assert!(!palette.is_light());
    }

    #[test]
    fn numbered_colours_and_alacritty_files_are_read() {
        let numbered = "background = \"#000000\"\nforeground = \"#ffffff\"\ncolor2 = \"0x00ff00\"";
        assert_eq!(Palette::parse(numbered).unwrap().ansi[2], Rgb(0, 255, 0));
        let alacritty = r##"
            [colors.primary]
            background = "#ffffff"
            foreground = "#202020"
            [colors.normal]
            blue = "#0000cc"
            [colors.selection]
            background = "CellForeground"
        "##;
        let palette = Palette::parse(alacritty).unwrap();
        assert_eq!(palette.accent, Rgb(0, 0, 0xcc));
        assert!(palette.is_light());
    }

    #[test]
    fn what_is_not_a_theme_is_refused() {
        let bad = |text: &str| Palette::parse(text).unwrap_err();
        assert_eq!(bad("x = 1"), PaletteError::Missing("background"));
        assert!(matches!(bad("<html>"), PaletteError::Syntax(_)));
        let code = "background = \"$(reboot)\"\nforeground = \"#ffffff\"";
        assert_eq!(bad(code), PaletteError::Colour("background".into()));
        assert_eq!(
            bad(&" ".repeat(MAX_THEME_BYTES + 1)),
            PaletteError::TooLarge
        );
    }

    #[test]
    fn everything_meant_to_be_read_stands_out() {
        for text in [
            FLAT,
            "background = \"#777777\"\nforeground = \"#787878\"",
            "background = \"#ffffff\"\nforeground = \"#eeeeee\"\nred = \"#ffffff\"",
        ] {
            let p = Palette::parse(text).unwrap();
            for colour in [
                p.text(),
                p.muted(),
                p.title(),
                p.success(),
                p.warning(),
                p.error(),
            ] {
                let contrast = colour.contrast(p.background);
                assert!(contrast >= READABLE, "{colour} {contrast}");
            }
        }
    }

    #[test]
    fn a_failure_never_looks_like_a_success() {
        let green = "background = \"#0b0c16\"\nforeground = \"#ddf7ff\"\nred = \"#50f872\"\ngreen = \"#4fe88f\"";
        let error = Palette::parse(green).unwrap().error();
        assert!(error.0 > error.1, "{error}");
    }

    #[test]
    fn colours_fall_back_to_the_closest_of_256() {
        assert_eq!(Rgb(0, 0, 0).to_256(), 16);
        assert_eq!(Rgb(255, 255, 255).to_256(), 231);
        assert_eq!(Rgb(255, 95, 95).to_256(), 203);
    }
}
