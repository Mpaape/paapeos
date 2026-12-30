//! The network in one place (ADR 92): what were the screens of the
//! infrastructure, the topology, the network, the connection and the
//! monitoring is one, with a tab for each fact.

use crate::screens::network::map;
use crate::screens::Texts;
use crate::Service;
use paapeos_core::config::Config;
use paapeos_core::model::Module;
use paapeos_core::presentation::i18n::TextKey;
use paapeos_core::presentation::ui::{Block, PlaceLink, Screen, Target};
use paapeos_core::shell::launcher::NetworkTab;
use std::collections::BTreeSet;

/// What the bar of the tabs says it is of, where the bar of an app has the
/// app's id.
pub const PLACE: &str = "network";

/// The bar of the tabs, `tab` the one that is read.
#[must_use]
pub fn bar(tx: &Texts<'_>, tab: NetworkTab) -> Block {
    Block::Places {
        app: PLACE.to_string(),
        name: tx.t(Module::Network.text_key()),
        icon: Module::Network.slug().to_string(),
        section: Module::Network.slug().to_string(),
        places: NetworkTab::ALL
            .into_iter()
            .map(|one| PlaceLink {
                title: tx.t(&format!("map.tab.{}", one.slug())),
                target: Target::Network { tab: one },
                current: one == tab,
            })
            .collect(),
    }
}

/// Leaves out the way to the map: under the bar it is one of its tabs.
pub fn without_the_way_to_the_map(screen: &mut Screen) {
    screen.blocks.retain(|block| {
        let Block::Cards { cards, .. } = block else {
            return true;
        };
        let leads = |target: &Option<Target>| matches!(target, Some(Target::Topology));
        cards.is_empty() || !cards.iter().all(|card| leads(&card.target))
    });
}

impl Service {
    /// The map, of what is already known of the machines and the services.
    async fn map_screen(&self, config: &Config, tx: &Texts<'_>) -> Screen {
        let (topology, services, links, infra, clues, detected) = tokio::join!(
            self.topology(config),
            self.listed_services(),
            self.listed_apps(),
            self.infra(),
            self.whereabouts(),
            self.detected(),
        );
        let services = self.located(services, &clues);
        let links = links.ready().cloned().unwrap_or_default();
        let links = self.located_apps(links, &clues);
        let machines = infra.machines.ready().into_iter().flatten();
        let measured: BTreeSet<String> = machines.map(|one| one.name.clone()).collect();
        let acts = tx.caller.is_some_and(|caller| caller.role.may_act());
        map::screen(
            tx,
            &map::Sources {
                topology: &topology,
                services: &services,
                links: &links,
                measured: &measured,
                detected: &detected,
                enrols: acts && self.pool().is_some(),
                settings: acts && self.settings().is_some(),
            },
        )
    }

    /// One tab of the network, with the bar of all of them. A reader who is
    /// not shown a part of it reads what that part's own screen says.
    pub async fn network_place(&self, tab: NetworkTab, config: &Config, tx: &Texts<'_>) -> Screen {
        if !self.shows(tab.module().unwrap_or(Module::Infra), tx.caller) {
            return self.screen(Module::Infra, tx).await;
        }
        let mut screen = match tab.module() {
            Some(module) => self.screen(module, tx).await,
            None => self.map_screen(config, tx).await,
        };
        without_the_way_to_the_map(&mut screen);
        screen.title = tx.t(&format!("map.tab.{}", tab.slug()));
        screen.blocks.insert(0, bar(tx, tab));
        screen
    }
}
