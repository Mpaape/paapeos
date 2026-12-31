//! What one person keeps of the visual shell, on the server (ADR 27): the
//! theme they chose, their own themes, a few quick changes to the theme and
//! the arrangement of their home screen.
//!
//! The document is read like a theme: from untrusted JSON, into a new value
//! made of the known fields, every theme through
//! [`Theme::from_value`](super::theme::Theme::from_value), every limit
//! enforced, and what is kept is read the same way again when it is loaded.
//! An arrangement only names things (groups, items); what those things are
//! always comes from the API, so a name that no longer matches anything is
//! kept and simply not drawn.
//!
//! # Examples
//!
//! ```
//! use paapeos_core::shell::prefs::Prefs;
//!
//! let prefs = Prefs::parse(r#"{"version":1,"theme":"cyberpunk","arrangement":{"dock":["m:media"]}}"#)?;
//! assert_eq!(prefs.theme, "cyberpunk");
//! assert_eq!(prefs.effective("light", false).name, "Cyberpunk");
//! // Who chose none gets the server's.
//! assert_eq!(Prefs::default().effective("light", false).name, "Light");
//! assert_eq!(prefs.arrangement.dock, ["m:media"]);
//! # Ok::<(), paapeos_core::shell::prefs::PrefsError>(())
//! ```

use super::theme::{self, Theme, ThemeError, WallpaperName};
use crate::presentation::palette::Rgb;
use crate::settings::AUTO_THEME;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;

/// The newest version of the document. In version 1 `auto` was also what a
/// person who had chosen nothing held; since version 2 (ADR 86) that is
/// [`SERVER_THEME`], and `auto` is a choice.
pub const VERSION: u64 = 2;
/// The value of [`Prefs::theme`] of whoever chose none: the server's
/// default theme, whatever it is at the time.
pub const SERVER_THEME: &str = "default";
/// The longest document read, in bytes.
pub const TEXT_MAX: usize = 256 * 1024;
/// The most themes of one person's own.
pub const OWN_THEMES_MAX: usize = 30;
/// The most pages of the home screen.
pub const PAGES_MAX: usize = 8;
/// The most groups on one page.
pub const PER_PAGE_MAX: usize = 6;
/// The most apps a person puts in the dock.
pub const DOCK_MAX: usize = 16;
/// The most groups of one person's own.
pub const GROUPS_MAX: usize = 24;
/// The most entries in each list or map of an arrangement.
pub const ENTRIES_MAX: usize = 512;
/// The longest key of an item or id of a group.
pub const KEY_MAX: usize = 80;
/// The longest name of a group, in characters, once cleaned.
pub const NAME_MAX: usize = 24;

/// Why a document of preferences was refused. It names what is wrong; the
/// document is refused as a whole.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum PrefsError {
    /// Longer than [`TEXT_MAX`], or not JSON of the right shape.
    #[error("the preferences are not valid: {0}")]
    Shape(String),
    /// A version newer than [`VERSION`].
    #[error("these preferences are from a newer version of paapeOS")]
    Newer,
    /// A theme of the person's own is not a theme.
    #[error("theme {id}: {error}")]
    Theme {
        /// The id of the theme.
        id: String,
        /// What is wrong with it.
        error: ThemeError,
    },
    /// A limit was passed or an id is malformed.
    #[error("{0}")]
    Limit(String),
}

/// A group of the person's own, made in edit mode.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OwnGroup {
    /// `own:` and a number, so it can never be taken for a section's id.
    pub id: String,
    /// Its name.
    pub name: String,
}

/// How a person arranged their home screen. Groups are named by id (a
/// section's id, or `own:<n>`) and items by key (`m:<module>`,
/// `s:<section>`, `svc:<service>`, `web:<name>`, `app:<app>`, `sys:<name>`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Arrangement {
    /// The groups on each page, in order. Empty: the order of the sections.
    pub pages: Vec<Vec<String>>,
    /// The apps the person put in the dock, in their order. The places of
    /// every day stand there by themselves, before those that are not named.
    pub dock: Vec<String>,
    /// The places of every day the person took off the dock.
    pub undocked: Vec<String>,
    /// The person's own groups.
    pub groups: Vec<OwnGroup>,
    /// New names for groups, by group id.
    pub names: BTreeMap<String, String>,
    /// The group an item was moved to, by item key.
    pub places: BTreeMap<String, String>,
    /// The order of items in a group, by group id.
    pub order: BTreeMap<String, Vec<String>>,
    /// Items taken off the home screen; still in "All apps".
    pub hidden: Vec<String>,
    /// How the person arranged the menu. A document from before it has
    /// none, and one that changed nothing of it keeps none.
    #[serde(skip_serializing_if = "Menu::is_empty")]
    pub menu: Menu,
}

