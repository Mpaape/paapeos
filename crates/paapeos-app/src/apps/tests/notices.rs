//! What an app tells one person: only after their yes, only to them, and
//! without a trace of its words anywhere else (ADR 87).

use super::members::{manifest, GOALS};
use super::*;
use crate::comms::Comms;
use crate::events::Notifier;
use crate::media_told::tests::{layer, roster, who, PEOPLE};
use crate::screens::Texts;
use crate::Service;
use paapeos_core::api::actions::CallRequest;
use paapeos_core::events::Topic;
use paapeos_core::ports::{Providers, StateStore};
use paapeos_core::presentation::ui::{Block, Command, FieldKind, Target};
use paapeos_core::roster::Roster;
use std::sync::RwLock;

/// What only the person may read.
const SECRET: &str = "Rent of the blue flat: 1 200";

struct Lab {
    w: World,
    comms: Arc<Comms>,
    /// What left the server, as `subject|text`.
    sent: Arc<Mutex<Vec<String>>>,
    roster: Arc<RwLock<Roster>>,
    notifier: Arc<Notifier>,
    service: Service,
    page: usize,
}

/// The app for members, granted `notify` or not, and the people of
/// [`PEOPLE`].
async fn lab(notify: bool) -> Lab {
    let mut w = household().await;
    let bus = Bus::new(w.store.clone(), w.clock.clone(), 1000, 8)
        .await
        .unwrap();
    let people = Arc::new(RwLock::new(roster(PEOPLE)));
    let notifier = Arc::new(
        Notifier::new(Arc::new(bus), w.store.clone(), Some(w.store.clone()))
            .with_roster(people.clone()),
    );
    let (comms, sent) = layer(&w.store, &["hook", "inbox"]);
    w.apps = w.apps.with_personal_notices(
        PersonalNotices::new(notifier.clone(), w.store.clone(), Lang::En)
            .unwrap()
            .with_comms(Some(comms.clone())),
    );
    w.app.manifest(&manifest("member"));
    w.apps
        .install(
            &operator(),
            InstallRequest {
                endpoint: Some(format!("{ENDPOINT}/")),
                grants: Grants {
                    notify,
                    ..Grants::default()
                },
                ..InstallRequest::default()
            },
        )
        .await
        .unwrap();
    let service = Service::new(Providers::default(), Vec::new(), Duration::from_secs(1))
        .with_apps(Arc::new(w.apps.clone()))
        .with_state(w.store.clone())
        .with_audit(w.store.clone())
        .with_notifier(notifier.clone());
    Lab {
        w,
        comms,
        sent,
        roster: people,
        notifier,
        service,
        page: 0,
    }
}

fn goals() -> AppId {
    AppId::new(GOALS).unwrap()
}

impl Lab {
    async fn key(&self, centre: &str) -> String {
        self.w.apps.person_for(&goals(), centre).await.unwrap()
    }

    /// `name` answers of the app, by its command.
    async fn says(&self, name: &str, role: Role, answer: Value) -> Result<(), String> {
        self.sends(name, role, "notifications_choose_app", answer)
            .await
    }

    async fn sends(
        &self,
        name: &str,
        role: Role,
        action: &str,
        answer: Value,
    ) -> Result<(), String> {
        let request = CallRequest {
            arguments: params(answer),
            ..CallRequest::default()
        };
        let asker = Asker::person(who(name, role));
        self.service
            .call(&asker, action, request, None, "en")
            .await
            .map(|_| ())
            .map_err(|refused| format!("{:?}: {}", refused.body.kind, refused.body.message))
    }

    /// As the form of the notifications screen sends it.
    async fn says_yes(&self, name: &str) {
        let answer = json!({"mine:personal-finance": "yes"});
        self.sends(name, Role::Member, "notifications_choose", answer)
            .await
            .unwrap();
    }

