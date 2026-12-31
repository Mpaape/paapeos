//! The icons of the shell: real logos for real apps (the dashboard-icons
//! collection, Apache-2.0, see `assets/shell/logos/NOTICE.md`) and
//! paapeOS's own drawings for sections and native apps. All of them are one
//! family: a rounded plate of glass in the colours of the thing, with a figure
//! of its own in layers ([`family`]), or its glyph where it has none.
//!
//! A section's icon is a name from this set ([`glyph`]); a name the shell
//! does not know is drawn as a neutral shape, so an owner or an app can
//! never put markup on a page.

mod family;

use maud::{html, Html};
use paapeos_core::presentation::icons::ROW_ICONS;
use paapeos_core::service::Capability;

/// An app's icon.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Icon {
    /// A logo of the collection, by file stem.
    Logo(&'static str),
    /// A glyph of the shell, by name (unknown names are drawn neutral).
    Glyph(String),
}

/// The logos: file stem, and the names that find it. The plate of each has its
/// colours in `shell.css`, as `t-<stem>`.
const LOGOS: [(&str, &[&str]); 23] = [
    ("alertmanager", &["alertmanager"]),
    ("bazarr", &["bazarr"]),
    ("cert-manager", &["certmanager"]),
    ("debian-linux", &["debian"]),
    ("docker", &["docker"]),
    ("flaresolverr", &["flaresolverr"]),
    ("forgejo", &["forgejo", "gitea"]),
    ("gatus", &["gatus"]),
    ("github", &["github"]),
    ("grafana", &["grafana"]),
    ("hermes", &["hermes"]),
    ("kavita", &["kavita"]),
    ("kubernetes", &["kubernetes", "k8s"]),
    ("longhorn", &["longhorn"]),
    ("plex", &["plex"]),
    ("prometheus", &["prometheus"]),
    ("prowlarr", &["prowlarr"]),
    ("qbittorrent", &["qbittorrent"]),
    ("radarr", &["radarr"]),
    ("seerr", &["seerr", "overseerr", "jellyseerr"]),
    ("sonarr", &["sonarr"]),
    ("traefik-proxy", &["traefik", "traefikproxy"]),
    ("vaultwarden", &["vaultwarden", "bitwarden"]),
];

/// The SVG of a logo, by file stem.
pub(crate) fn logo_file(stem: &str) -> Option<&'static str> {
    Some(match stem {
        "alertmanager" => include_str!("../../assets/shell/logos/alertmanager.svg"),
        "bazarr" => include_str!("../../assets/shell/logos/bazarr.svg"),
        "cert-manager" => include_str!("../../assets/shell/logos/cert-manager.svg"),
        "debian-linux" => include_str!("../../assets/shell/logos/debian-linux.svg"),
        "docker" => include_str!("../../assets/shell/logos/docker.svg"),
        "flaresolverr" => include_str!("../../assets/shell/logos/flaresolverr.svg"),
        "forgejo" => include_str!("../../assets/shell/logos/forgejo.svg"),
        "gatus" => include_str!("../../assets/shell/logos/gatus.svg"),
        "github" => include_str!("../../assets/shell/logos/github.svg"),
        "grafana" => include_str!("../../assets/shell/logos/grafana.svg"),
        "hermes" => include_str!("../../assets/shell/logos/hermes.svg"),
        "kavita" => include_str!("../../assets/shell/logos/kavita.svg"),
        "kubernetes" => include_str!("../../assets/shell/logos/kubernetes.svg"),
        "longhorn" => include_str!("../../assets/shell/logos/longhorn.svg"),
        "plex" => include_str!("../../assets/shell/logos/plex.svg"),
        "prometheus" => include_str!("../../assets/shell/logos/prometheus.svg"),
        "prowlarr" => include_str!("../../assets/shell/logos/prowlarr.svg"),
        "qbittorrent" => include_str!("../../assets/shell/logos/qbittorrent.svg"),
        "radarr" => include_str!("../../assets/shell/logos/radarr.svg"),
        "seerr" => include_str!("../../assets/shell/logos/seerr.svg"),
        "sonarr" => include_str!("../../assets/shell/logos/sonarr.svg"),
        "traefik-proxy" => include_str!("../../assets/shell/logos/traefik-proxy.svg"),
        "vaultwarden" => include_str!("../../assets/shell/logos/vaultwarden.svg"),
        _ => return None,
    })
}

fn normal(text: &str) -> String {
    text.chars()
        .filter(char::is_ascii_alphanumeric)
        .flat_map(|c| c.to_lowercase())
        .collect()
}

fn logo_for(names: &[&str]) -> Option<&'static str> {
    names.iter().map(|n| normal(n)).find_map(|n| {
        LOGOS
            .iter()
            .find(|(_, aliases)| aliases.contains(&n.as_str()))
            .map(|(stem, _)| *stem)
    })
}

/// Each name that finds a logo, and its file stem: for the rows the page
/// draws itself.
pub(crate) fn logos() -> std::collections::BTreeMap<&'static str, &'static str> {
    let all = LOGOS.iter();
    all.flat_map(|(stem, names)| names.iter().map(|name| (*name, *stem)))
        .collect()
}

/// The logo of the program `name`, by file stem.
pub(crate) fn logo_of(name: &str) -> Option<&'static str> {
    logo_for(&[name])
}

/// A service's icon: the logo its id, name or adapter names, else the
/// glyph of what it does (its first capability that has one), else the
/// neutral app glyph. A product's own mark is never drawn from memory:
/// only a logo of the collection is a logo.
pub(crate) fn for_service(
    id: &str,
    name: &str,
    adapter: &str,
    capabilities: &[Capability],
) -> Icon {
    logo_for(&[id, name, adapter]).map_or_else(
        || {
            Icon::Glyph(
                capabilities
                    .iter()
                    .find_map(|c| capability_glyph(*c))
                    .unwrap_or("app")
                    .into(),
            )
        },
        Icon::Logo,
    )
}

