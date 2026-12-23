//! Subtitles of a Bazarr subtitle manager, through its API and an API key sent
//! as `X-API-KEY`: what is missing, what one title has, and a search for one.
//!
//! Reads `GET /api/badges` for the providers with problems,
//! `GET /api/episodes/wanted` and `GET /api/movies/wanted` for the first
//! items missing subtitles (and their totals), and `GET /api/system/health`
//! for its health issues.
//!
//! One title, as read in the source of Bazarr 1.4.5 to 1.6.3 (`bazarr/api`):
//!
//! - `GET /api/movies` lists every film with `radarrId` and `imdbId`, and
//!   `GET /api/series` every series with `sonarrSeriesId`, `tvdbId` and
//!   `imdbId`. **No version lists a TMDB id**, though Bazarr keeps it: a film
//!   asked for by its TMDB id alone cannot be looked up, and that is said as
//!   an error, never as a film Bazarr does not have. `tmdbId` is read should
//!   a later version list it.
//! - `GET /api/movies?radarrid[]=` and `GET /api/episodes?seriesid[]=` give
//!   `subtitles` and `missing_subtitles`, each with `name`, `code2`, `code3`,
//!   `forced` and `hi`; `missing_subtitles` holds only what the title's
//!   languages profile wants.
//! - `PATCH /api/movies/subtitles` (`radarrid`) and
//!   `PATCH /api/episodes/subtitles` (`seriesid`, `episodeid`), with
//!   `language` (two letters), `forced` and `hi`, search and take the best
//!   subtitle. They answer `204` with no body **whether one was found or
//!   not**, so the title is read again to know. Up to 1.5.5 the answer comes
//!   when the search ends, a minute or more; from 1.5.6 it comes at once and
//!   the search is a job of `GET /api/system/jobs`, which the answer does not
//!   name: it is known by its `job_name`, `Searching subtitles` until it
//!   starts and `Searching PT for {title}` then.
//!
//! `GET /api/system/languages` lists every language with `code2`, `name` and
//! `enabled`, which says that it is one of the house's.

use crate::http::{base, expect, json, secret, send, text};
use async_trait::async_trait;
use paapeos_core::media_subtitles::{Asked, Language, Subtitled, Work, WorkKind};
use paapeos_core::model::{SubtitleIssue, Subtitles, WantedSubtitle};
use paapeos_core::ports::{ProviderError, ProviderResult, SubtitleProvider};
use reqwest::Client;
use serde_json::Value;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::Mutex;

/// Wanted episodes and wanted films read, each.
const WANTED_PAGE: &str = "10";
/// How long the lists of films and of series are kept: only which id is which
/// title, never what subtitles it has.
const LISTED_TTL: Duration = Duration::from_secs(300);
/// The same for a title the list does not hold: one that arrived a moment ago
/// is looked for again.
const UNLISTED_TTL: Duration = Duration::from_secs(15);
/// The longest one search may keep its request open, in the versions that
/// answer when it ends.
const SEARCH_LIMIT: Duration = Duration::from_secs(120);
/// How often a search that goes on as a job is looked at.
const JOB_INTERVAL: Duration = Duration::from_secs(2);
/// The name of a search that has not started yet.
const JOB_WAITING: &str = "Searching subtitles";

/// A film or a series of the manager's list.
#[derive(Debug, PartialEq, Eq)]
struct Listed {
    /// Its id at the media manager it came from, which Bazarr uses too.
    id: u64,
    title: String,
    tmdb: Option<u64>,
    tvdb: Option<u64>,
    imdb: Option<String>,
}

/// A list and when it was read.
type Kept = Mutex<Option<(Instant, Arc<Vec<Listed>>)>>;

/// A Bazarr server.
pub struct Bazarr {
    client: Client,
    url: String,
    name: String,
    key_file: PathBuf,
    subtitle_id: Option<String>,
    films: Kept,
    series: Kept,
    languages: Mutex<Option<(Instant, Vec<Language>)>>,
    job_interval: Duration,
}

impl Bazarr {
    /// A server at `url`, asked with the API key in `key_file`.
    pub fn new(client: Client, url: &str, name: Option<&str>, key_file: PathBuf) -> Bazarr {
        Bazarr {
            client,
            url: base(url),
            name: name.unwrap_or("Bazarr").to_string(),
            key_file,
            subtitle_id: None,
            films: Kept::default(),
            series: Kept::default(),
            languages: Mutex::default(),
            job_interval: JOB_INTERVAL,
        }
    }

