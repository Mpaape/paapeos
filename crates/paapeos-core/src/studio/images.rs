//! Generating images (ADR 29): the generator's models, a job, its progress,
//! its result and the history.
//!
//! A **workflow** is data the operator declares in
//! `[[studio.images.workflows]]`: a document in the generator's own format
//! (read from a file when the server starts) and the places in it, as JSON
//! pointers ([RFC 6901](https://www.rfc-editor.org/rfc/rfc6901)), where the
//! typed parameters go. A person fills only those parameters; this module
//! checks each and writes it at its pointer. A request never carries a
//! document of its own.
//!
//! paapeOS adds no content filter: what a generator will make is the
//! operator's policy, set in the generator and its models.

use crate::ports::ProviderResult;
use crate::Section;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::sync::Arc;

/// The longest prompt, in characters.
pub const PROMPT_MAX: usize = 2000;
/// The smallest and largest side of an image, in pixels.
pub const SIDE_RANGE: (u32, u32) = (64, 4096);
/// The most steps a job may ask for.
pub const STEPS_MAX: u32 = 200;
/// How many jobs the history lists.
pub const HISTORY: usize = 20;
/// The largest result image paapeOS passes on, in bytes.
pub const IMAGE_MAX: usize = 32 * 1024 * 1024;
/// The largest workflow document, in bytes.
pub const WORKFLOW_MAX: usize = 1024 * 1024;

/// One parameter a workflow may take, and the pointer it is written at.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Slots {
    /// Where the prompt goes. Required: every workflow takes a prompt.
    pub prompt: String,
    /// Where the negative prompt goes.
    #[serde(default)]
    pub negative: Option<String>,
    /// Where the seed goes (a whole number).
    #[serde(default)]
    pub seed: Option<String>,
    /// Where the width goes.
    #[serde(default)]
    pub width: Option<String>,
    /// Where the height goes.
    #[serde(default)]
    pub height: Option<String>,
    /// Where the number of steps goes.
    #[serde(default)]
    pub steps: Option<String>,
    /// Where the model's name goes; only a model the generator lists is
    /// accepted.
    #[serde(default)]
    pub model: Option<String>,
}

impl Slots {
    /// Every slot with its name, in a fixed order.
    fn all(&self) -> Vec<(&'static str, &str)> {
        let mut all = vec![("prompt", self.prompt.as_str())];
        for (name, slot) in [
            ("negative", &self.negative),
            ("seed", &self.seed),
            ("width", &self.width),
            ("height", &self.height),
            ("steps", &self.steps),
            ("model", &self.model),
        ] {
            if let Some(pointer) = slot {
                all.push((name, pointer.as_str()));
            }
        }
        all
    }

    /// The names of the parameters the workflow takes.
    #[must_use]
    pub fn names(&self) -> Vec<String> {
        self.all()
            .into_iter()
            .map(|(name, _)| name.to_string())
            .collect()
    }
}

/// `[[studio.images.workflows]]`: one workflow the operator offers.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct WorkflowDeclaration {
    /// Its id: a lowercase letter, then lowercase letters, digits and `-`.
    pub id: String,
    /// The name people read.
    pub name: String,
    /// The `[[services]]` id of the generator it runs on; the only
    /// generator when there is one.
    #[serde(default)]
    pub service: Option<String>,
    /// The file that holds the workflow, in the generator's own format.
    pub file: std::path::PathBuf,
    /// Where each parameter goes.
    pub slots: Slots,
}

/// `[studio.images]`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ImagesSettings {
    /// The workflows people may run.
    #[serde(default)]
    pub workflows: Vec<WorkflowDeclaration>,
}

