//! Theme documents of the visual shell: format 1 (ADR 27).
//!
//! A theme is a JSON document, never code: colours, a few numbers and a
//! wallpaper chosen from a closed list. A document from anywhere (an
//! import, a person's own, the store) is read by [`Theme::parse`] or
//! [`Theme::from_value`], which build a new value from the known fields
//! only and refuse the whole document, naming the field, when a known field
//! is wrong. There is no field for markup, style, fonts or addresses, and
//! there must never be one.
//!
//! What reaches a page is computed here: [`Theme::variables`] turns a theme
//! into style variables made only of numbers and `#rrggbb` colours, and
//! [`measure`] checks, by the WCAG 2 formula, that its text can be read on
//! every background it is drawn on, including the wallpaper. [`fix`]
//! changes as little as it can to make a theme pass.
//!
//! Two built-in themes, Cyberpunk and Tokyo Night, are derived from the
//! terminal's palettes ([`palette::BUILT_IN`]),
//! so the shell and the terminal share one source for their colours.
//!
//! # Examples
//!
//! ```
//! use paapeos_core::shell::theme::{self, Theme};
//!
//! let mine = Theme::parse(r#"{"format":"paapeos.theme","version":1,"name":"Mine","base":"dark"}"#)?;
//! assert_eq!(mine.name, "Mine");
//! // What a theme leaves out comes from the built-in theme of its base.
//! assert_eq!(mine.colors, theme::builtin("dark").unwrap().colors);
//! assert!(theme::failures(&mine).is_empty());
//!
//! // A colour that is not #rrggbb refuses the whole document.
//! let wrong = Theme::parse(r#"{"format":"paapeos.theme","version":1,"name":"X","base":"dark","colors":{"accent":"red"}}"#);
//! assert_eq!(wrong.unwrap_err().to_string(), "\"colors.accent\" must be a colour written #rrggbb");
//! # Ok::<(), paapeos_core::shell::theme::ThemeError>(())
//! ```

use crate::presentation::palette::{self, Palette, Rgb};
use serde_json::{json, Map, Value};
use std::sync::LazyLock;

/// What a theme document says it is.
pub const FORMAT: &str = "paapeos.theme";
/// The newest version of the format this build reads.
pub const VERSION: u64 = 1;
/// The longest text read as a theme, in bytes.
pub const TEXT_MAX: usize = 32_768;
/// The longest name of a theme, in characters, once cleaned.
pub const NAME_MAX: usize = 24;
/// The least contrast of anything meant to be read (WCAG 2, level AA).
pub const AA: f64 = 4.5;

/// Whether a theme is light or dark: shadows, highlights and the variant
/// of the wallpaper.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Base {
    /// Light surfaces, dark text.
    Light,
    /// Dark surfaces, light text.
    Dark,
}

impl Base {
    /// `light` or `dark`.
    #[must_use]
    pub fn slug(self) -> &'static str {
        match self {
            Base::Light => "light",
            Base::Dark => "dark",
        }
    }

    fn parse(text: &str) -> Option<Base> {
        [Base::Light, Base::Dark]
            .into_iter()
            .find(|base| base.slug() == text)
    }
}

/// How things open and close.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Motion {
    /// A short spring.
    Spring,
    /// A plain ease.
    Smooth,
    /// One jolt of at most 0.3 s.
    Glitch,
    /// No movement at all. A person who asks the system for less motion
    /// gets this whatever the theme says.
    Still,
}

impl Motion {
    /// Every motion, in the order a person chooses from.
    pub const ALL: [Motion; 4] = [
        Motion::Spring,
        Motion::Smooth,
        Motion::Glitch,
        Motion::Still,
    ];

    /// `spring`, `smooth`, `glitch` or `none`.
    #[must_use]
    pub fn slug(self) -> &'static str {
        match self {
            Motion::Spring => "spring",
            Motion::Smooth => "smooth",
            Motion::Glitch => "glitch",
            Motion::Still => "none",
        }
    }

    fn parse(text: &str) -> Option<Motion> {
        Motion::ALL.into_iter().find(|motion| motion.slug() == text)
    }
}

/// A wallpaper of paapeOS itself: no file from elsewhere, no letters, marks
/// nor real places. Those drawn by code have a light and a dark variant.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum WallpaperName {
    /// Neon sunset over a grid.
    Horizon,
    /// A night city in the rain.
    City,
    /// The same city by day.
    CityDay,
    /// The same city in blue, with a clear moon.
    CityBlue,
    /// The same city without a colour.
    CityGraphite,
    /// Calm waves and a low sun.
    Tide,
    /// Dunes at dusk.
    Dune,
    /// Soft blurred colour.
    Mist,
    /// Traces of a circuit board.
    Circuit,
    /// Rain on a window.
    Pane,
    /// A planet and its rings.
    Orbit,
}

impl WallpaperName {
    /// Every built-in wallpaper, in the order a person chooses from.
    pub const ALL: [WallpaperName; 11] = [
        WallpaperName::Horizon,
        WallpaperName::City,
        WallpaperName::CityDay,
        WallpaperName::CityBlue,
        WallpaperName::CityGraphite,
        WallpaperName::Tide,
        WallpaperName::Dune,
        WallpaperName::Mist,
        WallpaperName::Circuit,
        WallpaperName::Pane,
        WallpaperName::Orbit,
    ];

    /// Its name in documents and addresses.
    #[must_use]
    pub fn slug(self) -> &'static str {
        match self {
            WallpaperName::Horizon => "horizon",
            WallpaperName::City => "city",
            WallpaperName::CityDay => "city-day",
            WallpaperName::CityBlue => "city-blue",
            WallpaperName::CityGraphite => "city-graphite",
            WallpaperName::Tide => "tide",
            WallpaperName::Dune => "dune",
            WallpaperName::Mist => "mist",
            WallpaperName::Circuit => "circuit",
            WallpaperName::Pane => "pane",
            WallpaperName::Orbit => "orbit",
        }
    }

    /// The file of its picture on a theme of `base`, for one that is painted;
    /// `None` for one that is drawn by code. The city is one picture in four
    /// lights: by night only on a dark base, and the others on any.
    #[must_use]
    pub fn picture(self, base: Base) -> Option<&'static str> {
        match self {
            WallpaperName::City if base == Base::Dark => Some("night-city.webp"),
            WallpaperName::CityDay => Some("city-day.webp"),
            WallpaperName::CityBlue => Some("city-blue.webp"),
            WallpaperName::CityGraphite => Some("city-graphite.webp"),
            _ => None,
        }
    }

    /// The wallpaper called `text`.
    #[must_use]
    pub fn parse(text: &str) -> Option<WallpaperName> {
        WallpaperName::ALL
            .into_iter()
            .find(|name| name.slug() == text)
    }
}

/// What is behind the home screen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Wallpaper {
    /// One of paapeOS's own drawings.
    BuiltIn {
        /// Which.
        name: WallpaperName,
        /// A plain layer over it, white on a light base and black on a dark
        /// one, from 0 to 80 (%), so names on it can be read.
        veil: u8,
    },
    /// A gradient of two or three colours.
    Gradient {
        /// The colours, from the start.
        colors: Vec<Rgb>,
        /// Its direction in degrees, from 0 to 360.
        angle: u16,
        /// As for a built-in wallpaper.
        veil: u8,
    },
}

impl Wallpaper {
    /// The plain layer over it, from 0 to 80 (%).
    #[must_use]
    pub fn veil(&self) -> u8 {
        match self {
            Wallpaper::BuiltIn { veil, .. } | Wallpaper::Gradient { veil, .. } => *veil,
        }
    }

    fn set_veil(&mut self, value: u8) {
        match self {
            Wallpaper::BuiltIn { veil, .. } | Wallpaper::Gradient { veil, .. } => *veil = value,
        }
    }
}

/// The role of one colour of a theme.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Role {
    /// The main button, switches that are on, the mark of what is chosen.
    Accent,
    /// Text and icons on the accent.
    OnAccent,
    /// Links.
    AccentText,
    /// The highlight of a selection, the dot of something new.
    AccentGlow,
    /// The colour of the glass: windows, dock, popovers, the notification
    /// centre.
    Surface,
    /// The opaque background of apps on a phone.
    Background,
    /// Text on glass and on the background.
    Text,
    /// Text of less importance.
    TextSecondary,
    /// The bar and the names drawn straight on the wallpaper.
    TextOnWallpaper,
    /// The badge and indicator of something that needs attention.
    Attention,
    /// The keyboard focus ring.
    Focus,
}

impl Role {
    /// Every role, in the order of the document.
    pub const ALL: [Role; 11] = [
        Role::Accent,
        Role::OnAccent,
        Role::AccentText,
        Role::AccentGlow,
        Role::Surface,
        Role::Background,
        Role::Text,
        Role::TextSecondary,
        Role::TextOnWallpaper,
        Role::Attention,
        Role::Focus,
    ];

    /// Its key in `colors`.
    #[must_use]
    pub fn key(self) -> &'static str {
        match self {
            Role::Accent => "accent",
            Role::OnAccent => "on_accent",
            Role::AccentText => "accent_text",
            Role::AccentGlow => "accent_glow",
            Role::Surface => "surface",
            Role::Background => "background",
            Role::Text => "text",
            Role::TextSecondary => "text_secondary",
            Role::TextOnWallpaper => "text_on_wallpaper",
            Role::Attention => "attention",
            Role::Focus => "focus",
        }
    }

    fn index(self) -> usize {
        Role::ALL.iter().position(|role| *role == self).unwrap_or(0)
    }
}

/// The eleven colours of a theme, one per [`Role`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Colors([Rgb; 11]);

impl Colors {
    /// The colour of `role`.
    #[must_use]
    pub fn get(&self, role: Role) -> Rgb {
        self.0[role.index()]
    }

    /// Sets the colour of `role`.
    pub fn set(&mut self, role: Role, colour: Rgb) {
        self.0[role.index()] = colour;
    }
}

/// A thread of light inside the edge of the glass and a halo around it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Glow {
    /// From 0 (off) to 100.
    pub strength: u8,
    /// The halo's colour.
    pub color: Rgb,
    /// The thread's colour.
    pub color2: Rgb,
}

/// A theme, read and checked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Theme {
    /// Its name, cleaned: from 1 to [`NAME_MAX`] characters, always shown
    /// as text.
    pub name: String,
    /// Light or dark.
    pub base: Base,
    /// Its colours.
    pub colors: Colors,
    /// The glass: 0 is opaque, 100 the most transparent.
    pub transparency: u8,
    /// The radius of corners, in % of the normal one: 0 is square, up to 150.
    pub corners: u8,
    /// The glow of the glass.
    pub glow: Glow,
    /// How things open and close.
    pub motion: Motion,
    /// What is behind the home screen.
    pub wallpaper: Wallpaper,
}

