//! One person's photo library on an Immich server (ADR 29), read only.
//!
//! Written from Immich's OpenAPI specification, version 3.4.3,
//! and tried against 4.0.1
//! (`open-api/immich-openapi-specs.json`, the source of
//! <https://api.immich.app/>). The key is the person's own API key, sent as
//! `x-api-key`, with the permissions `user.read`, `asset.read`,
//! `asset.view`, `asset.statistics` and `album.read`.
//!
//! Privacy, kept here and not only in the use case:
//!
//! - Searches also return what a partner shares with the person, and an
//!   asset can be read when it is in a shared album; this adapter keeps only
//!   what the key's own user owns (`ownerId` against `GET /api/users/me`),
//!   and serves a thumbnail only of such an asset.
//! - It never asks for EXIF data or people (`withExif` and `withPeople` are
//!   `false`), and reads no location, face or person field of an answer.
//! - It logs nothing, and its errors name the product and the HTTP status,
//!   never a value of the library.

use crate::http::{base, capped_body, expect, secret, status_error};
use async_trait::async_trait;
use paapeos_core::ports::{ProviderError, ProviderResult};
use paapeos_core::studio::photos::{
    valid_id, Album, MediaKind, Photo, PhotoCounts, PhotoLibrary, Thumbnail, ALBUMS_MAX,
    THUMBNAIL_MAX, THUMBNAIL_TYPES,
};
use reqwest::{Client, RequestBuilder};
use serde_json::{json, Value};
use std::path::PathBuf;
use tokio::sync::OnceCell;

/// What errors name.
const PRODUCT: &str = "immich";
/// The largest JSON answer read, in bytes.
const ANSWER_MAX: usize = 8 * 1024 * 1024;
/// The fewest items asked for in one page of a search, and the most pages
/// read: a partner's items come mixed with the person's own.
const PAGE: usize = 100;
const PAGES: u32 = 10;
const METADATA: &str = "/api/search/metadata";
const SMART: &str = "/api/search/smart";

/// A [`PhotoLibrary`] on an Immich server, with one person's API key.
pub struct Immich {
    client: Client,
    url: String,
    key_file: PathBuf,
    /// The key's own user id, asked once.
    owner: OnceCell<String>,
}

impl Immich {
    /// The library at `url`, read with the API key in `key_file` (read on
    /// every request, so a rotated key is picked up).
    #[must_use]
    pub fn new(client: Client, url: &str, key_file: PathBuf) -> Immich {
        Immich {
            client,
            url: base(url),
            key_file,
            owner: OnceCell::new(),
        }
    }

    async fn keyed(&self, request: RequestBuilder) -> ProviderResult<RequestBuilder> {
        let key = secret(&self.key_file, "immich API key").await?;
        Ok(request.header("x-api-key", key))
    }

    async fn send(&self, request: RequestBuilder) -> ProviderResult<reqwest::Response> {
        let response = self.keyed(request).await?.send().await.map_err(|error| {
            let message = format!("{PRODUCT}: the server could not be reached");
            if error.is_timeout() {
                ProviderError::Timeout(message)
            } else {
                ProviderError::Unreachable(message)
            }
        })?;
        if !response.status().is_success() {
            return Err(status_error(PRODUCT, response.status().as_u16()));
        }
        Ok(response)
    }

    async fn json(&self, request: RequestBuilder) -> ProviderResult<Value> {
        let body = capped_body(self.send(request).await?, PRODUCT, ANSWER_MAX).await?;
        serde_json::from_slice(&body)
            .map_err(|_| ProviderError::Invalid(format!("{PRODUCT}: the answer is not JSON")))
    }

    /// The key's own user id (`GET /api/users/me`).
    async fn owner(&self) -> ProviderResult<&str> {
        self.owner
            .get_or_try_init(|| async {
                let me = self
                    .json(self.client.get(format!("{}/api/users/me", self.url)))
                    .await?;
                me.get("id")
                    .and_then(Value::as_str)
                    .filter(|id| valid_id(id))
                    .map(str::to_string)
                    .ok_or_else(|| {
                        ProviderError::Invalid(format!("{PRODUCT}: the answer has no user id"))
                    })
            })
            .await
            .map(String::as_str)
    }

