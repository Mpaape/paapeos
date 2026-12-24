use super::*;
use crate::media_page::MediaPlace;
use crate::Service;
use paapeos_core::access::{AccessPolicy, Subject};
use paapeos_core::async_trait;
use paapeos_core::media_catalog::{CatalogLibrary, ShelfKind, TitleIds};
use paapeos_core::model::{Playback, Principal, Role};
use paapeos_core::people::Asker;
use paapeos_core::ports::{MediaProvider, ProviderError, ProviderResult, Providers, Sourced};
use paapeos_core::presentation::i18n::{I18n, Lang};
use std::sync::Arc;
use std::time::Duration;

/// A media server written for the test: a film library, a series of two
/// seasons, and an error that names its address.
struct Server {
    id: &'static str,
    /// Nothing was started yet.
    fresh: bool,
    down: bool,
}

const ADDRESS: &str = "http://192.0.2.9:32400/?token=hidden";

fn title(id: &str, kind: TitleKind, name: &str) -> Title {
    Title {
        id: id.into(),
        kind,
        title: name.into(),
        library: None,
        year: None,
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
        pictures: Vec::new(),
    }
}

fn film() -> Title {
    Title {
        year: Some(2021),
        minutes: Some(90),
        summary: Some("A road that ends early.".into()),
        position_secs: Some(4320),
        pictures: vec![PictureKind::Poster, PictureKind::Backdrop],
        ..title("5", TitleKind::Film, "Kilometre 94")
    }
}

fn series() -> Title {
    Title {
        children: Some(2),
        year: Some(2024),
        pictures: vec![PictureKind::Poster, PictureKind::Backdrop],
        ..title("800", TitleKind::Series, "A Series")
    }
}

fn season(number: u32) -> Title {
    Title {
        season: Some(number),
        series: Some("A Series".into()),
        series_id: Some("800".into()),
        children: Some(3),
        unwatched: Some(if number == 1 { 0 } else { 2 }),
        pictures: vec![PictureKind::Poster],
        ..title(&format!("80{number}"), TitleKind::Season, "Its season")
    }
}

fn episode(number: u32) -> Title {
    Title {
        season: Some(2),
        episode: Some(number),
        series: Some("A Series".into()),
        series_id: Some("800".into()),
        minutes: Some(48),
        watched: Some(number == 1),
        position_secs: (number == 2).then_some(1512),
        pictures: vec![PictureKind::Still],
        ..title(
            &format!("81{number}"),
            TitleKind::Episode,
            &format!("Part {number}"),
        )
    }
}

#[async_trait]
impl MediaProvider for Server {
    fn name(&self) -> String {
        format!("The {}", self.id)
    }
    async fn libraries(&self) -> ProviderResult<Vec<Library>> {
        Ok(Vec::new())
    }
    async fn playing(&self) -> ProviderResult<Vec<Playback>> {
        Ok(Vec::new())
    }
    fn catalog_id(&self) -> Option<&str> {
        Some(self.id)
    }
    async fn catalog_libraries(&self) -> ProviderResult<Vec<CatalogLibrary>> {
        if self.down {
            return Err(ProviderError::Unreachable(ADDRESS.into()));
        }
        let library = |id: &str, title: &str, kind: &str| CatalogLibrary {
            id: id.into(),
            title: title.into(),
            kind: kind.into(),
        };
        Ok(vec![
            library("2", "Series at home", "show"),
            library("1", "Films", "movie"),
        ])
    }
    async fn catalog_shelf(&self, shelf: ShelfKind, _: usize) -> ProviderResult<Vec<Title>> {
        Ok(match shelf {
            ShelfKind::Continue if self.fresh => Vec::new(),
            ShelfKind::Continue => vec![episode(2), film()],
            ShelfKind::Recent => vec![series(), film(), title("9", TitleKind::Film, "Bare")],
        })
    }
    async fn catalog_titles(
        &self,
        library: &str,
        offset: usize,
        _: usize,
    ) -> ProviderResult<TitlePage> {
        if self.down {
            return Err(ProviderError::Unreachable(ADDRESS.into()));
        }
        match library {
            "1" => Ok(TitlePage {
                items: vec![film()],
                next_offset: (offset == 0).then_some(60),
            }),
            "2" => Ok(TitlePage {
                items: vec![series()],
                next_offset: None,
            }),
            _ => Err(ProviderError::NotFound("no such library".into())),
        }
    }
    async fn catalog_title(&self, item: &str) -> ProviderResult<TitleDetail> {
        if self.down {
            return Err(ProviderError::Unreachable(ADDRESS.into()));
        }
        let (title, next, children) = match item {
            "5" => (film(), None, Vec::new()),
            "800" => (series(), Some(episode(2)), vec![season(1), season(2)]),
            "802" => (
                season(2),
                Some(episode(2)),
                vec![episode(1), episode(2), episode(3)],
            ),
            "812" => (episode(2), None, Vec::new()),
            "813" => (episode(3), None, Vec::new()),
            // Its series cannot be read.
            "900" => {
                let mut lost = episode(1);
                lost.series_id = Some("404".into());
                (lost, None, Vec::new())
            }
            _ => return Err(ProviderError::NotFound("no such title".into())),
        };
        Ok(TitleDetail {
            title,
            next,
            children,
        })
    }
}