/// Whether `id` is a valid id for a workflow, a preset, an engine or a
/// project: a lowercase letter, then up to 31 lowercase letters, digits and
/// `-`, not ending in `-`.
///
/// # Examples
///
/// ```
/// use paapeos_core::studio::images::valid_slug;
///
/// assert!(valid_slug("portrait-xl"));
/// assert!(!valid_slug("Portrait"));
/// assert!(!valid_slug("a-"));
/// ```
#[must_use]
pub fn valid_slug(id: &str) -> bool {
    let mut chars = id.chars();
    chars.next().is_some_and(|c| c.is_ascii_lowercase())
        && id.len() <= 32
        && !id.ends_with('-')
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

impl ImagesSettings {
    /// Checks every workflow's rules that need no file.
    ///
    /// # Errors
    ///
    /// A sentence that names the workflow and what is wrong.
    pub fn validate(&self) -> Result<(), String> {
        let mut seen = std::collections::BTreeSet::new();
        for (index, workflow) in self.workflows.iter().enumerate() {
            let at = format!("studio.images.workflows[{index}]");
            if !valid_slug(&workflow.id) {
                return Err(format!("{at}.id is not a valid id: a lowercase letter, then lowercase letters, digits and -"));
            }
            if !seen.insert(workflow.id.as_str()) {
                return Err(format!("{at}.id \"{}\" is used twice", workflow.id));
            }
            if workflow.name.trim().is_empty() || workflow.name.chars().count() > 120 {
                return Err(format!("{at}.name must have 1 to 120 characters"));
            }
            for (name, pointer) in workflow.slots.all() {
                if !pointer.starts_with('/') {
                    return Err(format!(
                        "{at}.slots.{name} must be a JSON pointer, such as \"/6/inputs/text\""
                    ));
                }
            }
        }
        Ok(())
    }
}

/// A workflow ready to run: its declaration and its document, checked.
#[derive(Debug, Clone, PartialEq)]
pub struct Workflow {
    /// What the operator declared.
    pub declaration: WorkflowDeclaration,
    /// The document, in the generator's own format.
    pub document: Value,
}

impl Workflow {
    /// The workflow of `declaration`, from the text of its file: it must be
    /// a JSON object of at most [`WORKFLOW_MAX`] bytes, and every slot must
    /// point at a value that is already there, so a typo in a pointer is
    /// found when the server starts, not when someone presses the button.
    ///
    /// # Errors
    ///
    /// A sentence that names the workflow and what is wrong.
    pub fn load(declaration: WorkflowDeclaration, text: &str) -> Result<Workflow, String> {
        let id = &declaration.id;
        if text.len() > WORKFLOW_MAX {
            return Err(format!(
                "workflow {id}: the file is larger than {WORKFLOW_MAX} bytes"
            ));
        }
        let document: Value = serde_json::from_str(text)
            .map_err(|error| format!("workflow {id}: the file is not JSON: {error}"))?;
        if !document.is_object() {
            return Err(format!("workflow {id}: the file is not a JSON object"));
        }
        for (name, pointer) in declaration.slots.all() {
            if document.pointer(pointer).is_none() {
                return Err(format!(
                    "workflow {id}: slots.{name} points at {pointer}, which is not in the file"
                ));
            }
        }
        Ok(Workflow {
            declaration,
            document,
        })
    }

    /// The document with `request`'s parameters written at their slots.
    /// `models` is what the generator lists, for the `model` parameter.
    ///
    /// # Errors
    ///
    /// A sentence that says which parameter is wrong and why.
    pub fn fill(&self, request: &GenerateRequest, models: &[String]) -> Result<Value, String> {
        let slots = &self.declaration.slots;
        let mut document = self.document.clone();
        let mut set = |pointer: &str, value: Value| {
            if let Some(place) = document.pointer_mut(pointer) {
                *place = value;
            }
        };
        set(
            &slots.prompt,
            Value::from(check_prompt("prompt", &request.prompt, true)?),
        );
        let pairs: [(&str, &Option<String>, bool); 2] = [
            ("negative", &slots.negative, request.negative.is_some()),
            ("model", &slots.model, request.model.is_some()),
        ];
        for (name, slot, given) in pairs {
            if given && slot.is_none() {
                return Err(format!("this workflow takes no {name}"));
            }
        }
        if let (Some(pointer), Some(negative)) = (&slots.negative, &request.negative) {
            set(
                pointer,
                Value::from(check_prompt("negative", negative, false)?),
            );
        }
        if let (Some(pointer), Some(model)) = (&slots.model, &request.model) {
            if !models.contains(model) {
                return Err(format!(
                    "the generator has no model \"{}\"",
                    printable(model)
                ));
            }
            set(pointer, Value::from(model.clone()));
        }
        let numbers: [NumberSlot<'_>; 4] = [
            ("seed", &slots.seed, request.seed, (0, (1 << 53) - 1)),
            (
                "width",
                &slots.width,
                request.width.map(u64::from),
                (u64::from(SIDE_RANGE.0), u64::from(SIDE_RANGE.1)),
            ),
            (
                "height",
                &slots.height,
                request.height.map(u64::from),
                (u64::from(SIDE_RANGE.0), u64::from(SIDE_RANGE.1)),
            ),
            (
                "steps",
                &slots.steps,
                request.steps.map(u64::from),
                (1, u64::from(STEPS_MAX)),
            ),
        ];
        for (name, slot, value, (low, high)) in numbers {
            let Some(value) = value else { continue };
            let Some(pointer) = slot else {
                return Err(format!("this workflow takes no {name}"));
            };
            if !(low..=high).contains(&value) {
                return Err(format!("{name} must be from {low} to {high}"));
            }
            if matches!(name, "width" | "height") && value % 8 != 0 {
                return Err(format!("{name} must be a multiple of 8"));
            }
            set(pointer, Value::from(value));
        }
        Ok(document)
    }
}

/// A number parameter: its name, its slot, its value and its range.
type NumberSlot<'a> = (&'a str, &'a Option<String>, Option<u64>, (u64, u64));

fn printable(text: &str) -> String {
    text.chars().filter(|c| !c.is_control()).take(80).collect()
}

fn check_prompt(name: &str, text: &str, required: bool) -> Result<String, String> {
    if required && text.trim().is_empty() {
        return Err(format!("the {name} is empty"));
    }
    if text.chars().count() > PROMPT_MAX {
        return Err(format!("the {name} is longer than {PROMPT_MAX} characters"));
    }
    if text.chars().any(|c| c.is_control() && c != '\n') {
        return Err(format!("the {name} has control characters"));
    }
    Ok(text.to_string())
}

/// What a person asks for: a workflow and its parameters, nothing else.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GenerateRequest {
    /// The workflow's id.
    pub workflow: String,
    /// What to make.
    pub prompt: String,
    /// What to avoid.
    #[serde(default)]
    pub negative: Option<String>,
    /// A seed, to make the same image again.
    #[serde(default)]
    pub seed: Option<u64>,
    /// The width, in pixels.
    #[serde(default)]
    pub width: Option<u32>,
    /// The height, in pixels.
    #[serde(default)]
    pub height: Option<u32>,
    /// How many steps.
    #[serde(default)]
    pub steps: Option<u32>,
    /// A model the generator lists.
    #[serde(default)]
    pub model: Option<String>,
}

