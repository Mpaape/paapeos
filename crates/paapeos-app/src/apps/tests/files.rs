//! Bytes that pass through (ADR 87): who may send a file, what it may be, how
//! much of it is held, and that nothing of it stays; and a picture an app
//! shows.

use super::forms::installed_with;
use super::members::GOALS;
use super::*;
use crate::apps::{FileFor, FILES_AT_A_TIME, PICTURE_MAX, PIECE_MAX};
use std::collections::VecDeque;
use std::io::Write;

const SCAN: &str = r#"
[[actions]]
id = "scan"
label = "Save a scan"
role = "member"
confirm = "Save it?"
audit = { verb = "scan.save", target = "a scan" }

[[actions.params]]
name = "note"
type = "string"
required = false

[[actions.params]]
name = "sheet"
type = "photo"
max_megabytes = 16

[[actions]]
id = "load"
label = "Load a list"
role = "member"
confirm = "Load it?"
audit = { verb = "list.load" }

[[actions.params]]
name = "list"
type = "file"
kinds = ["text"]
max_megabytes = 1

[[actions]]
id = "report"
label = "Keep a report"
role = "member"
personal = true
confirm = "Keep it?"
audit = { verb = "report.keep" }

[[actions.params]]
name = "paper"
type = "file"
kinds = ["pdf", "image"]
max_megabytes = 1
"#;

const FILES: &str = "/paapeos/v1/files/";
const PICTURES: &str = "/paapeos/v1/pictures/";
const PNG: &[u8] = b"\x89PNG\r\n\x1a\n and the rest";
const MB: usize = 1024 * 1024;

/// A file as a device sends it, and how many pieces were asked of it.
struct Sent {
    pieces: VecDeque<ProviderResult<Vec<u8>>>,
    asked: usize,
}

impl Sent {
    fn of(pieces: Vec<Vec<u8>>) -> Sent {
        Sent {
            pieces: pieces.into_iter().map(Ok).collect(),
            asked: 0,
        }
    }

    fn whole(bytes: &[u8]) -> Sent {
        Sent::of(vec![bytes.to_vec()])
    }
}

#[async_trait]
impl Pieces for Sent {
    async fn next(&mut self) -> ProviderResult<Option<Vec<u8>>> {
        self.asked += 1;
        self.pieces.pop_front().transpose()
    }
}

/// The app that takes files, granted every action, which names what it holds
/// `kept-1`.
async fn app() -> World {
    let w = installed_with(SCAN, &["scan", "load", "report"]).await;
    w.app.json(FILES, json!({ "file": "kept-1" }));
    w
}

fn to<'a>(action: &'a str, param: &'a str) -> FileFor<'a> {
    FileFor {
        app: GOALS,
        action,
        param,
    }
}

async fn send(
    w: &World,
    asker: &Asker,
    to: FileFor<'_>,
    mut file: Sent,
) -> Result<String, AppRefusal> {
    let sent = w
        .apps
        .send_file(to, None, &mut file, &w.tx_for(asker))
        .await;
    sent.map_err(refusal)
}

fn kid() -> Asker {
    Asker::person(member())
}

#[tokio::test]
async fn what_a_file_is_comes_from_its_bytes_and_nothing_else_reaches_the_app() {
    let w = app().await;
    let (sheet, list, paper) = (
        to("scan", "sheet"),
        to("load", "list"),
        to("report", "paper"),
    );
    // Neither a name nor a claimed type is even a parameter: a picture is one
    // wherever it is sent.
    assert_eq!(
        send(&w, &kid(), sheet, Sent::whole(PNG)).await.unwrap(),
        "kept-1"
    );
    let told = w.app.seen(FILES)[0].body.clone().unwrap();
    assert_eq!(told, json!({ "type": "image/png", "length": null }));
    let before = w.app.seen(FILES).len();
    let refused = send(&w, &kid(), list, Sent::whole(PNG)).await.unwrap_err();
    assert_eq!(refused.kind, AppRefusalKind::NotAccepted);
    assert_eq!(refused.field.as_deref(), Some("p.list"));
    assert_eq!(
        refused.message,
        "This file is not accepted. Accepted: text file."
    );
    for (what, bytes) in [
        ("a page", &b"<!doctype html><script>alert(1)</script>"[..]),
        ("a drawing", b"<svg xmlns='http://www.w3.org/2000/svg'/>"),
        ("an archive", b"PK\x03\x04 and more"),
        ("a program", b"MZ\x90\x00"),
        ("another program", b"\x7fELF\x02\x01"),
        ("nothing", b""),
    ] {
        for to in [sheet, list, paper] {
            let refused = send(&w, &kid(), to, Sent::whole(bytes)).await.unwrap_err();
            assert_eq!(refused.kind, AppRefusalKind::NotAccepted, "{what}");
        }
    }
    assert_eq!(w.app.seen(FILES).len(), before, "the app was not called");

    // A byte that is no text further in: the app gets no whole file.
    let mut late = vec![b'a'; 2000];
    late[1500] = 0;
    let refused = send(&w, &kid(), list, Sent::whole(&late))
        .await
        .unwrap_err();
    assert_eq!(refused.kind, AppRefusalKind::NotAccepted);
    assert_eq!(w.app.seen(FILES).len(), before);
    send(&w, &kid(), list, Sent::whole(b"date;amount\n"))
        .await
        .unwrap();
}

