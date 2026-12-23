//! The smart home's use cases (ADR 26): read the home, and act on one
//! device.
//!
//! Acting follows the restart's rules: only an operator (or a person
//! `[home] people` names, or a rule of access grants `operate` on the home,
//! on what does not open the house, ADR 31, ADR 49), only a device
//! `[home] allow` names (a pattern never names one that opens the house),
//! a confirmation for every action on what opens the house, every attempt
//! audited (`requested` before the server is asked, then the outcome), and
//! the same per-caller limit as restarts.

use crate::{section, ActionError, Admission, Cached, Service, DATA_TTL};
use paapeos_core::home::{
    is_device_id, ActionKind, Device, HomeActionRequest, HomeAnswer, HomeCommand, HomeSettings,
    HomeState, HomeView,
};
use paapeos_core::model::{time, AuditEvent, AuditOutcome};
use paapeos_core::people::Asker;
use paapeos_core::service::Capability;
use paapeos_core::Section;
use std::time::Instant;

/// The audit name of an action on a device: `home.<action>`.
#[must_use]
pub fn audit_action(kind: ActionKind) -> String {
    format!("home.{}", kind.slug())
}

/// The smart home's part of the [`Service`]: `[home]` and the last read.
pub(crate) struct HomePart {
    pub(crate) settings: HomeSettings,
    cache: Cached<Section<HomeState>>,
}

impl Default for HomePart {
    fn default() -> HomePart {
        HomePart {
            settings: HomeSettings::default(),
            cache: Cached::new(DATA_TTL),
        }
    }
}

impl HomePart {
    /// The same settings, with nothing read yet.
    pub(crate) fn for_a_view(&self) -> HomePart {
        HomePart {
            settings: self.settings.clone(),
            ..HomePart::default()
        }
    }
}

impl Service {
    /// `[home]`: which devices may be acted on.
    #[must_use]
    pub fn with_home(mut self, settings: HomeSettings) -> Service {
        self.home.settings = settings;
        self
    }

    /// Whether a rule of access lets this person act on the home, as
    /// `[home] people` does for whom it names and never further: signed in
    /// as themselves, and not on what opens or guards the house.
    fn granted_the_home(&self, asker: &Asker) -> bool {
        asker.is_person()
            && self
                .providers
                .home
                .as_ref()
                .is_some_and(|home| self.granted_to_act(&home.source, Capability::Home))
    }

    /// Whether `asker` may act on a device `[home] allow` names, as far as
    /// who they are goes; `sensitive` when it opens or guards the house.
    fn may_act_at_home(&self, asker: &Asker, sensitive: bool) -> bool {
        self.home.settings.may_act(asker, sensitive) || (!sensitive && self.granted_the_home(asker))
    }

    /// The actions `asker` may ask for on `device` now: none for a viewer
    /// (but a person `[home] people` names or a rule grants the home, on
    /// what does not open the house), without an audit log or for a device
    /// `[home]` does not allow.
    #[must_use]
    pub fn home_actions(&self, asker: &Asker, device: &Device) -> Vec<ActionKind> {
        let may = self.may_act_at_home(asker, device.is_sensitive())
            && self.household_shows(asker, crate::household::HOME)
            && self.audit_log.is_some()
            && self
                .providers
                .home
                .as_ref()
                .is_none_or(|home| self.operates(&home.source, Capability::Home))
            && self.home.settings.allows(&device.id, device.is_sensitive());
        if may {
            device.kind.fitting().to_vec()
        } else {
            Vec::new()
        }
    }

    pub(crate) async fn home_state(&self) -> Section<HomeState> {
        let provider = self.providers.home.clone();
        self.home
            .cache
            .get(|| async move {
                section(
                    provider.as_ref().map(|provider| provider.home()),
                    self.limit,
                )
                .await
            })
            .await
    }

    /// The home, with the actions `asker` may ask for on each device;
    /// `None` when the home is not shown to them (ADR 31), and nothing is
    /// read then.
    pub async fn home(&self, asker: &Asker) -> Option<HomeView> {
        if !self.household_shows(asker, crate::household::HOME) {
            return None;
        }
        let mut home = self.home_state().await;
        if let Section::Ready(state) = &mut home {
            for device in &mut state.devices {
                device.actions = self.home_actions(asker, device);
            }
        }
        Some(HomeView {
            name: self.providers.home.as_ref().map(|provider| provider.name()),
            home,
        })
    }

