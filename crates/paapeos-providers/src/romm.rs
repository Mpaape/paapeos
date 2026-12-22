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
//!
//! A search is one page of the same list by name, with `search_term`,
//! `platform_ids`, `favorite`, `playable`, `limit` and `offset` (ADR 50). The
//! platform's id is looked up by its `slug` first. A game is played on its
//! own page, `<url>/rom/{id}`, whose Play button picks the player.

use crate::http::{base, json_capped, secret};
use async_trait::async_trait;
use paapeos_core::apps::is_web_url;
use paapeos_core::games::{Game, GameLibrary, GamePage, GameQuery, Library, Platform, RECENT};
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

/// Reads a page of `GET /api/roms` from the server at `url`: the games and
/// the total.
///
/// # Errors
///
/// [`ProviderError::Invalid`] when the body has no `items`.
pub fn parse_roms(url: &str, body: &Value) -> ProviderResult<(Vec<Game>, u64)> {
    let items = body.get("items").and_then(Value::as_array).ok_or_else(|| {
        ProviderError::Invalid(format!("{PROVIDER}: unexpected response, no items"))
    })?;
    let games = items
        .iter()
        .filter_map(|item| {
            let id = item.get("id")?.as_u64()?;
            Some(Game {
                id,
                name: text(item, "name").or_else(|| text(item, "fs_name"))?,
                platform: text(item, "platform_display_name").unwrap_or_default(),
                bytes: number(item, "fs_size_bytes"),
                added: text(item, "created_at"),
                platform_slug: text(item, "platform_slug"),
                favourite: None,
                playable: None,
                // Never an address that carries a login.
                url: Some(format!("{}/rom/{id}", base(url))).filter(|url| is_web_url(url)),
                has_cover: text(item, "path_cover_small").is_some(),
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
        let (recent, total) = parse_roms(&self.url, &roms)?;
        Ok(Library {
            games: total,
            platforms,
            recent,
        })
    }

    async fn browse(&self, query: &GameQuery) -> ProviderResult<GamePage> {
        let token = secret(&self.token_file, "client API token").await?;
        let limit = query.page();
        let mut asked: Vec<(&str, String)> = vec![
            ("limit", limit.to_string()),
            ("offset", query.offset.to_string()),
            ("order_by", "name".to_string()),
            ("order_dir", "asc".to_string()),
            ("with_char_index", "false".to_string()),
            ("with_provider_metadata", "false".to_string()),
        ];
        if let Some(search) = &query.search {
            asked.push(("search_term", search.clone()));
        }
        if query.favourites {
            asked.push(("favorite", "true".to_string()));
        }
        if query.playable {
            asked.push(("playable", "true".to_string()));
        }
        if let Some(slug) = &query.platform {
            let platforms = self
                .client
                .get(format!("{}/api/platforms", self.url))
                .bearer_auth(&token);
            let platforms = parse_platforms(&json_capped(platforms, PROVIDER, MAX_BODY).await?)?;
            let Some(platform) = platforms
                .iter()
                .find(|platform| platform.slug.eq_ignore_ascii_case(slug))
            else {
                // No such platform holds a game: nothing to ask for.
                return Ok(GamePage {
                    offset: query.offset,
                    ..GamePage::default()
                });
            };
            asked.push(("platform_ids", platform.id.to_string()));
        }
        let roms = self
            .client
            .get(format!("{}/api/roms", self.url))
            .query(&asked)
            .bearer_auth(&token);
        let body = json_capped(roms, PROVIDER, MAX_BODY).await?;
        let (mut games, total) = parse_roms(&self.url, &body)?;
        games.truncate(limit);
        for game in &mut games {
            // Only what the library was asked is known.
            game.favourite = query.favourites.then_some(true);
            game.playable = query.playable.then_some(true);
        }
        // Counted as the library sent them, so a game left out above is not
        // asked for again.
        let sent = body
            .get("items")
            .and_then(Value::as_array)
            .map_or(0, |items| items.len().min(limit));
        let next = query.offset.saturating_add(sent);
        Ok(GamePage {
            games,
            total,
            offset: query.offset,
            next_offset: (sent > 0 && (next as u64) < total).then_some(next),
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
        let (games, total) = parse_roms(
            "http://romm.example.org/",
            &json!({
                "items": [
                    {"id": 7, "name": null, "fs_name": "Chrono Trigger (USA).sfc",
                     "platform_display_name": "Super Nintendo", "fs_size_bytes": 4194304,
                     "created_at": "2026-12-01T10:00:00Z"}
                ],
                "total": 42, "limit": 10, "offset": 0
            }),
        )
        .unwrap();
        assert_eq!(total, 42);
        assert_eq!(games[0].name, "Chrono Trigger (USA).sfc");
        assert!(parse_roms("http://romm.example.org", &json!([])).is_err());
        assert!(parse_platforms(&json!({"detail": "no"})).is_err());
    }

    #[test]
    fn a_game_says_where_it_is_played() {
        let (games, _) = parse_roms(
            "http://romm.example.org/",
            &json!({
                "items": [
                    {"id": 7, "name": "Chrono Trigger", "fs_name": "Chrono Trigger (USA).sfc",
                     "platform_id": 1, "platform_slug": "snes", "platform_display_name": "Super Nintendo",
                     "fs_size_bytes": 4194304, "created_at": "2026-12-01T10:00:00Z",
                     "path_cover_small": "/assets/romm/resources/roms/1/7/cover/small.png",
                     "missing_from_fs": false},
                    {"id": 8, "name": "Tetris", "platform_display_name": "Game Boy",
                     "path_cover_small": ""}
                ],
                "total": 2, "limit": 30, "offset": 0
            }),
        )
        .unwrap();
        assert_eq!(
            games[0].url.as_deref(),
            Some("http://romm.example.org/rom/7")
        );
        assert_eq!(games[0].platform_slug.as_deref(), Some("snes"));
        assert!(games[0].has_cover);
        assert!(!games[1].has_cover);
        // Nothing the library did not say.
        assert_eq!((games[0].favourite, games[0].playable), (None, None));
        assert_eq!(games[1].platform_slug, None);
        // A login in the server's address is not handed to who reads.
        let body = json!({"items": [{"id": 7, "name": "Tetris"}], "total": 1});
        let (games, _) = parse_roms("http://user:secret@romm.example.org", &body).unwrap();
        assert_eq!(games[0].url, None);
    }

    const PLATFORMS: &str =
        r#"[{"id": 4, "slug": "gba", "display_name": "Game Boy Advance", "rom_count": 3}]"#;
    const PAGE_OF_ONE: &str = r#"{"items": [{"id": 9, "name": "Metroid Fusion", "platform_slug": "gba"}], "total": 3, "limit": 1, "offset": 1}"#;

    #[tokio::test]
    async fn a_search_is_one_page_of_what_was_asked() {
        let fake = crate::fake::Fake::start(vec![
            ("GET /api/platforms", crate::fake::Reply::json(PLATFORMS)),
            ("GET /api/roms", crate::fake::Reply::json(PAGE_OF_ONE)),
        ])
        .await;
        let romm = Romm::new(crate::fake::client(), &fake.url, None, fake.token("rmm_x"));
        let page = romm
            .browse(&GameQuery {
                platform: Some("GBA".into()),
                favourites: true,
                offset: 1,
                limit: Some(1),
                ..GameQuery::default()
            })
            .await
            .unwrap();
        assert_eq!((page.total, page.offset, page.next_offset), (3, 1, Some(2)));
        assert_eq!(page.games[0].favourite, Some(true));
        assert_eq!(page.games[0].playable, None);
        assert_eq!(fake.seen(), ["/api/platforms", "/api/roms"]);

        // A platform the library does not hold asks for no game.
        let none = romm
            .browse(&GameQuery {
                platform: Some("n64".into()),
                ..GameQuery::default()
            })
            .await
            .unwrap();
        assert_eq!(
            (none.total, none.games.len(), none.next_offset),
            (0, 0, None)
        );
        assert_eq!(fake.seen().len(), 3);
    }

    #[tokio::test]
    async fn a_failed_search_is_typed() {
        let routes = || {
            vec![(
                "GET /api/roms",
                crate::fake::Reply::json(r#"{"items": [], "total": 0}"#),
            )]
        };
        crate::fake::check_failures(routes, 0, MAX_BODY, |client, url, token| async move {
            Romm::new(client, &url, None, token)
                .browse(&GameQuery::default())
                .await
        })
        .await;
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
