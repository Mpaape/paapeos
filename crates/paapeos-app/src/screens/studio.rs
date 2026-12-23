//! The Studio's screens (ADR 29): one main thing first, details after it.

use super::Texts;
use paapeos_core::model::{Health, Module};
use paapeos_core::pool::TaskState;
use paapeos_core::presentation::format;
use paapeos_core::presentation::i18n::TextKey;
use paapeos_core::presentation::ui::{Block, Cell, Column, Fact, Screen, Tone};
use paapeos_core::presentation::ui::{Card, CardStyle, Status, Target};
use paapeos_core::studio::games::GamesView;
use paapeos_core::studio::images::{ImageJob, ImagesView, JobState};
use paapeos_core::studio::photos::{MediaKind, PhotoSearch, PhotosView};
use paapeos_core::studio::StudioPart;
use paapeos_core::studio::{PoolJob, VideosView};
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

/// What to add to the configuration for video jobs.
pub const VIDEOS_HINT: &str = "[pool]\nenabled = true\n\n[pool.profiles.studio]\nimages = [\"docker.io/jrottenberg/ffmpeg:9.1-ubuntu2404\"]\nrunners = [\"container\"]\n\n[studio.videos]\nimage = \"docker.io/jrottenberg/ffmpeg:9.1-ubuntu2404\"   # its entry point is ffmpeg\nprofile = \"studio\"\n\n[[studio.videos.presets]]\nid = \"web-720\"\nname = \"Web, 720p\"\nkind = \"transcode\"\nvideo = \"h264\"\nquality = 23\nmax_height = 720\naudio = \"aac\"\ncontainer = \"mp4\"";

/// Whether a pool job is still on its way.
fn active(state: TaskState) -> bool {
    !state.is_final() && state != TaskState::AttemptUncertain
}

/// A table of a part's pool jobs: each opens the pool's own task page.
fn pool_jobs_table(tx: &Texts, title: String, jobs: &[PoolJob]) -> Block {
    Block::Table {
        title,
        note: Some(tx.t("studio.jobs.note")),
        columns: vec![
            Column::text(tx.t("studio.jobs.col.job")),
            Column::text(tx.t("studio.jobs.col.state")),
            Column::text(tx.t("studio.jobs.col.by")),
            Column::text(tx.t("studio.jobs.col.submitted")),
            Column::text(tx.t("studio.jobs.col.result")),
        ],
        rows: jobs
            .iter()
            .flat_map(|job| {
                let mut label = tx.t(&format!("pool.task.{}", job.state.slug()));
                if let Some(progress) = &job.progress {
                    label = match progress.percent() {
                        Some(percent) => format!("{label} · {percent}%"),
                        None => format!("{label} · {}", clock(progress.done_ms)),
                    };
                }
                let state = match (&job.reason, job.state) {
                    (Some(reason), TaskState::Failed | TaskState::AttemptsExhausted) => {
                        Cell::Warning {
                            text: format!("{label}: {reason}"),
                        }
                    }
                    _ => Cell::Status {
                        health: super::pool::task_health(job.state),
                        label,
                    },
                };
                // One link a cell: a job that left several files takes a
                // row for each, its own columns said once.
                let mut results: Vec<Cell> = job
                    .artifacts
                    .iter()
                    .map(|artifact| {
                        let text = format!(
                            "{} ({})",
                            artifact.name,
                            format::bytes(tx.lang, artifact.bytes)
                        );
                        super::pool::artifact_cell(job.task, artifact, text)
                    })
                    .collect();
                if results.is_empty() {
                    results.push(Cell::optional(job.waiting.as_deref()));
                }
                let mut results = results.into_iter();
                let first = vec![
                    Cell::Open {
                        text: format!("#{} {}", job.task, job.name),
                        target: Target::Task { task: job.task },
                    },
                    state,
                    Cell::text(job.submitted_by.clone()),
                    Cell::text(format::timestamp(&job.submitted_at)),
                    results.next().unwrap_or(Cell::Empty),
                ];
                let more = results.map(|result| {
                    let mut row = vec![Cell::Empty; 4];
                    row.push(result);
                    row
                });
                std::iter::once(first).chain(more).collect::<Vec<_>>()
            })
            .collect(),
    }
}

