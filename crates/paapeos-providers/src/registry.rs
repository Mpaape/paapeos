//! The adapter registry. Every kind of service paapeOS can talk to is one
//! entry in [`ADAPTERS`]; [`build`] turns the configured services into the
//! providers the use cases ask.
//!
//! To support a new kind of service: implement a port from `paapeos-core` in
//! a new file of this crate, then add one entry here. Nothing else changes.

use crate::alertmanager::Alertmanager;
use crate::arr::{Arr, Flavour};
use crate::bazarr::Bazarr;
use crate::comfyui::ComfyUi;
use crate::dns::UdpDns;
use crate::docker::Docker;
use crate::firefly::Firefly;
use crate::forgejo::Forgejo;
use crate::gatus::Gatus;
use crate::gbs_control::{GbsControl, GbsControlOptions};
use crate::home_assistant::HomeAssistant;
use crate::http::{self, HttpSettings};
use crate::immich::Immich;
use crate::jellyfin::Jellyfin;
use crate::kavita::Kavita;
use crate::kubernetes::{Kubernetes, KubernetesSettings};
use crate::libvirt::Libvirt;
use crate::matrix::Matrix;
use crate::miniflux::Miniflux;
use crate::models::{Hangar, Hub, OpenAiCompatible};
use crate::netprobe::NetProber;
use crate::node_list::NodeList;
use crate::plex::Plex;
use crate::probe::HttpProber;
use crate::prometheus::Prometheus;
use crate::prowlarr::Prowlarr;
use crate::proxmox::Proxmox;
use crate::qbittorrent::{Login, QBittorrent};
use crate::romm::Romm;
use crate::seerr::Seerr;
use crate::speedtest_tracker::SpeedTestTracker;
use crate::sunshine::{declared_app, Admin, Sunshine, SunshineOptions};
use crate::truenas::Truenas;
use crate::uptime_kuma::UptimeKuma;
use crate::vaultwarden::Vaultwarden;
use crate::wger::Wger;
use paapeos_core::config::ServiceEntry;
use paapeos_core::exposure::certs::{CertificateIssuer, CertificateRenewer};
use paapeos_core::exposure::enforce::ReachEnforcer;
use paapeos_core::exposure::reach::PublishedRoutes;
use paapeos_core::network::{AccessPath, DnsFilter, Firewall, Source};
use paapeos_core::packages::PackageRepository;
use paapeos_core::ports::{
    AlertProvider, AppProber, BandwidthProvider, CheckProvider, ClusterProvider, CodeProvider,
    DnsClient, DownloadProvider, FinanceProvider, FitnessProvider, IndexerProvider,
    MachineProvider, MediaProvider, ModelProvider, NetworkProber, NewsProvider, Providers,
    ReadingProvider, RequestProvider, Sourced, SpeedTestProvider, SubtitleProvider, VaultProvider,
    VolumeProvider, WantedProvider, WorkloadControl, WorkloadDiagnostics,
};
use paapeos_core::service::{modules_of, Accounts, AdapterInfo, Capability, ServiceInfo, TokenUse};
use reqwest::Client;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

/// What every adapter gets to build itself.
pub struct Build<'a> {
    /// The shared HTTP client (see [`http::client`]).
    pub client: &'a Client,
    /// The `[http]` settings, for adapters that build a client of their own.
    pub http: &'a HttpSettings,
}

/// What one service plugs into paapeOS.
///
/// Each field is one capability; an adapter fills the ones it provides and
/// leaves the rest `None`.
#[derive(Default)]
pub struct Plug {
    /// Machines, file systems, pools and disks.
    pub machines: Option<Arc<dyn MachineProvider>>,
    /// Firing alerts.
    pub alerts: Option<Arc<dyn AlertProvider>>,
    /// Health checks.
    pub checks: Option<Arc<dyn CheckProvider>>,
    /// Cluster nodes, workloads and discovered apps.
    pub cluster: Option<Arc<dyn ClusterProvider>>,
    /// What restarts workloads; comes with the cluster it belongs to.
    pub control: Option<Arc<dyn WorkloadControl>>,
    /// What says why a workload is not running; comes with its source.
    pub diagnostics: Option<Arc<dyn WorkloadDiagnostics>>,
    /// Replicated volumes.
    pub volumes: Option<Arc<dyn VolumeProvider>>,
    /// Models served or stored.
    pub models: Option<Arc<dyn ModelProvider>>,
    /// Password vault status.
    pub vault: Option<Arc<dyn VaultProvider>>,
    /// Code repositories.
    pub code: Option<Arc<dyn CodeProvider>>,
    /// Media libraries and playback.
    pub media: Option<Arc<dyn MediaProvider>>,
    /// Download queues and speeds.
    pub downloads: Option<Arc<dyn DownloadProvider>>,
    /// Missing media items.
    pub wanted: Option<Arc<dyn WantedProvider>>,
    /// Media requests waiting for approval.
    pub requests: Option<Arc<dyn RequestProvider>>,
    /// Indexers of a media indexer manager.
    pub indexers: Option<Arc<dyn IndexerProvider>>,
    /// Missing subtitles of a subtitle manager.
    pub subtitles: Option<Arc<dyn SubtitleProvider>>,
    /// Current throughput per interface.
    pub bandwidth: Option<Arc<dyn BandwidthProvider>>,
    /// Speed test results.
    pub speed_tests: Option<Arc<dyn SpeedTestProvider>>,
    /// Accounts and balances of a personal finance manager.
    pub finance: Option<Arc<dyn FinanceProvider>>,
    /// Body weight and workouts of a training log.
    pub fitness: Option<Arc<dyn FitnessProvider>>,
    /// Titles in progress and libraries of a reading server.
    pub reading: Option<Arc<dyn ReadingProvider>>,
    /// What a feed reader has not read yet.
    pub news: Option<Arc<dyn NewsProvider>>,
    /// A smart home (ADR 26).
    pub home: Option<Arc<dyn paapeos_core::home::HomeProvider>>,
    /// A person's inbox (ADR 26).
    pub inbox: Option<Arc<dyn paapeos_core::messages::InboxProvider>>,
    /// A game library.
    pub games: Option<Arc<dyn paapeos_core::games::GameLibrary>>,
    /// A computer that streams games (ADR 50).
    pub gaming: Option<Arc<dyn paapeos_core::gaming::GamingComputer>>,
    /// A video converter with consoles behind it (ADR 61).
    pub converter: Option<Arc<dyn paapeos_core::consoles::VideoConverter>>,
    /// Projects on a code host (ADR 37).
    pub projects: Option<Arc<dyn paapeos_core::projects::ProjectSource>>,
    /// One person's photo library (ADR 29).
    pub photos: Option<paapeos_core::studio::photos::PhotoAccount>,
    /// An image generator (ADR 29).
    pub images: Option<paapeos_core::studio::images::GeneratorEntry>,
    /// A source of files, one person's or shared (ADR 36).
    pub files: Option<paapeos_core::files::FileSource>,
    /// A DNS filter (ad blocking).
    pub filter: Option<Arc<dyn DnsFilter>>,
    /// A way into the lab from outside.
    pub access: Option<Arc<dyn AccessPath>>,
    /// A firewall, read only.
    pub firewall: Option<Arc<dyn Firewall>>,
    /// Who issues the house's certificates (ADR 33).
    pub issuer: Option<Arc<dyn CertificateIssuer>>,
    /// What renews that issuer's certificate (ADR 55); comes with the issuer.
    pub renewer: Option<Arc<dyn CertificateRenewer>>,
    /// What a proxy or a tunnel publishes (ADR 33).
    pub routes: Option<Arc<dyn PublishedRoutes>>,
    /// What applies a reach; comes with the routes it reads.
    pub enforcer: Option<Arc<dyn ReachEnforcer>>,
    /// The images and packages a repository holds (ADR 91).
    pub packages: Option<Arc<dyn PackageRepository>>,
    /// Video links are handed to a video application (ADR 54): nothing is
    /// read, so there is no provider to plug.
    pub video_links: bool,
}

impl Plug {
    /// The capabilities this plug actually provides, in a fixed order.
    pub fn capabilities(&self) -> Vec<Capability> {
        let present = [
            (Capability::Machines, self.machines.is_some()),
            (Capability::Alerts, self.alerts.is_some()),
            (Capability::Checks, self.checks.is_some()),
            (Capability::Cluster, self.cluster.is_some()),
            (Capability::Volumes, self.volumes.is_some()),
            (Capability::Models, self.models.is_some()),
            (Capability::Vault, self.vault.is_some()),
            (Capability::Code, self.code.is_some()),
            (Capability::Media, self.media.is_some()),
            (Capability::Downloads, self.downloads.is_some()),
            (Capability::Wanted, self.wanted.is_some()),
            (Capability::Requests, self.requests.is_some()),
            (Capability::Indexers, self.indexers.is_some()),
            (Capability::Subtitles, self.subtitles.is_some()),
            (Capability::Bandwidth, self.bandwidth.is_some()),
            (Capability::SpeedTests, self.speed_tests.is_some()),
            (Capability::Finance, self.finance.is_some()),
            (Capability::Fitness, self.fitness.is_some()),
            (Capability::Reading, self.reading.is_some()),
            (Capability::News, self.news.is_some()),
            (Capability::Home, self.home.is_some()),
            (Capability::Messages, self.inbox.is_some()),
            (Capability::Games, self.games.is_some()),
            (Capability::GamingComputers, self.gaming.is_some()),
            (Capability::Consoles, self.converter.is_some()),
            (Capability::Projects, self.projects.is_some()),
            (Capability::Photos, self.photos.is_some()),
            (Capability::Images, self.images.is_some()),
            (Capability::Files, self.files.is_some()),
            (Capability::DnsFilter, self.filter.is_some()),
            (Capability::Access, self.access.is_some()),
            (Capability::Firewall, self.firewall.is_some()),
            (Capability::Certificates, self.issuer.is_some()),
            (Capability::Routes, self.routes.is_some()),
            (Capability::Packages, self.packages.is_some()),
            (Capability::VideoLinks, self.video_links),
        ];
        present
            .into_iter()
            .filter_map(|(capability, yes)| yes.then_some(capability))
            .collect()
    }
}

/// One adapter this build ships: its name in `[[services]] adapter`, what it
/// can provide and how it is built.
pub struct Adapter {
    /// The value of `adapter` in a `[[services]]` entry, such as `"prometheus"`.
    pub name: &'static str,
    /// One line on what it reads.
    pub summary: &'static str,
    /// Everything it can provide; a service may enable only part of it.
    pub capabilities: &'static [Capability],
    /// Whether a `url` is required.
    pub needs_url: bool,
    /// Whether its `url` is a page for a person. An adapter whose address
    /// only serves an API or metrics says false: its icon opens its page in
    /// paapeOS, and the address is asked only to know whether it answers.
    pub url_is_page: bool,
    /// The keys it accepts under `options`.
    pub options: &'static [&'static str],
    /// Whether it reads `token_file`: a token it would ignore is refused.
    pub token: TokenUse,
    /// Whether the product itself tells people apart, as its own documentation
    /// says; [`Accounts::Unknown`] when that could not be confirmed.
    pub accounts: Accounts,
    build: fn(&ServiceEntry, &Build<'_>) -> Result<Plug, String>,
}

