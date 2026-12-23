use super::*;
use crate::actions::{catalog, Called};
use crate::Providers;
use async_trait::async_trait;
use paapeos_core::api::actions::{CallRequest, ErrorBody, Operation, OperationState};
use paapeos_core::consoles::Filter;
use paapeos_core::ports::{ProviderError, ProviderResult};
use paapeos_store::MemoryStore;
use tokio::sync::Notify;

/// A converter with two consoles, whose changes fail or wait when told to.
struct FakeConverter {
    state: Mutex<ConverterState>,
    /// The next change stops half-way, with the slot already chosen.
    half: Mutex<bool>,
    /// Whether it can be put back.
    comes_back: bool,
    /// When set, a change waits here.
    gate: Option<Arc<Notify>>,
}

fn first() -> ConverterState {
    ConverterState {
        slot: Some("A".into()),
        resolution: Some("1080p".into()),
        scanlines: false,
        filters: vec![Filter {
            id: "line_filter".into(),
            on: true,
        }],
    }
}

impl FakeConverter {
    fn new() -> FakeConverter {
        FakeConverter {
            state: Mutex::new(first()),
            half: Mutex::new(false),
            comes_back: true,
            gate: None,
        }
    }

    fn now(&self) -> ConverterState {
        locked(&self.state).clone()
    }
}

#[async_trait]
impl VideoConverter for FakeConverter {
    fn name(&self) -> String {
        "Converter".into()
    }
    fn consoles(&self) -> Vec<Console> {
        [("console-1", "A", "HDMI 1"), ("console-2", "B", "HDMI 2")]
            .map(|(id, slot, input)| Console {
                id: id.into(),
                name: format!("Console {slot}"),
                slot: slot.into(),
                input: input.into(),
            })
            .to_vec()
    }
    fn resolutions(&self) -> Vec<String> {
        vec!["1080p".into(), "720p".into()]
    }
    async fn state(&self) -> ProviderResult<ConverterState> {
        Ok(self.now())
    }
    async fn apply(&self, command: &ConverterCommand) -> ProviderResult<()> {
        if let Some(gate) = &self.gate {
            gate.notified().await;
        }
        let mut state = locked(&self.state);
        match command {
            ConverterCommand::Slot(slot) => state.slot = Some(slot.clone()),
            ConverterCommand::Resolution(one) => state.resolution = Some(one.clone()),
            ConverterCommand::Scanlines(on) => state.scanlines = *on,
            ConverterCommand::Filter(_, on) => state.filters[0].on = *on,
            ConverterCommand::Restore => *state = first(),
        }
        if std::mem::take(&mut *locked(&self.half)) {
            return Err(ProviderError::Unreachable("it went away".into()));
        }
        Ok(())
    }
    async fn put_back(&self, kept: &ConverterState) -> ProviderResult<()> {
        if !self.comes_back {
            return Err(ProviderError::Unreachable("still away".into()));
        }
        *locked(&self.state) = kept.clone();
        Ok(())
    }
}

fn service(converter: FakeConverter) -> (Arc<Service>, Arc<FakeConverter>, Arc<MemoryStore>) {
    let converter = Arc::new(converter);
    let store = Arc::new(MemoryStore::default());
    let providers = Providers {
        converters: vec![Sourced::new("converter", converter.clone())],
        ..Providers::default()
    };
    let service =
        Service::new(providers, Vec::new(), Duration::from_secs(2)).with_audit(store.clone());
    (Arc::new(service), converter, store)
}

fn asker(role: Role) -> Asker {
    Asker::person(Principal {
        name: "phone".into(),
        role,
    })
}

async fn call(
    service: &Service,
    role: Role,
    action: &str,
    arguments: serde_json::Value,
) -> Result<Operation, Box<ErrorBody>> {
    let request = CallRequest {
        arguments: arguments.as_object().cloned().unwrap(),
        ..CallRequest::default()
    };
    match service
        .call(&asker(role), action, request, None, "en")
        .await
    {
        Ok(Called::Ran(answer)) => Ok(answer.operation),
        Ok(other) => panic!("{other:?}"),
        Err(error) => Err(Box::new(error.body)),
    }
}

fn select(console: &str) -> serde_json::Value {
    serde_json::json!({ "converter": "converter", "console": console })
}

fn set(setting: &str, value: &str) -> serde_json::Value {
    serde_json::json!({ "converter": "converter", "setting": setting, "value": value })
}

#[tokio::test]
async fn choosing_a_console_loads_its_slot_and_names_the_input() {
    let (service, converter, store) = service(FakeConverter::new());
    let view = service.converters_for(&asker(Role::Viewer)).await.unwrap();
    let one = &view.converters[0];
    assert!(one.reachable && !one.may_act && one.error.is_none());
    assert!(one.consoles[0].current && !one.consoles[1].current);

    let done = call(
        &service,
        Role::Operator,
        catalog::CONSOLES_SELECT,
        select("console-2"),
    )
    .await
    .unwrap();
    assert_eq!(done.state, OperationState::Succeeded);
    assert_eq!(
        done.detail.as_deref(),
        Some("Console B is ready: choose HDMI 2 on the television")
    );
    assert_eq!(done.result.unwrap()["console"]["input"], "HDMI 2");
    assert_eq!(converter.now().slot.as_deref(), Some("B"));
    // What was read before the change is forgotten.
    let view = service
        .converters_for(&asker(Role::Operator))
        .await
        .unwrap();
    assert!(view.converters[0].may_act && view.converters[0].consoles[1].current);
    let events = store.recent(10).await.unwrap();
    assert_eq!(events[0].outcome, AuditOutcome::Succeeded);
    assert_eq!(events[1].outcome, AuditOutcome::Requested);
    assert_eq!(
        (events[0].action.as_str(), events[0].target.as_str()),
        (SELECT_AUDIT, "converter/console-2")
    );
}

