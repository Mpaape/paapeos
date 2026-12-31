//! What the server builds once, and what it builds again whenever settings
//! change (ADR 30).
//!
//! [`Runtime`] holds what lives as long as the process: the stores, the
//! authentication, the event bus and the notification centre, the app
//! platform, the communications layer and the machine pool. None of them
//! can be changed from paapeOS, so they are built at start from the file.
//!
//! [`Runtime::assemble`] builds the rest from a checked configuration: the
//! service registry and its adapters, the use cases over them, the sections
//! and the web state. It runs at start, and again for every save of the
//! settings ([`Applier`]); the new state is swapped in under the router
//! only once all of it was built.

use crate::settings::Settings;
use paapeos_app::apps::Apps;
use paapeos_app::comms::{Addresses, Comms};
use paapeos_app::detect::{Detector, Rules};
use paapeos_app::events::Notifier;
use paapeos_app::pool::Pool;
use paapeos_app::settings::{Apply, Prepared, Probe};
use paapeos_app::Service;
use paapeos_core::async_trait;
use paapeos_core::model::Health;
use paapeos_core::ports::{AuditLog, HealthHistory, MeasureHistory, StateStore};
use paapeos_core::presentation::i18n::I18n;
use paapeos_core::presentation::ui::Target;
use paapeos_core::sections::SectionCatalog;
use paapeos_providers::http::HttpSettings;
use paapeos_providers::registry;
use paapeos_store::StateSettings;
use paapeos_web::auth::Auth;
use paapeos_web::{AppState, Live};
use std::sync::{Arc, OnceLock, RwLock};
use std::time::Duration;

/// What the server keeps for as long as it runs.
pub(crate) struct Runtime {
    /// `[http]`, as read at start.
    pub http: HttpSettings,
    /// `[state]`, as read at start.
    pub state_settings: StateSettings,
    /// The time limit of every call to a service.
    pub limit: Duration,
    /// The key-value store.
    pub state: Arc<dyn StateStore>,
    /// The audit log, stamped with each request's front end.
    pub audit: Arc<dyn AuditLog>,
    /// The health history.
    pub history: Arc<dyn HealthHistory>,
    /// A day and a month of a few numbers.
    pub measures: Arc<dyn MeasureHistory>,
    /// Study decks and cards.
    pub study: Arc<dyn paapeos_core::study::StudyStore>,
    /// Coordination between the speed test action and its worker.
    pub speedtest: Arc<paapeos_app::speedtest::SpeedTestHandle>,
    /// What the renewals of certificates share (ADR 55).
    pub renewals: Arc<paapeos_app::security::certificates::RenewalHandle>,
    /// Tokens, sessions and credentials.
    pub auth: Auth,
    /// The notification centre and its bus.
    pub notifier: Arc<Notifier>,
    /// Installed apps.
    pub apps: Arc<Apps>,
    /// The communications layer, when on.
    pub comms: Option<Arc<Comms>>,
    /// The machine pool, when on.
    pub pool: Option<Arc<Pool>>,
    /// The network that measures itself (ADR 94).
    pub detector: Arc<Detector>,
    /// The programs kept for devices, also while updates are off (ADR 59).
    pub programs: Option<Arc<paapeos_app::updates::Programs>>,
    /// Updates, when on (ADR 34).
    pub updates: Option<Arc<paapeos_app::updates::Updates>>,
    /// Whether installed apps are on: they learn of services at start.
    pub app_platform: bool,
    /// The settings' use cases, once built.
    pub settings: OnceLock<Arc<paapeos_app::settings::Settings>>,
    /// The router's handle, once it serves.
    pub live: OnceLock<Live>,
    /// The service the router serves now.
    pub current: RwLock<Option<Arc<Service>>>,
}

impl Runtime {
    /// The service the router serves now.
    pub fn service(&self) -> Option<Arc<Service>> {
        self.current.read().ok().and_then(|current| current.clone())
    }

