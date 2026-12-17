//! The game libraries' screen (ADR 26): how many games on how many
//! platforms first, then the platforms and the newest games.

use super::Texts;
use paapeos_core::games::GamesView;
use paapeos_core::model::{Health, Module};
use paapeos_core::presentation::format;
use paapeos_core::presentation::ui::{Block, Cell, Column, Fact, Screen};
use paapeos_core::Section;

/// What to add to the configuration for a library.
pub const GAMES_HINT: &str = "[[services]]\nid = \"games\"\nadapter = \"romm\"\nurl = \"http://192.0.2.31:8080\"\ntoken_file = \"/run/secrets/paapeos/romm\"   # a client API token with platforms.read and roms.read";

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
            blocks.push(Block::Table {
                title: tx.t("games.recent"),
                note: None,
                columns: vec![
                    Column::text(tx.t("games.col.game")),
                    Column::text(tx.t("games.col.platform")),
                    Column::text(tx.t("games.col.added")),
                ],
                rows: library
                    .recent
                    .iter()
                    .map(|game| {
                        vec![
                            Cell::text(game.name.clone()),
                            Cell::text(game.platform.clone()),
                            Cell::optional(game.added.as_deref()),
                        ]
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

#[cfg(test)]
mod tests {
    use super::*;
    use paapeos_core::games::{Library, LibraryEntry, Platform};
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
}
