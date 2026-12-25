//! The Android client of `paapeOS`, using the visual shell and the system `WebView`.

pub mod attempt;
pub mod auth;
pub mod authorities;
pub mod bridge;
pub mod entry;
pub mod gate;
pub mod intent;
pub mod links;
pub mod page;
pub mod place;
pub mod streaming;
pub mod update;
pub mod vault;
pub mod video;

#[cfg(target_os = "android")]
mod installer;
#[cfg(target_os = "android")]
mod runtime;
