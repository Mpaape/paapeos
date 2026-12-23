//! The catalogue of a Jellyfin server: what a television draws.
//!
//! What was watched, and so what comes next, belongs to one person: every
//! question names the user of the option `user`, who also decides which
//! libraries are seen.

use super::{is_id, Jellyfin};
use crate::http::{capped_body, expect, send, text};
use futures::future::{join, try_join3};
use paapeos_core::media_catalog::{
    picture_type, CatalogItem, CatalogLibrary, CatalogPage, Picture, PictureKind, ShelfKind, Title,
    TitleDetail, TitleIds, TitleKind, TitlePage, PICTURE_MAX, PICTURE_WIDTHS,
};
use paapeos_core::model::time;
use paapeos_core::ports::{ProviderError, ProviderResult};
use reqwest::Method;
use serde_json::Value;
use std::collections::{BTreeSet, HashMap};
use std::time::{Duration, Instant};

/// The server counts time in ticks of 100 nanoseconds.
pub(super) const TICKS_PER_SECOND: u64 = 10_000_000;

/// What a list is asked to say beyond names, numbers and what was watched.
pub(super) const FIELDS: &str = "Overview,ProviderIds,DateCreated,ChildCount";

/// How long the answer to "which user is it" is believed.
const USER_KEPT: Duration = Duration::from_secs(300);

fn unavailable() -> ProviderError {
    ProviderError::NotFound("jellyfin: title unavailable".into())
}

impl Jellyfin {
    /// The id of the person whose catalogue this is: the option `user`, or
    /// the only one there is.
    pub(super) async fn user(&self) -> ProviderResult<String> {
        let mut known = self.known_user.lock().await;
        if let Some((id, since)) = known.as_ref() {
            if since.elapsed() < USER_KEPT {
                return Ok(id.clone());
            }
        }
        let users = self.get("/Users", &[("isDisabled", "false")]).await?;
        let id = choose_user(&users, self.user.as_deref())?;
        *known = Some((id.clone(), Instant::now()));
        Ok(id)
    }

    /// One item as `user` sees it, with every field.
    pub(super) async fn item(&self, user: &str, item: &str) -> ProviderResult<Value> {
        if !is_id(item) {
            return Err(unavailable());
        }
        self.get(&format!("/Items/{item}"), &[("userId", user)])
            .await
            .map_err(|error| match error {
                ProviderError::NotFound(_) => unavailable(),
                error => error,
            })
    }

    pub(super) async fn browsable(&self) -> ProviderResult<Vec<CatalogLibrary>> {
        let user = self.user().await?;
        parse_views(&self.get("/UserViews", &[("userId", &user)]).await?)
    }

    pub(super) async fn shelf(&self, shelf: ShelfKind, limit: usize) -> ProviderResult<Vec<Title>> {
        let user = self.user().await?;
        let limit_text = limit.to_string();
        let mut titles = match shelf {
            ShelfKind::Continue => self.going_on(&user, &limit_text).await?,
            ShelfKind::Recent => {
                let body = self
                    .get(
                        "/Items/Latest",
                        &[
                            ("userId", &user),
                            ("includeItemTypes", "Movie,Episode"),
                            ("limit", &limit_text),
                            ("fields", FIELDS),
                        ],
                    )
                    .await?;
                let mut titles = titles(expect(Some(&body), "jellyfin", "title")?, None);
                for title in &mut titles {
                    // Here the server counts what is new, not what there is.
                    title.children = None;
                }
                titles
            }
        };
        titles.truncate(limit);
        self.series_ids(&user, &mut titles).await;
        Ok(titles)
    }

