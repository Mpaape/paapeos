//! The richer catalogue of a Plex server: what a television draws.
//!
//! - `GET /library/onDeck` and `GET /library/recentlyAdded`: the two shelves.
//! - `GET /library/sections/{library}/all` with `type=1` (films) or `type=2`
//!   (series): a library, never loose episodes.
//! - `GET /library/metadata/{item}` and `…/children`: one title, its seasons
//!   or episodes, and the episode on deck.
//! - `GET /photo/:/transcode`: a picture at a width, sized by the server.
//!
//! A season or an episode carries the ids of its series in public databases,
//! which takes one more read of the series, kept in memory.

use super::{list, numeric_id, parse_total, Plex};
use crate::http::{capped_body, secret, send, text};
use futures::stream::{self, StreamExt};
use paapeos_core::media_catalog::{
    picture_type, Picture, PictureKind, ShelfKind, Title, TitleDetail, TitleIds, TitleKind,
    TitlePage, PICTURE_MAX, PICTURE_WIDTHS,
};
use paapeos_core::ports::{ProviderError, ProviderResult};
use serde_json::Value;
use std::collections::{BTreeSet, HashMap};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

/// How many series are read at the same time for their ids.
const SERIES_AT_ONCE: usize = 8;

/// How long a series that had no id is taken to have none: the server may
/// match it later.
const ASK_AGAIN: Duration = Duration::from_secs(600);

/// The ids of each series already read, by its rating key.
#[derive(Default)]
pub(super) struct SeriesIds(Mutex<HashMap<String, SeriesRead>>);

/// What a series answered, and when.
pub(super) struct SeriesRead {
    ids: TitleIds,
    at: Instant,
}

impl SeriesIds {
    fn known(&self) -> MutexGuard<'_, HashMap<String, SeriesRead>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn keep(&self, series: String, ids: TitleIds) {
        let at = Instant::now();
        self.known().insert(series, SeriesRead { ids, at });
    }
}

fn unavailable() -> ProviderError {
    ProviderError::NotFound("plex: title unavailable".into())
}

impl Plex {
    pub(super) async fn shelf(&self, shelf: ShelfKind, limit: usize) -> ProviderResult<Vec<Title>> {
        let path = match shelf {
            ShelfKind::Continue => "/library/onDeck",
            ShelfKind::Recent => "/library/recentlyAdded",
        };
        // Music and photos are listed there too and are left out below, so
        // more than the shelf holds is asked for.
        let size = limit.saturating_mul(2).to_string();
        let body = self
            .get(
                path,
                &[
                    ("includeGuids", "1"),
                    ("X-Plex-Container-Start", "0"),
                    ("X-Plex-Container-Size", &size),
                ],
            )
            .await?;
        let mut titles: Vec<Title> = list(&body, "Metadata")?
            .iter()
            .filter_map(|entry| title(entry, None))
            .take(limit)
            .collect();
        self.series_ids(&mut titles).await;
        Ok(titles)
    }

    pub(super) async fn titles(
        &self,
        library: &str,
        offset: usize,
        limit: usize,
    ) -> ProviderResult<TitlePage> {
        let section = paapeos_core::ports::MediaProvider::catalog_libraries(self)
            .await?
            .into_iter()
            .find(|section| section.id == library)
            .ok_or_else(|| ProviderError::NotFound("plex: library unavailable".into()))?;
        let (kind, wanted) = if section.kind == "show" {
            ("2", TitleKind::Series)
        } else {
            ("1", TitleKind::Film)
        };
        let offset_text = offset.to_string();
        let limit_text = limit.to_string();
        let body = self
            .get(
                &format!("/library/sections/{}/all", section.id),
                &[
                    ("type", kind),
                    ("includeGuids", "1"),
                    ("X-Plex-Container-Start", &offset_text),
                    ("X-Plex-Container-Size", &limit_text),
                ],
            )
            .await?;
        let metadata = list(&body, "Metadata")?;
        let items = metadata
            .iter()
            .filter_map(|entry| title(entry, Some(&section.id)))
            .filter(|title| title.kind == wanted)
            .collect();
        let next = offset.saturating_add(metadata.len());
        let next_offset = (!metadata.is_empty()
            && parse_total(&body).map_or(metadata.len() == limit, |total| (next as u64) < total))
        .then_some(next);
        Ok(TitlePage { items, next_offset })
    }

