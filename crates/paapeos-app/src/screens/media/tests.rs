use super::*;
use crate::{MediaServer, MediaSource};
use paapeos_core::media_catalog::{HomeShelf, PictureKind};
use paapeos_core::media_requests::Kind;
use paapeos_core::model::{
    Download, Downloads, IndexerFailure, Indexers, Library, MediaRequest, Requests, SubtitleIssue,
    Subtitles, Transfer, Wanted, WantedItem, WantedSubtitle,
};
use paapeos_core::presentation::i18n::{I18n, Lang};
use paapeos_core::presentation::ui::Tone;
use paapeos_core::section::FailureKind;
use paapeos_core::Section;

fn nothing() -> Media {
    Media {
        servers: Vec::new(),
        downloads: Vec::new(),
        wanted: Vec::new(),
        requests: Vec::new(),
        indexers: Vec::new(),
        subtitles: Vec::new(),
        read: None,
    }
}

fn source<T>(name: &str, data: Section<T>) -> MediaSource<T> {
    MediaSource {
        name: name.into(),
        data,
    }
}

fn server(playing: Section<Vec<Playback>>, libraries: Section<Vec<Library>>) -> MediaServer {
    MediaServer {
        name: "Films".into(),
        libraries,
        playing,
        catalog: None,
    }
}

fn plays(title: &str) -> Playback {
    Playback {
        title: title.into(),
        user: Some("guest".into()),
        player: Some("TV".into()),
        state: Some("playing".into()),
    }
}

fn title(id: &str, name: &str, at: Option<u64>) -> Title {
    Title {
        id: id.into(),
        kind: TitleKind::Film,
        title: name.into(),
        library: None,
        year: Some(2021),
        summary: None,
        minutes: Some(120),
        series: None,
        series_id: None,
        season: None,
        episode: None,
        children: None,
        unwatched: None,
        watched: None,
        position_secs: at,
        added: None,
        ids: Default::default(),
        pictures: vec![PictureKind::Poster, PictureKind::Backdrop],
    }
}

fn shelf(kind: HomeShelfKind, items: Vec<Title>) -> HomeShelf {
    HomeShelf {
        id: "s".into(),
        kind,
        source: "films".into(),
        title: None,
        library: None,
        library_kind: None,
        items,
        more: false,
    }
}

fn home() -> MediaHome {
    MediaHome {
        hero: None,
        shelves: vec![
            shelf(
                HomeShelfKind::Continue,
                vec![title("1", "Low Tide", Some(4320))],
            ),
            shelf(
                HomeShelfKind::Recent,
                vec![title("2", "Line 9", None), title("3", "The Valley", None)],
            ),
        ],
        sources: Vec::new(),
    }
}

fn request(name: &str, state: Progress, percent: Option<u8>) -> Followed {
    Followed {
        id: format!("asks/{name}"),
        source: "asks".into(),
        kind: Kind::Movie,
        title: name.into(),
        year: String::new(),
        state,
        percent,
        eta_secs: None,
        reason: None,
        detail: None,
        asked_by: None,
        asked_at: None,
        tmdb: None,
        tvdb: None,
        open: None,
        picture: Some(format!("/api/v1/media/requests/{}", name.len())),
        seasons: Vec::new(),
        date: None,
        subtitle: None,
        can_cancel: false,
    }
}

fn drawn(
    lang: Lang,
    media_: &Media,
    followed: &[Option<Vec<Followed>>],
    home: Option<&MediaHome>,
) -> Vec<Block> {
    let i18n = I18n::load().unwrap();
    let tx = Texts {
        i18n: &i18n,
        lang,
        site: "lab",
        adapters: &[],
        caller: None,
        asker: &paapeos_core::people::NOBODY,
    };
    let shown = Shown {
        media: media_,
        followed,
        home,
        titles: true,
        requests: true,
    };
    media(&tx, &shown).blocks
}

fn answer_of(blocks: &[Block]) -> (String, String, Option<String>) {
    let hero = blocks.iter().find_map(|block| match block {
        Block::Hero {
            headline,
            eyebrow,
            facts,
            ..
        } => Some((headline.clone(), eyebrow.clone(), facts.first())),
        _ => None,
    });
    let (headline, note, fact) = hero.unwrap();
    (headline, note, fact.map(|fact| fact.value.clone()))
}

