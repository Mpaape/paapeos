//! The requests and the one search as screens, over managers and a media
//! server written for the test.

use super::*;
use crate::media_page::MediaPlace;
use crate::Service;
use paapeos_core::access::{AccessPolicy, Subject};
use paapeos_core::async_trait;
use paapeos_core::media_catalog::{Title, TitleIds};
use paapeos_core::media_requests::{Fetching, Spoken, Tracked};
use paapeos_core::model::{Downloads, Library, Playback, Principal, Requests, Role};
use paapeos_core::people::Asker;
use paapeos_core::ports::{
    DownloadProvider, MediaProvider, ProviderError, ProviderResult, Providers, RequestProvider,
    Sourced,
};
use paapeos_core::presentation::i18n::{I18n, Lang};
use paapeos_store::MemoryStore;
use std::sync::Arc;
use std::time::Duration;

struct Server;

fn house_film() -> Title {
    Title {
        id: "5".into(),
        kind: TitleKind::Film,
        title: "A Film at Home".into(),
        library: None,
        year: Some(2021),
        summary: None,
        minutes: None,
        series: None,
        series_id: None,
        season: None,
        episode: None,
        children: None,
        unwatched: None,
        watched: None,
        position_secs: None,
        added: None,
        ids: TitleIds::default(),
        pictures: vec![PictureKind::Poster],
    }
}

#[async_trait]
impl MediaProvider for Server {
    fn name(&self) -> String {
        "Cinema".into()
    }
    async fn libraries(&self) -> ProviderResult<Vec<Library>> {
        Ok(Vec::new())
    }
    async fn playing(&self) -> ProviderResult<Vec<Playback>> {
        Ok(Vec::new())
    }
    fn catalog_id(&self) -> Option<&str> {
        Some("cinema")
    }
    async fn catalog_search(&self, query: &str, _: usize) -> ProviderResult<Vec<Title>> {
        Ok(if query == "film" {
            vec![house_film()]
        } else {
            Vec::new()
        })
    }
    async fn catalog_find(
        &self,
        title: &str,
        _: Option<u64>,
        _: Option<u64>,
    ) -> ProviderResult<Option<String>> {
        Ok((title != "Elsewhere").then(|| "77".to_owned()))
    }
}

struct Manager {
    down: bool,
}

fn asked(title: &str, id: u64, kind: Kind, state: Progress) -> Tracked {
    Tracked {
        id: id.to_string(),
        kind,
        title: title.into(),
        year: "2024".into(),
        tmdb: Some(id),
        tvdb: (kind == Kind::Tv).then_some(id),
        state,
        asked_by: Some("Ana".into()),
        asked_at: None,
        poster: id == 1,
        seasons: Vec::new(),
        date: None,
    }
}

fn found(id: u64, kind: Kind, title: &str, state: Availability) -> Match {
    Match {
        id,
        kind,
        title: title.into(),
        year: "2024".into(),
        summary: "A long road through the hills and past the water. ".repeat(8),
        state,
        tmdb: Some(id),
        tvdb: None,
        open: None,
        poster: false,
        picture: None,
    }
}

#[async_trait]
impl RequestProvider for Manager {
    fn name(&self) -> String {
        "Asks".into()
    }
    fn request_id(&self) -> Option<&str> {
        Some("asks")
    }
    async fn requests(&self) -> ProviderResult<Requests> {
        Err(ProviderError::Unsupported("none".into()))
    }
    async fn search_titles(&self, query: &str) -> ProviderResult<Vec<Match>> {
        if self.down {
            return Err(ProviderError::Unreachable("down".into()));
        }
        Ok(if query == "film" {
            vec![
                found(603, Kind::Movie, "A Film", Availability::Missing),
                found(1399, Kind::Tv, "A Series", Availability::Missing),
                found(9, Kind::Movie, "Asked Before", Availability::Requested),
                found(10, Kind::Movie, "Elsewhere", Availability::Available),
            ]
        } else {
            Vec::new()
        })
    }
    async fn tracked(&self) -> ProviderResult<Vec<Tracked>> {
        if self.down {
            return Err(ProviderError::Unreachable("down".into()));
        }
        Ok(vec![
            asked("Waiting", 1, Kind::Movie, Progress::Asked),
            asked("Coming", 2, Kind::Movie, Progress::Approved),
            asked("Stopped", 3, Kind::Movie, Progress::Approved),
            asked("Refused", 4, Kind::Movie, Progress::Declined),
            asked("Ready", 5, Kind::Movie, Progress::Available),
            asked("Started", 6, Kind::Tv, Progress::Partial),
            asked("Elsewhere", 7, Kind::Movie, Progress::Available),
        ])
    }
}

