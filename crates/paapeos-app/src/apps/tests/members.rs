//! A member runs an app's action: who may, what is asked first, and what is
//! kept of a personal one.

use super::*;
use crate::audit::{within, AuditContext};
use paapeos_core::api::actions::ActionSpec;
use paapeos_core::credentials::ActorKind;
use paapeos_core::model::{AuditFilter, AuditVia};
use paapeos_core::Section;

pub(super) const GOALS: &str = "personal-finance";

/// Actions for members beside the fixture's own, which are for operators.
const HOUSEHOLD: &str = r#"
[[actions]]
id = "tick"
label = "Done"
labels = { es = "Hecho" }
role = "member"
undo = "untick"
personal = true
audit = { verb = "quest.tick", target = "{quest}" }

[[actions.params]]
name = "quest"
type = "string"
max_length = 64

[[actions]]
id = "untick"
label = "Undo"
role = "member"
undo = "tick"
personal = true
audit = { verb = "quest.untick" }

[[actions]]
id = "water"
label = "Water the plants"
labels = { es = "Regar las plantas" }
role = "member"
undo = "dry"
audit = { verb = "plants.water" }

[[actions]]
id = "dry"
label = "Not watered"
role = "member"
confirm = "Say they were not watered?"
audit = { verb = "plants.dry" }
"#;

pub(super) fn manifest(audience: &str) -> String {
    let text = HTTP.replace("\r\n", "\n").replacen(
        "section = \"finance\"",
        &format!("section = \"finance\"\naudience = \"{audience}\""),
        1,
    );
    format!("{text}{HOUSEHOLD}")
}

/// A world with the app of the household installed for `audience`, granted
/// `actions`, which answers that every one succeeded.
async fn granted(audience: &str, actions: &[&str]) -> World {
    let w = household().await;
    w.app.manifest(&manifest(audience));
    let grants = Grants {
        actions: actions.iter().map(|a| LocalId::new(a).unwrap()).collect(),
        ..Grants::default()
    };
    let request = InstallRequest {
        endpoint: Some(format!("{ENDPOINT}/")),
        grants,
        ..InstallRequest::default()
    };
    w.apps.install(&operator(), request).await.unwrap();
    w.app
        .json("/paapeos/v1/actions", json!({ "outcome": "succeeded" }));
    w
}

pub(super) const ALL: [&str; 5] = ["archive", "tick", "untick", "water", "dry"];

pub(super) async fn run(
    apps: &Apps,
    asker: &Asker,
    action: &str,
    value: Value,
) -> Result<ActionDone, AppError> {
    let actor = asker.principal().unwrap();
    apps.run_action(asker, actor, GOALS, action, params(value), "en")
        .await
}

async fn refused(apps: &Apps, asker: &Asker, action: &str, value: Value) -> AppRefusalKind {
    refusal(run(apps, asker, action, value).await.unwrap_err()).kind
}

fn agent(role: Role) -> Asker {
    let who = Principal {
        name: "helper".into(),
        role,
    };
    Asker::program(who, ActorKind::Agent, None)
}

impl World {
    /// The newest audit entry, as text.
    async fn last(&self) -> AuditEvent {
        self.store.recent(1).await.unwrap().remove(0)
    }
}

