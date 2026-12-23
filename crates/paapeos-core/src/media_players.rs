//! The devices that can play for a media source, and what to open on each
//! kind of device to become one.

use serde::{Deserialize, Serialize};

/// A device with an application of the media source that takes commands.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Player {
    /// Identifier within its source, stable for one installed application.
    pub id: String,
    /// The name the device gave itself.
    pub name: String,
    /// The application's own name, as its source reports it.
    pub product: String,
    /// The kind of device, as a platform slug of [`PLATFORMS`], when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub platform: Option<String>,
    /// Whether it accepts being told what to play.
    pub controllable: bool,
}

/// The application of a media source on one kind of device.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlayerApp {
    /// A platform slug of [`PLATFORMS`].
    pub platform: String,
    /// The identifier the platform opens the application by.
    pub id: String,
}

/// The platform slugs a player or an application is described with.
pub const PLATFORMS: [&str; 5] = ["tizen", "android-tv", "android", "webos", "desktop"];
