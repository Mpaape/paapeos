//! An image generator on a ComfyUI server (ADR 29).
//!
//! Written from ComfyUI's server routes as documented at
//! <https://docs.comfy.org/development/comfyui-server/comms_routes> and in
//! `server.py` of release 0.49.2:
//!
//! - `GET /models/checkpoints`: the checkpoints a workflow may load;
//! - `POST /prompt` with `{"prompt", "client_id", "extra_data"}`, answering
//!   `{"prompt_id", "number", "node_errors"}`, or `400` with `error` and
//!   `node_errors`;
//! - `GET /queue`: `queue_running` and `queue_pending`, each item a list
//!   whose second element is the job's id and whose fourth its `extra_data`;
//! - `GET /history?max_items=N` and `GET /history/{id}`: per job its
//!   `prompt` (the same list), `outputs` (node id → `images`, each
//!   `{filename, subfolder, type}`) and `status` (`status_str`, `completed`
//!   and `messages`, each `[event, {timestamp, ...}]` in milliseconds);
//! - `GET /view?filename=&subfolder=&type=output`: one result file.
//!
//! ComfyUI has no authentication of its own; keep it on a network only
//! paapeOS reaches. paapeOS adds no content filter: what the generator makes
//! is the operator's policy. This adapter logs nothing.

use crate::http::{base, capped_body, status_error};
use async_trait::async_trait;
use paapeos_core::ports::{ProviderError, ProviderResult};
use paapeos_core::studio::images::{Image, ImageGenerator, ImageJob, JobState, JobTag, IMAGE_MAX};
use reqwest::{Client, RequestBuilder};
use serde_json::{json, Value};

const PRODUCT: &str = "comfyui";
/// The largest JSON answer read, in bytes (a history holds whole workflows).
const ANSWER_MAX: usize = 16 * 1024 * 1024;
/// The key of `extra_data` paapeOS writes its tag under.
const TAG_KEY: &str = "paapeos";
/// The media types a result may have.
const IMAGE_TYPES: [&str; 4] = ["image/png", "image/jpeg", "image/webp", "image/gif"];

/// An [`ImageGenerator`] on a ComfyUI server.
pub struct ComfyUi {
    client: Client,
    url: String,
    /// The `client_id` sent with each job, so its events are paapeOS's.
    client_id: String,
}

impl ComfyUi {
    /// The server at `url`.
    #[must_use]
    pub fn new(client: Client, url: &str) -> ComfyUi {
        ComfyUi {
            client,
            url: base(url),
            client_id: "paapeos".to_string(),
        }
    }

    async fn send(&self, request: RequestBuilder) -> ProviderResult<reqwest::Response> {
        request.send().await.map_err(|error| {
            let message = format!("{PRODUCT}: the server could not be reached");
            if error.is_timeout() {
                ProviderError::Timeout(message)
            } else {
                ProviderError::Unreachable(message)
            }
        })
    }

    async fn json(&self, request: RequestBuilder) -> ProviderResult<Value> {
        let response = self.send(request).await?;
        if !response.status().is_success() {
            return Err(status_error(PRODUCT, response.status().as_u16()));
        }
        let body = capped_body(response, PRODUCT, ANSWER_MAX).await?;
        serde_json::from_slice(&body)
            .map_err(|_| ProviderError::Invalid(format!("{PRODUCT}: the answer is not JSON")))
    }

    async fn queue(&self) -> ProviderResult<Vec<ImageJob>> {
        let queue = self
            .json(self.client.get(format!("{}/queue", self.url)))
            .await?;
        Ok(parse_queue(&queue))
    }
}

#[async_trait]
impl ImageGenerator for ComfyUi {
    async fn models(&self) -> ProviderResult<Vec<String>> {
        let list = self
            .json(self.client.get(format!("{}/models/checkpoints", self.url)))
            .await?;
        let list = list.as_array().ok_or_else(|| {
            ProviderError::Invalid(format!("{PRODUCT}: unexpected response, no model list"))
        })?;
        Ok(list
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect())
    }

