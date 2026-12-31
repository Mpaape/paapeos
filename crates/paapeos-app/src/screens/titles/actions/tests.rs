use super::*;
use crate::screens::titles::{title, TitleView};
use crate::Service;
use paapeos_core::access::Subject;
use paapeos_core::api::actions::CallRequest;
use paapeos_core::async_trait;
use paapeos_core::media_catalog::{CatalogLibrary, TitleDetail, TitleIds};
use paapeos_core::media_players::PlayerApp;
use paapeos_core::media_subtitles::{Ask, Subtitled, Work};
use paapeos_core::model::{Library, Playback, Principal, Role, Subtitles};
use paapeos_core::people::Asker;
use paapeos_core::ports::{MediaProvider, ProviderResult, Providers, Sourced, SubtitleProvider};
use paapeos_core::presentation::i18n::{I18n, Lang};
use paapeos_core::presentation::ui::Screen;
use std::sync::Arc;
use std::time::Duration;

fn film(point: Option<u64>) -> Title {
    Title {
        id: "5".into(),
        kind: TitleKind::Film,
        title: "A Film".into(),
        library: None,
        year: None,
        summary: Some("A road that ends early.".into()),
        minutes: Some(90),
        series: None,
        series_id: None,
        season: None,
        episode: None,
        children: None,
        unwatched: None,
        watched: None,
        position_secs: point,
        added: None,
        ids: TitleIds {
            tmdb: Some(94),
            ..TitleIds::default()
        },
        pictures: Vec::new(),
    }
}

fn player(id: &str, name: &str, platform: &str) -> Player {
    Player {
        id: id.into(),
        name: name.into(),
        product: "Films app".into(),
        platform: Some(platform.into()),
        controllable: true,
    }
}

fn living() -> Player {
    player("p1", "Living room", "tizen")
}

fn status(state: WatchState, reason: Option<WatchReason>, sent: Option<Player>) -> WatchStatus {
    WatchStatus {
        state,
        player: sent.map(Into::into),
        reason,
        players: Vec::new(),
        resume: true,
    }
}

fn watching(players: Players, point: Option<u64>, latest: Option<WatchStatus>) -> TitleView {
    let title = film(point);
    TitleView {
        source: "films".into(),
        detail: TitleDetail {
            title: title.clone(),
            next: None,
            children: Vec::new(),
        },
        seasons: Vec::new(),
        following: Vec::new(),
        offers: Offers {
            watch: Some(Watching {
                title,
                source: "Films".into(),
                application: None,
                players,
                latest,
            }),
            ..Offers::default()
        },
    }
}

fn texts<'a>(i18n: &'a I18n, asker: &'a Asker) -> Texts<'a> {
    Texts {
        i18n,
        lang: Lang::En,
        site: "Home",
        adapters: &[],
        caller: asker.principal(),
        asker,
    }
}

fn person(name: &str, role: Role) -> Asker {
    Asker::person(Principal {
        name: name.into(),
        role,
    })
}

fn blocks(view: &TitleView) -> Vec<Block> {
    let i18n = I18n::load().unwrap();
    let asker = person("vi", Role::Viewer);
    actions(&texts(&i18n, &asker), view)
}

/// The label of each button that sends, with what its hidden fields say.
fn buttons(blocks: &[Block]) -> Vec<(String, String)> {
    let forms = blocks.iter().filter_map(|block| match block {
        Block::Form { fields, submit, .. } => {
            let sent: Vec<_> = fields
                .iter()
                .map(|field| format!("{}={}", field.name, field.value))
                .collect();
            Some((submit.clone(), sent.join(" ")))
        }
        _ => None,
    });
    forms.collect()
}

fn sentences(blocks: &[Block]) -> Vec<(Tone, String, String)> {
    let notices = blocks.iter().filter_map(|block| match block {
        Block::Notice {
            tone, text, detail, ..
        } => Some((*tone, text.clone(), detail.clone().unwrap_or_default())),
        _ => None,
    });
    notices.collect()
}

fn say(tone: Tone, text: &str, detail: &str) -> (Tone, String, String) {
    (tone, text.into(), detail.into())
}

