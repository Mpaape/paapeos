//! The Security module (ADR 33): the house's certificates, the reach of
//! each service, and the two actions that change it: declaring a reach and
//! applying one.

pub mod certificates;

use crate::access::Decision;
use crate::network::clipped;
use crate::{ActionError, Admission, Cached, Service};
use paapeos_core::exposure::certs::{judge, Authority, IssuerKind, ProfileSigner, Served};
use paapeos_core::exposure::enforce::{
    ApplyAnswer, ApplyOutcome, ApplyRequest, Plan, ReachEnforcer, Refusal, Target,
};
use paapeos_core::exposure::reach::{
    compare, open_routes, signs_in, Declaration, DeclareRequest, Finding, Observations, Published,
    Reach, Route, ServiceReach, SignInState, Subject, Unknown,
};
use paapeos_core::exposure::{
    concerns, Certificates, Concern, InsideOnly, IssuerSource, Settings, View,
};
use paapeos_core::model::{time, AuditEvent, AuditOutcome, Principal};
use paapeos_core::network::Source;
use paapeos_core::ports::StateStore;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Where declarations are kept in the internal store.
pub const DECLARATIONS_KEY: &str = "exposure/declarations";
/// How many declarations are kept, oldest dropped first.
const DECLARATIONS_KEPT: usize = 1_000;
/// How long the view is reused.
const VIEW_TTL: Duration = Duration::from_secs(30);
/// How old a reading may be where nothing says its age: the home is drawn
/// again every 45 seconds, and shows what was read for the time before.
const GLANCE: Duration = Duration::from_secs(120);
/// How many times each check is tried after a change, a second apart.
const CHECK_TRIES: usize = 3;

/// How long a signed profile is served again, in seconds.
const PROFILE_KEPT: u64 = 3_600;
/// How long signing is not tried again after it failed, in seconds.
const PROFILE_FAILED: u64 = 60;

/// The audit action of a declaration.
pub const DECLARE_ACTION: &str = "exposure.declare";
/// The audit action of an apply.
pub const APPLY_ACTION: &str = "exposure.apply";
/// The audit action of an undo after a failed check.
pub const UNDO_ACTION: &str = "exposure.undo";

/// The profile of `/trust` as it was signed, and until when it is served
/// again. The key that signed it is not here, nor kept anywhere.
struct KeptProfile {
    /// The text it was made for.
    profile: String,
    /// What a device downloads, or `None` when signing failed.
    signed: Option<Vec<u8>>,
    /// When it was made (Unix seconds).
    from: u64,
    /// When it is made again.
    until: u64,
}

/// What the Security module is given at start.
pub struct SecurityPart {
    /// `[exposure]`.
    pub settings: Settings,
    /// Checks what an address serves.
    pub served: Option<Arc<dyn paapeos_core::exposure::certs::ServedCheck>>,
    /// Signs the profile for iPhone, iPad and Mac, when a certificate is
    /// configured for it.
    pub profile_signer: Option<Arc<dyn ProfileSigner>>,
    /// Asks a page once.
    pub prober: Option<Arc<dyn paapeos_core::exposure::reach::PageProber>>,
    /// Keeps declarations.
    pub store: Option<Arc<dyn StateStore>>,
    /// paapeOS's own address, checked after a change.
    pub own_url: Option<String>,
    /// Seconds between the tries of a check after a change.
    pub settle: Duration,
    cache: Cached<Arc<View>>,
    issuers_cache: Cached<Arc<Certificates>>,
    /// One declaration at a time: they are read, appended and written.
    declare_lock: Arc<tokio::sync::Mutex<()>>,
    /// One change of a reach at a time, until it is checked or undone:
    /// what an undo needs is kept under one key.
    apply_lock: Arc<tokio::sync::Mutex<()>>,
    /// The profile of `/trust` as last signed. Held while one is signed, so
    /// that many who ask at once wait for the same.
    profile: Arc<tokio::sync::Mutex<Option<KeptProfile>>>,
    /// What the renewals of certificates and those who ask for one share:
    /// the same for as long as the server runs.
    pub renewals: Arc<certificates::RenewalHandle>,
}

impl Default for SecurityPart {
    fn default() -> Self {
        SecurityPart {
            settings: Settings::default(),
            served: None,
            profile_signer: None,
            prober: None,
            store: None,
            own_url: None,
            settle: Duration::from_secs(1),
            cache: Cached::new(VIEW_TTL),
            issuers_cache: Cached::new(VIEW_TTL),
            declare_lock: Arc::default(),
            apply_lock: Arc::default(),
            profile: Arc::default(),
            renewals: Arc::default(),
        }
    }
}

impl SecurityPart {
    /// A part over `settings`.
    #[must_use]
    pub fn new(settings: Settings) -> SecurityPart {
        SecurityPart {
            settings,
            ..SecurityPart::default()
        }
    }

    /// The same part with nothing read yet. The locks are shared: they
    /// guard what is kept under one key for everybody. So is the signed
    /// profile, which is the same for everybody too.
    pub(crate) fn for_a_view(&self) -> SecurityPart {
        SecurityPart {
            settings: self.settings.clone(),
            served: self.served.clone(),
            profile_signer: self.profile_signer.clone(),
            prober: self.prober.clone(),
            store: self.store.clone(),
            own_url: self.own_url.clone(),
            settle: self.settle,
            cache: Cached::new(VIEW_TTL),
            issuers_cache: Cached::new(VIEW_TTL),
            declare_lock: self.declare_lock.clone(),
            apply_lock: self.apply_lock.clone(),
            profile: self.profile.clone(),
            renewals: self.renewals.clone(),
        }
    }
}

/// How many seconds ago `at` was, when a reading made then is no longer a
/// fresh one.
fn too_old(at: Instant) -> Option<u64> {
    let ago = at.elapsed();
    (ago >= VIEW_TTL).then_some(ago.as_secs())
}