    pub(super) async fn detail(&self, item: &str) -> ProviderResult<TitleDetail> {
        let (body, entry) = self
            .metadata(item, &[("includeGuids", "1"), ("includeOnDeck", "1")])
            .await?;
        let library = library_of(&body);
        let mut found = title(&entry, library.as_deref()).ok_or_else(unavailable)?;
        let wanted = match found.kind {
            TitleKind::Series => TitleKind::Season,
            TitleKind::Season => TitleKind::Episode,
            TitleKind::Film | TitleKind::Episode => {
                self.series_ids(std::slice::from_mut(&mut found)).await;
                return Ok(TitleDetail {
                    title: found,
                    next: None,
                    children: Vec::new(),
                });
            }
        };
        if found.kind == TitleKind::Series {
            self.series.keep(found.id.clone(), found.ids.clone());
        }
        let body = self
            .get(&format!("/library/metadata/{}/children", found.id), &[])
            .await?;
        let mut children: Vec<Title> = list(&body, "Metadata")?
            .iter()
            .filter_map(|child| title(child, found.library.as_deref()))
            .filter(|child| child.kind == wanted)
            .collect();
        // One entry under `OnDeck`, or a list of one.
        let mut next = entry
            .pointer("/OnDeck/Metadata")
            .and_then(|deck| deck.as_array().map_or(Some(deck), |deck| deck.first()))
            .and_then(|deck| title(deck, found.library.as_deref()))
            .filter(|next| next.kind == TitleKind::Episode);
        for child in children.iter_mut().chain(next.as_mut()) {
            belongs(child, &found);
        }
        self.series_ids(std::slice::from_mut(&mut found)).await;
        self.series_ids(&mut children).await;
        self.series_ids(next.as_mut_slice()).await;
        Ok(TitleDetail {
            title: found,
            next,
            children,
        })
    }