/// The glyph of what a service does, by capability.
fn capability_glyph(capability: Capability) -> Option<&'static str> {
    Some(match capability {
        Capability::Machines | Capability::Cluster => "infra",
        Capability::Alerts | Capability::Checks => "monitoring",
        Capability::Volumes => "storage",
        Capability::Packages => "packages",
        Capability::Models => "ml",
        Capability::Vault => "vault",
        Capability::Code => "code",
        Capability::Media
        | Capability::Downloads
        | Capability::Wanted
        | Capability::Requests
        | Capability::Indexers
        | Capability::Subtitles
        | Capability::VideoLinks => "media",
        Capability::Finance => "finance",
        Capability::Fitness => "health",
        Capability::Reading => "library",
        Capability::News => "news",
        Capability::Home => "smart-home",
        Capability::Messages => "messages",
        Capability::Games | Capability::GamingComputers | Capability::Consoles => "games",
        Capability::Projects => "projects",
        Capability::Photos => "photos",
        Capability::Images => "studio",
        Capability::Files => "files",
        Capability::DnsFilter | Capability::Firewall | Capability::Certificates => "security",
        Capability::Access | Capability::Routes => "network",
        Capability::Bandwidth | Capability::SpeedTests => "networking",
        _ => return None,
    })
}

/// A web app's icon: the logo its name names, else the neutral app glyph.
pub(crate) fn for_name(name: &str) -> Icon {
    logo_for(&[name]).map_or_else(|| Icon::Glyph("app".into()), Icon::Logo)
}

/// An installed app's icon: a logo its name names, else the glyph its
/// manifest names.
pub(crate) fn for_installed(icon: &str, name: &str) -> Icon {
    logo_for(&[name]).map_or_else(|| Icon::Glyph(icon.to_string()), Icon::Logo)
}

