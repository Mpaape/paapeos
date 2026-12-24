//! Model sources for the machine-learning module.

use crate::http::{
    base, bearer, expect, json, json_with_headers, next_link, redirect_allowed, text,
};
use async_trait::async_trait;
use paapeos_core::model::{time, Model, ModelTransfer, ModelTransferState, ModelTransfers};
use paapeos_core::ports::{ModelProvider, ProviderError, ProviderResult};
use reqwest::{Client, Url};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

/// Most pages read from one source: a hub lists at most this many pages of
/// models, so a wrong filter cannot make paapeOS read a whole public hub.
const MAX_PAGES: usize = 10;

/// Any server that implements `GET /v1/models` (Ollama, llama.cpp, vLLM, mistral.rs...).
pub struct OpenAiCompatible {
    client: Client,
    url: String,
    name: String,
    api_key_file: Option<PathBuf>,
}

impl OpenAiCompatible {
    /// A server at `url`, shown as `name` (the address when `None`).
    /// `api_key_file`, when set, is sent as a bearer token.
    pub fn new(
        client: Client,
        url: &str,
        name: Option<&str>,
        api_key_file: Option<PathBuf>,
    ) -> OpenAiCompatible {
        let url = base(url);
        OpenAiCompatible {
            name: name.map(str::to_string).unwrap_or_else(|| url.clone()),
            client,
            url,
            api_key_file,
        }
    }
}

#[async_trait]
impl ModelProvider for OpenAiCompatible {
    fn name(&self) -> String {
        self.name.clone()
    }

    async fn models(&self) -> ProviderResult<Vec<Model>> {
        let request = self.client.get(format!("{}/v1/models", self.url));
        let request = bearer(request, self.api_key_file.as_deref(), "API key").await?;
        parse_openai_models(&json(request, "model server").await?)
    }
}

/// Reads `GET /v1/models`.
///
/// # Errors
///
/// [`ProviderError::Invalid`] when the body has no `data` list.
pub fn parse_openai_models(body: &Value) -> ProviderResult<Vec<Model>> {
    let mut models: Vec<Model> = expect(body.get("data"), "model server", "model")?
        .iter()
        .filter_map(|item| {
            Some(Model {
                id: text(item, "/id")?,
                owner: text(item, "/owned_by"),
                ..Model::default()
            })
        })
        .collect();
    models.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(models)
}

const HUGGING_FACE: &str = "https://huggingface.co";

/// Any hub that speaks the Hugging Face Hub API: huggingface.co itself or a
/// self-hosted one (Hangar, `KohakuHub`, Olah...).
pub struct Hub {
    client: Client,
    url: String,
    name: String,
    author: Option<String>,
    token_file: Option<PathBuf>,
}

impl Hub {
    /// A hub at `url` (huggingface.co when `None`), shown as `name`.
    /// `author` limits the list to one user or organization, and
    /// `token_file`, when set, is sent as a bearer token.
    pub fn new(
        client: Client,
        url: Option<&str>,
        name: Option<&str>,
        author: Option<&str>,
        token_file: Option<PathBuf>,
    ) -> Hub {
        let url = base(url.unwrap_or(HUGGING_FACE));
        let name = match (name, author) {
            (Some(name), _) => name.to_string(),
            (None, Some(author)) if url == HUGGING_FACE => format!("Hugging Face · {author}"),
            (None, Some(author)) => format!("{url} · {author}"),
            (None, None) => url.clone(),
        };
        Hub {
            client,
            url,
            name,
            author: author.map(str::to_string),
            token_file,
        }
    }
}

#[async_trait]
impl ModelProvider for Hub {
    fn name(&self) -> String {
        self.name.clone()
    }

    fn url(&self) -> Option<String> {
        Some(self.url.clone())
    }

    /// Pages through `GET /api/models` by its `Link` header, at most
    /// `MAX_PAGES` pages, and only on the hub's own address: the token
    /// never goes to a host a `Link` header names.
    async fn models(&self) -> ProviderResult<Vec<Model>> {
        let first = Url::parse(&format!("{}/api/models", self.url))
            .map_err(|_| ProviderError::Invalid("model hub: invalid url".to_string()))?;
        let mut page = first.clone();
        {
            let mut query = page.query_pairs_mut();
            query.append_pair("limit", "1000");
            if let Some(author) = &self.author {
                query.append_pair("author", author);
            }
        }
        let mut models = Vec::new();
        for _ in 0..MAX_PAGES {
            let request = self.client.get(page.clone());
            let request = bearer(request, self.token_file.as_deref(), "hub token").await?;
            let (headers, body) = json_with_headers(request, "model hub").await?;
            models.extend(parse_hub_models(&body, &self.url)?);
            match next_link(&headers).and_then(|next| Url::parse(&next).ok()) {
                Some(next) if redirect_allowed(&first, &next) && next != page => page = next,
                _ => break,
            }
        }
        models.sort_by(|a, b| a.id.cmp(&b.id));
        models.dedup_by(|a, b| a.id == b.id);
        Ok(models)
    }
}

