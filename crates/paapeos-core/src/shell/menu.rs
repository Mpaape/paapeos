//! The menu (ADR 92): the places of the system in few groups by what a person
//! comes to do, in the order that person gave them, with what they turned off.
//!
//! The rule is here, and nowhere else, so that every front end shows the same
//! menu: the visual shell (which the applications for a computer and a phone
//! open), the terminal interface, the command line and a television. A front
//! end says which places it has and where each stands by its nature
//! ([`Entry`]); [`arrange`] answers the groups. The server does it once for the
//! caller and serves the answer ([`MenuView`], `GET /api/v1/shell/menu`).
//!
//! ```
//! use paapeos_core::shell::launcher::Area;
//! use paapeos_core::shell::menu::{arrange, Entry};
//! use paapeos_core::shell::prefs::Prefs;
//!
//! let entry = |key: &str, area| Entry { key: key.to_string(), area, what: () };
//! let places = vec![
//!     entry("m:media", Area::Media),
//!     entry("m:code", Area::Work),
//!     entry("m:ml", Area::Work),
//! ];
//! let prefs = Prefs::parse(r#"{"arrangement":{"menu":{"groups":["work"],"off":["m:ml"]}}}"#)?;
//! let menu = arrange(places, &prefs.arrangement.menu);
//! assert_eq!(menu[0].area, Area::Work);
//! assert!(menu[0].slots[0].on && !menu[0].slots[1].on);
//! assert_eq!(menu[1].area, Area::Media);
//! # Ok::<(), paapeos_core::shell::prefs::PrefsError>(())
//! ```

use super::launcher::Area;
use super::prefs::{Menu as Kept, ALWAYS_ON};
use serde::{Deserialize, Serialize};

/// One place a front end has, before the menu is arranged.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry<T> {
    /// Its key in an arrangement (`m:media`, `s:files`...).
    pub key: String,
    /// The group it stands in by its nature.
    pub area: Area,
    /// What the front end keeps of it.
    pub what: T,
}

/// One place of the menu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Slot<T> {
    /// Its key.
    pub key: String,
    /// Whether it is on. One turned off is shown only where the menu is
    /// arranged.
    pub on: bool,
    /// What the front end keeps of it.
    pub what: T,
}

/// One group of the menu, with its places in order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Part<T> {
    /// Which group.
    pub area: Area,
    /// Its places, those turned off among them.
    pub slots: Vec<Slot<T>>,
}

/// The menu as `kept` arranges it. `entries` come in the order of the system.
/// The groups the person named come first, in their order, then the others
/// in the order of [`Area::ALL`]; a place is in the group they moved it to,
/// else in its own; in a group, the places they named come first, in their
/// order, then the others as they came. A group with no place is left out.
/// What `kept` names and is not there (a group of a newer server, a place
/// that is gone) changes nothing.
#[must_use]
pub fn arrange<T>(entries: Vec<Entry<T>>, kept: &Kept) -> Vec<Part<T>> {
    let mut areas: Vec<Area> = Vec::new();
    let named = kept
        .groups
        .iter()
        .filter_map(|slug| slug.parse::<Area>().ok());
    for area in named.chain(Area::ALL) {
        if !areas.contains(&area) {
            areas.push(area);
        }
    }
    let mut parts: Vec<Part<T>> = areas
        .into_iter()
        .map(|area| Part {
            area,
            slots: Vec::new(),
        })
        .collect();
    for entry in entries {
        let moved = kept.places.get(&entry.key);
        let moved = moved.and_then(|slug| slug.parse::<Area>().ok());
        let area = moved.unwrap_or(entry.area);
        let on = entry.key == ALWAYS_ON || !kept.is_off(&entry.key);
        if let Some(part) = parts.iter_mut().find(|part| part.area == area) {
            part.slots.push(Slot {
                key: entry.key,
                on,
                what: entry.what,
            });
        }
    }
    for part in &mut parts {
        if let Some(order) = kept.order.get(part.area.slug()) {
            // The sort is stable: what was not named keeps its turn, after
            // what was.
            part.slots.sort_by_key(|slot| {
                let at = order.iter().position(|key| *key == slot.key);
                at.unwrap_or(usize::MAX)
            });
        }
    }
    parts.retain(|part| !part.slots.is_empty());
    parts
}

/// The menu of one person, as the API serves it: what every front end draws.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MenuView {
    /// The groups, in the person's order. One with no place is not there.
    #[serde(default)]
    pub groups: Vec<MenuGroup>,
}

/// One group of a person's menu.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MenuGroup {
    /// Its slug ([`Area::slug`]).
    pub id: String,
    /// Its name, in the reader's language.
    pub name: String,
    /// Its places, in the person's order, those turned off among them.
    #[serde(default)]
    pub places: Vec<MenuPlace>,
}

/// One place of a person's menu.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MenuPlace {
    /// Its key in an arrangement.
    pub key: String,
    /// Its name, in the reader's language.
    pub name: String,
    /// Whether it is on. A front end shows one that is off only where the
    /// menu is arranged.
    pub on: bool,
    /// What it does for a person (`watch`, `obtain`), when it is a program
    /// that stands beside what it serves.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub does: Option<String>,
    /// The modules and the sections it stands for, by slug: one for most,
    /// each of its parts for the network, none for a program. A front end
    /// that has a screen for one of them shows it in this place.
    #[serde(default)]
    pub stands_for: Vec<String>,
}