/// The refusal of a change to a service that is only shown.
fn not_operated() -> ExposureError {
    ExposureError::Refused {
        reason: "you are granted to see this service, not to change it".into(),
        field: "service",
        forbidden: true,
    }
}

/// Why a security action was not carried out.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum ExposureError {
    /// Over the action limit, or not audited.
    Action(ActionError),
    /// Refused, and recorded so.
    Refused {
        /// Why, in words.
        reason: String,
        /// The argument at fault.
        field: &'static str,
        /// Whether it needs an operator.
        forbidden: bool,
    },
    /// The declarations could not be read or written.
    Store(String),
}

impl std::fmt::Display for ExposureError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ExposureError::Action(error) => error.fmt(f),
            ExposureError::Refused { reason, .. } => f.write_str(reason),
            ExposureError::Store(error) => write!(f, "the declarations could not be kept: {error}"),
        }
    }
}

impl std::error::Error for ExposureError {}

impl From<ActionError> for ExposureError {
    fn from(error: ActionError) -> ExposureError {
        ExposureError::Action(error)
    }
}

fn refused(reason: impl Into<String>, field: &'static str) -> ExposureError {
    ExposureError::Refused {
        reason: reason.into(),
        field,
        forbidden: false,
    }
}

impl Service {
    /// Sets the Security module up.
    #[must_use]
    pub fn with_security(mut self, part: SecurityPart) -> Service {
        self.security = part;
        self
    }

    /// `[exposure]` as configured.
    #[must_use]
    pub fn exposure_settings(&self) -> &Settings {
        &self.security.settings
    }

    /// Every declaration kept, oldest first.
    ///
    /// # Errors
    ///
    /// [`ExposureError::Store`] when the store cannot be read.
    pub async fn declarations(&self) -> Result<Vec<Declaration>, ExposureError> {
        let Some(store) = &self.security.store else {
            return Ok(Vec::new());
        };
        match store.get(DECLARATIONS_KEY).await {
            Ok(None) => Ok(Vec::new()),
            Ok(Some(bytes)) => serde_json::from_slice(&bytes)
                .map_err(|error| ExposureError::Store(error.to_string())),
            Err(error) => Err(ExposureError::Store(error.to_string())),
        }
    }

    fn subjects(&self) -> Vec<Subject> {
        self.services
            .iter()
            .map(|service| Subject {
                id: service.id.clone(),
                name: service.name.clone(),
                url: service.url.clone(),
            })
            .collect()
    }

    /// What each source of routes publishes, and the ones that could not be
    /// read, with their error.
    pub(crate) async fn read_routes(&self) -> (Published, Vec<(String, String)>) {
        let routes = futures::future::join_all(self.providers.routes.iter().map(|source| async {
            let read = tokio::time::timeout(self.limit, source.port.published()).await;
            (source.id.clone(), read)
        }))
        .await;
        let mut published = Published::default();
        let mut unreadable = Vec::new();
        for (id, read) in routes {
            match read {
                Ok(Ok(mut found)) => {
                    for route in &mut found.routes {
                        route.source.clone_from(&id);
                        route.sign_in_by = self.sign_in.asked.judge(route);
                    }
                    for listener in &mut found.listeners {
                        listener.source.clone_from(&id);
                    }
                    published.routes.extend(found.routes);
                    published.listeners.extend(found.listeners);
                    published.cluster.extend(found.cluster);
                }
                Ok(Err(error)) => unreadable.push((id, error.to_string())),
                Err(_) => unreadable.push((id, "timed out".to_string())),
            }
        }
        // Where each application runs is told from the same reading.
        let read = Arc::new(published.clone());
        let read = (read, !unreadable.is_empty());
        self.caches.routes.store(Instant::now(), read);
        (published, unreadable)
    }

    async fn observe(&self) -> Observations {
        let (published, mut unreadable) = self.read_routes().await;
        let openings = if self.providers.firewalls.is_empty() {
            None
        } else {
            let network = self.network().await;
            let mut all = Vec::new();
            for firewall in &network.firewalls {
                match firewall.exposure.ready() {
                    Some(list) => all.extend(list.iter().cloned()),
                    None => unreadable.push((firewall.id.clone(), "firewall".to_string())),
                }
            }
            Some(all)
        };
        let probes = match (&self.security.prober, self.security.settings.probe) {
            (Some(prober), true) => {
                crate::bounded(
                    self.services.iter().filter_map(|service| {
                        // Only an HTTP address has a page to look at; another
                        // (`smb://`) is not known, never down.
                        let url = service
                            .url
                            .clone()
                            .filter(|url| paapeos_core::config::is_http_url(url))?;
                        let prober = prober.clone();
                        Some(async move { (service.id.clone(), prober.probe(&url).await) })
                    }),
                    crate::PARALLEL,
                )
                .await
            }
            _ => Vec::new(),
        };
        Observations {
            route_sources: self.providers.routes.len(),
            published,
            unreadable,
            openings,
            probes,
        }
    }

    /// The issuers and the authority, without asking any service: what the
    /// public trust routes need, reused for 30 seconds.
    async fn issuers(&self) -> Arc<Certificates> {
        self.issuers_at().await.1
    }

    /// What the certificate sources last said, reused for 30 seconds.
    pub async fn certificate_issuers(&self) -> Arc<Certificates> {
        self.issuers().await
    }

    /// The same, with when it was read.
    pub(crate) async fn issuers_at(&self) -> (Instant, Arc<Certificates>) {
        self.security
            .issuers_cache
            .get_at(VIEW_TTL, || async { Arc::new(self.read_issuers().await) })
            .await
    }