/// The canonical glyph of an icon name, and its inside on a 24 × 24 grid.
/// Classes: `a` translucent back, `b` solid front, `s` translucent line,
/// `k` solid line, `g` the tile's darker colour.
pub(crate) fn glyph(name: &str) -> (&'static str, &'static str) {
    let canonical = match name {
        "wallet" | "money" | "finances" => "finance",
        "heart" | "fitness" => "health",
        "chat" | "message" | "mail" => "messages",
        "home" | "house" | "smarthome" | "smart_home" => "smart-home",
        "books" | "book" | "reading" => "library",
        "newspaper" | "feed" | "rss" => "news",
        "game" | "gamepad" | "gaming" => "games",
        "school" | "education" | "learning" | "graduation" => "study",
        "folder" | "file" | "documents" | "drive" => "files",
        "machines" | "server" => "infra",
        "models" => "ml",
        "apps" => "launcher",
        "lock" | "passwords" => "vault",
        "palette" | "art" | "paint" | "create" | "creative" => "studio",
        "users" | "person" | "household" | "family" => "people",
        "clock" | "time" | "log" => "history",
        "display" | "window" | "screen" => "interface",
        "project" | "roadmap" | "milestone" | "milestones" => "projects",
        "update" | "upgrade" | "upgrades" | "patch" => "updates",
        "photo" | "picture" | "pictures" | "gallery" | "camera" => "photos",
        "cart" | "shop" | "store" | "bag" => "shopping",
        "package" | "box" => "packages",
        "goal" | "goals" => "target",
        "kanban" => "board",
        "play" | "titles" | "film" | "films" | "movie" | "movies" => "play",
        other => other,
    };
    let inside = match canonical {
        "media" => {
            r#"<rect class="a" x="3" y="5" width="18" height="14" rx="3"/><path class="b" d="M10 8.6v6.8a.6.6 0 0 0 .92.5l5.3-3.4a.6.6 0 0 0 0-1l-5.3-3.4a.6.6 0 0 0-.92.5z"/>"#
        }
        "code" => {
            r#"<rect class="a" x="2.8" y="4" width="18.4" height="16" rx="3"/><path class="k" d="m9 9-3 3 3 3M15 9l3 3-3 3"/>"#
        }
        "agents" => {
            r#"<rect class="a" x="4" y="7.5" width="16" height="12.5" rx="3.5"/><circle class="b" cx="9.3" cy="13.6" r="1.7"/><circle class="b" cx="14.7" cy="13.6" r="1.7"/><path class="k" d="M12 7.5V5"/><circle class="b" cx="12" cy="3.8" r="1.6"/>"#
        }
        "infra" => {
            r#"<rect class="a" x="3.4" y="3.8" width="17.2" height="7.4" rx="2.5"/><rect class="b" x="3.4" y="12.8" width="17.2" height="7.4" rx="2.5"/><circle class="g" cx="7.3" cy="16.5" r="1.25"/><circle class="g" cx="11" cy="16.5" r="1.25"/>"#
        }
        "pool" => {
            r#"<rect class="a" x="3" y="3.4" width="7.6" height="6" rx="2"/><rect class="a" x="13.4" y="3.4" width="7.6" height="6" rx="2"/><rect class="b" x="8.2" y="14.6" width="7.6" height="6" rx="2"/><path class="s" d="M6.8 9.4v2.6h10.4V9.4M12 12v2.6"/>"#
        }
        "storage" => {
            r#"<path class="a" d="M4.4 7v10c0 2 3.4 3.5 7.6 3.5s7.6-1.5 7.6-3.5V7z"/><ellipse class="b" cx="12" cy="7" rx="7.6" ry="3.5"/>"#
        }
        "network" => {
            r#"<path class="s" d="M12 6.2 5.8 17.6h12.4z"/><circle class="b" cx="12" cy="6.2" r="3.1"/><circle class="b" cx="5.8" cy="17.6" r="3.1"/><circle class="b" cx="18.2" cy="17.6" r="3.1"/>"#
        }
        "networking" => {
            r#"<path class="a" d="M3 13h4l2.5-6 4.5 11 2.5-5h4v7H3z"/><path class="k" d="M3 13h4l2.5-6 4.5 11 2.5-5h4"/><path class="s" d="M3 4h18"/>"#
        }
        "security" => {
            r#"<path class="a" d="M12 2.8 4.5 5.6v5.8c0 4.6 3.1 8.5 7.5 9.8 4.4-1.3 7.5-5.2 7.5-9.8V5.6z"/><path class="k" d="m8.8 12 2.2 2.2 4.2-4.4"/>"#
        }
        "monitoring" => r#"<path class="k" d="M3.4 12.6h3.8l2.4-6 4.6 11 2.4-5h4"/>"#,
        "ml" => {
            r#"<path class="s" d="M9.4 3.8h5.2M10.4 4v5.6l-5.2 8.3a1.7 1.7 0 0 0 1.4 2.5h10.8a1.7 1.7 0 0 0 1.4-2.5l-5.2-8.3V4"/><path class="b" d="M8.3 14.6h7.4l2 3.3a.7.7 0 0 1-.6 1.1H6.9a.7.7 0 0 1-.6-1.1z"/>"#
        }
        "vault" => {
            r#"<rect class="b" x="4.4" y="10.4" width="15.2" height="10.2" rx="2.6"/><path class="s" d="M8 10.4V7.6a4 4 0 0 1 8 0v2.8"/><circle class="g" cx="12" cy="15.4" r="1.6"/>"#
        }
        "services" => {
            r#"<rect class="b" x="3.4" y="3.4" width="7.6" height="7.6" rx="2.3"/><rect class="a" x="13" y="3.4" width="7.6" height="7.6" rx="2.3"/><rect class="a" x="3.4" y="13" width="7.6" height="7.6" rx="2.3"/><circle class="k" cx="16" cy="16" r="3.4"/><path class="k" d="m18.6 18.6 2.4 2.4"/>"#
        }
        "settings" => {
            r#"<path class="s" d="M3.6 8.2h16.8M3.6 15.8h16.8"/><circle class="b" cx="15.2" cy="8.2" r="3.2"/><circle class="b" cx="8.8" cy="15.8" r="3.2"/>"#
        }
        "overview" => {
            r#"<path class="a" d="M3.5 11 12 3.8l8.5 7.2V20a1 1 0 0 1-1 1h-15a1 1 0 0 1-1-1z"/><path class="k" d="m8.4 14.3 2.5 2.5 4.7-5"/>"#
        }
        "group" => {
            r#"<rect class="b" x="4" y="4" width="7" height="7" rx="2.2"/><rect class="a" x="13" y="4" width="7" height="7" rx="2.2"/><rect class="a" x="4" y="13" width="7" height="7" rx="2.2"/><rect class="b" x="13" y="13" width="7" height="7" rx="2.2"/>"#
        }
        "finance" => {
            r#"<rect class="a" x="3" y="5.5" width="18" height="14" rx="3"/><path class="b" d="M14 10.5h7v5h-7a2.5 2.5 0 0 1 0-5z"/><path class="s" d="M5.5 5.5 15 3l1 2.5"/>"#
        }
        "health" => {
            r#"<path class="a" d="M12 20.3S3.5 15.2 3.5 9.2A4.6 4.6 0 0 1 12 6.6a4.6 4.6 0 0 1 8.5 2.6c0 6-8.5 11.1-8.5 11.1z"/><path class="k" d="M6 12h3l1.5-3 3 6 1.5-3h3"/>"#
        }
        "messages" => {
            r#"<path class="a" d="M4 5.5h16a1.5 1.5 0 0 1 1.5 1.5v9a1.5 1.5 0 0 1-1.5 1.5H10l-4.5 3.5v-3.5H4A1.5 1.5 0 0 1 2.5 16V7A1.5 1.5 0 0 1 4 5.5z"/><path class="k" d="M7.5 10h9M7.5 13.5h5.5"/>"#
        }
        "smart-home" => {
            r#"<path class="a" d="M3.5 11 12 3.8l8.5 7.2V20a1 1 0 0 1-1 1h-15a1 1 0 0 1-1-1z"/><path class="b" d="M12 10.6a3.3 3.3 0 0 0-1.6 6.2V18h3.2v-1.2a3.3 3.3 0 0 0-1.6-6.2z"/>"#
        }
        "library" => {
            r#"<path class="a" d="M3.5 5.5c2.8-.9 5.6-.6 8.5 1v13.4c-2.9-1.6-5.7-1.9-8.5-1z"/><path class="b" d="M20.5 5.5c-2.8-.9-5.6-.6-8.5 1v13.4c2.9-1.6 5.7-1.9 8.5-1z"/>"#
        }
        "news" => {
            r#"<rect class="a" x="3" y="4" width="15" height="16" rx="2.5"/><path class="b" d="M18 8h2.2a.8.8 0 0 1 .8.8v9.2a2 2 0 0 1-4 0V8z"/><path class="k" d="M6.5 8.5h8M6.5 12h8M6.5 15.5h5"/>"#
        }
        "games" => {
            r#"<path class="a" d="M7 7h10a5 5 0 0 1 4.9 6l-.8 3.9a2.4 2.4 0 0 1-4 1.2L14.6 16H9.4l-2.5 2.1a2.4 2.4 0 0 1-4-1.2L2.1 13A5 5 0 0 1 7 7z"/><path class="k" d="M7.5 10.3v3.4M5.8 12h3.4"/><circle class="b" cx="15.6" cy="10.8" r="1.2"/><circle class="b" cx="17.8" cy="13" r="1.2"/>"#
        }
        "study" => {
            r#"<path class="b" d="M12 4 1.8 9 12 14l10.2-5z"/><path class="a" d="M6 11.2v4.6c0 1.6 2.7 3 6 3s6-1.4 6-3v-4.6L12 14z"/><path class="s" d="M21 9.5v5.5"/>"#
        }
        "files" => {
            r#"<path class="a" d="M3 7.5A2.5 2.5 0 0 1 5.5 5h4l2 2h7A2.5 2.5 0 0 1 21 9.5v8a2.5 2.5 0 0 1-2.5 2.5h-13A2.5 2.5 0 0 1 3 17.5z"/><path class="b" d="M3 10.5h18v7a2.5 2.5 0 0 1-2.5 2.5h-13A2.5 2.5 0 0 1 3 17.5z"/>"#
        }
        "studio" => {
            r#"<path class="a" d="M12 3a9 9 0 0 0 0 18c1.4 0 2.1-.9 2.1-1.9 0-1.3-1-1.6-1-2.6 0-.9.7-1.5 1.6-1.5H17a4 4 0 0 0 4-4C21 6.6 17 3 12 3z"/><circle class="b" cx="7.4" cy="11.4" r="1.7"/><circle class="b" cx="10.2" cy="7.2" r="1.7"/><circle class="b" cx="15.2" cy="7.4" r="1.7"/>"#
        }
        "people" => {
            r#"<circle class="a" cx="16.6" cy="8.2" r="3"/><path class="a" d="M13.4 19.6a4.4 4.4 0 0 1 8.2-2.2v2.2z"/><circle class="b" cx="9" cy="8.4" r="3.6"/><path class="b" d="M2.6 20.2a6.4 6.4 0 0 1 12.8 0z"/>"#
        }
        "history" => {
            r#"<circle class="a" cx="12" cy="12" r="8.8"/><path class="k" d="M12 7.4V12l3.2 2.2"/>"#
        }
        "interface" => {
            r#"<rect class="a" x="3" y="4.5" width="18" height="15" rx="3"/><path class="b" d="M6 4.5h12a3 3 0 0 1 3 3v1.6H3V7.5a3 3 0 0 1 3-3z"/><path class="k" d="M7 13h7M7 16.2h4.4"/>"#
        }
        "projects" => {
            r#"<rect class="a" x="3" y="4" width="18" height="16" rx="3"/><path class="k" d="M7 9h6M7 15h3"/><circle class="b" cx="16.4" cy="9" r="1.9"/><circle class="b" cx="13.4" cy="15" r="1.9"/>"#
        }
        "updates" => {
            r#"<circle class="a" cx="12" cy="12" r="9"/><path class="k" d="M12 7.2v8.2M8.4 11.8 12 15.4l3.6-3.6"/>"#
        }
        "photos" => {
            r#"<rect class="a" x="3" y="4.5" width="18" height="15" rx="3"/><path class="b" d="m3 17 5.2-5.6a1.2 1.2 0 0 1 1.8 0L14 16l2.2-2.2a1.2 1.2 0 0 1 1.7 0L21 17v.5a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z"/><circle class="b" cx="16" cy="9" r="1.8"/>"#
        }
        "launcher" => {
            r#"<circle class="b" cx="6" cy="6" r="2"/><circle class="b" cx="12" cy="6" r="2"/><circle class="b" cx="18" cy="6" r="2"/><circle class="b" cx="6" cy="12" r="2"/><circle class="b" cx="12" cy="12" r="2"/><circle class="b" cx="18" cy="12" r="2"/><circle class="b" cx="6" cy="18" r="2"/><circle class="b" cx="12" cy="18" r="2"/><circle class="b" cx="18" cy="18" r="2"/>"#
        }
        "shopping" => {
            r#"<path class="a" d="M4.6 8.4h14.8l.9 9.6a2.2 2.2 0 0 1-2.2 2.4H5.9A2.2 2.2 0 0 1 3.7 18z"/><path class="k" d="M8.4 11.4v-4a3.6 3.6 0 0 1 7.2 0v4"/>"#
        }
        "packages" => {
            r#"<path class="a" d="m12 3 8.4 4.2v9.6L12 21l-8.4-4.2V7.2z"/><path class="k" d="m3.6 7.2 8.4 4.2 8.4-4.2M12 11.4V21"/>"#
        }
        // A board of tasks: columns of cards, one of them on its way.
        "board" => {
            r#"<rect class="a" x="3" y="3.6" width="8.2" height="4.8" rx="1.6"/><rect class="b" x="3" y="9.6" width="8.2" height="4.8" rx="1.6"/><rect class="a" x="3" y="15.6" width="8.2" height="4.8" rx="1.6"/><rect class="a" x="12.8" y="3.6" width="8.2" height="6.4" rx="1.8"/><rect class="b" x="12.8" y="12.8" width="8.2" height="6.4" rx="1.8" transform="rotate(9 16.9 16)"/>"#
        }
        // What a row of an app is about (ADR 87).
        "calendar" => {
            r#"<rect class="a" x="3.4" y="5" width="17.2" height="15.6" rx="3"/><path class="b" d="M6.4 5h11.2a3 3 0 0 1 3 3v1.8H3.4V8a3 3 0 0 1 3-3z"/><path class="k" d="M8 3.4v3M16 3.4v3M8 14.6h3.4"/>"#
        }
        "language" => {
            r#"<path class="a" d="M4.5 3.6h15A1.5 1.5 0 0 1 21 5.1v10a1.5 1.5 0 0 1-1.5 1.5H11l-4.5 3.8v-3.8h-2A1.5 1.5 0 0 1 3 15.1v-10a1.5 1.5 0 0 1 1.5-1.5z"/><path class="k" d="m8.4 13.2 3.6-7 3.6 7M9.6 11h4.8"/>"#
        }
        "meal" => {
            r#"<circle class="a" cx="13.4" cy="12.4" r="7.6"/><circle class="b" cx="13.4" cy="12.4" r="3.6"/><path class="k" d="M3.6 4v4.2M3.6 20.4V8.2"/>"#
        }
        "pulse" => {
            r#"<rect class="a" x="2.8" y="4.5" width="18.4" height="15" rx="3.5"/><path class="k" d="M5.6 12.4h3l1.8-4 3.2 7.6 1.9-3.6h2.9"/>"#
        }
        "ruler" => {
            r#"<rect class="a" x="2.6" y="7.4" width="18.8" height="9.2" rx="2.2"/><path class="k" d="M6.6 7.8v3M10.2 7.8v4.6M13.8 7.8v3M17.4 7.8v4.6"/>"#
        }
        "scale" => {
            r#"<rect class="a" x="3.4" y="3.8" width="17.2" height="16.4" rx="3.6"/><path class="b" d="M7 11.4a5 5 0 0 1 10 0z"/><path class="g" d="m11.4 11.4 1.9-3.3.9.5-1.3 2.8z"/>"#
        }
        "sleep" => {
            r#"<path class="b" d="M18.6 15.6A8 8 0 0 1 8.9 5a8 8 0 1 0 9.7 10.6z"/><path class="s" d="M14.6 4.6h5l-5 5.4h5"/>"#
        }
        "target" => {
            r#"<circle class="a" cx="12" cy="12" r="9"/><circle class="s" cx="12" cy="12" r="5.4"/><circle class="b" cx="12" cy="12" r="2.4"/>"#
        }
        "tool" => {
            r#"<path class="a" d="m10.7 10.3 3 3-6.3 6.5a2.1 2.1 0 0 1-3-3z"/><path class="b" d="M20.5 7.2a5 5 0 0 1-6.9 5.7 5 5 0 0 1 3.3-9.3l-2.7 2.9.5 2.7 2.7.5z"/>"#
        }
        "training" => {
            r#"<rect class="a" x="2.2" y="8.8" width="3.2" height="6.4" rx="1.3"/><rect class="a" x="18.6" y="8.8" width="3.2" height="6.4" rx="1.3"/><rect class="b" x="5.4" y="6.4" width="3.6" height="11.2" rx="1.5"/><rect class="b" x="15" y="6.4" width="3.6" height="11.2" rx="1.5"/><path class="k" d="M9 12h6"/>"#
        }
        // The requests of films and series, in the colours of the media.
        "requests" => {
            r#"<rect class="a" x="3" y="5" width="18" height="14" rx="3"/><path class="k" d="M12 8v7M9 12.4l3 3 3-3"/>"#
        }
        "play" => {
            r#"<circle class="a" cx="12" cy="12" r="9"/><path class="b" d="M10 8.2v7.6a.5.5 0 0 0 .76.43l5.9-3.8a.5.5 0 0 0 0-.86l-5.9-3.8A.5.5 0 0 0 10 8.2z"/>"#
        }
        "search" => {
            r#"<path class="k" d="M10.6 4.6a6 6 0 1 0 0 12 6 6 0 0 0 0-12zM15.2 15.2l4.6 4.6"/>"#
        }
        "sign-out" => {
            r#"<rect class="a" x="11" y="3.6" width="9.4" height="16.8" rx="2.6"/><path class="k" d="M10.4 8 6.2 12l4.2 4M6.4 12h9"/>"#
        }
        "app" => {
            r#"<rect class="a" x="4" y="4" width="16" height="16" rx="4"/><circle class="b" cx="12" cy="12" r="3.4"/>"#
        }
        _ => {
            return (
                "neutral",
                r#"<circle class="a" cx="12" cy="12" r="8.5"/><circle class="b" cx="12" cy="12" r="3.2"/>"#,
            )
        }
    };
    let canonical: &'static str = match canonical {
        "media" | "requests" => "media",
        "play" => "play",
        "code" => "code",
        "agents" => "agents",
        "infra" => "infra",
        "pool" => "pool",
        "storage" => "storage",
        "network" => "network",
        "networking" => "networking",
        "security" => "security",
        "monitoring" => "monitoring",
        "ml" => "ml",
        "vault" => "vault",
        "services" => "services",
        "settings" => "settings",
        "overview" => "overview",
        "group" => "group",
        "finance" => "finance",
        "health" => "health",
        "messages" => "messages",
        "smart-home" => "smart-home",
        "library" => "library",
        "news" => "news",
        "games" => "games",
        "study" => "study",
        "files" => "files",
        "studio" => "studio",
        "people" => "people",
        "history" => "history",
        "interface" => "interface",
        "projects" => "projects",
        "updates" => "updates",
        "photos" => "photos",
        "board" => "board",
        "calendar" => "calendar",
        "language" => "language",
        "meal" => "meal",
        "pulse" => "pulse",
        "ruler" => "ruler",
        "scale" => "scale",
        "sleep" => "sleep",
        "target" => "target",
        "tool" => "tool",
        "training" => "training",
        "shopping" => "shopping",
        "packages" => "packages",
        "launcher" => "launcher",
        "search" => "search",
        "sign-out" => "sign-out",
        _ => "app",
    };
    (canonical, inside)
}

