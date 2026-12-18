//! Projects on a code host (ADR 37): the adapters behind
//! [`ProjectSource`], and what they share.
//!
//! A host ([`github`], [`forgejo`]) only knows its API: which addresses to
//! ask and how to read each answer into the core's neutral types. This
//! module does the rest for both: page limits, a deadline for one whole
//! reading, keeping a reading for a few minutes, refreshing it in a task
//! of its own so a screen that gave up waiting does not lose the work, and
//! serving the last reading, marked as older, when the host cannot be
//! asked or limits the rate. Nothing is written to disk and nothing is
//! ever written to a host.

pub mod fetch;
pub mod forgejo;
pub mod github;
pub(crate) mod shapes;

use crate::http::secret;
use async_trait::async_trait;
use fetch::{Auth, Fetch, Page, Shape, Trouble};
use paapeos_core::model::time;
use paapeos_core::ports::{ProviderError, ProviderResult};
use paapeos_core::projects::{is_repository, Listed, ProjectRead, ProjectSource};
use reqwest::Url;
use serde_json::Value;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

/// The longest one whole reading of a repository may take.
const DEADLINE: Duration = Duration::from_secs(45);
/// The longest a repository that keeps failing waits for its next try.
pub(crate) const MAX_RETRY: Duration = Duration::from_secs(60 * 60);

/// How long a repository waits for its next try after `failures` readings
/// in a row failed: `base`, doubled for each failure after the first, at
/// most [`MAX_RETRY`]. A repository that is not there, or a token that is
/// refused, fails the same way every time; asking again at once would
/// spend the host's allowance on it and take the other projects down too.
pub(crate) fn backoff(base: Duration, failures: u32) -> Duration {
    let doubled = 1u32
        .checked_shl(failures.saturating_sub(1))
        .and_then(|times| base.checked_mul(times));
    doubled.map_or(MAX_RETRY, |wait| wait.min(MAX_RETRY))
}
/// Most repositories one service reads.
pub const MAX_REPOSITORIES: usize = 20;
/// Most pages of the issues with the decision label, asked for on their
/// own when the list of open issues was cut.
pub(crate) const DECISION_PAGES: usize = 3;
/// The longest decision label.
const MAX_LABEL: usize = 50;

/// What a service's options ask for: which repositories, and which label
/// marks what waits for the owner.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chosen {
    /// `owner/name`, in configuration order.
    pub repositories: Vec<String>,
    /// The decision label.
    pub decision_label: String,
}

impl Chosen {
    /// Checks `options.repositories` and `options.decision_label`.
    ///
    /// # Errors
    ///
    /// A sentence naming the option: no repository, too many, one that is
    /// not `owner/name`, one named twice, or a label that is empty, too
    /// long or holds a control character.
    pub fn new(
        repositories: Vec<String>,
        decision_label: Option<String>,
    ) -> Result<Chosen, String> {
        if repositories.is_empty() {
            return Err(
                "options.repositories must name at least one repository, as \"owner/name\"".into(),
            );
        }
        if repositories.len() > MAX_REPOSITORIES {
            return Err(format!(
                "options.repositories names more than {MAX_REPOSITORIES} repositories"
            ));
        }
        for (at, repository) in repositories.iter().enumerate() {
            if !is_repository(repository) {
                return Err(format!(
                    "options.repositories: \"{repository}\" is not \"owner/name\""
                ));
            }
            if repositories[..at]
                .iter()
                .any(|other| other.eq_ignore_ascii_case(repository))
            {
                return Err(format!("options.repositories names \"{repository}\" twice"));
            }
        }
        let decision_label = decision_label
            .unwrap_or_else(|| paapeos_core::projects::DECISION_LABEL.to_string())
            .trim()
            .to_string();
        // A comma separates labels where a host is asked for them: a label
        // with one would be asked for as two, and match nothing.
        if decision_label.is_empty()
            || decision_label.chars().count() > MAX_LABEL
            || decision_label.chars().any(|c| c.is_control() || c == ',')
        {
            return Err(format!(
                "options.decision_label must be one label's name, 1 to {MAX_LABEL} characters, without a comma"
            ));
        }
        Ok(Chosen {
            repositories,
            decision_label,
        })
    }
}

