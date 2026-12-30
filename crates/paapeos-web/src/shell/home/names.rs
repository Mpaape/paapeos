//! What things are called on the home: their keys, their short names, the
//! words that find them, and when two names or two addresses are of one thing.

use paapeos_core::model::Module;
use paapeos_core::service::ServiceInfo;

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
        Module::Infra => "infrastructure infraestrutura infraestructura server servidor cluster workload node cpu memory memoria",
        Module::Pool => "pool machine maquina task tarefa tarea",
        Module::Storage => "disk disco volume nas backup zfs",
        Module::Networking => {
            "connectivity conectividade conectividad speed velocidade velocidad banda bandwidth port porta puerto ping latencia latency"
        }
        Module::Network => "dns vpn firewall adblock dhcp",
        Module::Security => {
            "security seguridad seguranca https certificate certificado reach tunnel trust"
        }
        Module::Monitoring => "monitoring monitoramento monitoreo alert alerta metric metrica check",
        Module::Ml => "machine learning aprendizaje ai ia model modelo llm",
        Module::Vault => "password senha contrasena secret",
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

/// The host and the port of an address, whatever its scheme: two programs of
/// one machine differ by the port.
pub(super) fn site(url: &str) -> Option<&str> {
    let (_, rest) = url.split_once("://")?;
    let site = rest.split(['/', '?', '#']).next()?.rsplit('@').next()?;
    let bare = [":80", ":443"]
        .iter()
        .find_map(|port| site.strip_suffix(port));
    Some(bare.unwrap_or(site)).filter(|site| !site.is_empty())
}