    async fn read_issuers(&self) -> Certificates {
        let mut sources =
            futures::future::join_all(self.providers.issuers.iter().map(|source| async {
                IssuerSource {
                    id: source.id.clone(),
                    name: source.name.clone(),
                    view: crate::section(Some(source.port.view()), self.limit).await,
                }
            }))
            .await;
        for source in &mut sources {
            if let paapeos_core::Section::Ready(view) = &mut source.view {
                view.issued
                    .retain_mut(|issued| self.tells_hosts(&mut issued.hosts));
            }
        }
        let mut certificates = Certificates {
            sources,
            ..Certificates::default()
        };
        let authority: Option<Authority> = certificates
            .issuers()
            .filter(|(_, issuer)| issuer.kind == IssuerKind::Internal)
            .find_map(|(_, issuer)| issuer.authority.clone());
        certificates.constraint = authority
            .as_ref()
            .map(|a| judge(a.constraints.as_ref(), &self.security.settings.house()));
        // Whether it can sign is known by signing: what a device is given
        // is signed again, with the files as they are then.
        certificates.profile = crate::section(
            self.security
                .profile_signer
                .as_ref()
                .map(|signer| async { Ok(signer.sign(&[], time::now_unix()).await?.by) }),
            self.limit,
        )
        .await;
        certificates.authority = authority;
        certificates
    }

    async fn certificates(&self) -> Certificates {
        let mut certificates = (*self.issuers().await).clone();
        let authority = certificates.authority.clone();
        let trusted: Vec<Authority> = authority.iter().cloned().collect();
        certificates.served = match &self.security.served {
            None => Vec::new(),
            Some(check) => {
                let addresses: Vec<String> = self
                    .services
                    .iter()
                    .filter_map(|service| service.url.clone())
                    .filter(|url| url.starts_with("https://"))
                    .collect();
                let mut served: Vec<Served> = crate::bounded(
                    addresses
                        .iter()
                        .map(|address| check.check(address, &trusted)),
                    crate::PARALLEL,
                )
                .await;
                for one in &mut served {
                    one.names.retain(|name| !self.withholds_host(name));
                }
                served.sort_by(|a, b| a.address.cmp(&b.address));
                served
            }
        };
        certificates.authority = authority;
        certificates.renewals = self.renewals().await;
        certificates
    }

    async fn load_view(&self) -> View {
        let (observed, certificates, declarations) =
            tokio::join!(self.observe(), self.certificates(), self.declarations());
        let now = time::now_unix();
        let house = self.security.settings.house();
        let known = declarations.is_ok();
        let declarations = declarations.unwrap_or_default();
        let subjects = self.subjects();
        let mut reach = compare(&house, &subjects, &declarations, &observed, now);
        let mut open = open_routes(&house, &subjects, &declarations, &observed, now);
        open.retain(|one| !self.withholds_host(&one.host));
        if !known {
            // What is declared is not known: nothing is drawn as safe.
            for service in &mut reach.services {
                service.unknown.push(Unknown::DeclarationsUnreadable);
            }
        }
        // What publishes a service may publish others too. The hosts are cut
        // here, where how far it reaches was already told by all of them.
        for route in reach.services.iter_mut().flat_map(|one| &mut one.routes) {
            route.hosts.retain(|host| !self.withholds_host(host));
            route.may_take.retain(|host| !self.withholds_host(host));
        }
        // An application open without the sign-in it is to require comes
        // before everything else.
        let mut sign_ins = self.sign_ins().await;
        sign_ins.retain(|seen| seen.to_act_on);
        // What nobody on the network reaches is no matter for today: it is
        // told apart, and changes nothing of the answer above it. What could
        // not be judged does.
        let inside = sign_ins.iter().filter_map(|seen| {
            let own = seen.inside.clone()?;
            Some(InsideOnly {
                name: seen.name.clone(),
                address: own.address,
                alone: own.alone,
            })
        });
        let inside = inside.collect();
        let mut all: Vec<Concern> = sign_ins
            .into_iter()
            .filter(|seen| seen.state == SignInState::Beside)
            .filter_map(|seen| {
                let address = seen.address?;
                Some(Concern::SignIn {
                    name: seen.name,
                    host: seen.host?,
                    asked: seen.asked,
                    by_route: seen.by_route,
                    direct: seen.direct,
                    finding: Finding::SignInBeside { address },
                })
            })
            .collect();
        all.extend(
            open.iter()
                .filter(|one| !one.declared)
                .map(|one| Concern::Open {
                    host: one.host.clone(),
                    service: one.service.clone(),
                    via: one.via.clone(),
                }),
        );
        all.extend(concerns(&reach, &certificates, now));
        let concerns = all;
        View {
            house,
            apply: self.security.settings.apply,
            reach,
            certificates,
            concerns,
            inside,
            open,
        }
    }

    /// Everything the Security screen shows, reused for 30 seconds: nobody is
    /// given an older one here, since nothing would say its age.
    pub async fn security(&self) -> Arc<View> {
        self.security
            .cache
            .get_fresh(|| async { Arc::new(self.load_view().await) })
            .await
    }

    /// The same for a screen: the last reading at once, however old, with how
    /// many seconds ago it was made when it is no longer a fresh one. Only
    /// whoever comes before the first reading, or after a change, waits for
    /// one. It is read again by [`Service::read_security_again`].
    pub(crate) async fn security_shown(&self) -> (Arc<View>, Option<u64>) {
        match self.security.cache.peek_at(None) {
            Some((at, view)) => (view, too_old(at)),
            None => (self.security().await, None),
        }
    }

    /// How many seconds old the last reading of the Security screen is, when
    /// it is no longer a fresh one: it is then read again in a task of its
    /// own, for the next who asks.
    pub fn read_security_again(self: &Arc<Self>) -> Option<u64> {
        let (at, _) = self.security.cache.peek_at(None)?;
        let ago = too_old(at)?;
        let service = self.clone();
        // One reads at a time: the others find what it read.
        tokio::spawn(async move { service.security().await });
        Some(ago)
    }