/// How many repositories a service reads without a token: all of them, or
/// none when it has one.
pub(crate) fn anonymous(chosen: &Chosen, token_file: Option<&PathBuf>) -> usize {
    if token_file.is_some() {
        0
    } else {
        chosen.repositories.len()
    }
}

/// One code host's API, as the shared part needs it.
#[async_trait]
pub(crate) trait Host: Send + Sync + 'static {
    /// The host's name in errors.
    fn provider(&self) -> &'static str;

    /// How it sends `token`.
    fn auth(&self, token: String) -> Auth;

    /// How long a reading is served again, with and without a token, for
    /// a service that reads `repositories` repositories of this host.
    fn fresh(&self, with_token: bool, repositories: usize) -> Duration;

    /// How long a reading that failed waits for its first new try, with
    /// and without a token; each further failure doubles it ([`backoff`]).
    fn retry(&self, with_token: bool) -> Duration;

    /// Reads one repository, whole, within the page limits.
    async fn read(
        &self,
        fetch: &Fetch,
        auth: &Auth,
        repository: &str,
        decision_label: &str,
    ) -> ProviderResult<ProjectRead>;
}

/// What is kept of one repository between readings.
#[derive(Clone)]
struct Kept {
    /// The last reading that worked.
    read: Option<ProjectRead>,
    /// Why the last try failed, when it did.
    error: Option<ProviderError>,
    /// Until when this is served without asking the host.
    until: Instant,
    /// How many readings in a row failed.
    failures: u32,
}

impl Kept {
    /// What it answers: the reading, marked as older when the last try
    /// failed; the error when nothing was ever read.
    fn answer(&self) -> Option<ProviderResult<ProjectRead>> {
        Some(match (&self.read, &self.error) {
            (Some(read), None) => Ok(read.clone()),
            (Some(read), Some(error)) => Ok(ProjectRead {
                stale: Some(error.message().to_string()),
                ..read.clone()
            }),
            (None, Some(error)) => Err(error.clone()),
            (None, None) => return None,
        })
    }
}

struct Inner<H> {
    host: H,
    fetch: Fetch,
    name: String,
    chosen: Chosen,
    token_file: Option<PathBuf>,
    /// Replaces [`Host::fresh`]; the tests set it.
    fresh: Option<Duration>,
    /// Replaces [`Host::retry`]; the tests set it.
    retry: Option<Duration>,
    kept: Mutex<HashMap<String, Kept>>,
    /// One reading of a repository at a time.
    reading: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
    /// The repositories being read again behind a reading that is served.
    behind: Mutex<std::collections::HashSet<String>>,
}

/// Marks a repository as no longer read behind, when dropped.
struct Behind<'a> {
    set: &'a Mutex<std::collections::HashSet<String>>,
    repository: &'a str,
}

impl Drop for Behind<'_> {
    fn drop(&mut self) {
        self.set
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(self.repository);
    }
}

/// A code host's projects, read through `H` and kept between readings.
pub(crate) struct Projects<H> {
    inner: Arc<Inner<H>>,
}

impl<H: Host> Projects<H> {
    pub(crate) fn new(
        host: H,
        fetch: Fetch,
        name: String,
        chosen: Chosen,
        token_file: Option<PathBuf>,
    ) -> Projects<H> {
        Projects {
            inner: Arc::new(Inner {
                host,
                fetch,
                name,
                chosen,
                token_file,
                fresh: None,
                retry: None,
                kept: Mutex::default(),
                reading: Mutex::default(),
                behind: Mutex::default(),
            }),
        }
    }

    /// The same, serving a reading again for `fresh` only.
    #[cfg(test)]
    pub(crate) fn with_fresh(mut self, fresh: Duration) -> Projects<H> {
        if let Some(inner) = Arc::get_mut(&mut self.inner) {
            inner.fresh = Some(fresh);
        }
        self
    }

