//! The Studio's screens (ADR 29): one main thing first, details after it.

use super::Texts;
use paapeos_core::model::{Health, Module};
use paapeos_core::presentation::format;
use paapeos_core::presentation::ui::{Block, Cell, Column, Fact, Screen, Tone};
use paapeos_core::studio::images::{ImageJob, ImagesView, JobState};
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

/// What to add to the configuration for an image generator.
pub const IMAGES_HINT: &str = "[[services]]\nid = \"comfy\"\nadapter = \"comfyui\"\nurl = \"http://192.0.2.42:8188\"   # no authentication of its own: keep it reachable only by paapeOS\n\n[[studio.images.workflows]]\nid = \"portrait\"\nname = \"Portrait\"\nfile = \"/etc/paapeos/workflows/portrait.json\"   # exported in API format\nslots = { prompt = \"/6/inputs/text\", seed = \"/3/inputs/seed\" }";

fn job_state(tx: &Texts, state: JobState) -> Cell {
    let health = match state {
        JobState::Succeeded => Health::Up,
        JobState::Failed => Health::Down,
        JobState::Running | JobState::Queued => Health::Degraded,
        _ => Health::Unknown,
    };
    Cell::Status {
        health,
        label: tx.t(&format!("studio.images.state.{}", state.slug())),
    }
}

/// A time in milliseconds since 1970, as people read it.
fn at_ms(ms: Option<u64>) -> Cell {
    ms.map_or(Cell::Empty, |ms| {
        Cell::text(format::timestamp(&paapeos_core::model::time::rfc3339(
            ms / 1000,
        )))
    })
}

fn jobs_table(tx: &Texts, title: String, jobs: &[ImageJob]) -> Block {
    Block::Table {
        title,
        note: None,
        columns: vec![
            Column::text(tx.t("studio.images.col.state")),
            Column::text(tx.t("studio.images.col.workflow")),
            Column::text(tx.t("studio.images.col.by")),
            Column::text(tx.t("studio.images.col.finished")),
            Column::number(tx.t("studio.images.col.images")),
            Column::text(tx.t("studio.images.col.job")),
        ],
        rows: jobs
            .iter()
            .map(|job| {
                let state = match (job.state, job.position, &job.error) {
                    (JobState::Queued, Some(position), _) => Cell::Status {
                        health: Health::Degraded,
                        label: tx
                            .t("studio.images.queued_at")
                            .replace("{position}", &position.to_string()),
                    },
                    (JobState::Failed, _, Some(error)) => Cell::Warning {
                        text: format!("{}: {error}", tx.t("studio.images.state.failed")),
                    },
                    (state, _, _) => job_state(tx, state),
                };
                vec![
                    state,
                    Cell::optional(job.tag.as_ref().map(|tag| tag.workflow.as_str())),
                    Cell::optional(job.tag.as_ref().map(|tag| tag.by.as_str())),
                    at_ms(job.finished_ms),
                    Cell::text(job.images.to_string()),
                    Cell::code(job.id.clone()),
                ]
            })
            .collect(),
    }
}

/// The image generators: what is being made first, then the jobs and the
/// workflows.
#[must_use]
pub fn images_blocks(tx: &Texts, view: &ImagesView) -> Vec<Block> {
    let title = tx.t("studio.images.title");
    if view.generators.is_empty() {
        return vec![tx.not_configured(title, IMAGES_HINT.to_string())];
    }
    let mut blocks = Vec::new();
    let jobs: Vec<&ImageJob> = view
        .generators
        .iter()
        .filter_map(|generator| match &generator.jobs {
            Section::Ready(jobs) => Some(jobs),
            _ => None,
        })
        .flatten()
        .collect();
    let running = jobs
        .iter()
        .filter(|job| job.state == JobState::Running)
        .count() as u64;
    let waiting = jobs
        .iter()
        .filter(|job| job.state == JobState::Queued)
        .count() as u64;
    blocks.push(Block::Hero {
        eyebrow: title.clone(),
        headline: if running + waiting == 0 {
            tx.t("studio.images.idle")
        } else {
            tx.count("studio.images.making", running + waiting)
        },
        health: if running + waiting == 0 {
            Health::Up
        } else {
            Health::Degraded
        },
        facts: vec![
            Fact {
                value: running.to_string(),
                label: tx.t("studio.images.running"),
            },
            Fact {
                value: waiting.to_string(),
                label: tx.t("studio.images.waiting"),
            },
            Fact {
                value: view.workflows.len().to_string(),
                label: tx.t("studio.images.workflows"),
            },
        ],
    });
    for generator in &view.generators {
        match &generator.jobs {
            Section::Ready(jobs) if jobs.is_empty() => {
                blocks.push(tx.empty(generator.name.clone()))
            }
            Section::Ready(jobs) => blocks.push(jobs_table(tx, generator.name.clone(), jobs)),
            Section::NotConfigured => {}
            Section::Failed(failure) => blocks.push(tx.failed(generator.name.clone(), failure)),
        }
    }
    if view.workflows.is_empty() {
        blocks.push(Block::Notice {
            title: tx.t("studio.images.workflows_title"),
            tone: Tone::NotConfigured,
            text: tx.t("studio.images.no_workflows"),
            detail: None,
            code: Some(IMAGES_HINT.to_string()),
        });
    } else {
        blocks.push(Block::Table {
            title: tx.t("studio.images.workflows_title"),
            note: Some(tx.t("studio.images.no_filter")),
            columns: vec![
                Column::text(tx.t("studio.images.col.workflow")),
                Column::text(tx.t("studio.images.col.generator")),
                Column::text(tx.t("studio.images.col.takes")),
            ],
            rows: view
                .workflows
                .iter()
                .map(|workflow| {
                    vec![
                        Cell::text(workflow.name.clone()),
                        Cell::code(workflow.service.clone()),
                        Cell::Tags {
                            tags: workflow.takes.clone(),
                        },
                    ]
                })
                .collect(),
        });
    }
    blocks
}

/// The image generators as a screen (`GET /api/v1/studio/images/ui`).
#[must_use]
pub fn images(tx: &Texts, view: &ImagesView) -> Screen {
    screen(tx.t("studio.images.title"), images_blocks(tx, view))
}

/// Everything the Studio's first screen is drawn from.
#[derive(Debug, Clone, Default)]
pub struct StudioView {
    /// The reader's own photos.
    pub photos: PhotosView,
    /// The image generators.
    pub images: ImagesView,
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
        facts: Vec::new(),
    }];
    if !view.images.generators.is_empty() {
        let making = view
            .images
            .generators
            .iter()
            .filter_map(|generator| match &generator.jobs {
                Section::Ready(jobs) => Some(
                    jobs.iter()
                        .filter(|job| matches!(job.state, JobState::Running | JobState::Queued))
                        .count() as u64,
                ),
                _ => None,
            })
            .sum::<u64>();
        facts.push(Fact {
            value: making.to_string(),
            label: tx.t("studio.images.making_fact"),
        });
    }
    if let Some(Block::Hero { facts: hero, .. }) = blocks.first_mut() {
        *hero = facts;
    }
    blocks.extend(photos_blocks(tx, &view.photos));
    blocks.extend(images_blocks(tx, &view.images));
    blocks
}

#[cfg(test)]
mod tests;