/// Video jobs: what is converting first, then the jobs and the presets.
#[must_use]
pub fn videos_blocks(tx: &Texts, view: &VideosView) -> Vec<Block> {
    let title = tx.t("studio.videos.title");
    if !view.configured || !view.pool {
        return vec![tx.not_configured(title, VIDEOS_HINT.to_string())];
    }
    let jobs = match &view.jobs {
        Section::Ready(jobs) => jobs.as_slice(),
        Section::NotConfigured => return vec![tx.not_configured(title, VIDEOS_HINT.to_string())],
        Section::Failed(failure) => return vec![tx.failed(title, failure)],
    };
    let running = jobs
        .iter()
        .filter(|job| job.state == TaskState::Running)
        .count() as u64;
    let waiting = jobs.iter().filter(|job| active(job.state)).count() as u64 - running;
    let mut blocks = vec![Block::Hero {
        eyebrow: title.clone(),
        headline: if running + waiting == 0 {
            tx.t("studio.videos.idle")
        } else {
            tx.count("studio.videos.working", running + waiting)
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
                value: view.presets.len().to_string(),
                label: tx.t("studio.videos.presets"),
            },
        ],
    }];
    if jobs.is_empty() {
        blocks.push(tx.empty(tx.t("studio.videos.jobs")));
    } else {
        blocks.push(pool_jobs_table(tx, tx.t("studio.videos.jobs"), jobs));
    }
    blocks.push(Block::Table {
        title: tx.t("studio.videos.presets_title"),
        note: Some(tx.t("studio.videos.presets_note")),
        columns: vec![
            Column::text(tx.t("studio.videos.col.preset")),
            Column::text(tx.t("studio.videos.col.kind")),
        ],
        rows: view
            .presets
            .iter()
            .map(|preset| {
                vec![
                    Cell::text(preset.name.clone()),
                    Cell::text(tx.t(match preset.kind {
                        paapeos_core::studio::videos::JobKind::Transcode => {
                            "studio.videos.kind.transcode"
                        }
                        paapeos_core::studio::videos::JobKind::Cut => "studio.videos.kind.cut",
                        paapeos_core::studio::videos::JobKind::Thumbnail => {
                            "studio.videos.kind.thumbnail"
                        }
                    })),
                ]
            })
            .collect(),
    });
    blocks
}

/// Video jobs as a screen (`GET /api/v1/studio/videos/ui`).
#[must_use]
pub fn videos(tx: &Texts, view: &VideosView) -> Screen {
    screen(tx.t("studio.videos.title"), videos_blocks(tx, view))
}

/// What to add to the configuration for game builds.
pub const GAMES_HINT: &str = "[pool]\nenabled = true\n\n[pool.profiles.studio]\nimages = [\"docker.io/barichello/godot-ci:4.8\"]\nrunners = [\"container\"]\n\n[studio.games]\nprofile = \"studio\"\n\n[[studio.games.engines]]\nid = \"godot-4\"\nname = \"Godot 4.8\"\nimage = \"docker.io/barichello/godot-ci:4.8\"\nprogram = \"godot\"\nargs = [\"--headless\", \"--path\", \"{project}\", \"--export-release\", \"{preset}\", \"{output}\"]\n\n[[studio.games.projects]]\nid = \"space-rocks\"\nname = \"Space Rocks\"\nengine = \"godot-4\"\nrepository = \"https://git.example.org/games/space-rocks.git\"\nexports = [{ preset = \"Linux\", file = \"space-rocks.x86_64\" }]";

/// Game projects: how the last builds went first, then each project.
#[must_use]
pub fn games_blocks(tx: &Texts, view: &GamesView) -> Vec<Block> {
    let title = tx.t("studio.games.title");
    if !view.configured || !view.pool {
        return vec![tx.not_configured(title, GAMES_HINT.to_string())];
    }
    if let Section::Failed(failure) = &view.builds {
        return vec![tx.failed(title, failure)];
    }
    let all: Vec<&PoolJob> = view.projects.iter().flat_map(|p| p.builds.iter()).collect();
    let building = all.iter().filter(|job| active(job.state)).count() as u64;
    let failed = view
        .projects
        .iter()
        .filter(|project| {
            project.builds.first().is_some_and(|last| {
                matches!(last.state, TaskState::Failed | TaskState::AttemptsExhausted)
            })
        })
        .count() as u64;
    let mut blocks = vec![Block::Hero {
        eyebrow: title,
        headline: if building > 0 {
            tx.count("studio.games.building", building)
        } else if failed > 0 {
            tx.count("studio.games.failed", failed)
        } else {
            tx.t("studio.games.idle")
        },
        health: if failed > 0 {
            Health::Down
        } else if building > 0 {
            Health::Degraded
        } else {
            Health::Up
        },
        facts: vec![
            Fact {
                value: view.projects.len().to_string(),
                label: tx.t("studio.games.projects"),
            },
            Fact {
                value: building.to_string(),
                label: tx.t("studio.games.building_fact"),
            },
        ],
    }];
    for project in &view.projects {
        let title = format!("{} · {}", project.name, project.engine);
        if project.builds.is_empty() {
            blocks.push(Block::Notice {
                title,
                tone: Tone::Empty,
                text: tx.t("studio.games.no_builds"),
                detail: Some(format!(
                    "{}: {}",
                    tx.t("studio.games.exports"),
                    project.exports.join(", ")
                )),
                code: Some(format!(
                    "paapeos studio build {} --export {:?} --commit <full commit id>",
                    project.id,
                    project.exports.first().map_or("", String::as_str)
                )),
            });
        } else {
            blocks.push(pool_jobs_table(tx, title, &project.builds));
        }
    }
    blocks
}

