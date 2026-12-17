//! The Studio (ADR 29): where a person creates things with the lab's
//! machines. Four parts, each a product-neutral domain with its own port or
//! its own use of the machine pool:
//!
//! - [`photos`]: each person's own photo library, read only and private;
//! - images: generating images from a prompt;
//! - videos: transcoding, cutting and thumbnails, run as pool tasks;
//! - game projects: builds run as pool tasks.
//!
//! A declared section whose id is [`SECTION`] shows the Studio first; the
//! data is reachable from the API, the command line, the terminal interface
//! and MCP whether or not the section is declared.

pub mod games;
pub mod images;
pub mod photos;
pub mod videos;

/// The id of the declared section that shows the Studio.
pub const SECTION: &str = "studio";

/// A part of the Studio, as a place a screen leads to
/// ([`Target::Studio`](crate::presentation::ui::Target::Studio)).
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Hash,
    serde::Serialize,
    serde::Deserialize,
    schemars::JsonSchema,
)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum StudioPart {
    /// The reader's own photos.
    Photos,
    /// Image generation.
    Images,
    /// Video jobs.
    Videos,
    /// Game projects and their builds.
    Games,
    /// A part this build does not know, sent by a newer server.
    #[serde(other)]
    Unknown,
}

impl StudioPart {
    /// Every part, in the order the Studio shows them.
    pub const ALL: [StudioPart; 4] = [
        StudioPart::Photos,
        StudioPart::Images,
        StudioPart::Videos,
        StudioPart::Games,
    ];

    /// Its name in addresses and the API.
    #[must_use]
    pub fn slug(self) -> &'static str {
        match self {
            StudioPart::Photos => "photos",
            StudioPart::Images => "images",
            StudioPart::Videos => "videos",
            StudioPart::Games => "games",
            StudioPart::Unknown => "unknown",
        }
    }

    /// The part of `slug`, when it is one.
    #[must_use]
    pub fn from_slug(slug: &str) -> Option<StudioPart> {
        StudioPart::ALL.into_iter().find(|part| part.slug() == slug)
    }
}

/// `[studio]`: what the Studio offers beyond the services it reads. Empty
/// by default: each part says it is not configured.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub struct StudioSettings {
    /// `[studio.images]`: the workflows people may run.
    #[serde(default)]
    pub images: images::ImagesSettings,
    /// `[studio.videos]`: the image, the profile and the presets of video
    /// jobs.
    #[serde(default)]
    pub videos: videos::VideosSettings,
    /// `[studio.games]`: the engines, the projects and the profile of
    /// builds.
    #[serde(default)]
    pub games: games::GamesSettings,
}

impl StudioSettings {
    /// Checks every rule that needs no file and no service.
    ///
    /// # Errors
    ///
    /// A sentence that names the key at fault.
    pub fn validate(&self) -> Result<(), String> {
        self.images.validate()?;
        self.videos.validate()?;
        self.games.validate()
    }
}

/// A job of the Studio that runs as a task of the machine pool (a video
/// job, a build), as its screens and `GET /api/v1/studio/...` show it.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct PoolJob {
    /// The task, for `GET /api/v1/tasks/{id}` and its log.
    pub task: crate::pool::TaskId,
    /// The task's name.
    pub name: String,
    /// Where it stands.
    pub state: crate::pool::TaskState,
    /// Who started it.
    pub submitted_by: String,
    /// When, as RFC 3339.
    pub submitted_at: String,
    /// Why it ended as it did, or waits for an operator.
    pub reason: Option<String>,
    /// Why it waits in the queue.
    pub waiting: Option<String>,
    /// How far it got, while it runs (video jobs).
    pub progress: Option<videos::Progress>,
    /// What it left: its result.
    pub artifacts: Vec<crate::pool::ArtifactInfo>,
}

/// One preset, as `GET /api/v1/studio/videos` lists it.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct PresetInfo {
    /// Its id.
    pub id: String,
    /// The name people read.
    pub name: String,
    /// What it does.
    pub kind: videos::JobKind,
}

/// `GET /api/v1/studio/videos`.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct VideosView {
    /// Whether `[studio.videos]` has an image, a profile and a preset.
    pub configured: bool,
    /// Whether the machine pool is on.
    pub pool: bool,
    /// The presets.
    pub presets: Vec<PresetInfo>,
    /// The newest jobs, newest first.
    pub jobs: crate::Section<Vec<PoolJob>>,
}