    /// The app has these events a minute later, and the server reads them.
    async fn events(&mut self, events: &[Value]) -> AppsTick {
        self.page += 1;
        self.w.app.json(
            "/paapeos/v1/events",
            json!({ "events": events, "next": format!("c-{}", self.page) }),
        );
        self.w.clock.advance(61);
        let tick = self.w.apps.tick().await.unwrap();
        self.comms.tick().await.unwrap();
        tick
    }

    /// The centre of `centre`, the newest first: subject, text, place, read.
    async fn told(&self, centre: &str) -> Vec<(String, String, Option<Target>, bool)> {
        self.notifier.catch_up().await.unwrap();
        let (listed, _) = self.notifier.list(centre, false, 100).await.unwrap();
        listed
            .into_iter()
            .filter_map(|one| match one.event.kind {
                EventKind::Message {
                    subject,
                    text,
                    place,
                    ..
                } => Some((subject, text, place, one.read)),
                _ => None,
            })
            .collect()
    }

    /// Everything an operator may read: the log, the outbox and the audit.
    async fn operator_reads(&self) -> String {
        let events = self.w.store.read(0, 1000).await.unwrap();
        let outbox = self
            .comms
            .outbox(Some(&who("ops", Role::Operator)), None, None, 100)
            .await
            .unwrap();
        let audit = self.w.store.recent(1000).await.unwrap();
        format!(
            "{} {} {audit:?}",
            serde_json::to_string(&events).unwrap(),
            serde_json::to_string(&outbox).unwrap(),
        )
    }
}

fn due(person: &str, key: &str) -> Value {
    json!({"id": "bill_due", "key": key, "text": SECRET, "person": person,
        "screen": "bills", "item": "blue-flat"})
}

const SUBJECT: &str = "Personal finance: A bill is due in three days";

#[tokio::test]
async fn an_app_reaches_a_person_after_their_yes_and_nobody_else() {
    let mut lab = lab(true).await;
    let kid = lab.key("kid").await;
    // Following the app's news is not a yes to notices of one's own.
    let news = json!({"app": GOALS, "news": "yes"});
    lab.says("kid", Role::Member, news).await.unwrap();
    let tick = lab.events(&[due(&kid, "flat")]).await;
    assert_eq!((tick.events, tick.told, tick.dropped), (0, 0, 1));
    assert!(lab.told("kid").await.is_empty());

    lab.says_yes("kid").await;
    let tick = lab.events(&[due(&kid, "flat")]).await;
    assert_eq!((tick.events, tick.told, tick.dropped), (0, 1, 0));
    let place = Target::AppScreen {
        app: GOALS.into(),
        screen: "bills".into(),
        item: Some("blue-flat".into()),
    };
    assert_eq!(
        lab.told("kid").await,
        [(SUBJECT.into(), SECRET.into(), Some(place), false)],
        "once, whatever the routes list"
    );
    for other in ["sis", "ana", "bo", "ops"] {
        assert!(lab.told(other).await.is_empty(), "{other}");
    }
    assert_eq!(
        *lock(&lab.sent),
        [format!("{SUBJECT}|Open paapeOS to read it.")],
        "what leaves the server is the declared title"
    );
    let reads = lab.operator_reads().await;
    assert!(reads.contains("app:personal-finance"), "that one was sent");
    for hidden in [SECRET, "blue-flat", "\"flat\"", &kid] {
        assert!(!reads.contains(hidden), "{hidden}: {reads}");
    }
    // Nor is it in what the server counts by.
    let kept = lab.w.store.get("apps/told/personal-finance").await.unwrap();
    let kept = String::from_utf8(kept.unwrap()).unwrap();
    assert!(!kept.contains("flat"), "{kept}");

    // What ends it clears it, and tells nothing more.
    let over =
        json!({"id": "bill_due", "key": "flat", "text": "Paid.", "person": kid, "resolved": true});
    lab.events(&[over]).await;
    let told = lab.told("kid").await;
    assert_eq!((told.len(), told[0].3), (1, true));
    assert_eq!(lock(&lab.sent).len(), 1);
}