/// How a person arranged the menu (ADR 92): the order of its groups, the
/// group and the order of its places, and the modules they turned off.
/// Groups are named by slug (`media`, `files`, `personal`, `work`,
/// `network`, `system`) and places by key, as in the rest of an
/// [`Arrangement`]. What is not named stands where the system puts it.
///
/// ```
/// use paapeos_core::shell::prefs::Prefs;
///
/// let prefs = Prefs::parse(r#"{"arrangement":{"menu":{"groups":["work"],"off":["m:ml"]}}}"#)?;
/// assert_eq!(prefs.arrangement.menu.groups, ["work"]);
/// assert!(prefs.arrangement.menu.is_off("m:ml"));
/// // Nothing turns the settings off: the way back is there.
/// assert!(Prefs::parse(r#"{"arrangement":{"menu":{"off":["sys:settings"]}}}"#).is_err());
/// # Ok::<(), paapeos_core::shell::prefs::PrefsError>(())
/// ```
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Menu {
    /// The groups in the person's order. One that is not named comes after
    /// them, in the order of the system.
    pub groups: Vec<String>,
    /// The group a place was moved to, by item key.
    pub places: BTreeMap<String, String>,
    /// The order of the places of a group, by group. One that is not named
    /// comes after them, in the order of the system.
    pub order: BTreeMap<String, Vec<String>>,
    /// The modules turned off: each is out of the menu, of the search and of
    /// the home, with what is a part of it, until it is turned on again.
    pub off: Vec<String>,
}

/// The key of the settings, which nothing turns off.
pub const ALWAYS_ON: &str = "sys:settings";

impl Menu {
    /// Whether the person changed nothing of the menu.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.groups.is_empty()
            && self.places.is_empty()
            && self.order.is_empty()
            && self.off.is_empty()
    }

    /// Whether the person turned `key` off.
    #[must_use]
    pub fn is_off(&self, key: &str) -> bool {
        self.off.iter().any(|one| one == key)
    }

    fn checked(self) -> Result<Menu, PrefsError> {
        let slug = |id: &String| crate::sections::is_slug(id);
        let mut seen = std::collections::BTreeSet::new();
        if self.groups.len() > GROUPS_MAX
            || !self.groups.iter().all(|id| slug(id) && seen.insert(id))
        {
            return Err(limit("the menu lists its groups, each once"));
        }
        if self.places.len() > ENTRIES_MAX
            || self.order.len() > GROUPS_MAX
            || self.off.len() > ENTRIES_MAX
        {
            return Err(limit(format!("at most {ENTRIES_MAX} entries in each list")));
        }
        let placed = |(key, group): (&String, &String)| is_item_key(key) && slug(group);
        if !self.places.iter().all(placed) {
            return Err(limit("the menu puts items in its groups"));
        }
        for (group, keys) in &self.order {
            if !slug(group) || keys.len() > ENTRIES_MAX || !keys.iter().all(|k| is_item_key(k)) {
                return Err(limit("an order lists the items of a group of the menu"));
            }
        }
        if !self.off.iter().all(|k| is_item_key(k)) || self.is_off(ALWAYS_ON) {
            return Err(limit("only modules are turned off, and never the settings"));
        }
        Ok(self)
    }
}

/// One theme of the person's own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OwnTheme {
    /// `t1`, `t2`... never the id of a built-in theme.
    pub id: String,
    /// The theme.
    pub theme: Theme,
}