    /// The first screen of `module` for a place that says no age of what it
    /// shows, as the small dials of the home: nothing when the last reading
    /// of Security is older than two minutes. One that is no longer fresh is
    /// read again in a task of its own, for the next time.
    pub async fn screen_at_a_glance(
        self: &Arc<Self>,
        module: paapeos_core::model::Module,
        tx: &crate::screens::Texts<'_>,
    ) -> Option<paapeos_core::presentation::ui::Screen> {
        let secure = module == paapeos_core::model::Module::Security;
        let ago = secure.then(|| self.read_security_again()).flatten();
        if ago.is_some_and(|ago| ago >= GLANCE.as_secs()) {
            return None;
        }
        Some(self.screen(module, tx).await)
    }

    /// One service's reach in detail, or `None` for a service that is not
    /// in the registry.
    pub async fn security_service_screen(
        &self,
        id: &str,
        tx: &crate::screens::Texts<'_>,
    ) -> Option<paapeos_core::presentation::ui::Screen> {
        let (view, ago) = self.security_shown().await;
        let declares = self.may_change_reach(tx.caller, id);
        // Applying writes in what publishes the service: whoever a rule keeps
        // from acting there is not offered it.
        let whole = self.whole();
        let routes = view.reach.service(id).map_or(&[][..], |s| &s.routes);
        let applies = declares
            && (whole.providers.enforcers.is_empty() || !self.providers.enforcers.is_empty())
            && (whole.enforcer_of(routes).is_err() || self.enforcer_of(routes).is_ok());
        let mut screen = crate::screens::security::service_by(tx, &view, id, declares, applies)?;
        if let Some(ago) = ago {
            let text = tx.read_ago(ago);
            screen.blocks.insert(
                1.min(screen.blocks.len()),
                paapeos_core::presentation::ui::Block::Notice {
                    title: String::new(),
                    tone: paapeos_core::presentation::ui::Tone::Empty,
                    text,
                    detail: None,
                    code: None,
                },
            );
        }
        Some(screen)
    }

    /// Trust this device, with the steps for `system` first.
    pub async fn trust_screen(
        &self,
        tx: &crate::screens::Texts<'_>,
        system: Option<paapeos_core::exposure::certs::System>,
    ) -> paapeos_core::presentation::ui::Screen {
        let certificates = self.issuers().await;
        crate::screens::security::trust(tx, &certificates, system)
    }

    /// What the page `/trust` holds for a reader on `system`; `house` is this
    /// server's address, for the command line's steps.
    pub async fn trust_guide(
        &self,
        tx: &crate::screens::Texts<'_>,
        system: Option<paapeos_core::exposure::certs::System>,
        house: Option<&str>,
    ) -> crate::screens::security::TrustGuide {
        let certificates = self.issuers().await;
        crate::screens::security::trust_guide(tx, &certificates, system, house)
    }

    /// The house's authority, when one is known: public data only. Reads
    /// the issuers alone, never the services, so the public routes that
    /// serve it cost one cached read.
    pub async fn house_authority(&self) -> Option<Authority> {
        self.issuers().await.authority.clone()
    }

    /// `profile` as a device downloads it: signed when a certificate is
    /// configured for it, and as it is without one or when signing fails.
    /// Anyone may ask for it, so what was signed is served again for an
    /// hour, and a failure is not tried again for a minute.
    pub async fn signed_profile(&self, profile: String) -> Vec<u8> {
        self.signed_profile_at(profile, time::now_unix()).await
    }

    async fn signed_profile_at(&self, profile: String, now: u64) -> Vec<u8> {
        let Some(signer) = &self.security.profile_signer else {
            return profile.into_bytes();
        };
        let mut kept = self.security.profile.lock().await;
        if let Some(kept) = kept
            .as_ref()
            .filter(|kept| kept.profile == profile && (kept.from..kept.until).contains(&now))
        {
            return match &kept.signed {
                Some(signed) => signed.clone(),
                None => profile.into_bytes(),
            };
        }
        let made =
            match tokio::time::timeout(self.limit, signer.sign(profile.as_bytes(), now)).await {
                Ok(made) => made.map_err(|error| error.to_string()),
                Err(_) => Err("signing it timed out".to_string()),
            };
        let (signed, until) = match made {
            Ok(signed) => {
                // Never past the end of the certificate that signed it.
                let end = signed.by.not_after.unwrap_or(u64::MAX);
                (
                    Some(signed.bytes),
                    end.min(now.saturating_add(PROFILE_KEPT)),
                )
            }
            Err(error) => {
                tracing::warn!(%error, "the profile is served unsigned");
                (None, now.saturating_add(PROFILE_FAILED))
            }
        };
        let served = signed
            .clone()
            .unwrap_or_else(|| profile.clone().into_bytes());
        *kept = Some(KeptProfile {
            profile,
            signed,
            from: now,
            until,
        });
        served
    }

    /// Whether `caller` may change the reach of the service `id`: an
    /// operator, or whom a rule grants the whole of it to operate, with an
    /// audit log.
    #[must_use]
    pub fn may_change_reach(&self, caller: Option<&Principal>, id: &str) -> bool {
        self.audit_log.is_some()
            && caller.is_some_and(|caller| self.may_act_on(caller, id, None) == Decision::Allowed)
    }

    fn event(actor: &Principal, action: &str, target: &str, outcome: AuditOutcome) -> AuditEvent {
        AuditEvent {
            at: time::rfc3339(time::now_unix()),
            actor: actor.name.clone(),
            action: action.to_string(),
            target: clipped(target.escape_default().to_string()),
            outcome,
            id: String::new(),
            via: None,
            reason: None,
            operation: None,
        }
    }