    /// The first `limit` items a search finds that the key's user owns, from
    /// its first `answer` on. A page may be all of a partner, so the next ones
    /// are read, up to [`PAGES`].
    async fn owned(
        &self,
        path: &str,
        mut body: Value,
        mut answer: Value,
        limit: usize,
    ) -> ProviderResult<Vec<Photo>> {
        let owner = self.owner().await?;
        let mut photos = Vec::new();
        for page in 2..=PAGES + 1 {
            let items = expect(answer.pointer("/assets/items"), PRODUCT, "asset")?;
            photos.extend(
                items
                    .iter()
                    .filter(|item| item.get("ownerId").and_then(Value::as_str) == Some(owner))
                    .filter_map(parse_asset),
            );
            let more = answer
                .pointer("/assets/nextPage")
                .is_some_and(|next| !next.is_null());
            if photos.len() >= limit || !more || page > PAGES {
                break;
            }
            body["page"] = json!(page);
            answer = self.search_page(path, &body).await?;
        }
        photos.truncate(limit);
        Ok(photos)
    }

    async fn search_page(&self, path: &str, body: &Value) -> ProviderResult<Value> {
        self.json(self.client.post(format!("{}{path}", self.url)).json(body))
            .await
    }

    async fn metadata(&self, limit: usize, name: Option<&str>) -> ProviderResult<Vec<Photo>> {
        let body = search_body(limit, name);
        let answer = self.search_page(METADATA, &body).await?;
        self.owned(METADATA, body, answer, limit).await
    }
}

#[async_trait]
impl PhotoLibrary for Immich {
    /// `GET /api/assets/statistics`: the user's own items only, by the
    /// specification.
    async fn counts(&self) -> ProviderResult<PhotoCounts> {
        let stats = self
            .json(
                self.client
                    .get(format!("{}/api/assets/statistics", self.url))
                    .query(&[("isTrashed", "false")]),
            )
            .await?;
        let number = |field: &str| {
            stats.get(field).and_then(Value::as_u64).ok_or_else(|| {
                ProviderError::Invalid(format!("{PRODUCT}: the statistics have no {field}"))
            })
        };
        Ok(PhotoCounts {
            photos: number("images")?,
            videos: number("videos")?,
        })
    }

    /// `POST /api/search/metadata`, newest first, on the timeline, without
    /// EXIF data or people; partners' items are dropped.
    async fn recent(&self, limit: usize) -> ProviderResult<Vec<Photo>> {
        self.metadata(limit, None).await
    }

    /// `GET /api/albums?isOwned=true` (3.x; an older server ignores the
    /// parameter and lists the user's own albums). Albums another user
    /// shares are dropped by their owner too.
    async fn albums(&self) -> ProviderResult<Vec<Album>> {
        let answer = self
            .json(
                self.client
                    .get(format!("{}/api/albums", self.url))
                    .query(&[("isOwned", "true")]),
            )
            .await?;
        let owner = self.owner().await?;
        let list = answer.as_array().ok_or_else(|| {
            ProviderError::Invalid(format!("{PRODUCT}: unexpected response, no album list"))
        })?;
        let mut albums: Vec<Album> = list
            .iter()
            .filter(|album| album_owner(album).is_none_or(|id| id == owner))
            .filter_map(parse_album)
            .collect();
        albums.sort_by(|a, b| b.updated.cmp(&a.updated));
        albums.truncate(ALBUMS_MAX);
        Ok(albums)
    }

    /// `POST /api/search/smart` (needs the server's machine learning); when
    /// the server answers that smart search is off (400), the file name is
    /// searched instead with `POST /api/search/metadata`.
    async fn search(&self, query: &str, limit: usize) -> ProviderResult<Vec<Photo>> {
        let body = json!({ "query": query, "size": page_size(limit), "withExif": false });
        let smart = self
            .keyed(self.client.post(format!("{}{SMART}", self.url)).json(&body))
            .await?
            .send()
            .await;
        match smart {
            Ok(response) if response.status().is_success() => {
                let answer = capped_body(response, PRODUCT, ANSWER_MAX).await?;
                let answer = serde_json::from_slice(&answer).map_err(|_| {
                    ProviderError::Invalid(format!("{PRODUCT}: the answer is not JSON"))
                })?;
                self.owned(SMART, body, answer, limit).await
            }
            Ok(response) if response.status().as_u16() == 400 => {
                self.metadata(limit, Some(query)).await
            }
            Ok(response) => Err(status_error(PRODUCT, response.status().as_u16())),
            Err(_) => Err(ProviderError::Unreachable(format!(
                "{PRODUCT}: the server could not be reached"
            ))),
        }
    }