#[tokio::test]
async fn a_setting_is_checked_before_anything_is_sent() {
    let (service, converter, _store) = service(FakeConverter::new());
    for (setting, value) in [
        ("scanlines", "on"),
        ("resolution", "720p"),
        ("line_filter", "off"),
    ] {
        call(
            &service,
            Role::Operator,
            catalog::CONSOLES_SET,
            set(setting, value),
        )
        .await
        .unwrap();
    }
    let changed = converter.now();
    assert!(changed.scanlines && !changed.filters[0].on);
    assert_eq!(changed.resolution.as_deref(), Some("720p"));
    call(
        &service,
        Role::Operator,
        catalog::CONSOLES_RESTORE,
        serde_json::json!({ "converter": "converter" }),
    )
    .await
    .unwrap();
    assert_eq!(converter.now(), first());
}

#[tokio::test]
async fn what_the_converter_does_not_declare_is_refused() {
    let (service, converter, _store) = service(FakeConverter::new());
    for (action, arguments, kind, needs) in [
        (
            catalog::CONSOLES_SET,
            set("scanlines", "yes"),
            ErrorKind::Invalid,
            "value",
        ),
        (
            catalog::CONSOLES_SET,
            set("resolution", "9000p"),
            ErrorKind::Invalid,
            "value",
        ),
        (
            catalog::CONSOLES_SET,
            set("a", "on"),
            ErrorKind::Invalid,
            "setting",
        ),
        (
            catalog::CONSOLES_SELECT,
            select("console-3"),
            ErrorKind::NotFound,
            "console",
        ),
    ] {
        let refused = call(&service, Role::Operator, action, arguments)
            .await
            .unwrap_err();
        assert_eq!(
            (refused.kind, refused.needs.as_deref()),
            (kind, Some(needs)),
            "{refused:?}"
        );
    }
    assert_eq!(converter.now(), first());
}

#[tokio::test]
async fn a_change_that_fails_half_way_is_put_back_and_says_both() {
    let (service, converter, store) = service(FakeConverter::new());
    *locked(&converter.half) = true;
    let failed = call(
        &service,
        Role::Operator,
        catalog::CONSOLES_SELECT,
        select("console-2"),
    )
    .await
    .unwrap();
    assert_eq!(failed.state, OperationState::Failed);
    let detail = failed.detail.unwrap();
    assert!(
        detail.contains("it went away") && detail.contains("is as it was before"),
        "{detail}"
    );
    assert_eq!(converter.now(), first());
    let events = store.recent(1).await.unwrap();
    assert!(matches!(events[0].outcome, AuditOutcome::Failed(_)));
}

#[tokio::test]
async fn one_that_cannot_be_put_back_says_so() {
    let (service, converter, _store) = service(FakeConverter {
        half: Mutex::new(true),
        comes_back: false,
        ..FakeConverter::new()
    });
    let failed = call(
        &service,
        Role::Operator,
        catalog::CONSOLES_SELECT,
        select("console-2"),
    )
    .await
    .unwrap();
    let detail = failed.detail.unwrap();
    assert!(detail.contains("could not be put back"), "{detail}");
    assert_ne!(converter.now(), first());
}

#[tokio::test]
async fn two_changes_do_not_run_together_and_one_left_alone_ends() {
    let gate = Arc::new(Notify::new());
    let (service, converter, store) = service(FakeConverter {
        gate: Some(gate.clone()),
        ..FakeConverter::new()
    });
    let running = tokio::spawn({
        let service = service.clone();
        async move {
            call(
                &service,
                Role::Operator,
                catalog::CONSOLES_SELECT,
                select("console-2"),
            )
            .await
        }
    });
    while store.recent(10).await.unwrap().is_empty() {
        tokio::task::yield_now().await;
    }
    let refused = call(
        &service,
        Role::Operator,
        catalog::CONSOLES_SET,
        set("scanlines", "on"),
    )
    .await
    .unwrap_err();
    assert_eq!(refused.kind, ErrorKind::Conflict);
    // Whoever asked is gone; the change still ends, and is audited.
    running.abort();
    let _ = running.await;
    gate.notify_one();
    let ended = tokio::time::timeout(Duration::from_secs(5), async {
        while store.recent(1).await.unwrap()[0].outcome != AuditOutcome::Succeeded {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    });
    ended.await.unwrap();
    assert_eq!(converter.now().slot.as_deref(), Some("B"));
}

#[tokio::test]
async fn who_may_not_act_changes_nothing_and_is_audited() {
    let (service, converter, store) = service(FakeConverter::new());
    for role in [Role::Viewer, Role::Member] {
        let refused = call(
            &service,
            role,
            catalog::CONSOLES_SELECT,
            select("console-2"),
        )
        .await
        .unwrap_err();
        assert_eq!(refused.kind, ErrorKind::Forbidden);
    }
    assert_eq!(converter.now(), first());
    let events = store.recent(10).await.unwrap();
    assert_eq!(events.len(), 2);
    assert!(events
        .iter()
        .all(|event| matches!(event.outcome, AuditOutcome::Refused(_))));
    // A member the games are not shown to reads nothing either.
    assert!(service.converters_for(&asker(Role::Member)).await.is_none());
}