struct Queue {
    down: bool,
}

#[async_trait]
impl DownloadProvider for Queue {
    fn name(&self) -> String {
        "Films queue".into()
    }
    async fn downloads(&self) -> ProviderResult<Downloads> {
        Err(ProviderError::Unsupported("none".into()))
    }
    async fn fetching(&self) -> ProviderResult<Vec<Fetching>> {
        if self.down {
            return Err(ProviderError::Unreachable("down".into()));
        }
        let entry = |tmdb: u64, percent, stuck: Option<&str>| Fetching {
            tmdb: Some(tmdb),
            percent: Some(percent),
            eta_secs: Some(1260),
            stuck: stuck.map(str::to_owned),
            ..Fetching::default()
        };
        Ok(vec![
            entry(2, 37, None),
            entry(3, 20, Some("The download is stalled with no connections")),
        ])
    }
    fn follows(&self) -> &'static [Kind] {
        &[Kind::Movie]
    }
}

fn house(down: bool) -> Arc<Service> {
    house_with(down, false)
}

fn house_with(down: bool, queue_down: bool) -> Arc<Service> {
    let providers = Providers {
        media: vec![Sourced::new(
            "cinema",
            Arc::new(Server) as Arc<dyn MediaProvider>,
        )],
        requests: vec![Sourced::new(
            "asks",
            Arc::new(Manager { down }) as Arc<dyn RequestProvider>,
        )],
        downloads: vec![Sourced::new(
            "films",
            Arc::new(Queue { down: queue_down }) as Arc<dyn DownloadProvider>,
        )],
        ..Providers::default()
    };
    Arc::new(
        Service::new(providers, Vec::new(), Duration::from_secs(5))
            .with_audit(Arc::new(MemoryStore::default())),
    )
}

/// The service as `name` sees it, with the grants of `rules`.
fn seen(lab: &Arc<Service>, name: &str, role: Role) -> (Service, Asker) {
    let who = Principal {
        name: name.into(),
        role,
    };
    let view = lab.viewed(&lab.visible_to(&Subject::person(&who)));
    (view, Asker::person(who))
}

fn granted(lab: Service, name: &str, may: &str) -> Arc<Service> {
    let rule = format!("[services.asks]\npeople = {{ {name} = \"{may}\" }}\n");
    let policy: AccessPolicy = toml::from_str(&rule).unwrap();
    Arc::new(lab.with_access(policy))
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

fn group<'a>(screen: &'a Screen, heading: &str) -> &'a [Card] {
    screen
        .blocks
        .iter()
        .find_map(|block| match block {
            Block::Cards { title, cards, .. } if title == heading => Some(cards.as_slice()),
            _ => None,
        })
        .unwrap_or_else(|| panic!("{heading}: {:?}", screen.blocks))
}