#[test]
fn one_player_is_one_button_and_a_point_reached_adds_the_other_start() {
    let listed = || Players::Listed(vec![living()]);
    let begun = blocks(&watching(listed(), Some(4320), None));
    assert_eq!(
        buttons(&begun),
        [
            ("Watch\nLiving room".into(), "player=p1 resume=true".into()),
            ("From the beginning".into(), "player=p1 resume=false".into()),
        ]
    );
    assert_eq!(
        sentences(&begun),
        [say(
            Tone::Empty,
            "Open Films on another device and it appears here.",
            ""
        )]
    );
    let Block::Form { command, .. } = &begun[0] else {
        panic!("{:?}", begun[0]);
    };
    assert_eq!(
        *command,
        Command::call("media_watch", json!({"source": "films", "item": "5"})).then(
            Target::MediaTitle {
                source: "films".into(),
                item: "5".into()
            }
        )
    );
    let fresh = blocks(&watching(listed(), None, None));
    assert_eq!(buttons(&fresh).len(), 1);
}

#[test]
fn several_players_are_chosen_from_and_none_is_guessed() {
    let players = vec![
        living(),
        player("p2", "Bedroom", "tizen"),
        player("p3", "Bedroom", "android-tv"),
    ];
    let drawn = blocks(&watching(Players::Listed(players), Some(4320), None));
    let [Block::Form {
        title,
        fields,
        submit,
        ..
    }] = drawn.as_slice()
    else {
        panic!("{drawn:?}");
    };
    assert_eq!(
        (title.as_str(), submit.as_str()),
        ("Choose where to watch", "Watch there")
    );
    assert_eq!((fields[0].value.as_str(), fields[0].required), ("", true));
    let labels = |field: &Field| match &field.kind {
        FieldKind::Choice { options } => options
            .iter()
            .map(|option| option.label.clone())
            .collect::<Vec<_>>(),
        other => panic!("{other:?}"),
    };
    assert_eq!(
        labels(&fields[0]),
        ["Living room", "Bedroom (Films app)", "Bedroom (Films app)"]
    );
    assert_eq!(
        labels(&fields[1]),
        ["From where it stopped (1:12:00)", "From the beginning"]
    );
    assert_eq!(fields[1].value, "true");
}

#[test]
fn no_player_and_no_leave_are_a_sentence_each_and_no_form() {
    for (players, sentence) in [
        (
            Players::Listed(Vec::new()),
            "Open Films on the television, then come back.",
        ),
        (
            Players::NotAllowed,
            "The administrator can allow watching from here.",
        ),
    ] {
        let drawn = blocks(&watching(players, Some(60), None));
        assert!(buttons(&drawn).is_empty(), "{drawn:?}");
        assert_eq!(sentences(&drawn), [say(Tone::Empty, sentence, "")]);
    }
    let silent = blocks(&watching(Players::Silent, None, None));
    assert_eq!(
        sentences(&silent),
        [say(Tone::Failed, "Films did not answer.", "")]
    );
}

#[test]
fn what_came_of_a_watch_is_said_and_never_more_than_that() {
    let listed = || Players::Listed(vec![living()]);
    let drawn = |status: WatchStatus| blocks(&watching(listed(), None, Some(status)));
    let waiting = drawn(status(WatchState::Waiting, None, Some(living())));
    assert_eq!(
        sentences(&waiting),
        [say(
            Tone::Empty,
            "Looking for Living room…",
            "This page updates automatically."
        )]
    );
    assert_eq!(waiting.len(), 1);
    let playing = drawn(status(WatchState::Playing, None, Some(living())));
    assert_eq!(
        sentences(&playing),
        [say(
            Tone::Good,
            "Playing on Living room.",
            "To pause, use the TV’s remote."
        )]
    );
    assert_eq!(playing.len(), 1);
    let again = ("Try again".to_string(), "player=p1 resume=true".to_string());
    for (state, reason, sent, text, detail) in [
        (
            WatchState::Open,
            WatchReason::Unconfirmed,
            Some(living()),
            "The film did not start automatically.",
            "Films app is open on Living room: choose the title there.",
        ),
        (
            WatchState::Failed,
            WatchReason::Unreachable,
            Some(living()),
            "Living room did not answer.",
            "Turn the device on, open Films app on it and try again.",
        ),
        (
            WatchState::Failed,
            WatchReason::Refused,
            Some(living()),
            "Living room refused the title.",
            "Try again, or choose the title on the device.",
        ),
    ] {
        let ended = drawn(status(state, Some(reason), sent));
        let other = say(
            Tone::Empty,
            "Open Films on another device and it appears here.",
            "",
        );
        assert_eq!(sentences(&ended), [say(Tone::Failed, text, detail), other]);
        assert_eq!(buttons(&ended), std::slice::from_ref(&again));
    }
    // The device left: the players there now are offered again.
    let gone = drawn(status(WatchState::Open, Some(WatchReason::NoPlayer), None));
    assert_eq!(
        sentences(&gone)[0],
        say(
            Tone::Failed,
            "That device is no longer available.",
            "Choose another device."
        )
    );
    assert_eq!(buttons(&gone)[0].0, "Watch\nLiving room");
    let unreachable = drawn(status(
        WatchState::Failed,
        Some(WatchReason::Unreachable),
        None,
    ));
    assert_eq!(
        sentences(&unreachable)[0],
        say(
            Tone::Failed,
            "The media server did not answer.",
            "Try again later."
        )
    );
}