    /// What was begun, then the episode after the last one watched of each
    /// series: the server keeps them in two lists.
    async fn going_on(&self, user: &str, limit: &str) -> ProviderResult<Vec<Title>> {
        let begun_query = [
            ("userId", user),
            ("includeItemTypes", "Movie,Episode"),
            ("limit", limit),
            ("fields", FIELDS),
            ("enableTotalRecordCount", "false"),
        ];
        let next_query = [
            ("userId", user),
            ("limit", limit),
            ("fields", FIELDS),
            ("enableTotalRecordCount", "false"),
            ("enableResumable", "false"),
            // A series nobody began is not going on.
            ("disableFirstEpisode", "true"),
        ];
        let (begun, next) = join(
            self.get("/UserItems/Resume", &begun_query),
            self.get("/Shows/NextUp", &next_query),
        )
        .await;
        let mut titles = titles(items(&begun?)?, None);
        let series: BTreeSet<String> = titles.iter().filter_map(|t| t.series_id.clone()).collect();
        titles.extend(
            self::titles(items(&next?)?, None)
                .into_iter()
                .filter(|title| {
                    title
                        .series_id
                        .as_ref()
                        .is_none_or(|id| !series.contains(id))
                }),
        );
        Ok(titles)
    }

    /// A page of the items of `types`, one of each kind of library, and the
    /// offset of the next.
    async fn page(
        &self,
        library: &str,
        types: fn(&str) -> &'static str,
        offset: usize,
        limit: usize,
    ) -> ProviderResult<(Vec<Title>, Option<usize>)> {
        let library = self
            .browsable()
            .await?
            .into_iter()
            .find(|known| known.id == library)
            .ok_or_else(|| ProviderError::NotFound("jellyfin: library unavailable".into()))?;
        let user = self.user().await?;
        let body = self
            .get(
                "/Items",
                &[
                    ("userId", &user),
                    ("parentId", &library.id),
                    ("recursive", "true"),
                    ("includeItemTypes", types(&library.kind)),
                    ("isMissing", "false"),
                    ("collapseBoxSetItems", "false"),
                    ("sortBy", "SeriesSortName,SortName"),
                    ("sortOrder", "Ascending"),
                    ("startIndex", &offset.to_string()),
                    ("limit", &limit.to_string()),
                    ("enableTotalRecordCount", "true"),
                    ("fields", FIELDS),
                ],
            )
            .await?;
        let entries = items(&body)?;
        let next = offset.saturating_add(entries.len());
        let more = !entries.is_empty()
            && super::parse_total(&body)
                .map_or(entries.len() == limit, |total| (next as u64) < total);
        Ok((titles(entries, Some(&library.id)), more.then_some(next)))
    }

    pub(super) async fn titles(
        &self,
        library: &str,
        offset: usize,
        limit: usize,
    ) -> ProviderResult<TitlePage> {
        let types = |kind: &str| match kind {
            "movie" => "Movie",
            "show" => "Series",
            _ => "Movie,Series",
        };
        let (items, next_offset) = self.page(library, types, offset, limit).await?;
        Ok(TitlePage { items, next_offset })
    }

    /// The flat list: films and loose episodes.
    pub(super) async fn playable(
        &self,
        library: &str,
        offset: usize,
        limit: usize,
    ) -> ProviderResult<CatalogPage> {
        let types = |kind: &str| match kind {
            "movie" => "Movie",
            "show" => "Episode",
            _ => "Movie,Episode",
        };
        let (titles, next_offset) = self.page(library, types, offset, limit).await?;
        let items = titles
            .into_iter()
            .map(|title| CatalogItem {
                id: title.id,
                title: match title.series {
                    Some(series) => format!("{series} · {}", title.title),
                    None => title.title,
                },
                year: title.year,
                summary: title.summary,
                minutes: title.minutes,
            })
            .collect();
        Ok(CatalogPage { items, next_offset })
    }