    pub(crate) fn with_subtitle_id(mut self, id: &str) -> Bazarr {
        self.subtitle_id = Some(id.to_owned());
        self
    }

    async fn get(&self, path: &str, query: &[(&str, &str)]) -> ProviderResult<Value> {
        let key = secret(&self.key_file, "API key").await?;
        let request = self
            .client
            .get(format!("{}{path}", self.url))
            .query(query)
            .header("X-API-KEY", key);
        json(request, "bazarr").await
    }

    /// Every film or every series the manager has, read at most once in
    /// `every`.
    async fn listed(&self, kind: WorkKind, every: Duration) -> ProviderResult<Arc<Vec<Listed>>> {
        let (kept, path, id) = match kind {
            WorkKind::Film => (&self.films, "/api/movies", "/radarrId"),
            WorkKind::Episode => (&self.series, "/api/series", "/sonarrSeriesId"),
        };
        let mut kept = kept.lock().await;
        if let Some((at, list)) = kept.as_ref() {
            if at.elapsed() < every {
                return Ok(list.clone());
            }
        }
        let list = Arc::new(parse_listed(&self.get(path, &[]).await?, id)?);
        *kept = Some((Instant::now(), list.clone()));
        Ok(list)
    }

    /// `work` as the manager has it now: the title of the film or the series,
    /// and the record with its subtitles.
    async fn record(&self, work: &Work) -> ProviderResult<Option<(String, Value)>> {
        let mut list = self.listed(work.kind, LISTED_TTL).await?;
        if !matches!(find(&list, work), Ok(Some(_))) {
            list = self.listed(work.kind, UNLISTED_TTL).await?;
        }
        let Some(listed) = find(&list, work)? else {
            return Ok(None);
        };
        let id = listed.id.to_string();
        let body = match work.kind {
            WorkKind::Film => self.get("/api/movies", &[("radarrid[]", &id)]).await?,
            WorkKind::Episode => self.get("/api/episodes", &[("seriesid[]", &id)]).await?,
        };
        let record = expect(body.get("data"), "bazarr", "title")?
            .iter()
            .find(|item| match work.kind {
                WorkKind::Film => number(item, "/radarrId") == Some(listed.id),
                WorkKind::Episode => {
                    number(item, "/season") == work.season.map(u64::from)
                        && number(item, "/episode") == work.episode.map(u64::from)
                }
            });
        Ok(record.map(|record| (listed.title.clone(), record.clone())))
    }

    /// The manager's jobs; none in the versions that have no such list, which
    /// answer a search when it ends.
    async fn jobs(&self) -> ProviderResult<Vec<Job>> {
        match self.get("/api/system/jobs", &[]).await {
            Ok(body) => Ok(parse_jobs(&body)),
            Err(ProviderError::NotFound(_) | ProviderError::Invalid(_)) => Ok(Vec::new()),
            Err(error) => Err(error),
        }
    }

    /// Asks for the search of `record` in `language` and waits for its end.
    async fn search(&self, title: &str, record: &Value, language: &Language) -> ProviderResult<()> {
        let id = |pointer| {
            number(record, pointer)
                .map(|id| id.to_string())
                .ok_or_else(|| ProviderError::Invalid("bazarr: a title without its id".into()))
        };
        let (path, mut query) = if record.get("sonarrEpisodeId").is_some() {
            let ids = vec![
                ("seriesid", id("/sonarrSeriesId")?),
                ("episodeid", id("/sonarrEpisodeId")?),
            ];
            ("/api/episodes/subtitles", ids)
        } else {
            (
                "/api/movies/subtitles",
                vec![("radarrid", id("/radarrId")?)],
            )
        };
        query.push(("language", language.code.clone()));
        query.push(("forced", language.forced.to_string()));
        query.push(("hi", language.hi.to_string()));
        let last = self.jobs().await?.iter().map(|job| job.id).max();
        let key = secret(&self.key_file, "API key").await?;
        let request = self
            .client
            .patch(format!("{}{path}", self.url))
            .query(&query)
            .header("X-API-KEY", key)
            .timeout(SEARCH_LIMIT);
        send(request, "bazarr").await?;

        let name = job_name(title, language);
        let mut waited = false;
        loop {
            match self.jobs().await {
                Ok(jobs) => {
                    let mut ours = jobs
                        .iter()
                        .filter(|job| job.name == JOB_WAITING || job.name.starts_with(&name));
                    if !ours.clone().any(Job::goes_on) {
                        // From before this search, or of a version that
                        // answered when it ended, a job says nothing here.
                        let broke = ours.any(|job| {
                            Some(job.id) > last
                                && (job.status == "failed"
                                    || (waited
                                        && job.status == "completed"
                                        && job.name == JOB_WAITING))
                        });
                        return if broke {
                            Err(ProviderError::Unreachable(
                                "bazarr: the search did not end as it should".into(),
                            ))
                        } else {
                            Ok(())
                        };
                    }
                    waited = true;
                }
                // Busy searching: whoever asked bounds the wait.
                Err(ProviderError::Timeout(_) | ProviderError::Unreachable(_)) => {}
                Err(error) => return Err(error),
            }
            tokio::time::sleep(self.job_interval).await;
        }
    }
}

