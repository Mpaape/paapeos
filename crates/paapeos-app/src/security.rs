//! The Security module (ADR 33): the house's certificates, the reach of
//! each service, and the two actions that change it: declaring a reach and
//! applying one.

use crate::network::clipped;
use crate::{ActionError, Admission, Cached, Service};
use paapeos_core::exposure::certs::{judge, Authority, IssuerKind, Served};
use paapeos_core::exposure::enforce::{
    ApplyAnswer, ApplyOutcome, ApplyRequest, Plan, Refusal, Target,
};
use paapeos_core::exposure::reach::{
    compare, signs_in, Declaration, DeclareRequest, Observations, Published, Reach, Subject,
};
use paapeos_core::exposure::{concerns, Certificates, IssuerSource, Settings, View};
use paapeos_core::model::{time, AuditEvent, AuditOutcome, Principal};
use paapeos_core::ports::StateStore;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Where declarations are kept in the internal store.
pub const DECLARATIONS_KEY: &str = "exposure/declarations";
/// How many declarations are kept, oldest dropped first.
const DECLARATIONS_KEPT: usize = 1_000;
/// How long the view is reused.
const VIEW_TTL: Duration = Duration::from_secs(30);
/// How many times each check is tried after a change, a second apart.
const CHECK_TRIES: usize = 3;

/// The audit action of a declaration.
pub const DECLARE_ACTION: &str = "exposure.declare";
/// The audit action of an apply.
pub const APPLY_ACTION: &str = "exposure.apply";
/// The audit action of an undo after a failed check.
pub const UNDO_ACTION: &str = "exposure.undo";

/// What the Security module is given at start.
pub struct SecurityPart {
    /// `[exposure]`.
    pub settings: Settings,
    /// Checks what an address serves.
    pub served: Option<Arc<dyn paapeos_core::exposure::certs::ServedCheck>>,
    /// Asks a page once.
    pub prober: Option<Arc<dyn paapeos_core::exposure::reach::PageProber>>,
    /// Keeps declarations.
    pub store: Option<Arc<dyn StateStore>>,
    /// paapeOS's own address, checked after a change.
    pub own_url: Option<String>,
    /// Seconds between the tries of a check after a change.
    pub settle: Duration,
    cache: Cached<Arc<View>>,
}