    pub(super) async fn detail(&self, item: &str) -> ProviderResult<TitleDetail> {
        let user = self.user().await?;
        let entry = self.item(&user, item).await?;
        if let Some(server) = entry["ServerId"].as_str().filter(|id| is_id(id)) {
            let _ = self.server_id.set(server.to_owned());
        }
        let mut found = title(&entry, None).ok_or_else(unavailable)?;
        let (path, season, series) = match found.kind {
            TitleKind::Film | TitleKind::Episode => {
                let (library, ()) = join(
                    self.library_of(&user, item),
                    self.series_ids(&user, std::slice::from_mut(&mut found)),
                )
                .await;
                found.library = library;
                return Ok(TitleDetail {
                    title: found,
                    next: None,
                    children: Vec::new(),
                });
            }
            TitleKind::Series => ("Seasons", None, found.id.clone()),
            TitleKind::Season => (
                "Episodes",
                Some(found.id.clone()),
                found.series_id.clone().ok_or_else(unavailable)?,
            ),
        };
        let held = format!("/Shows/{series}/{path}");
        let mut held_query = vec![
            ("userId", user.as_str()),
            ("isMissing", "false"),
            ("fields", FIELDS),
        ];
        held_query.extend(season.as_deref().map(|season| ("seasonId", season)));
        let next_query = [
            ("userId", user.as_str()),
            ("seriesId", series.as_str()),
            ("limit", "1"),
            ("fields", FIELDS),
        ];
        let library = async { Ok(self.library_of(&user, item).await) };
        let (held, up, library) = try_join3(
            self.get(&held, &held_query),
            self.get("/Shows/NextUp", &next_query),
            library,
        )
        .await?;
        found.library = library;
        let library = found.library.as_deref();
        let wanted = if season.is_some() {
            TitleKind::Episode
        } else {
            TitleKind::Season
        };
        let mut children: Vec<Title> = titles(items(&held)?, library)
            .into_iter()
            .filter(|child| child.kind == wanted)
            .collect();
        let up = titles(items(&up)?, library).into_iter().next();
        // The server says what is next in the series. In a season it is not
        // in, it is that season's first episode not watched.
        let mut next = match season {
            None => up,
            Some(_) => up
                .filter(|up| children.iter().any(|child| child.id == up.id))
                .or_else(|| {
                    let unwatched = |child: &&Title| child.watched == Some(false);
                    children.iter().find(unwatched).cloned()
                }),
        };
        // All of one series.
        if found.kind == TitleKind::Season {
            self.series_ids(&user, std::slice::from_mut(&mut found))
                .await;
        }
        for child in children.iter_mut().chain(next.as_mut()) {
            child.ids = found.ids.clone();
        }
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
                "jellyfin: no picture of that width".into(),
            ));
        }
        // The server gives any picture to whoever knows its id: that this
        // person may see the title is asked here.
        let user = self.user().await?;
        let entry = self.item(&user, item).await?;
        if title(&entry, None).is_none() {
            return Err(unavailable());
        }
        let (owner, image) = picture_place(&entry, kind)
            .ok_or_else(|| ProviderError::NotFound("jellyfin: no such picture".into()))?;
        let request = self
            .request(
                Method::GET,
                &format!("/Items/{owner}/Images/{image}"),
                &[
                    ("maxWidth", &width.to_string()),
                    ("quality", "90"),
                    ("format", "Jpg"),
                ],
            )
            .await?;
        let response = send(request, "jellyfin").await?;
        let content_type = response
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|header| header.to_str().ok())
            .and_then(picture_type)
            .ok_or_else(|| ProviderError::Invalid("jellyfin: not a picture".into()))?;
        let bytes = capped_body(response, "jellyfin", PICTURE_MAX).await?;
        Ok(Picture {
            content_type: content_type.to_owned(),
            bytes,
        })
    }

    /// The library `item` is in, when the server says it.
    async fn library_of(&self, user: &str, item: &str) -> Option<String> {
        let above = self
            .get(&format!("/Items/{item}/Ancestors"), &[("userId", user)])
            .await
            .ok()?;
        above
            .as_array()?
            .iter()
            .find(|entry| text(entry, "/Type").as_deref() == Some("CollectionFolder"))
            .and_then(|entry| text(entry, "/Id"))
            .filter(|id| is_id(id))
    }

    /// Gives every season and episode the ids of its series, read together.
    /// When they cannot be read they stay unknown: the titles are still worth
    /// showing.
    async fn series_ids(&self, user: &str, titles: &mut [Title]) {
        let series: BTreeSet<&str> = titles
            .iter()
            .filter_map(|title| title.series_id.as_deref())
            .collect();
        if series.is_empty() {
            return;
        }
        let wanted = series.into_iter().collect::<Vec<_>>().join(",");
        let answer = self
            .get(
                "/Items",
                &[
                    ("userId", user),
                    ("ids", &wanted),
                    ("fields", "ProviderIds"),
                ],
            )
            .await;
        let known: HashMap<String, TitleIds> = answer
            .as_ref()
            .ok()
            .and_then(|body| items(body).ok())
            .into_iter()
            .flatten()
            .filter_map(|entry| Some((text(entry, "/Id")?, ids(entry))))
            .collect();
        for title in titles {
            if let Some(series) = &title.series_id {
                title.ids = known.get(series).cloned().unwrap_or_default();
            }
        }
    }
}