/// Why a document is not a theme. Each names the field that is wrong; the
/// document is refused as a whole, never corrected in silence.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum ThemeError {
    /// Longer than [`TEXT_MAX`].
    #[error("the text is too large to be a theme")]
    TooLarge,
    /// Not JSON.
    #[error("the text is not valid JSON")]
    NotJson,
    /// Not an object whose `format` is [`FORMAT`].
    #[error("this is not a paapeOS theme")]
    NotATheme,
    /// No `version`, or one that is not a positive whole number.
    #[error("the theme does not say the version of its format")]
    NoVersion,
    /// A version newer than [`VERSION`].
    #[error("this theme is from a newer version of paapeOS")]
    Newer,
    /// A name that is empty or longer than [`NAME_MAX`] once cleaned.
    #[error("the name must have from 1 to 24 characters")]
    Name,
    /// A colour not written `#rrggbb`.
    #[error("\"{0}\" must be a colour written #rrggbb")]
    Colour(String),
    /// A number out of its range, or a value that is not a JSON number.
    #[error("\"{field}\" must be a number from {min} to {max}")]
    Number {
        /// The field.
        field: String,
        /// The least value.
        min: u16,
        /// The greatest value.
        max: u16,
    },
    /// A word that is not one of the allowed ones.
    #[error("\"{field}\" must be one of: {allowed}")]
    OneOf {
        /// The field.
        field: String,
        /// The allowed words, separated by commas.
        allowed: String,
    },
    /// An object or list where something else was expected, or the reverse.
    #[error("\"{0}\" is in the wrong format")]
    Shape(String),
    /// A gradient with fewer than two or more than three colours.
    #[error("\"{0}\" must have 2 or 3 colours")]
    Colours(String),
}

impl ThemeError {
    /// A short word for the kind of error, so a front end can say it in the
    /// reader's language: `too_large`, `not_json`, `not_a_theme`,
    /// `no_version`, `newer`, `name`, `colour`, `number`, `one_of`, `shape`
    /// or `colours`.
    #[must_use]
    pub fn code(&self) -> &'static str {
        match self {
            ThemeError::TooLarge => "too_large",
            ThemeError::NotJson => "not_json",
            ThemeError::NotATheme => "not_a_theme",
            ThemeError::NoVersion => "no_version",
            ThemeError::Newer => "newer",
            ThemeError::Name => "name",
            ThemeError::Colour(_) => "colour",
            ThemeError::Number { .. } => "number",
            ThemeError::OneOf { .. } => "one_of",
            ThemeError::Shape(_) => "shape",
            ThemeError::Colours(_) => "colours",
        }
    }

    /// The field that is wrong, when there is one.
    #[must_use]
    pub fn field(&self) -> Option<&str> {
        match self {
            ThemeError::Colour(field) | ThemeError::Shape(field) | ThemeError::Colours(field) => {
                Some(field)
            }
            ThemeError::Number { field, .. } | ThemeError::OneOf { field, .. } => Some(field),
            ThemeError::Name => Some("name"),
            _ => None,
        }
    }
}

/// Replaces control and hidden direction characters with a space, then
/// runs of spaces with one, and trims.
#[must_use]
pub fn clean_name(text: &str) -> String {
    let replaced: String = text
        .chars()
        .map(|c| {
            if c.is_control() || crate::sections::is_hidden_format(c) || c == '\u{200D}' {
                ' '
            } else {
                c
            }
        })
        .collect();
    replaced.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Reads `#rrggbb`, and nothing else: no name, no `var()`, no `url()`, no
/// three digits.
fn colour(value: &Value, field: &str) -> Result<Rgb, ThemeError> {
    match value.as_str() {
        Some(text)
            if text.len() == 7
                && text.starts_with('#')
                && text[1..].bytes().all(|b| b.is_ascii_hexdigit()) =>
        {
            Rgb::parse(text).ok_or_else(|| ThemeError::Colour(field.to_string()))
        }
        _ => Err(ThemeError::Colour(field.to_string())),
    }
}

/// A finite JSON number within `min..=max`, rounded. Text with a number in
/// it is refused.
fn number(value: &Value, field: &str, min: u16, max: u16) -> Result<u16, ThemeError> {
    let wrong = || ThemeError::Number {
        field: field.to_string(),
        min,
        max,
    };
    let n = value.as_f64().filter(|n| n.is_finite()).ok_or_else(wrong)?;
    if n < f64::from(min) || n > f64::from(max) {
        return Err(wrong());
    }
    // In range, so the cast cannot lose anything.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    Ok(n.round() as u16)
}

fn small(value: &Value, field: &str, max: u8) -> Result<u8, ThemeError> {
    let n = number(value, field, 0, u16::from(max))?;
    u8::try_from(n).map_err(|_| ThemeError::Number {
        field: field.to_string(),
        min: 0,
        max: u16::from(max),
    })
}

fn object<'a>(value: &'a Value, field: &str) -> Result<&'a Map<String, Value>, ThemeError> {
    value
        .as_object()
        .ok_or_else(|| ThemeError::Shape(field.to_string()))
}

fn one_of<T>(
    value: &Value,
    field: &str,
    allowed: &[&str],
    parse: impl Fn(&str) -> Option<T>,
) -> Result<T, ThemeError> {
    value
        .as_str()
        .and_then(parse)
        .ok_or_else(|| ThemeError::OneOf {
            field: field.to_string(),
            allowed: allowed.join(", "),
        })
}

impl Theme {
    /// Reads a theme from text: at most [`TEXT_MAX`] bytes of JSON, a byte
    /// order mark allowed.
    ///
    /// # Errors
    ///
    /// The [`ThemeError`] that says what is wrong.
    pub fn parse(text: &str) -> Result<Theme, ThemeError> {
        if text.len() > TEXT_MAX {
            return Err(ThemeError::TooLarge);
        }
        let value: Value = serde_json::from_str(text.trim_start_matches('\u{feff}'))
            .map_err(|_| ThemeError::NotJson)?;
        Theme::from_value(&value)
    }

    /// Reads a theme from a JSON value: a new value is built from the known
    /// fields only (an unknown field is dropped, never kept); what a theme
    /// leaves out comes from the built-in theme of its base.
    ///
    /// # Errors
    ///
    /// The [`ThemeError`] that says what is wrong.
    pub fn from_value(value: &Value) -> Result<Theme, ThemeError> {
        let doc = value.as_object().ok_or(ThemeError::NotATheme)?;
        if doc.get("format").and_then(Value::as_str) != Some(FORMAT) {
            return Err(ThemeError::NotATheme);
        }
        let version = doc
            .get("version")
            .and_then(Value::as_u64)
            .filter(|v| *v >= 1)
            .ok_or(ThemeError::NoVersion)?;
        if version > VERSION {
            return Err(ThemeError::Newer);
        }
        let name = clean_name(doc.get("name").and_then(Value::as_str).unwrap_or_default());
        if name.is_empty() || name.chars().count() > NAME_MAX {
            return Err(ThemeError::Name);
        }
        let base = one_of(
            doc.get("base").unwrap_or(&Value::Null),
            "base",
            &["light", "dark"],
            Base::parse,
        )?;
        let defaults = default_of(base);
        let mut colors = defaults.colors;
        if let Some(given) = doc.get("colors") {
            let given = object(given, "colors")?;
            for role in Role::ALL {
                if let Some(value) = given.get(role.key()) {
                    colors.set(role, colour(value, &format!("colors.{}", role.key()))?);
                }
            }
        }
        let transparency = match doc.get("transparency") {
            Some(value) => small(value, "transparency", 100)?,
            None => defaults.transparency,
        };
        let corners = match doc.get("corners") {
            Some(value) => small(value, "corners", 150)?,
            None => defaults.corners,
        };
        let mut glow = Glow {
            strength: 0,
            color: colors.get(Role::AccentGlow),
            color2: colors.get(Role::Accent),
        };
        if let Some(given) = doc.get("glow") {
            let given = object(given, "glow")?;
            if let Some(value) = given.get("strength") {
                glow.strength = small(value, "glow.strength", 100)?;
            }
            if let Some(value) = given.get("color") {
                glow.color = colour(value, "glow.color")?;
            }
            if let Some(value) = given.get("color2") {
                glow.color2 = colour(value, "glow.color2")?;
            }
        }
        let motion = match doc.get("motion") {
            Some(value) => one_of(value, "motion", &MOTION_WORDS, Motion::parse)?,
            None => defaults.motion,
        };
        let wallpaper = match doc.get("wallpaper") {
            Some(value) => wallpaper(value)?,
            None => defaults.wallpaper,
        };
        Ok(Theme {
            name,
            base,
            colors,
            transparency,
            corners,
            glow,
            motion,
            wallpaper,
        })
    }

    /// The document of this theme, with every field.
    #[must_use]
    pub fn to_value(&self) -> Value {
        let mut colors = Map::new();
        for role in Role::ALL {
            colors.insert(
                role.key().to_string(),
                Value::String(self.colors.get(role).to_string()),
            );
        }
        let wallpaper = match &self.wallpaper {
            Wallpaper::BuiltIn { name, veil } => {
                json!({ "kind": "built_in", "name": name.slug(), "veil": veil })
            }
            Wallpaper::Gradient {
                colors,
                angle,
                veil,
            } => json!({
                "kind": "gradient",
                "colors": colors.iter().map(ToString::to_string).collect::<Vec<_>>(),
                "angle": angle,
                "veil": veil,
            }),
        };
        json!({
            "format": FORMAT,
            "version": VERSION,
            "name": self.name,
            "base": self.base.slug(),
            "colors": colors,
            "transparency": self.transparency,
            "corners": self.corners,
            "glow": {
                "strength": self.glow.strength,
                "color": self.glow.color.to_string(),
                "color2": self.glow.color2.to_string(),
            },
            "motion": self.motion.slug(),
            "wallpaper": wallpaper,
        })
    }

    /// The style variables that draw this theme: names and values made only
    /// of numbers and colours this module wrote, never of text from the
    /// document.
    #[must_use]
    pub fn variables(&self) -> Vec<(&'static str, String)> {
        variables(self)
    }