#[tokio::test]
async fn a_member_runs_what_was_granted_for_members_and_nothing_else() {
    let w = granted("member", &["archive", "water", "dry"]).await;
    let kid = Asker::person(member());
    // No audience is written: it follows the role.
    let done = run(&w.apps, &kid, "water", json!({})).await.unwrap();
    assert_eq!(done.event.action, "app.personal-finance.plants.water");
    assert_eq!(done.event.actor, "kid");
    assert_eq!(w.events().await.last(), Some(&"action_ran"));
    // A viewer is of the household too.
    let guest = Asker::person(viewer());
    run(&w.apps, &guest, "water", json!({})).await.unwrap();
    let calls = w.app.seen("/paapeos/v1/actions").len();
    let (forbidden, not_granted) = (AppRefusalKind::Forbidden, AppRefusalKind::NotGranted);
    for (action, value, kind, audited) in [
        // For operators.
        (
            "archive",
            json!({ "month": "current" }),
            forbidden,
            "archive",
        ),
        // For members, and the operator did not grant it.
        ("tick", json!({ "quest": "run" }), not_granted, "personal"),
        // Not one of the app.
        ("fly", json!({}), forbidden, "fly"),
    ] {
        assert_eq!(
            refused(&w.apps, &kid, action, value).await,
            kind,
            "{action}"
        );
        let last = w.last().await;
        assert_eq!(last.outcome.slug(), "refused", "{action}");
        assert_eq!(last.actor, "kid");
        assert_eq!(last.action, format!("app.{GOALS}.{audited}"));
    }
    assert_eq!(w.app.seen("/paapeos/v1/actions").len(), calls);
}

#[tokio::test]
async fn an_audience_still_narrows_an_action_for_members() {
    let w = granted("viewer", &ALL).await;
    let kid = Asker::person(member());
    assert_eq!(
        refused(&w.apps, &kid, "water", json!({})).await,
        AppRefusalKind::Forbidden
    );
    assert_eq!(w.last().await.outcome.slug(), "refused");
    // Not even what they tried is said of a personal one.
    refused(&w.apps, &kid, "tick", json!({ "quest": "run" })).await;
    let last = w.last().await;
    assert_eq!(last.action, "app.personal-finance.personal");
    assert_eq!(last.target, GOALS);
    run(&w.apps, &Asker::person(viewer()), "water", json!({}))
        .await
        .unwrap();
}

#[tokio::test]
async fn a_program_runs_no_action_of_the_household_by_its_role_alone() {
    let w = granted("member", &ALL).await;
    for role in [Role::Member, Role::Viewer] {
        assert_eq!(
            refused(&w.apps, &agent(role), "water", json!({})).await,
            AppRefusalKind::Forbidden,
            "{role:?}"
        );
        assert_eq!(w.last().await.outcome.slug(), "refused");
    }
    // The same person's own device does, once they let it open their apps;
    // the window of their personal actions is theirs, not the device's.
    let phone = |reads: &[Own]| device("kid/phone", Role::Member, reads);
    let tick = || json!({ "quest": "run" });
    for reads in [&[][..], &[Own::Study]] {
        assert_eq!(
            refused(&w.apps, &phone(reads), "water", json!({})).await,
            AppRefusalKind::Forbidden
        );
    }
    let phone = phone(&[Own::Apps]);
    let done = run(&w.apps, &phone, "water", json!({})).await.unwrap();
    assert_eq!(done.event.actor, "kid/phone");
    for turn in 0..60 {
        let asker = [&phone, &Asker::person(member())][turn % 2].clone();
        run(&w.apps, &asker, "tick", tick()).await.unwrap();
    }
    assert_eq!(
        refused(&w.apps, &phone, "tick", tick()).await,
        AppRefusalKind::TooMany
    );
    // An operator's program runs what an operator runs, as before.
    run(&w.apps, &agent(Role::Operator), "water", json!({}))
        .await
        .unwrap();
    // And an asker who is somebody else than the actor is nobody.
    let borrowed = w
        .apps
        .run_action(
            &Asker::person(viewer()),
            &member(),
            GOALS,
            "water",
            Map::new(),
            "en",
        )
        .await;
    assert_eq!(
        refusal(borrowed.unwrap_err()).kind,
        AppRefusalKind::Forbidden
    );
}

#[tokio::test]
async fn a_rule_of_access_decides_alone_over_an_action_for_members() {
    let w = granted("member", &["archive", "water", "dry"]).await;
    let kid = Asker::person(member());
    let rules = |level: &str| format!("[apps.personal-finance.people]\nkid = \"{level}\"\n");
    let read = ruled(&w, &rules("read"), &member());
    assert_eq!(
        refused(&read, &kid, "water", json!({})).await,
        AppRefusalKind::Forbidden
    );
    let operate = ruled(&w, &rules("operate"), &member());
    run(&operate, &kid, "water", json!({})).await.unwrap();
    run(&operate, &kid, "archive", json!({ "month": "current" }))
        .await
        .unwrap();
    // What was not granted to the app runs for nobody.
    assert_eq!(
        refused(&operate, &kid, "tick", json!({ "quest": "run" })).await,
        AppRefusalKind::NotGranted
    );
}