#[test]
fn the_application_is_told_of_by_its_own_name() {
    let opens = |application: Option<&str>, players: Vec<Player>| {
        let mut view = watching(Players::Listed(players), None, None);
        let watch = view.offers.watch.as_mut().unwrap();
        watch.application = application.map(str::to_owned);
        sentences(&blocks(&view)).remove(0).1
    };
    assert_eq!(
        opens(Some("Player"), Vec::new()),
        "Open Player on the television, then come back."
    );
    assert_eq!(
        opens(None, Vec::new()),
        "Open Films on the television, then come back."
    );
    assert_eq!(
        opens(Some("Player"), vec![living()]),
        "Open Player on another device and it appears here."
    );
}

#[test]
fn trying_again_tries_what_was_asked() {
    let again = |resume: bool, point: Option<u64>| {
        let latest = WatchStatus {
            resume,
            ..status(
                WatchState::Open,
                Some(WatchReason::Unconfirmed),
                Some(living()),
            )
        };
        let listed = Players::Listed(vec![living()]);
        buttons(&blocks(&watching(listed, point, Some(latest))))
    };
    let button =
        |label: &str, resume: bool| (label.to_owned(), format!("player=p1 resume={resume}"));
    assert_eq!(again(false, Some(4320)), [button("Try again", false)]);
    assert_eq!(
        again(true, Some(4320)),
        [
            button("Try again", true),
            button("From the beginning", false)
        ]
    );
    assert_eq!(again(true, None), [button("Try again", true)]);
}

fn lang(code: &str, name: &str) -> Language {
    Language {
        code: code.into(),
        name: name.into(),
        forced: false,
        hi: false,
    }
}

fn manager(asks: &[(&str, Asked)], can_ask: bool) -> Source {
    Source {
        id: "subs".into(),
        name: "Subtitles".into(),
        subtitled: Subtitled {
            known: true,
            has: vec![lang("en", "English"), lang("pt", "Portuguese")],
            missing: vec![lang("es", "Spanish")],
        },
        asks: asks
            .iter()
            .map(|(code, state)| Ask {
                code: (*code).into(),
                state: *state,
            })
            .collect(),
        can_ask,
        error: None,
    }
}

/// The words of the subtitles' line, a button in brackets.
fn subtitle_line(source: Source) -> Vec<String> {
    let mut view = watching(Players::NotAllowed, None, None);
    view.offers = Offers {
        subtitles: vec![source],
        ..Offers::default()
    };
    match blocks(&view).remove(0) {
        Block::Table { rows, .. } => rows[0]
            .iter()
            .map(|cell| match cell {
                Cell::Text { text } => text.clone(),
                Cell::Command { label, .. } => format!("[{label}]"),
                other => panic!("{other:?}"),
            })
            .collect(),
        Block::Notice { text, .. } => vec![text],
        other => panic!("{other:?}"),
    }
}

#[test]
fn the_subtitles_say_what_is_there_and_ask_for_what_is_not() {
    let has = "Subtitles: English, Portuguese";
    assert_eq!(
        subtitle_line(manager(&[], true)),
        [has, "[Ask for Spanish]"]
    );
    assert_eq!(
        subtitle_line(manager(&[], false)),
        [has, "Missing: Spanish"]
    );
    assert_eq!(
        subtitle_line(manager(&[("es", Asked::Searching)], true)),
        [has, "Searching for Spanish…"]
    );
    assert_eq!(
        subtitle_line(manager(&[("es", Asked::Found)], true)),
        [has, "Subtitle in Spanish available."]
    );
    assert_eq!(
        subtitle_line(manager(&[("es", Asked::NotFound)], true)),
        [
            has,
            "No Spanish subtitle found for now.",
            "[Ask for Spanish]"
        ]
    );
    let unknown = Source {
        subtitled: Subtitled::default(),
        ..manager(&[], true)
    };
    assert_eq!(
        subtitle_line(unknown),
        ["The subtitle manager does not know this title yet."]
    );
    let down = Source {
        error: Some("http://192.0.2.9 is gone".into()),
        ..manager(&[], true)
    };
    assert_eq!(subtitle_line(down), ["Subtitles did not answer."]);
}