/// Where a job stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum JobState {
    /// Waiting its turn.
    Queued,
    /// Being made now.
    Running,
    /// Made.
    Succeeded,
    /// It failed or was stopped.
    Failed,
    /// A state this build does not know, sent by a newer server.
    #[serde(other)]
    Unknown,
}

impl JobState {
    /// Its name in the API.
    #[must_use]
    pub fn slug(self) -> &'static str {
        match self {
            JobState::Queued => "queued",
            JobState::Running => "running",
            JobState::Succeeded => "succeeded",
            JobState::Failed => "failed",
            JobState::Unknown => "unknown",
        }
    }
}

/// Who asked for a job and with which workflow, as the generator keeps it
/// beside the job.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JobTag {
    /// The person who asked.
    pub by: String,
    /// The workflow's id.
    pub workflow: String,
}

/// One job of a generator.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImageJob {
    /// Its id in the generator.
    pub id: String,
    /// Where it stands.
    pub state: JobState,
    /// Its place in the queue, 1 for the next, when it waits.
    pub position: Option<u32>,
    /// Who asked for it and with which workflow, when paapeOS submitted it.
    pub tag: Option<JobTag>,
    /// When it started, in milliseconds since 1970.
    pub started_ms: Option<u64>,
    /// When it ended, in milliseconds since 1970.
    pub finished_ms: Option<u64>,
    /// How many images it made, in order: each is fetched by its index.
    pub images: u32,
    /// Why it failed, as the generator said.
    pub error: Option<String>,
}