/// Every adapter this build ships, in the order they are listed to people.
pub const ADAPTERS: &[Adapter] = &[
    Adapter {
        name: "prometheus",
        summary: "Machines, filesystems and interface throughput from node_exporter metrics in Prometheus",
        capabilities: &[Capability::Machines, Capability::Bandwidth],
        needs_url: true,
        url_is_page: true,
        options: &[],
        token: TokenUse::Optional,
        accounts: Accounts::None,
        build: prometheus,
    },
    Adapter {
        name: "truenas",
        summary: "A TrueNAS (25.04 or newer): the machine, its pools, disks and temperatures, and its alerts",
        capabilities: &[Capability::Machines, Capability::Alerts],
        needs_url: true,
        url_is_page: true,
        options: &["username", "ca_file"],
        token: TokenUse::Required,
        accounts: Accounts::Own,
        build: truenas,
    },
    Adapter {
        name: "alertmanager",
        summary: "Alerts that are firing in Alertmanager",
        capabilities: &[Capability::Alerts],
        needs_url: true,
        url_is_page: true,
        options: &["filter", "ignore"],
        token: TokenUse::Optional,
        accounts: Accounts::None,
        build: alertmanager,
    },
    Adapter {
        name: "gatus",
        summary: "Health checks from Gatus",
        capabilities: &[Capability::Checks],
        needs_url: true,
        url_is_page: true,
        options: &[],
        token: TokenUse::Optional,
        accounts: Accounts::None,
        build: gatus,
    },
    Adapter {
        name: "uptime-kuma",
        summary: "Health checks from Uptime Kuma, read from its Prometheus metrics",
        capabilities: &[Capability::Checks],
        needs_url: true,
        url_is_page: true,
        options: &["username"],
        token: TokenUse::Required,
        accounts: Accounts::Shared,
        build: uptime_kuma,
    },
    Adapter {
        name: "node-list",
        summary: "Machines from a plain list: a node_exporter read directly, or a port that answers",
        capabilities: &[Capability::Machines],
        needs_url: false,
        url_is_page: false,
        options: &["nodes"],
        token: TokenUse::None,
        accounts: Accounts::None,
        build: node_list,
    },
    Adapter {
        name: "kubernetes",
        summary: "Nodes, workloads and exposed apps of a Kubernetes cluster; Longhorn volumes; what its ingresses publish, and applying a reach (ADR 33)",
        capabilities: &[Capability::Cluster, Capability::Volumes, Capability::Routes],
        needs_url: false,
        url_is_page: false,
        options: &["ca_file", "discover_ingresses", "endpoints", "longhorn"],
        token: TokenUse::Optional,
        accounts: Accounts::Unknown,
        build: kubernetes,
    },
    Adapter {
        name: "docker",
        summary: "Containers of a Docker Engine, read-only, with why each is not running and its logs (Engine API over HTTP, such as a socket proxy)",
        capabilities: &[Capability::Cluster],
        needs_url: true,
        url_is_page: false,
        options: &[],
        token: TokenUse::Optional,
        accounts: Accounts::None,
        build: docker,
    },
    Adapter {
        name: "proxmox",
        summary: "Nodes, virtual machines and containers of a Proxmox VE cluster, read-only, with why a guest is not running",
        capabilities: &[Capability::Machines, Capability::Cluster],
        needs_url: true,
        url_is_page: true,
        options: &["ca_file", "machines"],
        token: TokenUse::Required,
        accounts: Accounts::Own,
        build: proxmox,
    },
    Adapter {
        name: "libvirt",
        summary: "Virtual machines of a libvirt host with their states, and the host itself, read-only (local socket, or TLS with a client certificate)",
        capabilities: &[Capability::Machines, Capability::Cluster],
        needs_url: false,
        url_is_page: false,
        options: &["uri", "socket", "ca_file", "cert_file", "key_file"],
        token: TokenUse::None,
        accounts: Accounts::Shared,
        build: libvirt,
    },
    Adapter {
        name: "vaultwarden",
        summary: "Status of a Vaultwarden or Bitwarden-compatible vault; never secrets",
        capabilities: &[Capability::Vault],
        needs_url: true,
        url_is_page: true,
        options: &[],
        token: TokenUse::None,
        accounts: Accounts::Own,
        build: vaultwarden,
    },
    Adapter {
        name: "openai",
        summary: "Models of an OpenAI-compatible server (Ollama, llama.cpp, vLLM, mistral.rs)",
        capabilities: &[Capability::Models],
        needs_url: true,
        url_is_page: false,
        options: &[],
        token: TokenUse::Optional,
        accounts: Accounts::Unknown,
        build: openai,
    },
    Adapter {
        name: "hf-hub",
        summary: "Models of a Hugging Face-compatible hub (huggingface.co, Hangar, KohakuHub)",
        capabilities: &[Capability::Models],
        needs_url: false,
        url_is_page: true,
        options: &["author"],
        token: TokenUse::Optional,
        accounts: Accounts::Unknown,
        build: hub,
    },
    Adapter {
        name: "hangar",
        summary:
            "Models of a Hangar hub, with how much of each is really stored, and its download queue",
        capabilities: &[Capability::Models],
        needs_url: true,
        url_is_page: true,
        options: &[],
        token: TokenUse::Optional,
        accounts: Accounts::Unknown,
        build: hangar,
    },
    Adapter {
        name: "forgejo",
        summary: "Repositories of a Forgejo or Gitea server, the projects of the ones options.repositories names, and the images and packages of the owner options.packages names",
        capabilities: &[Capability::Code, Capability::Projects, Capability::Packages],
        needs_url: true,
        url_is_page: true,
        options: &[
            "repositories",
            "decision_label",
            "packages",
            "distribution",
            "component",
            "rpm_group",
            "public_url",
            "limit_gb",
            "warn_percent",
        ],
        token: TokenUse::Optional,
        accounts: Accounts::Own,
        build: forgejo,
    },
    Adapter {
        name: "github",
        summary: "Projects on GitHub: milestones, issues, pull requests with their checks and releases of the repositories options.repositories names; a public one needs no token",
        capabilities: &[Capability::Projects],
        needs_url: false,
        url_is_page: false,
        options: &["repositories", "decision_label"],
        token: TokenUse::Optional,
        accounts: Accounts::Own,
        build: github,
    },
    Adapter {
        name: "oci",
        summary: "Images of a container registry, at any address (OCI distribution API), read only",
        capabilities: &[Capability::Packages],
        needs_url: true,
        url_is_page: false,
        options: &["images", "username", "public_url", "limit_gb", "warn_percent"],
        token: TokenUse::Optional,
        accounts: Accounts::Unknown,
        build: oci,
    },
    Adapter {
        name: "nuget",
        summary: "Packages of a NuGet feed, which Chocolatey installs from (versions 2 and 3), read only",
        capabilities: &[Capability::Packages],
        needs_url: true,
        url_is_page: false,
        options: &["names", "username", "public_url", "limit_gb", "warn_percent"],
        token: TokenUse::Optional,
        accounts: Accounts::Unknown,
        build: nuget,
    },
    Adapter {
        name: "plex",
        summary: "Libraries and current playback of a Plex server, and the applications that can play from it",
        capabilities: &[Capability::Media],
        needs_url: true,
        url_is_page: true,
        options: &["player_url", "player_apps", "public_url"],
        token: TokenUse::Required,
        accounts: Accounts::Own,
        build: plex,
    },
    Adapter {
        name: "jellyfin",
        summary: "Libraries, catalogue and current playback of a Jellyfin server, and the applications that can play from it",
        capabilities: &[Capability::Media],
        needs_url: true,
        url_is_page: true,
        options: &["user", "player_apps", "public_url"],
        token: TokenUse::Required,
        accounts: Accounts::Own,
        build: jellyfin,
    },
    Adapter {
        name: "sonarr",
        summary: "Download queue and missing episodes of a Sonarr server (API v3)",
        capabilities: &[Capability::Downloads, Capability::Wanted],
        needs_url: true,
        url_is_page: true,
        options: &[],
        token: TokenUse::Required,
        accounts: Accounts::Shared,
        build: sonarr,
    },
    Adapter {
        name: "radarr",
        summary: "Download queue and missing films of a Radarr server (API v3)",
        capabilities: &[Capability::Downloads, Capability::Wanted],
        needs_url: true,
        url_is_page: true,
        options: &[],
        token: TokenUse::Required,
        accounts: Accounts::Shared,
        build: radarr,
    },
    Adapter {
        name: "qbittorrent",
        summary: "Speeds and active torrents of a qBittorrent client (Web API v2)",
        capabilities: &[Capability::Downloads],
        needs_url: true,
        url_is_page: true,
        options: &["username"],
        token: TokenUse::Optional,
        accounts: Accounts::Shared,
        build: qbittorrent,
    },
    Adapter {
        name: "seerr",
        summary: "Requests waiting for approval in Overseerr, Jellyseerr or Seerr",
        capabilities: &[Capability::Requests],
        needs_url: true,
        url_is_page: true,
        options: &[],
        token: TokenUse::Required,
        accounts: Accounts::Own,
        build: seerr,
    },
    Adapter {
        name: "prowlarr",
        summary: "Indexers, failing ones and health issues of a Prowlarr indexer manager (API v1)",
        capabilities: &[Capability::Indexers],
        needs_url: true,
        url_is_page: true,
        options: &[],
        token: TokenUse::Required,
        accounts: Accounts::Shared,
        build: prowlarr,
    },
    Adapter {
        name: "bazarr",
        summary: "Missing subtitles, wanted items and health issues of a Bazarr subtitle manager, and a search for the subtitle of one title",
        capabilities: &[Capability::Subtitles],
        needs_url: true,
        url_is_page: true,
        options: &[],
        token: TokenUse::Required,
        accounts: Accounts::None,
        build: bazarr,
    },
    Adapter {
        name: "speedtest-tracker",
        summary: "Latest speed test results of a Speedtest Tracker server (API v1)",
        capabilities: &[Capability::SpeedTests],
        needs_url: true,
        url_is_page: true,
        options: &[],
        token: TokenUse::Required,
        accounts: Accounts::Own,
        build: speedtest_tracker,
    },
    Adapter {
        name: "firefly-iii",
        summary: "Accounts and balances of a Firefly III personal finance manager (sensitive)",
        capabilities: &[Capability::Finance],
        needs_url: true,
        url_is_page: true,
        options: &[],
        token: TokenUse::Required,
        accounts: Accounts::Own,
        build: firefly,
    },
    Adapter {
        name: "wger",
        summary: "Body weight and workouts of a wger Workout Manager (sensitive)",
        capabilities: &[Capability::Fitness],
        needs_url: true,
        url_is_page: true,
        options: &[],
        token: TokenUse::Required,
        accounts: Accounts::Own,
        build: wger,
    },
    Adapter {
        name: "kavita",
        summary: "Titles in progress and libraries of a Kavita reading server",
        capabilities: &[Capability::Reading],
        needs_url: true,
        url_is_page: true,
        options: &[],
        token: TokenUse::Required,
        accounts: Accounts::Own,
        build: kavita,
    },
    Adapter {
        name: "miniflux",
        summary: "Unread entries and feeds of a Miniflux feed reader",
        capabilities: &[Capability::News],
        needs_url: true,
        url_is_page: true,
        options: &[],
        token: TokenUse::Required,
        accounts: Accounts::Own,
        build: miniflux,
    },
    Adapter {
        name: "home-assistant",
        summary: "Areas, devices, state and battery of a Home Assistant server; actions only where [home] allows",
        capabilities: &[Capability::Home],
        needs_url: true,
        url_is_page: true,
        options: &[],
        token: TokenUse::Required,
        accounts: Accounts::Own,
        build: home_assistant,
    },
    Adapter {
        name: "matrix",
        summary: "One person's Matrix inbox (Client-Server API): conversations, unread, read and reply; only that person sees it",
        capabilities: &[Capability::Messages],
        needs_url: true,
        url_is_page: false,
        options: &["person"],
        token: TokenUse::Required,
        accounts: Accounts::Own,
        build: matrix,
    },
    Adapter {
        name: "romm",
        summary: "Platforms and games of a RomM library, with a read-only client API token",
        capabilities: &[Capability::Games],
        needs_url: true,
        url_is_page: true,
        options: &["public_url"],
        token: TokenUse::Required,
        accounts: Accounts::Own,
        build: romm,
    },
    Adapter {
        name: "sunshine",
        summary: "A gaming computer that streams with Sunshine: off, free or busy, and woken up over the network",
        capabilities: &[Capability::GamingComputers],
        needs_url: true,
        url_is_page: true,
        options: &[
            "mac",
            "broadcast",
            "apps",
            "wake_seconds",
            "username",
            "admin_url",
            "certificate_file",
        ],
        token: TokenUse::Optional,
        accounts: Accounts::Shared,
        build: sunshine,
    },
    Adapter {
        name: "gbs-control",
        summary: "Consoles behind a video converter that runs gbs-control: the profile loaded, the output and the filters; only at a private address, as it asks nobody to sign in",
        capabilities: &[Capability::Consoles],
        needs_url: true,
        url_is_page: true,
        options: &["consoles", "socket_port"],
        token: TokenUse::None,
        accounts: Accounts::None,
        build: gbs_control,
    },
    Adapter {
        name: "immich",
        summary: "One person's photos, videos and albums in Immich, with that person's own API key; shown only to them",
        capabilities: &[Capability::Photos],
        needs_url: true,
        url_is_page: true,
        options: &["person"],
        token: TokenUse::Required,
        accounts: Accounts::Own,
        build: immich,
    },
    Adapter {
        name: "folder",
        summary: "A folder of this machine, local or mounted, never left by a link; one person's or shared with the people it names; read only until the configuration says who writes",
        capabilities: &[Capability::Files],
        needs_url: false,
        url_is_page: false,
        options: &["path", "person", "readers", "writers", "agents"],
        token: TokenUse::None,
        accounts: Accounts::Shared,
        build: folder,
    },
    Adapter {
        name: "smb",
        summary: "A share of an SMB 3 server, signed and encrypted when the server offers it, never as a guest; one person's or shared with the people it names; read only until the configuration says who writes",
        capabilities: &[Capability::Files],
        needs_url: true,
        url_is_page: false,
        options: &["user", "domain", "encryption", "person", "readers", "writers", "agents"],
        token: TokenUse::Required,
        accounts: Accounts::Own,
        build: smb,
    },
    Adapter {
        name: "comfyui",
        summary: "Image generation with the workflows of [studio.images] on a ComfyUI server, which has no authentication of its own",
        capabilities: &[Capability::Images],
        needs_url: true,
        url_is_page: true,
        options: &[],
        token: TokenUse::None,
        accounts: Accounts::None,
        build: comfyui,
    },
    Adapter {
        name: "adguard-home",
        summary: "State, counts, local records and allow and block lists of an AdGuard Home DNS filter; DHCP leases",
        capabilities: &[Capability::DnsFilter],
        needs_url: true,
        url_is_page: true,
        options: &["username"],
        token: TokenUse::Optional,
        accounts: Accounts::Shared,
        build: adguard_home,
    },
    Adapter {
        name: "pihole",
        summary: "State, counts, local records and allow and block lists of a Pi-hole 6 DNS filter; DHCP leases",
        capabilities: &[Capability::DnsFilter],
        needs_url: true,
        url_is_page: true,
        options: &[],
        token: TokenUse::Optional,
        accounts: Accounts::Shared,
        build: pihole,
    },
    Adapter {
        name: "headscale",
        summary: "Devices of a Headscale mesh (Tailscale clients): who is online, enrolling with a one-time key, revoking",
        capabilities: &[Capability::Access],
        needs_url: true,
        url_is_page: false,
        options: &["user", "public_url"],
        token: TokenUse::Required,
        accounts: Accounts::Unknown,
        build: headscale,
    },
    Adapter {
        name: "wg-easy",
        summary: "Devices of a WireGuard tunnel managed by wg-easy 15: last handshake, enrolling with a one-time configuration, revoking",
        capabilities: &[Capability::Access],
        needs_url: true,
        url_is_page: true,
        options: &["username", "endpoint"],
        token: TokenUse::Required,
        accounts: Accounts::Own,
        build: wg_easy,
    },
    Adapter {
        name: "tailscale",
        summary: "Devices of a Tailscale tailnet, read only: who is in and online, the subnets and exit nodes each offers and whether they are approved, when each device's key ends, and the tailnet's keys",
        capabilities: &[Capability::Access],
        needs_url: false,
        url_is_page: false,
        options: &["tailnet", "oauth_client_id"],
        token: TokenUse::Required,
        accounts: Accounts::Own,
        build: tailscale,
    },
    Adapter {
        name: "opnsense",
        summary: "Zones, rules, port forwards, what is open to the outside, DHCP leases and certificates of an OPNsense firewall; read only",
        capabilities: &[Capability::Firewall],
        needs_url: true,
        url_is_page: true,
        options: &["outside"],
        token: TokenUse::Required,
        accounts: Accounts::Own,
        build: opnsense,
    },
    Adapter {
        name: "cert-manager",
        summary: "Issuers and certificates of cert-manager in a Kubernetes cluster, and the server's authority from a file or a ConfigMap; never a Secret",
        capabilities: &[Capability::Certificates],
        needs_url: false,
        url_is_page: false,
        options: &["ca_file", "authority_file", "authority_config_map"],
        token: TokenUse::Optional,
        accounts: Accounts::Shared,
        build: cert_manager,
    },
    Adapter {
        name: "certificate-files",
        summary: "The server's authority and the certificates it issued, from PEM files; a file with a private key is refused",
        capabilities: &[Capability::Certificates],
        needs_url: false,
        url_is_page: false,
        options: &["authority_file", "issued_dir"],
        token: TokenUse::None,
        accounts: Accounts::Shared,
        build: certificate_files,
    },
    Adapter {
        name: "acme",
        summary: "A certificate paapeOS obtains and renews itself from a public authority, proved with a DNS record; its key and chain are files for a proxy to read",
        capabilities: &[Capability::Certificates],
        needs_url: false,
        url_is_page: false,
        options: &[
            "names",
            "directory",
            "contact",
            "agree_terms",
            "state_dir",
            "resolver",
            "dns",
            "server",
            "zone",
            "key_name",
            "algorithm",
            "username",
            "subdomain",
        ],
        token: TokenUse::Required,
        accounts: Accounts::Shared,
        build: acme,
    },
    Adapter {
        name: "newpipe",
        summary: "Video links open in NewPipe on the person's Android device; the server reads nothing and needs no address",
        capabilities: &[Capability::VideoLinks],
        needs_url: false,
        url_is_page: false,
        options: &[],
        token: TokenUse::None,
        accounts: Accounts::Shared,
        build: newpipe,
    },
    Adapter {
        name: "traefik",
        summary: "What a Traefik outside a cluster publishes, and applying a reach through its file provider (ADR 55)",
        capabilities: &[Capability::Routes],
        needs_url: true,
        url_is_page: false,
        options: &["addresses", "sees_clients", "dynamic_dir", "username"],
        token: TokenUse::Optional,
        accounts: Accounts::None,
        build: traefik,
    },
    Adapter {
        name: "caddy",
        summary: "What a Caddy publishes, and applying a reach through its admin API (ADR 55)",
        capabilities: &[Capability::Routes],
        needs_url: true,
        url_is_page: false,
        options: &["addresses", "sees_clients", "username"],
        token: TokenUse::Optional,
        accounts: Accounts::None,
        build: caddy,
    },
    Adapter {
        name: "cloudflared",
        summary: "What a cloudflared tunnel publishes, from its metrics server; read only (ADR 55)",
        capabilities: &[Capability::Routes],
        needs_url: true,
        url_is_page: false,
        options: &["machine"],
        token: TokenUse::None,
        accounts: Accounts::None,
        build: cloudflared,
    },
    Adapter {
        name: "frp",
        summary: "What a frp client publishes, from its web server; read only (ADR 55)",
        capabilities: &[Capability::Routes],
        needs_url: true,
        url_is_page: true,
        options: &["username", "machine"],
        token: TokenUse::Optional,
        accounts: Accounts::Shared,
        build: frp,
    },
    Adapter {
        name: "web",
        summary: "Any service with an address: it is mapped and checked, nothing is read from it",
        capabilities: &[],
        needs_url: true,
        url_is_page: true,
        options: &[],
        token: TokenUse::None,
        accounts: Accounts::Unknown,
        build: web,
    },
];

fn url(entry: &ServiceEntry) -> &str {
    // `build` refuses an adapter that needs a URL before calling it.
    entry.url.as_deref().unwrap_or_default()
}

fn prometheus(entry: &ServiceEntry, cx: &Build<'_>) -> Result<Plug, String> {
    let prometheus = Arc::new(Prometheus::new(
        cx.client.clone(),
        url(entry),
        entry.token_file.clone(),
    ));
    Ok(Plug {
        machines: Some(prometheus.clone()),
        bandwidth: Some(prometheus),
        ..Plug::default()
    })
}

fn truenas(entry: &ServiceEntry, cx: &Build<'_>) -> Result<Plug, String> {
    let Some(username) = entry.string("username").map_err(|e| e.to_string())? else {
        return Err("options.username (the user the API key belongs to) is required".into());
    };
    let ca_file = entry
        .string("ca_file")
        .map_err(|e| e.to_string())?
        .map(PathBuf::from);
    let nas = Arc::new(Truenas::new(
        url(entry),
        username,
        required_token(entry)?,
        ca_file.as_deref(),
        cx.http,
    )?);
    Ok(Plug {
        machines: Some(nas.clone()),
        alerts: Some(nas),
        ..Plug::default()
    })
}