    /// The style variables that draw this theme on the pages with a
    /// navigation (tables, forms) and before the sign-in: opaque surfaces
    /// that step from its background towards its text, and the colours of a
    /// state, chosen by its base. A theme whose text cannot be read is
    /// [fixed](fix) first, so every text reaches [`AA`] on every surface.
    /// Values are numbers and colours, as those of
    /// [`variables`](Theme::variables).
    #[must_use]
    pub fn page_variables(&self) -> Vec<(&'static str, String)> {
        page_variables(self)
    }
}

const MOTION_WORDS: [&str; 4] = ["spring", "smooth", "glitch", "none"];

fn wallpaper(value: &Value) -> Result<Wallpaper, ThemeError> {
    let given = object(value, "wallpaper")?;
    let kind = given.get("kind").unwrap_or(&Value::Null);
    let veil = match given.get("veil") {
        Some(value) => small(value, "wallpaper.veil", 80)?,
        None => 0,
    };
    match kind.as_str() {
        Some("built_in") => {
            let words: Vec<&str> = WallpaperName::ALL.iter().map(|n| n.slug()).collect();
            let name = one_of(
                given.get("name").unwrap_or(&Value::Null),
                "wallpaper.name",
                &words,
                WallpaperName::parse,
            )?;
            Ok(Wallpaper::BuiltIn { name, veil })
        }
        Some("gradient") => {
            let list = given
                .get("colors")
                .and_then(Value::as_array)
                .filter(|list| (2..=3).contains(&list.len()))
                .ok_or_else(|| ThemeError::Colours("wallpaper.colors".to_string()))?;
            let colors = list
                .iter()
                .enumerate()
                .map(|(i, value)| colour(value, &format!("wallpaper.colors.{}", i + 1)))
                .collect::<Result<Vec<_>, _>>()?;
            let angle = match given.get("angle") {
                Some(value) => number(value, "wallpaper.angle", 0, 360)?,
                None => 180,
            };
            Ok(Wallpaper::Gradient {
                colors,
                angle,
                veil,
            })
        }
        _ => Err(ThemeError::OneOf {
            field: "wallpaper.kind".to_string(),
            allowed: "built_in, gradient".to_string(),
        }),
    }
}

// ---------------------------------------------------------------- colour

const fn hex(value: u32) -> Rgb {
    Rgb(
        ((value >> 16) & 0xff) as u8,
        ((value >> 8) & 0xff) as u8,
        (value & 0xff) as u8,
    )
}

type Mixed = [f64; 3];

fn mixed(c: Rgb) -> Mixed {
    [f64::from(c.0), f64::from(c.1), f64::from(c.2)]
}

/// `p` of `a` and the rest of `b`.
fn mix(a: Mixed, b: Mixed, p: f64) -> Mixed {
    [
        a[0] * p + b[0] * (1.0 - p),
        a[1] * p + b[1] * (1.0 - p),
        a[2] * p + b[2] * (1.0 - p),
    ]
}

fn to_rgb(c: Mixed) -> Rgb {
    // Clamped to 0..=255 first, so the casts cannot lose anything.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let channel = |v: f64| v.round().clamp(0.0, 255.0) as u8;
    Rgb(channel(c[0]), channel(c[1]), channel(c[2]))
}

fn luminance(c: Mixed) -> f64 {
    let channel = |v: f64| {
        let v = v / 255.0;
        if v <= 0.040_45 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * channel(c[0]) + 0.7152 * channel(c[1]) + 0.0722 * channel(c[2])
}

fn ratio(a: Mixed, b: Mixed) -> f64 {
    let (x, y) = (luminance(a), luminance(b));
    (x.max(y) + 0.05) / (x.min(y) + 0.05)
}

const WHITE: Rgb = Rgb(255, 255, 255);
const NEAR_BLACK: Rgb = hex(0x0b0d10);

/// White when it can be read on `colour`, else a near black.
#[must_use]
pub fn legible_on(colour: Rgb) -> Rgb {
    if WHITE.contrast(colour) >= AA {
        WHITE
    } else {
        NEAR_BLACK
    }
}

fn hsl(c: Rgb) -> (f64, f64, f64) {
    let [r, g, b] = mixed(c).map(|v| v / 255.0);
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let l = (max + min) / 2.0;
    let d = max - min;
    if d == 0.0 {
        return (0.0, 0.0, l * 100.0);
    }
    let s = d / (1.0 - (2.0 * l - 1.0).abs());
    let h = if (max - r).abs() < f64::EPSILON {
        ((g - b) / d + 6.0) % 6.0
    } else if (max - g).abs() < f64::EPSILON {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    (h * 60.0, s * 100.0, l * 100.0)
}

fn from_hsl(h: f64, s: f64, l: f64) -> Rgb {
    let (s, l) = (s / 100.0, l / 100.0);
    let f = |n: f64| {
        let k = (n + h / 30.0) % 12.0;
        255.0 * (l - s * l.min(1.0 - l) * (k - 3.0).min(9.0 - k).clamp(-1.0, 1.0))
    };
    to_rgb([f(0.0), f(8.0), f(4.0)])
}

// ---------------------------------------------------------------- glass

/// What the glass does to the picture behind it, besides the blur, so that
/// a text over it is read wherever it stands: its blacks are lifted and its
/// whites held. A light theme lifts all of it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Curve {
    /// The contrast left.
    pub contrast: f64,
    /// The brightness, after the contrast.
    pub brightness: f64,
    /// The saturation, before both.
    pub saturation: f64,
}

/// The curve of the glass on a theme of `base`.
#[must_use]
pub fn curve(base: Base) -> Curve {
    match base {
        Base::Dark => Curve {
            contrast: 0.55,
            brightness: 0.70,
            saturation: 1.8,
        },
        Base::Light => Curve {
            contrast: 0.48,
            brightness: 1.35,
            saturation: 1.5,
        },
    }
}

impl Curve {
    /// `c` as it is seen through the glass, before its tint. The saturation
    /// is not counted: it hardly moves a luminance.
    fn seen(self, c: Mixed) -> Mixed {
        c.map(|v| {
            let v = ((v / 255.0 - 0.5) * self.contrast + 0.5) * self.brightness;
            v.clamp(0.0, 1.0) * 255.0
        })
    }
}

/// What one number, the transparency, does to the glass.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Glass {
    /// Opacity of the tint of a window and of a glass of the home, from 0.38
    /// to 1.
    pub panel: f64,
    /// Opacity of a sheet, over a window.
    pub active: f64,
    /// Opacity of the bar and of the dock.
    pub dock: f64,
    /// Blur behind a window, in pixels.
    pub blur: u32,
    /// How much of `text` is mixed into the secondary text shown (%).
    pub secondary_mix: u32,
    /// How much of `text` is mixed into links shown (%).
    pub link_mix: u32,
}

/// The glass of a transparency from 0 to 100: the more transparent, the
/// closer secondary text and links come to the main text, which keeps them
/// readable.
#[must_use]
pub fn glass(transparency: u8) -> Glass {
    let t = f64::from(transparency.min(100)) / 100.0;
    // From 0 to 100, so the casts cannot lose anything.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let extra = ((t - 0.5).max(0.0) * 130.0).round() as u32;
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let blur = (8.0 + 30.0 * t).round() as u32;
    Glass {
        panel: 1.0 - 0.62 * t,
        active: (1.0 - 0.62 * t + 0.08).min(1.0),
        dock: 1.0 - 0.8 * t,
        blur,
        secondary_mix: extra,
        link_mix: (22 + extra).min(100),
    }
}

/// The glass of the pages with a navigation and of those before the sign-in:
/// words over words, so it is nearly full whatever the theme's transparency.
const PAGE_GLASS: (f64, f64, u32) = (0.829, 0.909, 26);

fn css_rgba(c: Rgb, alpha: f64) -> String {
    format!("rgb({} {} {}/{:.3})", c.0, c.1, c.2, alpha)
}

/// The plain layer over the wallpaper.
fn veil_of(t: &Theme) -> String {
    let veil = f64::from(t.wallpaper.veil()) / 100.0;
    match t.base {
        Base::Dark => format!("rgb(0 0 0/{veil:.2})"),
        Base::Light => format!("rgb(255 255 255/{veil:.2})"),
    }
}

/// The file of the painted picture of a theme, when it stands on one.
fn picture_of(t: &Theme) -> Option<&'static str> {
    match &t.wallpaper {
        Wallpaper::BuiltIn { name, .. } => name.picture(t.base),
        Wallpaper::Gradient { .. } => None,
    }
}

/// Whether `t` stands on the picture whose moon the ring of the home goes
/// round, whatever its light.
#[must_use]
pub fn has_moon(t: &Theme) -> bool {
    picture_of(t).is_some()
}

/// The light of the picture of a theme.
struct Moon {
    /// The colour of what is lit in a figure: that of the moon.
    lit: u32,
    /// The colour of its rim.
    rim: u32,
    /// What turns the texture of the moon, which is painted in the colour of
    /// the night, into `lit`: filters of a stylesheet.
    texture: &'static str,
    /// The same picture blurred beforehand, for what stands over all of it.
    soft: &'static str,
}

fn moon_of(name: WallpaperName) -> Moon {
    match name {
        WallpaperName::CityDay => Moon {
            lit: 0x00ee_4468,
            rim: 0x00b8_2c52,
            texture: "none",
            soft: "city-day-soft.webp",
        },
        WallpaperName::CityBlue => Moon {
            lit: 0x007f_b2ff,
            rim: 0x00d3_e4ff,
            texture: "hue-rotate(248deg) saturate(0.6) brightness(1.7)",
            soft: "city-blue-soft.webp",
        },
        WallpaperName::CityGraphite => Moon {
            lit: 0x00d8_d9dd,
            rim: 0x00f2_f2f4,
            texture: "grayscale(1) brightness(2.05)",
            soft: "city-graphite-soft.webp",
        },
        _ => Moon {
            lit: 0x00ff_3d63,
            rim: 0x00ff_b3c1,
            texture: "none",
            soft: "city-soft.webp",
        },
    }
}

/// The wallpaper, as an image of a stylesheet.
fn wall_of(t: &Theme) -> String {
    if let Some(file) = picture_of(t) {
        return format!("url(\"/shell/wallpapers/{file}\")");
    }
    match &t.wallpaper {
        Wallpaper::BuiltIn { name, .. } => {
            format!(
                "url(\"/shell/wallpapers/{}-{}.svg\")",
                name.slug(),
                t.base.slug()
            )
        }
        Wallpaper::Gradient { colors, angle, .. } => format!(
            "linear-gradient({angle}deg,{})",
            colors
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join(",")
        ),
    }
}