#[tokio::test]
async fn a_key_that_is_nobody_who_chose_reaches_nobody() {
    let mut lab = lab(true).await;
    lab.says_yes("kid").await;
    let (kid, sis) = (lab.key("kid").await, lab.key("sis").await);
    let guessed = "0123456789abcdef0123456789abcdef";
    let mut null = due("", "x");
    null["person"] = Value::Null;
    let mut number = due("", "x");
    number["person"] = json!(7);
    let tick = lab
        .events(&[
            due(&sis, "a"),
            due(guessed, "b"),
            due("kid", "c"),
            due("", "d"),
            null,
            number,
        ])
        .await;
    assert_eq!((tick.events, tick.told, tick.dropped), (0, 0, 5));
    // One the manifest does not let notify anybody.
    let quiet = json!({"id": "budget_exceeded", "key": "k", "text": SECRET, "person": kid});
    assert_eq!(lab.events(&[quiet]).await.told, 0);
    for name in ["kid", "sis", "ana", "ops"] {
        assert!(lab.told(name).await.is_empty(), "{name}");
    }
    assert!(!lab.operator_reads().await.contains(SECRET));

    // One a rule keeps from the app, and one removed.
    let rules = "[apps.personal-finance.people]\nsis = \"read\"\n";
    lab.notifier.set_access(toml::from_str(rules).unwrap());
    assert_eq!(lab.events(&[due(&kid, "e")]).await.told, 0);
    lab.notifier.set_access(Default::default());
    assert_eq!(lab.events(&[due(&kid, "f")]).await.told, 1);
    // Somebody else has the name since.
    let kid_again = PEOPLE.replace("[people.kid]\n", "[people.kid]\ngeneration = 4\n");
    *lab.roster.write().unwrap() = roster(&kid_again);
    assert_eq!(lab.events(&[due(&kid, "g")]).await.told, 0);
    assert_eq!(lab.told("kid").await.len(), 1);
    assert!(lab.told("kid#4").await.is_empty());
}

#[tokio::test]
async fn the_twenty_first_of_a_day_is_dropped_and_operators_are_told_once() {
    let mut lab = lab(true).await;
    lab.says_yes("kid").await;
    let kid = lab.key("kid").await;
    let many: Vec<Value> = (0..23).map(|n| due(&kid, &format!("b{n}"))).collect();
    let tick = lab.events(&many).await;
    assert_eq!((tick.told, tick.dropped), (20, 3));
    assert_eq!(lab.events(&many[..2]).await.told, 0);
    assert_eq!(lab.told("kid").await.len(), 20);
    let told = lab.told("ops").await;
    assert_eq!(
        told.iter().map(|one| one.0.as_str()).collect::<Vec<_>>(),
        ["Personal finance sent more than 20 personal notices to one user today. The others were dropped."]
    );
    assert_eq!(told[0].1, "", "it holds nothing of the app");
    // Another day begins again.
    lab.w.clock.advance(86_400);
    assert_eq!(lab.events(&many[..1]).await.told, 1);
    assert_eq!(lab.told("ops").await.len(), 1);
}