fn alertmanager(entry: &ServiceEntry, cx: &Build<'_>) -> Result<Plug, String> {
    let filter = entry
        .strings("filter")
        .map_err(|e| e.to_string())?
        .unwrap_or_default();
    let ignore = entry
        .strings("ignore")
        .map_err(|e| e.to_string())?
        .unwrap_or_else(|| vec!["Watchdog".to_string(), "InfoInhibitor".to_string()]);
    Ok(Plug {
        alerts: Some(Arc::new(Alertmanager::new(
            cx.client.clone(),
            url(entry),
            &filter,
            &ignore,
            entry.token_file.clone(),
        ))),
        ..Plug::default()
    })
}

fn gatus(entry: &ServiceEntry, cx: &Build<'_>) -> Result<Plug, String> {
    Ok(Plug {
        checks: Some(Arc::new(Gatus::new(
            cx.client.clone(),
            url(entry),
            entry.token_file.clone(),
        ))),
        ..Plug::default()
    })
}

fn uptime_kuma(entry: &ServiceEntry, cx: &Build<'_>) -> Result<Plug, String> {
    let username = entry.string("username").map_err(|e| e.to_string())?;
    // `build` refuses an adapter that needs a token without one.
    let token_file = entry.token_file.clone().unwrap_or_default();
    Ok(Plug {
        checks: Some(Arc::new(UptimeKuma::new(
            cx.client.clone(),
            url(entry),
            username.as_deref().unwrap_or_default(),
            token_file,
        ))),
        ..Plug::default()
    })
}

fn node_list(entry: &ServiceEntry, cx: &Build<'_>) -> Result<Plug, String> {
    let nodes = entry
        .strings("nodes")
        .map_err(|e| e.to_string())?
        .unwrap_or_default();
    let limit = Duration::from_secs(cx.http.timeout_seconds.max(1));
    Ok(Plug {
        machines: Some(Arc::new(NodeList::new(cx.client.clone(), &nodes, limit)?)),
        ..Plug::default()
    })
}

fn kubernetes(entry: &ServiceEntry, cx: &Build<'_>) -> Result<Plug, String> {
    let cluster = KubernetesSettings {
        url: entry.url.clone(),
        token_file: entry.token_file.clone(),
        ca_file: entry
            .string("ca_file")
            .map_err(|e| e.to_string())?
            .map(PathBuf::from),
        discover_ingresses: entry
            .boolean("discover_ingresses")
            .map_err(|e| e.to_string())?
            .unwrap_or(true),
        longhorn: entry
            .boolean("longhorn")
            .map_err(|e| e.to_string())?
            .unwrap_or(false),
        endpoints: entry
            .boolean("endpoints")
            .map_err(|e| e.to_string())?
            .unwrap_or(false),
    };
    let kubernetes =
        Arc::new(Kubernetes::from_config(&cluster, cx.http).map_err(|error| error.to_string())?);
    let reach = Arc::new(crate::exposure::cluster::ClusterReach::new(
        kubernetes.clone(),
    ));
    let volumes = cluster
        .longhorn
        .then(|| kubernetes.clone() as Arc<dyn VolumeProvider>);
    Ok(Plug {
        routes: Some(reach.clone()),
        enforcer: Some(reach),
        cluster: Some(kubernetes.clone()),
        control: Some(kubernetes.clone()),
        diagnostics: Some(kubernetes),
        volumes,
        ..Plug::default()
    })
}

fn docker(entry: &ServiceEntry, cx: &Build<'_>) -> Result<Plug, String> {
    let docker = Arc::new(Docker::new(
        cx.client.clone(),
        url(entry),
        entry.token_file.clone(),
    ));
    Ok(Plug {
        cluster: Some(docker.clone()),
        diagnostics: Some(docker),
        ..Plug::default()
    })
}

fn proxmox(entry: &ServiceEntry, cx: &Build<'_>) -> Result<Plug, String> {
    let ca_file = entry
        .string("ca_file")
        .map_err(|e| e.to_string())?
        .map(PathBuf::from);
    let client = match &ca_file {
        Some(ca) => http::client(cx.http, Some(ca)).map_err(|error| error.to_string())?,
        None => cx.client.clone(),
    };
    let machines = entry.boolean("machines").map_err(|e| e.to_string())?;
    let proxmox = Arc::new(Proxmox::new(client, url(entry), required_token(entry)?));
    Ok(Plug {
        machines: machines
            .unwrap_or(true)
            .then(|| proxmox.clone() as Arc<dyn MachineProvider>),
        cluster: Some(proxmox.clone()),
        diagnostics: Some(proxmox),
        ..Plug::default()
    })
}

fn libvirt(entry: &ServiceEntry, cx: &Build<'_>) -> Result<Plug, String> {
    let option = |key: &str| entry.string(key).map_err(|e| e.to_string());
    let uri = option("uri")?.unwrap_or_else(|| crate::libvirt::URI.to_string());
    let socket = option("socket")?;
    let files = (
        option("ca_file")?,
        option("cert_file")?,
        option("key_file")?,
    );
    let host = match (&entry.url, socket, files) {
        (Some(_), Some(_), _) => {
            return Err("url and options.socket cannot both be set: one or the other".to_string())
        }
        (Some(url), None, (ca, Some(cert), Some(key))) => Libvirt::over_tls(
            url,
            &uri,
            ca.map(PathBuf::from),
            cert.into(),
            key.into(),
            cx.http,
        )?,
        (Some(_), None, _) => {
            return Err(
                "options.cert_file and options.key_file are required with a url: the server knows paapeOS by its certificate"
                    .to_string(),
            )
        }
        (None, socket, (None, None, None)) => {
            let socket = socket.unwrap_or_else(|| crate::libvirt::SOCKET.to_string());
            Libvirt::on_socket(socket.into(), &uri, cx.http)?
        }
        (None, _, _) => {
            return Err(
                "options.ca_file, cert_file and key_file go with a url (tls://host:16514)"
                    .to_string(),
            )
        }
    };
    let host = Arc::new(host);
    Ok(Plug {
        machines: Some(host.clone()),
        cluster: Some(host),
        ..Plug::default()
    })
}

fn vaultwarden(entry: &ServiceEntry, cx: &Build<'_>) -> Result<Plug, String> {
    Ok(Plug {
        vault: Some(Arc::new(Vaultwarden::new(cx.client.clone(), url(entry)))),
        ..Plug::default()
    })
}

fn openai(entry: &ServiceEntry, cx: &Build<'_>) -> Result<Plug, String> {
    Ok(Plug {
        models: Some(Arc::new(OpenAiCompatible::new(
            cx.client.clone(),
            url(entry),
            entry.name.as_deref(),
            entry.token_file.clone(),
        ))),
        ..Plug::default()
    })
}

fn hangar(entry: &ServiceEntry, cx: &Build<'_>) -> Result<Plug, String> {
    Ok(Plug {
        models: Some(Arc::new(Hangar::new(
            cx.client.clone(),
            url(entry),
            entry.name.as_deref(),
            entry.token_file.clone(),
        ))),
        ..Plug::default()
    })
}

fn hub(entry: &ServiceEntry, cx: &Build<'_>) -> Result<Plug, String> {
    let author = entry.string("author").map_err(|e| e.to_string())?;
    if let Some(author) = &author {
        let valid = !author.is_empty()
            && author
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.');
        if !valid {
            return Err("options.author is not a valid user or organization name".to_string());
        }
    }
    if entry.url.is_none() && author.is_none() {
        // Without both, it would list the public hub's models, not yours.
        return Err(
            "the hf-hub adapter without a url reads huggingface.co and needs options.author"
                .to_string(),
        );
    }
    Ok(Plug {
        models: Some(Arc::new(Hub::new(
            cx.client.clone(),
            entry.url.as_deref(),
            entry.name.as_deref(),
            author.as_deref(),
            entry.token_file.clone(),
        ))),
        ..Plug::default()
    })
}

/// The repositories a service reads as projects and the label that marks
/// what waits for the owner (ADR 37); `None` when it names no repository.
fn chosen_projects(entry: &ServiceEntry) -> Result<Option<crate::projects::Chosen>, String> {
    let label = entry.string("decision_label").map_err(|e| e.to_string())?;
    match entry.strings("repositories").map_err(|e| e.to_string())? {
        Some(repositories) => crate::projects::Chosen::new(repositories, label).map(Some),
        None if label.is_some() => Err("options.decision_label needs options.repositories".into()),
        None => Ok(None),
    }
}

fn forgejo(entry: &ServiceEntry, cx: &Build<'_>) -> Result<Plug, String> {
    // The projects are read only for the repositories the owner names.
    let projects = chosen_projects(entry)?.map(|chosen| {
        crate::projects::forgejo::projects(
            cx.client.clone(),
            url(entry),
            entry.name.as_deref(),
            chosen,
            entry.token_file.clone(),
        )
    });
    Ok(Plug {
        code: Some(Arc::new(Forgejo::new(
            cx.client.clone(),
            url(entry),
            entry.name.as_deref(),
            entry.token_file.clone(),
        ))),
        projects,
        packages: crate::packages::forgejo::ForgejoPackages::new(
            cx.client.clone(),
            entry,
            cx.http,
        )?
        .map(|packages| Arc::new(packages) as Arc<dyn PackageRepository>),
        ..Plug::default()
    })
}

fn oci(entry: &ServiceEntry, cx: &Build<'_>) -> Result<Plug, String> {
    Ok(Plug {
        packages: Some(Arc::new(crate::packages::registry::RegistryPackages::new(
            entry, cx.http,
        )?)),
        ..Plug::default()
    })
}

fn nuget(entry: &ServiceEntry, cx: &Build<'_>) -> Result<Plug, String> {
    Ok(Plug {
        packages: Some(Arc::new(crate::packages::feed::Feed::new(
            cx.client.clone(),
            entry,
        )?)),
        ..Plug::default()
    })
}

fn github(entry: &ServiceEntry, cx: &Build<'_>) -> Result<Plug, String> {
    let chosen = chosen_projects(entry)?.ok_or_else(|| {
        "options.repositories must name at least one repository, as \"owner/name\"".to_string()
    })?;
    Ok(Plug {
        projects: Some(crate::projects::github::projects(
            cx.client.clone(),
            entry.url.as_deref(),
            entry.name.as_deref(),
            chosen,
            entry.token_file.clone(),
        )),
        ..Plug::default()
    })
}

/// The token file of an adapter whose `token` is [`TokenUse::Required`];
/// `build` refuses the service before calling it when the file is missing.
fn required_token(entry: &ServiceEntry) -> Result<PathBuf, String> {
    entry
        .token_file
        .clone()
        .ok_or_else(|| "token_file is required".to_string())
}

fn plex(entry: &ServiceEntry, cx: &Build<'_>) -> Result<Plug, String> {
    let token_file = required_token(entry)?;
    let player_url = entry.string("player_url").map_err(|e| e.to_string())?;
    let player_apps = entry.string("player_apps").map_err(|e| e.to_string())?;
    Ok(Plug {
        media: Some(Arc::new(
            Plex::new(
                cx.client.clone(),
                url(entry),
                entry.name.as_deref(),
                token_file,
            )
            .with_catalog_id(&entry.id)
            .with_public_url(public_url(entry)?.as_deref())
            .with_players(player_url.as_deref(), player_apps.as_deref())?,
        )),
        ..Plug::default()
    })
}

fn jellyfin(entry: &ServiceEntry, cx: &Build<'_>) -> Result<Plug, String> {
    let token_file = required_token(entry)?;
    let user = entry.string("user").map_err(|e| e.to_string())?;
    let player_apps = entry.string("player_apps").map_err(|e| e.to_string())?;
    Ok(Plug {
        media: Some(Arc::new(
            Jellyfin::new(
                cx.client.clone(),
                url(entry),
                entry.name.as_deref(),
                token_file,
            )
            .with_catalog(&entry.id, user.as_deref())
            .with_public_url(public_url(entry)?.as_deref())
            .with_player_apps(player_apps.as_deref())?,
        )),
        ..Plug::default()
    })
}

fn arr(entry: &ServiceEntry, cx: &Build<'_>, flavour: Flavour) -> Result<Plug, String> {
    let arr = Arc::new(
        Arr::new(
            cx.client.clone(),
            flavour,
            url(entry),
            entry.name.as_deref(),
            required_token(entry)?,
        )
        .with_source_id(&entry.id),
    );
    Ok(Plug {
        downloads: Some(arr.clone()),
        wanted: Some(arr),
        ..Plug::default()
    })
}

fn sonarr(entry: &ServiceEntry, cx: &Build<'_>) -> Result<Plug, String> {
    arr(entry, cx, Flavour::Sonarr)
}

fn radarr(entry: &ServiceEntry, cx: &Build<'_>) -> Result<Plug, String> {
    arr(entry, cx, Flavour::Radarr)
}

fn qbittorrent(entry: &ServiceEntry, cx: &Build<'_>) -> Result<Plug, String> {
    let username = entry.string("username").map_err(|e| e.to_string())?;
    let login = match (username, entry.token_file.clone()) {
        (Some(username), Some(password_file)) => Some(Login {
            username,
            password_file,
        }),
        (None, None) => None,
        (Some(_), None) => {
            return Err("options.username needs a token_file with the password".into())
        }
        (None, Some(_)) => return Err("token_file (the password) needs options.username".into()),
    };
    Ok(Plug {
        downloads: Some(Arc::new(QBittorrent::new(
            cx.client.clone(),
            url(entry),
            entry.name.as_deref(),
            login,
        ))),
        ..Plug::default()
    })
}

fn seerr(entry: &ServiceEntry, cx: &Build<'_>) -> Result<Plug, String> {
    Ok(Plug {
        requests: Some(Arc::new(
            Seerr::new(
                cx.client.clone(),
                url(entry),
                entry.name.as_deref(),
                required_token(entry)?,
            )
            .with_request_id(&entry.id),
        )),
        ..Plug::default()
    })
}

fn prowlarr(entry: &ServiceEntry, cx: &Build<'_>) -> Result<Plug, String> {
    Ok(Plug {
        indexers: Some(Arc::new(Prowlarr::new(
            cx.client.clone(),
            url(entry),
            entry.name.as_deref(),
            required_token(entry)?,
        ))),
        ..Plug::default()
    })
}

fn bazarr(entry: &ServiceEntry, cx: &Build<'_>) -> Result<Plug, String> {
    Ok(Plug {
        subtitles: Some(Arc::new(
            Bazarr::new(
                cx.client.clone(),
                url(entry),
                entry.name.as_deref(),
                required_token(entry)?,
            )
            .with_subtitle_id(&entry.id),
        )),
        ..Plug::default()
    })
}

fn speedtest_tracker(entry: &ServiceEntry, cx: &Build<'_>) -> Result<Plug, String> {
    Ok(Plug {
        speed_tests: Some(Arc::new(SpeedTestTracker::new(
            cx.client.clone(),
            url(entry),
            entry.name.as_deref(),
            required_token(entry)?,
        ))),
        ..Plug::default()
    })
}

fn firefly(entry: &ServiceEntry, cx: &Build<'_>) -> Result<Plug, String> {
    Ok(Plug {
        finance: Some(Arc::new(Firefly::new(
            cx.client.clone(),
            url(entry),
            entry.name.as_deref(),
            required_token(entry)?,
        ))),
        ..Plug::default()
    })
}

fn home_assistant(entry: &ServiceEntry, cx: &Build<'_>) -> Result<Plug, String> {
    Ok(Plug {
        home: Some(Arc::new(HomeAssistant::new(
            cx.client.clone(),
            url(entry),
            entry.name.as_deref(),
            required_token(entry)?,
        ))),
        ..Plug::default()
    })
}

fn wger(entry: &ServiceEntry, cx: &Build<'_>) -> Result<Plug, String> {
    Ok(Plug {
        fitness: Some(Arc::new(Wger::new(
            cx.client.clone(),
            url(entry),
            entry.name.as_deref(),
            required_token(entry)?,
        ))),
        ..Plug::default()
    })
}

fn matrix(entry: &ServiceEntry, cx: &Build<'_>) -> Result<Plug, String> {
    let person = entry
        .string("person")
        .map_err(|e| e.to_string())?
        .ok_or_else(|| {
            "options.person is required: the name of the person the inbox belongs to".to_string()
        })?;
    let valid = !person.trim().is_empty()
        && person.chars().count() <= 128
        && !person.chars().any(char::is_control);
    if !valid {
        return Err("options.person is not a person's name".to_string());
    }
    Ok(Plug {
        inbox: Some(Arc::new(Matrix::new(
            cx.client.clone(),
            url(entry),
            &entry.id,
            entry.name.as_deref(),
            &person,
            required_token(entry)?,
        ))),
        ..Plug::default()
    })
}

