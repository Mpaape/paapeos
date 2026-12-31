//! The menu (ADR 92): the places by what a person comes to do, each once, in
//! the order the person gave them, and what they turned off.
//!
//! A place has a group by what it is ([`paapeos_core::shell::launcher::Area`]).
//! The program that plays the libraries and the ones that obtain what is
//! missing stand beside the media, by what they do, and not in the folder of
//! the tools. A person moves a place to another group, puts the groups and the
//! places in an order, and turns a module off: it is then out of the menu, of
//! the search and of the home, with what is a part of it.

use super::{is_service, Item, Open, Sources, Stand, TOOLS};
use paapeos_core::model::Module;
use paapeos_core::shell::launcher::{
    area_of_capability, area_of_section, rank, Area, Does, NetworkTab, Shelf,
};
use paapeos_core::shell::menu::{Entry, MenuGroup, MenuPlace, MenuView};
use paapeos_core::shell::prefs::{Menu as Kept, ALWAYS_ON};
use std::collections::{BTreeMap, BTreeSet};

/// One place of the menu.
#[derive(Debug, Clone)]
pub(crate) struct Slot {
    /// The place, as it was when the menu was built.
    pub item: Item,
    /// What it does for a person, when it is a program beside the media.
    pub does: Option<Does>,
    /// Whether it is on. One turned off is shown only where the menu is
    /// arranged.
    pub on: bool,
}

/// One group of the menu, with its places in order.
#[derive(Debug, Clone)]
pub(crate) struct Part {
    /// Which group.
    pub area: Area,
    /// Its places, those turned off among them.
    pub slots: Vec<Slot>,
}

impl Part {
    /// The places that are on.
    pub(crate) fn shown(&self) -> impl Iterator<Item = &Slot> {
        self.slots.iter().filter(|slot| slot.on)
    }
}

/// The programs of the registry a person goes to, by key, with what each
/// does: they are told apart from the tools by what they are for, and only
/// one that a browser opens is gone to.
pub(super) fn gone_to(items: &[Item], src: &Sources<'_>) -> BTreeMap<String, Does> {
    let mut all = BTreeMap::new();
    for status in src.services {
        let Some(does) = Does::of(&status.service.capabilities) else {
            continue;
        };
        let own = items.iter().find(|item| {
            is_service(item, &status.service.id)
                && item.stand == Stand::On(Shelf::Tools)
                && matches!(item.open, Open::Url(_))
        });
        if let Some(item) = own {
            all.insert(item.key.clone(), does);
        }
    }
    all
}

/// The group a place stands in when its person did not say: its section's,
/// else that of what its program does, else by its shelf.
fn area_of(item: &Item, src: &Sources<'_>) -> Area {
    if item.key == TOOLS || item.key == ALWAYS_ON {
        return Area::System;
    }
    let section = item.section.as_deref();
    if let Some(section) = section.and_then(|id| src.sections.get(id)) {
        return area_of_section(section);
    }
    let service = src
        .services
        .iter()
        .find(|status| is_service(item, &status.service.id));
    let does = service.and_then(|status| status.service.capabilities.first().copied());
    match (does, &item.stand) {
        (Some(capability), _) => area_of_capability(capability),
        (None, Stand::On(Shelf::System)) => Area::System,
        (None, _) => Area::Personal,
    }
}

/// What stands in the menu, as indices into `items`, in the order of the
/// system: the places of every day as `every_day` has them, the parts of the
/// system, the programs a person goes to, the folder of the tools when it
/// holds something, and the settings last.
fn candidates(items: &[Item], every_day: &[usize], gone_to: &BTreeMap<String, Does>) -> Vec<usize> {
    let module = |item: &Item| match item.open {
        Open::Module(module) => Some(module),
        Open::Network(_) => Some(Module::Network),
        _ => None,
    };
    let system = |i: &usize| {
        let item = &items[*i];
        item.stand == Stand::On(Shelf::System) && item.key != ALWAYS_ON
    };
    let mut parts: Vec<usize> = (0..items.len()).filter(system).collect();
    parts.sort_by_key(|i| rank(module(&items[*i])));
    let mut programs: Vec<usize> = (0..items.len())
        .filter(|i| gone_to.contains_key(&items[*i].key))
        .collect();
    programs.sort_by_key(|i| {
        let item = &items[*i];
        (gone_to.get(&item.key).copied(), item.name.to_lowercase())
    });
    let in_folder = |item: &Item| item.is_tool() && !gone_to.contains_key(&item.key);
    let folder = items.iter().position(|item| item.key == TOOLS);
    let folder = folder.filter(|_| items.iter().any(in_folder));
    let settings = items.iter().position(|item| item.key == ALWAYS_ON);
    let mut all: Vec<usize> = every_day.to_vec();
    all.extend(parts);
    all.extend(programs);
    all.extend(folder);
    all.extend(settings);
    all
}