#[async_trait]
impl SubtitleProvider for Bazarr {
    fn name(&self) -> String {
        self.name.clone()
    }

    async fn subtitles(&self) -> ProviderResult<Subtitles> {
        let page = [("start", "0"), ("length", WANTED_PAGE)];
        let (badges, episodes, movies, health) = futures::try_join!(
            self.get("/api/badges", &[]),
            self.get("/api/episodes/wanted", &page),
            self.get("/api/movies/wanted", &page),
            self.get("/api/system/health", &[]),
        )?;
        parse_subtitles(&badges, &episodes, &movies, &health)
    }

    fn subtitle_id(&self) -> Option<&str> {
        self.subtitle_id.as_deref()
    }

    async fn subtitles_of(&self, work: &Work) -> ProviderResult<Subtitled> {
        Ok(self
            .record(work)
            .await?
            .map(|(_, record)| parse_subtitled(&record))
            .unwrap_or_default())
    }

    async fn languages(&self) -> ProviderResult<Vec<Language>> {
        let mut kept = self.languages.lock().await;
        if let Some((_, languages)) = kept.as_ref().filter(|(at, _)| at.elapsed() < LISTED_TTL) {
            return Ok(languages.clone());
        }
        let languages = parse_enabled(&self.get("/api/system/languages", &[]).await?)?;
        *kept = Some((Instant::now(), languages.clone()));
        Ok(languages)
    }

    async fn ask_subtitle(&self, work: &Work, language: &str) -> ProviderResult<Asked> {
        let missing = || ProviderError::NotFound("bazarr: it does not have this title".into());
        let (title, record) = self.record(work).await?.ok_or_else(missing)?;
        let before = parse_subtitled(&record);
        let Some(wanted) = wanted(&record, &before, language)? else {
            return Ok(Asked::Found);
        };
        self.search(&title, &record, &wanted).await?;
        let (_, record) = self.record(work).await?.ok_or_else(missing)?;
        let found = parse_subtitled(&record)
            .has
            .iter()
            .any(|language| language.code == wanted.code && !before.has.contains(language));
        Ok(if found { Asked::Found } else { Asked::NotFound })
    }
}

/// A search or anything else the manager does in the background.
#[derive(Debug)]
struct Job {
    id: u64,
    name: String,
    status: String,
}

impl Job {
    fn goes_on(&self) -> bool {
        matches!(self.status.as_str(), "pending" | "running")
    }
}

/// How the manager names the search of `language` for `title` once it runs;
/// for an episode, the series' title and then the episode.
fn job_name(title: &str, language: &Language) -> String {
    let kind = match language {
        Language { hi: true, .. } => ":HI",
        Language { forced: true, .. } => ":FORCED",
        _ => "",
    };
    format!(
        "Searching {}{kind} for {title}",
        language.code.to_uppercase()
    )
}

/// Reads `GET /api/system/languages`: those turned on.
fn parse_enabled(body: &Value) -> ProviderResult<Vec<Language>> {
    Ok(expect(Some(body), "bazarr", "language")?
        .iter()
        .filter(|item| item["enabled"].as_bool() == Some(true))
        .filter_map(|item| {
            let code = text(item, "/code2").filter(|code| !code.is_empty())?;
            Some(Language {
                name: text(item, "/name").unwrap_or_else(|| code.clone()),
                code,
                forced: false,
                hi: false,
            })
        })
        .collect())
}