fn said(screen: &Screen) -> Vec<&str> {
    screen
        .blocks
        .iter()
        .filter_map(|block| match block {
            Block::Notice { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .collect()
}

fn titled<'a>(cards: &'a [Card], title: &str) -> &'a Card {
    cards
        .iter()
        .find(|card| card.title == title)
        .unwrap_or_else(|| panic!("{title}: {cards:?}"))
}

#[tokio::test]
async fn each_request_is_in_its_group_and_says_where_it_is() {
    let i18n = I18n::load().unwrap();
    let lab = house(false);
    let (view, asker) = seen(&lab, "vi", Role::Viewer);
    let (place, screen) = view.media_requests_screen(&texts(&i18n, &asker)).await;
    assert_eq!(place, MediaPlace::Shown);
    assert!(matches!(screen.blocks[0], Block::Form { .. }), "{screen:?}");

    let coming = group(&screen, "On their way");
    let waiting = titled(coming, "Waiting");
    assert_eq!(waiting.subtitle.as_deref(), Some("Asked"));
    assert_eq!(waiting.footer.as_deref(), Some("Asked by Ana"));
    assert_eq!(
        waiting.image.as_deref(),
        Some("/api/v1/media/requests/asks/picture/movie-1?kind=poster&width=320")
    );
    let downloading = titled(coming, "Coming");
    assert_eq!(downloading.subtitle.as_deref(), Some("Downloading, 37%"));
    assert_eq!(downloading.meters[0].label, "21 min left");
    assert_eq!(downloading.meters[0].percent, Some(37.0));

    let attention = group(&screen, "Needs attention");
    let stopped = titled(attention, "Stopped");
    assert_eq!(
        stopped.status.as_ref().map(|status| status.label.as_str()),
        Some("The download stopped.")
    );
    assert!(
        stopped.lines[0].starts_with("It may resume automatically"),
        "{stopped:?}"
    );
    assert_eq!(
        titled(attention, "Refused").lines,
        ["Ask the administrator why."]
    );

    let arrived = group(&screen, "Arrived");
    let label = |title: &str| {
        let card = titled(arrived, title);
        (
            card.status.as_ref().map(|status| status.label.clone()),
            card.target.clone(),
        )
    };
    let opens = Some(Target::MediaTitle {
        source: "cinema".into(),
        item: "77".into(),
    });
    assert_eq!(
        label("Ready"),
        (Some("Ready to watch".into()), opens.clone())
    );
    assert_eq!(
        label("Started"),
        (Some("First episodes ready".into()), opens)
    );
    assert_eq!(
        label("Elsewhere"),
        (Some("Already in the library".into()), None)
    );
}

#[tokio::test]
async fn the_managers_own_sentence_is_for_who_operates_the_lab() {
    let i18n = I18n::load().unwrap();
    let lab = house(false);
    let (view, asker) = seen(&lab, "op", Role::Operator);
    let (_, screen) = view.media_requests_screen(&texts(&i18n, &asker)).await;
    let stopped = titled(group(&screen, "Needs attention"), "Stopped");
    assert_eq!(
        stopped.lines,
        ["The download is stalled with no connections"]
    );
}

#[tokio::test]
async fn a_manager_that_did_not_answer_is_named_and_nothing_is_claimed() {
    let i18n = I18n::load().unwrap();
    let lab = house(true);
    let (view, asker) = seen(&lab, "vi", Role::Viewer);
    let tx = texts(&i18n, &asker);
    let (_, screen) = view.media_requests_screen(&tx).await;
    assert_eq!(said(&screen), ["Asks did not answer."]);
    let (_, screen) = view.media_ask_screen(&tx, Some("film")).await;
    assert_eq!(said(&screen), ["The request search did not answer."]);
    assert_eq!(group(&screen, "In the library").len(), 1);
}

#[tokio::test]
async fn a_queue_that_did_not_answer_is_named_and_what_it_holds_stays_unknown() {
    let i18n = I18n::load().unwrap();
    let lab = house_with(false, true);
    let (view, asker) = seen(&lab, "vi", Role::Viewer);
    let (_, screen) = view.media_requests_screen(&texts(&i18n, &asker)).await;
    // By its name, not the id it has in the configuration.
    assert_eq!(said(&screen), ["Films queue did not answer."]);
    let coming = titled(group(&screen, "On their way"), "Coming");
    assert_eq!(coming.subtitle.as_deref(), Some("Approved"));
    assert_eq!(coming.lines[0], "The download program did not answer.");
}

#[tokio::test]
async fn without_a_request_manager_whoever_keeps_the_lab_reads_what_to_add() {
    let i18n = I18n::load().unwrap();
    let lab = Arc::new(Service::new(
        Providers::default(),
        Vec::new(),
        Duration::from_secs(5),
    ));
    for (role, told) in [(Role::Operator, true), (Role::Member, false)] {
        let (view, asker) = seen(&lab, "vi", role);
        let (_, screen) = view.media_requests_screen(&texts(&i18n, &asker)).await;
        let Some(Block::Notice { tone, .. }) = screen.blocks.last() else {
            panic!("{screen:?}");
        };
        assert_eq!(*tone == Tone::NotConfigured, told, "{role:?}: {screen:?}");
    }
}

/// The last cell of each title of the table of what can be asked for.
fn states(screen: &Screen) -> Vec<(&str, &Cell)> {
    let rows = screen.blocks.iter().find_map(|block| match block {
        Block::Table { title, rows, .. } if title == "To ask for" => Some(rows),
        _ => None,
    });
    rows.unwrap_or_else(|| panic!("{:?}", screen.blocks))
        .iter()
        .map(|row| match &row[0] {
            Cell::Text { text } => (text.as_str(), &row[3]),
            other => panic!("{other:?}"),
        })
        .collect()
}

fn question(cell: &Cell) -> (&str, serde_json::Value) {
    let Cell::Command { command, .. } = cell else {
        panic!("a button: {cell:?}");
    };
    let Command::Call {
        action,
        arguments,
        confirm: Some(question),
        danger: false,
        then,
    } = command
    else {
        panic!("a call behind a question: {command:?}");
    };
    assert_eq!(action, "media_request");
    assert_eq!(then.as_deref(), Some(&Target::MediaRequests));
    (question, serde_json::Value::Object(arguments.clone()))
}

#[tokio::test]
async fn who_may_ask_gets_a_button_behind_a_question_and_a_series_asks_every_season() {
    let i18n = I18n::load().unwrap();
    let lab = house(false);
    let (view, asker) = seen(&lab, "op", Role::Operator);
    let (_, screen) = view
        .media_ask_screen(&texts(&i18n, &asker), Some("film"))
        .await;
    let house_first = group(&screen, "In the library");
    assert_eq!(house_first[0].subtitle.as_deref(), Some("Film, 2021"));
    assert_eq!(
        house_first[0].target,
        Some(Target::MediaTitle {
            source: "cinema".into(),
            item: "5".into(),
        })
    );
    let states = states(&screen);
    let (film, arguments) = question(states[0].1);
    assert_eq!(film, "Ask for A Film (2024)? Follow it in Requests.");
    assert_eq!(
        arguments,
        serde_json::json!({"source": "asks", "kind": "movie", "id": 603, "confirm": true})
    );
    let (series, arguments) = question(states[1].1);
    assert_eq!(
        series,
        "Ask for A Series (2024)? The request includes all its seasons. Follow it in Requests."
    );
    assert_eq!(arguments["all_seasons"], true);
    assert_eq!(
        states[2].1,
        &Cell::Open {
            text: "Already asked for".into(),
            target: Target::MediaRequests,
        }
    );
    assert_eq!(states[3].1, &Cell::text("Already in the library"));
}

#[tokio::test]
async fn a_member_asks_only_with_the_grant() {
    let i18n = I18n::load().unwrap();
    for (may, button) in [("read", false), ("operate", true)] {
        let lab = house(false);
        let lab = granted(Arc::into_inner(lab).unwrap(), "ana", may);
        let (view, asker) = seen(&lab, "ana", Role::Member);
        let tx = texts(&i18n, &asker);
        let (place, screen) = view.media_ask_screen(&tx, Some("film")).await;
        assert_eq!(place, MediaPlace::Shown);
        let buttons = states(&screen)
            .iter()
            .filter(|(_, cell)| matches!(cell, Cell::Command { .. }))
            .count();
        assert_eq!(buttons > 0, button, "{may}: {screen:?}");
        let closed = said(&screen).contains(&"Asking for titles is not open to you here.");
        assert_eq!(closed, !button, "{may}");
        // The lists are read either way.
        let (place, screen) = view.media_requests_screen(&tx).await;
        assert_eq!(place, MediaPlace::Shown);
        assert_eq!(group(&screen, "Arrived").len(), 3);
    }
}

#[tokio::test]
async fn a_search_says_when_there_is_nothing_and_waits_for_a_text() {
    let i18n = I18n::load().unwrap();
    let lab = house(false);
    let (view, asker) = seen(&lab, "vi", Role::Viewer);
    let tx = texts(&i18n, &asker);
    let (_, screen) = view.media_ask_screen(&tx, None).await;
    assert_eq!(screen.blocks.len(), 1, "{screen:?}");
    let (_, screen) = view.media_ask_screen(&tx, Some("nothing")).await;
    assert_eq!(said(&screen), ["Nothing was found with that name."]);
    let long = "x".repeat(121);
    let (_, screen) = view.media_ask_screen(&tx, Some(&long)).await;
    assert_eq!(said(&screen), ["Search by a name of up to 120 characters."]);
}

fn askable() -> Askable {
    let season = |number, state| Season {
        number,
        episodes: Some(8),
        date: Some("2027-01-14".into()),
        state,
    };
    Askable {
        title: WantedTitle {
            id: 1399,
            kind: Kind::Tv,
            title: "A Series".into(),
            year: "2021".into(),
            summary: "A road.".into(),
            state: Availability::Partial,
            tvdb: None,
            imdb: None,
            date: Some("2099-01-14".into()),
            seasons: vec![
                season(1, Availability::Available),
                season(2, Availability::Requested),
                season(3, Availability::Missing),
                season(4, Availability::Missing),
            ],
            poster: false,
            picture: None,
        },
        can_request: true,
        subtitles: vec![Spoken {
            code: "pt".into(),
            name: "Portuguese".into(),
        }],
    }
}

#[test]
fn a_title_offers_its_missing_seasons_and_the_language_of_a_subtitle() {
    let i18n = I18n::load().unwrap();
    let asker = Asker::person(Principal {
        name: "ana".into(),
        role: Role::Member,
    });
    let tx = texts(&i18n, &asker);
    let form = |screen: &Screen| {
        screen.blocks.iter().find_map(|block| match block {
            Block::Form {
                command: Command::Call { arguments, .. },
                fields,
                ..
            } => Some((arguments.clone(), fields.clone())),
            _ => None,
        })
    };
    let screen = choose(&tx, "asks", &askable());
    let Block::Cards { cards, .. } = &screen.blocks[0] else {
        panic!("{screen:?}");
    };
    assert_eq!(
        cards[0].lines,
        [
            "A road.",
            "Next episode: 14 January 2099",
            "In the library: Season 1",
            "Already asked for: Season 2",
        ]
    );
    let (arguments, fields) = form(&screen).expect("a form");
    assert_eq!(
        serde_json::Value::Object(arguments),
        serde_json::json!({"source": "asks", "kind": "tv", "id": 1399, "confirm": true})
    );
    let FieldKind::Many { options } = &fields[0].kind else {
        panic!("{fields:?}");
    };
    assert_eq!(options[0].label, "Season 3 · 8 episodes · 14 January 2027");
    assert_eq!((options.len(), fields[0].value.as_str()), (2, "3,4"));
    let FieldKind::Choice { options } = &fields[1].kind else {
        panic!("{fields:?}");
    };
    // None is asked for unless it is chosen.
    assert_eq!(
        (options[1].value.as_str(), fields[1].value.as_str()),
        ("pt", "")
    );

    // Without the grant, or with nothing left, there is no form.
    let mut closed = askable();
    closed.can_request = false;
    let screen = choose(&tx, "asks", &closed);
    assert!(form(&screen).is_none());
    assert_eq!(
        said(&screen),
        ["Asking for titles is not open to you here."]
    );
    let mut whole = askable();
    whole.title.seasons.truncate(2);
    let screen = choose(&tx, "asks", &whole);
    assert!(form(&screen).is_none());
    assert!(said(&screen)[0].starts_with("There is nothing left to ask for"));

    // A series whose seasons are not known is asked for whole.
    let mut unknown = askable();
    unknown.title.seasons.clear();
    unknown.title.state = Availability::Missing;
    unknown.subtitles.clear();
    let (arguments, fields) = form(&choose(&tx, "asks", &unknown)).expect("a form");
    assert_eq!(arguments["all_seasons"], true);
    assert!(fields.is_empty());
}
