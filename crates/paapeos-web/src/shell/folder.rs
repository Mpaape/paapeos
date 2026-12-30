//! The folder of the tools in the launcher: the programs behind the places
//! of the system, by what they are for. It opens in its own place, as a band
//! under the shelf its icon is on; the window of the tools, which says where each runs, is
//! one step further.

use super::home::{is_service, worst, Home, Item, TOOLS};
use super::icons::{line, tile_of};
use super::page::{badge, place, state_label, PageInput, Tx};
use maud::{html, Html};
use paapeos_core::model::Module;
use paapeos_core::service::Capability;

/// What the tools of one group are for, in the order of the folder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Purpose {
    /// They watch and measure.
    Watch,
    /// They find, fetch and serve films, series and books.
    Media,
    /// They keep code and packages.
    Code,
    /// The system stands on them.
    Base,
    /// Any other.
    Other,
}

impl Purpose {
    const ALL: [Purpose; 5] = [
        Purpose::Watch,
        Purpose::Media,
        Purpose::Code,
        Purpose::Base,
        Purpose::Other,
    ];

    /// Of a service, by what it does. One that tells how things are watches,
    /// whatever else it does; what runs them as well is a base of the system.
    fn of_service(does: &[Capability]) -> Purpose {
        use Capability as C;
        let watches = |c: &C| matches!(c, C::Alerts | C::Checks | C::Bandwidth | C::SpeedTests);
        let only_reads = does.contains(&C::Machines) && !does.contains(&C::Cluster);
        if only_reads || does.iter().any(watches) {
            return Purpose::Watch;
        }
        match does.first() {
            Some(
                C::Media
                | C::Downloads
                | C::Wanted
                | C::Requests
                | C::Indexers
                | C::Subtitles
                | C::VideoLinks,
            ) => Purpose::Media,
            Some(C::Code | C::Projects) => Purpose::Code,
            Some(
                C::Cluster
                | C::Machines
                | C::Volumes
                | C::Models
                | C::Vault
                | C::DnsFilter
                | C::Access
                | C::Firewall
                | C::Certificates
                | C::Routes,
            ) => Purpose::Base,
            _ => Purpose::Other,
        }
    }

    /// Of a link, by the module of the section it is in.
    fn of_link(module: Option<Module>) -> Purpose {
        match module {
            Some(Module::Monitoring | Module::Networking) => Purpose::Watch,
            Some(Module::Media) => Purpose::Media,
            Some(Module::Code) => Purpose::Code,
            Some(
                Module::Infra
                | Module::Pool
                | Module::Storage
                | Module::Network
                | Module::Security
                | Module::Agents
                | Module::Ml
                | Module::Vault,
            ) => Purpose::Base,
            Some(Module::Overview | Module::Apps | Module::Services) | None => Purpose::Other,
        }
    }

    /// The key of its name.
    fn name(self) -> &'static str {
        match self {
            Purpose::Watch => "shell.tools.watch",
            Purpose::Media => "shell.tools.media",
            Purpose::Code => "shell.tools.code",
            Purpose::Base => "shell.tools.base",
            Purpose::Other => "shell.tools.other",
        }
    }
}

/// What a tool is for.
fn purpose(input: &PageInput<'_>, item: &Item) -> Purpose {
    let mut services = input.services.iter().map(|status| &status.service);
    match services.find(|service| is_service(item, &service.id)) {
        Some(service) => Purpose::of_service(&service.capabilities),
        None => {
            let section = item.section.as_deref();
            Purpose::of_link(section.and_then(|id| input.sections.get(id)?.module))
        }
    }
}

/// The tools and the item of their folder; `None` where there is none to
/// show.
fn tools(home: &Home) -> Option<(&Item, Vec<&Item>)> {
    let folder = home.items.iter().find(|item| item.key == TOOLS)?;
    let all: Vec<&Item> = home.items.iter().filter(|item| item.is_tool()).collect();
    (!all.is_empty()).then_some((folder, all))
}

/// How many tools there are.
pub(super) fn count(home: &Home) -> usize {
    tools(home).map_or(0, |(_, all)| all.len())
}

/// The icon of the folder: four of what is inside, those that need somebody
/// before the others, no two alike.
pub(super) fn icon(tx: &Tx<'_>, home: &Home) -> Html {
    let Some((folder, mut all)) = tools(home) else {
        return html! {};
    };
    let mark = worst(all.iter().filter_map(|item| item.health));
    let count = tx.count("shell.tools_count", all.len());
    all.sort_by_key(|item| worst(item.health.into_iter()).is_none());
    let mut some: Vec<&Item> = Vec::new();
    for item in all {
        if some.len() < 4 && !some.iter().any(|one| one.icon == item.icon) {
            some.push(item);
        }
    }
    html! {
        button class="gi tools" type="button" data-key=(folder.key) data-open="services" data-name=(folder.name)
            data-words=(folder.words.join(" ")) aria-expanded="false" aria-controls="lp-tools"
            aria-label=(format!("{}, {count}{}", folder.name, state_label(tx, mark))) {
            span class="ic pack" { @for item in some { (tile_of(&item.icon, &item.name)) } }
            (badge(mark))
            span class={ "nm" @if folder.name.chars().count() > 10 { " long" } } { (folder.name) }
        }
    }
}

/// The folder open: the tools by what they are for, each by its name.
pub(super) fn band(tx: &Tx<'_>, input: &PageInput<'_>) -> Html {
    let Some((folder, mut all)) = tools(input.home) else {
        return html! {};
    };
    all.sort_by_key(|item| item.name.to_lowercase());
    let of = |wanted: Purpose| -> Vec<&Item> {
        let all = all.iter().copied();
        all.filter(|item| purpose(input, item) == wanted).collect()
    };
    html! {
        div class="folder" id="lp-tools" role="group" aria-label=(folder.name) hidden {
            i class="beak" aria-hidden="true" {}
            div class="folder-h" {
                h4 { (folder.name) }
                p { (tx.count("shell.tools_count", all.len())) ". " (tx.t("shell.tools_note")) }
                a class="lnk" href="/services" data-open="services" { (tx.t("shell.tools_all")) (line("chev")) }
                button class="lp-shut" type="button" aria-label=(tx.t("shell.tools_close")) { (line("x")) }
            }
            div class="fams" {
                @for one in Purpose::ALL {
                    @let tools = of(one);
                    @if !tools.is_empty() {
                        section aria-label=(tx.t(one.name())) {
                            h5 { (tx.t(one.name())) }
                            div { @for item in tools { (place(tx, input.home, item, "gi lpm")) } }
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_module_has_a_purpose_and_the_parts_of_the_shell_none_of_their_own() {
        for module in Module::ALL {
            let own = matches!(module, Module::Overview | Module::Apps | Module::Services);
            let other = Purpose::of_link(Some(module)) == Purpose::Other;
            assert_eq!(own, other, "{module:?}");
        }
        assert_eq!(Purpose::of_link(None), Purpose::Other);
    }

    #[test]
    fn what_measures_the_machines_watches_and_what_runs_them_is_a_base() {
        use Capability as C;
        for (does, purpose) in [
            (&[C::Machines][..], Purpose::Watch),
            (&[C::Machines, C::Alerts], Purpose::Watch),
            (&[C::Machines, C::Cluster], Purpose::Base),
            (&[C::Downloads], Purpose::Media),
            (&[C::Projects], Purpose::Code),
            (&[C::Finance], Purpose::Other),
            (&[], Purpose::Other),
        ] {
            assert_eq!(Purpose::of_service(does), purpose, "{does:?}");
        }
    }
}
