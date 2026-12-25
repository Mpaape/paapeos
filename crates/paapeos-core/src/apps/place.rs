//! The screens of an app's own that paapeOS opens as places (ADR 87): the
//! ones its manifest places as `screen`. The core reads an app's answer with
//! this, the kit builds with it, and `paapeos app check` tells an author what
//! the core would drop with the same answer.

use super::{LocalId, Manifest, Placement, Widget};
use crate::presentation::ui::Target;
use std::fmt;

/// The most places in the bar of an app.
pub const PLACES_MAX: usize = 4;
/// The most characters of a place's name in the bar.
pub const PLACE_TITLE_MAX: usize = 16;
/// The most bytes of the id of one thing of a list.
pub const ITEM_MAX: usize = 64;

/// `text` as the id of one thing of a list of an app, when it is one: from 1
/// to [`ITEM_MAX`] letters, digits, `_`, `.` and `-`.
///
/// # Examples
///
/// ```
/// use paapeos_core::apps::item;
///
/// assert_eq!(item("2027-04.a_b"), Some("2027-04.a_b"));
/// assert_eq!(item("a/b"), None);
/// assert_eq!(item(""), None);
/// ```
#[must_use]
pub fn item(text: &str) -> Option<&str> {
    let known = |byte: u8| byte.is_ascii_alphanumeric() || b"_.-".contains(&byte);
    ((1..=ITEM_MAX).contains(&text.len()) && text.bytes().all(known)).then_some(text)
}

/// Why a target on an app's screen is not one of the app's own screens.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NotOwnPlace {
    /// It is a place of the core.
    NotAScreen,
    /// It is of another app.
    OtherApp(String),
    /// The manifest declares no widget with this id.
    Undeclared(String),
    /// The widget with this id is placed elsewhere than as a screen.
    NotPlacedAsScreen(LocalId),
}

impl fmt::Display for NotOwnPlace {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            NotOwnPlace::NotAScreen => {
                f.write_str("it is a place of paapeOS: an app may only name its own screens")
            }
            NotOwnPlace::OtherApp(app) => {
                write!(
                    f,
                    "it is of the app \"{app}\": an app may only name its own screens"
                )
            }
            NotOwnPlace::Undeclared(screen) => {
                write!(f, "\"{screen}\" is not a widget this manifest declares")
            }
            NotOwnPlace::NotPlacedAsScreen(screen) => {
                write!(
                    f,
                    "the widget \"{screen}\" does not have placement = \"screen\""
                )
            }
        }
    }
}

impl Widget {
    /// Its title in the language `lang`, as the bar of its app writes it: at
    /// most [`PLACE_TITLE_MAX`] characters, the last one `…` when it was cut.
    #[must_use]
    pub fn short_title(&self, lang: &str) -> String {
        let title = self.titles.pick(&self.title, lang);
        if title.chars().count() <= PLACE_TITLE_MAX {
            return title.to_string();
        }
        let kept: String = title.chars().take(PLACE_TITLE_MAX - 1).collect();
        format!("{}…", kept.trim_end())
    }
}

impl Manifest {
    /// The widget with this id, when it is a screen of the app's own.
    #[must_use]
    pub fn place(&self, id: &str) -> Option<&Widget> {
        self.widget(id)
            .filter(|widget| widget.placement == Placement::Screen)
    }

    /// Where `widget`, a screen of this app, opens. An `item` that is not
    /// well formed ([`item`]) is none.
    #[must_use]
    pub fn target_of(&self, widget: &Widget, about: Option<&str>) -> Target {
        Target::AppScreen {
            app: self.app.id.to_string(),
            screen: widget.id.to_string(),
            item: about.and_then(item).map(str::to_string),
        }
    }

    /// The screen of this app that `target` names, and the target as the core
    /// writes it.
    ///
    /// # Errors
    ///
    /// [`NotOwnPlace`]: the core drops such a target.
    pub fn own_place(&self, target: &Target) -> Result<(&Widget, Target), NotOwnPlace> {
        let Target::AppScreen { app, screen, item } = target else {
            return Err(NotOwnPlace::NotAScreen);
        };
        if app != self.app.id.as_str() {
            return Err(NotOwnPlace::OtherApp(app.clone()));
        }
        let widget = self
            .widget(screen)
            .ok_or_else(|| NotOwnPlace::Undeclared(screen.clone()))?;
        if widget.placement != Placement::Screen {
            return Err(NotOwnPlace::NotPlacedAsScreen(widget.id.clone()));
        }
        Ok((widget, self.target_of(widget, item.as_deref())))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn manifest() -> Manifest {
        Manifest::from_toml(include_str!("manifest/fixtures/http.toml")).unwrap()
    }

    fn target(app: &str, screen: &str, item: Option<&str>) -> Target {
        Target::AppScreen {
            app: app.into(),
            screen: screen.into(),
            item: item.map(str::to_string),
        }
    }

    #[test]
    fn an_app_names_its_own_screens_and_nothing_else() {
        let manifest = manifest();
        let own = |target: &Target| manifest.own_place(target).map(|(_, target)| target);
        let bills = target("personal-finance", "bills", Some("power-7"));
        assert_eq!(own(&bills), Ok(bills));
        assert_eq!(own(&Target::TaskForm), Err(NotOwnPlace::NotAScreen));
        assert_eq!(
            own(&target("goals", "bills", None)),
            Err(NotOwnPlace::OtherApp("goals".into()))
        );
        assert_eq!(
            own(&target("personal-finance", "secrets", None)),
            Err(NotOwnPlace::Undeclared("secrets".into()))
        );
        assert!(matches!(
            own(&target("personal-finance", "budget", None)),
            Err(NotOwnPlace::NotPlacedAsScreen(_))
        ));
        // A thing that is not well formed is none, and the screen stays.
        for bad in ["", "a/b", "a b", "é", &"x".repeat(65)] {
            assert_eq!(
                own(&target("personal-finance", "bills", Some(bad))),
                Ok(target("personal-finance", "bills", None)),
                "{bad}"
            );
        }
    }

    #[test]
    fn a_name_in_the_bar_is_cut_at_sixteen_characters() {
        let mut widget = manifest().widget("bills").unwrap().clone();
        assert_eq!(widget.short_title("pt-BR"), "Contas");
        widget.titles.pt = Some("Histórico completo".into());
        let cut = widget.short_title("pt");
        assert_eq!(cut, "Histórico compl…");
        assert_eq!(cut.chars().count(), PLACE_TITLE_MAX);
    }
}