/// The id of the user called `wanted`, by name or id; of the only one when
/// none is named.
fn choose_user(users: &Value, wanted: Option<&str>) -> ProviderResult<String> {
    let users: Vec<(String, String)> = expect(Some(users), "jellyfin", "user")?
        .iter()
        .filter_map(|user| {
            let id = text(user, "/Id").filter(|id| is_id(id))?;
            Some((id, text(user, "/Name").unwrap_or_default()))
        })
        .collect();
    match (wanted, users.as_slice()) {
        (Some(wanted), users) => users
            .iter()
            .find(|(id, name)| {
                wanted.eq_ignore_ascii_case(id) || wanted.to_lowercase() == name.to_lowercase()
            })
            .map(|(id, _)| id.clone())
            .ok_or_else(|| {
                ProviderError::Invalid(
                    "jellyfin: there is no enabled user as options.user says; set it to the name or the id of one".into(),
                )
            }),
        (None, [(id, _)]) => Ok(id.clone()),
        (None, []) => Err(ProviderError::Invalid(
            "jellyfin: the server has no enabled user; what was watched belongs to one".into(),
        )),
        (None, _) => Err(ProviderError::Invalid(
            "jellyfin: the server has several users; set options.user to the one whose watching this shows".into(),
        )),
    }
}

/// The libraries of `GET /UserViews` with films or series, in its order. One
/// that holds both has no `CollectionType`.
fn parse_views(body: &Value) -> ProviderResult<Vec<CatalogLibrary>> {
    Ok(items(body)?
        .iter()
        .filter_map(|view| {
            let kind = match text(view, "/CollectionType").as_deref() {
                Some("movies") => "movie",
                Some("tvshows") => "show",
                None => "mixed",
                Some(_) => return None,
            };
            Some(CatalogLibrary {
                id: text(view, "/Id").filter(|id| is_id(id))?,
                title: text(view, "/Name")?,
                kind: kind.to_owned(),
            })
        })
        .collect())
}

/// The list of an answer that comes in pages.
pub(super) fn items(body: &Value) -> ProviderResult<&Vec<Value>> {
    expect(body.get("Items"), "jellyfin", "title")
}

pub(super) fn titles(entries: &[Value], library: Option<&str>) -> Vec<Title> {
    entries
        .iter()
        .filter_map(|entry| title(entry, library))
        .collect()
}

/// The point reached, in ticks; 0 when it was not begun.
pub(super) fn ticks(entry: &Value) -> u64 {
    entry
        .pointer("/UserData/PlaybackPositionTicks")
        .and_then(Value::as_u64)
        .unwrap_or(0)
}