fn house(servers: Vec<Server>) -> Service {
    let media = servers
        .into_iter()
        .map(|server| Sourced::new(server.id, Arc::new(server) as Arc<dyn MediaProvider>))
        .collect();
    let providers = Providers {
        media,
        ..Providers::default()
    };
    Service::new(providers, Vec::new(), Duration::from_secs(5))
}

fn server(id: &'static str) -> Server {
    Server {
        id,
        fresh: false,
        down: false,
    }
}

fn person(name: &str, role: Role) -> Asker {
    Asker::person(Principal {
        name: name.into(),
        role,
    })
}

fn texts<'a>(i18n: &'a I18n, lang: Lang, asker: &'a Asker) -> Texts<'a> {
    Texts {
        i18n,
        lang,
        site: "Home",
        adapters: &[],
        caller: asker.principal(),
        asker,
    }
}

/// The heading, the style and the cards of every set of cards.
fn sets(screen: &Screen) -> Vec<(&str, CardStyle, &[Card])> {
    let sets = screen.blocks.iter().filter_map(|block| match block {
        Block::Cards {
            title,
            style,
            cards,
        } => Some((title.as_str(), *style, cards.as_slice())),
        _ => None,
    });
    sets.collect()
}

fn names(cards: &[Card]) -> Vec<&str> {
    cards.iter().map(|card| card.title.as_str()).collect()
}

fn leads_to(source: &str, item: &str) -> Option<Target> {
    opens(source, item)
}

#[tokio::test]
async fn the_home_opens_with_what_was_being_watched_then_each_shelf_in_order() {
    let i18n = I18n::load().unwrap();
    let asker = person("vi", Role::Viewer);
    let tx = texts(&i18n, Lang::En, &asker);
    let (place, screen) = house(vec![server("films")]).media_home_screen(&tx).await;
    assert_eq!(place, MediaPlace::Shown);
    assert_eq!(screen.title, "Films and series");
    let sets = sets(&screen);
    let headings: Vec<_> = sets
        .iter()
        .map(|(title, style, _)| (*title, *style))
        .collect();
    assert_eq!(
        headings,
        [
            ("", CardStyle::Feature),
            ("Continue watching", CardStyle::Still),
            ("Recently added", CardStyle::Shelf),
            ("Series at home", CardStyle::Shelf),
            ("Films", CardStyle::Shelf),
            // The way to the search, under the shelves.
            ("", CardStyle::Row),
        ]
    );
    assert_eq!(names(sets[5].2), ["Search a film or a series"]);
    let hero = &sets[0].2[0];
    assert_eq!(hero.title, "A Series");
    assert_eq!(
        hero.subtitle.as_deref(),
        Some("Season 2, episode 2: Part 2")
    );
    assert_eq!(hero.meters[0].label, "23 min left");
    assert_eq!(hero.meters[0].percent, Some(52.5));
    assert_eq!(hero.footer.as_deref(), Some("Continue"));
    assert_eq!(hero.target, leads_to("films", "812"));
    assert_eq!(
        hero.own_image(),
        Some("/api/v1/media/catalog/films/picture/812?kind=still&width=1280")
    );
    // The large title is not repeated in its row.
    let going_on = sets[1].2;
    assert_eq!(names(going_on), ["Kilometre 94"]);
    assert_eq!(going_on[0].subtitle.as_deref(), Some("Film, 18 min left"));
    assert_eq!(
        going_on[0].own_image(),
        Some("/api/v1/media/catalog/films/picture/5?kind=backdrop&width=480")
    );
    let recent = sets[2].2;
    assert_eq!(recent[0].subtitle.as_deref(), Some("2 seasons"));
    assert_eq!(recent[1].subtitle.as_deref(), Some("Film, 2021"));
    assert_eq!(
        recent[1].own_image(),
        Some("/api/v1/media/catalog/films/picture/5?kind=poster&width=320")
    );
    // One without a picture has none, and keeps its name.
    assert_eq!(
        (recent[2].title.as_str(), recent[2].own_image()),
        ("Bare", None)
    );
    // Only a library with more than its row leads to all of it.
    assert_eq!(names(sets[3].2), ["A Series"]);
    let all = sets[4].2.last().unwrap();
    assert_eq!(all.title, "See all");
    assert_eq!(all.subtitle.as_deref(), Some("in Films"));
    assert_eq!(
        all.target,
        Some(Target::MediaLibrary {
            source: "films".into(),
            library: "1".into(),
            offset: None,
        })
    );
}