/// An image a job made.
#[derive(Clone, PartialEq, Eq)]
pub struct Image {
    /// Its media type.
    pub content_type: String,
    /// The image.
    pub bytes: Vec<u8>,
}

impl std::fmt::Debug for Image {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Image")
            .field("content_type", &self.content_type)
            .field("bytes", &self.bytes.len())
            .finish()
    }
}

/// An image generator.
#[crate::async_trait]
pub trait ImageGenerator: Send + Sync {
    /// The models it can load, by the name a workflow uses.
    ///
    /// # Errors
    ///
    /// A [`ProviderError`](crate::ports::ProviderError).
    async fn models(&self) -> ProviderResult<Vec<String>>;

    /// Queues `document` (a workflow, filled), remembering `tag`; answers
    /// the job's id.
    ///
    /// # Errors
    ///
    /// [`ProviderError::Invalid`](crate::ports::ProviderError::Invalid) when
    /// the generator refuses the document, else as
    /// [`ImageGenerator::models`].
    async fn submit(&self, document: Value, tag: &JobTag) -> ProviderResult<String>;

    /// The jobs waiting and running, then the newest finished, at most
    /// `limit` finished.
    ///
    /// # Errors
    ///
    /// As [`ImageGenerator::models`].
    async fn jobs(&self, limit: usize) -> ProviderResult<Vec<ImageJob>>;

    /// One job.
    ///
    /// # Errors
    ///
    /// [`ProviderError::NotFound`](crate::ports::ProviderError::NotFound)
    /// when it knows no such job, else as [`ImageGenerator::models`].
    async fn job(&self, id: &str) -> ProviderResult<ImageJob>;

    /// Image `index` of job `id`, only as the job's own result names it.
    ///
    /// # Errors
    ///
    /// [`ProviderError::NotFound`](crate::ports::ProviderError::NotFound)
    /// when there is no such image, else as [`ImageGenerator::models`].
    async fn image(&self, id: &str, index: u32) -> ProviderResult<Image>;
}

/// A generator and the service it is.
#[derive(Clone)]
pub struct GeneratorEntry {
    /// The service's id in `[[services]]`.
    pub service: String,
    /// The name people read.
    pub name: String,
    /// The generator.
    pub generator: Arc<dyn ImageGenerator>,
}

impl std::fmt::Debug for GeneratorEntry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GeneratorEntry")
            .field("service", &self.service)
            .field("name", &self.name)
            .finish_non_exhaustive()
    }
}

/// A workflow, as `GET /api/v1/studio/images` lists it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkflowInfo {
    /// Its id.
    pub id: String,
    /// The name people read.
    pub name: String,
    /// The generator's service id.
    pub service: String,
    /// The parameters it takes: `prompt`, then any of `negative`, `seed`,
    /// `width`, `height`, `steps`, `model`.
    pub takes: Vec<String>,
}

/// One generator, in `GET /api/v1/studio/images`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GeneratorView {
    /// The service's id.
    pub service: String,
    /// The name people read.
    pub name: String,
    /// The models it can load.
    pub models: Section<Vec<String>>,
    /// Jobs waiting and running, then the newest finished.
    pub jobs: Section<Vec<ImageJob>>,
}

/// `GET /api/v1/studio/images`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ImagesView {
    /// The workflows people may run.
    pub workflows: Vec<WorkflowInfo>,
    /// Every generator, in configuration order.
    pub generators: Vec<GeneratorView>,
}

/// `POST /api/v1/studio/images`: the job that was queued.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Generated {
    /// The generator's service id.
    pub service: String,
    /// The job's id, for `GET /api/v1/studio/images/{service}/{id}`.
    pub job: String,
}

#[cfg(test)]
mod tests;