#[tokio::test]
async fn a_large_file_passes_a_piece_at_a_time_and_one_byte_more_is_cut() {
    let w = app().await;
    let sheet = to("scan", "sheet");
    // As one piece a device might send, and as many small ones.
    let mut whole = PNG.to_vec();
    whole.resize(16 * MB, 7);
    send(&w, &kid(), sheet, Sent::whole(&whole)).await.unwrap();
    let small = whole.chunks(1000).map(<[u8]>::to_vec).collect();
    send(&w, &kid(), sheet, Sent::of(small)).await.unwrap();
    for sizes in lock(&w.app.files).iter() {
        assert_eq!(sizes.iter().sum::<usize>(), 16 * MB);
        assert!(sizes.iter().all(|size| *size <= PIECE_MAX), "{sizes:?}");
    }
    whole.push(7);
    let refused = send(&w, &kid(), sheet, Sent::whole(&whole)).await;
    let refused = refused.unwrap_err();
    assert_eq!(refused.kind, AppRefusalKind::TooLarge);
    assert_eq!(refused.message, "The file is larger than 16 MB.");
    assert_eq!(lock(&w.app.files).len(), 2, "it did not arrive whole");

    // One that says so first is refused before a byte is read.
    let mut file = Sent::whole(PNG);
    let length = Some(16 * MB as u64 + 1);
    let sent = w
        .apps
        .send_file(sheet, length, &mut file, &w.tx_for(&kid()))
        .await;
    assert_eq!(refusal(sent.unwrap_err()).kind, AppRefusalKind::TooLarge);
    assert_eq!(file.asked, 0);

    // A device that goes away in the middle.
    let gone = Err(ProviderError::Unreachable("gone".into()));
    let file = Sent {
        pieces: [Ok(whole[..1000].to_vec()), gone].into(),
        asked: 0,
    };
    let refused = send(&w, &kid(), sheet, file).await.unwrap_err();
    assert_eq!(refused.kind, AppRefusalKind::Unreachable);
    assert_eq!(lock(&w.app.files).len(), 2);
}

#[tokio::test]
async fn one_file_at_a_time_for_a_person_and_a_few_for_the_server() {
    let w = app().await;
    let gate = Arc::new(tokio::sync::Semaphore::new(0));
    *lock(&w.app.gate) = Some(gate.clone());
    let sheet = to("scan", "sheet");
    let person = |n: usize| {
        Asker::person(Principal {
            name: format!("ana{n}"),
            role: Role::Member,
        })
    };
    let people: Vec<Asker> = (0..FILES_AT_A_TIME).map(person).collect();
    let sending = people
        .iter()
        .map(|asker| send(&w, asker, sheet, Sent::whole(PNG)));
    let sending = futures::future::join_all(sending);
    let others = async {
        // Every one of them is on its way.
        while gate.available_permits() == 0 && w.apps.passing.on_their_way() < FILES_AT_A_TIME {
            tokio::task::yield_now().await;
        }
        for asker in [&people[0], &person(9)] {
            let refused = send(&w, asker, sheet, Sent::whole(PNG)).await.unwrap_err();
            assert_eq!(refused.kind, AppRefusalKind::TooMany);
            assert_eq!(
                refused.message,
                "Another file is being sent. Wait for it to end."
            );
        }
        gate.add_permits(FILES_AT_A_TIME + 1);
    };
    let (sent, ()) = tokio::join!(sending, others);
    assert!(sent.iter().all(Result::is_ok), "{sent:?}");
    // And then its turn comes.
    send(&w, &people[0], sheet, Sent::whole(PNG)).await.unwrap();
}

/// A device that connects and says nothing.
struct Silent;

#[async_trait]
impl Pieces for Silent {
    async fn next(&mut self) -> ProviderResult<Option<Vec<u8>>> {
        std::future::pending().await
    }
}

#[tokio::test(start_paused = true)]
async fn a_device_that_sends_nothing_gives_its_place_back() {
    let w = app().await;
    let person = kid();
    let sent = w
        .apps
        .send_file(to("scan", "sheet"), None, &mut Silent, &w.tx_for(&person))
        .await;
    assert_eq!(refusal(sent.unwrap_err()).kind, AppRefusalKind::Unreachable);
    assert_eq!(w.apps.passing.on_their_way(), 0);
}