#[test]
fn a_subtitle_is_asked_after_its_question_and_comes_back_to_the_title() {
    let mut view = watching(Players::NotAllowed, None, None);
    view.offers = Offers {
        subtitles: vec![manager(&[], true)],
        ..Offers::default()
    };
    let drawn = blocks(&view);
    let Block::Table { rows, .. } = &drawn[0] else {
        panic!("{drawn:?}");
    };
    let Cell::Command { command, .. } = &rows[0][1] else {
        panic!("{rows:?}");
    };
    let arguments = json!({"source": "subs", "kind": "film", "tmdb": 94,
                           "language": "es", "confirm": true});
    let asked = Command::call("media_subtitle", arguments)
        .confirmed("Search a Spanish subtitle for A Film?")
        .then(Target::MediaTitle {
            source: "films".into(),
            item: "5".into(),
        });
    assert_eq!(*command, asked);
}

#[test]
fn without_an_address_for_people_there_is_no_link() {
    let mut view = watching(Players::NotAllowed, Some(60), None);
    let cards = |view: &TitleView| {
        blocks(view)
            .into_iter()
            .filter_map(|block| match block {
                Block::Cards { cards, .. } => Some(cards),
                _ => None,
            })
            .flatten()
            .collect::<Vec<_>>()
    };
    assert!(cards(&view).is_empty());
    view.offers.open = Some(OpenAt {
        name: "Films".into(),
        url: "https://films.example.org/web".into(),
    });
    let [card] = &cards(&view)[..] else {
        panic!("one row");
    };
    assert_eq!(card.title, "Continue on this device");
    assert_eq!(
        card.action,
        Some(Action {
            label: "Open in Films".into(),
            url: "https://films.example.org/web".into(),
            target: None,
        })
    );
}

#[test]
fn what_came_of_watching_takes_the_summarys_place() {
    let i18n = I18n::load().unwrap();
    let asker = person("vi", Role::Viewer);
    let tx = texts(&i18n, &asker);
    let summary = |screen: &Screen| match &screen.blocks[0] {
        Block::Cards { cards, .. } => cards[0].lines.clone(),
        other => panic!("{other:?}"),
    };
    let listed = || Players::Listed(vec![living()]);
    let plain = title(&tx, &watching(listed(), None, None));
    assert_eq!(summary(&plain).len(), 1);
    let looking = status(WatchState::Waiting, None, Some(living()));
    let sent = title(&tx, &watching(listed(), None, Some(looking)));
    assert!(summary(&sent).is_empty());
}

/// A media server with one film, one player and an address for people.
struct Cinema;

#[async_trait]
impl MediaProvider for Cinema {
    fn name(&self) -> String {
        "Films".into()
    }
    async fn libraries(&self) -> ProviderResult<Vec<Library>> {
        Ok(Vec::new())
    }
    async fn playing(&self) -> ProviderResult<Vec<Playback>> {
        Ok(Vec::new())
    }
    async fn players(&self) -> ProviderResult<Vec<Player>> {
        Ok(vec![living()])
    }
    async fn play_on(&self, _: &str, _: &str, _: bool) -> ProviderResult<()> {
        Ok(())
    }
    fn player_apps(&self) -> Vec<PlayerApp> {
        vec![PlayerApp {
            platform: "tizen".into(),
            id: "example.app".into(),
        }]
    }
    fn title_page(&self, item: &str) -> Option<String> {
        Some(format!("https://films.example.org/{item}"))
    }
    fn catalog_id(&self) -> Option<&str> {
        Some("films")
    }
    async fn catalog_libraries(&self) -> ProviderResult<Vec<CatalogLibrary>> {
        Ok(Vec::new())
    }
    async fn catalog_title(&self, _: &str) -> ProviderResult<TitleDetail> {
        Ok(TitleDetail {
            title: film(None),
            next: None,
            children: Vec::new(),
        })
    }
}