impl Default for SecurityPart {
    fn default() -> Self {
        SecurityPart {
            settings: Settings::default(),
            served: None,
            prober: None,
            store: None,
            own_url: None,
            settle: Duration::from_secs(1),
            cache: Cached::new(VIEW_TTL),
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

    async fn observe(&self) -> Observations {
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
                    }
                    for listener in &mut found.listeners {
                        listener.source.clone_from(&id);
                    }
                    published.routes.extend(found.routes);
                    published.listeners.extend(found.listeners);
                }
                Ok(Err(error)) => unreadable.push((id, error.to_string())),
                Err(_) => unreadable.push((id, "timed out".to_string())),
            }
        }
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
                futures::future::join_all(self.services.iter().filter_map(|service| {
                    let url = service.url.clone()?;
                    let prober = prober.clone();
                    Some(async move { (service.id.clone(), prober.probe(&url).await) })
                }))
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

    async fn certificates(&self) -> Certificates {
        let sources =
            futures::future::join_all(self.providers.issuers.iter().map(|source| async {
                IssuerSource {
                    id: source.id.clone(),
                    name: source.name.clone(),
                    view: crate::section(Some(source.port.view()), self.limit).await,
                }
            }))
            .await;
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
                let mut served: Vec<Served> = futures::future::join_all(
                    addresses
                        .iter()
                        .map(|address| check.check(address, &trusted)),
                )
                .await;
                served.sort_by(|a, b| a.address.cmp(&b.address));
                served
            }
        };
        certificates.authority = authority;
        certificates
    }

    async fn load_view(&self) -> View {
        let (observed, certificates, declarations) =
            tokio::join!(self.observe(), self.certificates(), self.declarations());
        let now = time::now_unix();
        let house = self.security.settings.house();
        let reach = compare(
            &house,
            &self.subjects(),
            &declarations.unwrap_or_default(),
            &observed,
            now,
        );
        let concerns = concerns(&reach, &certificates, now);
        View {
            house,
            apply: self.security.settings.apply,
            reach,
            certificates,
            concerns,
        }
    }

    /// Everything the Security screen shows, reused for 30 seconds.
    pub async fn security(&self) -> Arc<View> {
        self.security
            .cache
            .get(|| async { Arc::new(self.load_view().await) })
            .await
    }

    /// One service's reach in detail, or `None` for a service that is not
    /// in the registry.
    pub async fn security_service_screen(
        &self,
        id: &str,
        tx: &crate::screens::Texts<'_>,
    ) -> Option<paapeos_core::presentation::ui::Screen> {
        let view = self.security().await;
        crate::screens::security::service(tx, &view, id, self.may_change_reach(tx.caller))
    }

    /// Trust this device, with the steps for `system` first.
    pub async fn trust_screen(
        &self,
        tx: &crate::screens::Texts<'_>,
        system: Option<paapeos_core::exposure::certs::System>,
    ) -> paapeos_core::presentation::ui::Screen {
        let view = self.security().await;
        crate::screens::security::trust(tx, &view.certificates, system)
    }

    /// The house's authority, when one is known: public data only.
    pub async fn house_authority(&self) -> Option<Authority> {
        self.security().await.certificates.authority.clone()
    }

    /// Whether `caller` may change a reach: an operator, with an audit log.
    #[must_use]
    pub fn may_change_reach(&self, caller: Option<&Principal>) -> bool {
        caller.is_some_and(|caller| caller.role.may_act()) && self.audit_log.is_some()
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
    /// `house` needs an operator; opening to `vpn` or `internet` also needs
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
        if !actor.role.may_act() {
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
        if request.reach == Reach::House {
            return Ok(());
        }
        if !request.confirm {
            return Err(refused(
                "not confirmed: opening a service beyond the house needs \"confirm\": true once the person agreed",
                "confirm",
            ));
        }
        if request.reason.trim().is_empty() {
            return Err(refused(
                "say why the service is opened beyond the house",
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
        let checked = self.check_apply(actor, request);
        let enforcer = match checked {
            Ok(enforcer) => enforcer,
            Err(error) => {
                return Err(self
                    .refuse(actor, APPLY_ACTION, &target_text, error)
                    .await?)
            }
        };
        self.security.cache.clear();
        let view = self.security().await;
        let Some(service) = view.reach.service(&request.service) else {
            let error = refused(format!("no service {:?}", request.service), "service");
            return Err(self
                .refuse(actor, APPLY_ACTION, &target_text, error)
                .await?);
        };
        let reach = request.reach.unwrap_or(service.declared);
        let target = Target {
            service: request.service.clone(),
            url: service.service.url.clone(),
            reach,
            house: self.security.settings.house(),
            vpn: self.security.settings.vpn_networks.clone(),
            routes: service.routes.clone(),
        };
        let plan = match tokio::time::timeout(self.limit, enforcer.plan(&target)).await {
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
                    AuditOutcome::Refused(refusal.slug().to_string()),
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
        self.record(
            Self::event(actor, APPLY_ACTION, &target_text, AuditOutcome::Requested),
            "the request",
        )
        .await?;
        let written = tokio::time::timeout(self.limit, enforcer.apply(&plan)).await;
        if let Some(detail) = match written {
            Ok(Ok(())) => None,
            Ok(Err(error)) => Some(error.to_string()),
            Err(_) => Some("timed out".to_string()),
        } {
            let restored = self.undo(actor, &enforcer, &plan, &target_text).await?;
            self.record(
                Self::event(
                    actor,
                    APPLY_ACTION,
                    &target_text,
                    AuditOutcome::Failed(format!("{detail}; put back: {restored}")),
                ),
                "the result",
            )
            .await?;
            self.security.cache.clear();
            return Ok(answer(ApplyOutcome::Failed { detail }, Vec::new()));
        }
        let checks: Vec<String> = service
            .service
            .url
            .iter()
            .chain(self.security.own_url.iter())
            .cloned()
            .collect();
        let failed = self.first_silent(&checks).await;
        let outcome = match failed {
            None => {
                self.record(
                    Self::event(actor, APPLY_ACTION, &target_text, AuditOutcome::Succeeded),
                    "the result",
                )
                .await?;
                ApplyOutcome::Applied
            }
            Some(check) => {
                let restored = self.undo(actor, &enforcer, &plan, &target_text).await?;
                self.record(
                    Self::event(
                        actor,
                        APPLY_ACTION,
                        &target_text,
                        AuditOutcome::Failed(format!(
                            "{check} stopped answering, so it was undone"
                        )),
                    ),
                    "the result",
                )
                .await?;
                ApplyOutcome::Undone { check, restored }
            }
        };
        self.security.cache.clear();
        Ok(answer(outcome, checks))
    }

    fn check_apply(
        &self,
        actor: &Principal,
        request: &ApplyRequest,
    ) -> Result<Arc<dyn paapeos_core::exposure::enforce::ReachEnforcer>, ExposureError> {
        if !self.security.settings.apply {
            return Err(ExposureError::Refused {
                reason: Refusal::Off.slug().replace('_', " ")
                    + ": applying a reach is off ([exposure] apply = false)",
                field: "apply",
                forbidden: false,
            });
        }
        if !actor.role.may_act() {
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
        if self.security.prober.is_none() {
            return Err(refused(
                "nothing could check afterwards that the service still answers",
                "service",
            ));
        }
        self.providers
            .enforcers
            .first()
            .map(|source| source.port.clone())
            .ok_or_else(|| {
                refused(
                    "no source can apply a reach: a cluster is needed",
                    "service",
                )
            })
    }

    /// The first of `urls` that does not answer after the tries.
    async fn first_silent(&self, urls: &[String]) -> Option<String> {
        let prober = self.security.prober.as_ref()?;
        for url in urls {
            let mut answered = false;
            for attempt in 0..CHECK_TRIES {
                if attempt > 0 {
                    tokio::time::sleep(self.security.settle).await;
                }
                let probe = prober.probe(url).await;
                if probe.answers && probe.error.is_none() {
                    answered = true;
                    break;
                }
            }
            if !answered {
                return Some(url.clone());
            }
        }
        None
    }

    async fn undo(
        &self,
        actor: &Principal,
        enforcer: &Arc<dyn paapeos_core::exposure::enforce::ReachEnforcer>,
        plan: &Plan,
        target: &str,
    ) -> Result<bool, ExposureError> {
        let undone = tokio::time::timeout(self.limit, enforcer.undo(plan)).await;
        let outcome = match undone {
            Ok(Ok(())) => AuditOutcome::Succeeded,
            Ok(Err(error)) => AuditOutcome::Failed(error.to_string()),
            Err(_) => AuditOutcome::Failed("timed out".to_string()),
        };
        let restored = outcome == AuditOutcome::Succeeded;
        self.record(Self::event(actor, UNDO_ACTION, target, outcome), "the undo")
            .await?;
        Ok(restored)
    }
}

#[cfg(test)]
mod tests;