/// The check a button is drawn with is the one it runs with.
#[tokio::test]
async fn may_run_answers_as_the_run_does() {
    let w = granted("member", &["archive", "tick", "untick", "water"]).await;
    let record = w.apps.record(GOALS).await.unwrap();
    for asker in [
        Asker::person(member()),
        Asker::person(viewer()),
        Asker::person(operator()),
        agent(Role::Viewer),
        agent(Role::Operator),
    ] {
        for action in ALL {
            let declared = record.app.manifest.action(action).unwrap();
            let drawn = w.apps.may_run(&asker, &record, declared);
            let value = match action {
                "archive" => json!({ "month": "current" }),
                "tick" => json!({ "quest": "run" }),
                _ => json!({}),
            };
            let ran = run(&w.apps, &asker, action, value).await;
            assert_eq!(drawn.is_ok(), ran.is_ok(), "{action} {asker:?}");
        }
    }
    let water = record.app.manifest.action("water").unwrap();
    assert!(w.apps.may_run(&Asker::nobody(), &record, water).is_err());
    w.apps.set_enabled(&operator(), GOALS, false).await.unwrap();
    let record = w.apps.record(GOALS).await.unwrap();
    let off = w.apps.may_run(&Asker::person(operator()), &record, water);
    assert_eq!(off.unwrap_err().kind, AppRefusalKind::Disabled);
}

#[test]
fn only_a_persons_own_action_that_can_be_undone_runs_at_one_tap() {
    let manifest = Manifest::from_toml(&manifest("member")).unwrap();
    let all = Grants::all(&manifest);
    let of = |id: &str| manifest.action(id).unwrap();
    assert_eq!(asks(of("tick"), &all), None);
    assert_eq!(asks(of("untick"), &all), None);
    // What takes it back was not granted: it cannot be undone.
    let alone = Grants {
        actions: vec![LocalId::new("tick").unwrap()],
        ..Grants::default()
    };
    assert_eq!(asks(of("tick"), &alone).unwrap().english(), "Run \"Done\"?");
    // Not about their own data: the question is the core's, from the label.
    let i18n = I18n::load().unwrap();
    let tx = |lang| Texts {
        i18n: &i18n,
        lang,
        site: "",
        adapters: &[],
        caller: None,
        asker: &paapeos_core::people::NOBODY,
    };
    let water = asks(of("water"), &all).unwrap();
    assert_eq!(water.english(), "Run \"Water the plants\"?");
    assert_eq!(water.text(&tx(Lang::En)), water.english());
    assert_eq!(
        water.text(&tx(Lang::Es)),
        "¿Ejecutar \"Regar las plantas\"?"
    );
    // Its own, when it has one.
    assert_eq!(
        asks(of("dry"), &all).unwrap().english(),
        "Say they were not watered?"
    );
    assert_eq!(
        asks(of("mark_paid"), &all).unwrap().text(&tx(Lang::Pt)),
        "Marcar {bill} como paga?"
    );
    // A dangerous one is asked, whatever else it says.
    let mut dangerous = of("tick").clone();
    dangerous.danger = true;
    assert!(asks(&dangerous, &all).is_some());
}

