//! What stands before a row's title (ADR 87): the names of the icons it may
//! carry, one list read by the front end that draws them, the checker of an
//! app and the documents; and the name of each mark.
//!
//! An icon's name is data. It chooses a drawing of the front end's own, and a
//! name outside the list is its neutral shape.

use super::ui::Mark;

/// Every name, sorted. Apps rely on them: one is added, never removed.
pub const ROW_ICONS: [&str; 111] = [
    "agents",
    "app",
    "apps",
    "art",
    "board",
    "book",
    "books",
    "calendar",
    "camera",
    "chat",
    "clock",
    "code",
    "create",
    "creative",
    "display",
    "documents",
    "drive",
    "education",
    "family",
    "feed",
    "file",
    "files",
    "finance",
    "finances",
    "fitness",
    "folder",
    "gallery",
    "game",
    "gamepad",
    "games",
    "gaming",
    "graduation",
    "group",
    "health",
    "heart",
    "history",
    "home",
    "house",
    "household",
    "infra",
    "interface",
    "kanban",
    "language",
    "launcher",
    "learning",
    "library",
    "lock",
    "log",
    "machines",
    "mail",
    "meal",
    "media",
    "message",
    "messages",
    "milestone",
    "milestones",
    "ml",
    "models",
    "money",
    "monitoring",
    "network",
    "networking",
    "news",
    "newspaper",
    "overview",
    "paint",
    "palette",
    "passwords",
    "patch",
    "people",
    "person",
    "photo",
    "photos",
    "picture",
    "pictures",
    "pool",
    "project",
    "projects",
    "pulse",
    "reading",
    "requests",
    "roadmap",
    "rss",
    "ruler",
    "scale",
    "school",
    "screen",
    "search",
    "security",
    "server",
    "services",
    "settings",
    "sleep",
    "smart-home",
    "smart_home",
    "smarthome",
    "storage",
    "studio",
    "study",
    "target",
    "time",
    "tool",
    "training",
    "update",
    "updates",
    "upgrade",
    "upgrades",
    "users",
    "vault",
    "wallet",
    "window",
];

/// The most bytes of the value at the end of a row.
pub const ROW_VALUE_MAX: usize = 48;
/// The longest name an icon has, in bytes.
pub const ICON_NAME_MAX: usize = 32;

/// `name` when it has the form of an icon's name: 1 to [`ICON_NAME_MAX`]
/// lower-case letters, digits, `-` and `_`, beginning with a letter. It need
/// not be one of [`ROW_ICONS`]: a newer front end may draw more.
///
/// # Examples
///
/// ```
/// use paapeos_core::presentation::icons::icon_name;
///
/// assert_eq!(icon_name("sleep"), Some("sleep"));
/// assert_eq!(icon_name("a bed"), None);
/// assert_eq!(icon_name("\"><img src=x>"), None);
/// ```
#[must_use]
pub fn icon_name(name: &str) -> Option<&str> {
    let slug = name.len() <= ICON_NAME_MAX
        && name.starts_with(|c: char| c.is_ascii_lowercase())
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_');
    slug.then_some(name)
}

/// The key of the name of a mark, which a front end says before the row's
/// title; `None` for one this build does not know, which is drawn as nothing.
#[must_use]
pub fn mark_key(mark: Mark) -> Option<&'static str> {
    Some(match mark {
        Mark::Todo => "mark.todo",
        Mark::Done => "mark.done",
        Mark::Active => "mark.active",
        Mark::Waiting => "mark.waiting",
        Mark::Unknown => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_names_are_sorted_once_each_and_well_formed() {
        assert!(ROW_ICONS.windows(2).all(|pair| pair[0] < pair[1]));
        for name in ROW_ICONS {
            assert_eq!(icon_name(name), Some(name));
        }
        assert_eq!(icon_name(&"a".repeat(33)), None);
        assert_eq!(icon_name(""), None);
    }

    #[test]
    fn a_mark_and_a_day_have_a_name_in_every_language() {
        use super::super::days::{state_key, SHORT_DAYS};
        use super::super::i18n::{I18n, Lang};
        use super::super::ui::DayState::{Done, Rest, Unsaid};
        let texts = I18n::load().unwrap();
        let marks = [Mark::Todo, Mark::Done, Mark::Active, Mark::Waiting].map(mark_key);
        let mut keys: Vec<String> = marks.into_iter().flatten().map(Into::into).collect();
        keys.extend([Done, Rest, Unsaid].map(state_key).map(Into::into));
        keys.extend(SHORT_DAYS.map(Into::into));
        keys.extend((1..=12).map(|month| format!("date.month.short.{month}")));
        assert_eq!(keys.len(), 26);
        for lang in Lang::ALL {
            for key in &keys {
                assert!(texts.has(lang, key), "{key} in {lang:?}");
            }
        }
        assert_eq!(mark_key(Mark::Unknown), None);
    }
}