fn cards(blocks: &[Block]) -> Vec<Card> {
    let all = blocks.iter().filter_map(|block| match block {
        Block::Cards {
            style: CardStyle::Row,
            cards,
            ..
        } => Some(cards.clone()),
        _ => None,
    });
    all.flatten().collect()
}

#[test]
fn what_plays_has_the_picture_and_the_place_of_its_title() {
    let mut data = nothing();
    data.servers = vec![server(
        Section::Ready(vec![plays("Low Tide")]),
        Section::NotConfigured,
    )];
    let known = home();
    let blocks = drawn(Lang::En, &data, &[], Some(&known));
    let Block::Figure { figure, .. } = &blocks[0] else {
        panic!("{blocks:?}")
    };
    let Figure::Playing {
        title: named,
        picture,
        place,
        position,
        left,
        ..
    } = figure
    else {
        panic!("{figure:?}")
    };
    assert_eq!(named.as_deref(), Some("Low Tide"));
    assert_eq!(place.as_deref(), Some("TV"));
    assert_eq!((*position, *left), (Some(0.6), Some(48)));
    assert!(picture.as_deref().unwrap().starts_with("/api/v1/media/"));
    assert_eq!(
        answer_of(&blocks),
        (
            "48 minutes left".into(),
            "Playing now · On TV".into(),
            Some("Low Tide".into())
        )
    );
    // The real covers of what arrived lately, after everything else.
    let Some(Block::Cards { cards, .. }) = blocks.last() else {
        panic!("{blocks:?}")
    };
    assert_eq!(cards.len(), 2);
    assert!(cards.iter().all(|card| card.own_image().is_some()));

    // Of an episode the series has the name, and the episode is said beside.
    let mut third = title("4", "The map", Some(600));
    (third.kind, third.series) = (TitleKind::Episode, Some("Glass Moons".into()));
    let mut some = home();
    some.shelves[0].items.push(third);
    data.servers = vec![server(
        Section::Ready(vec![plays("Glass Moons · The map")]),
        Section::NotConfigured,
    )];
    let (_, note, name) = answer_of(&drawn(Lang::En, &data, &[], Some(&some)));
    assert_eq!(name.as_deref(), Some("Glass Moons"));
    assert_eq!(note, "The map · Playing now · On TV");

    // One the catalogue does not know has a name and no picture.
    data.servers = vec![server(
        Section::Ready(vec![plays("Another")]),
        Section::NotConfigured,
    )];
    let blocks = drawn(Lang::En, &data, &[], Some(&known));
    assert!(matches!(&blocks[0], Block::Figure {
        figure: Figure::Playing { picture: None, position: None, left: None, title: Some(title), .. }, ..
    } if title == "Another"));
    assert_eq!(answer_of(&blocks).0, "Playing now");

    // Nothing plays: what was begun, and it is not said to play.
    data.servers = vec![server(Section::Ready(Vec::new()), Section::NotConfigured)];
    let blocks = drawn(Lang::En, &data, &[], Some(&known));
    assert_eq!(answer_of(&blocks).1, "To go on with");
}