fn variables(t: &Theme) -> Vec<(&'static str, String)> {
    let c = |role| t.colors.get(role);
    let g = glass(t.transparency);
    let f = f64::from(t.glow.strength) / 100.0;
    let (a, b) = (t.glow.color, t.glow.color2);
    let dark = t.base == Base::Dark;
    let none = "0 0 0 0 transparent".to_string();
    let px = |base: f64, more: f64| (base + more * f).round();
    let surface = c(Role::Surface);
    let attention = c(Role::Attention);
    let on_attention = if legible_on(attention) == WHITE {
        WHITE
    } else {
        hex(0x003b_2600)
    };
    let mut out = vec![
        ("--acc", c(Role::Accent).to_string()),
        ("--on-acc", c(Role::OnAccent).to_string()),
        ("--acc-text", c(Role::AccentText).to_string()),
        ("--acc-hi", c(Role::AccentGlow).to_string()),
        (
            "--surf",
            format!("{} {} {}", surface.0, surface.1, surface.2),
        ),
        ("--bg", c(Role::Background).to_string()),
        ("--ink", c(Role::Text).to_string()),
        ("--ink2", c(Role::TextSecondary).to_string()),
        ("--on-wall", c(Role::TextOnWallpaper).to_string()),
        ("--warn", attention.to_string()),
        ("--on-warn", on_attention.to_string()),
        ("--focus", c(Role::Focus).to_string()),
        ("--ga", format!("{:.3}", g.panel)),
        ("--gw", format!("{:.3}", g.active)),
        ("--gd", format!("{:.3}", g.dock)),
        ("--gb", format!("{}px", g.blur)),
        ("--tm", format!("{}%", g.secondary_mix)),
        ("--tma", format!("{}%", g.link_mix)),
        ("--safe", legible_on(surface).to_string()),
        ("--r", format!("{:.2}", f64::from(t.corners) / 100.0)),
    ];
    let glow = |on: bool| {
        if f == 0.0 {
            none.clone()
        } else if on {
            format!(
                "inset 0 1px 0 {},inset 0 0 0 1px {},0 0 {}px -6px {},0 0 {}px -10px {}",
                css_rgba(b, 0.95 * f),
                css_rgba(b, 0.55 * f),
                px(16.0, 44.0),
                css_rgba(b, 0.6 * f),
                px(30.0, 70.0),
                css_rgba(a, 0.6 * f)
            )
        } else {
            format!(
                "inset 0 1px 0 {},inset 0 0 0 1px {},0 0 {}px -4px {}",
                css_rgba(b, 0.75 * f),
                css_rgba(a, 0.42 * f),
                px(10.0, 26.0),
                css_rgba(a, 0.5 * f)
            )
        }
    };
    out.push(("--neon", glow(false)));
    out.push(("--neon-on", glow(true)));
    out.push((
        "--wall-glow",
        if !dark {
            "0 0 12px rgb(255 255 255/.55)".to_string()
        } else if f == 0.0 {
            "0 1px 10px rgb(0 0 0/.55)".to_string()
        } else {
            format!(
                "0 1px 3px rgb(0 0 0/.9),0 0 {}px {}",
                px(6.0, 8.0),
                css_rgba(a, 0.6 * f)
            )
        },
    ));
    out.push(("--veil", veil_of(t)));
    out.push(("--wall", wall_of(t)));
    // The two offsets of the wordmark.
    out.push(("--tone", a.to_string()));
    out.push(("--tone2", b.to_string()));
    let seen = curve(t.base);
    out.push((
        "--seen",
        format!(
            "saturate({}) contrast({}) brightness({})",
            seen.saturation, seen.contrast, seen.brightness
        ),
    ));
    if let (Wallpaper::BuiltIn { name, .. }, true) = (&t.wallpaper, has_moon(t)) {
        let moon = moon_of(*name);
        out.push(("--lit", hex(moon.lit).to_string()));
        out.push(("--rim", hex(moon.rim).to_string()));
        out.push(("--lit-texture", moon.texture.to_string()));
        out.push((
            "--wall-soft",
            format!("url(\"/shell/assets/{}\")", moon.soft),
        ));
    }
    let by_base: [(&'static str, &str, &str); 8] = [
        ("--fill", "rgb(13 27 34/.07)", "rgb(255 255 255/.09)"),
        ("--fill2", "rgb(13 27 34/.42)", "rgb(255 255 255/.40)"),
        ("--hover", "rgb(13 27 34/.07)", "rgb(255 255 255/.08)"),
        (
            "--spec",
            "inset 0 1px 0 rgb(255 255 255/.72),inset 0 0 0 .5px rgb(255 255 255/.30)",
            "inset 0 1px 0 rgb(255 255 255/.17),inset 0 0 0 .5px rgb(255 255 255/.07)",
        ),
        (
            "--sh",
            "0 22px 60px -18px rgb(8 28 36/.42),0 2px 8px rgb(8 28 36/.08)",
            "0 26px 70px -18px rgb(0 0 0/.75),0 2px 8px rgb(0 0 0/.3)",
        ),
        ("--dim", "rgb(8 20 26/.14)", "rgb(0 0 0/.30)"),
        ("--mute", "#6f7a82", "#8c969e"),
        ("--haze", "rgb(226 236 238/.30)", "rgb(6 12 16/.40)"),
    ];
    for (name, light, night) in by_base {
        out.push((name, if dark { night } else { light }.to_string()));
    }
    out.push(("--motion", t.motion.slug().to_string()));
    out.push(("--base", t.base.slug().to_string()));
    out.push(("color-scheme", t.base.slug().to_string()));
    out
}

/// `c` moved towards black or white, whichever is further from `on[0]`, as
/// little as it takes to be read on every colour of `on`.
fn read_on(c: Rgb, on: &[Rgb]) -> Rgb {
    let end = far_end(on[0]);
    (0..=20)
        .map(|n| to_rgb(mix(mixed(end), mixed(c), f64::from(n) / 20.0)))
        .find(|moved| on.iter().all(|b| moved.contrast(*b) >= AA))
        .unwrap_or(end)
}

/// Black or white, whichever is read best on `ground`.
fn far_end(ground: Rgb) -> Rgb {
    if WHITE.contrast(ground) >= Rgb(0, 0, 0).contrast(ground) {
        WHITE
    } else {
        Rgb(0, 0, 0)
    }
}

/// `p` of `tint` over `ground`: less of it when one of `read` could then no
/// longer be read there.
fn tinted(ground: Rgb, tint: Rgb, p: f64, read: &[Rgb]) -> Rgb {
    let mut p = p;
    for _ in 0..8 {
        let made = to_rgb(mix(mixed(tint), mixed(ground), p));
        if read.iter().all(|c| c.contrast(made) >= AA) {
            return made;
        }
        p /= 2.0;
    }
    ground
}

fn page_variables(original: &Theme) -> Vec<(&'static str, String)> {
    let fixed;
    let t = if failures(original).is_empty() {
        original
    } else {
        fixed = fix(original);
        &fixed
    };
    let c = |role| t.colors.get(role);
    let dark = t.base == Base::Dark;
    let (panel, active, blur) = PAGE_GLASS;
    let ground = c(Role::Background);
    let text = c(Role::Text);
    // The glass over the ground, lifted from it: towards the text on a dark
    // theme, towards white on a light one.
    let pane = to_rgb(mix(mixed(c(Role::Surface)), mixed(ground), panel));
    let (lift, much) = if dark { (text, 0.03) } else { (WHITE, 0.7) };
    let surface = tinted(pane, lift, much, &[text]);
    let second = tinted(surface, text, 0.06, &[text]);
    let third = tinted(surface, text, 0.12, &[text]);
    let all = [ground, surface, second, third];
    let ink = read_on(text, &all);
    let soft = read_on(c(Role::TextSecondary), &all);
    let faint = read_on(to_rgb(mix(mixed(ground), mixed(soft), 0.2)), &all[..3]);
    let link = read_on(c(Role::AccentText), &all);
    let focus = read_on(c(Role::Focus), &all[..2]);
    let accent = c(Role::Accent);
    let (ok, warn, bad) = if dark {
        (0x6e_e7a8, 0xff_d166, 0xff_8f75)
    } else {
        (0x12_703f, 0x8a_5300, 0xb3_261e)
    };
    let state = |colour: u32| {
        let shown = read_on(hex(colour), &all);
        (shown, tinted(surface, shown, 0.18, &[ink, soft, shown]))
    };
    let ((ok, ok_soft), (warn, warn_soft), (bad, bad_soft)) = (state(ok), state(warn), state(bad));
    let colours = [
        ("--bg", ground),
        ("--surface", surface),
        ("--surface-2", second),
        ("--surface-3", third),
        ("--line", to_rgb(mix(mixed(text), mixed(surface), 0.16))),
        ("--ink", ink),
        ("--soft", soft),
        ("--faint", faint),
        ("--accent", accent),
        ("--accent-ink", c(Role::OnAccent)),
        (
            "--accent-soft",
            tinted(surface, accent, 0.2, &[ink, soft, link]),
        ),
        ("--link", link),
        ("--ok", ok),
        ("--ok-soft", ok_soft),
        ("--warn", warn),
        ("--warn-soft", warn_soft),
        ("--bad", bad),
        ("--bad-soft", bad_soft),
        ("--bad-ink", legible_on(bad)),
        ("--focus", focus),
    ];
    let mut out: Vec<(&'static str, String)> = colours
        .into_iter()
        .map(|(name, colour)| (name, colour.to_string()))
        .collect();
    out.push(("--glass", css_rgba(surface, active)));
    out.push(("--glass-blur", format!("{blur}px")));
    // The same colours as three numbers, for what is drawn with less of one.
    for (name, colour) in [
        ("--bg-rgb", ground),
        ("--ink-rgb", ink),
        ("--soft-rgb", soft),
        ("--link-rgb", link),
    ] {
        out.push((name, format!("{} {} {}", colour.0, colour.1, colour.2)));
    }
    // The main button under a pointer: further from its text, never nearer.
    let away = far_end(c(Role::OnAccent));
    let strong = to_rgb(mix(mixed(away), mixed(accent), 0.18));
    out.push(("--accent-strong", strong.to_string()));
    for (name, colour, strength) in [
        ("--hero-ok", accent, 0.2),
        ("--hero-warn", warn, 0.2),
        ("--hero-bad", bad, 0.2),
    ] {
        out.push((name, css_rgba(colour, strength)));
    }
    for (name, light, night) in [
        (
            "--shadow-1",
            "0 1px 2px rgb(13 27 30/.06),0 1px 1px rgb(13 27 30/.04)",
            "none",
        ),
        (
            "--shadow-2",
            "0 10px 30px rgb(13 27 30/.12),0 2px 6px rgb(13 27 30/.06)",
            "0 12px 32px rgb(0 0 0/.5)",
        ),
        ("--scrim", "rgb(13 27 30/.4)", "rgb(0 0 0/.55)"),
    ] {
        out.push((name, if dark { night } else { light }.to_string()));
    }
    out.push(("--r", format!("{:.2}", f64::from(t.corners) / 100.0)));
    // The wordmark of the home: slanted, with its two offsets, where the
    // home draws it so.
    let split = t.motion == Motion::Glitch;
    out.push((
        "--wordmark",
        if split {
            format!("-.02em .01em {},.02em -.01em {accent}", c(Role::AccentGlow))
        } else {
            "none".to_string()
        },
    ));
    out.push(("--split", if split { "1" } else { "0" }.to_string()));
    out.push((
        "--wordmark-style",
        if split { "italic" } else { "normal" }.to_string(),
    ));
    // Before the sign-in the wallpaper stands behind the panel (ADR 86).
    out.push(("--on-wall", c(Role::TextOnWallpaper).to_string()));
    out.push(("--veil", veil_of(t)));
    let city = matches!(
        &t.wallpaper,
        Wallpaper::BuiltIn {
            name: WallpaperName::City,
            ..
        }
    ) && dark;
    out.push(("--wallpaper", wall_of(t)));
    out.push(("--city", if city { "1" } else { "0" }.to_string()));
    // The page itself places the city, whose moon holds the hour and the
    // code: `initial` leaves it to it.
    out.push((
        "--wallpaper-place",
        if city { "initial" } else { "center/cover" }.to_string(),
    ));
    out.push(("color-scheme", t.base.slug().to_string()));
    out
}

// ---------------------------------------------------------------- wallpapers

/// The colours a wallpaper is drawn with: `all` of them (what glass may sit
/// on) and those of the bands where text sits straight on it (the bar at
/// the top, the names in the calm lower third).
struct Samples {
    all: Vec<Rgb>,
    text: Vec<Rgb>,
}

fn samples(wallpaper: &Wallpaper, base: Base) -> Samples {
    let dark = base == Base::Dark;
    let list = |values: &[u32]| values.iter().map(|v| hex(*v)).collect::<Vec<_>>();
    let (all, text): (Vec<u32>, Vec<u32>) = match wallpaper {
        Wallpaper::Gradient { colors, .. } => {
            let mut out = Vec::new();
            for pair in colors.windows(2) {
                for k in 0..=8 {
                    out.push(to_rgb(mix(
                        mixed(pair[1]),
                        mixed(pair[0]),
                        f64::from(k) / 8.0,
                    )));
                }
            }
            return Samples {
                all: out.clone(),
                text: out,
            };
        }
        Wallpaper::BuiltIn { name, .. } => match (name, dark) {
            (WallpaperName::Tide, false) => (
                vec![
                    0xf6eee4, 0xf3e6da, 0xe3eeee, 0xcfe7e6, 0xb7dcdc, 0x9ed0d2, 0x86c4c8, 0x70b8be,
                ],
                vec![0xf6eee4, 0xf3e6da, 0xcfe7e6, 0xb7dcdc, 0x9ed0d2],
            ),
            (WallpaperName::Tide, true) => (
                vec![
                    0x0a1320, 0x0d2230, 0x10303c, 0x0f3542, 0x0e404c, 0x0c4a55, 0x0a545e, 0x085d66,
                ],
                vec![0x0a1320, 0x0d2230, 0x0f3542, 0x0e404c, 0x0c4a55],
            ),
            (WallpaperName::Dune, false) => (
                vec![
                    0xf4ecf0, 0xf8e6da, 0xf7dcc4, 0xf3d3b6, 0xeec5a4, 0xe8b792, 0xe1a981,
                ],
                vec![0xf4ecf0, 0xf8e6da, 0xf3d3b6, 0xeec5a4],
            ),
            (WallpaperName::Dune, true) => (
                vec![
                    0x15101a, 0x231824, 0x3a2226, 0x3d2428, 0x46282a, 0x4e2c2b, 0x5f342d,
                ],
                vec![0x15101a, 0x231824, 0x3d2428, 0x46282a],
            ),
            (WallpaperName::Mist, false) => (
                vec![0xd7e4fb, 0xe9dcf8, 0xcfeeea, 0xeef1f6],
                vec![0xd7e4fb, 0xe9dcf8, 0xcfeeea, 0xeef1f6],
            ),
            (WallpaperName::Mist, true) => (
                vec![0x22365c, 0x3a2a5e, 0x12424a, 0x0c1018],
                vec![0x22365c, 0x3a2a5e, 0x12424a, 0x0c1018],
            ),
            (WallpaperName::Horizon, false) => (
                vec![
                    0xdfe3fb, 0xf0dcf3, 0xffdccf, 0xeee4f6, 0xeee6f6, 0xd9c9ea, 0xe4d8f0,
                ],
                vec![0xdfe3fb, 0xf0dcf3, 0xeee6f6, 0xeee4f6],
            ),
            (WallpaperName::Horizon, true) => (
                vec![
                    0x0d0820, 0x241b45, 0x6a2470, 0x1a1030, 0x120a22, 0x2a1747, 0x1a0f30,
                ],
                vec![0x0d0820, 0x241b45, 0x120a22, 0x1a1030],
            ),
            (WallpaperName::City, false) => (
                vec![
                    0xc9d6f1, 0xdcd5ee, 0xf3d4e2, 0xfbe4d6, 0xcfc6e4, 0xbeb3da, 0xb3abd3,
                ],
                vec![0xc9d6f1, 0xdcd5ee, 0xb3abd3, 0xbeb3da],
            ),
            (WallpaperName::City, true) => (
                vec![
                    0x04040d, 0x0d0a26, 0x2c1150, 0x5d1a5e, 0x2b1a52, 0x1c1240, 0x110c2b, 0x05040d,
                ],
                vec![0x04040d, 0x0d0a26, 0x05040d, 0x110c2b],
            ),
            (WallpaperName::CityDay, _) => (
                vec![
                    0x6d8dc5, 0x7493c9, 0x7e9bce, 0x92add7, 0xa3badf, 0xdce6f3, 0xf4f8f9,
                ],
                vec![0x7694ca, 0x7594c9, 0x89a5d3, 0xa2bee5],
            ),
            (WallpaperName::CityBlue, _) => (
                vec![
                    0x02081a, 0x030c24, 0x051234, 0x071840, 0x0f2a60, 0x799dd3, 0xbdd9ff,
                ],
                vec![0x030a1f, 0x040f2c, 0x060f29, 0x0b1f4a],
            ),
            (WallpaperName::CityGraphite, _) => (
                vec![
                    0x080809, 0x0c0c0e, 0x121214, 0x1a1a1c, 0x26272a, 0x85878b, 0xbdbfc5,
                ],
                vec![0x0a0a0b, 0x0d0d0e, 0x151517, 0x262629],
            ),
            (WallpaperName::Circuit, false) => (
                vec![0xf2f6f8, 0xeaf1f4, 0xe2eef1, 0xf1f5f7, 0xcbd8de],
                vec![0xf2f6f8, 0xeaf1f4, 0xf1f5f7],
            ),
            (WallpaperName::Circuit, true) => (
                vec![0x0c0e11, 0x12171b, 0x0f1c22, 0x0b0d10, 0x2c3942],
                vec![0x0c0e11, 0x12171b, 0x0b0d10],
            ),
            (WallpaperName::Pane, false) => (
                vec![0xe6eaf6, 0xdfe5f7, 0xebe2f3, 0xeff1f7],
                vec![0xe6eaf6, 0xdfe5f7, 0xeff1f7],
            ),
            (WallpaperName::Pane, true) => (
                vec![0x0f1019, 0x1a1b2e, 0x262a4a, 0x12131c],
                vec![0x0f1019, 0x1a1b2e, 0x12131c],
            ),
            (WallpaperName::Orbit, false) => (
                vec![0xece8f7, 0xf1e6f3, 0xfbe6ec, 0xf1eef8, 0xe3cff3],
                vec![0xece8f7, 0xf1e6f3, 0xf1eef8],
            ),
            (WallpaperName::Orbit, true) => (
                vec![0x0a0712, 0x161024, 0x221432, 0x0d0916, 0x5a2a86],
                vec![0x0a0712, 0x161024, 0x0d0916],
            ),
        },
    };
    Samples {
        all: list(&all),
        text: list(&text),
    }
}

// ---------------------------------------------------------------- contrast

/// A pair of colours that must be read one on the other.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Pair {
    /// Text on glass and on the background.
    Text,
    /// Secondary text, as shown on glass.
    TextSecondary,
    /// Links, as shown on glass.
    AccentText,
    /// Text on the accent.
    OnAccent,
    /// The bar and names on the wallpaper, under its veil.
    TextOnWallpaper,
}

impl Pair {
    /// Every pair, in the order they are reported.
    pub const ALL: [Pair; 5] = [
        Pair::Text,
        Pair::TextSecondary,
        Pair::AccentText,
        Pair::OnAccent,
        Pair::TextOnWallpaper,
    ];

    /// The colour of the pair a fix may change.
    #[must_use]
    pub fn role(self) -> Role {
        match self {
            Pair::Text => Role::Text,
            Pair::TextSecondary => Role::TextSecondary,
            Pair::AccentText => Role::AccentText,
            Pair::OnAccent => Role::OnAccent,
            Pair::TextOnWallpaper => Role::TextOnWallpaper,
        }
    }
}

/// The contrast of one [`Pair`], from 1 to 21.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Measure {
    /// The pair.
    pub pair: Pair,
    /// Its contrast: the worst over the backgrounds it is drawn on (the 5th
    /// percentile over the wallpaper, so a single bright window in a
    /// drawing does not fail a theme).
    pub ratio: f64,
}

