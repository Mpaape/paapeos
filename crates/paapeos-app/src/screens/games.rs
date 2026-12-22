//! The game libraries' screens (ADR 26, ADR 50): how many games on how
//! many platforms first, then the platforms and the newest games; and what
//! a search found. A game is a poster, with its cover when the library holds
//! one, and leads to the game's page in its library.

use super::Texts;
use paapeos_core::games::{cover_path, Game, GameBrowse, GameQuery, GamesView};
use paapeos_core::model::{Health, Module};
use paapeos_core::presentation::format;
use paapeos_core::presentation::ui::{Block, Card, CardStyle, Cell, Column, Fact, Screen};
use paapeos_core::Section;

/// What to add to the configuration for a library.
pub const GAMES_HINT: &str = "[[services]]\nid = \"games\"\nadapter = \"romm\"\nurl = \"http://192.0.2.31:8080\"\ntoken_file = \"/run/secrets/paapeos/romm\"   # a client API token with platforms.read and roms.read";

/// The poster of a game of the library `service`.
fn poster(service: &str, game: &Game, subtitle: Option<String>) -> Card {
    Card {
        title: game.name.clone(),
        eyebrow: (!game.platform.is_empty()).then(|| game.platform.clone()),
        subtitle,
        url: game.url.clone(),
        // A server older than covers does not say which library it is.
        image: (game.has_cover && !service.is_empty()).then(|| cover_path(service, game.id)),
        ..Card::default()
    }
}

/// The libraries' blocks, without the screen around them.
#[must_use]
pub fn games_blocks(tx: &Texts, view: &GamesView) -> Vec<Block> {
    let title = tx.t("games.title");
    if view.libraries.is_empty() {
        return vec![tx.not_configured(title, GAMES_HINT.to_string())];
    }
    let mut blocks = Vec::new();
    for entry in &view.libraries {
        let library = match &entry.library {
            Section::Ready(library) => library,
            Section::NotConfigured => continue,
            Section::Failed(failure) => {
                blocks.push(tx.failed(entry.name.clone(), failure));
                continue;
            }
        };
        blocks.push(Block::Hero {
            eyebrow: entry.name.clone(),
            headline: tx.count("games.count", library.games),
            health: Health::Up,
            facts: vec![
                Fact {
                    value: library.platforms.len().to_string(),
                    label: tx.t("games.platforms"),
                },
                Fact {
                    value: format::bytes(tx.lang, library.bytes()),
                    label: tx.t("games.size"),
                },
            ],
        });
        if library.platforms.is_empty() {
            blocks.push(tx.empty(tx.t("games.platforms_title")));
            continue;
        }
        blocks.push(Block::Table {
            title: tx.t("games.platforms_title"),
            note: None,
            columns: vec![
                Column::text(tx.t("games.col.platform")),
                Column::number(tx.t("games.col.games")),
                Column::number(tx.t("games.size")),
            ],
            rows: library
                .platforms
                .iter()
                .map(|platform| {
                    vec![
                        Cell::text(platform.name.clone()),
                        Cell::text(platform.games.to_string()),
                        Cell::text(format::bytes(tx.lang, platform.bytes)),
                    ]
                })
                .collect(),
        });
        if !library.recent.is_empty() {
            blocks.push(Block::Cards {
                title: tx.t("games.recent"),
                style: CardStyle::Poster,
                cards: library
                    .recent
                    .iter()
                    .map(|game| {
                        let added = game.added.as_deref().map(format::timestamp);
                        poster(&entry.id, game, added)
                    })
                    .collect(),
            });
        }
    }
    blocks
}

/// The libraries as a screen (`GET /api/v1/games/ui`).
#[must_use]
pub fn games(tx: &Texts, view: &GamesView) -> Screen {
    Screen {
        module: Module::Apps,
        title: tx.t("games.title"),
        blocks: games_blocks(tx, view),
    }
}

