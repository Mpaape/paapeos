//! The network as one place of the home (ADR 92): its icon, its group, and its
//! tabs, which are the modules it joins.

use super::{worst, Group, Item, Open, Sources, Stand};
use crate::shell::icons;
use paapeos_core::model::{Health, Module};
use paapeos_core::sections::{SectionCatalog, SectionDeclaration};
use paapeos_core::shell::launcher::{NetworkTab, Shelf};

/// The key of the network.
pub(crate) const NETWORK: &str = "sys:network";

/// The id of the group that stands for `section`: the network's for each of
/// its parts.
pub(super) fn folded(sections: &SectionCatalog, section: &str) -> String {
    if section == "projects" {
        return Module::Code.slug().to_string();
    }
    let module = sections.get(section).and_then(|section| section.module);
    match module.and_then(NetworkTab::of) {
        Some(_) => Module::Network.slug().to_string(),
        None => section.to_string(),
    }
}

/// The state of the network is that of its parts, said once: by its place.
pub(super) fn gather_network(items: &mut [Item]) {
    let Some(at) = items.iter().position(|item| item.key == NETWORK) else {
        return;
    };
    let mut parts = Vec::new();
    for item in items.iter_mut() {
        if matches!(item.open, Open::Module(module) if NetworkTab::of(module).is_some()) {
            parts.extend(item.health.take());
        }
    }
    let calm = if parts.contains(&Health::Up) {
        Some(Health::Up)
    } else {
        parts.first().copied()
    };
    items[at].health = worst(parts.into_iter()).or(calm);
}

/// The name of a tab of the network.
pub(super) fn tab_name<'a>(src: &Sources<'a>, tab: NetworkTab) -> &'a str {
    let at = NetworkTab::ALL.iter().position(|one| *one == tab);
    at.map_or(src.network_names.0, |at| src.network_names.1[at])
}

/// A tab of the network: found by the search, and what a person who put the
/// module of before in the dock still has there.
pub(super) fn tab_item(
    src: &Sources<'_>,
    key: String,
    section: &SectionDeclaration,
    module: Module,
) -> Item {
    Item {
        key,
        name: String::new(),
        icon: icons::Icon::Glyph(section.icon.as_str().to_string()),
        section: Some(section.id.as_str().to_string()),
        health: None,
        open: Open::Module(module),
        words: Vec::new(),
        stand: Stand::Within(src.network_names.0.to_string()),
    }
}

/// The network: one icon, one group, and its map among its parts.
pub(super) fn network(items: &mut Vec<Item>, groups: &mut Vec<Group>, src: &Sources<'_>) {
    let id = Module::Network.slug();
    let glyph = || icons::Icon::Glyph(id.to_string());
    let name = src.network_names.0.to_string();
    items.push(Item {
        key: NETWORK.into(),
        name: name.clone(),
        icon: glyph(),
        section: Some(id.to_string()),
        health: None,
        open: Open::Network(NetworkTab::Map),
        words: vec!["network rede red".into()],
        stand: Stand::On(Shelf::System),
    });
    items.push(Item {
        key: "sys:topology".into(),
        name: tab_name(src, NetworkTab::Map).to_string(),
        icon: glyph(),
        section: None,
        health: None,
        open: Open::Network(NetworkTab::Map),
        words: vec!["topology topologia diagram diagrama network rede red vlan".into()],
        stand: Stand::Within(name.clone()),
    });
    groups.push(Group {
        id: id.to_string(),
        name,
        icon: id.to_string(),
        items: Vec::new(),
        behind: Vec::new(),
    });
}