/// Everything one person keeps.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Prefs {
    /// [`SERVER_THEME`], `auto`, or the id of a built-in or own theme.
    pub theme: String,
    /// In `auto`, the theme by day.
    pub auto_light: String,
    /// In `auto`, the theme by night.
    pub auto_dark: String,
    /// A quick change of the accent, over the chosen theme.
    pub accent: Option<Rgb>,
    /// A quick change of the wallpaper, over the chosen theme.
    pub wallpaper: Option<WallpaperName>,
    /// A quick change of the transparency, over the chosen theme.
    pub transparency: Option<u8>,
    /// The person's own themes.
    pub themes: Vec<OwnTheme>,
    /// The arrangement of the home screen.
    pub arrangement: Arrangement,
}

impl Default for Prefs {
    fn default() -> Prefs {
        Prefs {
            theme: SERVER_THEME.to_string(),
            auto_light: "light".to_string(),
            auto_dark: "dark".to_string(),
            accent: None,
            wallpaper: None,
            transparency: None,
            themes: Vec::new(),
            arrangement: Arrangement::default(),
        }
    }
}

#[derive(Deserialize)]
#[serde(default)]
struct Wire {
    version: Option<u64>,
    theme: Option<String>,
    auto: Option<AutoWire>,
    accent: Option<String>,
    wallpaper: Option<String>,
    transparency: Option<u8>,
    themes: Vec<OwnWire>,
    arrangement: Arrangement,
}

impl Default for Wire {
    fn default() -> Wire {
        Wire {
            version: Some(VERSION),
            theme: None,
            auto: None,
            accent: None,
            wallpaper: None,
            transparency: None,
            themes: Vec::new(),
            arrangement: Arrangement::default(),
        }
    }
}

#[derive(Deserialize)]
struct AutoWire {
    light: String,
    dark: String,
}

#[derive(Deserialize)]
struct OwnWire {
    id: String,
    doc: Value,
}

fn limit(text: impl Into<String>) -> PrefsError {
    PrefsError::Limit(text.into())
}

/// An item key: a short lowercase kind, a colon, then letters, digits and
/// `.`, `_`, `-`, `:`.
#[must_use]
pub fn is_item_key(key: &str) -> bool {
    let Some((kind, rest)) = key.split_once(':') else {
        return false;
    };
    key.len() <= KEY_MAX
        && (1..=8).contains(&kind.len())
        && kind.bytes().all(|b| b.is_ascii_lowercase())
        && !rest.is_empty()
        && rest
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-' | b':'))
}

/// A group id: a section's id, or `own:` and a number from 1 to 999.
#[must_use]
pub fn is_group_id(id: &str) -> bool {
    match id.strip_prefix("own:") {
        Some(number) => {
            (1..=3).contains(&number.len())
                && number.bytes().all(|b| b.is_ascii_digit())
                && !number.starts_with('0')
        }
        None => crate::sections::is_slug(id),
    }
}

fn clean_group_name(name: &str) -> Result<String, PrefsError> {
    let clean = theme::clean_name(name);
    if clean.is_empty() || clean.chars().count() > NAME_MAX {
        return Err(limit(format!(
            "a group's name must have from 1 to {NAME_MAX} characters"
        )));
    }
    Ok(clean)
}

fn own_theme_id(id: &str) -> bool {
    id.strip_prefix('t').is_some_and(|n| {
        (1..=3).contains(&n.len()) && n.bytes().all(|b| b.is_ascii_digit()) && !n.starts_with('0')
    })
}

