//! The Studio's use cases (ADR 29): photos, images, videos and game
//! projects. Each part decides who may see or do what; the web layer, the
//! command line and MCP only pass on who is asking.

pub mod games;
pub mod images;
pub mod jobs;
pub mod photos;
pub mod videos;

use paapeos_core::studio::images::Workflow;

/// What the Studio was configured with, beyond the services it reads:
/// built by the composition root from `[studio]`, files read.
#[derive(Debug, Clone, Default)]
pub struct Studio {
    /// The workflows of `[studio.images]`, loaded and checked.
    pub workflows: Vec<Workflow>,
    /// `[studio.videos]`.
    pub videos: paapeos_core::studio::videos::VideosSettings,
    /// `[studio.games]`.
    pub games: paapeos_core::studio::games::GamesSettings,
}

/// What kind of refusal a Studio action met.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StudioErrorKind {
    /// The caller may not do this.
    Forbidden,
    /// No such thing.
    NotFound,
    /// A parameter breaks a rule.
    Invalid,
    /// The part, or what it needs, is not configured.
    NotConfigured,
    /// Over the action limit.
    TooMany,
    /// The service could not do it, or could not be asked.
    Failed,
    /// Nothing could be recorded, so nothing was done.
    NotAudited,
}

/// Why a Studio action did not happen.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct StudioError {
    /// What kind of refusal.
    pub kind: StudioErrorKind,
    /// A sentence for people.
    pub message: String,
}

impl StudioError {
    /// A refusal of `kind`.
    pub fn new(kind: StudioErrorKind, message: impl Into<String>) -> StudioError {
        StudioError {
            kind,
            message: message.into(),
        }
    }
}

impl std::fmt::Display for StudioError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for StudioError {}

use crate::screens::Texts;
use crate::Service;
use paapeos_core::model::Principal;
use paapeos_core::presentation::ui::{Block, Screen};

impl Service {
    /// The Studio's configuration (ADR 29).
    #[must_use]
    pub fn with_studio(mut self, studio: Studio) -> Service {
        self.studio = studio;
        self
    }

    /// Everything the Studio's screens are drawn from, for `reader`.
    async fn studio_view(&self, reader: Option<&Principal>) -> crate::screens::studio::StudioView {
        let (photos, images, videos, games) = tokio::join!(
            self.photos(reader),
            self.images(),
            self.videos(),
            self.games()
        );
        crate::screens::studio::StudioView {
            photos,
            images,
            videos: (videos.configured || videos.pool).then_some(videos),
            games: (games.configured || games.pool).then_some(games),
        }
    }

    /// The blocks the Studio shows, for `reader` (the caller as a person,
    /// for the parts that are theirs alone): one hero, then a card per
    /// part. A declared section whose id is
    /// [`SECTION`](paapeos_core::studio::SECTION) shows them before its apps.
    pub async fn studio_blocks(&self, tx: &Texts<'_>, reader: Option<&Principal>) -> Vec<Block> {
        crate::screens::studio::studio_blocks(tx, &self.studio_view(reader).await)
    }

    /// The screen of one part of the Studio, with its details.
    pub async fn studio_part_screen(
        &self,
        tx: &Texts<'_>,
        reader: Option<&Principal>,
        part: paapeos_core::studio::StudioPart,
    ) -> Screen {
        use paapeos_core::studio::StudioPart;
        let view = match part {
            // Only what the part needs is read.
            StudioPart::Photos => crate::screens::studio::StudioView {
                photos: self.photos(reader).await,
                ..Default::default()
            },
            _ => self.studio_view(reader).await,
        };
        crate::screens::studio::part_screen(tx, part, &view)
    }

    /// The Studio as a screen (`GET /api/v1/studio/ui`).
    pub async fn studio_screen(&self, tx: &Texts<'_>, reader: Option<&Principal>) -> Screen {
        crate::screens::studio::screen(tx.t("studio.title"), self.studio_blocks(tx, reader).await)
    }
}