fn immich(entry: &ServiceEntry, cx: &Build<'_>) -> Result<Plug, String> {
    let person = entry
        .string("person")
        .map_err(|e| e.to_string())?
        .filter(|person| !person.trim().is_empty())
        .ok_or_else(|| {
            "options.person is required: the name (a token's or a sign-in's) whose photos these are"
                .to_string()
        })?;
    Ok(Plug {
        photos: Some(paapeos_core::studio::photos::PhotoAccount {
            service: entry.id.clone(),
            name: entry.display_name().to_string(),
            person,
            library: Arc::new(Immich::new(
                cx.client.clone(),
                url(entry),
                required_token(entry)?,
            )),
        }),
        ..Plug::default()
    })
}

/// The scheme of an adapter that does not speak HTTP; `None` for one that
/// does.
fn adapter_scheme(adapter: &str) -> Option<&'static str> {
    match adapter {
        "smb" => Some("smb"),
        "libvirt" => Some("tls"),
        _ => None,
    }
}

/// Whether `name` can be a person's name: what a token, a credential or a
/// sign-in is called.
fn person_name(name: &str) -> bool {
    !name.trim().is_empty() && name.chars().count() <= 128 && !name.chars().any(char::is_control)
}

/// Who reads a source of files: `options.person` or `options.readers`,
/// exactly one of the two (ADR 36).
fn holder(entry: &ServiceEntry) -> Result<paapeos_core::files::Holder, String> {
    use paapeos_core::files::Holder;
    let person = entry.string("person").map_err(|e| e.to_string())?;
    let readers = entry.strings("readers").map_err(|e| e.to_string())?;
    match (person, readers) {
        (Some(person), None) if person_name(&person) => Ok(Holder::Person(person)),
        (Some(_), None) => Err("options.person is not a person's name".to_string()),
        (None, Some(readers)) if !readers.is_empty() && readers.iter().all(|r| person_name(r)) => {
            Ok(Holder::Shared(readers))
        }
        (None, Some(_)) => {
            Err("options.readers must name at least one person, each a person's name".to_string())
        }
        (Some(_), Some(_)) => Err(
            "options.person and options.readers cannot both be set: a source is one person's or shared"
                .to_string(),
        ),
        (None, None) => Err(
            "options.person (whose folder it is) or options.readers (who shares it) is required"
                .to_string(),
        ),
    }
}

/// The ids a source of files cannot have: they are routes of their own
/// under `/api/v1/files/`.
const FILES_RESERVED_IDS: [&str; 3] = ["search", "ui", "recent"];

/// Who may change a source of files, and what: `options.writers`, by person,
/// and `options.agents`, by the person whose programs they are (ADR 93).
/// `None` while the operator wrote neither: the source is read only.
fn writing(
    entry: &ServiceEntry,
    holder: &paapeos_core::files::Holder,
    editor: Arc<dyn paapeos_core::files::FileEditor>,
) -> Result<Option<paapeos_core::files::Writing>, String> {
    use paapeos_core::files::{FileRight, Writing};
    let table = |key: &str| {
        let named = entry
            .string_lists(key)
            .map_err(|e| e.to_string())?
            .unwrap_or_default();
        let mut rights = std::collections::BTreeMap::new();
        for (person, words) in named {
            if !holder.admits(&person) {
                return Err(format!(
                    "options.{key} names {person}, who does not read this source: options.person or options.readers must name them too"
                ));
            }
            let given = FileRight::parse_all(&words).map_err(|word| {
                let words = FileRight::ALL.map(FileRight::slug).join(", ");
                format!("options.{key} gives {person} \"{word}\", which is none of: {words}, all")
            })?;
            rights.insert(person, given);
        }
        Ok(rights)
    };
    let people = table("writers")?;
    let programs = table("agents")?;
    if let Some(person) = programs.keys().find(|person| !people.contains_key(*person)) {
        return Err(format!(
            "options.agents names {person}, whom options.writers does not: a program never does more than its person"
        ));
    }
    Ok((!people.is_empty()).then_some(Writing {
        editor,
        people,
        programs,
    }))
}

fn files_source<S>(entry: &ServiceEntry, source: S) -> Result<Plug, String>
where
    S: paapeos_core::files::FileLibrary + paapeos_core::files::FileEditor + 'static,
{
    if FILES_RESERVED_IDS.contains(&entry.id.as_str()) {
        return Err(format!(
            "a source of files cannot be called {}: /api/v1/files/{} is a route of its own",
            entry.id, entry.id
        ));
    }
    let holder = holder(entry)?;
    let source = Arc::new(source);
    Ok(Plug {
        files: Some(paapeos_core::files::FileSource {
            service: entry.id.clone(),
            name: entry.display_name().to_string(),
            writing: writing(entry, &holder, source.clone())?,
            holder,
            library: source,
        }),
        ..Plug::default()
    })
}

fn folder(entry: &ServiceEntry, _: &Build<'_>) -> Result<Plug, String> {
    let path = entry
        .string("path")
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "options.path is required: the folder to read".to_string())?;
    let path = PathBuf::from(path);
    if !path.is_absolute() {
        return Err("options.path must be an absolute path".to_string());
    }
    files_source(entry, crate::folder::Folder::new(path))
}

/// How long one call of an SMB source may take: the HTTP time limit, which
/// is below the use cases' own (a second more), so the adapter gives up,
/// and drops its session, before the call is cut from above.
fn smb_timeout(http: &HttpSettings) -> std::time::Duration {
    std::time::Duration::from_secs(http.timeout_seconds.max(1))
}

fn smb(entry: &ServiceEntry, cx: &Build<'_>) -> Result<Plug, String> {
    use crate::smb::{Encryption, Smb, SmbSettings};
    let encryption = match entry
        .string("encryption")
        .map_err(|e| e.to_string())?
        .as_deref()
    {
        None | Some("offered") => Encryption::WhenOffered,
        Some("required") => Encryption::Required,
        Some(_) => return Err("options.encryption is offered or required".to_string()),
    };
    let user = entry
        .string("user")
        .map_err(|e| e.to_string())?
        .unwrap_or_default();
    let domain = entry
        .string("domain")
        .map_err(|e| e.to_string())?
        .unwrap_or_default();
    let settings = SmbSettings::from_url(
        url(entry),
        &user,
        &domain,
        required_token(entry)?,
        encryption,
        smb_timeout(cx.http),
    )?;
    files_source(entry, Smb::new(settings))
}

fn comfyui(entry: &ServiceEntry, cx: &Build<'_>) -> Result<Plug, String> {
    Ok(Plug {
        images: Some(paapeos_core::studio::images::GeneratorEntry {
            service: entry.id.clone(),
            name: entry.display_name().to_string(),
            generator: Arc::new(ComfyUi::new(cx.client.clone(), url(entry))),
        }),
        ..Plug::default()
    })
}

fn cert_manager(entry: &ServiceEntry, cx: &Build<'_>) -> Result<Plug, String> {
    use crate::exposure::issuers::{AuthoritySource, CertManager};
    let cluster = KubernetesSettings {
        url: entry.url.clone(),
        token_file: entry.token_file.clone(),
        ca_file: entry
            .string("ca_file")
            .map_err(|e| e.to_string())?
            .map(PathBuf::from),
        discover_ingresses: false,
        longhorn: false,
        endpoints: false,
    };
    let file = entry.string("authority_file").map_err(|e| e.to_string())?;
    let map = entry
        .string("authority_config_map")
        .map_err(|e| e.to_string())?;
    let authority = match (file, map) {
        (Some(_), Some(_)) => {
            return Err(
                "give options.authority_file or options.authority_config_map, not both".into(),
            )
        }
        (Some(file), None) => AuthoritySource::File(PathBuf::from(file)),
        (None, Some(map)) => AuthoritySource::config_map(&map).ok_or(
            "options.authority_config_map is namespace/name/key, such as trust/ca-bundle/ca.crt",
        )?,
        (None, None) => AuthoritySource::None,
    };
    let kubernetes =
        Arc::new(Kubernetes::from_config(&cluster, cx.http).map_err(|error| error.to_string())?);
    Ok(Plug {
        issuer: Some(Arc::new(CertManager::new(kubernetes, authority))),
        ..Plug::default()
    })
}

fn certificate_files(entry: &ServiceEntry, _: &Build<'_>) -> Result<Plug, String> {
    let authority = entry
        .string("authority_file")
        .map_err(|e| e.to_string())?
        .ok_or("the certificate-files adapter needs options.authority_file")?;
    let issued = entry
        .string("issued_dir")
        .map_err(|e| e.to_string())?
        .map(PathBuf::from);
    Ok(Plug {
        issuer: Some(Arc::new(crate::exposure::issuers::CertificateFiles::new(
            entry.display_name(),
            PathBuf::from(authority),
            issued,
        ))),
        ..Plug::default()
    })
}

fn acme(entry: &ServiceEntry, cx: &Build<'_>) -> Result<Plug, String> {
    use crate::acme::{acme_dns::AcmeDns, client, cloudflare, dns01::DnsChallenge, rfc2136};
    let text = |key: &str| entry.string(key).map_err(|e| e.to_string());
    let needed =
        |key: &str| text(key)?.ok_or_else(|| format!("the acme adapter needs options.{key}"));
    if entry.boolean("agree_terms").map_err(|e| e.to_string())? != Some(true) {
        return Err(
            "read the authority's terms of service, then set options.agree_terms = true".into(),
        );
    }
    let token_file = entry.token_file.clone().ok_or("no token_file")?;
    let kind = needed("dns")?;
    let own: &[&str] = match kind.as_str() {
        "rfc2136" => &["server", "zone", "key_name", "algorithm"],
        "cloudflare" => &[],
        "acme-dns" => &["username", "subdomain"],
        _ => return Err("options.dns is rfc2136, cloudflare or acme-dns".into()),
    };
    for key in [
        "server",
        "zone",
        "key_name",
        "algorithm",
        "username",
        "subdomain",
    ] {
        if !own.contains(&key) && text(key)?.is_some() {
            return Err(format!("options.{key} is not used with dns = \"{kind}\""));
        }
    }
    if entry.url.is_some() != (kind == "acme-dns") {
        return Err("url is the address of the acme-dns server: only dns = \"acme-dns\" takes it, and it needs it".into());
    }
    let dns: Box<dyn DnsChallenge> = match kind.as_str() {
        "rfc2136" => Box::new(
            rfc2136::Rfc2136::new(
                &needed("server")?,
                &needed("zone")?,
                &needed("key_name")?,
                text("algorithm")?.as_deref().unwrap_or("hmac-sha256"),
                token_file,
                Duration::from_secs(cx.http.timeout_seconds.max(1)),
            )
            .map_err(|e| e.to_string())?,
        ),
        "cloudflare" => Box::new(cloudflare::Cloudflare::new(
            cx.client.clone(),
            cloudflare::API,
            token_file,
        )),
        _ => Box::new(AcmeDns::new(
            cx.client.clone(),
            url(entry),
            &needed("username")?,
            &needed("subdomain")?,
            token_file,
        )),
    };
    let names = entry
        .strings("names")
        .map_err(|e| e.to_string())?
        .unwrap_or_default();
    if kind == "acme-dns" && names.len() > 2 {
        return Err(
            "acme-dns keeps two records for each account: at most two options.names".into(),
        );
    }
    let resolver = paapeos_core::config::resolver_address(&needed("resolver")?)
        .ok_or("options.resolver is an address, such as 192.0.2.53 or 192.0.2.53:5353")?;
    let settings = client::Settings::new(
        &entry.id,
        entry.display_name(),
        names,
        text("directory")?,
        text("contact")?,
        PathBuf::from(needed("state_dir")?),
        resolver,
    )?;
    let client = Arc::new(client::AcmeClient::new(cx.client.clone(), settings, dns));
    Ok(Plug {
        issuer: Some(client.clone()),
        renewer: Some(client),
        ..Plug::default()
    })
}

/// Where a proxy outside a cluster answers, and how to sign in to its API.
fn proxy(
    entry: &ServiceEntry,
) -> Result<
    (
        crate::exposure::traefik::Front,
        crate::exposure::traefik::Login,
    ),
    String,
> {
    use crate::exposure::traefik::{front_address, Front, Login};
    let addresses = entry
        .strings("addresses")
        .map_err(|e| e.to_string())?
        .unwrap_or_default()
        .iter()
        .map(|given| front_address(given))
        .collect::<Result<Vec<String>, String>>()?;
    let front = Front {
        addresses,
        sees_clients: entry.boolean("sees_clients").map_err(|e| e.to_string())?,
    };
    let login = Login {
        username: entry.string("username").map_err(|e| e.to_string())?,
        token_file: entry.token_file.clone(),
    };
    if login.username.is_some() && login.token_file.is_none() {
        return Err("options.username needs a token_file with the password".into());
    }
    Ok((front, login))
}

fn caddy(entry: &ServiceEntry, cx: &Build<'_>) -> Result<Plug, String> {
    let (front, login) = proxy(entry)?;
    let client = cx.client.clone();
    let proxy = crate::exposure::caddy::Caddy::new(client, url(entry), login, front);
    let proxy = Arc::new(proxy);
    Ok(Plug {
        routes: Some(proxy.clone()),
        enforcer: Some(proxy),
        ..Plug::default()
    })
}

fn traefik(entry: &ServiceEntry, cx: &Build<'_>) -> Result<Plug, String> {
    use crate::exposure::traefik::Traefik;
    let (front, login) = proxy(entry)?;
    let dir = entry
        .string("dynamic_dir")
        .map_err(|e| e.to_string())?
        .map(PathBuf::from);
    if dir.as_ref().is_some_and(|dir| !dir.is_absolute()) {
        return Err("options.dynamic_dir must be an absolute path".into());
    }
    let proxy = Traefik::new(cx.client.clone(), url(entry), login, front);
    let Some(dir) = dir else {
        return Ok(Plug {
            routes: Some(Arc::new(proxy)),
            ..Plug::default()
        });
    };
    // A second less than the use case gives, so that its own answer comes.
    let patience = Duration::from_secs(cx.http.timeout_seconds.max(1));
    let proxy = Arc::new(proxy.applying(dir, patience));
    Ok(Plug {
        routes: Some(proxy.clone()),
        enforcer: Some(proxy),
        ..Plug::default()
    })
}

/// `options.machine`: the address of a tunnel daemon's own machine.
fn daemon_machine(entry: &ServiceEntry) -> Result<Option<std::net::IpAddr>, String> {
    let Some(given) = entry.string("machine").map_err(|e| e.to_string())? else {
        return Ok(None);
    };
    given
        .parse::<std::net::IpAddr>()
        .ok()
        .filter(|address| !address.is_loopback() && !address.is_unspecified())
        .map(Some)
        .ok_or_else(|| {
            format!("options.machine: {given:?} is not the IP address of a machine on the local network")
        })
}

fn cloudflared(entry: &ServiceEntry, cx: &Build<'_>) -> Result<Plug, String> {
    let daemon = crate::exposure::tunnels::Cloudflared::new(
        cx.client.clone(),
        url(entry),
        daemon_machine(entry)?,
    );
    Ok(Plug {
        routes: Some(Arc::new(daemon)),
        ..Plug::default()
    })
}

fn frp(entry: &ServiceEntry, cx: &Build<'_>) -> Result<Plug, String> {
    let username = entry.string("username").map_err(|e| e.to_string())?;
    match (&username, &entry.token_file) {
        (Some(_), None) => {
            return Err("options.username needs a token_file with the password".into())
        }
        (None, Some(_)) => return Err("token_file (the password) needs options.username".into()),
        _ => {}
    }
    let login = crate::exposure::traefik::Login {
        username,
        token_file: entry.token_file.clone(),
    };
    let daemon = crate::exposure::tunnels::Frp::new(
        cx.client.clone(),
        url(entry),
        login,
        daemon_machine(entry)?,
    );
    Ok(Plug {
        routes: Some(Arc::new(daemon)),
        ..Plug::default()
    })
}

