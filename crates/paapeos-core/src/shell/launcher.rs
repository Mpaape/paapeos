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

/// The part of the code a tab shows, in the order of its bar: the owner's
/// active projects first, then the whole list of repositories.
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, schemars::JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum CodeTab {
    /// The active projects the owner follows, with what is in progress.
    #[default]
    Projects,
    /// Every repository of every code host, with a filter.
    Repositories,
    /// A tab this build does not know, sent by a newer server. The kernel
    /// never uses it.
    #[serde(other)]
    Unknown,
}

impl CodeTab {
    /// Every one, in the order of the bar.
    pub const ALL: [CodeTab; 2] = [CodeTab::Projects, CodeTab::Repositories];

    /// The word it is asked for by.
    #[must_use]
    pub fn slug(self) -> &'static str {
        match self {
            CodeTab::Projects => "projects",
            CodeTab::Repositories => "repositories",
            CodeTab::Unknown => "unknown",
        }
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

/// What a person comes to do: the group of the menu a place stands in (ADR
/// 92). A place has one by what it is, and a person may move it to another.
/// In their arrangement it is named by its slug.
///
/// ```
/// use paapeos_core::model::Module;
/// use paapeos_core::shell::launcher::{area_of_module, Area};
///
/// assert_eq!(area_of_module(Module::Media), Area::Media);
/// assert_eq!(area_of_module(Module::Storage), Area::Files);
/// // The parts of the network stand where the network does.
/// assert_eq!(area_of_module(Module::Monitoring), Area::Network);
/// assert_eq!("work".parse(), Ok(Area::Work));
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Area {
    /// What is watched, read and played, and what obtains it.
    Media,
    /// The files, and the room they are kept in.
    Files,
    /// What is a person's own: their goals, money, health, study and
    /// messages, and any section or app that says no more of itself.
    Personal,
    /// Code, projects, agents, models and tasks.
    Work,
    /// The network, who reaches what, the vault and the devices of a home.
    Network,
    /// The system's own: its updates, its tools and its settings.
    System,
}

impl Area {
    /// Every one, in the order of the menu.
    pub const ALL: [Area; 6] = [
        Area::Media,
        Area::Files,
        Area::Personal,
        Area::Work,
        Area::Network,
        Area::System,
    ];

    /// The word it is kept by in a person's arrangement.
    #[must_use]
    pub fn slug(self) -> &'static str {
        match self {
            Area::Media => "media",
            Area::Files => "files",
            Area::Personal => "personal",
            Area::Work => "work",
            Area::Network => "network",
            Area::System => "system",
        }
    }
}

impl fmt::Display for Area {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.slug())
    }
}

/// The text is none of the words of [`Area`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("a group of the menu is media, files, personal, work, network or system")]
pub struct NoSuchArea;

impl FromStr for Area {
    type Err = NoSuchArea;

    fn from_str(text: &str) -> Result<Area, NoSuchArea> {
        let known = Area::ALL.into_iter().find(|one| one.slug() == text);
        known.ok_or(NoSuchArea)
    }
}

/// The group of the menu a module stands in. Every module has one: a tab of
/// the network has the network's, and a part of the shell the system's.
#[must_use]
pub fn area_of_module(module: Module) -> Area {
    match module {
        Module::Media => Area::Media,
        Module::Storage => Area::Files,
        Module::Code | Module::Agents | Module::Ml | Module::Pool => Area::Work,
        Module::Infra
        | Module::Network
        | Module::Networking
        | Module::Monitoring
        | Module::Security
        | Module::Vault => Area::Network,
        Module::Overview | Module::Apps | Module::Services => Area::System,
    }
}

/// The group of the menu of what shows, or does, `capability`: by what a
/// person does with it, never by the name of a product.
#[must_use]
pub fn area_of_capability(capability: Capability) -> Area {
    use Capability as C;
    match capability {
        C::Media
        | C::Downloads
        | C::Wanted
        | C::Requests
        | C::Indexers
        | C::Subtitles
        | C::Reading
        | C::News
        | C::Games
        | C::GamingComputers
        | C::Consoles
        | C::Photos
        | C::VideoLinks => Area::Media,
        C::Files | C::Volumes => Area::Files,
        C::Code | C::Projects | C::Models | C::Images | C::Packages => Area::Work,
        C::Machines
        | C::Alerts
        | C::Checks
        | C::Cluster
        | C::Bandwidth
        | C::SpeedTests
        | C::Home
        | C::Vault
        | C::DnsFilter
        | C::Access
        | C::Firewall
        | C::Certificates
        | C::Routes => Area::Network,
        C::Finance | C::Fitness | C::Messages | C::Unknown => Area::Personal,
    }
}

/// The group of the menu a section stands in: its module's, else that of
/// what it shows, else by which of the sections the system knows by their id
/// it is: those the server adds by itself ([`IMPLICIT`]), the games and the
/// devices of a home (ADR 26). One that says nothing of itself is a person's
/// own.
#[must_use]
pub fn area_of_section(section: &SectionDeclaration) -> Area {
    if let Some(module) = section.module {
        return area_of_module(module);
    }
    if let Some(capability) = section.shows {
        return area_of_capability(capability);
    }
    match section.id.as_str() {
        "updates" => Area::System,
        "projects" | "packages" => Area::Work,
        "files" => Area::Files,
        "games" => Area::Media,
        "home" => Area::Network,
        _ => Area::Personal,
    }
}

/// What a program of the media does for a person, which is why it stands in
/// the menu beside the media and not among the tools (ADR 92).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Does {
    /// It plays what the libraries hold.
    Watch,
    /// It obtains what is not there yet.
    Obtain,
}