    /// The same, trying a failed reading again after `retry` first.
    #[cfg(test)]
    pub(crate) fn with_retry(mut self, retry: Duration) -> Projects<H> {
        if let Some(inner) = Arc::get_mut(&mut self.inner) {
            inner.retry = Some(retry);
        }
        self
    }

    /// Waits until nothing is being read again behind.
    #[cfg(test)]
    pub(crate) async fn idle(&self) {
        while !self
            .inner
            .behind
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .is_empty()
        {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }

    /// The page for people the host gives a repository.
    #[cfg(test)]
    pub(crate) fn host(&self) -> &H {
        &self.inner.host
    }

    /// How long a reading of this service is kept now.
    #[cfg(test)]
    pub(crate) fn fresh_now(&self, with_token: bool) -> Duration {
        self.inner.fresh_for(with_token)
    }

    /// How long the host keeps a reading.
    #[cfg(test)]
    pub(crate) fn fresh_of(&self, with_token: bool, repositories: usize) -> Duration {
        self.inner.host.fresh(with_token, repositories)
    }

    /// The host's first wait after a failure.
    #[cfg(test)]
    pub(crate) fn retry_of(&self, with_token: bool) -> Duration {
        self.inner.host.retry(with_token)
    }
}

impl<H: Host> Inner<H> {
    /// How long a reading is kept.
    fn fresh_for(&self, with_token: bool) -> Duration {
        // Without a token the host's allowance is one for every service
        // that asks it: all their repositories count.
        let repositories = if with_token {
            self.chosen.repositories.len()
        } else {
            self.fetch
                .anonymous_on_host()
                .max(self.chosen.repositories.len())
        };
        self.host.fresh(with_token, repositories)
    }

    /// What is kept of `repository`, while it may still be served.
    fn served(&self, repository: &str) -> Option<ProviderResult<ProjectRead>> {
        let kept = self.kept.lock().unwrap_or_else(PoisonError::into_inner);
        let kept = kept.get(repository)?;
        if kept.until <= Instant::now() {
            return None;
        }
        kept.answer()
    }

    /// The last reading of `repository` that worked, however old, marked
    /// as older when the last try failed.
    fn last(&self, repository: &str) -> Option<ProjectRead> {
        let kept = self.kept.lock().unwrap_or_else(PoisonError::into_inner);
        kept.get(repository)?.answer()?.ok()
    }

    /// One reading, and whether it was asked with a token.
    async fn ask(&self, repository: &str) -> (ProviderResult<ProjectRead>, bool) {
        let with_token = self.token_file.is_some();
        let token = match &self.token_file {
            Some(path) => match secret(path, "code host token").await {
                Ok(token) => Some(token),
                Err(error) => return (Err(error), with_token),
            },
            None => None,
        };
        let auth = token.map_or(Auth::Anonymous, |token| self.host.auth(token));
        let read = self
            .host
            .read(&self.fetch, &auth, repository, &self.chosen.decision_label);
        let read = match tokio::time::timeout(DEADLINE, read).await {
            Ok(read) => read,
            Err(_) => Err(ProviderError::Timeout(format!(
                "{}: reading {repository} took longer than {} s",
                self.host.provider(),
                DEADLINE.as_secs()
            ))),
        };
        (read, with_token)
    }