/// Reads `GET /api/system/jobs`.
fn parse_jobs(body: &Value) -> Vec<Job> {
    body.get("data")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|job| {
            Some(Job {
                id: number(job, "/job_id")?,
                name: text(job, "/job_name")?,
                status: text(job, "/status")?,
            })
        })
        .collect()
}

fn number(value: &Value, pointer: &str) -> Option<u64> {
    value.pointer(pointer).and_then(Value::as_u64)
}

/// Reads `GET /api/movies` or `GET /api/series`, whose own ids are at `id`.
fn parse_listed(body: &Value, id: &str) -> ProviderResult<Vec<Listed>> {
    Ok(expect(body.get("data"), "bazarr", "title")?
        .iter()
        .filter_map(|item| {
            Some(Listed {
                id: number(item, id)?,
                title: text(item, "/title")?,
                tmdb: number(item, "/tmdbId"),
                tvdb: number(item, "/tvdbId"),
                imdb: text(item, "/imdbId").filter(|id| !id.is_empty()),
            })
        })
        .collect())
}

/// The film or the series of `work` in `list`.
///
/// # Errors
///
/// [`ProviderError::Unsupported`] when the list holds none of the kinds of
/// id `work` came with, so nothing can be said of it.
fn find<'a>(list: &'a [Listed], work: &Work) -> ProviderResult<Option<&'a Listed>> {
    let by = |same: &dyn Fn(&Listed) -> bool| list.iter().find(|item| same(item));
    let found = work
        .tmdb
        .and_then(|id| by(&|item| item.tmdb == Some(id)))
        .or_else(|| work.tvdb.and_then(|id| by(&|item| item.tvdb == Some(id))))
        .or_else(|| {
            let id = work.imdb.as_deref()?;
            by(&|item| item.imdb.as_deref() == Some(id))
        });
    let comparable = list.iter().any(|item| {
        (work.tmdb.is_some() && item.tmdb.is_some())
            || (work.tvdb.is_some() && item.tvdb.is_some())
            || (work.imdb.is_some() && item.imdb.is_some())
    });
    if found.is_none() && !comparable && !list.is_empty() {
        return Err(ProviderError::Unsupported(
            "bazarr: it lists films by IMDb id and series by TVDB or IMDb id, and none was given"
                .into(),
        ));
    }
    Ok(found)
}

/// The languages of one of a title's lists, each once.
fn parse_languages(record: &Value, list: &str) -> Vec<Language> {
    let mut languages: Vec<Language> = Vec::new();
    for item in record
        .get(list)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let Some(code) = text(item, "/code2").filter(|code| !code.is_empty()) else {
            continue;
        };
        let flag = |name| item.get(name).and_then(Value::as_bool).unwrap_or(false);
        let language = Language {
            name: text(item, "/name").unwrap_or_else(|| code.clone()),
            forced: flag("forced"),
            hi: flag("hi"),
            code,
        };
        // A track in the file and a file beside it may be the same language.
        if !languages.contains(&language) {
            languages.push(language);
        }
    }
    languages
}

/// Reads a film of `GET /api/movies` or an episode of `GET /api/episodes`.
fn parse_subtitled(record: &Value) -> Subtitled {
    Subtitled {
        known: true,
        has: parse_languages(record, "subtitles"),
        missing: parse_languages(record, "missing_subtitles"),
    }
}

/// What to search for when `asked` (two or three letters) is asked for: the
/// one the profile misses, the plain one first; `None` when it is there.
fn wanted(record: &Value, now: &Subtitled, asked: &str) -> ProviderResult<Option<Language>> {
    // The three letters of a language are only beside its two in a list.
    let code = if asked.len() == 3 {
        ["missing_subtitles", "subtitles"]
            .iter()
            .filter_map(|list| record.get(list).and_then(Value::as_array))
            .flatten()
            .find(|item| text(item, "/code3").as_deref() == Some(asked))
            .and_then(|item| text(item, "/code2"))
            .ok_or_else(|| {
                ProviderError::Invalid("bazarr: it takes two letters for this language".into())
            })?
    } else {
        asked.to_string()
    };
    let missing = now
        .missing
        .iter()
        .filter(|language| language.code == code)
        .min_by_key(|language| (language.forced, language.hi));
    if let Some(language) = missing {
        return Ok(Some(language.clone()));
    }
    let there = now
        .has
        .iter()
        .any(|language| language.code == code && !language.forced);
    Ok((!there).then(|| Language {
        name: code.clone(),
        code,
        forced: false,
        hi: false,
    }))
}