    async fn record(&self, event: AuditEvent, what: &str) -> Result<AuditEvent, ExposureError> {
        let Some(audit) = &self.audit_log else {
            return Err(ActionError::NotAudited(
                "no audit log is configured, so no action is carried out".to_string(),
            )
            .into());
        };
        audit.record(event.clone()).await.map_err(|error| {
            ActionError::NotAudited(format!("{what} could not be recorded: {error}"))
        })?;
        self.ran(&event).await;
        Ok(event)
    }

    /// Admits `actor` under the action limit, recording the first refusal.
    async fn admit(
        &self,
        actor: &Principal,
        action: &str,
        target: &str,
    ) -> Result<(), ExposureError> {
        match self
            .throttle
            .admit(&actor.name, self.action_limit, Instant::now())
        {
            Admission::Allowed => Ok(()),
            Admission::FirstOver(retry_after) => {
                self.record(
                    Self::event(
                        actor,
                        action,
                        target,
                        AuditOutcome::Refused("more than the actions allowed in a minute".into()),
                    ),
                    "the refusal",
                )
                .await?;
                Err(ActionError::TooMany { retry_after }.into())
            }
            Admission::Over(retry_after) => Err(ActionError::TooMany { retry_after }.into()),
        }
    }

    async fn refuse(
        &self,
        actor: &Principal,
        action: &str,
        target: &str,
        error: ExposureError,
    ) -> Result<ExposureError, ExposureError> {
        if let ExposureError::Refused { reason, .. } = &error {
            self.record(
                Self::event(actor, action, target, AuditOutcome::Refused(reason.clone())),
                "the refusal",
            )
            .await?;
        }
        Ok(error)
    }

    /// Declares how far one service may be reached (ADR 33). Going back to
    /// `house` needs an operator, or whom a rule grants the whole service to
    /// operate (ADR 49); opening to `vpn` or `internet` also needs
    /// `confirm`, a reason, an end in the future when one is given, and
    /// sign-in seen in front of the service. Audited, before and after.
    ///
    /// # Errors
    ///
    /// An [`ExposureError`] that says why nothing was declared.
    pub async fn declare_reach(
        &self,
        actor: &Principal,
        request: &DeclareRequest,
    ) -> Result<Declaration, ExposureError> {
        if self.audit_log.is_none() {
            return Err(ActionError::NotAudited(
                "no audit log is configured, so no action is carried out".to_string(),
            )
            .into());
        }
        let target = format!("{} {}", request.service, request.reach.slug());
        self.admit(actor, DECLARE_ACTION, &target).await?;
        if let Err(error) = self.check_declaration(actor, request).await {
            return Err(self.refuse(actor, DECLARE_ACTION, &target, error).await?);
        }
        let Some(store) = &self.security.store else {
            return Err(ExposureError::Store(
                "no internal store ([state] path) to keep declarations".into(),
            ));
        };
        let _one_at_a_time = self.security.declare_lock.lock().await;
        self.record(
            Self::event(actor, DECLARE_ACTION, &target, AuditOutcome::Requested),
            "the request",
        )
        .await?;
        let declaration = Declaration {
            service: request.service.clone(),
            reach: request.reach,
            by: actor.name.clone(),
            at: time::now_unix(),
            reason: request.reason.trim().chars().take(200).collect(),
            until: request.until,
        };
        let mut all = self.declarations().await?;
        all.push(declaration.clone());
        if all.len() > DECLARATIONS_KEPT {
            let extra = all.len() - DECLARATIONS_KEPT;
            all.drain(..extra);
        }
        let written = match serde_json::to_vec(&all) {
            Ok(bytes) => store
                .put(DECLARATIONS_KEY, bytes)
                .await
                .map_err(|e| e.to_string()),
            Err(error) => Err(error.to_string()),
        };
        let outcome = match &written {
            Ok(()) => AuditOutcome::Succeeded,
            Err(error) => AuditOutcome::Failed(error.clone()),
        };
        self.record(
            Self::event(actor, DECLARE_ACTION, &target, outcome),
            "the result",
        )
        .await?;
        self.security.cache.clear();
        written.map_err(ExposureError::Store)?;
        Ok(declaration)
    }

    async fn check_declaration(
        &self,
        actor: &Principal,
        request: &DeclareRequest,
    ) -> Result<(), ExposureError> {
        let decision = self.may_act_on(actor, &request.service, None);
        if decision == Decision::ByRole {
            return Err(ExposureError::Refused {
                reason: "only an operator may declare how far a service is reached".into(),
                field: "role",
                forbidden: true,
            });
        }
        if !self.services.iter().any(|s| s.id == request.service) {
            return Err(refused(
                format!("no service {:?}", request.service),
                "service",
            ));
        }
        if decision == Decision::ByRule {
            return Err(not_operated());
        }
        if request.reach == Reach::House {
            return Ok(());
        }
        if !request.confirm {
            return Err(refused(
                "not confirmed: opening a service beyond the local network needs \"confirm\": true once the person agreed",
                "confirm",
            ));
        }
        if request.reason.trim().is_empty() {
            return Err(refused(
                "say why the service is opened beyond the local network",
                "reason",
            ));
        }
        if request.until.is_some_and(|until| until <= time::now_unix()) {
            return Err(refused("the end date has already passed", "until"));
        }
        self.security.cache.clear();
        let view = self.security().await;
        let Some(service) = view.reach.service(&request.service) else {
            return Err(refused("the service was not found", "service"));
        };
        if !signs_in(service) {
            return Err(refused(
                "put sign-in in front of the service first: none was seen on its routes or its page",
                "reach",
            ));
        }
        Ok(())
    }