#[tokio::test]
async fn a_request_waits_for_its_person_and_a_program_reads_none() {
    // Even without the grant or the person's yes: the panel is not the
    // notification centre.
    let mut lab = lab(false).await;
    let kid = lab.key("kid").await;
    lab.events(&[due(&kid, "flat")]).await;

    {
        let asker = Asker::person(who("kid", Role::Member));
        let tx = Texts {
            i18n: &lab.w.i18n,
            lang: Lang::En,
            site: "",
            adapters: &[],
            caller: asker.principal(),
            asker: &asker,
        };
        let list = lab.w.apps.requests(&tx).await.unwrap();
        assert_eq!(list.requests.len(), 1);
        let one = &list.requests[0];
        assert_eq!(one.app.as_str(), GOALS);
        assert_eq!(one.name, "Personal finance");
        assert_eq!(one.text, SECRET);
        assert_eq!(one.since, paapeos_core::model::time::rfc3339(1_000_061));
        let target = Target::AppScreen {
            app: GOALS.into(),
            screen: "bills".into(),
            item: Some("blue-flat".into()),
        };
        assert_eq!(one.target.as_ref(), Some(&target));
        assert_eq!(
            one.url.as_deref(),
            Some("/apps/personal-finance/screens/bills?item=blue-flat")
        );
        let blocks = lab.w.apps.request_blocks(&tx).await;
        assert!(matches!(
            &blocks[..],
            [Block::Cards { title, cards, .. }]
                if title.as_str() == "App requests"
                    && cards.len() == 1
                    && cards[0].title.as_str() == SECRET
        ));

        // Another person does not see it, nor does a program's credential.
        let sis = Asker::person(who("sis", Role::Member));
        let theirs = Texts {
            i18n: &lab.w.i18n,
            lang: Lang::En,
            site: "",
            adapters: &[],
            caller: sis.principal(),
            asker: &sis,
        };
        assert!(lab
            .w
            .apps
            .requests(&theirs)
            .await
            .unwrap()
            .requests
            .is_empty());
        let bot = Asker::program(who("helper", Role::Viewer), ActorKind::Agent, None);
        let program = Texts {
            i18n: &lab.w.i18n,
            lang: Lang::En,
            site: "",
            adapters: &[],
            caller: bot.principal(),
            asker: &bot,
        };
        assert!(lab
            .w
            .apps
            .requests(&program)
            .await
            .unwrap()
            .requests
            .is_empty());
    }

    // Resolved, it leaves the panel.
    let over =
        json!({"id": "bill_due", "key": "flat", "text": "Paid.", "person": kid, "resolved": true});
    lab.events(&[over]).await;
    let asker = Asker::person(who("kid", Role::Member));
    let tx = Texts {
        i18n: &lab.w.i18n,
        lang: Lang::En,
        site: "",
        adapters: &[],
        caller: asker.principal(),
        asker: &asker,
    };
    assert!(lab.w.apps.requests(&tx).await.unwrap().requests.is_empty());
}

/// One past the limit that is about a notice already told is dropped, and that
/// notice still ends when the app says it is over.
#[tokio::test]
async fn a_notice_past_the_limit_leaves_the_one_before_it_to_be_ended() {
    let mut lab = lab(true).await;
    lab.says_yes("kid").await;
    let kid = lab.key("kid").await;
    let many: Vec<Value> = (0..20).map(|n| due(&kid, &format!("b{n}"))).collect();
    assert_eq!(lab.events(&many).await.told, 20);
    assert_eq!(lab.events(&many[..1]).await.dropped, 1);
    let mut over = due(&kid, "b0");
    over["resolved"] = json!(true);
    assert_eq!(lab.events(&[over]).await.told, 1);
    let read = lab.told("kid").await.iter().filter(|one| one.3).count();
    assert_eq!(read, 1);
}

#[tokio::test]
async fn an_event_for_everybody_is_published_as_before() {
    let mut lab = lab(true).await;
    let news = json!({"app": GOALS, "news": "yes"});
    lab.says("kid", Role::Member, news).await.unwrap();
    let tick = lab
        .events(&[json!({"id": "bill_due", "key": "power", "text": "Power is due."})])
        .await;
    assert_eq!((tick.events, tick.told, tick.dropped), (1, 0, 0));
    lab.notifier.catch_up().await.unwrap();
    let (listed, _) = lab.notifier.list("kid", false, 10).await.unwrap();
    assert!(
        matches!(&listed[0].event.kind, EventKind::AppEvent { text, .. } if text == "Power is due.")
    );
    assert!(lab.operator_reads().await.contains("Power is due."));
}