/// Game projects as a screen (`GET /api/v1/studio/games/ui`).
#[must_use]
pub fn games(tx: &Texts, view: &GamesView) -> Screen {
    screen(tx.t("studio.games.title"), games_blocks(tx, view))
}

/// Everything the Studio's first screen is drawn from.
#[derive(Debug, Clone, Default)]
pub struct StudioView {
    /// The reader's own photos.
    pub photos: PhotosView,
    /// The image generators.
    pub images: ImagesView,
    /// The video jobs, when the part is configured.
    pub videos: Option<VideosView>,
    /// The game projects, when the part is configured.
    pub games: Option<GamesView>,
}

/// One part's card on the Studio's first screen: its main line, taken
/// from the first block of its own screen, and the way to its details.
fn part_card(tx: &Texts, part: StudioPart, blocks: &[Block]) -> Card {
    let (subtitle, health) = match blocks.first() {
        Some(Block::Hero {
            headline, health, ..
        }) => (headline.clone(), *health),
        Some(Block::Notice {
            tone: Tone::NotConfigured,
            ..
        }) => (tx.t("state.not_configured"), Health::Unknown),
        Some(Block::Notice {
            tone: Tone::Failed, ..
        }) => (tx.t("state.failed"), Health::Down),
        Some(Block::Notice { text, .. }) => (text.clone(), Health::Unknown),
        _ => (String::new(), Health::Unknown),
    };
    Card {
        title: tx.t(&format!("studio.{}.title", part.slug())),
        subtitle: (!subtitle.is_empty()).then_some(subtitle),
        status: (health != Health::Unknown).then(|| Status {
            health,
            label: tx.t(health.text_key()),
        }),
        target: Some(Target::Studio { part }),
        ..Card::default()
    }
}

/// The Studio's first screen: one hero with a number per part, then one
/// card per part that leads to its details. Calm by design: the tables
/// are on each part's own screen.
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
    let mut working = 0u64;
    for generator in &view.images.generators {
        if let Section::Ready(jobs) = &generator.jobs {
            working += jobs
                .iter()
                .filter(|job| matches!(job.state, JobState::Running | JobState::Queued))
                .count() as u64;
        }
    }
    if let Some(Section::Ready(jobs)) = view.videos.as_ref().map(|videos| &videos.jobs) {
        working += jobs.iter().filter(|job| active(job.state)).count() as u64;
    }
    if let Some(games) = &view.games {
        working += games
            .projects
            .iter()
            .flat_map(|project| project.builds.iter())
            .filter(|job| active(job.state))
            .count() as u64;
    }
    facts.push(Fact {
        value: working.to_string(),
        label: tx.t("studio.working"),
    });
    let parts = [
        (StudioPart::Photos, photos_blocks(tx, &view.photos)),
        (StudioPart::Images, images_blocks(tx, &view.images)),
        (
            StudioPart::Videos,
            view.videos.as_ref().map_or_else(
                || vec![tx.not_configured(String::new(), VIDEOS_HINT.into())],
                |videos| videos_blocks(tx, videos),
            ),
        ),
        (
            StudioPart::Games,
            view.games.as_ref().map_or_else(
                || vec![tx.not_configured(String::new(), GAMES_HINT.into())],
                |games| games_blocks(tx, games),
            ),
        ),
    ];
    vec![
        Block::Hero {
            eyebrow: tx.t("studio.title"),
            headline: if working == 0 {
                tx.t("studio.headline")
            } else {
                tx.count("studio.working_headline", working)
            },
            health: Health::Up,
            facts,
        },
        Block::Cards {
            title: String::new(),
            style: CardStyle::Panel,
            cards: parts
                .iter()
                .map(|(part, blocks)| part_card(tx, *part, blocks))
                .collect(),
        },
    ]
}

/// The screen of one part of the Studio, with its details.
#[must_use]
pub fn part_screen(tx: &Texts, part: StudioPart, view: &StudioView) -> Screen {
    match part {
        StudioPart::Photos => photos(tx, &view.photos),
        StudioPart::Images => images(tx, &view.images),
        StudioPart::Videos => match &view.videos {
            Some(videos) => self::videos(tx, videos),
            None => screen(
                tx.t("studio.videos.title"),
                vec![tx.not_configured(tx.t("studio.videos.title"), VIDEOS_HINT.into())],
            ),
        },
        StudioPart::Games => match &view.games {
            Some(games) => self::games(tx, games),
            None => screen(
                tx.t("studio.games.title"),
                vec![tx.not_configured(tx.t("studio.games.title"), GAMES_HINT.into())],
            ),
        },
        _ => screen(tx.t("studio.title"), Vec::new()),
    }
}

#[cfg(test)]
mod tests;
