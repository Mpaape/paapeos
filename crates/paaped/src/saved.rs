//! The settings changed from paapeOS (ADR 30, ADR 44) over the configuration
//! file: which of them run, at the start of the server and as `--check` sees
//! it, and where `--check` reads them.

use crate::settings::Settings;
use crate::{local, studio_settings};
use paapeos_core::sections::SectionCatalog;
use paapeos_core::settings::{merge, named_in_file, settle, Overlay, Settled, Version};
use paapeos_providers::http::HttpSettings;
use paapeos_providers::registry;
use paapeos_store::StateSettings;
use paapeos_web::ServerSettings;

/// Reads and checks a merged configuration as the file alone is, and the
/// parts that are built live too.
pub(crate) fn checked(merged: &toml::Table, http: &HttpSettings) -> Result<Settings, String> {
    let settings = Settings::from_table(merged.clone()).map_err(|error| error.to_string())?;
    let (_, services) = registry::build(&settings.config.services, http)?;
    studio_settings(&settings.config, &services)?;
    SectionCatalog::new(settings.config.sections.clone()).map_err(|error| error.to_string())?;
    Ok(settings)
}

/// What a server runs with.
pub(crate) struct InForce {
    /// The file with what fits of the saved settings over it.
    pub settings: Settings,
    /// What of them runs, and what does not fit the file.
    pub settled: Settled,
    /// What to tell whoever keeps the file: the users made in Settings whom
    /// it names.
    pub warnings: Vec<String>,
}

/// Lays `saved` over `file`. What of it does not fit is left out, closed,
/// and never keeps the server from starting.
///
/// # Errors
///
/// When not even who is in the roster can be laid over the file: a server
/// that went on would not know whom it lets in.
pub(crate) fn in_force(
    file: &toml::Table,
    alone: &Settings,
    saved: &Overlay,
) -> Result<InForce, String> {
    if saved.is_empty() {
        return Ok(InForce {
            settings: alone.clone(),
            settled: Settled::default(),
            warnings: Vec::new(),
        });
    }
    let http = &alone.http;
    let settled = settle(file, saved, &|merged| checked(merged, http).map(drop))?;
    let merged = merge(file, &settled.overlay)?;
    let warnings = named_in_file(file, saved, &merged)
        .iter()
        .map(ToString::to_string)
        .collect();
    Ok(InForce {
        settings: checked(&merged, http)?,
        settled,
        warnings,
    })
}

/// What `--check` found of the saved settings.
pub(crate) enum Found {
    /// This configuration keeps none: `[state]` has no path.
    None,
    /// They could not be read, and why.
    Unread(String),
    /// The version saved.
    Version(Box<Version>),
}

/// The settings saved in the server of this configuration: asked of it while
/// it runs, since it alone opens its state, and read in the state otherwise.
/// Nothing is written.
pub(crate) async fn find(state: &StateSettings, server: &ServerSettings) -> Found {
    let Some(path) = &state.path else {
        return Found::None;
    };
    if let Some(version) = local::saved_settings(state, server).await {
        return Found::Version(Box::new(version));
    }
    if !path.exists() {
        return Found::Unread(format!("there is no state at {}", path.display()));
    }
    let bytes = match paapeos_store::peek(path, paapeos_app::settings::CURRENT_KEY) {
        Ok(None) => return Found::Version(Box::new(Version::empty())),
        Ok(Some(bytes)) => bytes,
        Err(error) => return Found::Unread(error.to_string()),
    };
    match serde_json::from_slice(&bytes) {
        Ok(version) => Found::Version(Box::new(version)),
        Err(error) => Found::Unread(error.to_string()),
    }
}