#[tokio::test]
async fn a_personal_action_leaves_no_trace_of_what_it_was() {
    let mut w = granted("member", &ALL).await;
    w.apps.audit = crate::audit::stamped(w.store.clone());
    let kid = Asker::person(member());
    let before = w.events().await.len();
    let context = || AuditContext::new(AuditVia::Mcp, Some("ran by the river"));
    let secret = json!({ "quest": "river" });
    let done = within(context(), run(&w.apps, &kid, "tick", secret.clone()))
        .await
        .unwrap();
    assert_eq!(done.event.action, "app.personal-finance.personal");
    assert_eq!(done.event.target, GOALS);
    // The app says it failed, in its own words; then it cannot be asked, and
    // the error names the address; then its answer is no answer.
    w.app.json(
        "/paapeos/v1/actions",
        json!({ "outcome": "failed", "message": "the river is too cold" }),
    );
    let failed = within(context(), run(&w.apps, &kid, "tick", secret.clone()))
        .await
        .unwrap();
    assert_eq!(failed.message.as_deref(), Some("the river is too cold"));
    assert_eq!(
        failed.event.outcome,
        AuditOutcome::Failed("the app says it failed".into())
    );
    w.app.answer(
        "/paapeos/v1/actions",
        Err(ProviderError::Unreachable("/actions/tick: river".into())),
    );
    let unreachable = run(&w.apps, &kid, "tick", secret.clone()).await.unwrap();
    assert_eq!(unreachable.message.as_deref(), Some("/actions/tick: river"));
    w.app.answer("/paapeos/v1/actions", Ok(b"river".to_vec()));
    run(&w.apps, &kid, "tick", secret).await.unwrap();
    // Refusals of it say as little.
    assert_eq!(
        refused(&w.apps, &kid, "tick", json!({ "river": 1 })).await,
        AppRefusalKind::Invalid
    );
    assert_eq!(
        refused(
            &w.apps,
            &agent(Role::Viewer),
            "tick",
            json!({ "quest": "river" })
        )
        .await,
        AppRefusalKind::Forbidden
    );

    assert_eq!(w.events().await.len(), before, "no event");
    let mut entries = w.store.recent(1000).await.unwrap();
    entries.retain(|event| event.actor != "owner");
    assert_eq!(entries.len(), 4 * 2 + 2);
    for entry in &entries {
        assert_eq!(entry.action, "app.personal-finance.personal");
        assert_eq!(entry.target, GOALS);
        assert_eq!(entry.reason, None);
        assert!(is_personal(entry));
        let text = format!("{entry:?}").to_lowercase();
        for word in ["tick", "river"] {
            assert!(!text.contains(word), "{word} in {text}");
        }
    }
    // Another action of the household is audited and told as ever.
    w.app
        .json("/paapeos/v1/actions", json!({ "outcome": "succeeded" }));
    within(context(), run(&w.apps, &kid, "water", json!({})))
        .await
        .unwrap();
    let last = w.last().await;
    assert_eq!(last.reason.as_deref(), Some("ran by the river"));
    assert!(!is_personal(&last));
    assert_eq!(w.events().await.len(), before + 1);
}

#[tokio::test]
async fn that_a_personal_action_ran_is_read_by_an_operator_and_its_actor() {
    let w = granted("member", &ALL).await;
    let ana = Asker::person(Principal {
        name: "ana".into(),
        role: Role::Viewer,
    });
    run(&w.apps, &ana, "water", json!({})).await.unwrap();
    for _ in 0..3 {
        run(&w.apps, &ana, "tick", json!({ "quest": "run" }))
            .await
            .unwrap();
    }
    let service = crate::Service::new(
        crate::Providers::default(),
        Vec::new(),
        Duration::from_secs(1),
    )
    .with_audit(w.store.clone())
    .with_apps(Arc::new(w.apps.clone()));
    let read = |asker: Asker, filter: AuditFilter, limit: usize| {
        let service = &service;
        async move {
            match service.audit_for(&asker, &filter, limit).await {
                Section::Ready(events) => events,
                other => panic!("{other:?}"),
            }
        }
    };
    let personal = |events: &[AuditEvent]| events.iter().filter(|e| is_personal(e)).count();
    let all = AuditFilter::default;
    assert_eq!(personal(&read(ana, all(), 100).await), 6);
    assert_eq!(
        personal(&read(Asker::person(operator()), all(), 100).await),
        6
    );
    for other in [
        Asker::person(viewer()),
        agent(Role::Viewer),
        agent(Role::Operator),
        Asker::nobody(),
    ] {
        // The entries under them are still found within the limit.
        let events = read(other.clone(), all(), 2).await;
        assert_eq!((events.len(), personal(&events)), (2, 0), "{other:?}");
        let asked = AuditFilter {
            action: Some("app.personal-finance.personal".into()),
            ..all()
        };
        assert!(read(other, asked, 100).await.is_empty());
    }
}