/// Every icon a row may name ([`ROW_ICONS`]) and the neutral shape, in one
/// drawing the shell reads once: a `symbol` each, whose class is the tile's.
/// One without a drawing has that of the name in its class.
pub(crate) fn sheet() -> &'static str {
    static SHEET: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| {
        let mut out = String::from("<svg xmlns=\"http://www.w3.org/2000/svg\">");
        for name in ROW_ICONS.into_iter().chain(["neutral"]) {
            let (canonical, inside) = glyph(name);
            let own = canonical == name || glyph(canonical).1 != inside;
            let inside = if own { inside } else { "" };
            out.push_str(&format!(
                "<symbol id=\"{name}\" class=\"{canonical}\">{inside}</symbol>"
            ));
        }
        out.push_str("</svg>");
        out
    });
    &SHEET
}

/// An app's icon: a plate of glass, and on it a logo, a figure of the family
/// or a glyph.
pub(crate) fn tile(icon: &Icon) -> Html {
    match icon {
        Icon::Logo(stem) => html! {
            span class={ "ic logo t-" (stem) } {
                img src={ "/shell/logos/" (stem) ".svg" } alt="" draggable="false";
            }
        },
        Icon::Glyph(name) => {
            let (canonical, inside) = glyph(name);
            // A name with a drawing of its own, in the colours of another
            // ("requests"), keeps its own.
            let own = glyph(canonical).1 == inside;
            let figure = family::figure(canonical).filter(|_| own);
            html! {
                span class={ "ic sys g-" (canonical) } {
                    @if let Some(figure) = figure {
                        svg class="fg" viewBox="0 0 64 64" aria-hidden="true" { (Html::from_already_escaped_const(figure)) }
                    } @else {
                        svg viewBox="0 0 24 24" aria-hidden="true" { (Html::from_already_escaped_const(inside)) }
                    }
                }
            }
        }
    }
}