/// The form of the app on the notifications screen: its fields and what each
/// says now.
async fn form_of(lab: &Lab, asker: &Asker) -> Vec<(String, String)> {
    let tx = Texts {
        asker,
        caller: asker.principal(),
        ..lab.w.tx()
    };
    let subject = Subject::person(asker.principal().unwrap());
    let screen = lab
        .service
        .notifications_screen(&tx, &subject, &[])
        .await
        .unwrap();
    let mut forms = screen.blocks.iter().filter_map(|block| match block {
        Block::Form {
            command: Command::Call { action, .. },
            fields,
            ..
        } if action == "notifications_choose" => Some(fields),
        _ => None,
    });
    let ends = |name: &str| name.ends_with(":personal-finance");
    let all = forms.next().into_iter().flatten();
    let fields = all.filter(|field| ends(&field.name)).map(|field| {
        assert!(matches!(field.kind, FieldKind::Choice { .. }));
        assert_eq!(field.group.as_deref(), Some("Personal finance"));
        let name = field.name.split(':').next().unwrap_or_default();
        (name.to_owned(), field.value.clone())
    });
    fields.collect()
}

#[tokio::test]
async fn an_update_that_leaves_actions_without_permission_tells_the_operators_once() {
    let lab = lab(false).await;
    let next = manifest("member")
        .replace("version = \"1.2.0\"", "version = \"1.3.0\"")
        .replace("label = \"Water the plants\"", "label = \"Look\"");
    lab.w.app.manifest(&next);
    let updated = lab
        .w
        .apps
        .update(&operator(), GOALS, UpdateRequest::default())
        .await
        .unwrap();
    assert!(updated.ungranted.iter().any(|id| id.as_str() == "archive"));
    assert!(updated.ungranted.iter().any(|id| id.as_str() == "water"));
    let told = lab.told("ops").await;
    assert_eq!(told.len(), 1, "{told:?}");
    assert!(told[0].0.contains("Personal finance"), "{:?}", told[0]);
    for action in ["archive", "water", "mark_paid"] {
        assert!(told[0].0.contains(action), "{action}: {:?}", told[0]);
    }
    assert!(lab.told("kid").await.is_empty());
}

#[tokio::test]
async fn the_choice_is_the_persons_and_is_offered_only_when_it_means_something() {
    let named = |rows: &[(&str, &str)]| -> Vec<(String, String)> {
        rows.iter()
            .map(|(name, on)| ((*name).to_owned(), (*on).to_owned()))
            .collect()
    };
    let lab_of = lab(true).await;
    let kid = Asker::person(who("kid", Role::Member));
    assert_eq!(
        form_of(&lab_of, &kid).await,
        named(&[("app", "no"), ("mine", "no")])
    );
    lab_of.says_yes("kid").await;
    assert_eq!(
        form_of(&lab_of, &kid).await,
        named(&[("app", "no"), ("mine", "yes")])
    );
    assert_eq!(
        lab_of.notifier.subscriptions("kid").await.unwrap(),
        [Topic::Mine(goals())]
    );
    // A device approved with a code has a centre of its own: the app's words
    // to a person are not offered on it.
    let phone = device("kid/phone", Role::Member, &[Own::Apps]);
    assert_eq!(form_of(&lab_of, &phone).await, named(&[("app", "no")]));
    // An app that is removed takes the yes with it.
    lab_of.w.apps.remove(&operator(), GOALS).await.unwrap();
    assert!(lab_of
        .notifier
        .subscriptions("kid")
        .await
        .unwrap()
        .is_empty());

    // Without the grant there is nothing to say yes to.
    let quiet = lab(false).await;
    assert_eq!(form_of(&quiet, &kid).await, named(&[("app", "no")]));
    let yes = json!({"app": GOALS, "mine": "yes"});
    let refused = quiet
        .says("kid", Role::Member, yes.clone())
        .await
        .unwrap_err();
    assert!(refused.contains("Forbidden"), "{refused}");
    let unknown = json!({"app": "nothing-here", "mine": "yes"});
    let other = quiet.says("kid", Role::Member, unknown).await.unwrap_err();
    assert_eq!(other.replace("nothing-here", GOALS), refused);
}