    /// Reads `repository` unless someone just did, and keeps the outcome.
    async fn refresh(&self, repository: &str) -> ProviderResult<ProjectRead> {
        let turn = self
            .reading
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .entry(repository.to_string())
            .or_default()
            .clone();
        let _turn = turn.lock().await;
        if let Some(served) = self.served(repository) {
            return served;
        }
        let (outcome, with_token) = self.ask(repository).await;
        let mut kept = self.kept.lock().unwrap_or_else(PoisonError::into_inner);
        let before = kept.remove(repository);
        let now = match outcome {
            Ok(mut read) => {
                read.read_at = time::now_unix();
                read.stale = None;
                Kept {
                    read: Some(read),
                    error: None,
                    until: Instant::now()
                        + self.fresh.unwrap_or_else(|| self.fresh_for(with_token)),
                    failures: 0,
                }
            }
            Err(error) => {
                let failures = before
                    .as_ref()
                    .map_or(0, |kept| kept.failures)
                    .saturating_add(1);
                let wait = backoff(
                    self.retry.unwrap_or_else(|| self.host.retry(with_token)),
                    failures,
                );
                Kept {
                    read: before.and_then(|kept| kept.read),
                    error: Some(error),
                    // A host that limits the rate is not asked before its
                    // own time either.
                    until: Instant::now() + self.fetch.paused().map_or(wait, |left| left.max(wait)),
                    failures,
                }
            }
        };
        let answer = now.answer();
        kept.insert(repository.to_string(), now);
        drop(kept);
        answer.unwrap_or_else(|| {
            Err(ProviderError::Unreachable(format!(
                "{}: {repository} could not be read",
                self.host.provider()
            )))
        })
    }
}

#[async_trait]
impl<H: Host> ProjectSource for Projects<H> {
    fn name(&self) -> String {
        self.inner.name.clone()
    }

    fn repositories(&self) -> Vec<String> {
        self.inner.chosen.repositories.clone()
    }

    fn decision_label(&self) -> String {
        self.inner.chosen.decision_label.clone()
    }

    async fn project(&self, repository: &str) -> ProviderResult<ProjectRead> {
        let inner = &self.inner;
        if !inner
            .chosen
            .repositories
            .iter()
            .any(|own| own == repository)
        {
            return Err(ProviderError::NotFound(format!(
                "{}: {repository} is not one of this service's repositories",
                inner.host.provider()
            )));
        }
        if let Some(served) = inner.served(repository) {
            return served;
        }
        // Always in a task of its own: whoever asked may stop waiting, and
        // the reading still ends and is kept for the next one who asks.
        let reading = self.inner.clone();
        let repository = repository.to_string();
        if let Some(mut last) = inner.last(&repository) {
            // There is a reading, only due: a screen does not wait for the
            // host. It is served and read again behind, once. Nothing reads
            // projects on a clock, so it may be days old: it goes out
            // marked as an older reading, and the screens say when it was
            // read and never show it as what the host says now.
            if last.stale.is_none() {
                last.stale = Some(format!(
                    "{}: this reading is due and is being read again",
                    inner.host.provider()
                ));
            }
            let started = inner
                .behind
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .insert(repository.clone());
            if started {
                tokio::spawn(async move {
                    // Taken out of the set however the task ends, a panic
                    // included: otherwise the repository would never be
                    // read again.
                    let _done = Behind {
                        set: &reading.behind,
                        repository: &repository,
                    };
                    let _ = reading.refresh(&repository).await;
                });
            }
            return Ok(last);
        }
        // Nothing was ever read: this one waits for the first reading.
        let inner = reading;
        tokio::spawn(async move { inner.refresh(&repository).await })
            .await
            .unwrap_or_else(|_| {
                Err(ProviderError::Unreachable(
                    "the reading of a project stopped before its end".into(),
                ))
            })
    }
}

/// How a host's lists are paged.
#[derive(Clone, Copy)]
pub(crate) struct Paging {
    /// The name of the page size parameter (`per_page`, `limit`).
    pub(crate) size_key: &'static str,
    /// The page size asked for.
    pub(crate) size: usize,
    /// Whether the `Link` header alone says there is a next page.
    pub(crate) link_only: bool,
}

/// The fewest items asked for in one page, when pages are made smaller.
const SMALLEST_PAGE: usize = 5;

/// Reads a list page by page, up to `max_pages` pages of the host's usual
/// size: the items, each cut down by `item`, and whether the list ended
/// within the limit. `what` names the list in an error.
///
/// A page longer than an answer may be is not the end of the project: the
/// list is asked for again from its start in pages a quarter of the size,
/// down to [`SMALLEST_PAGE`] items, still up to the same number of items.
/// When `thrifty` (every request counts against a small allowance), it is
/// made smaller once only, and read for `max_pages` pages of the smaller
/// size. What still does not fit is left out: the list comes back cut,
/// with what was read before it, and the project says it was read in part.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn pages(
    fetch: &Fetch,
    auth: &Auth,
    provider: &str,
    url: &Url,
    paging: Paging,
    max_pages: usize,
    what: &str,
    item: fn(&mut Value),
    thrifty: bool,
) -> ProviderResult<Listed<Value>> {
    let most = paging.size * max_pages;
    let mut size = paging.size;
    let smallest = if thrifty {
        (paging.size / 4).max(SMALLEST_PAGE)
    } else {
        SMALLEST_PAGE
    };
    'list: loop {
        let mut items: Vec<Value> = Vec::new();
        let pages = if thrifty {
            max_pages
        } else {
            most.div_ceil(size)
        };
        for page in 1..=pages {
            let mut url = url.clone();
            url.query_pairs_mut()
                .append_pair(paging.size_key, &size.to_string())
                .append_pair("page", &page.to_string());
            let answer: Page = match fetch.try_get(url, auth, Shape::Each(item)).await {
                Ok(answer) => answer,
                Err(Trouble::TooLong) if size > smallest => {
                    size = (size / 4).max(smallest);
                    continue 'list;
                }
                // Not even the smallest page fits: this part is left out.
                Err(Trouble::TooLong) => return Ok(Listed::cut(items)),
                Err(Trouble::Failed(error)) => return Err(error),
            };
            let listed = answer.body.as_array().ok_or_else(|| {
                ProviderError::Invalid(format!("{provider}: unexpected response, no {what} list"))
            })?;
            items.extend(listed.iter().cloned());
            let more = if listed.is_empty() {
                false
            } else if paging.link_only {
                answer.next.is_some()
            } else {
                match answer.total {
                    Some(total) => (items.len() as u64) < total,
                    None => answer.next.is_some() || listed.len() >= size,
                }
            };
            if !more {
                return Ok(Listed::whole(items));
            }
        }
        return Ok(Listed::cut(items));
    }
}