impl MenuView {
    /// The places that are on, each with the name of its group, in order.
    pub fn shown(&self) -> impl Iterator<Item = (&MenuGroup, &MenuPlace)> {
        let all = self.groups.iter();
        all.flat_map(|group| group.places.iter().map(move |place| (group, place)))
            .filter(|(_, place)| place.on)
    }

    /// The slugs that are turned off: what stands for them is shown nowhere.
    /// One that a place that is on stands for too is not among them.
    #[must_use]
    pub fn off(&self) -> Vec<&str> {
        let places = || self.groups.iter().flat_map(|group| group.places.iter());
        let on: Vec<&str> = places()
            .filter(|place| place.on)
            .flat_map(|place| place.stands_for.iter().map(String::as_str))
            .collect();
        places()
            .filter(|place| !place.on)
            .flat_map(|place| place.stands_for.iter().map(String::as_str))
            .filter(|slug| !on.contains(slug))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shell::prefs::Prefs;

    fn entries() -> Vec<Entry<()>> {
        let entry = |key: &str, area| Entry {
            key: key.to_string(),
            area,
            what: (),
        };
        vec![
            entry("m:media", Area::Media),
            entry("s:files", Area::Files),
            entry("s:goals", Area::Personal),
            entry("m:code", Area::Work),
            entry("m:ml", Area::Work),
            entry("m:pool", Area::Work),
            entry("sys:network", Area::Network),
            entry("sys:settings", Area::System),
        ]
    }

    /// The menu in words: each group with the keys of its places, and `-`
    /// before one that is off.
    fn said(menu: &[Part<()>]) -> Vec<String> {
        let line = |part: &Part<()>| {
            let slots = part.slots.iter();
            let keys: Vec<String> = slots
                .map(|slot| format!("{}{}", if slot.on { "" } else { "-" }, slot.key))
                .collect();
            format!("{}: {}", part.area, keys.join(" "))
        };
        menu.iter().map(line).collect()
    }

    fn kept(menu: &str) -> Kept {
        let text = format!(r#"{{"arrangement":{{"menu":{menu}}}}}"#);
        Prefs::parse(&text).unwrap().arrangement.menu
    }

    #[test]
    fn who_arranged_nothing_has_the_order_of_the_system() {
        let menu = arrange(entries(), &Kept::default());
        assert_eq!(
            said(&menu),
            [
                "media: m:media",
                "files: s:files",
                "personal: s:goals",
                "work: m:code m:ml m:pool",
                "network: sys:network",
                "system: sys:settings",
            ]
        );
        // The same entries give the same menu, whenever it is asked.
        assert_eq!(arrange(entries(), &Kept::default()), menu);
    }

    #[test]
    fn a_person_orders_moves_and_turns_off() {
        let kept = kept(
            r#"{"groups":["system","work","of-a-newer-server"],"places":{"s:files":"work","m:media":"nowhere"},
               "order":{"work":["m:pool","m:gone","s:files"]},"off":["m:ml","svc:gone"]}"#,
        );
        assert_eq!(
            said(&arrange(entries(), &kept)),
            [
                "system: sys:settings",
                "work: m:pool s:files m:code -m:ml",
                "media: m:media",
                "personal: s:goals",
                "network: sys:network",
            ]
        );
    }

    #[test]
    fn nothing_turns_the_settings_off() {
        // A document is refused when it says so; a value built by hand is
        // not believed either.
        let kept = Kept {
            off: vec![ALWAYS_ON.to_string(), "sys:network".to_string()],
            ..Kept::default()
        };
        let menu = arrange(entries(), &kept);
        let last = said(&menu);
        assert_eq!(last[last.len() - 1], "system: sys:settings");
        assert_eq!(last[last.len() - 2], "network: -sys:network");
    }

    #[test]
    fn what_is_served_says_what_is_on_and_what_is_off() {
        let place = |key: &str, on: bool, stands_for: &[&str]| MenuPlace {
            key: key.to_string(),
            name: key.to_string(),
            on,
            does: None,
            stands_for: stands_for.iter().map(|slug| (*slug).to_string()).collect(),
        };
        let view = MenuView {
            groups: vec![MenuGroup {
                id: "network".into(),
                name: "Network".into(),
                places: vec![
                    place("sys:network", false, &["infra", "monitoring"]),
                    place("m:vault", true, &["vault"]),
                    place("svc:one", true, &[]),
                ],
            }],
        };
        let shown: Vec<&str> = view.shown().map(|(_, place)| place.key.as_str()).collect();
        assert_eq!(shown, ["m:vault", "svc:one"]);
        assert_eq!(view.off(), ["infra", "monitoring"]);
        // An older or a newer answer is read: what is missing is empty, and
        // what is not known is left.
        let read: MenuView = serde_json::from_str(
            r#"{"groups":[{"id":"media","name":"Media","places":[{"key":"m:media","name":"Media","on":true,"new":1}]}],"new":2}"#,
        )
        .unwrap();
        assert_eq!(read.groups[0].places[0].stands_for, Vec::<String>::new());
        let text = serde_json::to_string(&view).unwrap();
        assert_eq!(serde_json::from_str::<MenuView>(&text).unwrap(), view);
    }
}
