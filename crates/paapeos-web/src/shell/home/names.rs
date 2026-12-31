//! What things are called on the home: their keys, their short names, the
//! words that find them, and when two names or two addresses are of one thing.

use super::{is_service, Item, Open, Stand};
use paapeos_core::model::Module;
use paapeos_core::service::{ServiceInfo, ServiceStatus};
use std::collections::{BTreeMap, BTreeSet};
use url::Url;

/// A key made of a name: lowercase letters, digits and `-`.
pub(crate) fn slug(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars().flat_map(char::to_lowercase) {
        if c.is_ascii_alphanumeric() {
            out.push(c);
        } else if !out.ends_with('-') && !out.is_empty() {
            out.push('-');
        }
    }
    let out = out.trim_end_matches('-');
    out.chars().take(60).collect()
}

/// What a person calls an app known only by its host: `wiki.example.org` is
/// `wiki`. Any other name stays as it is.
pub(super) fn short_name(name: &str) -> &str {
    let host = name.contains('.')
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-'));
    match name.split('.').next() {
        Some(first) if host && !first.is_empty() => first,
        _ => name,
    }
}

/// What else a person may call a module when they search for it: the things
/// it holds, in the languages of the interface. Never shown.
pub(super) fn words_of(module: Module) -> Vec<String> {
    let more = match module {
        Module::Media => "film series music video filme pelicula torrent",
        Module::Code => "git repository repositorio",
        Module::Agents => "ai ia assistant assistente asistente",
        Module::Infra => "machines maquinas infrastructure infraestrutura infraestructura server servidor cluster workload node cpu memory memoria",
        Module::Pool => "pool machine maquina task tarefa tarea",
        Module::Storage => "disk disco volume nas backup zfs",
        Module::Networking => {
            "network rede connection conexao speed velocidade velocidad banda bandwidth port porta puerto ping latencia latency connectivity conectividade conectividad"
        }
        Module::Network => "addresses enderecos direcciones dns vpn firewall adblock dhcp",
        Module::Security => "security seguridad seguranca https reach tunnel trust",
        Module::Monitoring => "alerts alertas monitoring monitoramento monitoreo alert alerta metric metrica check",
        Module::Ml => "machine learning aprendizaje ai ia model modelo llm",
        Module::Vault => "password senha contrasena secret",
        Module::Services => "tools ferramentas herramientas services servicos servicios programs programas",
        _ => "",
    };
    vec![module.slug().to_string(), more.to_string()]
}

/// What else a person may call films and series, in the languages of the
/// interface. Never shown.
pub(super) fn words_of_titles() -> Vec<String> {
    vec!["watch film movie series episode ver pelicula serie episodio assistir filme".into()]
}

/// What else a person may call the requests, in the languages of the
/// interface. Never shown.
pub(super) fn words_of_requests() -> Vec<String> {
    vec!["request ask wanted film series pedir pedido pelicula serie filme".into()]
}

/// What a link is called, to tell that it is the same as a service.
pub(super) fn called(name: &str) -> String {
    slug(short_name(name))
}

/// Whether a link of that name is the service itself.
pub(super) fn is_called(service: &ServiceInfo, link: &str) -> bool {
    let link = called(link);
    !link.is_empty() && (link == slug(&service.name) || link == slug(&service.id))
}

/// Where a program answers, whatever the scheme: two of one machine differ by
/// the port, and two behind one name by the path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Address {
    host: String,
    port: Option<u16>,
    path: String,
}

impl Address {
    pub(super) fn of(url: &str) -> Option<Address> {
        let url = Url::parse(url).ok()?;
        Some(Address {
            host: url.host_str()?.to_lowercase(),
            port: url.port().filter(|port| !matches!(port, 80 | 443)),
            path: url.path().trim_matches('/').to_string(),
        })
    }

    /// Whether both are of one program: the same address, or a page of it
    /// when it has a path of its own. Under a bare name there may be many.
    pub(super) fn is(&self, other: &Address) -> bool {
        let under = |whole: &str, part: &str| {
            let rest = part.strip_prefix(whole);
            !whole.is_empty() && rest.is_some_and(|rest| rest.starts_with('/'))
        };
        self.host == other.host
            && self.port == other.port
            && (self.path == other.path
                || under(&self.path, &other.path)
                || under(&other.path, &self.path))
    }
}

/// Whether two addresses that are known are of one program.
pub(super) fn both(one: Option<&Address>, other: Option<&Address>) -> bool {
    one.zip(other).is_some_and(|(one, other)| one.is(other))
}

/// Of the services with one name, each says which it is: the machine it runs
/// on when that tells them apart, else its id. A link called as an installed
/// app is, and at another address, says at which host it is.
pub(super) fn tell_apart(items: &mut [Item], services: &[ServiceStatus]) {
    let apps = items.iter().filter(|item| item.key.starts_with("app:"));
    let apps: BTreeSet<String> = apps.map(|item| item.name.to_lowercase()).collect();
    for item in items.iter_mut() {
        let link = item.key.starts_with("web:") && item.stand != Stand::Same;
        let host = match &item.open {
            Open::Url(url) if link && apps.contains(&item.name.to_lowercase()) => {
                Address::of(url).map(|at| at.host)
            }
            _ => None,
        };
        if let Some(host) = host {
            item.name = format!("{} ({host})", item.name);
        }
    }
    let mut by_name: BTreeMap<String, Vec<(usize, &ServiceStatus)>> = BTreeMap::new();
    for status in services {
        let info = &status.service;
        if let Some(at) = items.iter().position(|item| is_service(item, &info.id)) {
            let name = info.name.to_lowercase();
            by_name.entry(name).or_default().push((at, status));
        }
    }
    for same in by_name.values().filter(|same| same.len() > 1) {
        // The machine it was found on, else the one that was written.
        let machine_of = |status: &ServiceStatus| match status.found.machines.as_slice() {
            [one] => Some(one.clone()),
            _ => status.service.runs_on.clone(),
        };
        let machines: BTreeSet<String> = same
            .iter()
            .filter_map(|(_, status)| machine_of(status))
            .collect();
        for (at, status) in same {
            let info = &status.service;
            let machine = machine_of(status);
            let which = machine.filter(|_| machines.len() == same.len());
            let which = which.unwrap_or_else(|| info.id.clone());
            items[*at].name = format!("{} ({which})", info.name);
        }
    }
}