/// The missing languages of a wanted item, by name.
fn languages(item: &Value) -> Vec<String> {
    item.get("missing_subtitles")
        .and_then(Value::as_array)
        .map(|list| {
            list.iter()
                .filter_map(|language| {
                    text(language, "/name")
                        .or_else(|| text(language, "/code2"))
                        .or_else(|| text(language, "/code3"))
                })
                .collect()
        })
        .unwrap_or_default()
}

/// The records of a wanted page and its `total`.
fn wanted_page<'a>(body: &'a Value, what: &str) -> ProviderResult<(&'a Vec<Value>, u64)> {
    let items = expect(body.get("data"), "bazarr", what)?;
    let total = body
        .get("total")
        .and_then(Value::as_u64)
        .unwrap_or(items.len() as u64);
    Ok((items, total))
}

/// Reads `GET /api/badges`, `GET /api/episodes/wanted`,
/// `GET /api/movies/wanted` and `GET /api/system/health`.
///
/// # Errors
///
/// [`ProviderError::Invalid`] when an answer lacks the fields or the list
/// the API returns.
pub fn parse_subtitles(
    badges: &Value,
    episodes: &Value,
    movies: &Value,
    health: &Value,
) -> ProviderResult<Subtitles> {
    let provider_issues = badges
        .get("providers")
        .and_then(Value::as_u64)
        .ok_or_else(|| {
            ProviderError::Invalid("bazarr: unexpected response, no provider count".to_string())
        })?;
    let (episode_items, episodes_total) = wanted_page(episodes, "wanted episode")?;
    let (movie_items, movies_total) = wanted_page(movies, "wanted film")?;
    let wanted = episode_items
        .iter()
        .filter_map(|item| {
            let title = text(item, "/seriesTitle")?;
            let number = text(item, "/episode_number");
            let name = text(item, "/episodeTitle");
            let detail = match (number, name) {
                (Some(number), Some(name)) => Some(format!("{number} \u{2014} {name}")),
                (Some(number), None) => Some(number),
                (None, Some(name)) => Some(name),
                (None, None) => None,
            };
            Some(WantedSubtitle {
                title,
                detail,
                languages: languages(item),
            })
        })
        .chain(movie_items.iter().filter_map(|item| {
            let title = text(item, "/title")?;
            Some(WantedSubtitle {
                title,
                detail: None,
                languages: languages(item),
            })
        }))
        .collect();
    let health = expect(health.get("data"), "bazarr", "health")?
        .iter()
        .filter_map(|item| {
            let object = text(item, "/object");
            let issue = text(item, "/issue");
            (object.is_some() || issue.is_some()).then_some(SubtitleIssue { object, issue })
        })
        .collect();
    Ok(Subtitles {
        episodes: episodes_total,
        movies: movies_total,
        provider_issues,
        wanted,
        health,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake::Fake;
    use serde_json::json;

    fn fixture(name: &str) -> Value {
        let path = format!(
            "{}/tests/fixtures/bazarr/{name}.json",
            env!("CARGO_MANIFEST_DIR")
        );
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap()
    }

    #[test]
    fn wanted_subtitles_are_read_episodes_first() {
        let parsed = parse_subtitles(
            &fixture("badges"),
            &fixture("episodes-wanted"),
            &fixture("movies-wanted"),
            &fixture("health"),
        )
        .unwrap();
        assert_eq!(parsed.episodes, 4);
        assert_eq!(parsed.movies, 1);
        assert_eq!(parsed.provider_issues, 1);
        assert_eq!(parsed.wanted.len(), 2);
        assert_eq!(parsed.wanted[0].title, "Example Show");
        assert_eq!(
            parsed.wanted[0].detail.as_deref(),
            Some("1x2 \u{2014} The Second")
        );
        assert_eq!(parsed.wanted[0].languages, ["Portuguese", "English"]);
        assert_eq!(parsed.wanted[1].title, "Example Film");
        assert_eq!(parsed.wanted[1].detail, None);
        assert_eq!(parsed.wanted[1].languages, ["English"]);
        assert_eq!(parsed.health.len(), 1);
        assert_eq!(
            parsed.health[0].object.as_deref(),
            Some("/shows/Example Show")
        );
        assert_eq!(
            parsed.health[0].issue.as_deref(),
            Some("Root folder is not accessible")
        );
    }

    #[test]
    fn an_unexpected_answer_is_an_error() {
        let empty = serde_json::json!({});
        assert!(parse_subtitles(
            &fixture("badges"),
            &empty,
            &fixture("movies-wanted"),
            &fixture("health")
        )
        .is_err());
        assert!(parse_subtitles(
            &fixture("badges"),
            &fixture("episodes-wanted"),
            &empty,
            &fixture("health")
        )
        .is_err());
        assert!(parse_subtitles(
            &fixture("badges"),
            &fixture("episodes-wanted"),
            &fixture("movies-wanted"),
            &empty
        )
        .is_err());
        assert!(parse_subtitles(
            &empty,
            &fixture("episodes-wanted"),
            &fixture("movies-wanted"),
            &fixture("health")
        )
        .is_err());
    }

    fn work(json: Value) -> Work {
        serde_json::from_value(json).unwrap()
    }

    fn third() -> Work {
        work(json!({"kind": "episode", "tvdb": 12345, "season": 2, "episode": 3}))
    }

    fn codes(languages: &[Language]) -> Vec<(&str, bool, bool)> {
        languages
            .iter()
            .map(|l| (l.code.as_str(), l.forced, l.hi))
            .collect()
    }

    #[test]
    fn a_film_says_what_it_has_and_what_it_misses() {
        let film = parse_subtitled(&fixture("movies")["data"][0]);
        assert!(film.known);
        assert_eq!(
            codes(&film.has),
            [("en", false, false), ("es", false, true)]
        );
        assert_eq!(film.has[0].name, "English");
        assert_eq!(codes(&film.missing), [("pt", false, false)]);
    }

    #[test]
    fn a_title_is_found_by_the_ids_the_manager_lists() {
        let films = parse_listed(&fixture("movies"), "/radarrId").unwrap();
        let series = parse_listed(&fixture("series"), "/sonarrSeriesId").unwrap();
        let film = |ids: Value| {
            let mut ids = ids;
            ids["kind"] = "film".into();
            find(&films, &work(ids)).map(|found| found.map(|item| item.id))
        };
        assert_eq!(film(json!({"tmdb": 1, "imdb": "tt0000002"})), Ok(Some(2)));
        assert_eq!(film(json!({"tmdb": 1, "imdb": "tt0000003"})), Ok(None));
        // It lists no TMDB id, so it cannot say it does not have the film.
        assert!(matches!(
            film(json!({"tmdb": 1})),
            Err(ProviderError::Unsupported(_))
        ));
        assert_eq!(find(&series, &third()).unwrap().unwrap().id, 7);
        assert_eq!(find(&[], &third()), Ok(None));
        assert!(parse_listed(&json!({}), "/radarrId").is_err());
    }

    #[test]
    fn what_is_searched_is_what_the_profile_misses() {
        let record = json!({
            "subtitles": [{"name": "English", "code2": "en", "code3": "eng"}],
            "missing_subtitles": [
                {"name": "Portuguese", "code2": "pt", "code3": "por", "forced": true, "hi": false},
                {"name": "Portuguese", "code2": "pt", "code3": "por", "forced": false, "hi": true},
            ],
        });
        let now = parse_subtitled(&record);
        let flags = |asked| {
            wanted(&record, &now, asked).map(|found| found.map(|l| (l.code, l.forced, l.hi)))
        };
        assert_eq!(flags("pt"), Ok(Some(("pt".into(), false, true))));
        assert_eq!(flags("por"), Ok(Some(("pt".into(), false, true))));
        assert_eq!(flags("de"), Ok(Some(("de".into(), false, false))));
        assert_eq!(flags("en"), Ok(None));
        assert!(flags("deu").is_err());
    }

    /// How the stand-in answers a search.
    #[derive(Clone, Copy, PartialEq)]
    enum Search {
        /// When it ends, as up to 1.5.5.
        Waits { finds: bool },
        /// At once, with a job that goes on, as from 1.5.6.
        Queues { finds: bool },
        /// A job that breaks.
        Breaks,
        /// A job that ends without starting: the file is not where it was.
        NoFile,
    }

    /// A manager with one film and one series, that remembers what it was
    /// asked to search and how often it listed the series.
    struct Manager {
        search: Search,
        searches: std::sync::Mutex<Vec<String>>,
        lists: std::sync::atomic::AtomicUsize,
        /// A film that arrived after the first look.
        late: std::sync::atomic::AtomicBool,
        looks: std::sync::atomic::AtomicUsize,
    }

    async fn answer(
        axum::extract::State(manager): axum::extract::State<Arc<Manager>>,
        request: axum::extract::Request,
    ) -> axum::response::Response {
        use axum::http::StatusCode;
        use axum::response::IntoResponse;
        use std::sync::atomic::Ordering::SeqCst;
        if request.headers().get("x-api-key").map(|key| key.as_bytes()) != Some(b"example-key") {
            return StatusCode::UNAUTHORIZED.into_response();
        }
        let query = request.uri().query().unwrap_or_default().to_string();
        let searched = !manager.searches.lock().unwrap().is_empty();
        let path = request.uri().path().to_string();
        let body = match (request.method().as_str(), path.as_str()) {
            ("PATCH", _) => {
                let search = format!("{path}?{query}");
                manager.searches.lock().unwrap().push(search);
                return StatusCode::NO_CONTENT.into_response();
            }
            (_, "/api/movies") => {
                assert!(
                    ["", "radarrid%5B%5D=2", "radarrid%5B%5D=3"].contains(&query.as_str()),
                    "{query}"
                );
                let mut body = fixture("movies");
                if manager.late.load(SeqCst) {
                    let mut film = body["data"][0].clone();
                    film["radarrId"] = 3.into();
                    film["imdbId"] = "tt0000003".into();
                    body["data"].as_array_mut().unwrap().push(film);
                }
                body
            }
            (_, "/api/system/languages") => json!([
                { "name": "English", "code2": "en", "code3": "eng", "enabled": true },
                { "name": "French", "code2": "fr", "code3": "fra", "enabled": false },
                { "name": "Portuguese", "code2": "pt", "code3": "por", "enabled": true },
            ]),
            (_, "/api/series") => {
                manager.lists.fetch_add(1, SeqCst);
                fixture("series")
            }
            (_, "/api/episodes") => {
                assert_eq!(query, "seriesid%5B%5D=7");
                let mut body = fixture("episodes");
                let finds = matches!(
                    manager.search,
                    Search::Waits { finds: true } | Search::Queues { finds: true }
                );
                if searched && finds {
                    let found = body["data"][0]["missing_subtitles"]
                        .as_array_mut()
                        .unwrap()
                        .remove(0);
                    body["data"][0]["subtitles"]
                        .as_array_mut()
                        .unwrap()
                        .push(found);
                }
                body
            }
            (_, "/api/system/jobs") if !matches!(manager.search, Search::Waits { .. }) => {
                let mut body = fixture("jobs");
                if searched {
                    // Waiting, running, then over.
                    let look = manager.looks.fetch_add(1, SeqCst);
                    let running = "Searching PT for Example Anime - S02E03 - The Third";
                    let (name, status) = match (look, manager.search) {
                        (0, _) => (JOB_WAITING, "pending"),
                        (1, Search::NoFile) => (JOB_WAITING, "completed"),
                        (1, _) => (running, "running"),
                        (_, Search::Breaks) => (running, "failed"),
                        (_, _) => (running, "completed"),
                    };
                    let mut job = body["data"][0].clone();
                    job["job_id"] = 42.into();
                    job["job_name"] = name.into();
                    job["status"] = status.into();
                    body["data"].as_array_mut().unwrap().push(job);
                }
                body
            }
            _ => return StatusCode::NOT_FOUND.into_response(),
        };
        axum::Json(body).into_response()
    }

    async fn manager(search: Search) -> (Bazarr, Arc<Manager>, Fake) {
        let manager = Arc::new(Manager {
            search,
            searches: std::sync::Mutex::default(),
            lists: 0.into(),
            late: false.into(),
            looks: 0.into(),
        });
        let app = axum::Router::new()
            .fallback(answer)
            .with_state(manager.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await });
        let files = Fake::start(Vec::new()).await;
        let mut bazarr = Bazarr::new(Client::new(), &url, None, files.token("example-key"))
            .with_subtitle_id("subs");
        bazarr.job_interval = Duration::from_millis(5);
        (bazarr, manager, files)
    }

    #[tokio::test]
    async fn one_search_is_made_and_its_end_is_read_from_the_title() {
        for (search, end) in [
            (Search::Waits { finds: true }, Asked::Found),
            (Search::Waits { finds: false }, Asked::NotFound),
            (Search::Queues { finds: true }, Asked::Found),
            (Search::Queues { finds: false }, Asked::NotFound),
        ] {
            let (bazarr, manager, _files) = manager(search).await;
            assert_eq!(bazarr.subtitle_id(), Some("subs"));
            let before = bazarr.subtitles_of(&third()).await.unwrap();
            assert_eq!(codes(&before.has), [("en", false, false)]);
            assert_eq!(codes(&before.missing), [("pt", false, false)]);
            assert_eq!(bazarr.ask_subtitle(&third(), "pt").await, Ok(end));
            assert_eq!(
                *manager.searches.lock().unwrap(),
                ["/api/episodes/subtitles?seriesid=7&episodeid=73&language=pt&forced=false&hi=false"]
            );
            let after = bazarr.subtitles_of(&third()).await.unwrap();
            assert_eq!(after.has.len() == 2, end == Asked::Found);
            // The list of series was read once; the subtitles each time.
            assert_eq!(manager.lists.load(std::sync::atomic::Ordering::SeqCst), 1);
        }
    }

    #[tokio::test]
    async fn a_search_that_breaks_is_not_one_that_found_nothing() {
        for search in [Search::Breaks, Search::NoFile] {
            let (bazarr, _, _files) = manager(search).await;
            assert!(matches!(
                bazarr.ask_subtitle(&third(), "pt").await,
                Err(ProviderError::Unreachable(_))
            ));
        }
    }

    #[tokio::test]
    async fn a_film_is_searched_by_its_own_id_and_what_is_there_is_not_searched() {
        let (bazarr, manager, _files) = manager(Search::Waits { finds: false }).await;
        let film = work(json!({"kind": "film", "tmdb": 603, "imdb": "tt0000002"}));
        assert_eq!(bazarr.ask_subtitle(&film, "en").await, Ok(Asked::Found));
        assert_eq!(bazarr.ask_subtitle(&film, "pt").await, Ok(Asked::NotFound));
        assert_eq!(
            *manager.searches.lock().unwrap(),
            ["/api/movies/subtitles?radarrid=2&language=pt&forced=false&hi=false"]
        );
    }

    #[tokio::test]
    async fn a_title_the_manager_does_not_have_is_unknown_and_not_searched() {
        let (bazarr, manager, _files) = manager(Search::Waits { finds: true }).await;
        for unknown in [
            json!({"kind": "film", "imdb": "tt0000099"}),
            json!({"kind": "episode", "tvdb": 99, "season": 2, "episode": 3}),
            json!({"kind": "episode", "tvdb": 12345, "season": 9, "episode": 3}),
        ] {
            let unknown = work(unknown);
            assert_eq!(
                bazarr.subtitles_of(&unknown).await,
                Ok(Subtitled::default())
            );
            assert!(matches!(
                bazarr.ask_subtitle(&unknown, "pt").await,
                Err(ProviderError::NotFound(_))
            ));
        }
        assert!(manager.searches.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn a_title_that_arrived_a_moment_ago_is_looked_for_again() {
        let (bazarr, manager, _files) = manager(Search::Waits { finds: false }).await;
        let late = work(json!({"kind": "film", "imdb": "tt0000003"}));
        assert!(!bazarr.subtitles_of(&late).await.unwrap().known);
        manager
            .late
            .store(true, std::sync::atomic::Ordering::SeqCst);
        // Not at once: whoever asks again and again reads one list.
        assert!(!bazarr.subtitles_of(&late).await.unwrap().known);
        if let Some((read, _)) = bazarr.films.lock().await.as_mut() {
            *read -= UNLISTED_TTL;
        }
        assert!(bazarr.subtitles_of(&late).await.unwrap().known);
    }

    #[tokio::test]
    async fn the_languages_are_those_of_the_house() {
        let (bazarr, _manager, _files) = manager(Search::Waits { finds: false }).await;
        let languages = bazarr.languages().await.unwrap();
        let codes: Vec<&str> = languages.iter().map(|one| one.code.as_str()).collect();
        assert_eq!(codes, ["en", "pt"]);
        assert!(parse_enabled(&json!({"error": "x"})).is_err());
    }

    #[tokio::test]
    async fn a_wrong_key_is_unauthorised() {
        let (mut bazarr, _, files) = manager(Search::Waits { finds: true }).await;
        bazarr.key_file = files.token("another-key");
        assert!(matches!(
            bazarr.subtitles_of(&third()).await,
            Err(ProviderError::Unauthorized(_))
        ));
    }
}