impl Measure {
    /// Whether it can be read: at least [`AA`].
    #[must_use]
    pub fn passes(&self) -> bool {
        self.ratio >= AA
    }
}

fn percentile5(values: impl Iterator<Item = f64>) -> f64 {
    let mut values: Vec<f64> = values.collect();
    if values.is_empty() {
        return 21.0;
    }
    values.sort_by(f64::total_cmp);
    values[values.len() * 5 / 100]
}

/// Measures the five pairs of a theme against every background they are
/// drawn on: the opaque background; the glass over an app all dark
/// (`#14171b`) and all light (`#f1f3f4`); the glass over the wallpaper; and,
/// for names, the wallpaper itself under its veil. What the glass does to
/// what is behind it ([`curve`]) is counted, and its blur is not.
#[must_use]
pub fn measure(t: &Theme) -> Vec<Measure> {
    let g = glass(t.transparency);
    let seen = curve(t.base);
    let veil_colour = if t.base == Base::Dark {
        [0.0; 3]
    } else {
        [255.0; 3]
    };
    let veil = f64::from(t.wallpaper.veil()) / 100.0;
    let wall = samples(&t.wallpaper, t.base);
    let under = |w: Rgb| mix(veil_colour, mixed(w), veil);
    let surface = mixed(t.colors.get(Role::Surface));
    let fixed = [
        mixed(t.colors.get(Role::Background)),
        mix(surface, seen.seen([20.0, 23.0, 27.0]), g.panel),
        mix(surface, seen.seen([241.0, 243.0, 244.0]), g.panel),
    ];
    let on_wall: Vec<Mixed> = wall
        .all
        .iter()
        .map(|w| mix(surface, seen.seen(under(*w)), g.panel))
        .collect();
    let ink = mixed(t.colors.get(Role::Text));
    let shown = |role: Role| -> Mixed {
        let own = mixed(t.colors.get(role));
        match role {
            Role::TextSecondary => mix(ink, own, f64::from(g.secondary_mix) / 100.0),
            Role::AccentText => mix(ink, own, f64::from(g.link_mix) / 100.0),
            _ => own,
        }
    };
    let on_glass = |role: Role| {
        let c = shown(role);
        let worst = fixed
            .iter()
            .map(|b| ratio(c, *b))
            .fold(f64::INFINITY, f64::min);
        worst.min(percentile5(on_wall.iter().map(|b| ratio(c, *b))))
    };
    let names = mixed(t.colors.get(Role::TextOnWallpaper));
    Pair::ALL
        .into_iter()
        .map(|pair| Measure {
            pair,
            ratio: match pair {
                Pair::OnAccent => ratio(
                    mixed(t.colors.get(Role::OnAccent)),
                    mixed(t.colors.get(Role::Accent)),
                ),
                Pair::TextOnWallpaper => {
                    percentile5(wall.text.iter().map(|w| ratio(names, under(*w))))
                }
                other => on_glass(other.role()),
            },
        })
        .collect()
}