#[tokio::test]
async fn before_anyone_starts_the_newest_is_large_and_the_rest_also_arrived() {
    let i18n = I18n::load().unwrap();
    let asker = person("vi", Role::Viewer);
    let tx = texts(&i18n, Lang::Pt, &asker);
    let fresh = Server {
        fresh: true,
        ..server("films")
    };
    let (_, screen) = house(vec![fresh]).media_home_screen(&tx).await;
    let sets = sets(&screen);
    let hero = &sets[0].2[0];
    assert_eq!(hero.eyebrow.as_deref(), Some("Adicionados recentemente"));
    assert_eq!(hero.subtitle.as_deref(), Some("Série, 2 temporadas"));
    assert_eq!(hero.footer.as_deref(), Some("Ver"));
    assert!(hero.meters.is_empty());
    assert_eq!(sets[1].0, "Também chegaram");
    assert_eq!(names(sets[1].2), ["Kilometre 94", "Bare"]);
}

#[tokio::test]
async fn a_source_that_fails_is_one_quiet_line_without_its_address() {
    let i18n = I18n::load().unwrap();
    let asker = person("vi", Role::Viewer);
    let tx = texts(&i18n, Lang::En, &asker);
    let down = Server {
        down: true,
        ..server("attic")
    };
    let house = house(vec![down, server("films"), server("cellar")]);
    let (_, screen) = house.media_home_screen(&tx).await;
    let Block::Notice { text, code, .. } = &screen.blocks[1] else {
        panic!("a line about the source: {:?}", screen.blocks[1]);
    };
    assert_eq!((text.as_str(), code), ("The attic did not answer.", &None));
    // Two sources with a row of the same name each say whose it is.
    let sets = sets(&screen);
    assert!(sets.iter().any(|(title, ..)| *title == "Films · The films"));
    assert!(sets
        .iter()
        .any(|(title, ..)| *title == "Films · The cellar"));

    let (place, title) = house.media_title_screen(&tx, "attic", "5").await;
    assert_eq!(place, MediaPlace::Silent);
    let (place, library) = house.media_library_screen(&tx, "attic", "1", 0).await;
    assert_eq!(place, MediaPlace::Silent);
    let drawn = serde_json::to_string(&(screen, title, library)).unwrap();
    assert!(!drawn.contains("192.0.2.9"), "{drawn}");
    assert!(!drawn.contains("hidden"), "{drawn}");
}

#[tokio::test]
async fn a_house_without_a_catalogue_says_so_and_only_the_lab_reads_what_to_add() {
    let i18n = I18n::load().unwrap();
    for (role, hint) in [(Role::Viewer, true), (Role::Member, false)] {
        let asker = person("ana", role);
        let tx = texts(&i18n, Lang::En, &asker);
        let lab = Arc::new(house(Vec::new()));
        let subject = Principal {
            name: "ana".into(),
            role,
        };
        let view = lab.viewed(&lab.visible_to(&Subject::person(&subject)));
        assert!(!view.has_titles(&asker));
        let (place, screen) = view.media_home_screen(&tx).await;
        assert_eq!(place, MediaPlace::Shown);
        let [Block::Notice { text, code, .. }] = screen.blocks.as_slice() else {
            panic!("one sentence: {:?}", screen.blocks);
        };
        assert!(text.starts_with("There are no films or series here yet."));
        assert_eq!(code.is_some(), hint);
    }
}