/// What a search found, the posters of each library's page (`GET
/// /api/v1/games/library/ui`).
#[must_use]
pub fn games_library(tx: &Texts, view: &GameBrowse, query: &GameQuery) -> Screen {
    let title = tx.t("games.library");
    let mut blocks = Vec::new();
    if view.libraries.is_empty() {
        blocks.push(tx.not_configured(title.clone(), GAMES_HINT.to_string()));
    }
    for library in &view.libraries {
        let page = match &library.page {
            Section::Ready(page) => page,
            Section::NotConfigured => continue,
            Section::Failed(failure) => {
                blocks.push(tx.failed(library.name.clone(), failure));
                continue;
            }
        };
        let mut note = vec![tx.count("games.found", page.total)];
        if let Some(next) = page.next_offset {
            note.push(tx.t("games.more").replace("{offset}", &next.to_string()));
        }
        // The library is read with one token, so its favourites are too.
        if query.favourites {
            note.push(tx.t("games.favourites_note"));
        }
        blocks.push(Block::Hero {
            eyebrow: library.name.clone(),
            headline: note.join(" "),
            health: Health::Up,
            facts: Vec::new(),
        });
        if page.games.is_empty() {
            continue;
        }
        blocks.push(Block::Cards {
            title: String::new(),
            style: CardStyle::Poster,
            cards: page
                .games
                .iter()
                .map(|game| {
                    let size = format::bytes(tx.lang, game.bytes);
                    poster(&library.id, game, Some(size))
                })
                .collect(),
        });
    }
    Screen {
        module: Module::Apps,
        title,
        blocks,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use paapeos_core::games::{Game, GamePage, Library, LibraryEntry, LibraryPage, Platform};
    use paapeos_core::presentation::i18n::{I18n, Lang};

    #[test]
    fn a_library_leads_with_its_count() {
        let i18n = I18n::load().unwrap();
        let tx = Texts {
            i18n: &i18n,
            lang: Lang::En,
            site: "lab",
            adapters: &[],
            caller: None,
            asker: &paapeos_core::people::NOBODY,
        };
        assert!(matches!(
            &games_blocks(&tx, &GamesView::default())[0],
            Block::Notice { code: Some(code), .. } if code.contains("romm")
        ));
        let view = GamesView {
            libraries: vec![LibraryEntry {
                id: "games".into(),
                name: "RomM".into(),
                library: Section::Ready(Library {
                    platforms: vec![Platform {
                        id: 1,
                        name: "Game Boy".into(),
                        slug: "gb".into(),
                        games: 3,
                        bytes: 1024,
                    }],
                    games: 3,
                    recent: Vec::new(),
                }),
            }],
        };
        let blocks = games_blocks(&tx, &view);
        assert!(matches!(&blocks[0], Block::Hero { headline, .. } if headline == "3 games"));
        assert_eq!(blocks.len(), 2);
    }

    #[test]
    fn a_search_shows_posters_and_says_whose_favourites() {
        let i18n = I18n::load().unwrap();
        let tx = Texts {
            i18n: &i18n,
            lang: Lang::En,
            site: "lab",
            adapters: &[],
            caller: None,
            asker: &paapeos_core::people::NOBODY,
        };
        let view = GameBrowse {
            libraries: vec![LibraryPage {
                id: "romm".into(),
                name: "RomM".into(),
                page: Section::Ready(GamePage {
                    games: vec![Game {
                        id: 7,
                        name: "Tetris".into(),
                        platform: "Game Boy".into(),
                        bytes: 32,
                        added: None,
                        platform_slug: Some("gb".into()),
                        favourite: Some(true),
                        playable: None,
                        url: Some("http://romm.example.org/rom/7".into()),
                        has_cover: true,
                    }],
                    total: 2,
                    offset: 0,
                    next_offset: Some(1),
                }),
            }],
        };
        let query = GameQuery {
            favourites: true,
            ..GameQuery::default()
        };
        let screen = games_library(&tx, &view, &query);
        let [Block::Hero { headline: note, .. }, Block::Cards { style, cards, .. }] =
            screen.blocks.as_slice()
        else {
            panic!("a count and its posters: {screen:?}");
        };
        assert!(note.contains("2 games found"), "{note}");
        assert!(note.contains("offset 1"), "{note}");
        assert!(note.contains("account that owns"), "{note}");
        assert_eq!(*style, CardStyle::Poster);
        assert_eq!(
            cards[0].url.as_deref(),
            Some("http://romm.example.org/rom/7")
        );
        assert_eq!(cards[0].eyebrow.as_deref(), Some("Game Boy"));
        assert_eq!(cards[0].own_image(), Some("/api/v1/games/romm/7/cover"));
    }
}