    /// Applies a reach to one service (ADR 33): off unless `[exposure]
    /// apply`; without `confirm` it answers the change and writes nothing;
    /// with it, it writes, checks that the service and paapeOS still
    /// answer, and undoes the change by itself when one does not.
    ///
    /// # Errors
    ///
    /// An [`ExposureError`] when it was refused before anything was shown.
    pub async fn apply_reach(
        &self,
        actor: &Principal,
        request: &ApplyRequest,
    ) -> Result<ApplyAnswer, ExposureError> {
        if self.audit_log.is_none() {
            return Err(ActionError::NotAudited(
                "no audit log is configured, so no action is carried out".to_string(),
            )
            .into());
        }
        let target_text = format!(
            "{} {}",
            request.service,
            request.reach.map_or("declared", Reach::slug)
        );
        self.admit(actor, APPLY_ACTION, &target_text).await?;
        if let Err(error) = self.check_apply(actor, request) {
            return Err(self
                .refuse(actor, APPLY_ACTION, &target_text, error)
                .await?);
        }
        // Taken before the change is computed, so it is computed over what
        // the one before left.
        let mut one_at_a_time = None;
        if request.confirm {
            let problem = match self.security.apply_lock.clone().try_lock_owned() {
                Err(_) => Some("another change is still being checked".to_string()),
                Ok(guard) => {
                    one_at_a_time = Some(guard);
                    self.put_back_pending().await.err()
                }
            };
            if let Some(problem) = problem {
                let error = refused(problem, "service");
                return Err(self
                    .refuse(actor, APPLY_ACTION, &target_text, error)
                    .await?);
            }
        }
        self.apply_checked(actor, request, target_text, one_at_a_time)
            .await
    }

    /// [`Service::apply_reach`] once the caller may apply, with the apply
    /// lock held when something is to be written.
    async fn apply_checked(
        &self,
        actor: &Principal,
        request: &ApplyRequest,
        target_text: String,
        one_at_a_time: Option<tokio::sync::OwnedMutexGuard<()>>,
    ) -> Result<ApplyAnswer, ExposureError> {
        self.security.cache.clear();
        let view = self.security().await;
        let Some(service) = view.reach.service(&request.service) else {
            let error = refused(format!("no service {:?}", request.service), "service");
            return Err(self
                .refuse(actor, APPLY_ACTION, &target_text, error)
                .await?);
        };
        let reach = request.reach.unwrap_or(service.declared);
        let early = if self.declarations().await.is_err() {
            Some(Refusal::DeclarationsNotKnown)
        } else if reach > service.declared {
            Some(Refusal::WiderThanDeclared {
                declared: service.declared,
            })
        } else if self.security.own_url.is_none() {
            Some(Refusal::NoOwnAddress)
        } else if self.has_a_silent_source(service) || self.hides_a_way_in(service).await {
            Some(Refusal::RoutesNotKnown)
        } else {
            None
        };
        let target = Target {
            service: request.service.clone(),
            url: service.service.url.clone(),
            reach,
            house: self.security.settings.house(),
            vpn: self.security.settings.vpn_networks.clone(),
            routes: service.routes.clone(),
            namespaces: self.security.settings.allow_namespaces.clone(),
        };
        let chosen = early.map_or_else(|| self.enforcer_of(&target.routes), Err);
        let planned = match &chosen {
            Err(refusal) => Ok(Ok(Plan {
                service: request.service.clone(),
                reach,
                changes: Vec::new(),
                refusal: Some(refusal.clone()),
                cut_off: Vec::new(),
                until_reload: false,
            })),
            Ok(enforcer) => tokio::time::timeout(self.limit, enforcer.port.plan(&target)).await,
        };
        let plan = match planned {
            Ok(Ok(plan)) => plan,
            Ok(Err(error)) => {
                let error = refused(
                    format!("the change could not be worked out: {error}"),
                    "service",
                );
                return Err(self
                    .refuse(actor, APPLY_ACTION, &target_text, error)
                    .await?);
            }
            Err(_) => {
                let error = refused("working the change out timed out", "service");
                return Err(self
                    .refuse(actor, APPLY_ACTION, &target_text, error)
                    .await?);
            }
        };
        let answer = |outcome, checked| ApplyAnswer {
            plan: plan.clone(),
            outcome,
            checked,
        };
        if let Some(refusal) = &plan.refusal {
            self.record(
                Self::event(
                    actor,
                    APPLY_ACTION,
                    &target_text,
                    AuditOutcome::Refused(crate::actions::refused_reach(refusal, "en")),
                ),
                "the refusal",
            )
            .await?;
            return Ok(answer(
                ApplyOutcome::Refused {
                    refusal: refusal.clone(),
                },
                Vec::new(),
            ));
        }
        if plan.changes.is_empty() {
            return Ok(answer(ApplyOutcome::Nothing, Vec::new()));
        }
        if !request.confirm {
            return Ok(answer(ApplyOutcome::Planned, Vec::new()));
        }
        let (Some(prober), Ok(enforcer)) = (self.security.prober.clone(), chosen) else {
            return Err(refused("nothing could check afterwards", "service"));
        };
        let Some(audit) = self.audit_log.clone() else {
            return Err(ActionError::NotAudited("no audit log".into()).into());
        };
        let checks: Vec<String> = service
            .service
            .url
            .iter()
            .chain(self.security.own_url.iter())
            .cloned()
            .collect();
        // What each check answers before anything is written: a sign-in
        // page that turns into a refusal afterwards is an allow-list that
        // locked people out.
        let baseline: Vec<Option<u16>> = crate::bounded(
            checks.iter().map(|url| {
                let prober = prober.clone();
                async move { prober.probe(url).await.status }
            }),
            crate::PARALLEL,
        )
        .await;
        self.record(
            Self::event(actor, APPLY_ACTION, &target_text, AuditOutcome::Requested),
            "the request",
        )
        .await?;
        let run = Run {
            _one_at_a_time: one_at_a_time,
            source: enforcer.id.clone(),
            enforcer: enforcer.port.clone(),
            prober,
            audit,
            store: self.security.store.clone(),
            limit: self.limit,
            settle: self.security.settle,
            actor: actor.clone(),
            target: target_text,
            plan: plan.clone(),
            checks: checks.clone(),
            baseline,
        };
        // Carried out in a task of its own: a caller that gives up (a
        // client's time limit, a closed connection) does not stop the
        // check or the undo.
        let outcome = match tokio::spawn(run.go()).await {
            Ok((outcome, events)) => {
                for event in &events {
                    self.ran(event).await;
                }
                outcome
            }
            Err(error) => ApplyOutcome::Failed {
                detail: error.to_string(),
            },
        };
        self.security.cache.clear();
        Ok(answer(outcome, checks))
    }