#[tokio::test]
async fn a_library_goes_on_a_page_at_a_time() {
    let i18n = I18n::load().unwrap();
    let asker = person("vi", Role::Viewer);
    let tx = texts(&i18n, Lang::En, &asker);
    let house = house(vec![server("films")]);
    let (place, screen) = house.media_library_screen(&tx, "films", "1", 0).await;
    assert_eq!((place, screen.title.as_str()), (MediaPlace::Shown, "Films"));
    let (_, style, cards) = sets(&screen)[0];
    assert_eq!(style, CardStyle::Poster);
    assert_eq!(names(cards), ["Kilometre 94", "More"]);
    assert_eq!(
        cards[1].target,
        Some(Target::MediaLibrary {
            source: "films".into(),
            library: "1".into(),
            offset: Some(60),
        })
    );
    let (_, last) = house.media_library_screen(&tx, "films", "1", 60).await;
    assert_eq!(names(sets(&last)[0].2), ["Kilometre 94"]);
    for library in ["7", "../1", ""] {
        let (place, _) = house.media_library_screen(&tx, "films", library, 0).await;
        assert_eq!(place, MediaPlace::Unknown, "{library}");
    }
}

#[tokio::test]
async fn a_film_says_what_it_is_and_the_point_reached() {
    let i18n = I18n::load().unwrap();
    let asker = person("vi", Role::Viewer);
    let tx = texts(&i18n, Lang::En, &asker);
    let house = house(vec![server("films")]);
    let (_, screen) = house.media_title_screen(&tx, "films", "5").await;
    assert_eq!(screen.blocks.len(), 1);
    let (_, style, cards) = sets(&screen)[0];
    assert_eq!(style, CardStyle::Feature);
    let head = &cards[0];
    assert_eq!(head.title, "Kilometre 94");
    assert_eq!(head.eyebrow.as_deref(), Some("Film, 2021, 1h 30m"));
    assert_eq!(head.lines, ["A road that ends early."]);
    assert_eq!(head.meters[0].label, "Stopped at 1:12:00, 18 min left");
    assert_eq!((&head.target, &head.footer), (&None, &None));
    assert_eq!(
        head.own_image(),
        Some("/api/v1/media/catalog/films/picture/5?kind=backdrop&width=1280")
    );
    for item in ["404", "../5", "5?a=b", &"5".repeat(65)] {
        let (place, _) = house.media_title_screen(&tx, "films", item).await;
        assert_eq!(place, MediaPlace::Unknown, "{item}");
    }
}

#[tokio::test]
async fn a_series_leads_to_the_next_episode_its_seasons_and_their_episodes() {
    let i18n = I18n::load().unwrap();
    let asker = person("vi", Role::Viewer);
    let tx = texts(&i18n, Lang::En, &asker);
    let house = house(vec![server("films")]);
    let (_, screen) = house.media_title_screen(&tx, "films", "800").await;
    let found = sets(&screen);
    assert_eq!(
        found[0].2[0].eyebrow.as_deref(),
        Some("Series, 2 seasons, 2024")
    );
    assert_eq!(found[1].0, "Up next");
    assert_eq!(found[1].2[0].title, "S2 E2 · Part 2");
    assert_eq!(
        found[1].2[0].subtitle.as_deref(),
        Some("48 min, 23 min left")
    );
    assert_eq!(found[1].2[0].target, leads_to("films", "812"));
    assert_eq!(found[2].0, "Seasons");
    let seasons: Vec<_> = found[2]
        .2
        .iter()
        .map(|card| card.subtitle.as_deref().unwrap())
        .collect();
    assert_eq!(seasons, ["Season 1, watched", "Season 2, 2 to watch"]);
    assert_eq!(found[2].2[1].target, leads_to("films", "802"));

    let (_, screen) = house.media_title_screen(&tx, "films", "802").await;
    assert_eq!(screen.title, "A Series");
    let found = sets(&screen);
    assert_eq!(found[0].2[0].title, "Season 2");
    assert_eq!(found[0].2[0].eyebrow.as_deref(), Some("1 of 3 watched"));
    // The others, without this one.
    assert_eq!(found[2].0, "Other seasons");
    assert_eq!(found[2].2.len(), 1);
    let rows = screen
        .blocks
        .iter()
        .find_map(|block| match block {
            Block::Table { rows, .. } => Some(rows),
            _ => None,
        })
        .expect("the episodes");
    assert_eq!(
        rows[1],
        [
            Cell::text("2"),
            Cell::Open {
                text: "Part 2".into(),
                target: leads_to("films", "812").unwrap(),
            },
            Cell::text("48 min"),
            Cell::text("Stopped at 25:12"),
        ]
    );
    assert_eq!(rows[0][3], Cell::text("Watched"));
    assert_eq!(rows[2][3], Cell::Empty);
}