/// Reads one page of `GET /api/models` of a Hugging Face-compatible hub.
///
/// # Errors
///
/// [`ProviderError::Invalid`] when the body is not a list.
pub fn parse_hub_models(body: &Value, hub_url: &str) -> ProviderResult<Vec<Model>> {
    let mut models: Vec<Model> = expect(Some(body), "model hub", "model")?
        .iter()
        .filter_map(|item| {
            let id = text(item, "/id").or_else(|| text(item, "/modelId"))?;
            Some(Model {
                owner: id.split_once('/').map(|(owner, _)| owner.to_string()),
                url: Some(format!("{hub_url}/{id}")),
                id,
                ..Model::default()
            })
        })
        .collect();
    models.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(models)
}

/// A Hangar hub, read through its own API. Unlike the Hugging Face API it
/// mirrors, this one says how much of each repository is really stored.
pub struct Hangar {
    client: Client,
    url: String,
    name: String,
    token_file: Option<PathBuf>,
}

impl Hangar {
    /// A Hangar at `url`, shown as `name` (the address when `None`).
    /// `token_file`, when set, is sent as a bearer token.
    pub fn new(
        client: Client,
        url: &str,
        name: Option<&str>,
        token_file: Option<PathBuf>,
    ) -> Hangar {
        let url = base(url);
        Hangar {
            name: name.map(str::to_string).unwrap_or_else(|| url.clone()),
            client,
            url,
            token_file,
        }
    }
}

#[async_trait]
impl ModelProvider for Hangar {
    fn name(&self) -> String {
        self.name.clone()
    }

    fn url(&self) -> Option<String> {
        Some(self.url.clone())
    }

    /// Pages through `GET /api/hangar/v1/repos`: by `next_cursor` when the
    /// answer has one, else by `offset` while pages come back full. Stops at
    /// `MAX_PAGES`, or when a page brings nothing new (a server that ignores
    /// the offset).
    async fn models(&self) -> ProviderResult<Vec<Model>> {
        const PAGE: usize = 200;
        let mut models: Vec<Model> = Vec::new();
        let mut seen: HashSet<String> = HashSet::new();
        let mut next: Option<(&str, String)> = None;
        for _ in 0..MAX_PAGES {
            let mut request = self
                .client
                .get(format!("{}/api/hangar/v1/repos", self.url))
                .query(&[("limit", PAGE.to_string())]);
            if let Some((key, value)) = &next {
                request = request.query(&[(key, value)]);
            }
            let request = bearer(request, self.token_file.as_deref(), "hub token").await?;
            let body = json(request, "Hangar").await?;
            let page = parse_hangar_repos(&body, &self.url)?;
            let listed = expect(body.get("items"), "Hangar", "repository")?.len();
            let before = seen.len();
            for model in page {
                if seen.insert(model.id.clone()) {
                    models.push(model);
                }
            }
            if seen.len() == before {
                break;
            }
            next = match text(&body, "/next_cursor").filter(|cursor| !cursor.is_empty()) {
                Some(cursor) => Some(("cursor", cursor)),
                None if listed >= PAGE => Some(("offset", seen.len().to_string())),
                None => break,
            };
        }
        models.sort_by(|a, b| a.id.cmp(&b.id));
        Ok(models)
    }

    /// Reads the file downloads (`pull.file` jobs) of `GET
    /// /api/hangar/v1/jobs`, one status at a time and concurrently: the
    /// running and pending ones, at most `MAX_PAGES` pages of each, and the
    /// newest 100 failed and 100 finished ones. See [`parse_hangar_jobs`]
    /// for what is kept.
    async fn transfers(&self) -> ProviderResult<ModelTransfers> {
        let (running, pending, failed, finished) = futures::join!(
            self.jobs("running", 100, MAX_PAGES),
            self.jobs("pending", JOB_PAGE, MAX_PAGES),
            self.jobs("failed", LATEST, 1),
            self.jobs("succeeded", LATEST, 1),
        );
        let (mut jobs, all_running) = running?;
        let (pending, all_pending) = pending?;
        jobs.extend(pending);
        jobs.extend(failed?.0);
        jobs.extend(finished?.0);
        Ok(parse_hangar_jobs(
            &jobs,
            &self.url,
            time::now_unix(),
            all_running && all_pending,
        ))
    }
}

