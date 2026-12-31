//! Where a thing stands in the launcher (ADR 92): among what a person uses
//! every day, among the parts of the system, in the one folder of the tools,
//! or nowhere. The rule is by kind, never by the name of a product: a module
//! says its place here, a section and an installed app are of every day, and
//! a program of the registry or a link is a tool, unless its operator says
//! `place` in the configuration.
//!
//! ```
//! use paapeos_core::model::Module;
//! use paapeos_core::shell::launcher::{of_module, Shelf};
//!
//! assert_eq!(of_module(Module::Media), Some(Shelf::Everyday));
//! assert_eq!(of_module(Module::Storage), Some(Shelf::System));
//! // It is a tab of the network, and not a place of its own.
//! assert_eq!(of_module(Module::Networking), None);
//! ```

use crate::model::Module;
use crate::sections::{SectionDeclaration, IMPLICIT};
use crate::service::Capability;
use serde::{Deserialize, Serialize};
use std::fmt;
use std::str::FromStr;

/// Where a thing stands in the launcher. In the configuration and in JSON,
/// the value of `place`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Shelf {
    /// Among what a person uses every day.
    Everyday,
    /// Among the parts of the system.
    System,
    /// In the folder of the tools.
    Tools,
    /// Nowhere in the shell: not in the launcher, in the folder, on the home
    /// screen nor in the search.
    Hidden,
}

impl Shelf {
    /// Every one, in the order of the launcher.
    pub const ALL: [Shelf; 4] = [Shelf::Everyday, Shelf::System, Shelf::Tools, Shelf::Hidden];

    /// The word of the configuration.
    #[must_use]
    pub fn slug(self) -> &'static str {
        match self {
            Shelf::Everyday => "everyday",
            Shelf::System => "system",
            Shelf::Tools => "tools",
            Shelf::Hidden => "hidden",
        }
    }
}

impl fmt::Display for Shelf {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.slug())
    }
}

/// The text is none of the words of [`Shelf`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("a place is everyday, system, tools or hidden")]
pub struct NoSuchShelf;

impl FromStr for Shelf {
    type Err = NoSuchShelf;

    fn from_str(text: &str) -> Result<Shelf, NoSuchShelf> {
        let known = Shelf::ALL.into_iter().find(|one| one.slug() == text);
        known.ok_or(NoSuchShelf)
    }
}

/// The part of the network a tab shows, in the order of its bar (ADR 92):
/// what were four places that told the same thing is one.
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, schemars::JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum NetworkTab {
    /// The machines, how each is joined and what runs on it.
    #[default]
    Map,
    /// The machines against their limits, the cluster and what runs in it.
    Machines,
    /// Names, addresses, the ways in and what is filtered.
    Addresses,
    /// Whether what is watched answers, how fast, and what goes through.
    Connection,
    /// What asks for attention, and every check.
    Alerts,
    /// A tab this build does not know, sent by a newer server. The kernel
    /// never uses it.
    #[serde(other)]
    Unknown,
}

impl NetworkTab {
    /// Every one, in the order of the bar.
    pub const ALL: [NetworkTab; 5] = [
        NetworkTab::Map,
        NetworkTab::Machines,
        NetworkTab::Addresses,
        NetworkTab::Connection,
        NetworkTab::Alerts,
    ];

    /// The word it is asked for by.
    #[must_use]
    pub fn slug(self) -> &'static str {
        match self {
            NetworkTab::Map => "map",
            NetworkTab::Machines => "machines",
            NetworkTab::Addresses => "addresses",
            NetworkTab::Connection => "connection",
            NetworkTab::Alerts => "alerts",
            NetworkTab::Unknown => "unknown",
        }
    }

    /// The module whose screen it shows; the map is of none.
    #[must_use]
    pub fn module(self) -> Option<Module> {
        match self {
            NetworkTab::Map | NetworkTab::Unknown => None,
            NetworkTab::Machines => Some(Module::Infra),
            NetworkTab::Addresses => Some(Module::Network),
            NetworkTab::Connection => Some(Module::Networking),
            NetworkTab::Alerts => Some(Module::Monitoring),
        }
    }

    /// The tab that shows `module`, when it is a part of the network.
    #[must_use]
    pub fn of(module: Module) -> Option<NetworkTab> {
        NetworkTab::ALL
            .into_iter()
            .find(|tab| tab.module() == Some(module))
    }
}

/// Where the screen of a module stands; `None` for one that is a part of
/// another place: a tab of the network, or a part of the shell itself.
#[must_use]
pub fn of_module(module: Module) -> Option<Shelf> {
    match module {
        Module::Media | Module::Code => Some(Shelf::Everyday),
        Module::Agents
        | Module::Pool
        | Module::Storage
        | Module::Security
        | Module::Ml
        | Module::Vault => Some(Shelf::System),
        Module::Infra | Module::Network | Module::Networking | Module::Monitoring => None,
        Module::Overview | Module::Apps | Module::Services => None,
    }
}

/// Where a section stands: as its module does, and any other one among what
/// is used every day, but the updates of the lab and the packages (ADR 91),
/// which the server adds by itself ([`IMPLICIT`]).
#[must_use]
pub fn of_section(section: &SectionDeclaration) -> Option<Shelf> {
    let ours = [IMPLICIT[0], IMPLICIT[3]].contains(&section.id.as_str());
    match section.module {
        Some(module) => of_module(module),
        None if ours => Some(Shelf::System),
        None => Some(Shelf::Everyday),
    }
}

/// The modules of the system in the order of the launcher: what is looked at
/// most, first.
const SYSTEM: [Module; 7] = [
    Module::Network,
    Module::Storage,
    Module::Security,
    Module::Vault,
    Module::Agents,
    Module::Ml,
    Module::Pool,
];

/// Where `module` comes among the parts of the system; after all of them for
/// any other, and for what is of no module.
#[must_use]
pub fn rank(module: Option<Module>) -> usize {
    let at = SYSTEM.iter().position(|one| Some(*one) == module);
    at.unwrap_or(SYSTEM.len())
}

/// Whether a service is a source of files and nothing else: what it holds is
/// a folder among the files, and no program.
#[must_use]
pub fn is_folder(capabilities: &[Capability]) -> bool {
    capabilities == [Capability::Files]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_place_is_read_as_it_is_written() {
        for one in Shelf::ALL {
            assert_eq!(one.slug().parse(), Ok(one));
            assert_eq!(serde_json::to_value(one).unwrap(), one.slug());
        }
        assert_eq!("Everyday".parse::<Shelf>(), Err(NoSuchShelf));
    }

    #[test]
    fn a_module_has_a_place_or_is_a_part_of_one() {
        let own = [Module::Overview, Module::Apps, Module::Services];
        for module in Module::ALL {
            let parts = [
                of_module(module).is_some(),
                NetworkTab::of(module).is_some(),
                own.contains(&module),
            ];
            let count = parts.iter().filter(|one| **one).count();
            assert_eq!(count, 1, "{module:?}");
        }
        for tab in NetworkTab::ALL {
            assert_eq!(serde_json::to_value(tab).unwrap(), tab.slug());
        }
        let newer = serde_json::from_str::<NetworkTab>("\"of_a_newer_server\"");
        assert_eq!(newer.unwrap(), NetworkTab::Unknown);
    }
}