    /// Puts back a change an earlier run wrote and did not finish checking
    /// (the server stopped in between). Called once at start.
    pub async fn recover_reach(&self) {
        let _one_at_a_time = self.security.apply_lock.lock().await;
        // What is left is said to whoever applies the next change.
        let _ = self.put_back_pending().await;
    }

    /// Puts back the change kept as not settled, if there is one; the error
    /// says why one is left. Called with the apply lock held.
    async fn put_back_pending(&self) -> Result<(), String> {
        let left = || Err("an earlier change could not be put back yet".to_string());
        let Some(store) = &self.security.store else {
            return Ok(());
        };
        let bytes = match store.get(PENDING_KEY).await {
            Ok(Some(bytes)) => bytes,
            Ok(None) => return Ok(()),
            Err(_) => return left(),
        };
        let enforcers = &self.providers.enforcers;
        let (false, Some(audit)) = (enforcers.is_empty(), &self.audit_log) else {
            return left();
        };
        let Ok(pending) = serde_json::from_slice::<Pending>(&bytes) else {
            return store.delete(PENDING_KEY).await.or_else(|_| left());
        };
        // Only the source that wrote it can put it back. One kept before
        // sources were is of the only enforcer there was.
        let Some(enforcer) = enforcers
            .iter()
            .find(|own| pending.source.is_empty() || own.id == pending.source)
        else {
            return Err(format!(
                "an earlier change waits for its source {:?}, which is not configured or cannot apply a reach",
                pending.source
            ));
        };
        let outcome =
            match tokio::time::timeout(self.limit, enforcer.port.undo(&pending.plan)).await {
                Ok(Ok(())) => AuditOutcome::Succeeded,
                Ok(Err(error)) => AuditOutcome::Failed(error.to_string()),
                Err(_) => AuditOutcome::Failed("timed out".to_string()),
            };
        let restored = outcome == AuditOutcome::Succeeded;
        let actor = Principal {
            name: pending.actor,
            role: paapeos_core::model::Role::Operator,
        };
        let _ = audit
            .record(Self::event(&actor, UNDO_ACTION, &pending.target, outcome))
            .await;
        if restored && store.delete(PENDING_KEY).await.is_ok() {
            Ok(())
        } else {
            left()
        }
    }

    /// Whether a source of routes could not be read when `service` was
    /// compared: it may stay open through that one. A firewall that could
    /// not be read is in the same list and does not count, since nothing is
    /// written there.
    fn has_a_silent_source(&self, service: &ServiceReach) -> bool {
        service.unknown.iter().any(|unknown| {
            matches!(unknown, Unknown::RoutesUnreadable { source, .. }
                if self.providers.routes.iter().any(|own| own.id == *source))
        })
    }

    /// Whether the whole house has a source of routes this caller's view
    /// does not show that leads to `service`, or that could not be read.
    /// It is asked at the moment and nothing is kept: the view
    /// and its cache never learn of them.
    async fn hides_a_way_in(&self, service: &ServiceReach) -> bool {
        let whole = self.whole();
        let hidden = |id: &str| self.providers.routes.iter().all(|own| own.id != id);
        if !whole
            .providers
            .routes
            .iter()
            .any(|source| hidden(&source.id))
        {
            return false;
        }
        let (mut published, unreadable) = whole.read_routes().await;
        published.routes.retain(|route| hidden(&route.source));
        published.listeners.clear();
        let observed = Observations {
            route_sources: whole.providers.routes.len(),
            published,
            ..Observations::default()
        };
        let compared = compare(
            &self.security.settings.house(),
            std::slice::from_ref(&service.service),
            &[],
            &observed,
            time::now_unix(),
        );
        unreadable.iter().any(|(id, _)| hidden(id))
            || compared.services.iter().any(|one| !one.routes.is_empty())
    }

    /// The enforcer that writes to what carries `routes`: the one of the
    /// source that reported them, never another product's.
    fn enforcer_of(&self, routes: &[Route]) -> Result<&Source<dyn ReachEnforcer>, Refusal> {
        let Some(first) = routes.first() else {
            return Err(Refusal::RoutesNotKnown);
        };
        let mut sources: Vec<String> = routes.iter().map(|r| r.source.clone()).collect();
        sources.sort();
        sources.dedup();
        if sources.len() > 1 {
            return Err(Refusal::SeveralSources { sources });
        }
        self.providers
            .enforcers
            .iter()
            .find(|own| own.id == first.source)
            .ok_or_else(|| Refusal::ProxyNotSupported {
                route: first.name.clone(),
            })
    }