#[tokio::test]
async fn the_thirty_first_file_in_an_hour_is_refused() {
    let w = app().await;
    let sheet = to("scan", "sheet");
    for _ in 0..30 {
        send(&w, &kid(), sheet, Sent::whole(PNG)).await.unwrap();
    }
    let refused = send(&w, &kid(), sheet, Sent::whole(PNG)).await.unwrap_err();
    assert_eq!(refused.kind, AppRefusalKind::TooMany);
    assert_eq!(
        refused.message,
        "30 files were sent in the last hour. Try again later."
    );
    let other = Asker::person(viewer());
    send(&w, &other, sheet, Sent::whole(PNG)).await.unwrap();
}

#[tokio::test]
async fn only_a_person_the_action_admits_sends_a_file() {
    let w = app().await;
    let sheet = to("scan", "sheet");
    let helper = Asker::program(operator(), ActorKind::Agent, None);
    let refused = send(&w, &helper, sheet, Sent::whole(PNG))
        .await
        .unwrap_err();
    assert_eq!(refused.kind, AppRefusalKind::Forbidden);
    let nobody = Asker::nobody();
    let refused = send(&w, &nobody, sheet, Sent::whole(PNG)).await;
    assert_eq!(refused.unwrap_err().kind, AppRefusalKind::Forbidden);
    // An action for operators, a parameter that is no file, and no such thing.
    for (to, kind) in [
        (to("scan", "note"), AppRefusalKind::NotFound),
        (to("scan", "nothing"), AppRefusalKind::NotFound),
        (to("fly", "sheet"), AppRefusalKind::NotFound),
        (to("archive", "month"), AppRefusalKind::NotGranted),
    ] {
        let refused = send(&w, &kid(), to, Sent::whole(PNG)).await.unwrap_err();
        assert_eq!(refused.kind, kind, "{to:?}");
    }
    assert!(w.app.seen(FILES).is_empty());

    // For who is outside the audience the app is not there.
    let mut hidden = app().await;
    let finance: SectionDeclaration = toml::from_str(
        "id = \"finance\"\nicon = \"wallet\"\norder = 35\naudience = \"operator\"\nnames = { en = \"Finance\", es = \"Finanzas\", pt = \"Finanças\" }\n",
    )
    .unwrap();
    hidden.apps.settings.sections = SectionCatalog::new(vec![finance]).unwrap();
    let guest = Asker::person(viewer());
    let unseen = send(&hidden, &guest, sheet, Sent::whole(PNG)).await;
    let elsewhere = FileFor {
        app: "nowhere",
        ..sheet
    };
    let unknown = send(&hidden, &guest, elsewhere, Sent::whole(PNG)).await;
    let (unseen, unknown) = (unseen.unwrap_err(), unknown.unwrap_err());
    assert_eq!(unseen.kind, AppRefusalKind::NotFound);
    assert_eq!(unseen.message.replace(GOALS, "nowhere"), unknown.message);
}

/// A log that is kept, to look in.
#[derive(Clone, Default)]
struct Kept(Arc<Mutex<Vec<u8>>>);

impl Write for Kept {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        lock(&self.0).extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[tokio::test]
async fn nothing_of_a_file_stays() {
    let log = Kept::default();
    let writer = log.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::TRACE)
        .with_writer(move || writer.clone())
        .finish();
    let _guard = tracing::subscriber::set_default(subscriber);
    tracing::debug!("the log is kept");

    let w = app().await;
    let bytes = [PNG, b" the secret of the sheet"].concat();
    send(&w, &kid(), to("scan", "sheet"), Sent::whole(&bytes))
        .await
        .unwrap();
    let told = w.store.recent(1).await.unwrap().remove(0);
    assert_eq!(told.action, format!("app.{GOALS}.file"));
    assert_eq!(told.target, format!("scan: image, {} bytes", bytes.len()));
    assert_eq!((&*told.actor, told.outcome.slug()), ("kid", "succeeded"));

    // Of a personal action, who, the app and how it ended.
    let paper = b"%PDF-1.7 the secret of the paper";
    send(&w, &kid(), to("report", "paper"), Sent::whole(paper))
        .await
        .unwrap();
    let personal = w.store.recent(1).await.unwrap().remove(0);
    assert_eq!(personal.action, format!("app.{GOALS}.personal"));
    assert_eq!((&*personal.target, &*personal.actor), (GOALS, "kid"));
    assert_eq!(personal.outcome, AuditOutcome::Succeeded);
    let refused = send(
        &w,
        &kid(),
        to("report", "paper"),
        Sent::whole(b"PK\x03\x04"),
    )
    .await;
    assert_eq!(refused.unwrap_err().kind, AppRefusalKind::NotAccepted);

