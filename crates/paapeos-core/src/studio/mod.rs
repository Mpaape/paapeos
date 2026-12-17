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

pub mod images;
pub mod photos;
pub mod videos;

/// The id of the declared section that shows the Studio.
pub const SECTION: &str = "studio";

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
}

impl StudioSettings {
    /// Checks every rule that needs no file and no service.
    ///
    /// # Errors
    ///
    /// A sentence that names the key at fault.
    pub fn validate(&self) -> Result<(), String> {
        self.images.validate()?;
        self.videos.validate()
    }
}