/// The icon of what is called `name`: its own, or, for one that has neither a
/// logo nor a figure of what it does, its first letter on a plate of one of
/// eight colours. Two such things are then not the same grey square.
pub(crate) fn tile_of(icon: &Icon, name: &str) -> Html {
    let bare = matches!(icon, Icon::Glyph(named) if matches!(glyph(named).0, "app" | "neutral"));
    let letter = name.chars().find(|letter| letter.is_alphanumeric());
    let (true, Some(letter)) = (bare, letter) else {
        return tile(icon);
    };
    // The same name has the same plate on every screen.
    let plate = name.bytes().fold(0u32, |sum, byte| {
        sum.wrapping_mul(31).wrapping_add(u32::from(byte))
    }) % 8;
    html! {
        span class={ "ic sys g-app mono m" (plate) } {
            b aria-hidden="true" { (letter.to_uppercase().to_string()) }
        }
    }
}

/// A line icon of the interface (bar, menus, windows), 24 × 24.
pub(crate) fn line(name: &str) -> Html {
    let inside = match name {
        "mark" => r#"<path d="M7 4.6v15"/><circle cx="13.3" cy="10.3" r="5.7"/>"#,
        "search" => r#"<circle cx="10.5" cy="10.5" r="6.4"/><path d="m15.4 15.4 4.6 4.6"/>"#,
        "bell" => {
            r#"<path d="M6.2 16.6V11a5.8 5.8 0 0 1 11.6 0v5.6l1.6 2H4.6z"/><path d="M10 20.6a2.2 2.2 0 0 0 4 0"/>"#
        }
        "chev" => r#"<path d="m9 5 7 7-7 7"/>"#,
        "shield" => r#"<path d="M12 3.5 5 6v5.5c0 4.3 2.8 7.3 7 9 4.2-1.7 7-4.7 7-9V6z"/>"#,
        "shield-on" => {
            r#"<path d="M12 3.5 5 6v5.5c0 4.3 2.8 7.3 7 9 4.2-1.7 7-4.7 7-9V6z"/><path d="m9 11.8 2.2 2.2 4-4.2"/>"#
        }
        "back" => r#"<path d="m15 5-7 7 7 7"/>"#,
        "up" => r#"<path d="m5 15 7-7 7 7"/>"#,
        "down" => r#"<path d="m5 9 7 7 7-7"/>"#,
        "x" => r#"<path d="M6 6l12 12M18 6 6 18"/>"#,
        "minus" => r#"<path d="M5 12h14"/>"#,
        "check" => r#"<path d="m5 12.5 4.5 4.5L19 7.5"/>"#,
        "moon" => r#"<path d="M19.5 14.2A8 8 0 0 1 9.8 4.5a8 8 0 1 0 9.7 9.7z"/>"#,
        "pen" => {
            r#"<path d="M4.5 19.5l.9-4.2L16.2 4.5a2.1 2.1 0 0 1 3 3L8.4 18.3z"/><path d="m14.2 6.5 3 3"/>"#
        }
        "person" => r#"<circle cx="12" cy="8" r="3.8"/><path d="M4.8 20a7.2 7.2 0 0 1 14.4 0"/>"#,
        "server" => {
            r#"<rect x="4" y="4.5" width="16" height="6" rx="2"/><rect x="4" y="13.5" width="16" height="6" rx="2"/>"#
        }
        "grid" => {
            r#"<rect x="4" y="4" width="6.5" height="6.5" rx="1.6"/><rect x="13.5" y="4" width="6.5" height="6.5" rx="1.6"/><rect x="4" y="13.5" width="6.5" height="6.5" rx="1.6"/><rect x="13.5" y="13.5" width="6.5" height="6.5" rx="1.6"/>"#
        }
        "list" => {
            r#"<path d="M8.5 6.5h11M8.5 12h11M8.5 17.5h11"/><circle cx="4.6" cy="6.5" r=".9"/><circle cx="4.6" cy="12" r=".9"/><circle cx="4.6" cy="17.5" r=".9"/>"#
        }
        "out" => {
            r#"<path d="M14 4.5h4.5a1.5 1.5 0 0 1 1.5 1.5v12a1.5 1.5 0 0 1-1.5 1.5H14M10 16.5 5.5 12 10 7.5M5.5 12h10"/>"#
        }
        "arrow" => {
            r#"<path d="M14 5h5v5M19 5l-8 8M10 6H6.5A1.5 1.5 0 0 0 5 7.5v10A1.5 1.5 0 0 0 6.5 19h10a1.5 1.5 0 0 0 1.5-1.5V14"/>"#
        }
        "plus" => r#"<path d="M12 5v14M5 12h14"/>"#,
        "add-person" => {
            r#"<circle cx="10" cy="8" r="4"/><path d="M2.5 20.5c.8-4 3.6-6 7.5-6 1.6 0 3 .3 4.2 1M19 14v6M16 17h6"/>"#
        }
        "phone" => r#"<rect x="7" y="2.5" width="10" height="19" rx="2.2"/><path d="M11 18.3h2"/>"#,
        "screen" => {
            r#"<rect x="3" y="4" width="18" height="12" rx="1.6"/><path d="M8.5 20.5h7M12 16v4.5"/>"#
        }
        "alert" => r#"<path d="M12 4 2.8 19.5h18.4ZM12 10v4.5M12 17.3v.2"/>"#,
        "share" => {
            r#"<path d="M12 15V4m-4 4 4-4 4 4M5 13v6a1.5 1.5 0 0 0 1.5 1.5h11A1.5 1.5 0 0 0 19 19v-6"/>"#
        }
        "copy" => {
            r#"<rect x="8" y="8" width="12" height="12" rx="2"/><path d="M4 15V5a1 1 0 0 1 1-1h10"/>"#
        }
        "sun" => {
            r#"<circle cx="12" cy="12" r="4"/><path d="M12 2.8v2M12 19.2v2M2.8 12h2M19.2 12h2M5.5 5.5l1.4 1.4M17.1 17.1l1.4 1.4M5.5 18.5l1.4-1.4M17.1 6.9l1.4-1.4"/>"#
        }
        "sliders" => {
            r#"<path d="M4 8h16M4 16h16"/><circle cx="15" cy="8" r="2.4" fill="currentColor"/><circle cx="9" cy="16" r="2.4" fill="currentColor"/>"#
        }
        _ => r#"<circle cx="12" cy="12" r="3"/>"#,
    };
    html! {
        svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2"
            stroke-linecap="round" stroke-linejoin="round" aria-hidden="true" { (Html::from_already_escaped_const(inside)) }
    }
}