    fn check_apply(&self, actor: &Principal, request: &ApplyRequest) -> Result<(), ExposureError> {
        if !self.security.settings.apply {
            return Err(ExposureError::Refused {
                reason: Refusal::Off.slug().replace('_', " ")
                    + ": applying a reach is off ([exposure] apply = false)",
                field: "apply",
                forbidden: false,
            });
        }
        let decision = self.may_act_on(actor, &request.service, None);
        if decision == Decision::ByRole {
            return Err(ExposureError::Refused {
                reason: "only an operator may apply a reach".into(),
                field: "role",
                forbidden: true,
            });
        }
        if !self.services.iter().any(|s| s.id == request.service) {
            return Err(refused(
                format!("no service {:?}", request.service),
                "service",
            ));
        }
        if decision == Decision::ByRule {
            return Err(not_operated());
        }
        if self.security.prober.is_none() {
            return Err(refused(
                "nothing could check afterwards that the service still answers",
                "service",
            ));
        }
        if self.providers.enforcers.is_empty() {
            return Err(refused(
                "no source can apply a reach: it takes a cluster, or a proxy told where to write",
                "service",
            ));
        }
        Ok(())
    }
}

/// Where a change being checked is kept, so a server that stops in the
/// middle puts it back at its next start.
pub const PENDING_KEY: &str = "exposure/pending";

/// A change written and not yet checked.
#[derive(serde::Serialize, serde::Deserialize)]
struct Pending {
    /// The id of the source whose enforcer wrote it; empty in a record kept
    /// before there could be several.
    #[serde(default)]
    source: String,
    actor: String,
    target: String,
    plan: Plan,
}

/// One apply, carried out in a task of its own.
struct Run {
    /// Held until the change settles, even when the caller gave up.
    _one_at_a_time: Option<tokio::sync::OwnedMutexGuard<()>>,
    /// The id of the source `enforcer` is of.
    source: String,
    enforcer: Arc<dyn ReachEnforcer>,
    prober: Arc<dyn paapeos_core::exposure::reach::PageProber>,
    audit: Arc<dyn paapeos_core::ports::AuditLog>,
    store: Option<Arc<dyn StateStore>>,
    limit: Duration,
    settle: Duration,
    actor: Principal,
    target: String,
    plan: Plan,
    checks: Vec<String>,
    baseline: Vec<Option<u16>>,
}

/// Whether `after` is worse than `before`: no answer, a server error, or a
/// refusal (401, 403, 404) where there was none.
fn broke(before: Option<u16>, after: &paapeos_core::exposure::reach::PageProbe) -> bool {
    let refusal = |s: Option<u16>| matches!(s, Some(401 | 403 | 404));
    !after.works() || (refusal(after.status) && !refusal(before))
}

impl Run {
    async fn record(&self, outcome: AuditOutcome, action: &str, events: &mut Vec<AuditEvent>) {
        let event = Service::event(&self.actor, action, &self.target, outcome);
        // A failure to record the result is logged by the audit log; the
        // change itself has to finish either way.
        let _ = self.audit.record(event.clone()).await;
        events.push(event);
    }

    async fn undo(&self, events: &mut Vec<AuditEvent>) -> bool {
        let outcome = match tokio::time::timeout(self.limit, self.enforcer.undo(&self.plan)).await {
            Ok(Ok(())) => AuditOutcome::Succeeded,
            Ok(Err(error)) => AuditOutcome::Failed(error.to_string()),
            Err(_) => AuditOutcome::Failed("timed out".to_string()),
        };
        let restored = outcome == AuditOutcome::Succeeded;
        self.record(outcome, UNDO_ACTION, events).await;
        restored
    }

    /// The first check that broke after the tries.
    async fn first_broken(&self) -> Option<String> {
        for (url, before) in self.checks.iter().zip(&self.baseline) {
            let mut fine = false;
            for attempt in 0..CHECK_TRIES {
                if attempt > 0 {
                    tokio::time::sleep(self.settle).await;
                }
                if !broke(*before, &self.prober.probe(url).await) {
                    fine = true;
                    break;
                }
            }
            if !fine {
                return Some(url.clone());
            }
        }
        None
    }

    async fn go(self) -> (ApplyOutcome, Vec<AuditEvent>) {
        let mut events = Vec::new();
        let pending = Pending {
            source: self.source.clone(),
            actor: self.actor.name.clone(),
            target: self.target.clone(),
            plan: self.plan.clone(),
        };
        if let (Some(store), Ok(bytes)) = (&self.store, serde_json::to_vec(&pending)) {
            if let Err(error) = store.put(PENDING_KEY, bytes).await {
                let detail = format!("the change could not be kept for an undo: {error}");
                self.record(
                    AuditOutcome::Failed(detail.clone()),
                    APPLY_ACTION,
                    &mut events,
                )
                .await;
                return (ApplyOutcome::Failed { detail }, events);
            }
        }
        let written = tokio::time::timeout(self.limit, self.enforcer.apply(&self.plan)).await;
        // Whether the change stands or was put back: one that is neither
        // stays kept, to be put back at the next start or the next apply.
        let mut settled = true;
        let outcome = if let Some(detail) = match written {
            Ok(Ok(())) => None,
            Ok(Err(error)) => Some(error.to_string()),
            Err(_) => Some("timed out".to_string()),
        } {
            let restored = self.undo(&mut events).await;
            settled = restored;
            self.record(
                AuditOutcome::Failed(format!("{detail}; put back: {restored}")),
                APPLY_ACTION,
                &mut events,
            )
            .await;
            ApplyOutcome::Failed { detail }
        } else if let Some(check) = self.first_broken().await {
            let restored = self.undo(&mut events).await;
            settled = restored;
            self.record(
                AuditOutcome::Failed(format!("{check} stopped answering, so it was undone")),
                APPLY_ACTION,
                &mut events,
            )
            .await;
            ApplyOutcome::Undone { check, restored }
        } else {
            self.record(AuditOutcome::Succeeded, APPLY_ACTION, &mut events)
                .await;
            ApplyOutcome::Applied
        };
        if let (Some(store), true) = (&self.store, settled) {
            let _ = store.delete(PENDING_KEY).await;
        }
        (outcome, events)
    }
}

#[cfg(test)]
mod tests;