/// The pairs of a theme that cannot be read.
#[must_use]
pub fn failures(t: &Theme) -> Vec<Measure> {
    measure(t).into_iter().filter(|m| !m.passes()).collect()
}

fn ratio_of(t: &Theme, pair: Pair) -> f64 {
    measure(t)
        .into_iter()
        .find(|m| m.pair == pair)
        .map_or(21.0, |m| m.ratio)
}

/// Changes the lightness of the pair's colour, keeping its hue, until it
/// passes with a margin; else keeps the best found. Whether it passed.
fn adjust(t: &mut Theme, pair: Pair) -> bool {
    let role = pair.role();
    let original = t.colors.get(role);
    let (h, s, l) = hsl(original);
    let mut best = (ratio_of(t, pair), original);
    for d in 1..=100 {
        for l2 in [l - f64::from(d), l + f64::from(d)] {
            if l2 <= -1.0 || l2 >= 101.0 {
                continue;
            }
            t.colors.set(role, from_hsl(h, s, l2.clamp(0.0, 100.0)));
            let r = ratio_of(t, pair);
            if r >= AA + 0.1 {
                return true;
            }
            if r > best.0 {
                best = (r, t.colors.get(role));
            }
        }
    }
    t.colors.set(role, best.1);
    best.0 >= AA
}

/// The theme changed as little as possible so that every pair can be read,
/// in this order: the lightness of the failing colour, keeping its hue;
/// when no lightness does, less transparency or more veil, five at a time;
/// when glass and background cannot share a text colour at all, the
/// background moved towards the glass.
#[must_use]
pub fn fix(original: &Theme) -> Theme {
    let mut t = original.clone();
    let text_fits = |t: &Theme| {
        [Rgb(0, 0, 0), WHITE].iter().any(|c| {
            [Role::Surface, Role::Background]
                .iter()
                .all(|role| c.contrast(t.colors.get(*role)) >= AA + 0.4)
        })
    };
    for p in 1..=10 {
        if text_fits(&t) {
            break;
        }
        let moved = mix(
            mixed(original.colors.get(Role::Surface)),
            mixed(original.colors.get(Role::Background)),
            f64::from(p) / 10.0,
        );
        t.colors.set(Role::Background, to_rgb(moved));
    }
    for _ in 0..3 {
        for failing in failures(&t) {
            let pair = failing.pair;
            if pair == Pair::OnAccent {
                if !adjust(&mut t, pair) {
                    let on = legible_on(t.colors.get(Role::Accent));
                    t.colors.set(Role::OnAccent, on);
                }
                continue;
            }
            while !adjust(&mut t, pair) {
                if pair == Pair::TextOnWallpaper {
                    let veil = t.wallpaper.veil();
                    if veil >= 80 {
                        break;
                    }
                    t.wallpaper.set_veil((veil + 5).min(80));
                } else {
                    if t.transparency == 0 {
                        break;
                    }
                    t.transparency = t.transparency.saturating_sub(5);
                }
            }
        }
    }
    t
}

// ---------------------------------------------------------------- accents

/// The accent colours offered beside the colour picker: `(id, accent, link
/// on light, link on dark, glow)`.
pub const ACCENTS: [(&str, u32, u32, u32, u32); 6] = [
    ("tide", 0x0b7d77, 0x0a6b66, 0x62d6cd, 0x39b8b0),
    ("coral", 0xc2452f, 0xa53a27, 0xff9c88, 0xf08268),
    ("amber", 0x96600a, 0x7f5200, 0xf1ba55, 0xe0a23a),
    ("violet", 0x6a4de0, 0x5a3fd0, 0xb6a6ff, 0x9d88f5),
    ("blue", 0x1f66d6, 0x1a57b8, 0x8db8ff, 0x6ea2f2),
    ("graphite", 0x4b5560, 0x3e4750, 0xc6cfd7, 0x8b97a3),
];

/// The accent colours offered, as colours.
#[must_use]
pub fn accents() -> Vec<(&'static str, Rgb)> {
    ACCENTS.iter().map(|a| (a.0, hex(a.1))).collect()
}

/// Gives a theme a new accent: from one colour come the four that go with
/// it (text on it, links, glow), readable on the theme's glass.
pub fn set_accent(t: &mut Theme, accent: Rgb) {
    let dark = t.base == Base::Dark;
    let before = t.colors.get(Role::AccentGlow);
    t.colors.set(Role::Accent, accent);
    t.colors.set(Role::OnAccent, legible_on(accent));
    if let Some(preset) = ACCENTS.iter().find(|a| hex(a.1) == accent) {
        t.colors.set(
            Role::AccentText,
            hex(if dark { preset.3 } else { preset.2 }),
        );
        t.colors.set(Role::AccentGlow, hex(preset.4));
    } else {
        let (h, s, l) = hsl(accent);
        let surface = t.colors.get(Role::Surface);
        let mut x = l;
        while x > 2.0 && x < 98.0 && from_hsl(h, s, x).contrast(surface) < 6.0 {
            x += if dark { 2.0 } else { -2.0 };
        }
        t.colors.set(Role::AccentText, from_hsl(h, s, x));
        t.colors.set(Role::AccentGlow, from_hsl(h, s, l.max(62.0)));
    }
    t.glow.color = if t.glow.strength > 0 {
        accent
    } else {
        t.colors.get(Role::AccentGlow)
    };
    if t.glow.color2 == before && t.glow.strength == 0 {
        t.glow.color2 = accent;
    }
}

/// Moves a theme to the other base: the neutral colours change with it
/// (light text on a light surface helps nobody); the accent stays.
pub fn set_base(t: &mut Theme, base: Base) {
    if t.base == base {
        return;
    }
    let defaults = default_of(base).colors;
    let (accent, on_accent) = (t.colors.get(Role::Accent), t.colors.get(Role::OnAccent));
    t.base = base;
    for role in [
        Role::Surface,
        Role::Background,
        Role::Text,
        Role::TextSecondary,
        Role::TextOnWallpaper,
        Role::Focus,
    ] {
        t.colors.set(role, defaults.get(role));
    }
    set_accent(t, accent);
    t.colors.set(Role::OnAccent, on_accent);
}

// ---------------------------------------------------------------- built-ins

/// The four themes on the approved picture, one material in four lights: what
/// the control centre offers.
pub const LIGHTS: [&str; 4] = ["cyberpunk", "clear", "deep-blue", "graphite"];

/// The ids of the built-in themes, in the order a person chooses from: the
/// [four lights](LIGHTS) first. Read only: editing one makes a copy.
pub const BUILT_IN_IDS: [&str; 10] = [
    "cyberpunk",
    "clear",
    "deep-blue",
    "graphite",
    "light",
    "dark",
    "synthwave",
    "cyberdream",
    "tokyo-night",
    "fluoromachine",
];

fn colors(values: [u32; 11]) -> Colors {
    Colors(values.map(hex))
}

#[allow(clippy::too_many_arguments)]
fn made(
    name: &str,
    base: Base,
    values: [u32; 11],
    transparency: u8,
    corners: u8,
    glow: (u8, u32, u32),
    motion: Motion,
    wallpaper: WallpaperName,
) -> Theme {
    Theme {
        name: name.to_string(),
        base,
        colors: colors(values),
        transparency,
        corners,
        glow: Glow {
            strength: glow.0,
            color: hex(glow.1),
            color2: hex(glow.2),
        },
        motion,
        wallpaper: Wallpaper::BuiltIn {
            name: wallpaper,
            veil: 0,
        },
    }
}

/// The built-in Light or Dark theme: what a theme of that base leaves out.
#[must_use]
pub fn default_of(base: Base) -> Theme {
    match base {
        Base::Light => made(
            "Light",
            Base::Light,
            [
                0x0b7d77, 0xffffff, 0x0a6b66, 0x39b8b0, 0xf7f9f9, 0xf3f5f5, 0x111a20, 0x44525c,
                0x0d1b22, 0xf2a31b, 0x0d1b22,
            ],
            50,
            100,
            (0, 0x39b8b0, 0x0b7d77),
            Motion::Spring,
            WallpaperName::Tide,
        ),
        Base::Dark => made(
            "Dark",
            Base::Dark,
            [
                0x0b7d77, 0xffffff, 0x62d6cd, 0x39b8b0, 0x141a1f, 0x12171b, 0xeef3f6, 0xb7c3cb,
                0xf3f8fa, 0xf2a31b, 0xffffff,
            ],
            50,
            100,
            (0, 0x39b8b0, 0x0b7d77),
            Motion::Spring,
            WallpaperName::Tide,
        ),
    }
}

