//! A game library in `RomM`, through its REST API (read for `RomM` 5.5.2,
//! `docs.romm.app/latest/developers/api-reference`, whose interactive
//! reference each server serves at `/api/docs`), with a client API token
//! (`rmm_...`, scopes `platforms.read` and `roms.read`) sent as
//! `Authorization: Bearer`.
//!
//! Two calls: `GET /api/platforms` (each platform's `id`, `slug`,
//! `display_name`, `rom_count` and `fs_size_bytes`) and
//! `GET /api/roms?limit=10&order_by=created_at&order_dir=desc`, a page
//! (`items`, `total`) of the newest games (`id`, `name`, `fs_name`,
//! `platform_display_name`, `fs_size_bytes`, `created_at`).

use crate::http::{base, json_capped, secret};
use async_trait::async_trait;
use paapeos_core::games::{Game, GameLibrary, Library, Platform, RECENT};
use paapeos_core::ports::{ProviderError, ProviderResult};
use reqwest::Client;
use serde_json::Value;
use std::path::PathBuf;

const PROVIDER: &str = "romm";
/// The largest answer read.
const MAX_BODY: usize = 8 * 1024 * 1024;

/// A `RomM` server.
pub struct Romm {
    client: Client,
    url: String,
    name: String,
    token_file: PathBuf,
}

impl Romm {
    /// A server at `url`, asked with the client API token in `token_file`.
    #[must_use]
    pub fn new(client: Client, url: &str, name: Option<&str>, token_file: PathBuf) -> Romm {
        Romm {
            client,
            url: base(url),
            name: name.unwrap_or("Games").to_string(),
            token_file,
        }
    }
}

fn text(value: &Value, key: &str) -> Option<String> {
    value
        .get(key)
        .and_then(Value::as_str)
        .filter(|text| !text.trim().is_empty())
        .map(str::to_string)
}

fn number(value: &Value, key: &str) -> u64 {
    value.get(key).and_then(Value::as_u64).unwrap_or(0)
}

/// Reads `GET /api/platforms`: the platforms with games, most first.
///
/// # Errors
///
/// [`ProviderError::Invalid`] when the body is not a list.
pub fn parse_platforms(body: &Value) -> ProviderResult<Vec<Platform>> {
    let items = body.as_array().ok_or_else(|| {
        ProviderError::Invalid(format!("{PROVIDER}: unexpected response, no platform list"))
    })?;
    let mut platforms: Vec<Platform> = items
        .iter()
        .filter_map(|item| {
            let slug = text(item, "slug").unwrap_or_default();
            Some(Platform {
                id: item.get("id")?.as_u64()?,
                name: text(item, "display_name")
                    .or_else(|| text(item, "custom_name"))
                    .or_else(|| text(item, "name"))
                    .unwrap_or_else(|| slug.clone()),
                slug,
                games: number(item, "rom_count"),
                bytes: number(item, "fs_size_bytes"),
            })
        })
        .filter(|platform| platform.games > 0)
        .collect();
    platforms.sort_by(|a, b| b.games.cmp(&a.games).then_with(|| a.name.cmp(&b.name)));
    Ok(platforms)
}

/// Reads a page of `GET /api/roms`: the games and the total.
///
/// # Errors
///
/// [`ProviderError::Invalid`] when the body has no `items`.
pub fn parse_roms(body: &Value) -> ProviderResult<(Vec<Game>, u64)> {
    let items = body.get("items").and_then(Value::as_array).ok_or_else(|| {
        ProviderError::Invalid(format!("{PROVIDER}: unexpected response, no items"))
    })?;
    let games = items
        .iter()
        .filter_map(|item| {
            Some(Game {
                id: item.get("id")?.as_u64()?,
                name: text(item, "name").or_else(|| text(item, "fs_name"))?,
                platform: text(item, "platform_display_name").unwrap_or_default(),
                bytes: number(item, "fs_size_bytes"),
                added: text(item, "created_at"),
            })
        })
        .collect();
    Ok((games, number(body, "total")))
}

#[async_trait]
impl GameLibrary for Romm {
    fn name(&self) -> String {
        self.name.clone()
    }

    async fn library(&self) -> ProviderResult<Library> {
        let token = secret(&self.token_file, "client API token").await?;
        let platforms = self
            .client
            .get(format!("{}/api/platforms", self.url))
            .bearer_auth(&token);
        let roms = self
            .client
            .get(format!(
                "{}/api/roms?limit={RECENT}&offset=0&order_by=created_at&order_dir=desc&with_char_index=false&with_provider_metadata=false",
                self.url
            ))
            .bearer_auth(&token);
        let (platforms, roms) = futures::try_join!(
            json_capped(platforms, PROVIDER, MAX_BODY),
            json_capped(roms, PROVIDER, MAX_BODY),
        )?;
        let platforms = parse_platforms(&platforms)?;
        let (recent, total) = parse_roms(&roms)?;
        Ok(Library {
            games: total,
            platforms,
            recent,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn reads_platforms_and_the_newest_games() {
        let platforms = parse_platforms(&json!([
            {"id": 1, "slug": "snes", "name": "Super Nintendo Entertainment System",
             "custom_name": null, "display_name": "Super Nintendo", "rom_count": 12, "fs_size_bytes": 4096},
            {"id": 2, "slug": "gba", "name": "Game Boy Advance", "display_name": "Game Boy Advance",
             "rom_count": 30, "fs_size_bytes": 900},
            {"id": 3, "slug": "n64", "name": "Nintendo 64", "rom_count": 0, "fs_size_bytes": 0}
        ]))
        .unwrap();
        assert_eq!(platforms.len(), 2);
        assert_eq!(platforms[0].slug, "gba");
        assert_eq!(platforms[1].name, "Super Nintendo");
        let (games, total) = parse_roms(&json!({
            "items": [
                {"id": 7, "name": null, "fs_name": "Chrono Trigger (USA).sfc",
                 "platform_display_name": "Super Nintendo", "fs_size_bytes": 4194304,
                 "created_at": "2026-12-01T10:00:00Z"}
            ],
            "total": 42, "limit": 10, "offset": 0
        }))
        .unwrap();
        assert_eq!(total, 42);
        assert_eq!(games[0].name, "Chrono Trigger (USA).sfc");
        assert!(parse_roms(&json!([])).is_err());
        assert!(parse_platforms(&json!({"detail": "no"})).is_err());
    }

    #[tokio::test]
    async fn failures_are_typed() {
        let routes = || {
            vec![
                (
                    "GET /api/platforms",
                    crate::fake::Reply::json(
                        r#"[{"id": 1, "slug": "gba", "display_name": "Game Boy Advance", "rom_count": 3}]"#,
                    ),
                ),
                (
                    "GET /api/roms",
                    crate::fake::Reply::json(r#"{"items": [], "total": 3}"#),
                ),
            ]
        };
        crate::fake::check_failures(routes, 1, MAX_BODY, |client, url, token| async move {
            Romm::new(client, &url, None, token).library().await
        })
        .await;
    }
}