    pub(super) async fn picture(
        &self,
        item: &str,
        kind: PictureKind,
        width: u32,
    ) -> ProviderResult<Picture> {
        if !PICTURE_WIDTHS.contains(&width) {
            return Err(ProviderError::Unsupported(
                "plex: no picture of that width".into(),
            ));
        }
        let (_, entry) = self.metadata(item, &[]).await?;
        // Only of video: an id may also name a photo of a photo library.
        if title(&entry, None).is_none() {
            return Err(unavailable());
        }
        let path = picture_path(&entry, kind)
            .ok_or_else(|| ProviderError::NotFound("plex: no such picture".into()))?;
        // Posters are upright (2:3); backdrops and stills are wide (16:9).
        let height = match kind {
            PictureKind::Poster => width * 3 / 2,
            PictureKind::Backdrop | PictureKind::Still => width * 9 / 16,
        };
        let token = secret(&self.token_file, "Plex token").await?;
        let request = self
            .client
            .get(format!("{}/photo/:/transcode", self.url))
            .query(&[
                ("url", path.as_str()),
                ("width", &width.to_string()),
                ("height", &height.to_string()),
                ("minSize", "1"),
            ])
            .header("X-Plex-Token", token);
        let response = send(request, "plex").await?;
        let content_type = response
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|header| header.to_str().ok())
            .and_then(picture_type)
            .ok_or_else(|| ProviderError::Invalid("plex: not a picture".into()))?;
        let bytes = capped_body(response, "plex", PICTURE_MAX).await?;
        Ok(Picture {
            content_type: content_type.to_owned(),
            bytes,
        })
    }

    /// The answer about `item` and its entry in it.
    async fn metadata(&self, item: &str, query: &[(&str, &str)]) -> ProviderResult<(Value, Value)> {
        if !numeric_id(item) {
            return Err(unavailable());
        }
        let body = self
            .get(&format!("/library/metadata/{item}"), query)
            .await?;
        let entry = list(&body, "Metadata")?
            .iter()
            .find(|entry| text(entry, "/ratingKey").as_deref() == Some(item))
            .cloned()
            .ok_or_else(unavailable)?;
        Ok((body, entry))
    }

    /// Gives every season and episode the ids of its series, reading each
    /// series not read before once, and one that had none again after
    /// [`ASK_AGAIN`]. A series that cannot be read leaves its ids unknown:
    /// the titles are still worth showing.
    async fn series_ids(&self, titles: &mut [Title]) {
        self.series_ids_after(titles, ASK_AGAIN).await;
    }

    async fn series_ids_after(&self, titles: &mut [Title], ask_again: Duration) {
        let of_a_series =
            |title: &&Title| matches!(title.kind, TitleKind::Season | TitleKind::Episode);
        let unread: BTreeSet<String> = {
            let known = self.series.known();
            titles
                .iter()
                .filter(of_a_series)
                .filter_map(|title| title.series_id.clone())
                .filter(|id| {
                    known.get(id).is_none_or(|read| {
                        read.ids == TitleIds::default() && read.at.elapsed() >= ask_again
                    })
                })
                .collect()
        };
        // Each is kept as it is read: whoever stops waiting for a slow server
        // finds, the next time, what was read until then.
        stream::iter(unread)
            .for_each_concurrent(SERIES_AT_ONCE, |id| async move {
                if let Ok((_, entry)) = self.metadata(&id, &[("includeGuids", "1")]).await {
                    self.series.keep(id, ids(&entry));
                }
            })
            .await;
        let known = self.series.known();
        for title in titles {
            if matches!(title.kind, TitleKind::Season | TitleKind::Episode) {
                title.ids = title
                    .series_id
                    .as_ref()
                    .and_then(|id| known.get(id))
                    .map(|read| read.ids.clone())
                    .unwrap_or_default();
            }
        }
    }
}

/// Fills what a season or an episode listed under `parent` does not repeat.
fn belongs(child: &mut Title, parent: &Title) {
    match parent.kind {
        TitleKind::Series => {
            child.series_id.get_or_insert_with(|| parent.id.clone());
            child.series.get_or_insert_with(|| parent.title.clone());
        }
        _ => {
            if child.series_id.is_none() {
                child.series_id.clone_from(&parent.series_id);
            }
            if child.series.is_none() {
                child.series.clone_from(&parent.series);
            }
            child.season = child.season.or(parent.season);
        }
    }
}

/// The library named by an entry or by the container of an answer.
fn library_of(value: &Value) -> Option<String> {
    let id = value
        .get("librarySectionID")
        .or_else(|| value.pointer("/MediaContainer/librarySectionID"))?;
    id.as_u64()
        .map(|id| id.to_string())
        .or_else(|| id.as_str().map(str::to_owned))
}