    async fn submit(&self, document: Value, tag: &JobTag) -> ProviderResult<String> {
        let body = json!({
            "prompt": document,
            "client_id": self.client_id,
            "extra_data": { TAG_KEY: tag },
        });
        let response = self
            .send(self.client.post(format!("{}/prompt", self.url)).json(&body))
            .await?;
        let status = response.status().as_u16();
        let answer: Value =
            serde_json::from_slice(&capped_body(response, PRODUCT, ANSWER_MAX).await?)
                .unwrap_or(Value::Null);
        if status == 400 {
            let message = answer
                .pointer("/error/message")
                .and_then(Value::as_str)
                .unwrap_or("the workflow was refused");
            return Err(ProviderError::Invalid(format!(
                "{PRODUCT}: {}",
                short(message)
            )));
        }
        if !(200..300).contains(&status) {
            return Err(status_error(PRODUCT, status));
        }
        answer
            .get("prompt_id")
            .and_then(Value::as_str)
            .filter(|id| valid_job_id(id))
            .map(str::to_string)
            .ok_or_else(|| {
                ProviderError::Invalid(format!("{PRODUCT}: the answer has no prompt_id"))
            })
    }

    async fn jobs(&self, limit: usize) -> ProviderResult<Vec<ImageJob>> {
        let mut jobs = self.queue().await?;
        let history = self
            .json(
                self.client
                    .get(format!("{}/history", self.url))
                    .query(&[("max_items", limit.clamp(1, 200).to_string())]),
            )
            .await?;
        let mut finished = parse_history(&history);
        finished.sort_by_key(|job| std::cmp::Reverse(job.finished_ms));
        finished.truncate(limit);
        // One that ended between the two answers is in both.
        jobs.retain(|job| finished.iter().all(|ended| ended.id != job.id));
        jobs.extend(finished);
        Ok(jobs)
    }

    async fn job(&self, id: &str) -> ProviderResult<ImageJob> {
        if !valid_job_id(id) {
            return Err(ProviderError::NotFound(format!("{PRODUCT}: no such job")));
        }
        // The queue first: a job goes from it to the history, so one that ends
        // between the two answers is still found.
        if let Some(job) = self.queue().await?.into_iter().find(|job| job.id == id) {
            return Ok(job);
        }
        let history = self
            .json(self.client.get(format!("{}/history/{id}", self.url)))
            .await?;
        parse_history(&history)
            .into_iter()
            .find(|job| job.id == id)
            .ok_or_else(|| ProviderError::NotFound(format!("{PRODUCT}: no such job")))
    }

    async fn image(&self, id: &str, index: u32) -> ProviderResult<Image> {
        if !valid_job_id(id) {
            return Err(ProviderError::NotFound(format!("{PRODUCT}: no such job")));
        }
        let history = self
            .json(self.client.get(format!("{}/history/{id}", self.url)))
            .await?;
        let files = history.get(id).map(output_images).unwrap_or_default();
        let Some((filename, subfolder)) = files.into_iter().nth(index as usize) else {
            return Err(ProviderError::NotFound(format!("{PRODUCT}: no such image")));
        };
        let response = self
            .send(self.client.get(format!("{}/view", self.url)).query(&[
                ("filename", filename.as_str()),
                ("subfolder", subfolder.as_str()),
                ("type", "output"),
            ]))
            .await?;
        if !response.status().is_success() {
            return Err(status_error(PRODUCT, response.status().as_u16()));
        }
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
        if !IMAGE_TYPES.contains(&content_type.as_str()) {
            return Err(ProviderError::Invalid(format!(
                "{PRODUCT}: the result is not an image"
            )));
        }
        Ok(Image {
            content_type,
            bytes: capped_body(response, PRODUCT, IMAGE_MAX).await?,
        })
    }
}

/// Whether `id` may be a job's id: ComfyUI makes UUIDs; this keeps it to
/// what fits safely in a path.
#[must_use]
pub fn valid_job_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && id.chars().all(|c| c.is_ascii_hexdigit() || c == '-')
}

/// At most 200 characters of what the generator said, without control
/// characters.
fn short(text: &str) -> String {
    text.chars().filter(|c| !c.is_control()).take(200).collect()
}

/// paapeOS's tag in a job's `extra_data`, when paapeOS submitted it.
fn tag_of(prompt: &Value) -> Option<JobTag> {
    serde_json::from_value(prompt.get(3)?.get(TAG_KEY)?.clone()).ok()
}