    /// Carries out `request` for `actor`. A refusal is not an error: it
    /// comes back as an event whose outcome is [`AuditOutcome::Refused`],
    /// with `needs_confirmation` set when only a confirmation was missing.
    ///
    /// # Errors
    ///
    /// [`ActionError::TooMany`] over the caller's limit;
    /// [`ActionError::NotAudited`] without an audit log, or when an event
    /// cannot be written (if the `requested` one cannot, nothing was done).
    pub async fn home_act(
        &self,
        asker: &Asker,
        request: &HomeActionRequest,
    ) -> Result<HomeAnswer, ActionError> {
        let anonymous = paapeos_core::model::Principal {
            name: "anonymous".to_string(),
            role: paapeos_core::model::Role::Unknown,
        };
        // Nobody in particular is refused below, by role, and audited.
        let actor = asker.principal().unwrap_or(&anonymous);
        let Some(audit) = &self.audit_log else {
            return Err(ActionError::NotAudited(
                "no audit log is configured, so no action is carried out".to_string(),
            ));
        };
        let target: String = if is_device_id(&request.device) {
            request.device.clone()
        } else {
            request.device.escape_default().take(80).collect()
        };
        let event = |outcome| AuditEvent {
            at: time::rfc3339(time::now_unix()),
            actor: actor.name.clone(),
            action: audit_action(request.action),
            target: target.clone(),
            outcome,
            id: String::new(),
            via: None,
            reason: None,
            operation: None,
        };
        let refuse = |reason: String, needs_confirmation: bool| async move {
            let refused = event(AuditOutcome::Refused(reason));
            audit.record(refused.clone()).await.map_err(|error| {
                ActionError::NotAudited(format!("the refusal could not be recorded: {error}"))
            })?;
            self.ran(&refused).await;
            Ok(HomeAnswer {
                event: refused,
                needs_confirmation,
            })
        };
        match self
            .throttle
            .admit(&actor.name, self.action_limit, Instant::now())
        {
            Admission::Allowed => {}
            Admission::FirstOver(retry_after) => {
                refuse(
                    format!(
                        "more than {} actions in {} s: further attempts in this window are refused without being recorded",
                        self.action_limit.burst,
                        self.action_limit.window.as_secs()
                    ),
                    false,
                )
                .await?;
                return Err(ActionError::TooMany { retry_after });
            }
            Admission::Over(retry_after) => return Err(ActionError::TooMany { retry_after }),
        }
        let theirs = self.may_act_at_home(asker, false)
            && self.household_shows(asker, crate::household::HOME);
        if !actor.role.may_act() && !theirs {
            return refuse(
                "only an operator, or a person [home] people names, may act on the home"
                    .to_string(),
                false,
            )
            .await;
        }
        let command: HomeCommand = match request.command() {
            Ok(command) => command,
            Err(reason) => return refuse(reason, false).await,
        };
        if !is_device_id(&request.device) {
            return refuse("this is not a device id".to_string(), false).await;
        }
        let Some(provider) = self.providers.home.clone() else {
            return refuse("no home is configured".to_string(), false).await;
        };
        if !self.operates(&provider.source, Capability::Home) {
            return refuse(
                "you are granted to see this home, not to act on it".to_string(),
                false,
            )
            .await;
        }
        // The device as the server reports it now, not as a client says.
        self.home.cache.clear();
        let device = match self.home_state().await {
            Section::Ready(state) => state
                .devices
                .into_iter()
                .find(|device| device.id == request.device),
            Section::Failed(failure) => {
                return refuse(
                    format!("the home could not be read: {}", failure.message),
                    false,
                )
                .await
            }
            Section::NotConfigured => None,
        };
        let Some(device) = device else {
            return refuse("the home has no such device".to_string(), false).await;
        };
        let sensitive = device.is_sensitive();
        if !self.may_act_at_home(asker, sensitive) {
            return refuse(
                format!(
                    "{} opens or guards the house: only an operator may act on it",
                    device.id
                ),
                false,
            )
            .await;
        }
        if !self.home.settings.allows(&device.id, sensitive) {
            let reason = if sensitive {
                format!(
                    "{} opens or guards the house: it is read-only unless [home] allow names it exactly",
                    device.id
                )
            } else {
                format!(
                    "acting on {} is not allowed: add it to [home] allow",
                    device.id
                )
            };
            return refuse(reason, false).await;
        }
        if !device.kind.fitting().contains(&command.kind()) {
            return refuse(
                format!(
                    "{} does not fit a {}",
                    command.kind().slug(),
                    device.kind.slug()
                ),
                false,
            )
            .await;
        }
        if sensitive && !request.confirm {
            return refuse(
                format!(
                    "{} opens or guards the house: confirm the action to carry it out",
                    device.id
                ),
                true,
            )
            .await;
        }
        audit
            .record(event(AuditOutcome::Requested))
            .await
            .map_err(|error| {
                ActionError::NotAudited(format!(
                    "the request could not be recorded, so nothing was done: {error}"
                ))
            })?;
        let outcome = match tokio::time::timeout(self.limit, provider.act(&device, &command)).await
        {
            Ok(Ok(())) => AuditOutcome::Succeeded,
            Ok(Err(error)) => AuditOutcome::Failed(error.to_string()),
            Err(_) => AuditOutcome::Failed("timed out".to_string()),
        };
        self.home.cache.clear();
        let done = event(outcome);
        audit.record(done.clone()).await.map_err(|error| {
            ActionError::NotAudited(format!(
                "the action {} but its result could not be recorded: {error}",
                done.outcome.slug()
            ))
        })?;
        self.ran(&done).await;
        Ok(HomeAnswer {
            event: done,
            needs_confirmation: false,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Providers;
    use async_trait::async_trait;
    use paapeos_core::home::{DeviceKind, DeviceState, HomeProvider};
    use paapeos_core::model::{Principal, Role};
    use paapeos_core::ports::{AuditLog, ProviderResult, Sourced};
    use paapeos_store::MemoryStore;
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    /// A home with a light, a garage door and a lock, that records what it
    /// was asked to do.
    #[derive(Default)]
    struct FakeHome {
        acted: Mutex<Vec<(String, HomeCommand)>>,
    }

    fn device(id: &str, kind: DeviceKind, state: DeviceState) -> Device {
        Device {
            id: id.into(),
            name: id.into(),
            kind,
            area: None,
            state,
            brightness: None,
            temperature: None,
            target: None,
            unit: None,
            battery: None,
            sensitive: kind.always_sensitive(),
            needs_code: false,
            actions: Vec::new(),
        }
    }

    #[async_trait]
    impl HomeProvider for FakeHome {
        fn name(&self) -> String {
            "Test home".into()
        }
        async fn home(&self) -> ProviderResult<HomeState> {
            Ok(HomeState {
                areas: Vec::new(),
                devices: vec![
                    device("light.hall", DeviceKind::Light, DeviceState::Off),
                    device("cover.garage", DeviceKind::Opening, DeviceState::Closed),
                    device("lock.front", DeviceKind::Lock, DeviceState::Locked),
                    device("scene.movie", DeviceKind::Scene, DeviceState::Idle),
                ],
            })
        }
        async fn act(&self, device: &Device, command: &HomeCommand) -> ProviderResult<()> {
            self.acted
                .lock()
                .unwrap()
                .push((device.id.clone(), *command));
            Ok(())
        }
    }

    fn service(allow: &[&str]) -> (Service, Arc<FakeHome>, Arc<MemoryStore>) {
        let home = Arc::new(FakeHome::default());
        let store = Arc::new(MemoryStore::default());
        let providers = Providers {
            home: Some(Sourced::new("home", home.clone())),
            ..Providers::default()
        };
        let service = Service::new(providers, Vec::new(), Duration::from_secs(2))
            .with_audit(store.clone())
            .with_home(HomeSettings {
                allow: allow.iter().map(|s| (*s).to_string()).collect(),
                people: vec!["ana".to_string()],
            });
        (service, home, store)
    }

    fn operator() -> Asker {
        Asker::person(Principal {
            name: "phone".into(),
            role: Role::Operator,
        })
    }

    fn request(
        device: &str,
        action: ActionKind,
        value: Option<f64>,
        confirm: bool,
    ) -> HomeActionRequest {
        HomeActionRequest {
            device: device.into(),
            action,
            value,
            confirm,
        }
    }

    #[tokio::test]
    async fn an_allowed_device_is_acted_on_and_audited_before_and_after() {
        let (service, home, store) = service(&["light.*"]);
        let answer = service
            .home_act(
                &operator(),
                &request("light.hall", ActionKind::Dim, Some(40.0), false),
            )
            .await
            .unwrap();
        assert_eq!(answer.event.outcome, AuditOutcome::Succeeded);
        assert_eq!(
            home.acted.lock().unwrap().as_slice(),
            [("light.hall".to_string(), HomeCommand::Dim { percent: 40 })]
        );
        let events = store.recent(10).await.unwrap();
        assert_eq!(events.len(), 2);
        assert_eq!(events[1].outcome, AuditOutcome::Requested);
        assert_eq!(events[0].action, "home.dim");
        assert_eq!(events[0].target, "light.hall");
    }

    #[tokio::test]
    async fn a_pattern_never_opens_the_house() {
        let (service, home, store) = service(&["light.*", "cover.*", "lock.*"]);
        for id in ["cover.garage", "lock.front"] {
            let answer = service
                .home_act(&operator(), &request(id, ActionKind::Off, None, true))
                .await
                .unwrap();
            assert!(
                matches!(&answer.event.outcome, AuditOutcome::Refused(reason) if reason.contains("read-only")),
                "{answer:?}"
            );
        }
        assert!(home.acted.lock().unwrap().is_empty());
        assert_eq!(store.recent(10).await.unwrap().len(), 2);
        // And the screen offers nothing on them.
        let view = service.home(&operator()).await.unwrap();
        let Section::Ready(state) = view.home else {
            panic!("ready")
        };
        let lock = state.devices.iter().find(|d| d.id == "lock.front").unwrap();
        assert!(lock.actions.is_empty());
    }

    #[tokio::test]
    async fn what_opens_the_house_needs_its_exact_id_and_a_confirmation() {
        let (service, home, _store) = service(&["lock.front"]);
        let unconfirmed = service
            .home_act(
                &operator(),
                &request("lock.front", ActionKind::Off, None, false),
            )
            .await
            .unwrap();
        assert!(unconfirmed.needs_confirmation);
        assert!(home.acted.lock().unwrap().is_empty());
        let confirmed = service
            .home_act(
                &operator(),
                &request("lock.front", ActionKind::Off, None, true),
            )
            .await
            .unwrap();
        assert_eq!(confirmed.event.outcome, AuditOutcome::Succeeded);
        assert_eq!(home.acted.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn viewers_unlisted_devices_and_wrong_actions_are_refused() {
        let (service, home, store) = service(&["light.hall", "scene.*"]);
        let viewer = Asker::person(Principal {
            name: "tv".into(),
            role: Role::Viewer,
        });
        for (who, request) in [
            (&viewer, request("light.hall", ActionKind::On, None, false)),
            (
                &operator(),
                request("switch.kettle", ActionKind::On, None, false),
            ),
            (
                &operator(),
                request("scene.movie", ActionKind::Off, None, false),
            ),
            (
                &operator(),
                request("light.hall", ActionKind::Dim, Some(0.0), false),
            ),
            (&operator(), request("../etc", ActionKind::On, None, false)),
        ] {
            let answer = service.home_act(who, &request).await.unwrap();
            assert!(
                matches!(answer.event.outcome, AuditOutcome::Refused(_)),
                "{answer:?}"
            );
        }
        assert!(home.acted.lock().unwrap().is_empty());
        assert_eq!(store.recent(10).await.unwrap().len(), 5);
        let viewed = service.home(&viewer).await.unwrap();
        let Section::Ready(state) = viewed.home else {
            panic!("ready")
        };
        assert!(state.devices.iter().all(|d| d.actions.is_empty()));
    }

    #[tokio::test]
    async fn callers_are_throttled_like_restarts() {
        let (service, _home, store) = service(&["light.*"]);
        let service = service.with_action_limit(crate::ActionLimit {
            burst: 2,
            window: Duration::from_secs(60),
        });
        for _ in 0..2 {
            service
                .home_act(
                    &operator(),
                    &request("light.hall", ActionKind::On, None, false),
                )
                .await
                .unwrap();
        }
        for _ in 0..3 {
            assert!(matches!(
                service
                    .home_act(
                        &operator(),
                        &request("light.hall", ActionKind::On, None, false)
                    )
                    .await,
                Err(ActionError::TooMany { .. })
            ));
        }
        // Two actions of two events each, and one recorded refusal.
        assert_eq!(store.recent(20).await.unwrap().len(), 5);
    }

    #[tokio::test]
    async fn the_catalog_opens_the_house_only_when_confirmed() {
        use crate::actions::{catalog, Called};
        use paapeos_core::api::actions::{CallRequest, ErrorKind, OperationState};
        let (service, home, store) = service(&["lock.front", "light.*"]);
        let call = |arguments: serde_json::Value| {
            let service = &service;
            async move {
                let request = CallRequest {
                    arguments: arguments.as_object().unwrap().clone(),
                    ..CallRequest::default()
                };
                service
                    .call(&operator(), catalog::HOME_ACT, request, None, "en")
                    .await
            }
        };
        let open = serde_json::json!({ "device": "lock.front", "action": "off" });
        let refused = call(open).await.unwrap_err();
        assert_eq!(refused.body.kind, ErrorKind::Invalid);
        assert_eq!(refused.body.needs.as_deref(), Some("confirm"));
        assert!(home.acted.lock().unwrap().is_empty());
        let dim = serde_json::json!({ "device": "light.hall", "action": "dim", "value": 40 });
        let Called::Ran(answer) = call(dim).await.unwrap() else {
            panic!("it ran");
        };
        assert_eq!(answer.operation.state, OperationState::Succeeded);
        let wrong = serde_json::json!({ "device": "light.hall", "action": "dim", "value": "40" });
        assert_eq!(call(wrong).await.unwrap_err().body.kind, ErrorKind::Invalid);
        let events = store.recent(10).await.unwrap();
        assert_eq!(events.len(), 3, "the refusal, the request and its outcome");
        assert!(events.iter().all(|event| event.operation.is_some()));
    }

    #[tokio::test]
    async fn a_member_named_in_home_people_switches_lights_never_the_locks() {
        let (service, home, _store) = service(&["light.*", "lock.front"]);
        let declared: paapeos_core::sections::SectionDeclaration = toml::from_str(
            "id = \"home\"\nicon = \"home\"\norder = 30\naudience = \"member\"\nnames = { en = \"Home\", es = \"Casa\", pt = \"Casa\" }\n",
        )
        .unwrap();
        let without = service;
        let ana = Asker::person(Principal {
            name: "ana".into(),
            role: Role::Member,
        });
        // The home section is not declared for members: no home at all.
        assert!(without.home(&ana).await.is_none());
        let refused = without
            .home_act(&ana, &request("light.hall", ActionKind::On, None, false))
            .await
            .unwrap();
        assert!(matches!(refused.event.outcome, AuditOutcome::Refused(_)));
        let service = without
            .with_sections(paapeos_core::sections::SectionCatalog::new(vec![declared]).unwrap());
        let view = service.home(&ana).await.unwrap();
        let Section::Ready(state) = view.home else {
            panic!("ready")
        };
        let actions = |id: &str| {
            state
                .devices
                .iter()
                .find(|d| d.id == id)
                .unwrap()
                .actions
                .clone()
        };
        assert!(!actions("light.hall").is_empty());
        assert!(actions("lock.front").is_empty());
        let done = service
            .home_act(&ana, &request("light.hall", ActionKind::On, None, false))
            .await
            .unwrap();
        assert_eq!(done.event.outcome, AuditOutcome::Succeeded);
        assert_eq!(done.event.actor, "ana");
        for confirm in [false, true] {
            let lock = service
                .home_act(&ana, &request("lock.front", ActionKind::Off, None, confirm))
                .await
                .unwrap();
            assert!(
                matches!(&lock.event.outcome, AuditOutcome::Refused(reason) if reason.contains("only an operator")),
                "{lock:?}"
            );
        }
        // Another member, not named, sees the home and acts on nothing.
        let bo = Asker::person(Principal {
            name: "bo".into(),
            role: Role::Member,
        });
        assert!(service.home(&bo).await.is_some());
        let refused = service
            .home_act(&bo, &request("light.hall", ActionKind::On, None, false))
            .await
            .unwrap();
        assert!(matches!(refused.event.outcome, AuditOutcome::Refused(_)));
        // A program with ana's name acts on nothing.
        let program = Asker::program(
            Principal {
                name: "ana".into(),
                role: Role::Member,
            },
            paapeos_core::credentials::ActorKind::Agent,
            None,
        );
        let refused = service
            .home_act(
                &program,
                &request("light.hall", ActionKind::On, None, false),
            )
            .await
            .unwrap();
        assert!(matches!(refused.event.outcome, AuditOutcome::Refused(_)));
        assert_eq!(home.acted.lock().unwrap().len(), 1);
    }

    /// `operate` on the home counts as being named in `[home] people`: the
    /// lights, never the locks, and only for who the home is shown to.
    #[tokio::test]
    async fn a_rule_on_the_home_gives_a_member_its_lights_never_its_locks() {
        use paapeos_core::access::Subject;
        use paapeos_core::credentials::ActorKind;
        let (service, home, _store) = service(&["light.*", "lock.front"]);
        let rules = "[services.home]\nagents = true\npeople = { bo = \"operate\", \
             ana = \"read\", vi = \"operate\", op = \"read\", cy = \"none\" }\n\
             [services.other]\npeople = { di = \"operate\" }\n";
        let hidden = Arc::new(service.with_access(toml::from_str(rules).unwrap()));
        let declared: paapeos_core::sections::SectionDeclaration = toml::from_str(
            "id = \"home\"\nicon = \"home\"\norder = 30\naudience = \"member\"\nnames = { en = \"Home\", es = \"Casa\", pt = \"Casa\" }\n",
        )
        .unwrap();
        let sections = paapeos_core::sections::SectionCatalog::new(vec![declared]).unwrap();
        let (with_section, home_of_it, _) = super::tests::service(&["light.*", "lock.front"]);
        let shown = Arc::new(
            with_section
                .with_access(toml::from_str(rules).unwrap())
                .with_sections(sections),
        );
        let person = |name: &str, role| {
            Asker::person(Principal {
                name: name.into(),
                role,
            })
        };
        let view_of = |house: &Arc<Service>, asker: &Asker, kind, owner: Option<&str>| {
            let subject = Subject::program(asker.principal().unwrap(), kind, owner);
            house.viewed(&house.visible_to(&subject))
        };
        let light = || request("light.hall", ActionKind::On, None, false);
        let lock = || request("lock.front", ActionKind::Off, None, true);
        let reason = |answer: &HomeAnswer| match &answer.event.outcome {
            AuditOutcome::Refused(reason) => reason.clone(),
            _ => String::new(),
        };

        // bo is granted it, but the home section is not shown to members.
        let bo = person("bo", Role::Member);
        let view = view_of(&hidden, &bo, ActorKind::Person, Some("bo"));
        assert!(view.home(&bo).await.is_none());
        let refused = view.home_act(&bo, &light()).await.unwrap();
        assert!(reason(&refused).starts_with("only an operator"));
        assert!(home.acted.lock().unwrap().is_empty());

        for (name, role, lights, locks) in [
            ("bo", Role::Member, "", "only an operator"),
            ("vi", Role::Viewer, "", "only an operator"),
            // Named in [home] people, and the rule gives less: it decides.
            (
                "ana",
                Role::Member,
                "you are granted to see",
                "you are granted to see",
            ),
            (
                "op",
                Role::Operator,
                "you are granted to see",
                "you are granted to see",
            ),
            // A grant on another service is not one on the home.
            ("di", Role::Member, "only an operator", "only an operator"),
            ("cy", Role::Member, "only an operator", "only an operator"),
            ("cy", Role::Operator, "no home is", "no home is"),
        ] {
            let who = person(name, role);
            let view = view_of(&shown, &who, ActorKind::Person, Some(name));
            let before = home_of_it.acted.lock().unwrap().len();
            let light = reason(&view.home_act(&who, &light()).await.unwrap());
            let lock = reason(&view.home_act(&who, &lock()).await.unwrap());
            assert_eq!(light.is_empty(), lights.is_empty(), "{name}: {light}");
            assert!(light.starts_with(lights), "{name}: {light}");
            assert!(lock.contains(locks), "{name}: {lock}");
            let acted = home_of_it.acted.lock().unwrap().len() - before;
            assert_eq!(acted, usize::from(lights.is_empty()), "{name}");
            // The buttons say the same.
            if let Some(Section::Ready(state)) = view.home(&who).await.map(|view| view.home) {
                for device in &state.devices {
                    let offered = device.id == "light.hall" && lights.is_empty();
                    assert_eq!(!device.actions.is_empty(), offered, "{name} {}", device.id);
                }
            }
        }

        // As [home] people, for the person themselves: not their programs.
        for (name, kind) in [("bo/tv", ActorKind::Client), ("bo-agent", ActorKind::Agent)] {
            let principal = Principal {
                name: name.into(),
                role: Role::Member,
            };
            let program = Asker::program(principal, kind, None);
            let view = view_of(&shown, &program, kind, Some("bo"));
            let refused = view.home_act(&program, &light()).await.unwrap();
            assert!(reason(&refused).starts_with("only an operator"), "{name}");
        }
    }
}