/// An item, when it is a film, a series, a season or an episode that is
/// there. The ids are its own: those of a season or an episode are replaced
/// by the series'.
fn title(entry: &Value, library: Option<&str>) -> Option<Title> {
    let number = |pointer: &str| entry.pointer(pointer).and_then(Value::as_u64);
    let small = |pointer: &str| number(pointer).and_then(|value| u32::try_from(value).ok());
    let id = text(entry, "/Id").filter(|id| is_id(id))?;
    let kind = match text(entry, "/Type")?.as_str() {
        "Movie" => TitleKind::Film,
        "Series" => TitleKind::Series,
        "Season" => TitleKind::Season,
        "Episode" => TitleKind::Episode,
        _ => return None,
    };
    // An episode that is known of and not in the library.
    if kind == TitleKind::Episode && text(entry, "/LocationType").as_deref() == Some("Virtual") {
        return None;
    }
    let held = matches!(kind, TitleKind::Series | TitleKind::Season);
    let of_series = matches!(kind, TitleKind::Season | TitleKind::Episode);
    let (season, episode) = match kind {
        TitleKind::Season => (small("/IndexNumber"), None),
        TitleKind::Episode => (small("/ParentIndexNumber"), small("/IndexNumber")),
        TitleKind::Film | TitleKind::Series => (None, None),
    };
    Some(Title {
        id,
        kind,
        title: text(entry, "/Name")?,
        library: library.map(str::to_owned),
        year: number("/ProductionYear"),
        summary: text(entry, "/Overview")
            .filter(|summary| !summary.is_empty())
            .map(|summary| summary.chars().take(600).collect()),
        minutes: number("/RunTimeTicks").map(|ticks| ticks.div_ceil(60 * TICKS_PER_SECOND)),
        series: text(entry, "/SeriesName").filter(|_| of_series),
        series_id: text(entry, "/SeriesId").filter(|id| of_series && is_id(id)),
        season,
        episode,
        children: small("/ChildCount").filter(|_| held),
        unwatched: small("/UserData/UnplayedItemCount").filter(|_| held),
        watched: entry
            .pointer("/UserData/Played")
            .and_then(Value::as_bool)
            .filter(|_| !held),
        position_secs: Some(ticks(entry) / TICKS_PER_SECOND)
            .filter(|seconds| !held && *seconds > 0),
        added: text(entry, "/DateCreated").and_then(|added| time::unix(&added)),
        ids: ids(entry),
        pictures: [
            PictureKind::Poster,
            PictureKind::Backdrop,
            PictureKind::Still,
        ]
        .into_iter()
        .filter(|kind| picture_place(entry, *kind).is_some())
        .collect(),
    })
}

/// The ids of `ProviderIds`: `{"Tmdb": "603", "Imdb": "tt0133093"}`.
fn ids(entry: &Value) -> TitleIds {
    let id = |pointer: &str| text(entry, pointer);
    TitleIds {
        tmdb: id("/ProviderIds/Tmdb").and_then(|id| id.parse().ok()),
        tvdb: id("/ProviderIds/Tvdb").and_then(|id| id.parse().ok()),
        imdb: id("/ProviderIds/Imdb")
            .filter(|id| !id.is_empty() && id.bytes().all(|byte| byte.is_ascii_alphanumeric())),
    }
}

/// Whose picture of `kind` an entry shows, and which of its images it is. An
/// episode's own image is a frame of it: its poster is the series'.
fn picture_place(entry: &Value, kind: PictureKind) -> Option<(String, &'static str)> {
    let has = |pointer: &str| entry.pointer(pointer).is_some_and(Value::is_string);
    let owner = |pointer: &str| text(entry, pointer).filter(|id| is_id(id));
    let episode = text(entry, "/Type").as_deref() == Some("Episode");
    match kind {
        PictureKind::Poster if !episode && has("/ImageTags/Primary") => {
            Some((owner("/Id")?, "Primary"))
        }
        PictureKind::Poster if has("/SeriesPrimaryImageTag") => {
            Some((owner("/SeriesId")?, "Primary"))
        }
        PictureKind::Backdrop if has("/BackdropImageTags/0") => Some((owner("/Id")?, "Backdrop")),
        PictureKind::Backdrop if has("/ParentBackdropImageTags/0") => {
            Some((owner("/ParentBackdropItemId")?, "Backdrop"))
        }
        PictureKind::Still if episode && has("/ImageTags/Primary") => {
            Some((owner("/Id")?, "Primary"))
        }
        _ => None,
    }
}

#[cfg(test)]
#[path = "titles_tests.rs"]
mod tests;
