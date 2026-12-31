//! Whether each application of `[forward_auth.apps]` is reached only through
//! this server's sign-in, as far as that is seen (ADR 85): what the marks on
//! the applications, the findings of Security, what needs attention and the
//! settings page are made of. Nothing here comes from the configuration
//! alone: an application is said to require the sign-in only when the routes
//! of its host were read, and its own address was asked.

use crate::{bounded, Cached, Service, PARALLEL};
use paapeos_core::access::{link_slug, Level, Resource, Subject};
use paapeos_core::config::is_http_url;
use paapeos_core::exposure::reach::{
    own_address, sign_in_seen, InCluster, OwnAddress, SignInSeen, SignInState,
};
use paapeos_core::exposure::within::Within;
use paapeos_core::forward_auth::{AskedAt, Entry, ForwardAuth};
use paapeos_core::model::{App, AppSource, Principal, SignInMark};
use paapeos_core::presentation::i18n::{I18n, Lang};
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// How long what was seen is reused.
const TTL: Duration = Duration::from_secs(30);

/// What the server is given of `[forward_auth]` to say how each application
/// stands.
pub(crate) struct SignInPart {
    pub(crate) apps: Arc<BTreeMap<String, Entry>>,
    /// The addresses at which a proxy asks this server.
    pub(crate) asked: Arc<AskedAt>,
    /// The lines for the reverse proxies, each with its name.
    lines: Arc<Vec<(String, String)>>,
    /// Whether `asked_at` says where a proxy asks.
    told: bool,
    cache: Cached<Arc<Looked>>,
}

impl Default for SignInPart {
    fn default() -> Self {
        SignInPart {
            apps: Arc::default(),
            asked: Arc::default(),
            lines: Arc::default(),
            told: false,
            cache: Cached::new(TTL),
        }
    }
}

impl SignInPart {
    /// The same part with nothing seen yet.
    pub(crate) fn for_a_view(&self) -> SignInPart {
        SignInPart {
            apps: self.apps.clone(),
            asked: self.asked.clone(),
            lines: self.lines.clone(),
            told: self.told,
            cache: Cached::new(TTL),
        }
    }
}

/// What was seen of every entry at one reading.
pub(crate) struct Looked {
    /// How many sources of routes there are.
    pub(crate) sources: usize,
    entries: Vec<(String, Entry, SignInSeen)>,
}

/// One application of `[forward_auth.apps]`, as one caller is shown it.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct SignIn {
    /// The name of its entry.
    pub id: String,
    /// Its name for people. Without one of its own, its host for whom may
    /// open it, and for anybody else what its link, service or app is called.
    pub name: String,
    /// Its host, for whom may open the application.
    pub host: Option<String>,
    /// How it stands.
    pub state: SignInState,
    /// The address that answers without the sign-in, for whom may open the
    /// application.
    pub address: Option<String>,
    /// Whether that address is a route of the host.
    pub by_route: bool,
    /// Whether some route of the host asks this server.
    pub asked: bool,
    /// Whether that address asks for a sign-in of its own, and leaves the
    /// application open all the same, as it trusts the name sent to it.
    pub direct: bool,
    /// The own address that lets in without the sign-in, when it is one of a
    /// cluster's own and nobody on the network was seen to reach it.
    pub inside: Option<InCluster>,
    /// Whether the application is told who asks.
    pub identity_headers: bool,
    /// The paths it answers for by itself, for whom may open the application.
    pub skip: Vec<String>,
    /// The link, service or app whose rule of `[access]` decides.
    pub of: Of,
    /// Whether this caller is told of it as something to act on: in Security
    /// and in what needs attention.
    pub to_act_on: bool,
}

/// Whose rule of `[access]` decides for an application.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Of {
    /// A link of `[[apps]]`, by its slug.
    Link(String),
    /// A service, by its id.
    Service(String),
    /// An installed app, by its id.
    App(String),
}

impl Of {
    fn named_by(entry: &Entry) -> Option<Of> {
        Some(match entry.resource()? {
            Resource::Link(slug) => Of::Link(slug.to_string()),
            Resource::Service(id) => Of::Service(id.to_string()),
            Resource::App(id, _) => Of::App(id.to_string()),
            _ => return None,
        })
    }
}

impl SignIn {
    /// Its mark on the row or the tile of the application.
    #[must_use]
    pub fn mark(&self) -> SignInMark {
        SignInMark {
            state: self.state,
            address: self.address.clone(),
            direct: self.direct,
        }
    }
}