/// A shell theme from a terminal palette: its accent, background, text and
/// sixteen colours take the roles that match them; then [`fix`] makes
/// whatever the terminal's colours do not reach readable on glass.
#[must_use]
pub fn from_palette(name: &str, palette: &Palette) -> Theme {
    let base = if palette.is_light() {
        Base::Light
    } else {
        Base::Dark
    };
    let mut t = default_of(base);
    t.name = clean_name(name).chars().take(NAME_MAX).collect();
    let accent = palette.accent;
    let on_accent = if palette.background.contrast(accent) >= AA {
        palette.background
    } else {
        legible_on(accent)
    };
    let surface = if palette.ansi[0] == palette.background {
        palette.background
    } else {
        palette.ansi[0]
    };
    for (role, colour) in [
        (Role::Accent, accent),
        (Role::OnAccent, on_accent),
        (Role::AccentText, palette.ansi[6]),
        (Role::AccentGlow, palette.ansi[6]),
        (Role::Surface, surface),
        (Role::Background, palette.background),
        (Role::Text, palette.foreground),
        (Role::TextSecondary, palette.ansi[7]),
        (Role::TextOnWallpaper, palette.ansi[15]),
        (Role::Attention, palette.ansi[3]),
        (Role::Focus, palette.ansi[10]),
    ] {
        t.colors.set(role, colour);
    }
    t.glow = Glow {
        strength: 0,
        color: accent,
        color2: palette.ansi[6],
    };
    fix(&t)
}

fn from_terminal(id: &str, name: &str) -> Option<Theme> {
    let text = palette::built_in(id)?;
    Palette::parse(text).ok().map(|p| from_palette(name, &p))
}

/// A built-in theme by its id (see [`BUILT_IN_IDS`]).
#[must_use]
pub fn builtin(id: &str) -> Option<Theme> {
    // Every page asks for one, and two are derived from a terminal palette.
    static MADE: LazyLock<Vec<(&str, Theme)>> = LazyLock::new(|| {
        BUILT_IN_IDS
            .iter()
            .filter_map(|id| make(id).map(|theme| (*id, theme)))
            .collect()
    });
    MADE.iter()
        .find(|(made, _)| *made == id)
        .map(|(_, theme)| theme.clone())
}