    /// Builds the web state for `settings`: the registry and every adapter,
    /// the use cases, the sections. Nothing is served yet.
    pub fn assemble(&self, settings: &Settings) -> Result<AppState, String> {
        let config = &settings.config;
        let (mut providers, services) = registry::build(&config.services, &self.http)?;
        if config.networking.speedtest.enabled {
            let executor = paapeos_providers::builtin_speedtest::BuiltinSpeedTest::new(
                &self.http,
                &config.networking.speedtest,
            )
            .map_err(|error| format!("[networking.speedtest]: {error}"))?;
            providers.speedtest_executor = Some(Arc::new(executor));
        }
        let studio = crate::studio_settings(config, &services)?;
        let mut sections = SectionCatalog::new(config.sections.clone())
            .map_err(|error| format!("[[sections]]: {error}"))?;
        // What is configured has a way in from the navigation.
        if config.updates.enabled {
            sections = sections.with_implicit("updates");
        }
        if !providers.projects.is_empty() {
            sections = sections.with_implicit("projects");
        }
        if !providers.files.is_empty() {
            sections = sections.with_implicit("files");
        }
        if !providers.packages.is_empty() {
            sections = sections.with_implicit("packages");
        }
        let sections = sections.laid_out(&config.interface);
        let mut service = Service::new(providers, config.declared_apps(), self.limit)
            .with_agents(config.agents.clone())
            .with_inventory(config.inventory.clone())
            .with_network(config.network.clone())
            .with_networking(config.networking.clone())
            .with_state(self.state.clone())
            .with_confirmation(config.events.confirm, self.state_settings.path.is_some())
            .with_speedtest_handle(self.speedtest.clone())
            .with_services(services)
            .with_access(config.access.clone())
            .with_media_request_sessions(
                &std::env::var("PAAPEOS_MEDIA_REQUEST_SESSIONS").unwrap_or_default(),
            )
            .with_actions(config.actions.clone())
            .with_home(config.home.clone())
            .with_study(self.study.clone())
            .with_audit(self.audit.clone())
            .with_history(self.history.clone(), self.state_settings.retention())
            .with_measures(self.measures.clone())
            .with_shell(Arc::new(paapeos_app::shell::Shell::new(self.state.clone())))
            .with_studio(studio)
            .with_notifier(self.notifier.clone())
            .with_language(settings.server.default_lang)
            .with_apps(self.apps.clone())
            .with_detector(self.detector.clone())
            .with_people(Arc::new(self.auth.clone()))
            .with_interface(config.interface.clone())
            .with_sections(sections.clone())
            .with_certificates(Arc::new(paapeos_providers::certificates::Watch::new(
                &self.http,
            )));
        let mut security = paapeos_app::security::SecurityPart::new(config.exposure.clone());
        security.served = Some(Arc::new(paapeos_providers::exposure::served::Watch::new(
            &self.http,
        )));
        security.prober = Some(Arc::new(
            paapeos_providers::exposure::probe::HttpProbe::new(&self.http),
        ));
        if let (Some(certificate), Some(key)) = (
            &config.exposure.profile_certificate,
            &config.exposure.profile_key,
        ) {
            security.profile_signer = Some(Arc::new(
                paapeos_providers::exposure::profile::PemSigner::new(
                    certificate.clone(),
                    key.clone(),
                ),
            ));
        }
        security.store = Some(self.state.clone());
        security.renewals = self.renewals.clone();
        security.own_url = settings.server.public_url.clone();
        service = service.with_security(security);
        if let Some(apps) = &config.forward_auth {
            let public = settings.server.public_url.as_deref();
            let lines = apps.ask_address(public).map_or_else(Vec::new, |ask| {
                paapeos_providers::exposure::lines::proxy_lines(&ask)
                    .into_iter()
                    .map(|(name, lines)| (name.to_string(), lines))
                    .collect()
            });
            service = service.with_sign_in(apps, public, lines);
        }
        if let Some(comms) = &self.comms {
            service = service.with_comms(comms.clone());
        }
        if let Some(pool) = &self.pool {
            service = service.with_pool(pool.clone());
        }
        if let Some(programs) = &self.programs {
            service = service.with_programs(programs.clone());
        }
        if let Some(updates) = &self.updates {
            service = service.with_updates(updates.clone());
        }
        if let Some(use_cases) = self.settings.get() {
            service = service.with_settings(use_cases.clone());
        }
        if let Some(previous) = self.service() {
            service = service.carried_from(&previous);
        }
        Ok(AppState {
            service: Arc::new(service),
            adapters: registry::adapters(),
            i18n: I18n::load().map_err(|error| error.to_string())?,
            sections,
            config: config.clone(),
            server: settings.server.clone(),
            auth: self.auth.clone(),
            version: env!("CARGO_PKG_VERSION"),
        })
    }

    /// Serves `state` from now on.
    pub fn serve(&self, state: AppState) {
        read_ahead(&state.service);
        if let Ok(mut current) = self.current.write() {
            *current = Some(state.service.clone());
        }
        if let Some(live) = self.live.get() {
            live.replace(state);
        }
    }
}

/// How a message says where its place is: its page at the server's public
/// address, when one is known.
pub(crate) fn addresses(public_url: Option<&str>) -> Option<Addresses> {
    let base = public_url?.trim_end_matches('/').to_owned();
    (!base.is_empty()).then(|| -> Addresses {
        Arc::new(move |place: &Target| {
            paapeos_web::routes::target_path(place).map(|path| format!("{base}{path}"))
        })
    })
}

/// The settings' way to the composition root.
pub(crate) struct Applier(pub Arc<Runtime>);

struct Ready {
    runtime: Arc<Runtime>,
    state: AppState,
    notes: Vec<String>,
    people: paapeos_core::roster::Roster,
    routes: Vec<paapeos_core::comms::Route>,
    access: paapeos_core::access::AccessPolicy,
}

#[async_trait]
impl Prepared for Ready {
    fn notes(&self) -> Vec<String> {
        self.notes.clone()
    }