/// The words of a mark: the state, and of one open beside the sentence that
/// says at which address.
#[must_use]
pub fn words(i18n: &I18n, lang: Lang, mark: &SignInMark) -> (String, Option<String>) {
    let key = format!("forward.state.{}", mark.state.slug());
    let state = i18n.t(lang, &key).to_string();
    let sentence = mark.address.as_ref().map(|address| {
        let key = if mark.direct {
            "forward.beside_headers"
        } else {
            "forward.beside_where"
        };
        i18n.t(lang, key).replace("{address}", address)
    });
    (state, sentence)
}

impl Service {
    /// The same service knowing the applications of `[forward_auth]`, to say
    /// how each stands. `public_url` is this server's, and `lines` what each
    /// reverse proxy needs, by its name.
    #[must_use]
    pub fn with_sign_in(
        mut self,
        config: &ForwardAuth,
        public_url: Option<&str>,
        lines: Vec<(String, String)>,
    ) -> Service {
        self.sign_in = SignInPart {
            apps: Arc::new(config.apps.clone()),
            asked: Arc::new(AskedAt::new(&config.asked_at, public_url)),
            lines: Arc::new(lines),
            told: !config.asked_at.is_empty(),
            cache: Cached::new(TTL),
        };
        self
    }

    /// The lines for the reverse proxies, each with its name.
    #[must_use]
    pub fn proxy_lines(&self) -> &[(String, String)] {
        &self.sign_in.lines
    }

    /// Whether the configuration says where a proxy asks this server, apart
    /// from its public address.
    #[must_use]
    pub fn proxy_address_told(&self) -> bool {
        self.sign_in.told
    }

    /// Every entry of `[forward_auth.apps]` this caller sees, with how it
    /// stands. What was read is reused for 30 seconds.
    pub async fn sign_ins(&self) -> Vec<SignIn> {
        let (_, looked) = self.sign_ins_at().await;
        self.shown_sign_ins(&looked)
    }

    /// What was seen of every entry, on the whole server, and when.
    pub(crate) async fn sign_ins_at(&self) -> (Instant, Arc<Looked>) {
        let whole = self.whole();
        whole
            .sign_in
            .cache
            .get_at(TTL, || async { Arc::new(whole.look_at_sign_ins().await) })
            .await
    }

    async fn look_at_sign_ins(&self) -> Looked {
        let apps = &self.sign_in.apps;
        if apps.is_empty() {
            return Looked {
                sources: 0,
                entries: Vec::new(),
            };
        }
        let (published, unreadable) = self.read_routes().await;
        let installed = match &self.apps {
            Some(apps) => apps.every().await.ok(),
            None => Some(Vec::new()),
        };
        let looked = apps.iter().map(|(id, entry)| {
            let (published, unreadable, installed) = (&published, &unreadable, &installed);
            async move {
                // `Err` when its own address cannot be known now.
                let url = match entry.resource() {
                    Some(Resource::Link(slug)) => Ok(self
                        .declared_apps
                        .iter()
                        .find(|app| link_slug(&app.name) == slug)
                        .map(|app| app.url.clone())),
                    Some(Resource::Service(id)) => Ok(self
                        .services
                        .iter()
                        .find(|service| service.id == id)
                        .and_then(|service| service.url.clone())),
                    Some(Resource::App(id, _)) => installed.as_ref().ok_or(()).map(|list| {
                        list.iter()
                            .find(|app| app.id().as_str() == id)
                            .and_then(|app| app.endpoint.clone())
                    }),
                    _ => Err(()),
                };
                let own = url.map(|url| {
                    url.and_then(|url| own_address(&entry.host, &url).map(str::to_string))
                });
                let probe = match (&own, &self.security.prober) {
                    (Ok(Some(url)), Some(prober))
                        if self.security.settings.probe && is_http_url(url) =>
                    {
                        tokio::time::timeout(self.limit, prober.probe(url))
                            .await
                            .ok()
                    }
                    _ => None,
                };
                let answers = probe.as_ref().is_some_and(|probe| probe.answers);
                let url = own.as_ref().ok().and_then(Option::as_deref);
                let within = url.map(|url| (url, published.within(url, answers)));
                let own = match (&own, &probe, within) {
                    (Ok(None), ..) => OwnAddress::None,
                    (_, probe, Some((url, within @ (Within::Inside | Within::NotKnown)))) => {
                        OwnAddress::InCluster {
                            url,
                            probe: probe.as_ref(),
                            alone: within == Within::Inside,
                        }
                    }
                    // What the network reaches at another address is not shut
                    // because this server finds nobody at the cluster's.
                    (_, _, Some((_, Within::Network))) if !answers => OwnAddress::NotAsked,
                    (_, Some(probe), _) => OwnAddress::Asked(probe),
                    _ => OwnAddress::NotAsked,
                };
                let seen = sign_in_seen(
                    &entry.host,
                    &published.routes,
                    !unreadable.is_empty(),
                    own,
                    entry.identity_headers,
                );
                (id.clone(), entry.clone(), seen)
            }
        });
        Looked {
            sources: self.providers.routes.len(),
            entries: bounded(looked, PARALLEL).await,
        }
    }