#[tokio::test]
async fn personal_actions_have_a_window_of_their_own() {
    let mut w = granted("member", &ALL).await;
    w.apps.settings.action_limit = ActionLimit::default();
    let kid = Asker::person(member());
    let quest = || json!({ "quest": "run" });
    // A program that acts for nobody takes nothing from the person's.
    for _ in 0..70 {
        assert!(run(&w.apps, &agent(Role::Viewer), "tick", quest())
            .await
            .is_err());
    }
    for turn in 1..=60 {
        assert!(run(&w.apps, &kid, "tick", quest()).await.is_ok(), "{turn}");
    }
    let count = || async { w.store.recent(1000).await.unwrap().len() };
    let before = count().await;
    for _ in 0..3 {
        assert_eq!(
            refused(&w.apps, &kid, "tick", quest()).await,
            AppRefusalKind::TooMany
        );
    }
    assert_eq!(
        count().await,
        before + 1,
        "one refusal a window is recorded"
    );
    assert_eq!(w.last().await.action, "app.personal-finance.personal");
    // Everything else keeps its ten.
    for _ in 0..10 {
        run(&w.apps, &kid, "water", json!({})).await.unwrap();
    }
    assert_eq!(
        refused(&w.apps, &kid, "water", json!({})).await,
        AppRefusalKind::TooMany
    );
}

/// An app installed before there were actions for members: what the store
/// kept of it reads the same, and only operators run its actions.
#[tokio::test]
async fn a_manifest_of_before_behaves_as_it_did() {
    let w = household().await;
    w.install_http(Grants::all(&Manifest::from_toml(HTTP).unwrap()))
        .await;
    let record = w.apps.record(GOALS).await.unwrap();
    let mut kept = serde_json::to_value(&record.app.manifest).unwrap();
    for action in kept["actions"].as_array().unwrap() {
        assert_eq!(action["audience"], "operator");
        assert!(action.get("personal").is_none() && action.get("undo").is_none());
    }
    // Older still: no audience was written.
    for action in kept["actions"].as_array_mut().unwrap() {
        action.as_object_mut().unwrap().remove("audience");
    }
    let read: Manifest = serde_json::from_value(kept).unwrap();
    assert_eq!(read, record.app.manifest);

    w.app
        .json("/paapeos/v1/actions", json!({ "outcome": "succeeded" }));
    let month = || json!({ "month": "current" });
    for who in [member(), viewer()] {
        let kind = refused(&w.apps, &Asker::person(who), "archive", month()).await;
        assert_eq!(kind, AppRefusalKind::Forbidden);
        assert_eq!(w.last().await.action, "app.personal-finance.archive");
    }
    let done = run(&w.apps, &Asker::person(operator()), "archive", month())
        .await
        .unwrap();
    assert_eq!(done.event.action, "app.personal-finance.month.archive");
    for spec in w.apps.action_specs(None).await {
        assert_eq!(spec.role, Role::Operator);
        assert!(spec.confirm.is_some());
    }
}