#[test]
fn what_arrives_is_what_was_asked_for_then_the_rest() {
    let item = |title: &str, percent| Download {
        title: title.into(),
        progress_percent: Some(percent),
        state: "downloading".into(),
        size_bytes: Some(1_000_000_000),
        eta_seconds: Some(3725),
        download_bytes_per_second: Some(2_000_000),
        issue: None,
        url: Some("https://sonarr.example.org/series/1".into()),
        picture: Some("/api/v1/media/catalog/sonarr/picture/1?kind=poster&width=320".into()),
    };
    let mut data = nothing();
    data.downloads = vec![source(
        "Torrents",
        Section::Ready(Downloads {
            transfer: Some(Transfer {
                download_bytes_per_second: 2_000_000,
                upload_bytes_per_second: 0,
            }),
            items: vec![item("line.9.2027.mkv", 72.0), item("some.distro.iso", 50.0)],
            total: 7,
        }),
    )];
    let followed = [Some(vec![
        request("Waiting", Progress::Searching, None),
        request("Asked", Progress::Asked, None),
        request("Line 9", Progress::Downloading, Some(72)),
        request("There", Progress::Available, Some(100)),
    ])];
    let blocks = drawn(Lang::En, &data, &followed, None);
    let Block::Figure {
        figure: Figure::Playing {
            arriving, title, ..
        },
        ..
    } = &blocks[0]
    else {
        panic!("{blocks:?}")
    };
    assert_eq!(*title, None);
    // The same title is not told twice; who waits for approval is not coming.
    let names: Vec<(&str, f64)> = arriving
        .iter()
        .map(|one| (one.title.as_str(), one.share))
        .collect();
    assert_eq!(
        names,
        [("Line 9", 0.72), ("Waiting", 0.0), ("some.distro.iso", 0.5)]
    );
    assert!(arriving[0].picture.is_some() && arriving[2].picture.is_none());
    assert_eq!(answer_of(&blocks).2.as_deref(), Some("3"));
    let asked = &cards(&blocks)[0];
    assert_eq!(asked.title, "2 on their way");
    assert_eq!(asked.lines[0], "Waiting · Searching");
    assert_eq!(asked.lines[1], "Line 9 · Downloading, 72%");
    let (title, queue) = blocks
        .iter()
        .find_map(|block| match block {
            Block::Cards {
                title,
                style: CardStyle::Row,
                cards,
            } if title == "7 downloading" => Some((title.as_str(), cards.as_slice())),
            _ => None,
        })
        .expect("the download queue");
    assert_eq!(title, "7 downloading");
    assert_eq!(queue.len(), 2);
    assert_eq!(queue[0].title, "line.9.2027.mkv");
    assert_eq!(queue[0].value.as_deref(), Some("72%"));
    assert_eq!(queue[0].meters[0].percent, Some(72.0));
    assert_eq!(
        queue[0].image.as_deref(),
        Some("/api/v1/media/catalog/sonarr/picture/1?kind=poster&width=320")
    );
    assert!(queue[0].subtitle.as_deref().unwrap().contains("1.9 MB/s"));
    let action = queue[0].action.as_ref().unwrap();
    assert_eq!(action.url, "https://sonarr.example.org/series/1");
    assert_eq!(action.label, "Open in Torrents");
}

#[test]
fn stuck_downloads_come_first_with_the_reason_and_the_technical_words_in_details() {
    let active = Download {
        title: "Line 9".into(),
        progress_percent: Some(50.0),
        state: "downloading".into(),
        size_bytes: Some(1_000_000_000),
        eta_seconds: Some(60),
        download_bytes_per_second: Some(2_000_000),
        issue: None,
        url: None,
        picture: None,
    };
    let stuck = Download {
        title: "Other Series".into(),
        progress_percent: Some(20.0),
        state: "stalledDL".into(),
        size_bytes: Some(1_000_000_000),
        eta_seconds: None,
        download_bytes_per_second: Some(0),
        issue: Some("The download is stalled with no connections".into()),
        url: None,
        picture: None,
    };
    let mut data = nothing();
    data.downloads = vec![source(
        "Sonarr",
        Section::Ready(Downloads {
            transfer: None,
            items: vec![active, stuck],
            total: 2,
        }),
    )];
    let blocks = drawn(Lang::Pt, &data, &[], None);
    let (_, queue) = blocks
        .iter()
        .find_map(|block| match block {
            Block::Cards {
                title,
                style: CardStyle::Row,
                cards,
            } if title == "2 baixando" => Some((title.as_str(), cards.as_slice())),
            _ => None,
        })
        .expect("the queue");
    assert_eq!(queue[0].title, "Other Series");
    assert_eq!(
        queue[0].subtitle.as_deref(),
        Some("O download parou: sem conexões")
    );
    assert_eq!(
        queue[0].lines,
        ["The download is stalled with no connections"]
    );
    assert!(queue[0].status.is_some());
    assert_eq!(queue[1].title, "Line 9");
}