impl Arrangement {
    /// Checks every limit and id, and cleans the names.
    ///
    /// # Errors
    ///
    /// [`PrefsError::Limit`] naming what is wrong.
    pub fn checked(mut self) -> Result<Arrangement, PrefsError> {
        if self.pages.len() > PAGES_MAX {
            return Err(limit(format!("at most {PAGES_MAX} pages")));
        }
        let mut seen = std::collections::BTreeSet::new();
        for page in &self.pages {
            if page.len() > PER_PAGE_MAX {
                return Err(limit(format!("at most {PER_PAGE_MAX} groups on a page")));
            }
            for id in page {
                if !is_group_id(id) || !seen.insert(id.clone()) {
                    return Err(limit(format!(
                        "\"{}\" is not a group, or is twice",
                        id.escape_default()
                    )));
                }
            }
        }
        if self.dock.len() > DOCK_MAX {
            return Err(limit(format!("at most {DOCK_MAX} apps in the dock")));
        }
        let mut docked = std::collections::BTreeSet::new();
        if !self.dock.iter().all(|k| is_item_key(k) && docked.insert(k)) {
            return Err(limit("the dock holds item keys, each once"));
        }
        if self.undocked.len() > ENTRIES_MAX || !self.undocked.iter().all(|k| is_item_key(k)) {
            return Err(limit("only items are taken off the dock"));
        }
        if self.groups.len() > GROUPS_MAX {
            return Err(limit(format!("at most {GROUPS_MAX} groups of your own")));
        }
        let mut own = std::collections::BTreeSet::new();
        for group in &mut self.groups {
            if !group.id.starts_with("own:")
                || !is_group_id(&group.id)
                || !own.insert(group.id.clone())
            {
                return Err(limit("a group of your own has an id own:<number>, once"));
            }
            group.name = clean_group_name(&group.name)?;
        }
        if self.names.len() > ENTRIES_MAX
            || self.places.len() > ENTRIES_MAX
            || self.order.len() > ENTRIES_MAX
            || self.hidden.len() > ENTRIES_MAX
        {
            return Err(limit(format!("at most {ENTRIES_MAX} entries in each list")));
        }
        let mut names = BTreeMap::new();
        for (id, name) in std::mem::take(&mut self.names) {
            if !is_group_id(&id) {
                return Err(limit("names are given to groups"));
            }
            names.insert(id, clean_group_name(&name)?);
        }
        self.names = names;
        if !self
            .places
            .iter()
            .all(|(key, group)| is_item_key(key) && is_group_id(group))
        {
            return Err(limit("places put items in groups"));
        }
        for (group, keys) in &self.order {
            if !is_group_id(group)
                || keys.len() > ENTRIES_MAX
                || !keys.iter().all(|k| is_item_key(k))
            {
                return Err(limit("an order lists the items of a group"));
            }
        }
        if !self.hidden.iter().all(|k| is_item_key(k)) {
            return Err(limit("only items are hidden"));
        }
        self.menu = std::mem::take(&mut self.menu).checked()?;
        Ok(self)
    }
}

impl Prefs {
    /// Reads a person's preferences from text.
    ///
    /// # Errors
    ///
    /// The [`PrefsError`] that says what is wrong.
    pub fn parse(text: &str) -> Result<Prefs, PrefsError> {
        if text.len() > TEXT_MAX {
            return Err(PrefsError::Shape("too large".into()));
        }
        let value: Value =
            serde_json::from_str(text).map_err(|e| PrefsError::Shape(e.to_string()))?;
        Prefs::from_value(value)
    }

    /// Reads a person's preferences from JSON. An unknown field is dropped.
    ///
    /// # Errors
    ///
    /// The [`PrefsError`] that says what is wrong.
    pub fn from_value(value: Value) -> Result<Prefs, PrefsError> {
        let wire: Wire =
            serde_json::from_value(value).map_err(|e| PrefsError::Shape(e.to_string()))?;
        let version = wire.version.unwrap_or(VERSION);
        if version > VERSION {
            return Err(PrefsError::Newer);
        }
        if wire.themes.len() > OWN_THEMES_MAX {
            return Err(limit(format!(
                "at most {OWN_THEMES_MAX} themes of your own"
            )));
        }
        let mut themes: Vec<OwnTheme> = Vec::new();
        for own in wire.themes {
            if !own_theme_id(&own.id) || themes.iter().any(|t| t.id == own.id) {
                return Err(limit("a theme of your own has an id t<number>, once"));
            }
            let theme = Theme::from_value(&own.doc).map_err(|error| PrefsError::Theme {
                id: own.id.clone(),
                error,
            })?;
            themes.push(OwnTheme { id: own.id, theme });
        }
        let known =
            |id: &str| theme::BUILT_IN_IDS.contains(&id) || themes.iter().any(|t| t.id == id);
        let theme = match wire.theme {
            Some(theme) if version >= 2 || theme != AUTO_THEME => theme,
            // What version 1 wrote for whoever had chosen nothing.
            _ => SERVER_THEME.to_string(),
        };
        if theme != SERVER_THEME && theme != AUTO_THEME && !known(&theme) {
            return Err(limit(format!(
                "there is no theme \"{}\"",
                theme.escape_default()
            )));
        }
        let (auto_light, auto_dark) = match wire.auto {
            Some(auto) => (auto.light, auto.dark),
            None => ("light".into(), "dark".into()),
        };
        if !known(&auto_light) || !known(&auto_dark) {
            return Err(limit("the automatic theme names two themes"));
        }
        let accent = match wire.accent {
            Some(text) if text.len() == 7 && text.starts_with('#') => {
                Some(Rgb::parse(&text).ok_or_else(|| limit("the accent is a colour #rrggbb"))?)
            }
            Some(_) => return Err(limit("the accent is a colour #rrggbb")),
            None => None,
        };
        let wallpaper = match wire.wallpaper {
            Some(name) => Some(
                WallpaperName::parse(&name).ok_or_else(|| limit("there is no such wallpaper"))?,
            ),
            None => None,
        };
        if wire.transparency.is_some_and(|t| t > 100) {
            return Err(limit("the transparency is from 0 to 100"));
        }
        Ok(Prefs {
            theme,
            auto_light,
            auto_dark,
            accent,
            wallpaper,
            transparency: wire.transparency,
            themes,
            arrangement: wire.arrangement.checked()?,
        })
    }