/// The menu as `kept` arranges it, and for each of `items` whether it is out
/// of everything: turned off, or a part of what was.
pub(super) fn arrange(
    items: &[Item],
    every_day: &[usize],
    src: &Sources<'_>,
    kept: &Kept,
    gone_to: &BTreeMap<String, Does>,
) -> (Vec<Part>, Vec<bool>) {
    let all = candidates(items, every_day, gone_to);
    let off = |item: &Item| item.key != ALWAYS_ON && kept.is_off(&item.key);
    // The rule is the core's, the same for every front end.
    let entries = all.iter().map(|i| {
        let item = &items[*i];
        let does = gone_to.get(&item.key).copied();
        let area = match does {
            Some(_) => Area::Media,
            None => area_of(item, src),
        };
        Entry {
            key: item.key.clone(),
            area,
            what: (item.clone(), does),
        }
    });
    let arranged = paapeos_core::shell::menu::arrange(entries.collect(), kept);
    let parts: Vec<Part> = arranged
        .into_iter()
        .map(|part| {
            let slots = part.slots.into_iter().map(|slot| {
                let (item, does) = slot.what;
                Slot {
                    item,
                    does,
                    on: slot.on,
                }
            });
            Part {
                area: part.area,
                slots: slots.collect(),
            }
        })
        .collect();
    // What is turned off takes its parts with it: what stands within it by
    // its name, what is the same thing under another key, and, for the
    // folder, the tools.
    let gone = all
        .iter()
        .map(|i| &items[*i])
        .filter(|i| off(i))
        .collect::<Vec<&Item>>();
    let names: BTreeSet<&str> = gone.iter().map(|item| item.name.as_str()).collect();
    let sections: BTreeSet<&str> = gone
        .iter()
        .filter(|item| !item.key.starts_with("svc:") && !item.key.starts_with("web:"))
        .filter_map(|item| item.section.as_deref())
        .collect();
    let folder_off = gone.iter().any(|item| item.key == TOOLS);
    let out = items
        .iter()
        .map(|item| {
            let part = match &item.stand {
                Stand::Within(place) => names.contains(place.as_str()),
                Stand::Same => item
                    .section
                    .as_deref()
                    .is_some_and(|id| sections.contains(id)),
                Stand::On(_) => false,
            };
            let tool = folder_off && item.is_tool() && !gone_to.contains_key(&item.key);
            off(item) || part || tool
        })
        .collect();
    (parts, out)
}

/// Where each place comes in the menu, by key: the dock and the home of a
/// phone follow it, so one order is the order everywhere.
pub(super) fn ranks(parts: &[Part]) -> BTreeMap<String, usize> {
    let slots = parts.iter().flat_map(|part| part.slots.iter());
    slots
        .enumerate()
        .map(|(at, slot)| (slot.item.key.clone(), at))
        .collect()
}

/// The modules and the sections `item` stands for, by slug: each part of the
/// network for the network, and none for a program.
fn stands_for(item: &Item) -> Vec<String> {
    let one = |slug: &str| vec![slug.to_string()];
    if item.key == "m:code" {
        return vec![Module::Code.slug().to_string(), "projects".to_string()];
    }
    if item.key == super::NETWORK {
        let parts = NetworkTab::ALL.into_iter().filter_map(NetworkTab::module);
        return parts.map(|module| module.slug().to_string()).collect();
    }
    if item.key == TOOLS {
        return one(Module::Services.slug());
    }
    if item.key == ALWAYS_ON {
        return one("settings");
    }
    if item.key.starts_with("svc:") || item.key.starts_with("web:") {
        return Vec::new();
    }
    match (&item.open, item.section.as_deref()) {
        (Open::Module(module), _) => one(module.slug()),
        (_, Some(section)) => one(section),
        (_, None) => Vec::new(),
    }
}

/// The menu as the API serves it, with each group named by `name`.
pub(crate) fn view(parts: &[Part], name: impl Fn(Area) -> String) -> MenuView {
    let place = |slot: &Slot| MenuPlace {
        key: slot.item.key.clone(),
        name: slot.item.name.clone(),
        on: slot.on,
        does: slot.does.map(|does| does.slug().to_string()),
        stands_for: stands_for(&slot.item),
    };
    let group = |part: &Part| MenuGroup {
        id: part.area.slug().to_string(),
        name: name(part.area),
        places: part.slots.iter().map(place).collect(),
    };
    MenuView {
        groups: parts.iter().map(group).collect(),
    }
}