    /// What of `looked` this caller is shown: nothing of what they do not
    /// see, and no address of what they may not open, its host and the paths
    /// that let anybody in included (ADR 49).
    pub(crate) fn shown_sign_ins(&self, looked: &Looked) -> Vec<SignIn> {
        looked
            .entries
            .iter()
            .filter_map(|(id, entry, seen)| {
                let of = Of::named_by(entry)?;
                let (opens, to_act_on) = self.sees(&of)?;
                let name = match &entry.name {
                    None if !opens => self.known_as(&of),
                    _ => entry.shown().to_string(),
                };
                Some(SignIn {
                    id: id.clone(),
                    name,
                    host: opens.then(|| entry.host.clone()),
                    state: seen.state,
                    address: seen.address.clone().filter(|_| opens),
                    by_route: seen.by_route,
                    asked: seen.asked,
                    direct: seen.direct,
                    inside: seen.inside.clone().filter(|_| opens),
                    identity_headers: entry.identity_headers,
                    skip: entry.skip.iter().filter(|_| opens).cloned().collect(),
                    of,
                    to_act_on,
                })
            })
            .collect()
    }

    /// What this caller, who sees it, knows it by where it is listed.
    fn known_as(&self, of: &Of) -> String {
        let (id, name) = match of {
            Of::Link(slug) => {
                let mut named = self.view.iter().flat_map(|view| &view.named);
                let link = named.find(|app| link_slug(&app.name) == *slug);
                (slug, link.map(|app| &app.name))
            }
            Of::Service(id) => {
                let service = self.services.iter().find(|service| service.id == *id);
                (id, service.map(|service| &service.name))
            }
            Of::App(id) => (id, None),
        };
        name.unwrap_or(id).clone()
    }

    /// `None` when the caller does not see it; else whether they may open
    /// it, and whether they are told of it as something to act on.
    fn sees(&self, of: &Of) -> Option<(bool, bool)> {
        if !self.is_a_view() {
            return Some((true, true));
        }
        match of {
            Of::Link(slug) => {
                let is = |name: &str| link_slug(name) == *slug;
                if self.declared_apps.iter().any(|app| is(&app.name)) {
                    Some((true, true))
                } else {
                    let named = self.view.as_ref().map_or(&[][..], |view| &view.named);
                    named
                        .iter()
                        .any(|app| is(&app.name))
                        .then_some((false, false))
                }
            }
            Of::Service(id) => {
                self.services.iter().find(|service| service.id == *id)?;
                Some((
                    self.grants(id, None, Level::Open),
                    self.grants(id, None, Level::Read),
                ))
            }
            Of::App(id) => {
                // Without a rule the sign-in lets no member in, whatever the
                // audience of the app: they are told nothing of it.
                let level = self.reaches_site(id);
                let opens = level >= Level::Open;
                (level >= Level::Discover).then_some((opens, opens))
            }
        }
    }

    /// The apps with the sign-in mark of those one of `entries` names, which
    /// are what [`Service::sign_ins`] gave this caller.
    #[must_use]
    pub fn marked(&self, mut apps: Vec<App>, entries: &[SignIn]) -> Vec<App> {
        if entries.is_empty() {
            return apps;
        }
        let whole = self.whole();
        for app in &mut apps {
            let link = (app.source == AppSource::Declared).then(|| link_slug(&app.name));
            app.sign_in = entries
                .iter()
                .find(|entry| match &entry.of {
                    Of::Link(slug) => link.as_ref() == Some(slug),
                    // A service listed among the apps is still that service.
                    Of::Service(id) => whole.services.iter().any(|service| {
                        service.id == *id
                            && (service.name == app.name
                                || service
                                    .url
                                    .as_deref()
                                    .is_some_and(|url| crate::same_address(url, &app.url)))
                    }),
                    Of::App(_) => false,
                })
                .map(SignIn::mark);
        }
        apps
    }

    /// How many of the people who sign in may open each entry this caller
    /// sees, by the name of the entry.
    pub(crate) fn granted(&self, entries: &[SignIn]) -> BTreeMap<String, u64> {
        let Some(people) = self.whole().people.as_ref() else {
            return BTreeMap::new();
        };
        let roster: Vec<Principal> = people.principals();
        entries
            .iter()
            .filter_map(|entry| {
                let configured = self.sign_in.apps.get(&entry.id)?;
                let resource = configured.resource()?;
                let count = roster
                    .iter()
                    .filter(|person| self.may_open(&Subject::person(person), &resource))
                    .count();
                Some((entry.id.clone(), u64::try_from(count).unwrap_or(u64::MAX)))
            })
            .collect()
    }
}