    /// The document, as it is kept and served.
    #[must_use]
    pub fn to_value(&self) -> Value {
        json!({
            "version": VERSION,
            "theme": self.theme,
            "auto": { "light": self.auto_light, "dark": self.auto_dark },
            "accent": self.accent.map(|c| c.to_string()),
            "wallpaper": self.wallpaper.map(WallpaperName::slug),
            "transparency": self.transparency,
            "themes": self.themes.iter().map(|t| json!({ "id": t.id, "doc": t.theme.to_value() })).collect::<Vec<_>>(),
            "arrangement": self.arrangement,
        })
    }

    /// The theme with the id `id`, built-in or the person's own.
    #[must_use]
    pub fn theme_by_id(&self, id: &str) -> Option<Theme> {
        theme::builtin(id).or_else(|| {
            self.themes
                .iter()
                .find(|t| t.id == id)
                .map(|t| t.theme.clone())
        })
    }

    /// The theme chosen: `server`, the server's default, for who chose none.
    fn wanted<'a>(&'a self, server: &'a str) -> &'a str {
        match self.theme.as_str() {
            SERVER_THEME => server,
            id => id,
        }
    }

    /// Whether the device decides between a theme by day and one by night,
    /// on a server whose default theme is `server`.
    #[must_use]
    pub fn follows_device(&self, server: &str) -> bool {
        self.wanted(server) == AUTO_THEME
    }

    /// The id of the theme in use on a server whose default theme is
    /// `server`: in `auto`, the night one when `night`.
    #[must_use]
    pub fn chosen<'a>(&'a self, server: &'a str, night: bool) -> &'a str {
        match self.wanted(server) {
            AUTO_THEME if night => &self.auto_dark,
            AUTO_THEME => &self.auto_light,
            id => id,
        }
    }

    /// The theme drawn on a server whose default theme is `server`: the one
    /// chosen, with the quick changes over it.
    #[must_use]
    pub fn effective(&self, server: &str, night: bool) -> Theme {
        let mut t = self
            .theme_by_id(self.chosen(server, night))
            .unwrap_or_else(|| {
                theme::default_of(if night {
                    theme::Base::Dark
                } else {
                    theme::Base::Light
                })
            });
        if let Some(accent) = self.accent {
            theme::set_accent(&mut t, accent);
        }
        if let Some(name) = self.wallpaper {
            let veil = t.wallpaper.veil();
            t.wallpaper = theme::Wallpaper::BuiltIn { name, veil };
        }
        if let Some(transparency) = self.transparency {
            t.transparency = transparency;
        }
        t
    }