#[tokio::test]
async fn the_catalog_lists_an_action_for_members_to_who_may_run_it() {
    let w = granted("member", &ALL).await;
    let listed = |asker: Option<Asker>| {
        let apps = &w.apps;
        async move { apps.action_specs(asker.as_ref()).await }
    };
    let ids = |specs: &[ActionSpec]| specs.iter().map(|s| s.id.clone()).collect::<Vec<_>>();
    let everything = listed(None).await;
    assert_eq!(everything.len(), 5);
    let of = |id: &str| {
        let id = format!("app.{GOALS}.{id}");
        everything.iter().find(|spec| spec.id == id).unwrap()
    };
    assert_eq!(
        (of("tick").role, of("tick").confirm.clone()),
        (Role::Member, None)
    );
    assert!(!of("tick").description.contains("quest.tick"));
    assert_eq!(
        of("water").confirm.as_deref(),
        Some("Run \"Water the plants\"?")
    );
    assert_eq!(of("archive").role, Role::Operator);

    assert_eq!(listed(Some(Asker::person(member()))).await, everything);
    assert_eq!(listed(Some(Asker::person(operator()))).await, everything);
    let archive = [format!("app.{GOALS}.archive")];
    for other in [agent(Role::Viewer), Asker::nobody()] {
        assert_eq!(ids(&listed(Some(other)).await), archive);
    }
    let outside = granted("viewer", &ALL).await;
    let kid = Asker::person(member());
    assert_eq!(ids(&outside.apps.action_specs(Some(&kid)).await), archive);
}

#[tokio::test]
async fn an_update_says_which_actions_it_left_ungranted() {
    let w = granted("member", &ALL).await;
    let next = manifest("member")
        .replace("version = \"1.2.0\"", "version = \"1.3.0\"")
        .replace(
            "confirm = \"Archive {month}?\"",
            "confirm = \"See {month}?\"",
        )
        .replace("label = \"Water the plants\"", "label = \"Look\"");
    w.app.manifest(&next);
    let updated = w
        .apps
        .update(&operator(), GOALS, UpdateRequest::default())
        .await
        .unwrap();
    assert!(!updated.grants.may_run("archive") && !updated.grants.may_run("water"));
    assert!(updated.grants.may_run("tick") && updated.grants.may_run("dry"));
    assert_eq!(
        updated
            .ungranted
            .iter()
            .map(LocalId::as_str)
            .collect::<Vec<_>>(),
        ["mark_paid", "archive", "water"]
    );
    assert_eq!(
        w.last().await.target,
        "personal-finance 1.2.0 -> 1.3.0, to be granted again: archive, water"
    );
    assert_eq!(
        refused(&w.apps, &Asker::person(member()), "water", json!({})).await,
        AppRefusalKind::NotGranted
    );

    // The app's screen lists them for an operator, with one button that grants
    // them all after one question.
    w.app
        .json("/paapeos/v1/screens/bills", json!({ "blocks": [] }));
    let screen = w
        .apps
        .screen(GOALS, "bills", None, &w.tx_for(&Asker::person(operator())))
        .await
        .unwrap();
    let grant_form = screen.blocks.last().expect("the grant form");
    let Block::Form {
        note,
        command,
        fields,
        ..
    } = grant_form
    else {
        panic!("the grant form: {:?}", screen.blocks)
    };
    assert!(fields.is_empty());
    let note = note.as_deref().unwrap();
    assert!(note.contains("archive") && note.contains("water"), "{note}");
    let paapeos_core::presentation::ui::Command::Call {
        action,
        arguments,
        confirm,
        ..
    } = command
    else {
        panic!("a call: {command:?}")
    };
    assert_eq!(action.as_str(), "app_update");
    let confirm = confirm.as_deref().expect("asked once");
    assert!(
        confirm.contains("archive") && confirm.contains("water"),
        "{confirm}"
    );
    let grants: Grants = serde_json::from_value(arguments["grants"].clone()).unwrap();
    assert!(ALL.iter().all(|action| grants.may_run(action)));
    assert!(grants.may_run("mark_paid"));
    assert_eq!(arguments["id"], json!(GOALS));
    // A member is not offered the button.
    let seen = w
        .apps
        .screen(GOALS, "bills", None, &w.tx_for(&Asker::person(member())))
        .await
        .unwrap();
    assert!(!seen.blocks.iter().any(|block| matches!(
        block,
        Block::Form {
            command: paapeos_core::presentation::ui::Command::Call { action, .. },
            ..
        } if action.as_str() == "app_update"
    )));
}