    async fn swap(self: Box<Self>) {
        // The people first: a request served by the new state already
        // finds who they are now (ADR 44); then what those who left or
        // changed held is ended, not only refused.
        self.runtime.auth.set_roster(self.people);
        // And the rules of what lives as long as the process: a stream of
        // events opened before follows them from now on (ADR 49).
        self.runtime.notifier.set_access(self.access);
        // Here and never in `assemble`, which dry runs call too.
        if let Some(comms) = &self.runtime.comms {
            comms.set_routes(self.routes);
            comms.set_language(self.state.server.default_lang);
            comms.set_addresses(addresses(self.state.server.public_url.as_deref()));
        }
        let rules = Rules::from(&self.state.config.network);
        if let Err(error) = self.runtime.detector.set_rules(rules).await {
            tracing::warn!(%error, "what was measured of the network is not forgotten yet");
        }
        let service = self.state.service.clone();
        self.runtime.serve(self.state);
        self.runtime.auth.reconcile_roster_access("settings").await;
        if let Err(error) = service.forget_who_left().await {
            tracing::warn!(%error, "what a person who left had asked for was not forgotten yet");
        }
    }
}

fn service_ids(config: &paapeos_core::config::Config) -> Vec<String> {
    config.services.iter().map(|s| s.id.clone()).collect()
}

#[async_trait]
impl Apply for Applier {
    async fn operator_devices(&self, roster: &paapeos_core::roster::Roster) -> Vec<String> {
        use paapeos_app::people::Directory;
        use paapeos_core::model::{Principal, Role};
        let auth = &self.0.auth;
        let current = auth.roster();
        // Who signs in with an account at the identity provider gets in
        // again by it, not by a session: that one may end with this change.
        let linked = auth.operators_linked(roster);
        auth.sessions(&Principal {
            name: String::new(),
            role: Role::Operator,
        })
        .await
        .unwrap_or_default()
        .into_iter()
        .filter_map(|session| {
            let name = session.principal.name;
            (!session.origin.starts_with("oidc:")
                && session.principal.role == Role::Operator
                && roster.role(&name) == Some(Role::Operator)
                && current.access_generation(&name) == roster.access_generation(&name))
            .then_some(name)
        })
        .chain(linked)
        .collect()
    }

    fn signs_in_alone(&self, person: &paapeos_core::roster::Person) -> bool {
        self.0.auth.signs_in_with_a_password(person)
    }

    async fn prepare(&self, merged: &toml::Table) -> Result<Box<dyn Prepared>, String> {
        let settings = Settings::from_table(merged.clone()).map_err(|error| error.to_string())?;
        let state = self.0.assemble(&settings)?;
        let mut notes = Vec::new();
        let before = self.0.service().map(|service| {
            service
                .registry()
                .iter()
                .map(|s| s.id.clone())
                .collect::<Vec<_>>()
        });
        if self.0.app_platform && before.is_some_and(|ids| ids != service_ids(&settings.config)) {
            notes.push(
                "installed apps learn of a service added or removed here at the next restart"
                    .to_string(),
            );
        }
        Ok(Box::new(Ready {
            runtime: self.0.clone(),
            people: settings.people.clone(),
            routes: settings.config.comms.routes.clone(),
            access: settings.config.access.clone(),
            state,
            notes,
        }))
    }

    fn check(&self, merged: &toml::Table) -> Result<(), String> {
        crate::saved::checked(merged, &self.0.http).map(drop)
    }

    async fn probe(&self, merged: &toml::Table, id: &str) -> Result<Probe, String> {
        let settings = Settings::from_table(merged.clone()).map_err(|error| error.to_string())?;
        let entry: Vec<_> = settings
            .config
            .services
            .iter()
            .filter(|service| service.id == id)
            .cloned()
            .collect();
        if entry.is_empty() {
            return Err(format!("no service \"{id}\""));
        }
        let (providers, services) = registry::build(&entry, &self.0.http)?;
        let service = Service::new(providers, Vec::new(), self.0.limit).with_services(services);
        let status = service
            .services()
            .await
            .into_iter()
            .find(|status| status.service.id == id);
        Ok(match status {
            Some(status) => Probe {
                detail: (status.health != Health::Up)
                    .then(|| "it did not answer as expected".to_string()),
                health: status.health,
            },
            None => Probe {
                health: Health::Unknown,
                detail: Some("this adapter has no way to tell".to_string()),
            },
        })
    }
}

/// How long after a start, or after the settings changed, what takes seconds
/// to read is read: what a machine starts beside this server is up by then.
const READ_AHEAD: std::time::Duration = std::time::Duration::from_secs(3);

/// Makes the first reading of the Security screen before anybody opens it:
/// it asks every service, and whoever came first waited for all of them. A
/// service that is no longer served by then reads nothing.
pub fn read_ahead(service: &Arc<Service>) {
    let service = Arc::downgrade(service);
    tokio::spawn(async move {
        tokio::time::sleep(READ_AHEAD).await;
        if let Some(service) = service.upgrade() {
            service.security().await;
        }
    });
}