#[test]
fn nothing_is_said_once_whatever_the_services_are() {
    let mut data = nothing();
    let empty = || {
        Section::Ready(Downloads {
            transfer: None,
            items: Vec::new(),
            total: 0,
        })
    };
    data.servers = vec![server(
        Section::Ready(Vec::new()),
        Section::Ready(Vec::new()),
    )];
    data.downloads = vec![
        source("A", empty()),
        source("B", empty()),
        source("C", empty()),
    ];
    data.wanted = vec![source(
        "A",
        Section::Ready(Wanted {
            items: Vec::new(),
            total: 0,
        }),
    )];
    let blocks = drawn(Lang::En, &data, &[], None);
    assert!(matches!(&blocks[0], Block::Figure { figure, .. } if figure.is_bare()));
    assert_eq!(answer_of(&blocks).0, "Nothing playing, nothing arriving");
    assert!(cards(&blocks).is_empty(), "what is in order has no row");
}

#[test]
fn each_service_has_one_row_with_what_is_behind_it() {
    let library = |title: &str, kind: &str, items| Library {
        id: None,
        title: title.into(),
        kind: kind.into(),
        items: Some(items),
    };
    let mut data = nothing();
    data.servers = vec![server(
        Section::Ready(Vec::new()),
        Section::Ready(vec![
            library("A", "movie", 70),
            library("B", "movie", 2),
            library("C", "show", 26),
            library("D", "audiobook", 1),
        ]),
    )];
    data.wanted = vec![source(
        "Series",
        Section::Ready(Wanted {
            items: vec![WantedItem {
                title: "Some Series".into(),
                detail: Some("S01E02".into()),
                released: Some("2026-12-04T00:00:00Z".into()),
            }],
            total: 38,
        }),
    )];
    data.requests = vec![source(
        "Requests",
        Section::Ready(Requests {
            items: vec![MediaRequest {
                title: "A Film".into(),
                kind: "movie".into(),
                requested_by: None,
                requested_at: None,
            }],
            pending: 2,
        }),
    )];
    data.indexers = vec![source(
        "Indexers",
        Section::Ready(Indexers {
            enabled: 3,
            total: 4,
            failing: vec![IndexerFailure {
                name: "Alpha Tracker".into(),
                disabled_until: Some("2026-01-02T03:04:05Z".into()),
                last_failure: None,
            }],
            issues: vec!["Indexer 'Gamma' is disabled".into()],
        }),
    )];
    data.subtitles = vec![source(
        "Subtitles",
        Section::Ready(Subtitles {
            episodes: 4,
            movies: 1,
            provider_issues: 1,
            wanted: vec![WantedSubtitle {
                title: "Example Show".into(),
                detail: Some("1x2".into()),
                languages: vec!["Portuguese".into(), "English".into()],
            }],
            health: vec![SubtitleIssue {
                object: Some("/shows/Example Show".into()),
                issue: Some("Root folder is not accessible".into()),
            }],
        }),
    )];
    let blocks = drawn(Lang::Pt, &data, &[], None);
    let rows = cards(&blocks);
    let titles: Vec<&str> = rows.iter().map(|row| row.title.as_str()).collect();
    assert_eq!(
        titles,
        [
            "Filmes: 72 · Séries: 26 · audiobook: 1",
            "2 aguardando aprovação",
            "Alguns indexadores estão falhando.",
            "Legendas",
        ]
    );
    assert_eq!(rows[0].subtitle.as_deref(), Some("em 4 bibliotecas"));
    assert_eq!(rows[1].target, Some(Target::MediaRequests));
    assert_eq!(rows[2].subtitle.as_deref(), Some("3 de 4 ativos"));
    assert_eq!(rows[2].lines.len(), 2);
    assert_eq!(
        rows[3].lines,
        [
            "/shows/Example Show: Root folder is not accessible",
            "Example Show · 1x2 · Portuguese, English"
        ]
    );
    let wrong = rows.iter().filter(|row| row.status.is_some()).count();
    assert_eq!(wrong, 2);
    let missing = blocks
        .iter()
        .find_map(|block| match block {
            Block::Cards {
                style: CardStyle::Shelf,
                title,
                cards,
            } if title == "1 faltando" => Some(cards),
            _ => None,
        })
        .expect("the missing shelf");
    assert_eq!(missing.len(), 1);
    assert_eq!(missing[0].title, "Some Series");
    assert_eq!(missing[0].subtitle.as_deref(), Some("falta 1 episódio"));
    assert_eq!(missing[0].meters.len(), 1);
    assert!(missing[0].lines.is_empty());
}

