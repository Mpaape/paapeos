//! The Studio's screens (ADR 29): one main thing first, details after it.

use super::Texts;
use paapeos_core::model::{Health, Module};
use paapeos_core::presentation::format;
use paapeos_core::presentation::ui::{Block, Cell, Column, Fact, Screen, Tone};
use paapeos_core::studio::photos::{MediaKind, PhotoSearch, PhotosView};
use paapeos_core::Section;

/// What to add to the configuration for a person's photo library.
pub const PHOTOS_HINT: &str = "[[services]]\nid = \"photos-alice\"\nadapter = \"immich\"\nurl = \"http://192.0.2.41:2283\"\ntoken_file = \"/run/secrets/paapeos/immich-alice\"   # alice's own API key: user.read, asset.read, asset.view, asset.statistics, album.read\n[services.options]\nperson = \"alice\"   # the name alice signs in with";

/// A screen of the Studio (its title, its blocks).
#[must_use]
pub fn screen(title: String, blocks: Vec<Block>) -> Screen {
    Screen {
        module: Module::Apps,
        title,
        blocks,
    }
}

fn kind(tx: &Texts, kind: MediaKind) -> String {
    tx.t(match kind {
        MediaKind::Photo => "studio.photos.kind.photo",
        MediaKind::Video => "studio.photos.kind.video",
        _ => "studio.photos.kind.other",
    })
}

/// A video's length, `1:05`.
fn clock(ms: u64) -> String {
    let seconds = ms / 1000;
    if seconds >= 3600 {
        format!(
            "{}:{:02}:{:02}",
            seconds / 3600,
            seconds / 60 % 60,
            seconds % 60
        )
    } else {
        format!("{}:{:02}", seconds / 60, seconds % 60)
    }
}

/// The caller's photo libraries: how many items first, then the newest
/// and the albums.
#[must_use]
pub fn photos_blocks(tx: &Texts, view: &PhotosView) -> Vec<Block> {
    let title = tx.t("studio.photos.title");
    if !view.configured {
        return vec![tx.not_configured(title, PHOTOS_HINT.to_string())];
    }
    if view.libraries.is_empty() {
        return vec![Block::Notice {
            title,
            tone: Tone::Empty,
            text: tx.t("studio.photos.none_yours"),
            detail: Some(tx.t("studio.photos.none_yours_hint")),
            code: None,
        }];
    }
    let mut blocks = Vec::new();
    for library in &view.libraries {
        match &library.counts {
            Section::Ready(counts) => blocks.push(Block::Hero {
                eyebrow: library.name.clone(),
                headline: tx.count("studio.photos.count", counts.total()),
                health: Health::Up,
                facts: vec![
                    Fact {
                        value: counts.photos.to_string(),
                        label: tx.t("studio.photos.photos"),
                    },
                    Fact {
                        value: counts.videos.to_string(),
                        label: tx.t("studio.photos.videos"),
                    },
                ],
            }),
            Section::NotConfigured => {}
            Section::Failed(failure) => {
                blocks.push(tx.failed(library.name.clone(), failure));
                continue;
            }
        }
        if let Some(block) = tx.extra(
            tx.t("studio.photos.recent"),
            &library.recent,
            |title, items| Block::Table {
                title,
                note: None,
                columns: vec![
                    Column::text(tx.t("studio.photos.col.name")),
                    Column::text(tx.t("studio.photos.col.kind")),
                    Column::text(tx.t("studio.photos.col.taken")),
                ],
                rows: items
                    .iter()
                    .map(|photo| {
                        let mut what = kind(tx, photo.kind);
                        if let Some(ms) = photo.duration_ms {
                            what = format!("{what} · {}", clock(ms));
                        }
                        vec![
                            Cell::text(if photo.favorite {
                                format!("★ {}", photo.name)
                            } else {
                                photo.name.clone()
                            }),
                            Cell::text(what),
                            photo
                                .taken
                                .as_deref()
                                .map_or(Cell::Empty, |at| Cell::text(format::timestamp(at))),
                        ]
                    })
                    .collect(),
            },
        ) {
            blocks.push(block);
        }
        if let Some(block) = tx.extra(
            tx.t("studio.photos.albums"),
            &library.albums,
            |title, albums| Block::Table {
                title,
                note: None,
                columns: vec![
                    Column::text(tx.t("studio.photos.col.album")),
                    Column::number(tx.t("studio.photos.col.items")),
                    Column::text(tx.t("studio.photos.col.updated")),
                ],
                rows: albums
                    .iter()
                    .map(|album| {
                        vec![
                            Cell::text(album.name.clone()),
                            Cell::text(album.items.to_string()),
                            album
                                .updated
                                .as_deref()
                                .map_or(Cell::Empty, |at| Cell::text(format::timestamp(at))),
                        ]
                    })
                    .collect(),
            },
        ) {
            blocks.push(block);
        }
    }
    blocks
}

/// The caller's photos as a screen (`GET /api/v1/studio/photos/ui`).
#[must_use]
pub fn photos(tx: &Texts, view: &PhotosView) -> Screen {
    screen(tx.t("studio.photos.title"), photos_blocks(tx, view))
}

/// What a search found, as a screen.
#[must_use]
pub fn photo_search(tx: &Texts, found: &PhotoSearch) -> Screen {
    let mut blocks = Vec::new();
    for library in &found.libraries {
        match &library.found {
            Section::Ready(items) if items.is_empty() => {
                blocks.push(tx.empty(library.name.clone()))
            }
            Section::Ready(items) => blocks.push(Block::Table {
                title: library.name.clone(),
                note: None,
                columns: vec![
                    Column::text(tx.t("studio.photos.col.name")),
                    Column::text(tx.t("studio.photos.col.kind")),
                    Column::text(tx.t("studio.photos.col.taken")),
                ],
                rows: items
                    .iter()
                    .map(|photo| {
                        vec![
                            Cell::text(photo.name.clone()),
                            Cell::text(kind(tx, photo.kind)),
                            photo
                                .taken
                                .as_deref()
                                .map_or(Cell::Empty, |at| Cell::text(format::timestamp(at))),
                        ]
                    })
                    .collect(),
            }),
            Section::NotConfigured => {}
            Section::Failed(failure) => blocks.push(tx.failed(library.name.clone(), failure)),
        }
    }
    if blocks.is_empty() {
        blocks.push(tx.empty(tx.t("studio.photos.title")));
    }
    screen(
        tx.t("studio.photos.search_title")
            .replace("{query}", &found.query),
        blocks,
    )
}

/// Everything the Studio's first screen is drawn from.
#[derive(Debug, Clone, Default)]
pub struct StudioView {
    /// The reader's own photos.
    pub photos: PhotosView,
}

/// The Studio's first screen: one line per part first, then the parts.
#[must_use]
pub fn studio_blocks(tx: &Texts, view: &StudioView) -> Vec<Block> {
    let mut facts = Vec::new();
    let photos: u64 = view
        .photos
        .libraries
        .iter()
        .filter_map(|library| match &library.counts {
            Section::Ready(counts) => Some(counts.total()),
            _ => None,
        })
        .sum();
    if !view.photos.libraries.is_empty() {
        facts.push(Fact {
            value: photos.to_string(),
            label: tx.t("studio.photos.title"),
        });
    }
    let mut blocks = vec![Block::Hero {
        eyebrow: tx.t("studio.title"),
        headline: tx.t("studio.headline"),
        health: Health::Up,
        facts,
    }];
    blocks.extend(photos_blocks(tx, &view.photos));
    blocks
}

#[cfg(test)]
mod tests;