/// Reads the newest `size` items of a list, one page: `None` when even
/// [`SMALLEST_PAGE`] of them are longer than an answer may be, which
/// leaves that part of the project out instead of the whole of it.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn newest(
    fetch: &Fetch,
    auth: &Auth,
    provider: &str,
    url: &Url,
    size_key: &str,
    size: usize,
    what: &str,
    item: fn(&mut Value),
) -> ProviderResult<Option<Vec<Value>>> {
    for size in [size, SMALLEST_PAGE.min(size)] {
        let mut url = url.clone();
        url.query_pairs_mut()
            .append_pair(size_key, &size.to_string());
        match fetch.try_get(url, auth, Shape::Each(item)).await {
            Ok(answer) => {
                return answer.body.as_array().cloned().map(Some).ok_or_else(|| {
                    ProviderError::Invalid(format!(
                        "{provider}: unexpected response, no {what} list"
                    ))
                })
            }
            Err(Trouble::TooLong) => {}
            Err(Trouble::Failed(error)) => return Err(error),
        }
    }
    Ok(None)
}

/// `base` followed by `path` (which starts with `/`), as an address.
pub(crate) fn address(provider: &str, base: &str, path: &str) -> ProviderResult<Url> {
    Url::parse(&format!("{base}{path}")).map_err(|_| {
        ProviderError::Invalid(format!("{provider}: the service's url is not an address"))
    })
}

/// Whether `text` is a commit id: 7 to 64 hexadecimal digits.
pub(crate) fn is_commit(text: &str) -> bool {
    (7..=64).contains(&text.len()) && text.bytes().all(|byte| byte.is_ascii_hexdigit())
}

/// The string at `key`, when it is one and not blank.
pub(crate) fn text(value: &Value, key: &str) -> Option<String> {
    value
        .get(key)
        .and_then(Value::as_str)
        .filter(|text| !text.trim().is_empty())
        .map(str::to_string)
}

/// The address at `key`, kept only when it is `http` or `https`: a link a
/// front end may draw.
pub(crate) fn link(value: &Value, key: &str) -> Option<String> {
    text(value, key).filter(|url| url.starts_with("https://") || url.starts_with("http://"))
}

#[cfg(test)]
mod tests;