#[test]
fn the_missing_shelf_has_one_cover_per_series_or_film_and_no_episodes() {
    let mut data = nothing();
    data.wanted = vec![source(
        "Series",
        Section::Ready(Wanted {
            items: vec![
                WantedItem {
                    title: "Low Tide".into(),
                    detail: Some("S01E01 · First".into()),
                    released: None,
                },
                WantedItem {
                    title: "Low Tide".into(),
                    detail: Some("S01E10 · Second".into()),
                    released: None,
                },
                WantedItem {
                    title: "Line 9".into(),
                    detail: Some("S02E06 · The Sixth".into()),
                    released: None,
                },
                WantedItem {
                    title: "The Valley".into(),
                    detail: Some("2021".into()),
                    released: None,
                },
            ],
            total: 4,
        }),
    )];
    let mut known = home();
    known.shelves[0].items[0].kind = TitleKind::Series;
    let blocks = drawn(Lang::Pt, &data, &[], Some(&known));
    let (title, cards) = blocks
        .iter()
        .find_map(|block| match block {
            Block::Cards {
                style: CardStyle::Shelf,
                title,
                cards,
            } if title == "4 faltando" => Some((title, cards)),
            _ => None,
        })
        .expect("the missing shelf");
    assert_eq!(title, "4 faltando");
    assert_eq!(cards.len(), 3);
    assert_eq!(
        cards
            .iter()
            .map(|card| card.title.as_str())
            .collect::<Vec<_>>(),
        ["Low Tide", "Line 9", "The Valley"]
    );
    assert_eq!(cards[0].subtitle.as_deref(), Some("faltam 2 episódios"));
    assert_eq!(cards[0].meters[0].percent, Some(80.0));
    assert_eq!(
        cards[0].target,
        Some(Target::MediaTitle {
            source: "films".into(),
            item: "1".into()
        })
    );
    assert_eq!(
        cards[1].target,
        Some(Target::MediaAsk {
            q: Some("Line 9".into())
        })
    );
    assert!(cards[0].image.is_some());
    for card in cards {
        assert!(card.lines.is_empty(), "{}", card.title);
        assert_eq!(card.meters.len(), 1, "{}", card.title);
    }
    assert!(cards[1].image.is_none());
    assert_eq!(cards[2].subtitle.as_deref(), Some("falta 1 filme"));
}

#[test]
fn a_server_that_does_not_answer_is_the_sentence_only_when_nothing_else_is_there() {
    let off = || Section::Failed(Failure::new(FailureKind::Timeout, "films: timed out"));
    let mut data = nothing();
    data.servers = vec![server(
        off(),
        Section::Failed(Failure::new(FailureKind::Timeout, "films: timed out")),
    )];
    let blocks = drawn(Lang::En, &data, &[], None);
    assert!(matches!(&blocks[0], Block::Figure { figure, .. } if figure.is_bare()));
    assert_eq!(answer_of(&blocks).0, "The media server does not answer");
    let json = serde_json::to_string(&blocks).unwrap();
    assert_eq!(json.matches("timed out").count(), 1, "{json}");
    // Something arrives: that is the screen, and that the server does not
    // answer is said beside it, once.
    let followed = [Some(vec![request(
        "Line 9",
        Progress::Downloading,
        Some(72),
    )])];
    let blocks = drawn(Lang::En, &data, &followed, None);
    assert_eq!(answer_of(&blocks).2.as_deref(), Some("1"));
    let silent = blocks.iter().filter(|block| {
        matches!(block, Block::Notice { tone: Tone::Failed, text, .. }
            if text == "Films does not answer")
    });
    assert_eq!(silent.count(), 1);
    let json = serde_json::to_string(&blocks).unwrap();
    assert_eq!(json.matches("does not answer").count(), 1, "{json}");
    // Nothing is configured: how to add it, and no failure.
    let blocks = drawn(Lang::En, &nothing(), &[], None);
    assert!(matches!(
        blocks.last(),
        Some(Block::Notice {
            tone: Tone::NotConfigured,
            ..
        })
    ));
}