/// The health indicator of the bar: a neutral ring with a check when all
/// is well, an amber disc with `!` for attention, a red disc with `×` when
/// something stopped, an empty grey ring when nothing is known. Shape and
/// colour, never colour alone.
pub(crate) fn health(state: &str) -> Html {
    let inside = match state {
        "degraded" => {
            r#"<circle class="hw" cx="12" cy="12" r="10"/><path class="hi" d="M12 6.6v6.4"/><circle class="hd" cx="12" cy="17" r="1.6"/>"#
        }
        "down" => {
            r#"<circle class="hx" cx="12" cy="12" r="10"/><path class="hi" d="m8.6 8.6 6.8 6.8M15.4 8.6l-6.8 6.8"/>"#
        }
        "unknown" => r#"<circle class="hn" cx="12" cy="12" r="8.4"/>"#,
        _ => {
            r#"<circle class="ho" cx="12" cy="12" r="8.4"/><path class="ho" d="m8.4 12.3 2.5 2.5 4.7-5"/>"#
        }
    };
    html! { svg class="hg" viewBox="0 0 24 24" aria-hidden="true" { (Html::from_already_escaped_const(inside)) } }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn real_apps_get_their_logo_and_others_a_glyph() {
        assert_eq!(
            for_service("media-1", "Films", "plex", &[Capability::Media]),
            Icon::Logo("plex")
        );
        assert_eq!(
            for_service("sonarr", "Sonarr", "arr", &[]),
            Icon::Logo("sonarr")
        );
        assert_eq!(for_name("Traefik"), Icon::Logo("traefik-proxy"));
        assert_eq!(for_name("My wiki"), Icon::Glyph("app".into()));
        assert_eq!(
            for_installed("wallet", "Budget"),
            Icon::Glyph("wallet".into())
        );
        for (stem, _) in LOGOS {
            let svg = logo_file(stem).expect(stem);
            assert!(svg.starts_with("<svg") && !svg.to_lowercase().contains("<script"));
        }
    }

    #[test]
    fn the_sections_to_come_have_their_glyphs() {
        for name in [
            "finance",
            "wallet",
            "health",
            "messages",
            "smart-home",
            "home",
            "library",
            "news",
            "games",
            "study",
            "files",
            "folder",
            "palette",
            "studio",
            "chat",
            "apps",
            "network",
            "media",
            "code",
        ] {
            assert_ne!(glyph(name).0, "neutral", "{name}");
        }
        for module in paapeos_core::model::Module::ALL {
            assert_ne!(glyph(module.slug()).0, "neutral", "{}", module.slug());
        }
        // A name the shell does not know is a neutral shape, never markup.
        let (name, inside) = glyph("<script>alert(1)</script>");
        assert_eq!(name, "neutral");
        assert!(!inside.contains("script"));
        assert!(!tile(&Icon::Glyph("\"><img src=x>".into()))
            .into_string()
            .contains("<img"));
    }

    #[test]
    fn the_icon_names_the_documentation_uses_are_drawn() {
        // Every `icon = "..."` the guides and examples write is a glyph of
        // the shell, never the neutral shape.
        let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");
        let mut seen = 0;
        for dir in [
            "docs/how-to",
            "docs/tutorials",
            "docs/reference",
            "examples",
        ] {
            let mut stack = vec![std::path::PathBuf::from(root).join(dir)];
            while let Some(path) = stack.pop() {
                let Ok(entries) = std::fs::read_dir(&path) else {
                    continue;
                };
                for entry in entries.flatten() {
                    let file = entry.path();
                    if file.is_dir() {
                        stack.push(file);
                        continue;
                    }
                    let Ok(text) = std::fs::read_to_string(&file) else {
                        continue;
                    };
                    for line in text.lines() {
                        let Some(name) = line
                            .trim()
                            .strip_prefix("icon = \"")
                            .and_then(|rest| rest.strip_suffix('"'))
                        else {
                            continue;
                        };
                        // An app's own icon file is not a glyph name.
                        if name.contains('.') {
                            continue;
                        }
                        seen += 1;
                        assert_ne!(glyph(name).0, "neutral", "{name} in {}", file.display());
                    }
                }
            }
        }
        assert!(seen > 5, "the guides name icons");
    }

    #[test]
    fn every_icon_a_row_may_name_is_drawn_and_no_other_is() {
        let sheet = sheet();
        for name in ROW_ICONS {
            assert_ne!(glyph(name).0, "neutral", "{name}");
            assert!(sheet.contains(&format!("<symbol id=\"{name}\"")), "{name}");
        }
        for name in ["bed", "neutral", "Sleep", ""] {
            assert_eq!(glyph(name).0, "neutral", "{name}");
        }
        // An alias says whose drawing it has; what has its own keeps it.
        assert!(sheet.contains("<symbol id=\"wallet\" class=\"finance\"></symbol>"));
        assert!(sheet.contains("<symbol id=\"requests\" class=\"media\"><rect"));
        for name in [
            "calendar", "language", "meal", "pulse", "ruler", "scale", "sleep", "target", "tool",
            "training",
        ] {
            assert_eq!(glyph(name).0, name);
        }
    }

    #[test]
    fn each_part_of_the_settings_has_a_glyph_of_its_own() {
        let mut seen = std::collections::BTreeSet::new();
        for name in [
            "studio",
            "group",
            "overview",
            "services",
            "network",
            "security",
            "people",
            "vault",
            "messages",
            "interface",
            "monitoring",
            "history",
        ] {
            let (canonical, inside) = glyph(name);
            assert_eq!(canonical, name);
            assert_ne!(inside, glyph("neutral").1, "{name}");
            assert!(seen.insert(canonical), "{name}");
        }
        assert_eq!(glyph("palette").0, "studio");
    }

    #[test]
    fn no_two_icons_of_the_family_have_one_figure() {
        let style = include_str!("../../assets/shell/shell.css");
        let mut seen = std::collections::BTreeSet::new();
        for module in paapeos_core::model::Module::ALL {
            let figure = family::figure(glyph(module.slug()).0);
            assert!(figure.is_none_or(|one| seen.insert(one)), "{module:?}");
        }
        for name in [
            "finance", "files", "study", "games", "shopping", "target", "board",
        ] {
            let figure = family::figure(name).expect(name);
            assert!(seen.insert(figure), "{name}");
            assert!(style.contains(&format!(".g-{name}{{--g1:")), "{name}");
            assert!(tile(&Icon::Glyph(name.into()))
                .into_string()
                .contains(figure));
        }
        // Drawn apart from the media whose colours it has.
        let requests = tile(&Icon::Glyph("requests".into())).into_string();
        assert!(requests.contains(glyph("requests").1));
        assert_eq!(glyph("titles").0, "play");
        assert_ne!(glyph("play").1, glyph("media").1);
        // A known program has a plate of its own, and none is a bare square.
        for (stem, _) in LOGOS {
            assert!(style.contains(&format!(".t-{stem}{{--g1:")), "{stem}");
        }
    }

    /// An app that is a board of tasks is told from the place Code, whose
    /// terminal it had to borrow, and from Projects.
    #[test]
    fn a_board_of_tasks_has_a_drawing_and_a_plate_of_its_own() {
        let style = include_str!("../../assets/shell/shell.css");
        let plate = |name: &str| {
            let from = style
                .split(&format!(".g-{name}{{"))
                .nth(1)
                .expect("a plate");
            from.split('}').next().map(str::to_owned)
        };
        for other in ["code", "projects", "pool"] {
            assert_ne!(glyph("board").1, glyph(other).1, "{other}");
            assert_ne!(family::figure("board"), family::figure(other), "{other}");
            assert_ne!(plate("board"), plate(other), "{other}");
        }
        assert_eq!(glyph("kanban"), glyph("board"));
        let installed = for_installed("board", "Tasks of the week");
        assert!(tile(&installed).into_string().contains("ic sys g-board"));
    }

    #[test]
    fn projects_and_updates_have_glyphs_of_their_own() {
        assert_eq!(glyph("projects").0, "projects");
        assert_eq!(glyph("updates").0, "updates");
        assert_ne!(glyph("projects").1, glyph("code").1);
        assert_ne!(glyph("updates").1, glyph("infra").1);
    }

    #[test]
    fn what_has_no_drawing_wears_its_letter_and_two_of_them_differ() {
        let bare = Icon::Glyph("app".into());
        let (printer, recipes) = (
            tile_of(&bare, "Printer").into_string(),
            tile_of(&bare, "Recipes").into_string(),
        );
        assert!(printer.contains(">P<") && recipes.contains(">R<"));
        assert_ne!(printer, recipes);
        // The same name is the same icon wherever it stands.
        assert_eq!(printer, tile_of(&bare, "Printer").into_string());
        // One with a logo or a figure of its own keeps it, and so does a name without a letter.
        for (icon, name) in [
            (Icon::Logo("plex"), "Plex"),
            (Icon::Glyph("media".into()), "Films"),
            (bare.clone(), "..."),
        ] {
            assert_eq!(
                tile_of(&icon, name).into_string(),
                tile(&icon).into_string()
            );
        }
    }

    #[test]
    fn a_service_without_a_logo_wears_the_glyph_of_what_it_does() {
        // Every capability has a glyph of its own subject, never the
        // neutral shape nor the bare app glyph.
        for capability in Capability::ALL {
            let name = capability_glyph(capability).expect("a glyph");
            assert!(
                !matches!(glyph(name).0, "neutral" | "app"),
                "{capability:?}"
            );
        }
        assert_eq!(
            for_service("tunnel", "WireGuard", "wg-easy", &[Capability::Access]),
            Icon::Glyph("network".into())
        );
        assert_eq!(
            for_service(
                "house",
                "Home Assistant",
                "home-assistant",
                &[Capability::Home]
            ),
            Icon::Glyph("smart-home".into())
        );
        assert_eq!(
            for_service("web", "Printer", "web", &[]),
            Icon::Glyph("app".into())
        );
    }
}