impl Does {
    /// The word its sentence is found by.
    #[must_use]
    pub fn slug(self) -> &'static str {
        match self {
            Does::Watch => "watch",
            Does::Obtain => "obtain",
        }
    }

    /// What a program with these capabilities does for a person, when it is
    /// one they go to: the one that plays the libraries, and the ones that
    /// follow what is missing. What only serves those (a download client, an
    /// indexer, subtitles) is a tool.
    ///
    /// ```
    /// use paapeos_core::service::Capability;
    /// use paapeos_core::shell::launcher::Does;
    ///
    /// assert_eq!(Does::of(&[Capability::Media]), Some(Does::Watch));
    /// assert_eq!(Does::of(&[Capability::Downloads, Capability::Wanted]), Some(Does::Obtain));
    /// assert_eq!(Does::of(&[Capability::Downloads]), None);
    /// ```
    #[must_use]
    pub fn of(capabilities: &[Capability]) -> Option<Does> {
        if capabilities.contains(&Capability::Media) {
            Some(Does::Watch)
        } else if capabilities.contains(&Capability::Wanted) {
            Some(Does::Obtain)
        } else {
            None
        }
    }
}

/// Whether a service is a source of files and nothing else: what it holds is
/// a folder among the files, and no program.
#[must_use]
pub fn is_folder(capabilities: &[Capability]) -> bool {
    capabilities == [Capability::Files]
}

/// The module whose one place a service with these capabilities is: one that
/// is a single installation and feeds a module of its own, such as the vault.
/// The module stands for the service; the service is no second icon.
///
/// ```
/// use paapeos_core::model::Module;
/// use paapeos_core::service::Capability;
/// use paapeos_core::shell::launcher::module_of_service;
///
/// assert_eq!(module_of_service(&[Capability::Vault]), Some(Module::Vault));
/// assert_eq!(module_of_service(&[Capability::Media]), None);
/// ```
#[must_use]
pub fn module_of_service(capabilities: &[Capability]) -> Option<Module> {
    let [only] = capabilities else {
        return None;
    };
    let [module] = only.modules() else {
        return None;
    };
    (!only.many() && of_module(*module).is_some()).then_some(*module)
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
        for tab in CodeTab::ALL {
            assert_eq!(serde_json::to_value(tab).unwrap(), tab.slug());
        }
        let newer = serde_json::from_str::<CodeTab>("\"of_a_newer_server\"");
        assert_eq!(newer.unwrap(), CodeTab::Unknown);
        assert_eq!(CodeTab::default(), CodeTab::Projects);
    }

    #[test]
    fn a_group_of_the_menu_is_read_as_it_is_written() {
        for one in Area::ALL {
            assert_eq!(one.slug().parse(), Ok(one));
            assert_eq!(one.to_string(), one.slug());
        }
        assert_eq!("Media".parse::<Area>(), Err(NoSuchArea));
        assert_eq!("tools".parse::<Area>(), Err(NoSuchArea));
    }

    /// A place of the launcher and its group agree: what is of every day is
    /// never among the system's own, and a tab of the network is where the
    /// network is.
    #[test]
    fn every_module_has_one_group_of_the_menu() {
        for module in Module::ALL {
            let area = area_of_module(module);
            if of_module(module) == Some(Shelf::Everyday) {
                assert_ne!(area, Area::System, "{module:?}");
            }
            if NetworkTab::of(module).is_some() {
                assert_eq!(area, Area::Network, "{module:?}");
            }
        }
    }

    #[test]
    fn a_section_stands_by_what_it_is() {
        let declared = |text: &str| toml::from_str::<SectionDeclaration>(text).unwrap();
        let names = "names = { en = \"One\", es = \"Una\", pt = \"Uma\" }";
        let plain = |id: &str| {
            declared(&format!(
                "id = \"{id}\"\nicon = \"apps\"\norder = 5\n{names}"
            ))
        };
        assert_eq!(area_of_section(&plain("goals")), Area::Personal);
        assert_eq!(area_of_section(&plain("updates")), Area::System);
        assert_eq!(area_of_section(&plain("projects")), Area::Work);
        assert_eq!(area_of_section(&plain("files")), Area::Files);
        assert_eq!(area_of_section(&plain("games")), Area::Media);
        assert_eq!(area_of_section(&plain("home")), Area::Network);
        assert_eq!(area_of_section(&plain("messages")), Area::Personal);
        let shows = declared(&format!(
            "id = \"shelf\"\nicon = \"apps\"\norder = 5\nshows = \"reading\"\n{names}"
        ));
        assert_eq!(area_of_section(&shows), Area::Media);
        for section in crate::sections::builtin() {
            let module = section.module.expect("a built-in section is a module");
            assert_eq!(area_of_section(&section), area_of_module(module));
        }
    }

    #[test]
    fn a_service_of_its_own_module_stands_with_it() {
        assert_eq!(module_of_service(&[Capability::Vault]), Some(Module::Vault));
        assert_eq!(module_of_service(&[Capability::Media]), None);
        assert_eq!(module_of_service(&[Capability::Home]), None);
        assert_eq!(
            module_of_service(&[Capability::Vault, Capability::Files]),
            None
        );
        assert_eq!(module_of_service(&[Capability::Unknown]), None);
    }

    #[test]
    fn every_capability_has_a_group_and_few_are_gone_to() {
        let gone_to = Capability::ALL
            .into_iter()
            .filter(|one| Does::of(&[*one]).is_some());
        assert_eq!(gone_to.count(), 2);
        // What is a person's own is never told among the system's.
        for one in Capability::PERSONAL {
            assert_ne!(area_of_capability(one), Area::System, "{one:?}");
        }
        assert_eq!(Does::Watch.slug(), "watch");
        assert!(Does::Watch < Does::Obtain);
    }
}