    let audit = serde_json::to_string(&w.store.recent(1000).await.unwrap()).unwrap();
    let events = w.store.read(0, 1000).await.unwrap();
    let events = serde_json::to_string(&events.events).unwrap();
    let apps = w.store.app(&AppId::new(GOALS).unwrap()).await.unwrap();
    let apps = serde_json::to_string(&apps.unwrap().app).unwrap();
    let logged = String::from_utf8(lock(&log.0).clone()).unwrap();
    assert!(logged.contains("the log is kept"));
    for (place, text) in [
        ("the audit log", &audit),
        ("the events", &events),
        ("the store", &apps),
        ("the log", &logged),
    ] {
        for secret in ["the secret of", "kept-1"] {
            assert!(!text.contains(secret), "{place} holds {secret:?}: {text}");
        }
    }
    let all = w.store.recent(1000).await.unwrap();
    let personal = all.iter().filter(|event| crate::apps::is_personal(event));
    let personal: Vec<String> = personal
        .map(|event| serde_json::to_string(event).unwrap())
        .collect();
    assert!(!personal.is_empty());
    for entry in personal {
        for said in ["report", "paper", "pdf", "bytes"] {
            assert!(!entry.contains(said), "{said}: {entry}");
        }
    }
}

#[tokio::test]
async fn an_app_that_gives_no_good_handle_did_not_take_the_file() {
    let w = app().await;
    let sheet = to("scan", "sheet");
    for answer in [
        json!({ "file": "../etc" }),
        json!({ "file": "" }),
        json!({ "file": "x".repeat(129) }),
        json!({ "file": 7 }),
        json!({}),
    ] {
        w.app.json(FILES, answer.clone());
        let refused = send(&w, &kid(), sheet, Sent::whole(PNG)).await.unwrap_err();
        assert_eq!(refused.kind, AppRefusalKind::Unreachable, "{answer}");
        assert_eq!(refused.message, "The file was not sent.");
        let told = w.store.recent(1).await.unwrap().remove(0);
        assert_eq!(told.outcome.slug(), "failed", "{answer}");
    }
}

#[tokio::test]
async fn an_action_without_its_file_says_how_one_is_sent() {
    let w = app().await;
    let refused = super::members::run(&w.apps, &kid(), "scan", json!({})).await;
    let refused = refusal(refused.unwrap_err());
    assert_eq!(refused.field.as_deref(), Some("params.sheet"));
    assert!(refused.message.contains("--file"), "{}", refused.message);
}

#[tokio::test]
async fn a_picture_is_asked_for_each_person_and_is_only_ever_a_picture() {
    let w = app().await;
    w.app.answer(&format!("{PICTURES}cover"), Ok(PNG.to_vec()));
    let look = async |asker: &Asker, app: &str, id: &str| {
        w.apps
            .picture(app, id, &w.tx_for(asker))
            .await
            .map_err(refusal)
    };
    let shown = look(&kid(), GOALS, "cover").await.unwrap();
    assert_eq!((shown.content_type, &*shown.bytes), ("image/png", PNG));
    let audited = w.audit().await.len();
    // The same picture for another person is another question.
    look(&Asker::person(viewer()), GOALS, "cover")
        .await
        .unwrap();
    look(&kid(), GOALS, "cover").await.unwrap();
    let told = w.told(PICTURES);
    assert_eq!(told.len(), 3);
    assert!(told.iter().all(Option::is_some));
    assert_eq!(told[0], told[2]);
    assert_ne!(told[0], told[1]);
    assert_eq!(w.audit().await.len(), audited, "looking is a reading");

    let mut large = PNG.to_vec();
    large.resize(PICTURE_MAX + 1, 0);
    for (id, bytes) in [
        ("svg", b"<svg xmlns='http://www.w3.org/2000/svg'/>".to_vec()),
        ("pdf", b"%PDF-1.7".to_vec()),
        ("gif", b"GIF89a".to_vec()),
        ("large", large),
    ] {
        w.app.answer(&format!("{PICTURES}{id}"), Ok(bytes));
    }
    let none = look(&kid(), "nowhere", "cover").await.unwrap_err();
    assert_eq!(none.kind, AppRefusalKind::NotFound);
    let nobody = Asker::nobody();
    let person = kid();
    for (asker, app, id) in [
        (&person, GOALS, "svg"),
        (&person, GOALS, "pdf"),
        (&person, GOALS, "gif"),
        (&person, GOALS, "large"),
        (&person, GOALS, "none"),
        (&person, GOALS, "../cover"),
        (&nobody, GOALS, "cover"),
    ] {
        assert_eq!(look(asker, app, id).await.unwrap_err(), none, "{id}");
    }
}