#[tokio::test]
async fn an_episode_goes_on_to_the_ones_after_it_and_to_its_season() {
    let i18n = I18n::load().unwrap();
    let asker = person("vi", Role::Viewer);
    let tx = texts(&i18n, Lang::Pt, &asker);
    let house = house(vec![server("films")]);
    let (_, screen) = house.media_title_screen(&tx, "films", "812").await;
    assert_eq!(screen.title, "A Series");
    let found = sets(&screen);
    let head = &found[0].2[0];
    assert_eq!(
        head.eyebrow.as_deref(),
        Some("Temporada 2, episódio 2, 48 min")
    );
    assert_eq!(head.meters[0].label, "Parou em 25:12, faltam 23 min");
    assert_eq!(found[1].0, "A seguir");
    assert_eq!(names(found[1].2), ["3. Part 3", "Ver a temporada 2"]);
    assert_eq!(found[1].2[1].target, leads_to("films", "802"));
    assert_eq!(found[2].0, "Temporadas");
    // The last one of its season has nothing after it, and its seasons.
    let (_, screen) = house.media_title_screen(&tx, "films", "813").await;
    let found = sets(&screen);
    assert_eq!((found.len(), found[1].0), (2, "Temporadas"));
    // Without its series there is still the way to it.
    let (place, screen) = house.media_title_screen(&tx, "films", "900").await;
    assert_eq!(place, MediaPlace::Shown);
    assert_eq!(sets(&screen)[1].2[0].target, leads_to("films", "404"));
}

#[tokio::test]
async fn a_member_opens_the_places_of_a_source_in_their_view_and_of_no_other() {
    let i18n = I18n::load().unwrap();
    let lab = house(vec![server("films"), server("private")]);
    let rules: AccessPolicy = toml::from_str(
        "[services.films]\npeople = { ana = \"read\" }\n\
         [services.private]\npeople = { bo = \"read\" }\n",
    )
    .unwrap();
    let lab = Arc::new(lab.with_access(rules));
    let ana = person("ana", Role::Member);
    let tx = texts(&i18n, Lang::En, &ana);
    // The lab itself is nobody's to read as a member.
    assert!(!lab.has_titles(&ana));
    let (place, _) = lab.media_home_screen(&tx).await;
    assert_eq!(place, MediaPlace::Refused);
    let (place, _) = lab.media_title_screen(&tx, "films", "5").await;
    assert_eq!(place, MediaPlace::Refused);

    let subject = Subject::person(ana.principal().unwrap());
    let view = lab.viewed(&lab.visible_to(&subject));
    assert!(view.has_titles(&ana));
    let (place, screen) = view.media_home_screen(&tx).await;
    assert_eq!(place, MediaPlace::Shown);
    let drawn = serde_json::to_string(&screen).unwrap();
    assert!(
        drawn.contains("films") && !drawn.contains("private"),
        "{drawn}"
    );
    let (place, _) = view.media_title_screen(&tx, "films", "5").await;
    assert_eq!(place, MediaPlace::Shown);
    // One of another person answers as one there never was.
    let theirs = view.media_title_screen(&tx, "private", "5").await;
    assert_eq!(theirs.0, MediaPlace::Unknown);
    assert_eq!(theirs, view.media_title_screen(&tx, "absent", "5").await);
    let theirs = view.media_library_screen(&tx, "private", "1", 0).await;
    assert_eq!(
        theirs,
        view.media_library_screen(&tx, "absent", "1", 0).await
    );
}