#[tokio::test]
async fn a_member_granted_to_act_has_the_button_and_is_obeyed_and_one_to_read_is_not() {
    let providers = Providers {
        media: vec![Sourced::new("films", Arc::new(Cinema))],
        ..Providers::default()
    };
    let store = Arc::new(paapeos_store::MemoryStore::default());
    let rules = "[services.films]\npeople = { ana = \"read\", bo = \"operate\" }\n";
    let service = Service::new(providers, Vec::new(), Duration::from_secs(2))
        .with_audit(store)
        .with_access(toml::from_str(rules).unwrap());
    let service = Arc::new(service);
    let i18n = I18n::load().unwrap();
    for (name, role, may) in [
        ("bo", Role::Member, true),
        ("ana", Role::Member, false),
        ("vi", Role::Viewer, false),
    ] {
        let asker = person(name, role);
        let subject = Subject::person(asker.principal().unwrap());
        let view = service.viewed(&service.visible_to(&subject));
        let tx = texts(&i18n, &asker);
        let (_, screen) = view.media_title_screen(&tx, "films", "5").await;
        // The viewer is given no source by these rules.
        if name == "vi" {
            assert!(buttons(&screen.blocks).is_empty(), "{screen:?}");
        } else {
            assert_eq!(!buttons(&screen.blocks).is_empty(), may, "{name}");
            let drawn = serde_json::to_string(&screen).unwrap();
            assert!(drawn.contains("https://films.example.org/5"), "{drawn}");
        }
        let arguments = json!({"source": "films", "item": "5", "player": "p1"});
        let request = CallRequest {
            arguments: arguments.as_object().unwrap().clone(),
            dry_run: false,
        };
        let called = view.call(&asker, "media_watch", request, None, "en").await;
        assert_eq!(called.is_ok(), may, "{name}: {called:?}");
    }
}

/// A subtitle manager that knows the film and whose searches do not end.
struct Searcher;

#[async_trait]
impl SubtitleProvider for Searcher {
    fn name(&self) -> String {
        "Subtitles".into()
    }
    async fn subtitles(&self) -> ProviderResult<Subtitles> {
        std::future::pending().await
    }
    fn subtitle_id(&self) -> Option<&str> {
        Some("subs")
    }
    async fn subtitles_of(&self, _: &Work) -> ProviderResult<Subtitled> {
        Ok(manager(&[], true).subtitled)
    }
    async fn ask_subtitle(&self, _: &Work, _: &str) -> ProviderResult<Asked> {
        std::future::pending().await
    }
}

#[tokio::test]
async fn a_subtitle_asked_from_the_page_is_read_there_as_being_searched() {
    let providers = Providers {
        media: vec![Sourced::new("films", Arc::new(Cinema))],
        subtitles: vec![Sourced::new("subs", Arc::new(Searcher))],
        ..Providers::default()
    };
    let service = Service::new(providers, Vec::new(), Duration::from_secs(2))
        .with_audit(Arc::new(paapeos_store::MemoryStore::default()));
    let service = Arc::new(service);
    let i18n = I18n::load().unwrap();
    let asker = person("olga", Role::Operator);
    let tx = texts(&i18n, &asker);
    let line = |screen: Screen| {
        let row = screen.blocks.into_iter().find_map(|block| match block {
            Block::Table { mut rows, .. } => Some(rows.remove(0)),
            _ => None,
        });
        row.expect("the subtitles' line")
    };
    let (_, screen) = service.media_title_screen(&tx, "films", "5").await;
    // What the page's own button sends is what the action takes.
    let sent = line(screen).into_iter().find_map(|cell| match cell {
        Cell::Command { command, .. } => Some(command),
        _ => None,
    });
    let Some(Command::Call {
        action, arguments, ..
    }) = sent
    else {
        panic!("no button: {sent:?}");
    };
    let request = CallRequest {
        arguments,
        dry_run: false,
    };
    let called = service.call(&asker, &action, request, None, "en").await;
    assert!(called.is_ok(), "{called:?}");
    let (_, screen) = service.media_title_screen(&tx, "films", "5").await;
    assert_eq!(
        line(screen),
        [
            Cell::text("Subtitles: English, Portuguese"),
            Cell::text("Searching for Spanish…"),
        ]
    );
}