/// The jobs running and waiting, running first, then the queue in order.
#[must_use]
pub fn parse_queue(queue: &Value) -> Vec<ImageJob> {
    let items = |key: &str| -> Vec<Value> {
        queue
            .get(key)
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
    };
    let job = |item: &Value, state: JobState, position: Option<u32>| {
        let id = item.get(1)?.as_str().filter(|id| valid_job_id(id))?;
        Some(ImageJob {
            id: id.to_string(),
            state,
            position,
            tag: tag_of(item),
            started_ms: None,
            finished_ms: None,
            images: 0,
            error: None,
        })
    };
    let mut jobs: Vec<ImageJob> = items("queue_running")
        .iter()
        .filter_map(|item| job(item, JobState::Running, None))
        .collect();
    // Pending items come in the order of a heap: sort by their number.
    let mut pending = items("queue_pending");
    pending.sort_by(|a, b| {
        let number = |item: &Value| item.get(0).and_then(Value::as_f64).unwrap_or(0.0);
        number(a).total_cmp(&number(b))
    });
    jobs.extend(
        pending
            .iter()
            .enumerate()
            .filter_map(|(index, item)| job(item, JobState::Queued, u32::try_from(index + 1).ok())),
    );
    jobs
}

/// Every image file a history entry's outputs name, in node order: its
/// file name and subfolder, `type = output` only.
fn output_images(entry: &Value) -> Vec<(String, String)> {
    let Some(outputs) = entry.get("outputs").and_then(Value::as_object) else {
        return Vec::new();
    };
    let mut nodes: Vec<(&String, &Value)> = outputs.iter().collect();
    nodes.sort_by(|a, b| {
        let number = |key: &str| key.parse::<u64>().unwrap_or(u64::MAX);
        number(a.0).cmp(&number(b.0)).then(a.0.cmp(b.0))
    });
    nodes
        .into_iter()
        .filter_map(|(_, output)| output.get("images").and_then(Value::as_array))
        .flatten()
        .filter(|image| image.get("type").and_then(Value::as_str) == Some("output"))
        .filter_map(|image| {
            let filename = image.get("filename")?.as_str()?;
            let subfolder = image
                .get("subfolder")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let safe = |text: &str| !text.contains("..") && !text.starts_with('/');
            (safe(filename) && safe(subfolder) && !filename.is_empty())
                .then(|| (filename.to_string(), subfolder.to_string()))
        })
        .collect()
}

/// The jobs of a history answer, as they ended.
#[must_use]
pub fn parse_history(history: &Value) -> Vec<ImageJob> {
    let Some(entries) = history.as_object() else {
        return Vec::new();
    };
    entries
        .iter()
        .filter(|(id, _)| valid_job_id(id))
        .map(|(id, entry)| {
            let status = entry.get("status");
            let messages: Vec<&Value> = status
                .and_then(|status| status.get("messages"))
                .and_then(Value::as_array)
                .map(|messages| messages.iter().collect())
                .unwrap_or_default();
            let at = |events: &[&str]| {
                messages.iter().find_map(|message| {
                    let event = message.get(0)?.as_str()?;
                    events
                        .contains(&event)
                        .then(|| message.get(1)?.get("timestamp")?.as_u64())
                        .flatten()
                })
            };
            let error = messages.iter().find_map(|message| {
                let event = message.get(0)?.as_str()?;
                match event {
                    "execution_error" => Some(short(
                        message
                            .get(1)?
                            .get("exception_message")
                            .and_then(Value::as_str)
                            .unwrap_or("the job failed"),
                    )),
                    "execution_interrupted" => Some("stopped".to_string()),
                    _ => None,
                }
            });
            let succeeded = status
                .and_then(|status| status.get("status_str"))
                .and_then(Value::as_str)
                == Some("success");
            ImageJob {
                id: id.clone(),
                state: if succeeded {
                    JobState::Succeeded
                } else {
                    JobState::Failed
                },
                position: None,
                tag: entry.get("prompt").and_then(tag_of),
                started_ms: at(&["execution_start"]),
                finished_ms: at(&[
                    "execution_success",
                    "execution_error",
                    "execution_interrupted",
                ]),
                images: u32::try_from(output_images(entry).len()).unwrap_or(u32::MAX),
                error: if succeeded {
                    None
                } else {
                    error.or_else(|| Some("failed".into()))
                },
            }
        })
        .collect()
}

#[cfg(test)]
mod tests;