fn adguard_home(entry: &ServiceEntry, cx: &Build<'_>) -> Result<Plug, String> {
    let username = entry.string("username").map_err(|e| e.to_string())?;
    let login = match (username, entry.token_file.clone()) {
        (Some(username), Some(password_file)) => Some(crate::network::adguard::Login {
            username,
            password_file,
        }),
        (None, None) => None,
        (Some(_), None) => {
            return Err("options.username needs a token_file with the password".into())
        }
        (None, Some(_)) => return Err("token_file (the password) needs options.username".into()),
    };
    Ok(Plug {
        filter: Some(Arc::new(crate::network::adguard::AdGuardHome::new(
            cx.client.clone(),
            url(entry),
            login,
        ))),
        ..Plug::default()
    })
}

fn pihole(entry: &ServiceEntry, cx: &Build<'_>) -> Result<Plug, String> {
    Ok(Plug {
        filter: Some(Arc::new(crate::network::pihole::PiHole::new(
            cx.client.clone(),
            url(entry),
            entry.token_file.clone(),
        ))),
        ..Plug::default()
    })
}

/// The option `public_url`: the address people open a service at.
fn public_url(entry: &ServiceEntry) -> Result<Option<String>, String> {
    let public = entry.string("public_url").map_err(|e| e.to_string())?;
    let web = |url: &str| url.starts_with("https://") || url.starts_with("http://");
    if public.as_deref().is_some_and(|url| !web(url)) {
        return Err("options.public_url must be an http or https address".into());
    }
    Ok(public)
}

fn headscale(entry: &ServiceEntry, cx: &Build<'_>) -> Result<Plug, String> {
    let public_url = public_url(entry)?;
    Ok(Plug {
        access: Some(Arc::new(crate::network::headscale::Headscale::new(
            cx.client.clone(),
            url(entry),
            public_url.as_deref(),
            entry.string("user").map_err(|e| e.to_string())?,
            required_token(entry)?,
        ))),
        ..Plug::default()
    })
}

fn tailscale(entry: &ServiceEntry, cx: &Build<'_>) -> Result<Plug, String> {
    let tailnet = entry.string("tailnet").map_err(|e| e.to_string())?;
    if let Some(tailnet) = &tailnet {
        let plain = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '.' | '_' | '@');
        if tailnet.len() > 253 || !tailnet.chars().all(plain) || tailnet.chars().all(|c| c == '.') {
            return Err(
                "options.tailnet must be a tailnet id (\"T1234CNTRL\"), its legacy name or \"-\""
                    .into(),
            );
        }
    }
    Ok(Plug {
        access: Some(Arc::new(crate::network::tailscale::Tailscale::new(
            cx.client.clone(),
            entry.url.as_deref(),
            tailnet,
            crate::network::tailscale::Credential {
                token_file: required_token(entry)?,
                oauth_client_id: entry.string("oauth_client_id").map_err(|e| e.to_string())?,
            },
        ))),
        ..Plug::default()
    })
}

fn sunshine(entry: &ServiceEntry, cx: &Build<'_>) -> Result<Plug, String> {
    let text = |key| entry.string(key).map_err(|error| error.to_string());
    let wake_seconds = match entry.options.get("wake_seconds") {
        None => None,
        Some(value) => Some(
            value
                .as_integer()
                .and_then(|seconds| u64::try_from(seconds).ok())
                .ok_or("options.wake_seconds must be a whole number")?,
        ),
    };
    let apps = match entry.options.get("apps") {
        None => Vec::new(),
        Some(apps) => apps
            .as_array()
            .ok_or("options.apps must be a list")?
            .iter()
            .map(declared_app)
            .collect::<Result<_, _>>()?,
    };
    let certificate = text("certificate_file")?.map(PathBuf::from);
    let admin =
        match (text("username")?, entry.token_file.clone()) {
            (Some(username), Some(password_file)) => Some(Admin {
                url: text("admin_url")?,
                username,
                password_file,
                client: match &certificate {
                    Some(file) => crate::pinned::client(cx.http, file)?,
                    None => cx.client.clone(),
                },
            }),
            (None, None) if certificate.is_none() && text("admin_url")?.is_none() => None,
            _ => return Err(
                "ending what it streams needs options.username and a token_file with the password"
                    .into(),
            ),
        };
    let options = SunshineOptions {
        mac: text("mac")?,
        broadcast: text("broadcast")?,
        apps,
        wake_seconds,
        admin,
    };
    Ok(Plug {
        gaming: Some(Arc::new(Sunshine::new(
            cx.client.clone(),
            url(entry),
            entry.display_name(),
            options,
        )?)),
        ..Plug::default()
    })
}

fn gbs_control(entry: &ServiceEntry, _: &Build<'_>) -> Result<Plug, String> {
    let port = match entry.options.get("socket_port") {
        None => None,
        Some(value) => Some(
            value
                .as_integer()
                .and_then(|port| u16::try_from(port).ok())
                .filter(|port| *port > 0)
                .ok_or("options.socket_port must be a port number")?,
        ),
    };
    let consoles = match entry.options.get("consoles") {
        None => Vec::new(),
        Some(value) => value.clone().try_into().map_err(|_| {
            "options.consoles must be a list of { name, slot, input }, all text".to_string()
        })?,
    };
    Ok(Plug {
        converter: Some(Arc::new(GbsControl::new(
            url(entry),
            entry.display_name(),
            GbsControlOptions {
                consoles,
                socket_port: port,
            },
        )?)),
        ..Plug::default()
    })
}

fn romm(entry: &ServiceEntry, cx: &Build<'_>) -> Result<Plug, String> {
    let public_url = entry.string("public_url").map_err(|e| e.to_string())?;
    if let Some(public) = &public_url {
        if !(public.starts_with("https://") || public.starts_with("http://")) {
            return Err("options.public_url must be an http or https address".into());
        }
    }
    let games = Romm::new(
        cx.client.clone(),
        url(entry),
        entry.name.as_deref(),
        required_token(entry)?,
    )
    .with_page(romm_page(entry, public_url.as_deref()));
    Ok(Plug {
        games: Some(Arc::new(games)),
        ..Plug::default()
    })
}

/// Where people open a game of a `RomM` service: `public_url`, or `url`
/// when the owner listed the service among the apps (`category`), which
/// says it is a page people open. `url` alone may reach only this server.
fn romm_page<'a>(entry: &'a ServiceEntry, public_url: Option<&'a str>) -> Option<&'a str> {
    public_url.or_else(|| entry.category.as_ref().map(|_| url(entry)))
}

fn kavita(entry: &ServiceEntry, cx: &Build<'_>) -> Result<Plug, String> {
    Ok(Plug {
        reading: Some(Arc::new(Kavita::new(
            cx.client.clone(),
            url(entry),
            entry.name.as_deref(),
            required_token(entry)?,
        ))),
        ..Plug::default()
    })
}

fn wg_easy(entry: &ServiceEntry, cx: &Build<'_>) -> Result<Plug, String> {
    let Some(username) = entry.string("username").map_err(|e| e.to_string())? else {
        return Err("options.username (a user of the web interface) is required".into());
    };
    Ok(Plug {
        access: Some(Arc::new(crate::network::wg_easy::WgEasy::new(
            cx.client.clone(),
            url(entry),
            entry.string("endpoint").map_err(|e| e.to_string())?,
            crate::network::wg_easy::Login {
                username,
                password_file: required_token(entry)?,
            },
        ))),
        ..Plug::default()
    })
}

fn miniflux(entry: &ServiceEntry, cx: &Build<'_>) -> Result<Plug, String> {
    Ok(Plug {
        news: Some(Arc::new(Miniflux::new(
            cx.client.clone(),
            url(entry),
            entry.name.as_deref(),
            required_token(entry)?,
        ))),
        ..Plug::default()
    })
}

fn opnsense(entry: &ServiceEntry, cx: &Build<'_>) -> Result<Plug, String> {
    let outside = entry
        .strings("outside")
        .map_err(|e| e.to_string())?
        .unwrap_or_else(|| vec!["wan".to_string()]);
    Ok(Plug {
        firewall: Some(Arc::new(crate::network::opnsense::OpnSense::new(
            cx.client.clone(),
            url(entry),
            required_token(entry)?,
            outside,
        ))),
        ..Plug::default()
    })
}

fn newpipe(_: &ServiceEntry, _: &Build<'_>) -> Result<Plug, String> {
    Ok(Plug {
        video_links: true,
        ..Plug::default()
    })
}

fn web(_entry: &ServiceEntry, _cx: &Build<'_>) -> Result<Plug, String> {
    Ok(Plug::default())
}

/// The adapter called `name`, if this build ships one.
///
/// # Examples
///
/// ```
/// use paapeos_providers::registry::find;
///
/// assert!(find("prometheus").is_some());
/// assert!(find("no-such-adapter").is_none());
/// ```
pub fn find(name: &str) -> Option<&'static Adapter> {
    ADAPTERS.iter().find(|adapter| adapter.name == name)
}

/// The adapters this build of paapeOS ships, for people and agents to read.
pub fn adapters() -> Vec<AdapterInfo> {
    ADAPTERS
        .iter()
        .map(|adapter| AdapterInfo {
            name: adapter.name.to_string(),
            summary: adapter.summary.to_string(),
            capabilities: adapter.capabilities.to_vec(),
            needs_url: adapter.needs_url,
            options: adapter.options.iter().map(|key| key.to_string()).collect(),
            token: adapter.token,
            accounts: adapter.accounts,
        })
        .collect()
}

/// Builds every configured service. Fails on the first service that is wrong,
/// naming it, so a bad configuration never starts half-working.
///
/// The returned [`Providers`] always has the HTTP prober and the DNS
/// client, whatever is configured.
///
/// # Errors
///
/// A message that names the service (`services "id": ...`) when its adapter
/// is unknown, a required `url` or `token_file` is missing, a `token_file`
/// is given to an adapter that sends no token, an option is unknown or
/// invalid, or a second service provides the vault, which only one may.
///
/// # Examples
///
/// ```
/// use paapeos_core::config::Config;
/// use paapeos_providers::http::HttpSettings;
/// use paapeos_providers::registry::build;
///
/// let config = Config::from_toml(
///     "[[services]]\nid = \"metrics\"\nadapter = \"prometheus\"\nurl = \"http://10.0.0.5:9090\"\n",
/// )?;
/// let (_providers, services) = build(&config.services, &HttpSettings::default())?;
/// assert_eq!(services[0].adapter, "prometheus");
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
pub fn build(
    services: &[ServiceEntry],
    http_settings: &HttpSettings,
) -> Result<(Providers, Vec<ServiceInfo>), String> {
    let client = http::client(http_settings, None).map_err(|error| error.to_string())?;
    let cx = Build {
        client: &client,
        http: http_settings,
    };
    let mut providers = Providers {
        prober: Some(Arc::new(HttpProber::new(client.clone())) as Arc<dyn AppProber>),
        network_prober: Some(Arc::new(NetProber::new(client.clone())) as Arc<dyn NetworkProber>),
        dns: Some(Arc::new(UdpDns::new(Duration::from_secs(
            http_settings.timeout_seconds.clamp(1, 3),
        ))) as Arc<dyn DnsClient>),
        ..Providers::default()
    };
    let mut built = Vec::new();
    for entry in services {
        let fail = |reason: String| format!("services \"{}\": {reason}", entry.id);
        let Some(adapter) = find(&entry.adapter) else {
            let known: Vec<&str> = ADAPTERS.iter().map(|adapter| adapter.name).collect();
            return Err(fail(format!(
                "unknown adapter \"{}\". Known adapters: {}",
                entry.adapter,
                known.join(", ")
            )));
        };
        if adapter.needs_url && entry.url.is_none() {
            return Err(fail(format!("the {} adapter needs a url", adapter.name)));
        }
        if let Some(url) = &entry.url {
            let scheme = adapter_scheme(adapter.name);
            let fits = match scheme {
                Some(scheme) => url.starts_with(&format!("{scheme}://")),
                None => paapeos_core::config::is_http_url(url),
            };
            if !fits {
                return Err(fail(format!(
                    "url must start with {}",
                    scheme.map_or("http:// or https://".to_string(), |s| format!("{s}://"))
                )));
            }
        }
        match (adapter.token, entry.token_file.is_some()) {
            (TokenUse::None, true) => {
                return Err(fail(format!(
                    "the {} adapter sends no token; remove token_file",
                    adapter.name
                )))
            }
            (TokenUse::Required, false) => {
                return Err(fail(format!(
                    "the {} adapter needs a token_file",
                    adapter.name
                )))
            }
            _ => {}
        }
        let unknown = entry.unknown_options(adapter.options);
        if !unknown.is_empty() {
            return Err(fail(format!(
                "the {} adapter has no option {}",
                adapter.name,
                unknown.join(", ")
            )));
        }
        let mut plug = (adapter.build)(entry, &cx).map_err(&fail)?;
        let capabilities = plug.capabilities();
        if let Some(firewall) = plug.firewall.take() {
            providers.firewalls.push(Source::new(
                entry.id.clone(),
                entry.display_name(),
                firewall,
            ));
        }
        if let Some(access) = plug.access.take() {
            providers
                .access
                .push(Source::new(entry.id.clone(), entry.display_name(), access));
        }
        if let Some(issuer) = plug.issuer.take() {
            providers
                .issuers
                .push(Source::new(entry.id.clone(), entry.display_name(), issuer));
        }
        if let Some(renewer) = plug.renewer.take() {
            providers
                .renewers
                .push(Source::new(entry.id.clone(), entry.display_name(), renewer));
        }
        if let Some(routes) = plug.routes.take() {
            providers
                .routes
                .push(Source::new(entry.id.clone(), entry.display_name(), routes));
        }
        if let Some(enforcer) = plug.enforcer.take() {
            providers.enforcers.push(Source::new(
                entry.id.clone(),
                entry.display_name(),
                enforcer,
            ));
        }
        if let Some(packages) = plug.packages.take() {
            providers.packages.push(Source::new(
                entry.id.clone(),
                entry.display_name(),
                packages,
            ));
        }
        if let Some(filter) = plug.filter.take() {
            providers
                .filters
                .push(Source::new(entry.id.clone(), entry.display_name(), filter));
        }
        plug_in(&mut providers, &entry.id, plug).map_err(&fail)?;
        built.push(ServiceInfo {
            name: entry.display_name().to_string(),
            adapter: adapter.name.to_string(),
            modules: modules_of(&capabilities),
            capabilities,
            health_url: entry.health_url(),
            url: entry.url.clone(),
            url_is_page: adapter.url_is_page,
            runs_on: entry.runs_on.clone(),
            place: entry.place,
            id: entry.id.clone(),
        });
    }
    Ok((providers, built))
}