/// The most jobs Hangar's API gives in one page.
const JOB_PAGE: usize = 500;
/// How many of the newest failed and finished jobs are read.
const LATEST: usize = 100;
/// The most transfers a queue lists; the counts cover every one read.
pub const MAX_TRANSFERS: usize = 50;
/// How lately a transfer must have finished to be listed as done: a day.
pub const RECENT_SECONDS: u64 = 24 * 3600;

impl Hangar {
    /// The file download jobs with `status`, newest first, following
    /// `next_cursor` for at most `pages` pages of `limit`. Also says whether
    /// the list was read to its end.
    async fn jobs(
        &self,
        status: &str,
        limit: usize,
        pages: usize,
    ) -> ProviderResult<(Vec<Value>, bool)> {
        let limit = limit.to_string();
        let mut jobs = Vec::new();
        let mut cursor: Option<String> = None;
        for _ in 0..pages {
            let mut request = self
                .client
                .get(format!("{}/api/hangar/v1/jobs", self.url))
                .query(&[
                    ("kind", "pull.file"),
                    ("status", status),
                    ("limit", limit.as_str()),
                ]);
            if let Some(cursor) = &cursor {
                request = request.query(&[("cursor", cursor)]);
            }
            let request = bearer(request, self.token_file.as_deref(), "hub token").await?;
            let body = json(request, "Hangar").await.map_err(|error| match error {
                ProviderError::NotFound(message) => ProviderError::NotFound(format!(
                    "{message}: this Hangar has no job list (GET /api/hangar/v1/jobs)"
                )),
                other => other,
            })?;
            let page = expect(body.get("items"), "Hangar", "job")?;
            jobs.extend(page.iter().cloned());
            match text(&body, "/next_cursor").filter(|next| !next.is_empty()) {
                Some(next) if !page.is_empty() && cursor.as_ref() != Some(&next) => {
                    cursor = Some(next);
                }
                Some(_) if !page.is_empty() => return Ok((jobs, false)),
                _ => return Ok((jobs, true)),
            }
        }
        Ok((jobs, false))
    }
}

/// One job, read, with what it is sorted and compared by.
struct Job {
    transfer: ModelTransfer,
    id: String,
    created: u64,
    run_after: u64,
    finished: u64,
}

impl Job {
    fn rank(&self) -> u8 {
        match self.transfer.state {
            ModelTransferState::Running => 0,
            ModelTransferState::Failed => 1,
            ModelTransferState::Deferred => 2,
            ModelTransferState::Unknown => 3,
            ModelTransferState::Done => 4,
            _ => 5,
        }
    }

    /// Running ones and the line oldest first; what ended, latest first.
    fn order(&self, other: &Job) -> std::cmp::Ordering {
        self.rank()
            .cmp(&other.rank())
            .then_with(|| match self.transfer.state {
                ModelTransferState::Failed
                | ModelTransferState::Done
                | ModelTransferState::Unknown => {
                    (other.finished, other.created).cmp(&(self.finished, self.created))
                }
                _ => (self.run_after, self.created, &self.id).cmp(&(
                    other.run_after,
                    other.created,
                    &other.id,
                )),
            })
    }
}

/// The longest reason from the source kept for a transfer.
const ISSUE_LIMIT: usize = 200;

fn short(text: &str) -> String {
    let text = text.trim();
    match text.char_indices().nth(ISSUE_LIMIT) {
        Some((cut, _)) => format!("{}…", &text[..cut]),
        None => text.to_string(),
    }
}

fn seconds(value: &Value, pointer: &str) -> u64 {
    text(value, pointer)
        .and_then(|stamp| time::unix(&stamp))
        .unwrap_or(0)
}