    /// `GET /api/assets/{id}` to check its owner, then
    /// `GET /api/assets/{id}/thumbnail?size=thumbnail`.
    async fn thumbnail(&self, id: &str) -> ProviderResult<Thumbnail> {
        if !valid_id(id) {
            return Err(ProviderError::NotFound(format!("{PRODUCT}: no such item")));
        }
        let owner = self.owner().await?.to_string();
        let asset = self
            .json(self.client.get(format!("{}/api/assets/{id}", self.url)))
            .await?;
        if asset.get("ownerId").and_then(Value::as_str) != Some(owner.as_str()) {
            // Another person's, shared or a partner's: as if it did not exist.
            return Err(ProviderError::NotFound(format!("{PRODUCT}: no such item")));
        }
        let response = self
            .send(
                self.client
                    .get(format!("{}/api/assets/{id}/thumbnail", self.url))
                    .query(&[("size", "thumbnail")]),
            )
            .await?;
        let content_type = response
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .map(|value| {
                value
                    .split(';')
                    .next()
                    .unwrap_or_default()
                    .trim()
                    .to_ascii_lowercase()
            })
            .unwrap_or_default();
        if !THUMBNAIL_TYPES.contains(&content_type.as_str()) {
            return Err(ProviderError::Invalid(format!(
                "{PRODUCT}: the thumbnail is not an image"
            )));
        }
        let bytes = capped_body(response, PRODUCT, THUMBNAIL_MAX).await?;
        Ok(Thumbnail {
            content_type,
            bytes,
        })
    }
}

/// How many items one page of a search asks for.
fn page_size(limit: usize) -> usize {
    limit.clamp(PAGE, 1000)
}

/// The body of a metadata search: newest first, on the timeline, nothing
/// about places or people, optionally by file name.
fn search_body(limit: usize, file_name: Option<&str>) -> Value {
    let mut body = json!({
        "size": page_size(limit),
        "order": "desc",
        "visibility": "timeline",
        "withExif": false,
        "withPeople": false,
    });
    if let Some(name) = file_name {
        body["originalFileName"] = json!(name);
    }
    body
}

/// One asset of an answer, without anything about places or people; `None`
/// when it has no usable id.
#[must_use]
pub fn parse_asset(item: &Value) -> Option<Photo> {
    let id = item
        .get("id")
        .and_then(Value::as_str)
        .filter(|id| valid_id(id))?;
    let kind = match item.get("type").and_then(Value::as_str) {
        Some("IMAGE") => MediaKind::Photo,
        Some("VIDEO") => MediaKind::Video,
        _ => MediaKind::Other,
    };
    // 3.x says milliseconds as a number; 1.x and 2.x a "H:MM:SS.ffffff" text.
    let duration_ms = match item.get("duration") {
        Some(Value::Number(ms)) => ms.as_u64(),
        Some(Value::String(text)) => clock_ms(text),
        _ => None,
    }
    .filter(|ms| *ms > 0);
    Some(Photo {
        id: id.to_string(),
        kind,
        name: item
            .get("originalFileName")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .chars()
            .filter(|c| !c.is_control())
            .take(255)
            .collect(),
        taken: item
            .get("localDateTime")
            .or_else(|| item.get("fileCreatedAt"))
            .and_then(Value::as_str)
            .map(str::to_string),
        favorite: item
            .get("isFavorite")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        duration_ms: if kind == MediaKind::Video {
            duration_ms
        } else {
            None
        },
    })
}

/// `H:MM:SS.ffffff` in milliseconds.
fn clock_ms(text: &str) -> Option<u64> {
    let mut parts = text.split(':');
    let hours: u64 = parts.next()?.parse().ok()?;
    let minutes: u64 = parts.next()?.parse().ok()?;
    let seconds: f64 = parts.next()?.parse().ok()?;
    if parts.next().is_some() || !(0.0..60.0).contains(&seconds) {
        return None;
    }
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let ms = (seconds * 1000.0).round() as u64;
    Some(hours * 3_600_000 + minutes * 60_000 + ms)
}

/// The owner of an album: `ownerId` before 3.0, the `owner` entry of
/// `albumUsers` from 3.0 on.
fn album_owner(album: &Value) -> Option<&str> {
    album.get("ownerId").and_then(Value::as_str).or_else(|| {
        album
            .get("albumUsers")
            .and_then(Value::as_array)?
            .iter()
            .find(|user| user.get("role").and_then(Value::as_str) == Some("owner"))?
            .pointer("/user/id")
            .and_then(Value::as_str)
    })
}

/// One album, without its users.
#[must_use]
pub fn parse_album(album: &Value) -> Option<Album> {
    let id = album
        .get("id")
        .and_then(Value::as_str)
        .filter(|id| valid_id(id))?;
    Some(Album {
        id: id.to_string(),
        name: album
            .get("albumName")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .chars()
            .filter(|c| !c.is_control())
            .take(255)
            .collect(),
        items: album.get("assetCount").and_then(Value::as_u64).unwrap_or(0),
        cover: album
            .get("albumThumbnailAssetId")
            .and_then(Value::as_str)
            .filter(|id| valid_id(id))
            .map(str::to_string),
        updated: album
            .get("updatedAt")
            .and_then(Value::as_str)
            .map(str::to_string),
    })
}

#[cfg(test)]
mod tests;