fn make(id: &str) -> Option<Theme> {
    Some(match id {
        "light" => default_of(Base::Light),
        "dark" => default_of(Base::Dark),
        "cyberpunk" => {
            let mut t = from_terminal("cyberpunk", "Cyberpunk")?;
            // The amber the figures are drawn with (ADR 88): a mark, a hatch
            // and a bar of the page are one colour.
            t.colors.set(Role::Attention, hex(0xffc24b));
            t.transparency = 80;
            t.corners = 100;
            t.glow = Glow {
                strength: 70,
                color: t.colors.get(Role::Accent),
                color2: t.colors.get(Role::AccentGlow),
            };
            // The amber of a mark and of a hatch (ADR 88), so that both match.
            t.colors.set(Role::Attention, hex(0x00ff_c24b));
            t.motion = Motion::Glitch;
            t.wallpaper = Wallpaper::BuiltIn {
                name: WallpaperName::City,
                veil: 0,
            };
            fix(&t)
        }
        "clear" => made(
            "Clear",
            Base::Light,
            [
                0xd3166c, 0xffffff, 0x0a5f87, 0x0a6f9c, 0xffffff, 0xeef2fa, 0x0a1220, 0x37456a,
                0x0a1220, 0xf0a20a, 0x0a6f9c,
            ],
            80,
            100,
            (0, 0xd3166c, 0x0a8fc4),
            Motion::Smooth,
            WallpaperName::CityDay,
        ),
        "deep-blue" => made(
            "Deep blue",
            Base::Dark,
            [
                0x5aa4ff, 0x020c24, 0x86ecff, 0x86ecff, 0x050d26, 0x030818, 0xeef4ff, 0xc6d5f4,
                0xf4f8ff, 0xffc24b, 0x86ecff,
            ],
            80,
            100,
            (0, 0x5aa4ff, 0x86ecff),
            Motion::Smooth,
            WallpaperName::CityBlue,
        ),
        "graphite" => made(
            "Graphite",
            Base::Dark,
            [
                0xf2f2f4, 0x101012, 0xe9e9ec, 0xffffff, 0x141417, 0x080809, 0xf4f4f5, 0xd0d1d6,
                0xffffff, 0xffc24b, 0xffffff,
            ],
            80,
            100,
            (0, 0x8a8c93, 0xe9e9ec),
            Motion::Smooth,
            WallpaperName::CityGraphite,
        ),
        "tokyo-night" => {
            let mut t = from_terminal("tokyo-night", "Tokyo Night")?;
            t.transparency = 80;
            t.glow = Glow {
                strength: 20,
                color: t.colors.get(Role::Accent),
                color2: hex(0xbb9af7),
            };
            t.wallpaper = Wallpaper::BuiltIn {
                name: WallpaperName::Pane,
                veil: 0,
            };
            fix(&t)
        }
        // Colours from Synthwave '84 (MIT), Cyberdream (MIT) and
        // Fluoromachine (MIT); everything else is paapeOS's own.
        "synthwave" => made(
            "Synthwave",
            Base::Dark,
            [
                0xff7edb, 0x2a0a22, 0x36f9f6, 0xf97e72, 0x241b2f, 0x171520, 0xffffff, 0xcbc3e0,
                0xffffff, 0xfede5d, 0x36f9f6,
            ],
            65,
            90,
            (55, 0xff7edb, 0x36f9f6),
            Motion::Smooth,
            WallpaperName::Horizon,
        ),
        "cyberdream" => made(
            "Cyberdream",
            Base::Dark,
            [
                0x5ef1ff, 0x04181b, 0x5ef1ff, 0xff5ef1, 0x16181a, 0x101214, 0xffffff, 0xb9c0cc,
                0xffffff, 0xffbd5e, 0xf1ff5e,
            ],
            75,
            55,
            (40, 0x5ef1ff, 0xff5ef1),
            Motion::Smooth,
            WallpaperName::Circuit,
        ),
        "fluoromachine" => made(
            "Fluoromachine",
            Base::Dark,
            [
                0xfc199a, 0x17000d, 0x61e2ff, 0xaf6df9, 0x1c1528, 0x130e1c, 0xffffff, 0xc9bcdf,
                0xffffff, 0xffcc00, 0x61e2ff,
            ],
            60,
            70,
            (60, 0xfc199a, 0x61e2ff),
            Motion::Glitch,
            WallpaperName::Orbit,
        ),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc(extra: &str) -> String {
        format!(r#"{{"format":"paapeos.theme","version":1,"name":"T","base":"dark"{extra}}}"#)
    }

    #[test]
    fn every_built_in_theme_can_be_read() {
        for id in BUILT_IN_IDS {
            let theme = builtin(id).expect(id);
            let failing = failures(&theme);
            assert!(failing.is_empty(), "{id}: {failing:?}");
            assert_eq!(Theme::from_value(&theme.to_value()), Ok(theme), "{id}");
        }
    }

    #[test]
    fn cyberpunk_and_tokyo_night_come_from_the_terminal_palettes() {
        let cyberpunk = builtin("cyberpunk").unwrap();
        let terminal = Palette::parse(palette::built_in("cyberpunk").unwrap()).unwrap();
        assert_eq!(cyberpunk.colors.get(Role::Accent), terminal.accent);
        assert_eq!(cyberpunk.colors.get(Role::Background), terminal.background);
        // The one colour of its own: the amber of the marks of a figure (ADR 88).
        assert_eq!(cyberpunk.colors.get(Role::Attention), hex(0x00ff_c24b));
        let tokyo = builtin("tokyo-night").unwrap();
        let terminal = Palette::parse(palette::built_in("tokyo-night").unwrap()).unwrap();
        assert_eq!(tokyo.colors.get(Role::Accent), terminal.accent);
    }

    #[test]
    fn the_smallest_theme_takes_the_rest_from_its_base() {
        let theme = Theme::parse(&doc("")).unwrap();
        assert_eq!(theme.colors, builtin("dark").unwrap().colors);
        assert_eq!(theme.transparency, 50);
        let light = Theme::parse(&doc("").replace("dark", "light")).unwrap();
        assert_eq!(light.base, Base::Light);
    }

    #[test]
    fn colours_are_only_six_digit_hex() {
        for wrong in [
            "\"red\"",
            "\"#fff\"",
            "\"var(--x)\"",
            "\"url(x)\"",
            "\"rgb(1,2,3)\"",
            "\"#12345g\"",
            "\"#1234567\"",
            "12",
        ] {
            let error = Theme::parse(&doc(&format!(r#","colors":{{"text":{wrong}}}"#)));
            assert_eq!(
                error,
                Err(ThemeError::Colour("colors.text".into())),
                "{wrong}"
            );
        }
        let ok = Theme::parse(&doc(r##","colors":{"text":"#ABCDEF"}"##)).unwrap();
        assert_eq!(ok.colors.get(Role::Text), Rgb(0xab, 0xcd, 0xef));
    }

    #[test]
    fn numbers_are_json_numbers_in_range() {
        for wrong in ["\"50\"", "101", "-1", "null", "1e999"] {
            let error = Theme::parse(&doc(&format!(r#","transparency":{wrong}"#)));
            assert!(
                matches!(
                    error,
                    Err(ThemeError::Number { .. }) | Err(ThemeError::NotJson)
                ),
                "{wrong}: {error:?}"
            );
        }
        assert_eq!(
            Theme::parse(&doc(r#","corners":12.6"#)).unwrap().corners,
            13
        );
    }

    #[test]
    fn unknown_fields_are_dropped_and_prototypes_ignored() {
        let theme = Theme::parse(&doc(
            r##","css":"body{}","__proto__":{"x":1},"colors":{"__proto__":"#000000","html":"<b>"}"##,
        ))
        .unwrap();
        let back = theme.to_value();
        assert!(back.get("css").is_none() && back.get("__proto__").is_none());
        assert!(back["colors"].get("html").is_none());
    }

    #[test]
    fn the_document_as_a_whole_is_checked() {
        assert_eq!(Theme::parse("x"), Err(ThemeError::NotJson));
        assert_eq!(Theme::parse("[]"), Err(ThemeError::NotATheme));
        assert_eq!(
            Theme::parse(r#"{"format":"other","version":1}"#),
            Err(ThemeError::NotATheme)
        );
        assert_eq!(
            Theme::parse(&doc("").replace("\"version\":1", "\"version\":2")),
            Err(ThemeError::Newer)
        );
        assert_eq!(
            Theme::parse(&doc("").replace("\"version\":1", "\"version\":\"1\"")),
            Err(ThemeError::NoVersion)
        );
        assert_eq!(
            Theme::parse(&" ".repeat(TEXT_MAX + 1)),
            Err(ThemeError::TooLarge)
        );
        assert!(matches!(
            Theme::parse(&doc(r#","motion":"bounce""#)),
            Err(ThemeError::OneOf { .. })
        ));
        assert!(matches!(
            Theme::parse(&doc(r#","wallpaper":{"kind":"image","ref":"x"}"#)),
            Err(ThemeError::OneOf { .. })
        ));
        assert_eq!(
            Theme::parse(&doc(
                r##","wallpaper":{"kind":"gradient","colors":["#000000"]}"##
            )),
            Err(ThemeError::Colours("wallpaper.colors".into()))
        );
    }

    #[test]
    fn names_are_cleaned_and_bounded() {
        let named = |name: &str| Theme::parse(&doc("").replace("\"T\"", name));
        assert_eq!(named("\"  a\\u202eb\\u0000  c \"").unwrap().name, "a b c");
        assert_eq!(named("\"\\u200b \""), Err(ThemeError::Name));
        assert_eq!(
            named(&format!("\"{}\"", "x".repeat(25))),
            Err(ThemeError::Name)
        );
    }

    #[test]
    fn an_unreadable_theme_is_fixed_with_the_least_change() {
        let mut theme = builtin("light").unwrap();
        theme.colors.set(Role::TextSecondary, hex(0xdddddd));
        theme.colors.set(Role::OnAccent, hex(0x0c8a83));
        theme.colors.set(Role::TextOnWallpaper, hex(0xf0f0f0));
        assert_eq!(failures(&theme).len(), 3);
        let fixed = fix(&theme);
        assert!(failures(&fixed).is_empty(), "{:?}", failures(&fixed));
        // The text keeps its colour; the background and the accent too.
        assert_eq!(fixed.colors.get(Role::Text), theme.colors.get(Role::Text));
        assert_eq!(
            fixed.colors.get(Role::Accent),
            theme.colors.get(Role::Accent)
        );
    }

    #[test]
    fn glass_and_background_that_share_no_text_are_brought_together() {
        let mut theme = builtin("dark").unwrap();
        theme.colors.set(Role::Surface, hex(0xf7f9f9));
        let fixed = fix(&theme);
        assert!(failures(&fixed).is_empty(), "{:?}", failures(&fixed));
    }

    #[test]
    fn a_new_accent_brings_readable_colours_with_it() {
        let mut theme = builtin("dark").unwrap();
        set_accent(&mut theme, hex(0x6a4de0));
        assert_eq!(theme.colors.get(Role::AccentText), hex(0xb6a6ff));
        set_accent(&mut theme, hex(0x123456));
        assert!(failures(&theme).iter().all(|m| m.pair != Pair::OnAccent));
        set_base(&mut theme, Base::Light);
        assert_eq!(theme.colors.get(Role::Text), hex(0x111a20));
    }

    #[test]
    fn variables_are_numbers_and_colours_only() {
        let theme = Theme::parse(&doc(r#","name":"</style><script>""#)).unwrap();
        for (name, value) in builtin("cyberpunk")
            .unwrap()
            .variables()
            .into_iter()
            .chain(theme.variables())
        {
            assert!(name.starts_with("--") || name == "color-scheme");
            assert!(
                !value.contains(['<', '>', ';', '{', '}']),
                "{name}: {value}"
            );
        }
    }

    /// Every text of the pages with a navigation, on every surface it is
    /// drawn on.
    fn unreadable_on_pages(theme: &Theme) -> Vec<String> {
        let variables: std::collections::BTreeMap<_, _> =
            theme.page_variables().into_iter().collect();
        let colour = |name: &str| Rgb::parse(&variables[name]).expect(name);
        let everywhere = ["--bg", "--surface", "--surface-2", "--surface-3"];
        let mut pairs: Vec<(&str, &str)> = Vec::new();
        for text in ["--ink", "--soft", "--link", "--ok", "--warn", "--bad"] {
            pairs.extend(everywhere.map(|on| (text, on)));
        }
        pairs.extend(everywhere[..3].iter().map(|on| ("--faint", *on)));
        pairs.extend(everywhere[..2].iter().map(|on| ("--focus", *on)));
        for soft in ["--accent-soft", "--ok-soft", "--warn-soft", "--bad-soft"] {
            pairs.extend([("--ink", soft), ("--soft", soft)]);
        }
        pairs.extend([
            ("--accent-ink", "--accent"),
            ("--accent-ink", "--accent-strong"),
            ("--link", "--accent-soft"),
            ("--ok", "--ok-soft"),
            ("--warn", "--warn-soft"),
            ("--bad", "--bad-soft"),
            ("--bad-ink", "--bad"),
        ]);
        pairs
            .into_iter()
            .filter(|(text, on)| colour(text).contrast(colour(on)) < AA)
            .map(|(text, on)| {
                let ratio = colour(text).contrast(colour(on));
                format!("{}: {text} on {on}: {ratio:.2}", theme.name)
            })
            .collect()
    }

    #[test]
    fn every_text_of_the_pages_can_be_read_in_every_theme() {
        for id in BUILT_IN_IDS {
            let failing = unreadable_on_pages(&builtin(id).unwrap());
            assert!(failing.is_empty(), "{failing:?}");
        }
        // A person's own theme may hold anything: grey on grey, a dark base
        // with light surfaces, an accent nobody could read.
        for colours in [
            r##""text":"#777777","background":"#888888","surface":"#808080","accent":"#7f7f7f""##,
            r##""text":"#111111","background":"#fefefe","surface":"#ffffff""##,
            r##""accent":"#0000ff","accent_text":"#0000ff","on_accent":"#000000","focus":"#000000""##,
        ] {
            let theme = Theme::parse(&doc(&format!(r#","colors":{{{colours}}}"#))).unwrap();
            let failing = unreadable_on_pages(&theme);
            assert!(failing.is_empty(), "{colours}: {failing:?}");
        }
    }

    #[test]
    fn the_panel_before_the_sign_in_is_read_over_every_wallpaper() {
        for id in BUILT_IN_IDS {
            let theme = builtin(id).unwrap();
            let variables: std::collections::BTreeMap<_, _> =
                theme.page_variables().into_iter().collect();
            let colour = |name: &str| mixed(Rgb::parse(&variables[name]).expect(name));
            let (_, opaque, _) = PAGE_GLASS;
            for wall in samples(&theme.wallpaper, theme.base).all {
                let panel = mix(colour("--surface"), mixed(wall), opaque);
                // A second button is a fifth of the quieter text over it.
                let button = mix(colour("--soft"), panel, 0.2);
                for (text, on) in [
                    ("--ink", panel),
                    ("--soft", panel),
                    ("--link", panel),
                    ("--ink", button),
                ] {
                    let ratio = to_rgb(colour(text)).contrast(to_rgb(on));
                    assert!(ratio >= AA, "{id}: {text} over {wall}: {ratio:.2}");
                }
            }
        }
    }

    #[test]
    fn the_pages_take_the_themes_own_colours() {
        let theme = builtin("cyberpunk").unwrap();
        let variables: std::collections::BTreeMap<_, _> =
            theme.page_variables().into_iter().collect();
        assert_eq!(variables["--bg"], "#08070f");
        assert_eq!(variables["--accent"], "#ff2f92");
        assert_eq!(
            variables["--wordmark"],
            "-.02em .01em #27e3ff,.02em -.01em #ff2f92"
        );
        assert_eq!(variables["color-scheme"], "dark");
        assert!(variables["--wallpaper"].contains("night-city.webp"));
        assert_eq!(variables["--wallpaper-place"], "initial");
        let other: std::collections::BTreeMap<_, _> = builtin("tokyo-night")
            .unwrap()
            .page_variables()
            .into_iter()
            .collect();
        assert!(other["--wallpaper"].contains("/pane-dark.svg"));
        assert_eq!(other["--wallpaper-place"], "center/cover");
        for (name, value) in variables {
            assert!(name.starts_with("--") || name == "color-scheme");
            assert!(
                !value.contains(['<', '>', ';', '{', '}']),
                "{name}: {value}"
            );
        }
    }

    #[test]
    fn the_glass_follows_one_number() {
        let opaque = glass(0);
        assert!((opaque.panel - 1.0).abs() < 1e-9 && opaque.blur == 8 && opaque.secondary_mix == 0);
        let clear = glass(100);
        assert_eq!(
            (clear.blur, clear.secondary_mix, clear.link_mix),
            (38, 65, 87)
        );
        // The bar lets more through than a window, and a sheet less.
        let one = glass(80);
        assert!(one.dock < one.panel && one.panel < one.active);
    }

    #[test]
    fn four_themes_are_one_material_on_one_picture() {
        let drawn = |id: &str| -> std::collections::BTreeMap<_, _> {
            builtin(id).unwrap().variables().into_iter().collect()
        };
        assert_eq!(BUILT_IN_IDS[..4], LIGHTS);
        assert_eq!(LIGHTS[0], crate::settings::DEFAULT_THEME);
        let first = drawn(LIGHTS[0]);
        for id in LIGHTS {
            assert!(has_moon(&builtin(id).unwrap()), "{id}");
            let variables = drawn(id);
            for name in ["--ga", "--gw", "--gd", "--gb", "--r"] {
                assert_eq!(variables[name], first[name], "{id}: {name}");
            }
            for name in ["--lit", "--rim", "--wall-soft", "--tone", "--tone2"] {
                assert!(variables.contains_key(name), "{id}: {name}");
            }
        }
        // By day the picture is lifted, and by night it is held.
        assert!(drawn("clear")["--seen"].ends_with("brightness(1.35)"));
        assert!(first["--seen"].ends_with("brightness(0.7)"));
        assert!(!drawn("tokyo-night").contains_key("--lit"));
    }

    #[test]
    fn the_picture_of_the_city_is_one_in_four_lights() {
        let of = |name: WallpaperName| (name.picture(Base::Light), name.picture(Base::Dark));
        assert_eq!(of(WallpaperName::City), (None, Some("night-city.webp")));
        assert_eq!(
            of(WallpaperName::CityDay),
            (Some("city-day.webp"), Some("city-day.webp"))
        );
        assert_eq!(of(WallpaperName::Tide), (None, None));
    }
}