fn read_job(item: &Value, hub_url: &str, now: u64) -> Option<Job> {
    let number = |pointer: &str| item.pointer(pointer).and_then(Value::as_u64);
    let model = text(item, "/payload/repo").or_else(|| text(item, "/payload/upstream_repo"))?;
    let attempts = number("/attempts").unwrap_or(0);
    let run_after = seconds(item, "/run_after");
    let state = match text(item, "/status").as_deref() {
        Some("running") => ModelTransferState::Running,
        Some("pending") if attempts > 0 || run_after > now => ModelTransferState::Deferred,
        Some("pending") => ModelTransferState::Queued,
        Some("failed") => ModelTransferState::Failed,
        Some("succeeded") => ModelTransferState::Done,
        Some("cancelled") => ModelTransferState::Cancelled,
        _ => ModelTransferState::Unknown,
    };
    let running = state == ModelTransferState::Running;
    let total_bytes = number("/progress/bytes_total")
        .filter(|total| *total > 0)
        .or_else(|| number("/payload/size"));
    let done_bytes = match (state, number("/progress/bytes_done")) {
        (ModelTransferState::Done, Some(0) | None) => total_bytes,
        (_, done) => done,
    };
    // Speeds come as whole or fractional numbers; only a running job has one.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let bytes_per_second = item
        .pointer("/progress/rate")
        .and_then(Value::as_f64)
        .filter(|rate| running && rate.is_finite() && *rate >= 1.0)
        .map(|rate| rate.round() as u64);
    let finished_at = text(item, "/finished_at");
    Some(Job {
        id: text(item, "/id").unwrap_or_default(),
        created: seconds(item, "/created_at"),
        finished: seconds(item, "/finished_at"),
        run_after,
        transfer: ModelTransfer {
            url: Some(format!("{hub_url}/{model}")),
            model,
            file: text(item, "/payload/path"),
            state,
            done_bytes,
            total_bytes,
            bytes_per_second,
            eta_seconds: number("/progress/eta_seconds").filter(|_| running),
            issue: text(item, "/error")
                .filter(|error| !error.trim().is_empty())
                .map(|error| short(&error)),
            finished_at,
        },
    })
}

/// Reads the jobs of Hangar's `GET /api/hangar/v1/jobs` into a queue of
/// model transfers.
///
/// `jobs` are the `items` of every page read, of any status and in any
/// order; `now` is in unix seconds; `complete` says whether every running
/// and pending job was read. What is kept:
///
/// - file downloads (`pull.file`) only, each job once (by `id`); the jobs
///   of whole pulls, scans and the hub's housekeeping are left out;
/// - `running` is running; `pending` is queued, or deferred when it was
///   tried before or may only run later (`run_after`); `failed` is failed;
///   `succeeded` is done; any other status is unknown, never an error;
/// - a failure only while it is the newest job of its file: a file queued,
///   fetched or failed again since is not failed any more;
/// - done only when it finished within [`RECENT_SECONDS`]; cancelled
///   transfers are left out.
///
/// The counts cover everything kept; `items` holds the first
/// [`MAX_TRANSFERS`]: running, failed, deferred, unknown, done (latest
/// first), then queued (next first).
#[must_use]
pub fn parse_hangar_jobs(
    jobs: &[Value],
    hub_url: &str,
    now: u64,
    complete: bool,
) -> ModelTransfers {
    let mut seen: HashSet<String> = HashSet::new();
    let mut read: Vec<Job> = jobs
        .iter()
        .filter(|item| text(item, "/kind").as_deref() == Some("pull.file"))
        .filter(|item| match text(item, "/id") {
            Some(id) => seen.insert(id),
            None => true,
        })
        .filter_map(|item| read_job(item, hub_url, now))
        .collect();
    // The newest job of each file, by creation and then id.
    let mut newest: HashMap<(String, Option<String>), (u64, String)> = HashMap::new();
    for job in &read {
        let key = (job.transfer.model.clone(), job.transfer.file.clone());
        let candidate = (job.created, job.id.clone());
        let entry = newest.entry(key).or_insert_with(|| candidate.clone());
        if candidate > *entry {
            *entry = candidate;
        }
    }
    read.retain(|job| match job.transfer.state {
        ModelTransferState::Failed => {
            let key = (job.transfer.model.clone(), job.transfer.file.clone());
            newest.get(&key) == Some(&(job.created, job.id.clone()))
        }
        ModelTransferState::Done => {
            job.finished > 0 && now.saturating_sub(job.finished) <= RECENT_SECONDS
        }
        ModelTransferState::Cancelled => false,
        _ => true,
    });
    let count = |state: ModelTransferState| -> u64 {
        read.iter()
            .filter(|job| job.transfer.state == state)
            .count() as u64
    };
    let mut transfers = ModelTransfers {
        running: count(ModelTransferState::Running),
        queued: count(ModelTransferState::Queued),
        deferred: count(ModelTransferState::Deferred),
        failed: count(ModelTransferState::Failed),
        done: count(ModelTransferState::Done),
        total: read.len() as u64,
        complete,
        items: Vec::new(),
    };
    read.sort_by(Job::order);
    transfers.items = read
        .into_iter()
        .take(MAX_TRANSFERS)
        .map(|job| job.transfer)
        .collect();
    transfers
}