    /// A free id for a new theme of the person's own.
    #[must_use]
    pub fn next_theme_id(&self) -> Option<String> {
        (1..=999)
            .map(|n| format!("t{n}"))
            .find(|id| self.themes.iter().all(|t| &t.id != id))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_kept_is_the_servers_default() {
        let prefs = Prefs::parse("{}").unwrap();
        assert_eq!(prefs, Prefs::default());
        assert_eq!(prefs.theme, SERVER_THEME);
        for night in [false, true] {
            assert_eq!(prefs.effective("cyberpunk", night).name, "Cyberpunk");
            assert_eq!(prefs.effective("light", night).name, "Light");
        }
        assert!(!prefs.follows_device("cyberpunk") && prefs.follows_device("auto"));
        assert_eq!(prefs.effective("auto", true).name, "Dark");
        assert_eq!(prefs.effective("auto", false).name, "Light");
        assert_eq!(Prefs::parse(&prefs.to_value().to_string()), Ok(prefs));
    }

    #[test]
    fn automatic_is_a_choice_only_since_the_second_version() {
        let first = Prefs::parse(r##"{"version":1,"theme":"auto","accent":"#6a4de0"}"##).unwrap();
        assert_eq!(first.theme, SERVER_THEME);
        assert_eq!(first.effective("cyberpunk", false).name, "Cyberpunk");
        // The rest of the document is kept as it was.
        assert_eq!(first.accent, Some(Rgb(0x6a, 0x4d, 0xe0)));
        assert_eq!(first.to_value()["version"], 2);
        let second = Prefs::parse(r#"{"version":2,"theme":"auto"}"#).unwrap();
        assert!(second.follows_device("cyberpunk"));
        assert_eq!(second.effective("cyberpunk", false).name, "Light");
        assert_eq!(second.effective("cyberpunk", true).name, "Dark");
        // What a person of version 1 did choose stays theirs.
        let chosen = Prefs::parse(r#"{"version":1,"theme":"light"}"#).unwrap();
        assert_eq!(chosen.effective("cyberpunk", true).name, "Light");
    }

    #[test]
    fn own_themes_are_read_as_themes() {
        let good = r#"{"themes":[{"id":"t1","doc":{"format":"paapeos.theme","version":1,"name":"Mine","base":"dark"}}],"theme":"t1"}"#;
        let prefs = Prefs::parse(good).unwrap();
        assert_eq!(prefs.effective("cyberpunk", false).name, "Mine");
        assert_eq!(prefs.next_theme_id().as_deref(), Some("t2"));
        let bad = good.replace("\"dark\"", "\"dim\"");
        assert!(matches!(Prefs::parse(&bad), Err(PrefsError::Theme { .. })));
        let taken = good.replace("\"t1\"", "\"cyberpunk\"");
        assert!(matches!(Prefs::parse(&taken), Err(PrefsError::Limit(_))));
        assert!(Prefs::parse(r#"{"theme":"nowhere"}"#).is_err());
    }

    #[test]
    fn quick_changes_go_over_the_chosen_theme() {
        let prefs = Prefs::parse(
            r##"{"theme":"light","accent":"#6a4de0","wallpaper":"city","transparency":0}"##,
        )
        .unwrap();
        let t = prefs.effective("cyberpunk", false);
        assert_eq!(t.colors.get(theme::Role::Accent), Rgb(0x6a, 0x4d, 0xe0));
        assert_eq!(t.transparency, 0);
        assert!(matches!(
            t.wallpaper,
            theme::Wallpaper::BuiltIn {
                name: WallpaperName::City,
                ..
            }
        ));
        assert!(Prefs::parse(r#"{"accent":"purple"}"#).is_err());
        assert!(Prefs::parse(r#"{"transparency":101}"#).is_err());
    }

    #[test]
    fn what_an_older_document_does_not_say_of_the_dock_is_nothing() {
        let older = r#"{"version":2,"arrangement":{"dock":["m:media"]}}"#;
        let prefs = Prefs::parse(older).unwrap();
        assert_eq!(prefs.arrangement.dock, ["m:media"]);
        assert!(prefs.arrangement.undocked.is_empty());
        let newer = older.replace("}}", r#","undocked":["s:files"]}}"#);
        let prefs = Prefs::parse(&newer).unwrap();
        assert_eq!(prefs.to_value()["arrangement"]["undocked"][0], "s:files");
    }

    #[test]
    fn the_arrangement_keeps_its_limits() {
        let docked = |many: usize| {
            let keys: Vec<String> = (0..many).map(|n| format!("\"a:{n}\"")).collect();
            Prefs::parse(&format!(
                r#"{{"arrangement":{{"dock":[{}]}}}}"#,
                keys.join(",")
            ))
        };
        assert!(docked(DOCK_MAX).is_ok() && docked(DOCK_MAX + 1).is_err());
        let ok = r#"{"arrangement":{"pages":[["media","own:1"]],"dock":["m:media","svc:plex"],
            "groups":[{"id":"own:1","name":"  Mine\u202e "}],"names":{"media":"Films"},
            "places":{"svc:plex":"own:1"},"order":{"own:1":["svc:plex"]},"hidden":["web:x"]}}"#;
        let prefs = Prefs::parse(ok).unwrap();
        assert_eq!(prefs.arrangement.groups[0].name, "Mine");
        for wrong in [
            r#"{"arrangement":{"dock":["a:1","a:1"]}}"#,
            r#"{"arrangement":{"undocked":["../etc"]}}"#,
            r#"{"arrangement":{"pages":[["a1","a2","a3","a4","a5","a6","a7"]]}}"#,
            r#"{"arrangement":{"pages":[["media"],["media"]]}}"#,
            r#"{"arrangement":{"groups":[{"id":"media","name":"x"}]}}"#,
            r#"{"arrangement":{"groups":[{"id":"own:1","name":""}]}}"#,
            r#"{"arrangement":{"places":{"<b>":"media"}}}"#,
            r#"{"arrangement":{"dock":["../etc"]}}"#,
            r#"{"version":3}"#,
        ] {
            assert!(Prefs::parse(wrong).is_err(), "{wrong}");
        }
    }

    /// A document from before the menu could be arranged is read as it was
    /// and kept as it was; one that arranges it keeps what it says, within
    /// its limits.
    #[test]
    fn the_menu_is_arranged_within_its_limits() {
        let older = r#"{"version":2,"arrangement":{"dock":["m:media"],"hidden":["m:code"]}}"#;
        let prefs = Prefs::parse(older).unwrap();
        assert!(prefs.arrangement.menu.is_empty());
        assert!(prefs.to_value()["arrangement"].get("menu").is_none());
        assert_eq!(prefs.arrangement.hidden, ["m:code"]);
        let ok = r#"{"arrangement":{"dock":["m:media"],"menu":{"groups":["work","media","of-a-newer-server"],
            "places":{"m:vault":"personal"},"order":{"work":["m:code","s:projects"]},"off":["m:ml","svc:gone"]}}}"#;
        let prefs = Prefs::parse(ok).unwrap();
        let menu = &prefs.arrangement.menu;
        assert_eq!(menu.groups, ["work", "media", "of-a-newer-server"]);
        assert_eq!(menu.places["m:vault"], "personal");
        assert_eq!(menu.order["work"], ["m:code", "s:projects"]);
        assert!(menu.is_off("m:ml") && !menu.is_off("m:code"));
        // It is read again as it was kept.
        let again = Prefs::from_value(prefs.to_value()).unwrap();
        assert_eq!(again.arrangement, prefs.arrangement);
        assert_eq!(prefs.arrangement.dock, ["m:media"]);
        for wrong in [
            r#"{"arrangement":{"menu":{"groups":["work","work"]}}}"#,
            r#"{"arrangement":{"menu":{"groups":["Work"]}}}"#,
            r#"{"arrangement":{"menu":{"places":{"m:code":"../etc"}}}}"#,
            r#"{"arrangement":{"menu":{"places":{"<b>":"work"}}}}"#,
            r#"{"arrangement":{"menu":{"order":{"work":["<b>"]}}}}"#,
            r#"{"arrangement":{"menu":{"off":["../etc"]}}}"#,
            r#"{"arrangement":{"menu":{"off":["sys:settings"]}}}"#,
        ] {
            assert!(Prefs::parse(wrong).is_err(), "{wrong}");
        }
    }

    #[test]
    fn keys_and_ids_are_narrow() {
        assert!(
            is_item_key("svc:plex") && is_item_key("web:my-app.2") && is_item_key("sys:settings")
        );
        assert!(
            !is_item_key("plex")
                && !is_item_key("x:")
                && !is_item_key("A:b")
                && !is_item_key("a:b c")
        );
        assert!(is_group_id("finance") && is_group_id("own:12"));
        assert!(!is_group_id("own:0") && !is_group_id("own:1000") && !is_group_id("Own"));
    }
}