fn plug_in(providers: &mut Providers, source: &str, plug: Plug) -> Result<(), String> {
    fn sourced<T: ?Sized>(list: &mut Vec<Sourced<T>>, source: &str, value: Option<Arc<T>>) {
        list.extend(value.map(|provider| Sourced::new(source, provider)));
    }
    fn one<T>(
        slot: &mut Option<T>,
        value: Option<T>,
        capability: Capability,
    ) -> Result<(), String> {
        match (slot.as_ref(), value) {
            (_, None) => Ok(()),
            (None, value) => {
                *slot = value;
                Ok(())
            }
            (Some(_), Some(_)) => Err(format!(
                "another service already provides {}; one at a time is supported for it",
                capability.slug()
            )),
        }
    }
    let of = |provider| Sourced::new(source, provider);
    one(&mut providers.vault, plug.vault.map(of), Capability::Vault)?;
    let of = |provider| Sourced::new(source, provider);
    one(&mut providers.home, plug.home.map(of), Capability::Home)?;
    sourced(&mut providers.machines, source, plug.machines);
    sourced(&mut providers.alerts, source, plug.alerts);
    sourced(&mut providers.checks, source, plug.checks);
    sourced(&mut providers.cluster, source, plug.cluster);
    sourced(&mut providers.control, source, plug.control);
    sourced(&mut providers.diagnostics, source, plug.diagnostics);
    sourced(&mut providers.volumes, source, plug.volumes);
    sourced(&mut providers.models, source, plug.models);
    sourced(&mut providers.code, source, plug.code);
    sourced(&mut providers.media, source, plug.media);
    sourced(&mut providers.downloads, source, plug.downloads);
    sourced(&mut providers.wanted, source, plug.wanted);
    sourced(&mut providers.requests, source, plug.requests);
    sourced(&mut providers.indexers, source, plug.indexers);
    sourced(&mut providers.subtitles, source, plug.subtitles);
    sourced(&mut providers.bandwidth, source, plug.bandwidth);
    sourced(&mut providers.speed_tests, source, plug.speed_tests);
    sourced(&mut providers.finance, source, plug.finance);
    sourced(&mut providers.fitness, source, plug.fitness);
    sourced(&mut providers.reading, source, plug.reading);
    sourced(&mut providers.news, source, plug.news);
    sourced(&mut providers.inboxes, source, plug.inbox);
    sourced(&mut providers.games, source, plug.games);
    sourced(&mut providers.gaming, source, plug.gaming);
    sourced(&mut providers.converters, source, plug.converter);
    sourced(&mut providers.projects, source, plug.projects);
    providers.photos.extend(plug.photos);
    providers.images.extend(plug.images);
    providers.files.extend(plug.files);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    const FOLDER_ROOT: &str = "C:/srv";
    #[cfg(not(windows))]
    const FOLDER_ROOT: &str = "/srv";

    fn built(raw: &str) -> Result<(Providers, Vec<ServiceInfo>), String> {
        let config = paapeos_core::config::Config::from_toml(raw).expect("valid file");
        build(&config.services, &HttpSettings::default())
    }

    #[test]
    fn an_adapter_says_whether_its_address_is_a_page() {
        assert!(find("vaultwarden").unwrap().url_is_page);
        assert!(find("web").unwrap().url_is_page);
        assert!(!find("docker").unwrap().url_is_page);
        assert!(!find("openai").unwrap().url_is_page);
        let raw = "[[services]]\nid = \"engine\"\nadapter = \"docker\"\nurl = \"http://h\"\n";
        let (_, services) = built(raw).unwrap();
        assert!(!services[0].url_is_page);
    }

    #[test]
    fn a_game_links_only_to_an_address_people_open() {
        let page = |lines: &str| {
            let raw = format!(
                "[[services]]\nid = \"romm\"\nadapter = \"romm\"\n\
                 url = \"http://192.0.2.7\"\ntoken_file = \"/run/k\"\n{lines}"
            );
            let config = paapeos_core::config::Config::from_toml(&raw).expect("valid file");
            let entry = &config.services[0];
            let public = entry.string("public_url").expect("a string");
            romm_page(entry, public.as_deref()).map(str::to_string)
        };
        // `url` alone may be an address only this server reaches.
        assert_eq!(page(""), None);
        // Listed among the apps: `url` is a page people open.
        assert_eq!(
            page("category = \"games\"\n").as_deref(),
            Some("http://192.0.2.7")
        );
        assert_eq!(
            page("category = \"games\"\n[services.options]\npublic_url = \"https://games.example.org\"\n")
                .as_deref(),
            Some("https://games.example.org")
        );
        assert!(built(
            "[[services]]\nid = \"romm\"\nadapter = \"romm\"\nurl = \"http://h\"\n\
             token_file = \"/run/k\"\n[services.options]\npublic_url = \"games.example.org\"\n"
        )
        .is_err());
    }

    #[test]
    fn adapter_names_are_unique_and_single_capabilities_are_marked() {
        let mut names: Vec<&str> = ADAPTERS.iter().map(|adapter| adapter.name).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), ADAPTERS.len());
        assert!(Capability::Media.many());
        assert!(Capability::Machines.many() && Capability::Cluster.many());
        assert!(!Capability::Vault.many());
    }

    #[test]
    fn the_reference_table_says_the_accounts_of_every_adapter() {
        let page = include_str!("../../../docs/reference/adapters.md");
        let summary = page
            .split("\n## ")
            .find(|section| section.starts_with("Summary"))
            .expect("a summary");
        let mut lines = summary.lines().filter(|line| line.starts_with('|'));
        let cells = |line: &str| -> Vec<String> {
            let inner = line.trim_matches('|').split('|');
            inner.map(|cell| cell.trim().to_string()).collect()
        };
        let heads = cells(lines.next().expect("a heading"));
        let at = heads.iter().position(|head| head == "Accounts");
        let at = at.expect("a column Accounts");
        let mut documented: Vec<(String, String)> = lines
            .skip(1)
            .map(|line| {
                let row = cells(line);
                (row[0].trim_matches('`').to_string(), row[at].clone())
            })
            .collect();
        let mut shipped: Vec<(String, String)> = ADAPTERS
            .iter()
            .map(|adapter| (adapter.name.into(), adapter.accounts.slug().into()))
            .collect();
        documented.sort_unstable();
        shipped.sort_unstable();
        assert_eq!(documented, shipped);
    }

    #[test]
    fn a_tailnet_needs_no_url_and_a_token_and_names_a_plain_tailnet() {
        let raw = "[[services]]\nid = \"ts\"\nadapter = \"tailscale\"\ntoken_file = \"/run/k\"\n";
        let (providers, _) = built(raw).expect("builds without url");
        assert_eq!(providers.access.len(), 1);
        assert!(providers.access[0].port.read_only());
        let no_token = "[[services]]\nid = \"ts\"\nadapter = \"tailscale\"\n";
        assert!(built(no_token).is_err());
        let bad = format!("{raw}[services.options]\ntailnet = \"..\"\n");
        assert!(built(&bad).err().unwrap().contains("options.tailnet"));
        let slash = format!("{raw}[services.options]\ntailnet = \"a/b\"\n");
        assert!(built(&slash).is_err());
        let good = format!(
            "{raw}[services.options]\ntailnet = \"T1234CNTRL\"\noauth_client_id = \"kAbC1CNTRL\"\n"
        );
        assert!(built(&good).is_ok());
    }

    #[test]
    fn a_video_converter_is_built_only_at_a_private_address() {
        let converter = |address: &str, options: &str| {
            built(&format!(
                "[[services]]\nid = \"converter\"\nadapter = \"gbs-control\"\nurl = \"http://{address}\"\n[services.options]\n{options}\n"
            ))
        };
        let consoles = "consoles = [{ name = \"Console\", slot = \"B\", input = \"HDMI 2\" }]";
        let (providers, services) = converter("192.168.77.9", consoles).expect("private");
        assert_eq!(services[0].capabilities, vec![Capability::Consoles]);
        assert_eq!(providers.converters[0].source, "converter");
        assert_eq!(providers.converters[0].provider.consoles()[0].slot, "B");
        let public = converter("9.9.9.9", consoles).err().expect("refused");
        assert!(
            public.contains("services \"converter\"") && public.contains("private address"),
            "{public}"
        );
        let shape = "consoles = [{ name = \"Console\", slot = 1, input = \"HDMI 2\" }]";
        let port = format!("{consoles}\nsocket_port = 0");
        for (options, says) in [
            ("", "options.consoles"),
            (shape, "options.consoles"),
            (port.as_str(), "options.socket_port"),
        ] {
            let error = converter("127.0.0.1", options).err().expect(options);
            assert!(error.contains(says), "{error}");
        }
    }

    #[test]
    fn a_jellyfin_server_says_what_to_open_unless_told() {
        let raw = "[[services]]\nid = \"films\"\nadapter = \"jellyfin\"\nurl = \"http://192.0.2.10:8096\"\ntoken_file = \"/run/t\"\n";
        let tizen = |raw: &str| {
            let (providers, _) = built(raw).expect("it builds");
            let media = &providers.media[0].provider;
            assert_eq!(media.catalog_id(), Some("films"));
            let mut apps = media.player_apps().into_iter();
            apps.find(|app| app.platform == "tizen").map(|app| app.id)
        };
        assert_eq!(tizen(raw).as_deref(), Some("AprZAARz4r.Jellyfin"));
        let set = format!(
            "{raw}[services.options]\nuser = \"ana\"\nplayer_apps = \"tizen=Abc123.player\"\n"
        );
        assert_eq!(tizen(&set).as_deref(), Some("Abc123.player"));
        for (option, value) in [("player_apps", "\"tizen\""), ("user", "true")] {
            let bad = format!("{raw}[services.options]\n{option} = {value}\n");
            let error = built(&bad).err().expect("refused");
            assert!(error.contains(option), "{error}");
        }
    }

    #[test]
    fn a_media_server_says_what_to_open_and_where_players_reach_it() {
        let raw = "[[services]]\nid = \"films\"\nadapter = \"plex\"\nurl = \"http://192.0.2.10:32400\"\ntoken_file = \"/run/t\"\n";
        let (providers, _) = built(raw).expect("no option is needed");
        let apps = providers.media[0].provider.player_apps();
        assert!(apps.iter().any(|app| app.platform == "tizen"));
        let set = format!(
            "{raw}[services.options]\nplayer_url = \"https://media.example.org\"\nplayer_apps = \"tizen=Abc123.player\"\n"
        );
        let (providers, _) = built(&set).expect("both options");
        let apps = providers.media[0].provider.player_apps();
        let tizen = apps.iter().find(|app| app.platform == "tizen");
        assert_eq!(tizen.map(|app| app.id.as_str()), Some("Abc123.player"));
        for (option, value) in [
            ("player_url", "\"media.example.org\""),
            ("player_apps", "\"tizen\""),
            ("player_apps", "true"),
        ] {
            let bad = format!("{raw}[services.options]\n{option} = {value}\n");
            let error = built(&bad).err().expect("refused");
            assert!(error.contains(option), "{error}");
        }
    }

    #[test]
    fn the_address_people_open_a_media_server_at_is_a_web_address() {
        for adapter in ["plex", "jellyfin"] {
            let raw = format!("[[services]]\nid = \"films\"\nadapter = \"{adapter}\"\nurl = \"http://192.0.2.10:32400\"\ntoken_file = \"/run/t\"\n[services.options]\n");
            let set = format!("{raw}public_url = \"https://films.example.org/\"\n");
            let (providers, _) = built(&set).expect("an address");
            // No title was read yet: nothing says which server it is.
            assert_eq!(providers.media[0].provider.title_page("5"), None);
            for value in [
                "\"films.example.org\"",
                "\"ftp://films.example.org\"",
                "true",
            ] {
                let bad = format!("{raw}public_url = {value}\n");
                let error = built(&bad).err().expect("refused");
                assert!(error.contains("public_url"), "{error}");
            }
        }
    }

    #[test]
    fn services_plug_into_the_modules_they_feed() {
        let raw = "[[services]]\nid = \"metrics\"\nadapter = \"prometheus\"\nurl = \"http://p:9090\"\nruns_on = \"rack\"\n\
                   [[services]]\nid = \"hub\"\nadapter = \"hf-hub\"\nurl = \"http://h:8080\"\nhealth_path = \"/readyz\"\n\
                   [[services]]\nid = \"wiki\"\nadapter = \"web\"\nurl = \"http://w\"\n";
        let (providers, services) = built(raw).expect("builds");
        assert_eq!(providers.machines.len(), 1);
        assert_eq!(providers.models.len(), 1);
        assert_eq!(services.len(), 3);
        assert_eq!(
            services[0].capabilities,
            vec![Capability::Machines, Capability::Bandwidth]
        );
        assert_eq!(services[0].runs_on.as_deref(), Some("rack"));
        assert_eq!(
            services[1].health_url.as_deref(),
            Some("http://h:8080/readyz")
        );
        assert!(services[2].capabilities.is_empty());

        // Every list says which service each of its providers came from.
        // The id of each is its adapter's name.
        let raw: String = [
            "openai",
            "vaultwarden",
            "forgejo",
            "plex",
            "jellyfin",
            "sonarr",
            "seerr",
            "prowlarr",
            "bazarr",
            "prometheus",
            "speedtest-tracker",
            "firefly-iii",
            "wger",
            "kavita",
            "miniflux",
            "home-assistant",
            "matrix",
            "romm",
            "sunshine",
        ]
        .iter()
        .map(|adapter| {
            let token = match *adapter {
                "vaultwarden" | "sunshine" => "",
                _ => "token_file = \"/run/k\"\n",
            };
            let person = match *adapter {
                "matrix" => "[services.options]\nperson = \"ana\"\n",
                _ => "",
            };
            format!(
                "[[services]]\nid = \"{adapter}\"\nadapter = \"{adapter}\"\n\
                 url = \"http://h\"\n{token}{person}"
            )
        })
        .collect();
        let (p, _) = built(&raw).expect("one service for every list");
        fn ids<T: ?Sized>(list: &[Sourced<T>]) -> Vec<&str> {
            list.iter().map(|one| one.source.as_str()).collect()
        }
        assert_eq!(ids(&p.models), ["openai"]);
        assert_eq!(p.vault.map(|v| v.source).as_deref(), Some("vaultwarden"));
        assert_eq!(ids(&p.code), ["forgejo"]);
        assert_eq!(ids(&p.media), ["plex", "jellyfin"]);
        assert_eq!(ids(&p.downloads), ["sonarr"]);
        assert_eq!(ids(&p.wanted), ["sonarr"]);
        assert_eq!(ids(&p.requests), ["seerr"]);
        assert_eq!(ids(&p.indexers), ["prowlarr"]);
        assert_eq!(ids(&p.subtitles), ["bazarr"]);
        assert_eq!(ids(&p.bandwidth), ["prometheus"]);
        assert_eq!(ids(&p.speed_tests), ["speedtest-tracker"]);
        assert_eq!(ids(&p.finance), ["firefly-iii"]);
        assert_eq!(ids(&p.fitness), ["wger"]);
        assert_eq!(ids(&p.reading), ["kavita"]);
        assert_eq!(ids(&p.news), ["miniflux"]);
        assert_eq!(p.home.map(|h| h.source).as_deref(), Some("home-assistant"));
        assert_eq!(ids(&p.inboxes), ["matrix"]);
        assert_eq!(ids(&p.games), ["romm"]);
        assert_eq!(ids(&p.gaming), ["sunshine"]);
    }

    #[test]
    fn a_gaming_computer_is_given_back_only_with_a_name_and_a_password() {
        let with = |token: &str, options: &str| {
            let raw = format!(
                "[[services]]\nid = \"tower\"\nadapter = \"sunshine\"\n\
                 url = \"http://192.0.2.40:47989\"\n{token}[services.options]\n{options}"
            );
            built(&raw).map(|(providers, _)| providers.gaming[0].provider.can_release())
        };
        let (token, name) = ("token_file = \"/run/k\"\n", "username = \"admin\"\n");
        assert_eq!(with("", ""), Ok(false));
        assert_eq!(with(token, name), Ok(true));
        for (token, options) in [
            (token, ""),
            ("", name),
            ("", "certificate_file = \"/run/c\"\n"),
            (token, "username = \"admin\"\nadmin_url = \"tower\"\n"),
            (
                token,
                "username = \"admin\"\ncertificate_file = \"/none\"\n",
            ),
        ] {
            assert!(with(token, options).is_err(), "{token}{options}");
        }
    }

    #[test]
    fn two_services_of_a_kind_work_where_it_makes_sense() {
        let two_hubs = "[[services]]\nid = \"a\"\nadapter = \"hf-hub\"\n[services.options]\nauthor = \"someone\"\n[[services]]\nid = \"b\"\nadapter = \"hf-hub\"\nurl = \"http://h\"\n";
        assert_eq!(built(two_hubs).unwrap().0.models.len(), 2);
        // Several health-check tools, alert managers, metrics systems and
        // clusters live together, each provider named by its service.
        let two_checks = "[[services]]\nid = \"a\"\nadapter = \"gatus\"\nurl = \"http://a\"\n[[services]]\nid = \"b\"\nadapter = \"gatus\"\nurl = \"http://b\"\n";
        let (providers, _) = built(two_checks).expect("two health-check tools");
        let sources: Vec<&str> = providers.checks.iter().map(|c| c.source.as_str()).collect();
        assert_eq!(sources, ["a", "b"]);
        let mixed = "[[services]]\nid = \"m1\"\nadapter = \"prometheus\"\nurl = \"http://p1\"\n\
                     [[services]]\nid = \"m2\"\nadapter = \"prometheus\"\nurl = \"http://p2\"\n\
                     [[services]]\nid = \"am1\"\nadapter = \"alertmanager\"\nurl = \"http://a1\"\n\
                     [[services]]\nid = \"am2\"\nadapter = \"alertmanager\"\nurl = \"http://a2\"\n\
                     [[services]]\nid = \"k1\"\nadapter = \"kubernetes\"\nurl = \"https://k1\"\n[services.options]\nlonghorn = true\n\
                     [[services]]\nid = \"k2\"\nadapter = \"kubernetes\"\nurl = \"https://k2\"\n[services.options]\nlonghorn = true\n";
        let (providers, _) = built(mixed).expect("two of every infrastructure kind");
        assert_eq!(providers.machines.len(), 2);
        assert_eq!(providers.alerts.len(), 2);
        assert_eq!(providers.cluster.len(), 2);
        assert_eq!(providers.control.len(), 2);
        assert_eq!(providers.diagnostics.len(), 2);
        assert_eq!(providers.volumes.len(), 2);
        assert_eq!(providers.cluster[1].source, "k2");
        // A cluster and a container engine side by side; only the cluster
        // restarts.
        let both = "[[services]]\nid = \"lab\"\nadapter = \"kubernetes\"\nurl = \"https://k\"\n\
                    [[services]]\nid = \"nas\"\nadapter = \"docker\"\nurl = \"http://192.0.2.20:2375\"\n";
        let (providers, services) = built(both).expect("two sources of workloads");
        assert_eq!(providers.cluster.len(), 2);
        assert_eq!(providers.diagnostics.len(), 2);
        let restarting: Vec<&str> = providers
            .control
            .iter()
            .map(|c| c.source.as_str())
            .collect();
        assert_eq!(restarting, ["lab"]);
        assert_eq!(services[1].capabilities, vec![Capability::Cluster]);
        // The vault still describes one installation.
        let two_vaults = "[[services]]\nid = \"a\"\nadapter = \"vaultwarden\"\nurl = \"http://a\"\n[[services]]\nid = \"b\"\nadapter = \"vaultwarden\"\nurl = \"http://b\"\n";
        let error = built(two_vaults).err().expect("refused");
        assert!(error.contains("services \"b\""), "{error}");
    }

    #[test]
    fn a_hypervisor_cluster_gives_machines_and_workloads_and_restarts_nothing() {
        let raw = "[[services]]\nid = \"pve\"\nadapter = \"proxmox\"\nurl = \"https://192.0.2.30:8006\"\ntoken_file = \"/run/secrets/pve\"\n";
        let (providers, services) = built(raw).expect("builds");
        assert_eq!(
            services[0].capabilities,
            vec![Capability::Machines, Capability::Cluster]
        );
        assert_eq!(providers.machines.len(), 1);
        assert_eq!(providers.cluster.len(), 1);
        assert_eq!(providers.diagnostics.len(), 1);
        assert!(providers.control.is_empty());

        // Read from a metrics system too, its machines would be listed twice.
        let (providers, services) =
            built(&format!("{raw}[services.options]\nmachines = false\n")).expect("builds");
        assert!(providers.machines.is_empty());
        assert_eq!(services[0].capabilities, vec![Capability::Cluster]);

        let wrong = format!("{raw}[services.options]\nmachines = \"no\"\n");
        assert!(built(&wrong).err().unwrap().contains("options.machines"));
        let ca = format!("{raw}[services.options]\nca_file = \"/nowhere/ca.pem\"\n");
        assert!(built(&ca).err().unwrap().contains("services \"pve\""));
        let bare = "[[services]]\nid = \"pve\"\nadapter = \"proxmox\"\nurl = \"https://p\"\n";
        assert!(built(bare).err().unwrap().contains("token_file"));
    }

    #[test]
    fn a_wrong_service_is_named_in_the_error() {
        let unknown = "[[services]]\nid = \"x\"\nadapter = \"teapot\"\n";
        assert!(built(unknown).err().unwrap().contains("Known adapters"));
        let no_url = "[[services]]\nid = \"x\"\nadapter = \"gatus\"\n";
        assert!(built(no_url).err().unwrap().contains("needs a url"));
        let option = "[[services]]\nid = \"x\"\nadapter = \"gatus\"\nurl = \"http://g\"\n[services.options]\ncolour = \"red\"\n";
        assert!(built(option).err().unwrap().contains("colour"));
        let no_token = "[[services]]\nid = \"x\"\nadapter = \"plex\"\nurl = \"http://m\"\n";
        assert!(built(no_token).err().unwrap().contains("token_file"));
    }

    #[test]
    fn a_token_is_never_ignored_in_silence() {
        let vault = "[[services]]\nid = \"v\"\nadapter = \"vaultwarden\"\nurl = \"http://v\"\ntoken_file = \"/run/t\"\n";
        let error = built(vault).err().expect("refused");
        assert!(error.contains("sends no token"), "{error}");
        let metrics = "[[services]]\nid = \"m\"\nadapter = \"prometheus\"\nurl = \"http://p\"\ntoken_file = \"/run/t\"\n";
        assert!(
            built(metrics).is_ok(),
            "prometheus sends it as a bearer token"
        );
    }

    #[test]
    fn media_managers_plug_into_the_media_module() {
        let raw = "[[services]]\nid = \"series\"\nadapter = \"sonarr\"\nurl = \"http://s:8989\"\ntoken_file = \"/run/k\"\n\
                   [[services]]\nid = \"films\"\nadapter = \"radarr\"\nurl = \"http://r:7878\"\ntoken_file = \"/run/k\"\n\
                   [[services]]\nid = \"torrents\"\nadapter = \"qbittorrent\"\nurl = \"http://q:8080\"\n\
                   [[services]]\nid = \"asks\"\nadapter = \"seerr\"\nurl = \"http://o:5055\"\ntoken_file = \"/run/k\"\n";
        let (providers, services) = built(raw).expect("builds");
        assert_eq!(providers.downloads.len(), 3);
        assert_eq!(providers.wanted.len(), 2);
        assert_eq!(providers.requests.len(), 1);
        assert_eq!(
            services[0].capabilities,
            vec![Capability::Downloads, Capability::Wanted]
        );
        assert_eq!(
            services[3].modules,
            vec![paapeos_core::model::Module::Media]
        );
        let no_key = "[[services]]\nid = \"s\"\nadapter = \"sonarr\"\nurl = \"http://s\"\n";
        assert!(built(no_key).err().unwrap().contains("token_file"));
        let half_login = "[[services]]\nid = \"q\"\nadapter = \"qbittorrent\"\nurl = \"http://q\"\ntoken_file = \"/run/p\"\n";
        assert!(built(half_login).err().unwrap().contains("username"));
    }

    #[test]
    fn indexers_and_subtitles_plug_into_the_media_module() {
        let raw = "[[services]]\nid = \"indexers\"\nadapter = \"prowlarr\"\nurl = \"http://p:9696\"\ntoken_file = \"/run/k\"\n\
                   [[services]]\nid = \"subtitles\"\nadapter = \"bazarr\"\nurl = \"http://b:6767\"\ntoken_file = \"/run/k\"\n";
        let (providers, services) = built(raw).expect("builds");
        assert_eq!(providers.indexers.len(), 1);
        assert_eq!(providers.subtitles.len(), 1);
        assert_eq!(services[0].capabilities, vec![Capability::Indexers]);
        assert_eq!(services[1].capabilities, vec![Capability::Subtitles]);
        assert_eq!(
            services[0].modules,
            vec![paapeos_core::model::Module::Media]
        );
        assert_eq!(
            services[1].modules,
            vec![paapeos_core::model::Module::Media]
        );
        let no_key = "[[services]]\nid = \"p\"\nadapter = \"prowlarr\"\nurl = \"http://p\"\n";
        assert!(built(no_key).err().unwrap().contains("token_file"));
        let no_key = "[[services]]\nid = \"b\"\nadapter = \"bazarr\"\nurl = \"http://b\"\n";
        assert!(built(no_key).err().unwrap().contains("token_file"));
    }

    #[test]
    fn libvirt_plugs_a_host_and_its_virtual_machines() {
        let host = |rest: &str| {
            built(&format!(
                "[[services]]\nid = \"vms\"\nadapter = \"libvirt\"\n{rest}"
            ))
        };
        let tls = "url = \"tls://192.0.2.30:16514\"\n[services.options]\n";
        let files = "cert_file = \"/run/c.pem\"\nkey_file = \"/run/k.pem\"\n";
        let (providers, services) = host(&format!("{tls}{files}")).expect("builds");
        assert_eq!(providers.machines.len(), 1);
        assert_eq!(providers.cluster.len(), 1);
        assert!(providers.control.is_empty(), "it only reads");
        assert_eq!(
            services[0].capabilities,
            vec![Capability::Machines, Capability::Cluster]
        );
        // Without a url it reads this machine's socket, where there is one.
        assert_eq!(host("").is_ok(), cfg!(unix));
        let other = "[services.options]\nsocket = \"/run/libvirt/virtqemud-sock-ro\"\nuri = \"test:///default\"\n";
        assert_eq!(host(other).is_ok(), cfg!(unix));

        let refused = |rest: &str| host(rest).err().expect(rest);
        assert!(refused(tls).contains("cert_file"));
        for plain in ["http://192.0.2.30", "tcp://192.0.2.30:16509"] {
            assert!(refused(&format!("url = \"{plain}\"\n")).contains("tls://"));
        }
        assert!(refused(&format!("[services.options]\n{files}")).contains("url"));
        assert!(refused(&format!("{tls}{files}socket = \"/run/s\"\n")).contains("both"));
        assert!(refused(&format!(
            "{tls}{files}uri = \"qemu+ssh://192.0.2.31/system\"\n"
        ))
        .contains("options.uri"));
        assert!(refused("token_file = \"/run/t\"\n").contains("token"));
    }

    #[test]
    fn speed_test_sources_and_bandwidth_plug_into_networking() {
        let raw = "[[services]]\nid = \"metrics\"\nadapter = \"prometheus\"\nurl = \"http://p:9090\"\n\
                   [[services]]\nid = \"speed\"\nadapter = \"speedtest-tracker\"\nurl = \"http://s:8080\"\ntoken_file = \"/run/t\"\n";
        let (providers, services) = built(raw).expect("builds");
        assert_eq!(providers.bandwidth.len(), 1);
        assert_eq!(providers.speed_tests.len(), 1);
        assert!(providers.network_prober.is_some());
        assert_eq!(services[1].capabilities, vec![Capability::SpeedTests]);
        assert_eq!(
            services[1].modules,
            vec![paapeos_core::model::Module::Networking]
        );
        assert!(services[0]
            .modules
            .contains(&paapeos_core::model::Module::Networking));
        let no_key =
            "[[services]]\nid = \"s\"\nadapter = \"speedtest-tracker\"\nurl = \"http://s\"\n";
        assert!(built(no_key).err().unwrap().contains("token_file"));
    }

    #[test]
    fn dns_filters_plug_into_the_network_module_side_by_side() {
        let filters = "[[services]]\nid = \"dns\"\nadapter = \"adguard-home\"\nurl = \"http://192.0.2.53\"\ntoken_file = \"/run/p\"\n[services.options]\nusername = \"ana\"\n\
                       [[services]]\nid = \"dns2\"\nname = \"Second DNS\"\nadapter = \"pihole\"\nurl = \"http://192.0.2.54\"\n";
        let (providers, services) = built(filters).expect("builds");
        assert_eq!(providers.filters.len(), 2, "several filters side by side");
        assert_eq!(providers.filters[1].id, "dns2");
        assert_eq!(providers.filters[1].name, "Second DNS");
        assert_eq!(
            services[0].modules,
            vec![paapeos_core::model::Module::Network]
        );
        let half = "[[services]]\nid = \"d\"\nadapter = \"adguard-home\"\nurl = \"http://d\"\ntoken_file = \"/run/p\"\n";
        assert!(built(half).err().unwrap().contains("username"));
    }

    #[test]
    fn issuers_and_routes_are_sources_of_their_own() {
        let raw = "[[services]]\nid = \"cluster\"\nadapter = \"kubernetes\"\nurl = \"https://192.0.2.5:6443\"\ntoken_file = \"/run/k\"\n\
            [[services]]\nid = \"house-ca\"\nadapter = \"certificate-files\"\n[services.options]\nauthority_file = \"/run/ca.pem\"\n\
            [[services]]\nid = \"certs\"\nadapter = \"cert-manager\"\nurl = \"https://192.0.2.5:6443\"\ntoken_file = \"/run/k\"\n[services.options]\nauthority_config_map = \"trust/house/ca.crt\"\n";
        let (providers, _) = built(raw).unwrap();
        assert_eq!(providers.routes.len(), 1);
        assert_eq!(providers.enforcers.len(), 1);
        let ids: Vec<&str> = providers.issuers.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(ids, ["house-ca", "certs"]);
        let both = "[[services]]\nid = \"c\"\nadapter = \"cert-manager\"\n[services.options]\nauthority_file = \"/a\"\nauthority_config_map = \"a/b/c\"\n";
        assert!(built(both).err().unwrap().contains("not both"));
        let bad = "[[services]]\nid = \"c\"\nadapter = \"cert-manager\"\n[services.options]\nauthority_config_map = \"../x\"\n";
        assert!(built(bad).err().unwrap().contains("namespace/name/key"));
    }

    /// What every way of proving a name needs.
    #[cfg(windows)]
    const ACME: &str = "[services.options]\nagree_terms = true\nnames = [\"home.example.org\", \"*.home.example.org\"]\nstate_dir = \"C:/certificates\"\nresolver = \"192.0.2.53\"\n";
    #[cfg(not(windows))]
    const ACME: &str = "[services.options]\nagree_terms = true\nnames = [\"home.example.org\", \"*.home.example.org\"]\nstate_dir = \"/certificates\"\nresolver = \"192.0.2.53\"\n";

    #[test]
    fn a_certificate_paapeos_renews_is_an_issuer_and_a_renewer() {
        let entry = "[[services]]\nid = \"house\"\nadapter = \"acme\"\ntoken_file = \"/run/key\"\n";
        let rfc2136 = "dns = \"rfc2136\"\nserver = \"192.0.2.53\"\nzone = \"example.org\"\nkey_name = \"paapeos\"\n";
        let (providers, services) = built(&format!("{entry}{ACME}{rfc2136}")).unwrap();
        assert_eq!(providers.issuers.len(), 1);
        assert_eq!(providers.renewers[0].id, "house");
        assert_eq!(services[0].capabilities, [Capability::Certificates]);
        assert!(built(&format!("{entry}{ACME}dns = \"cloudflare\"\n")).is_ok());

        let refused = |options: &str| built(&format!("{entry}{options}")).err().unwrap();
        let terms = refused(&ACME.replace("true", "false"));
        assert!(terms.contains("agree_terms"), "{terms}");
        for (options, says) in [
            ("", "options.dns"),
            ("dns = \"route53\"\n", "options.dns"),
            ("dns = \"rfc2136\"\n", "options.server"),
            (
                "dns = \"cloudflare\"\nzone = \"example.org\"\n",
                "options.zone",
            ),
            (
                "dns = \"acme-dns\"\nusername = \"u\"\nsubdomain = \"s\"\n",
                "url",
            ),
        ] {
            let error = refused(&format!("{ACME}{options}"));
            assert!(error.contains(says), "{options}: {error}");
        }
        let three = ACME.replace("[\"home", "[\"a.example.org\", \"home");
        let error = built(&format!(
            "{}{three}dns = \"acme-dns\"\nusername = \"u\"\nsubdomain = \"s\"\n",
            entry.replace("token_file", "url = \"http://192.0.2.9\"\ntoken_file")
        ));
        assert!(error.err().unwrap().contains("at most two"));
    }

    #[test]
    fn a_proxy_applies_a_reach_only_when_told_where() {
        let proxy = |options: &str| {
            built(&format!(
                "[[services]]\nid = \"proxy\"\nadapter = \"traefik\"\nurl = \"http://192.0.2.30:8080\"\n[services.options]\n{options}\n"
            ))
        };
        let (providers, services) = proxy("").unwrap();
        assert_eq!(services[0].capabilities, vec![Capability::Routes]);
        assert_eq!((providers.routes.len(), providers.enforcers.len()), (1, 0));
        let (providers, _) = proxy(&format!(
            "dynamic_dir = \"{FOLDER_ROOT}\"\nsees_clients = true\naddresses = [\"192.0.2.30:443\"]"
        ))
        .unwrap();
        assert_eq!(providers.routes[0].id, "proxy");
        assert_eq!(providers.enforcers[0].id, "proxy", "the same source");
        for (wrong, says) in [
            ("dynamic_dir = \"dynamic\"", "absolute"),
            ("addresses = [\"proxy.example.org\"]", "options.addresses"),
            ("username = \"ana\"", "token_file"),
        ] {
            let error = proxy(wrong).err().expect(wrong);
            assert!(error.contains(says), "{error}");
        }
    }

    #[test]
    fn a_caddy_applies_a_reach_where_it_is_read() {
        let proxy = |options: &str| {
            built(&format!(
                "[[services]]\nid = \"proxy\"\nadapter = \"caddy\"\nurl = \"http://127.0.0.1:2019\"\n[services.options]\n{options}\n"
            ))
        };
        let (providers, services) =
            proxy("addresses = [\"192.0.2.30:443\"]\nsees_clients = true").unwrap();
        assert_eq!(services[0].capabilities, vec![Capability::Routes]);
        assert_eq!(providers.routes[0].id, "proxy");
        assert_eq!(providers.enforcers[0].id, "proxy", "the same source");
        for (wrong, says) in [
            ("addresses = [\"proxy.example.org\"]", "options.addresses"),
            ("username = \"ana\"", "token_file"),
            ("dynamic_dir = \"/etc/caddy\"", "dynamic_dir"),
        ] {
            let error = proxy(wrong).err().expect(wrong);
            assert!(error.contains(says), "{error}");
        }
    }

    #[test]
    fn a_tunnel_daemon_is_read_and_applies_nothing() {
        for (adapter, options) in [
            ("cloudflared", "machine = \"192.0.2.30\""),
            ("frp", "machine = \"2001:db8::30\""),
        ] {
            let entry = |options: &str| {
                built(&format!(
                    "[[services]]\nid = \"tunnel\"\nadapter = \"{adapter}\"\n\
                     url = \"http://127.0.0.1:7400\"\n[services.options]\n{options}\n"
                ))
            };
            let (providers, services) = entry(options).unwrap();
            assert_eq!(services[0].capabilities, vec![Capability::Routes]);
            assert_eq!(providers.routes[0].id, "tunnel");
            assert!(providers.enforcers.is_empty());
            for wrong in ["machine = \"localhost\"", "machine = \"127.0.0.1\""] {
                let error = entry(wrong).err().expect(wrong);
                assert!(error.contains("options.machine"), "{error}");
            }
        }
        let half = "[[services]]\nid = \"t\"\nadapter = \"frp\"\nurl = \"http://f:7400\"\n";
        let user = format!("{half}[services.options]\nusername = \"ana\"\n");
        assert!(built(&user).err().unwrap().contains("token_file"));
        let password = format!("{half}token_file = \"/run/p\"\n");
        assert!(built(&password).err().unwrap().contains("username"));
    }

    #[test]
    fn every_adapter_delivers_only_what_it_declares() {
        for adapter in ADAPTERS {
            let mut raw = format!(
                "[[services]]\nid = \"x\"\nadapter = \"{}\"\nurl = \"http://x\"\n",
                adapter.name
            );
            if adapter.token == TokenUse::Required {
                raw.push_str("token_file = \"/run/k\"\n");
            }
            if adapter.name == "wg-easy" {
                raw.push_str("[services.options]\nusername = \"admin\"\n");
            }
            if adapter.name == "truenas" {
                raw = raw.replace("http://x", "https://x");
                raw.push_str("[services.options]\nusername = \"paapeos\"\n");
            }
            if adapter.name == "kubernetes" {
                raw.push_str("[services.options]\nlonghorn = true\n");
            }
            if adapter.name == "libvirt" {
                raw = raw.replace("http://x", "tls://x");
                raw.push_str(
                    "[services.options]\ncert_file = \"/run/c.pem\"\nkey_file = \"/run/k.pem\"\n",
                );
            }
            if adapter.name == "smb" {
                raw = raw.replace("http://x", "smb://x/share");
                raw.push_str("[services.options]\nuser = \"u\"\nperson = \"someone\"\n");
            } else if adapter.name == "folder" {
                raw.push_str(&format!(
                    "[services.options]\npath = \"{FOLDER_ROOT}\"\nperson = \"someone\"\n"
                ));
            } else if adapter.options.contains(&"person") {
                raw.push_str("[services.options]\nperson = \"someone\"\n");
            }
            if adapter.name == "certificate-files" {
                raw.push_str("[services.options]\nauthority_file = \"/run/ca.pem\"\n");
            }
            if adapter.name == "gbs-control" {
                raw = raw.replace("http://x", "http://127.0.0.1");
                raw.push_str("[services.options]\nconsoles = [{ name = \"c\", slot = \"A\", input = \"HDMI 1\" }]\n");
            }
            if adapter.name == "node-list" {
                raw.push_str("[services.options]\nnodes = [\"a=tcp://192.0.2.20:22\"]\n");
            }
            if adapter.name == "acme" {
                raw.push_str(ACME);
                raw.push_str("username = \"u\"\nsubdomain = \"s\"\ndns = \"acme-dns\"\n");
            }
            if adapter.name == "github" {
                raw.push_str("[services.options]\nrepositories = [\"example/site\"]\n");
            }
            let (_, services) = built(&raw).unwrap_or_else(|e| panic!("{}: {e}", adapter.name));
            for capability in &services[0].capabilities {
                assert!(
                    adapter.capabilities.contains(capability),
                    "{} delivers {} it does not declare",
                    adapter.name,
                    capability.slug()
                );
            }
        }
    }

    #[test]
    fn a_source_of_files_is_one_persons_or_shared_never_both_never_neither() {
        let folder = |options: &str| {
            built(&format!(
                "[[services]]\nid = \"f\"\nadapter = \"folder\"\n[services.options]\npath = \"{FOLDER_ROOT}/files\"\n{options}\n"
            ))
        };
        let (providers, services) = folder("person = \"ana\"").unwrap();
        assert_eq!(services[0].capabilities, vec![Capability::Files]);
        assert_eq!(
            providers.files[0].holder,
            paapeos_core::files::Holder::Person("ana".into())
        );
        let (providers, _) = folder("readers = [\"ana\", \"bruno\"]").unwrap();
        assert!(providers.files[0].holder.is_shared());
        for wrong in [
            "",
            "readers = []",
            "person = \" \"",
            "person = \"ana\"\nreaders = [\"bruno\"]",
        ] {
            assert!(folder(wrong).is_err(), "{wrong}");
        }
        for id in ["search", "ui", "recent"] {
            let taken = format!(
                "[[services]]\nid = \"{id}\"\nadapter = \"folder\"\n[services.options]\npath = \"{FOLDER_ROOT}\"\nperson = \"ana\"\n"
            );
            assert!(built(&taken).err().unwrap().contains("route"), "{id}");
        }
        let relative = "[[services]]\nid = \"f\"\nadapter = \"folder\"\n[services.options]\npath = \"files\"\nperson = \"ana\"\n";
        assert!(built(relative).err().unwrap().contains("absolute"));
    }

    #[test]
    fn a_source_of_files_is_read_only_until_the_configuration_says_who_writes() {
        use paapeos_core::files::FileRight;
        let folder = |options: &str| {
            built(&format!(
                "[[services]]\nid = \"f\"\nadapter = \"folder\"\n[services.options]\npath = \"{FOLDER_ROOT}/files\"\nreaders = [\"ana\", \"bruno\"]\n{options}\n"
            ))
        };
        for none in ["", "writers = {}"] {
            let (providers, _) = folder(none).unwrap();
            assert!(providers.files[0].writing.is_none(), "{none}");
        }
        let (providers, _) = folder(
            "writers = { ana = [\"all\"], bruno = [\"upload\"] }\nagents = { ana = [\"new_folder\"] }",
        )
        .unwrap();
        let writing = providers.files[0].writing.as_ref().unwrap();
        assert_eq!(writing.rights("ana", false).len(), FileRight::ALL.len());
        assert_eq!(
            writing.rights("ana", true),
            [FileRight::NewFolder].into_iter().collect()
        );
        assert!(writing.rights("bruno", true).is_empty());
        for (wrong, says) in [
            ("writers = { carla = [\"all\"] }", "carla"),
            ("writers = { ana = [\"write\"] }", "new_folder"),
            ("writers = [\"ana\"]", "table"),
            ("agents = { ana = [\"all\"] }", "options.writers"),
        ] {
            let why = folder(wrong).err().unwrap();
            assert!(why.contains(says), "{wrong}: {why}");
        }
    }

    #[test]
    fn an_smb_call_gives_up_before_the_use_case_does() {
        for seconds in [0, 1, 5, 30] {
            let http = HttpSettings {
                timeout_seconds: seconds,
                ..HttpSettings::default()
            };
            // paaped gives each use case the HTTP time limit and a second.
            let use_case = std::time::Duration::from_secs(seconds.max(1) + 1);
            assert!(smb_timeout(&http) < use_case, "{seconds}");
        }
    }

    #[test]
    fn an_smb_share_needs_an_account_a_password_file_and_never_a_guest() {
        let share = |extra: &str| {
            built(&format!(
                "[[services]]\nid = \"s\"\nadapter = \"smb\"\nurl = \"smb://192.0.2.20/family\"\n{extra}\n"
            ))
        };
        let good = "token_file = \"/run/secrets/smb\"\n[services.options]\nuser = \"paapeos\"\nreaders = [\"ana\"]";
        let (providers, _) = share(good).unwrap();
        assert_eq!(providers.files.len(), 1);
        assert!(
            share("[services.options]\nuser = \"paapeos\"\nperson = \"ana\"")
                .err()
                .unwrap()
                .contains("token_file")
        );
        let guest = "token_file = \"/run/secrets/smb\"\n[services.options]\nuser = \"guest\"\nperson = \"ana\"";
        assert!(share(guest).err().unwrap().contains("guest"));
        let weak = "token_file = \"/run/secrets/smb\"\n[services.options]\nuser = \"p\"\nperson = \"ana\"\nencryption = \"never\"";
        assert!(share(weak).is_err());
    }

    #[test]
    fn a_photo_library_needs_its_person() {
        let bare = "[[services]]\nid = \"p\"\nadapter = \"immich\"\nurl = \"http://p\"\ntoken_file = \"/run/k\"\n";
        assert!(built(bare).err().unwrap().contains("options.person"));
        let blank = format!("{bare}[services.options]\nperson = \" \"\n");
        assert!(built(&blank).err().unwrap().contains("options.person"));
        let (providers, services) =
            built(&format!("{bare}[services.options]\nperson = \"alice\"\n")).unwrap();
        assert_eq!(providers.photos[0].person, "alice");
        assert_eq!(services[0].capabilities, vec![Capability::Photos]);
    }

    #[test]
    fn uptime_kuma_and_a_node_list_plug_in() {
        let raw = "[[services]]\nid = \"uptime\"\nadapter = \"uptime-kuma\"\nurl = \"http://192.0.2.44:3001\"\ntoken_file = \"/run/secrets/kuma\"\n\
                   [[services]]\nid = \"nodes\"\nadapter = \"node-list\"\n[services.options]\nnodes = [\"a=http://192.0.2.11:9100\", \"b=tcp://192.0.2.20:22\"]\n";
        let (providers, services) = built(raw).expect("builds");
        assert_eq!(providers.checks.len(), 1);
        assert_eq!(providers.machines.len(), 1);
        assert_eq!(services[0].capabilities, vec![Capability::Checks]);
        assert_eq!(services[1].capabilities, vec![Capability::Machines]);
        let bare = "[[services]]\nid = \"nodes\"\nadapter = \"node-list\"\n";
        assert!(built(bare).err().unwrap().contains("options.nodes"));
    }

    #[test]
    fn a_public_hub_needs_an_author() {
        let bare = "[[services]]\nid = \"hf\"\nadapter = \"hf-hub\"\n";
        assert!(built(bare).err().unwrap().contains("options.author"));
    }

    #[test]
    fn a_finance_manager_feeds_no_module() {
        let raw = "[[services]]\nid = \"money\"\nadapter = \"firefly-iii\"\nurl = \"http://192.0.2.40:8080\"\ntoken_file = \"/run/secrets/firefly\"\n";
        let (providers, services) = built(raw).expect("builds");
        assert_eq!(providers.finance.len(), 1);
        assert_eq!(services[0].capabilities, vec![Capability::Finance]);
        assert!(services[0].modules.is_empty());
        let no_token =
            "[[services]]\nid = \"money\"\nadapter = \"firefly-iii\"\nurl = \"http://m\"\n";
        assert!(built(no_token).err().unwrap().contains("token_file"));
    }

    #[test]
    fn a_training_log_feeds_no_module() {
        let raw = "[[services]]\nid = \"health\"\nadapter = \"wger\"\nurl = \"http://192.0.2.41:8000\"\ntoken_file = \"/run/secrets/wger\"\n";
        let (providers, services) = built(raw).expect("builds");
        assert_eq!(providers.fitness.len(), 1);
        assert_eq!(services[0].capabilities, vec![Capability::Fitness]);
        assert!(services[0].modules.is_empty());
    }

    #[test]
    fn a_reading_server_feeds_no_module() {
        let raw = "[[services]]\nid = \"books\"\nadapter = \"kavita\"\nurl = \"http://192.0.2.42:5000\"\ntoken_file = \"/run/secrets/kavita\"\n";
        let (providers, services) = built(raw).expect("builds");
        assert_eq!(providers.reading.len(), 1);
        assert_eq!(services[0].capabilities, vec![Capability::Reading]);
        assert!(services[0].modules.is_empty());
    }

    #[test]
    fn a_video_application_needs_no_address_and_takes_no_token() {
        let raw = "[[services]]\nid = \"videos\"\nadapter = \"newpipe\"\n";
        let (_, services) = built(raw).expect("builds without url");
        assert_eq!(services.len(), 1);
        assert_eq!(services[0].capabilities, vec![Capability::VideoLinks]);
        assert_eq!(
            services[0].modules,
            vec![paapeos_core::model::Module::Media]
        );
        assert_eq!(services[0].health_url, None);
        let token = format!("{raw}token_file = \"/run/t\"\n");
        let error = built(&token).err().expect("refused");
        assert!(error.contains("sends no token"), "{error}");
    }

    #[test]
    fn a_feed_reader_feeds_no_module() {
        let raw = "[[services]]\nid = \"news\"\nadapter = \"miniflux\"\nurl = \"http://192.0.2.43:8080\"\ntoken_file = \"/run/secrets/miniflux\"\n";
        let (providers, services) = built(raw).expect("builds");
        assert_eq!(providers.news.len(), 1);
        assert_eq!(services[0].capabilities, vec![Capability::News]);
        assert!(services[0].modules.is_empty());
    }

    #[test]
    fn projects_are_read_only_for_the_repositories_named() {
        // A code host with no repository named lists repositories only.
        let bare = "[[services]]\nid = \"git\"\nadapter = \"forgejo\"\nurl = \"http://g\"\n";
        let (providers, services) = built(bare).unwrap();
        assert!(providers.projects.is_empty());
        assert_eq!(services[0].capabilities, vec![Capability::Code]);

        let named = "[[services]]\nid = \"git\"\nadapter = \"forgejo\"\nurl = \"http://g\"\n[services.options]\nrepositories = [\"ana/site\"]\n\
                     [[services]]\nid = \"hub\"\nadapter = \"github\"\n[services.options]\nrepositories = [\"example/site\", \"example/docs\"]\ndecision_label = \"for-me\"\n";
        let (providers, services) = built(named).unwrap();
        assert_eq!(
            services[0].capabilities,
            vec![Capability::Code, Capability::Projects]
        );
        assert_eq!(services[1].capabilities, vec![Capability::Projects]);
        let sources: Vec<&str> = providers
            .projects
            .iter()
            .map(|p| p.source.as_str())
            .collect();
        assert_eq!(sources, ["git", "hub"]);
        assert_eq!(
            providers.projects[0].provider.decision_label(),
            "needs-decision"
        );
        assert_eq!(providers.projects[1].provider.decision_label(), "for-me");
        assert_eq!(
            providers.projects[1].provider.repositories(),
            ["example/site", "example/docs"]
        );

        let github = |options: &str| {
            built(&format!(
                "[[services]]\nid = \"hub\"\nadapter = \"github\"\n{options}"
            ))
            .err()
            .unwrap()
        };
        assert!(github("").contains("options.repositories"));
        assert!(github("[services.options]\nrepositories = []\n").contains("at least one"));
        assert!(github("[services.options]\nrepositories = [\"site\"]\n").contains("owner/name"));
        assert!(
            github("[services.options]\nrepositories = [\"a/b\", \"A/B\"]\n").contains("twice")
        );
        assert!(github("[services.options]\nrepositories = [\"a/../b\"]\n").contains("owner/name"));
        assert!(
            github("[services.options]\nrepositories = [\"a/b\"]\ndecision_label = \" \"\n")
                .contains("decision_label")
        );
        let lone = "[[services]]\nid = \"git\"\nadapter = \"forgejo\"\nurl = \"http://g\"\n[services.options]\ndecision_label = \"x\"\n";
        assert!(built(lone)
            .err()
            .unwrap()
            .contains("needs options.repositories"));
    }
}