/// Reads one page of Hangar's `GET /api/hangar/v1/repos`.
///
/// # Errors
///
/// [`ProviderError::Invalid`] when the body has no `items` list.
pub fn parse_hangar_repos(body: &Value, hub_url: &str) -> ProviderResult<Vec<Model>> {
    let mut models: Vec<Model> = expect(body.get("items"), "Hangar", "repository")?
        .iter()
        .filter_map(|item| {
            let id = text(item, "/id")?;
            let mirrored = item.get("mirror").and_then(Value::as_bool).unwrap_or(false);
            Some(Model {
                owner: text(item, "/namespace"),
                url: Some(format!("{hub_url}/{id}")),
                stored_bytes: item.get("present_bytes").and_then(Value::as_u64),
                total_bytes: item.get("size_bytes").and_then(Value::as_u64),
                copy_state: if mirrored {
                    text(item, "/mirror_status/status")
                } else {
                    Some("own".to_string())
                },
                id,
            })
        })
        .collect();
    models.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(models)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::sync::{Arc, Mutex};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    fn fixture(name: &str) -> Value {
        let path = format!(
            "{}/tests/fixtures/hangar/{name}.json",
            env!("CARGO_MANIFEST_DIR")
        );
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap()
    }

    /// The jobs of every fixture page, as the adapter gathers them.
    fn every_job() -> Vec<Value> {
        [
            "jobs-running",
            "jobs-pending-1",
            "jobs-pending-2",
            "jobs-failed",
            "jobs-succeeded",
        ]
        .iter()
        .flat_map(|name| fixture(name)["items"].as_array().unwrap().clone())
        .collect()
    }

    fn at(stamp: &str) -> u64 {
        time::unix(stamp).unwrap()
    }

    #[test]
    fn a_hangar_queue_says_what_runs_waits_failed_and_finished() {
        let queue = parse_hangar_jobs(&every_job(), "http://h", at("2026-12-01T13:00:00Z"), true);
        assert_eq!(
            (
                queue.running,
                queue.queued,
                queue.deferred,
                queue.failed,
                queue.done
            ),
            (1, 2, 2, 1, 1)
        );
        assert_eq!(queue.total, 7);
        assert!(queue.complete);
        let states: Vec<(ModelTransferState, &str)> = queue
            .items
            .iter()
            .map(|item| (item.state, item.file.as_deref().unwrap_or("")))
            .collect();
        assert_eq!(
            states,
            vec![
                (
                    ModelTransferState::Running,
                    "Q4_K_M/big-model-Q4_K_M-00002-of-00003.gguf"
                ),
                (ModelTransferState::Failed, "model.safetensors"),
                (
                    ModelTransferState::Deferred,
                    "BF16/big-model-BF16-00001-of-00002.gguf"
                ),
                (ModelTransferState::Deferred, "model.safetensors"),
                (ModelTransferState::Done, "Q8_0/big-model-Q8_0.gguf"),
                (
                    ModelTransferState::Queued,
                    "Q4_K_M/big-model-Q4_K_M-00001-of-00003.gguf"
                ),
                (
                    ModelTransferState::Queued,
                    "Q4_K_M/big-model-Q4_K_M-00003-of-00003.gguf"
                ),
            ]
        );
        let running = &queue.items[0];
        assert_eq!(running.model, "example/big-model-GGUF");
        assert_eq!(
            running.url.as_deref(),
            Some("http://h/example/big-model-GGUF")
        );
        assert_eq!(running.done_bytes, Some(10_000_000_000));
        assert_eq!(running.total_bytes, Some(40_000_000_000));
        assert_eq!(running.progress_percent(), Some(25.0));
        assert_eq!(running.bytes_per_second, Some(22_976_600));
        assert_eq!(running.eta_seconds, Some(1300));
        // A failure says why; one interrupted keeps its progress and its last
        // error, without a speed it no longer has.
        assert!(queue.items[1].issue.as_deref().unwrap().contains("lease"));
        let interrupted = &queue.items[2];
        assert_eq!(interrupted.progress_percent(), Some(4.0));
        assert_eq!(interrupted.bytes_per_second, None);
        assert_eq!(interrupted.eta_seconds, None);
        assert!(interrupted
            .issue
            .as_deref()
            .unwrap()
            .contains("connection reset"));
        // Never started: the size comes from the request, nothing is done.
        let waiting = &queue.items[5];
        assert_eq!(waiting.total_bytes, Some(45_000_000_000));
        assert_eq!(waiting.done_bytes, Some(0));
        let done = &queue.items[4];
        assert_eq!(done.finished_at.as_deref(), Some("2026-12-01T12:30:00.5Z"));
        assert_eq!(done.progress_percent(), Some(100.0));
    }

    #[test]
    fn a_failure_fetched_again_since_and_an_old_finish_are_left_out() {
        let queue = parse_hangar_jobs(&every_job(), "http://h", at("2026-12-01T13:00:00Z"), true);
        assert!(!queue
            .items
            .iter()
            .any(|item| item.model == "example/old-model"));
        let q8: Vec<ModelTransferState> = queue
            .items
            .iter()
            .filter(|item| item.file.as_deref() == Some("Q8_0/big-model-Q8_0.gguf"))
            .map(|item| item.state)
            .collect();
        assert_eq!(q8, vec![ModelTransferState::Done]);
        // A day and a bit later, the finish is no longer recent.
        let later = parse_hangar_jobs(&every_job(), "http://h", at("2026-12-02T13:00:00Z"), true);
        assert_eq!(later.done, 0);
        assert_eq!(later.failed, 1);
    }

    #[test]
    fn unknown_states_other_jobs_and_repeats_never_fail_the_queue() {
        let job = |id: &str, kind: &str, status: Option<&str>| {
            let mut job = json!({"id": id, "kind": kind, "created_at": "2026-12-01T10:00:00Z",
                                 "payload": {"repo": "example/tiny-model", "path": id},
                                 "progress": {"bytes_done": 0, "bytes_total": 0, "rate": 0}});
            if let Some(status) = status {
                job["status"] = json!(status);
            }
            job
        };
        let jobs = vec![
            job("a", "pull.file", Some("verifying")),
            job("a", "pull.file", Some("verifying")),
            job("b", "pull.file", None),
            job("c", "pull.file", Some("cancelled")),
            job("d", "scan", Some("running")),
            job("e", "pull", Some("running")),
            json!({"id": "f", "kind": "pull.file", "status": "running", "payload": {}}),
        ];
        let queue = parse_hangar_jobs(&jobs, "http://h", at("2026-12-01T13:00:00Z"), false);
        assert_eq!(queue.total, 2);
        assert_eq!(queue.running, 0);
        assert!(!queue.complete);
        assert!(queue
            .items
            .iter()
            .all(|item| item.state == ModelTransferState::Unknown));
        assert!(parse_hangar_jobs(&[], "http://h", 0, true).items.is_empty());
    }

    #[test]
    fn a_long_queue_lists_the_first_ones_and_counts_them_all() {
        let jobs: Vec<Value> = (0..120)
            .map(|index| {
                json!({"id": format!("job-{index:03}"), "kind": "pull.file", "status": "pending",
                       "attempts": 0, "created_at": "2026-12-01T10:00:00Z",
                       "run_after": format!("2026-12-01T10:{:02}:{:02}Z", index / 60, index % 60),
                       "payload": {"repo": "example/many-files", "path": format!("part-{index:03}"),
                                   "size": 10},
                       "progress": {"bytes_done": 0, "bytes_total": 0}})
            })
            .collect();
        let queue = parse_hangar_jobs(&jobs, "http://h", at("2026-12-01T13:00:00Z"), true);
        assert_eq!(queue.queued, 120);
        assert_eq!(queue.total, 120);
        assert_eq!(queue.items.len(), MAX_TRANSFERS);
        assert_eq!(queue.items[0].file.as_deref(), Some("part-000"));
        assert_eq!(queue.items[49].file.as_deref(), Some("part-049"));
    }

    #[test]
    fn a_long_reason_is_cut() {
        let reason = "x".repeat(500);
        let cut = short(&reason);
        assert_eq!(cut.chars().count(), ISSUE_LIMIT + 1);
        assert!(cut.ends_with('…'));
        assert_eq!(short("  fine  "), "fine");
    }

    /// What a [`fake`] server answers: a status and a JSON body for each
    /// request target (path and query).
    type Route = Arc<dyn Fn(&str) -> (u16, String) + Send + Sync>;

    /// A small HTTP server on a free local port. It answers every request
    /// with `route` and keeps each request's target and `Authorization`
    /// header, in order.
    async fn fake(route: Route) -> (String, Arc<Mutex<Vec<(String, String)>>>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let asked: Arc<Mutex<Vec<(String, String)>>> = Arc::default();
        let log = asked.clone();
        tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                let (route, log) = (route.clone(), log.clone());
                tokio::spawn(async move {
                    let mut head = Vec::new();
                    let mut chunk = [0u8; 4096];
                    while !head.windows(4).any(|window| window == b"\r\n\r\n") {
                        match stream.read(&mut chunk).await {
                            Ok(0) | Err(_) => return,
                            Ok(read) => head.extend_from_slice(&chunk[..read]),
                        }
                    }
                    let head = String::from_utf8_lossy(&head).to_string();
                    let target = head.split_whitespace().nth(1).unwrap_or("/").to_string();
                    let authorization = head
                        .lines()
                        .find_map(|line| {
                            let (name, value) = line.split_once(':')?;
                            name.eq_ignore_ascii_case("authorization")
                                .then(|| value.trim().to_string())
                        })
                        .unwrap_or_default();
                    log.lock().unwrap().push((target.clone(), authorization));
                    let (status, body) = route(&target);
                    let response = format!(
                        "HTTP/1.1 {status} Fake\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    let _ = stream.write_all(response.as_bytes()).await;
                    let _ = stream.shutdown().await;
                });
            }
        });
        (format!("http://{address}"), asked)
    }

    /// A Hangar at `url` that reads its token from a file of its own.
    fn hangar_at(files: &tempfile::TempDir, url: &str) -> Hangar {
        static FILES: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let path = files.path().join(format!(
            "paapeos-hangar-token-{}-{}",
            std::process::id(),
            FILES.fetch_add(1, std::sync::atomic::Ordering::SeqCst)
        ));
        std::fs::write(&path, "read-token\n").unwrap();
        Hangar::new(Client::new(), url, Some("Hub"), Some(path))
    }

    const REPOS: &str =
        r#"{"items": [{"id": "example/tiny-model", "namespace": "example", "mirror": false}]}"#;

    /// Answers like a Hangar with a job list, page by page.
    fn hangar_route(target: &str) -> (u16, String) {
        let page = |name: &str| (200, fixture(name).to_string());
        if target.starts_with("/api/hangar/v1/repos") {
            return (200, REPOS.to_string());
        }
        if !target.starts_with("/api/hangar/v1/jobs?") || !target.contains("kind=pull.file") {
            return (404, "{}".to_string());
        }
        if target.contains("status=running") {
            page("jobs-running")
        } else if target.contains("status=pending") && target.contains("cursor=page-2") {
            page("jobs-pending-2")
        } else if target.contains("status=pending") {
            page("jobs-pending-1")
        } else if target.contains("status=failed") {
            page("jobs-failed")
        } else if target.contains("status=succeeded") {
            page("jobs-succeeded")
        } else {
            (
                400,
                r#"{"detail": "status must be pending, running, succeeded, failed or cancelled."}"#
                    .to_string(),
            )
        }
    }

    #[tokio::test]
    async fn the_queue_is_read_from_the_job_list_with_the_read_token() {
        let files = tempfile::TempDir::with_prefix("paapeos-hangar-").unwrap();
        let (url, asked) = fake(Arc::new(hangar_route)).await;
        let hangar = hangar_at(&files, &url);
        assert_eq!(hangar.url().as_deref(), Some(url.as_str()));
        let queue = hangar.transfers().await.unwrap();
        // The clock is long past the fixtures: nothing finished recently.
        assert_eq!(
            (
                queue.running,
                queue.queued,
                queue.deferred,
                queue.failed,
                queue.done
            ),
            (1, 2, 2, 1, 0)
        );
        assert!(queue.complete);
        assert_eq!(queue.items[0].state, ModelTransferState::Running);
        let asked = asked.lock().unwrap().clone();
        assert_eq!(asked.len(), 5, "{asked:?}");
        assert!(asked
            .iter()
            .all(|(_, authorization)| authorization == "Bearer read-token"));
        let targets: Vec<&str> = asked.iter().map(|(target, _)| target.as_str()).collect();
        for expected in [
            "/api/hangar/v1/jobs?kind=pull.file&status=running&limit=100",
            "/api/hangar/v1/jobs?kind=pull.file&status=pending&limit=500",
            "/api/hangar/v1/jobs?kind=pull.file&status=pending&limit=500&cursor=page-2",
            "/api/hangar/v1/jobs?kind=pull.file&status=failed&limit=100",
            "/api/hangar/v1/jobs?kind=pull.file&status=succeeded&limit=100",
        ] {
            assert!(targets.contains(&expected), "{expected} not in {targets:?}");
        }
    }

    #[tokio::test]
    async fn a_hangar_without_a_job_list_still_lists_its_models() {
        let files = tempfile::TempDir::with_prefix("paapeos-hangar-").unwrap();
        let route: Route = Arc::new(|target: &str| {
            if target.starts_with("/api/hangar/v1/repos") {
                (200, REPOS.to_string())
            } else {
                (404, r#"{"detail": "not found"}"#.to_string())
            }
        });
        let (url, _) = fake(route).await;
        let hangar = hangar_at(&files, &url);
        let models = hangar.models().await.unwrap();
        assert_eq!(models[0].id, "example/tiny-model");
        let error = hangar.transfers().await.unwrap_err();
        assert!(matches!(error, ProviderError::NotFound(_)), "{error}");
        assert!(error.to_string().contains("no job list"), "{error}");
    }

    #[tokio::test]
    async fn a_failing_job_list_is_an_error_not_an_empty_queue() {
        let files = tempfile::TempDir::with_prefix("paapeos-hangar-").unwrap();
        let broken: Route = Arc::new(|target: &str| {
            if target.contains("status=failed") {
                (500, "{}".to_string())
            } else {
                hangar_route(target)
            }
        });
        let (url, _) = fake(broken).await;
        let error = hangar_at(&files, &url).transfers().await.unwrap_err();
        assert!(matches!(error, ProviderError::Unreachable(_)), "{error}");
        let refused: Route = Arc::new(|_: &str| (401, "{}".to_string()));
        let (url, _) = fake(refused).await;
        let error = hangar_at(&files, &url).transfers().await.unwrap_err();
        assert!(matches!(error, ProviderError::Unauthorized(_)), "{error}");
        let garbled: Route = Arc::new(|_: &str| (200, r#"{"detail": "x"}"#.to_string()));
        let (url, _) = fake(garbled).await;
        let error = hangar_at(&files, &url).transfers().await.unwrap_err();
        assert!(matches!(error, ProviderError::Invalid(_)), "{error}");
    }

    #[tokio::test]
    async fn a_server_that_ignores_the_cursor_is_read_once_and_counted_once() {
        let files = tempfile::TempDir::with_prefix("paapeos-hangar-").unwrap();
        let stuck: Route = Arc::new(|target: &str| {
            if target.contains("status=pending") {
                (200, fixture("jobs-pending-1").to_string())
            } else {
                hangar_route(target)
            }
        });
        let (url, asked) = fake(stuck).await;
        let queue = hangar_at(&files, &url).transfers().await.unwrap();
        assert!(!queue.complete);
        assert_eq!((queue.queued, queue.deferred), (1, 2));
        let pending = asked
            .lock()
            .unwrap()
            .iter()
            .filter(|(target, _)| target.contains("status=pending"))
            .count();
        assert_eq!(pending, 2);
    }

    #[test]
    fn a_hangar_repo_says_how_much_is_really_stored() {
        let body = json!({"items": [
            {"id": "b/mirrored", "namespace": "b", "mirror": true, "mirror_status": {"status": "partial"},
             "present_bytes": 0, "size_bytes": 5000},
            {"id": "a/mine", "namespace": "a", "mirror": false, "present_bytes": 7, "size_bytes": 7}
        ]});
        let models = parse_hangar_repos(&body, "http://h").unwrap();
        assert_eq!(models[0].id, "a/mine");
        assert_eq!(models[0].copy_state.as_deref(), Some("own"));
        assert_eq!(models[1].stored_bytes, Some(0));
        assert_eq!(models[1].total_bytes, Some(5000));
        assert_eq!(models[1].copy_state.as_deref(), Some("partial"));
        assert_eq!(models[1].url.as_deref(), Some("http://h/b/mirrored"));
    }

    #[test]
    fn reads_an_openai_model_list() {
        let body = json!({"object": "list", "data": [{"id": "zeta", "owned_by": "library"}, {"id": "alpha"}]});
        let models = parse_openai_models(&body).unwrap();
        assert_eq!(models[0].id, "alpha");
        assert_eq!(models[1].owner.as_deref(), Some("library"));
    }

    #[test]
    fn an_unexpected_body_is_an_error_not_an_empty_list() {
        for error in [
            parse_openai_models(&json!({"error": "x"})).unwrap_err(),
            parse_hub_models(&json!({"error": "x"}), "http://h").unwrap_err(),
            parse_hangar_repos(&json!({"detail": "x"}), "http://h").unwrap_err(),
        ] {
            assert!(matches!(error, ProviderError::Invalid(_)), "{error}");
        }
        assert!(parse_openai_models(&json!({"data": []}))
            .unwrap()
            .is_empty());
    }

    #[test]
    fn reads_hub_models_and_links_them_to_their_own_hub() {
        let body = json!([{"id": "someone/tiny-model", "private": false}]);
        let models = parse_hub_models(&body, "http://hub.example.test").unwrap();
        assert_eq!(models[0].owner.as_deref(), Some("someone"));
        assert_eq!(
            models[0].url.as_deref(),
            Some("http://hub.example.test/someone/tiny-model")
        );
    }

    #[test]
    fn a_hub_is_named_after_what_is_known_about_it() {
        let client = Client::new();
        let named = Hub::new(client.clone(), Some("http://h"), Some("Hangar"), None, None);
        assert_eq!(named.name(), "Hangar");
        let author = Hub::new(client.clone(), None, None, Some("someone"), None);
        assert_eq!(author.name(), "Hugging Face · someone");
        let bare = Hub::new(client, Some("http://h/"), None, None, None);
        assert_eq!(bare.name(), "http://h");
    }
}