/// An entry of a `Metadata` list, when it is a film, a series, a numbered
/// season or an episode. The ids are the entry's own: those of a season or
/// an episode are replaced by the series'.
pub(super) fn title(entry: &Value, library: Option<&str>) -> Option<Title> {
    let number = |key: &str| entry.get(key).and_then(Value::as_u64);
    let small = |key: &str| number(key).and_then(|value| u32::try_from(value).ok());
    let id = text(entry, "/ratingKey").filter(|id| numeric_id(id))?;
    let name = text(entry, "/title")?;
    let kind = match text(entry, "/type")?.as_str() {
        "movie" => TitleKind::Film,
        "show" => TitleKind::Series,
        "season" => TitleKind::Season,
        "episode" => TitleKind::Episode,
        _ => return None,
    };
    // "All episodes" and the like are listed beside the seasons.
    if kind == TitleKind::Season && small("index").is_none() {
        return None;
    }
    let (series, series_id, season, episode) = match kind {
        TitleKind::Season => (
            text(entry, "/parentTitle"),
            text(entry, "/parentRatingKey"),
            small("index"),
            None,
        ),
        TitleKind::Episode => (
            text(entry, "/grandparentTitle"),
            text(entry, "/grandparentRatingKey"),
            small("parentIndex"),
            small("index"),
        ),
        TitleKind::Film | TitleKind::Series => (None, None, None, None),
    };
    let held = matches!(kind, TitleKind::Series | TitleKind::Season);
    let unwatched = small("leafCount")
        .filter(|_| held)
        .map(|leaves| leaves.saturating_sub(small("viewedLeafCount").unwrap_or(0)));
    Some(Title {
        id,
        kind,
        title: name,
        library: library_of(entry).or_else(|| library.map(str::to_owned)),
        year: number("year"),
        summary: text(entry, "/summary")
            .filter(|summary| !summary.is_empty())
            .map(|summary| summary.chars().take(600).collect()),
        minutes: number("duration").map(|milliseconds| milliseconds.div_ceil(60_000)),
        series,
        series_id: series_id.filter(|id| numeric_id(id)),
        season,
        episode,
        children: match kind {
            TitleKind::Series => small("childCount"),
            TitleKind::Season => small("leafCount"),
            TitleKind::Film | TitleKind::Episode => None,
        },
        unwatched,
        watched: (!held).then(|| number("viewCount").is_some_and(|views| views > 0)),
        position_secs: number("viewOffset")
            .filter(|_| !held)
            .map(|milliseconds| milliseconds / 1000)
            .filter(|seconds| *seconds > 0),
        added: number("addedAt"),
        ids: ids(entry),
        pictures: [
            PictureKind::Poster,
            PictureKind::Backdrop,
            PictureKind::Still,
        ]
        .into_iter()
        .filter(|kind| picture_path(entry, *kind).is_some())
        .collect(),
    })
}

/// The ids of `Guid[]`: `tmdb://603`, `tvdb://169`, `imdb://tt0133093`.
fn ids(entry: &Value) -> TitleIds {
    let mut ids = TitleIds::default();
    let guids = entry.get("Guid").and_then(Value::as_array);
    for guid in guids.into_iter().flatten() {
        let Some((scheme, id)) = guid
            .get("id")
            .and_then(Value::as_str)
            .and_then(|guid| guid.split_once("://"))
        else {
            continue;
        };
        match scheme {
            "tmdb" => ids.tmdb = id.parse().ok(),
            "tvdb" => ids.tvdb = id.parse().ok(),
            "imdb" if id.bytes().all(|byte| byte.is_ascii_alphanumeric()) && !id.is_empty() => {
                ids.imdb = Some(id.to_owned());
            }
            _ => {}
        }
    }
    ids
}

/// Where an entry says its picture of `kind` is, when it is a path the
/// server's resizer may be handed.
fn picture_path(entry: &Value, kind: PictureKind) -> Option<String> {
    let episode = text(entry, "/type").as_deref() == Some("episode");
    let pointer = match kind {
        PictureKind::Poster if episode => "/grandparentThumb",
        PictureKind::Poster => "/thumb",
        PictureKind::Backdrop => "/art",
        PictureKind::Still if episode => "/thumb",
        PictureKind::Still => return None,
    };
    text(entry, pointer).filter(|path| safe_picture(path))
}

/// A path of the server's own metadata and nothing else: no other place, no
/// query, no escape, no climbing.
fn safe_picture(path: &str) -> bool {
    path.starts_with("/library/metadata/")
        && !path.contains("..")
        && !path.contains("://")
        && !path.contains(['?', '#', '%', '\\'])
}

#[cfg(test)]
#[path = "titles_tests.rs"]
mod tests;
