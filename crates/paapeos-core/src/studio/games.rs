//! Game projects and their builds (ADR 29): a build is a task of the
//! machine pool, never pinned to a machine.
//!
//! **Engines are data.** `[[studio.games.engines]]` names a container
//! image, the program in it and an argument template whose only
//! placeholders are `{project}`, `{preset}` and `{output}`; Godot's headless
//! export (`godot --headless --path {project} --export-release {preset}
//! {output}`, Godot 4.8) is the first, and another engine needs only
//! configuration. **Projects are data** too: `[[studio.games.projects]]`
//! names an engine, a git repository and the export presets a build may
//! use. A person picks a project, one of its exports and a commit by its
//! full id; nothing else reaches the program's arguments.

use super::images::valid_slug;
use crate::pool::{
    valid_artifact_name, ContainerSpec, Input, Priority, RetryPolicy, TaskRequest, TaskSpec,
};
use serde::{Deserialize, Serialize};

/// The kind of task a build is, in the pool.
pub const TASK_KIND: &str = "studio-build";
/// Where the project is checked out, in the task's scratch directory.
pub const PROJECT_DIR: &str = "project";
/// Where the build is written, and kept as the task's artifacts.
pub const OUTPUT_DIR: &str = "out";
/// The placeholders an engine's arguments may hold.
pub const PLACEHOLDERS: [&str; 3] = ["{project}", "{preset}", "{output}"];
/// The longest a build may take: a day.
pub const TIMEOUT_MAX_MINUTES: u64 = 24 * 60;

/// `[[studio.games.engines]]`: how a kind of project is built.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Engine {
    /// Its id ([`valid_slug`]).
    pub id: String,
    /// The name people read.
    pub name: String,
    /// The container image, as `[pool.profiles.<profile>] images` allows it
    /// (`docker.io/barichello/godot-ci:4.8`).
    pub image: String,
    /// The program to run in the image (`godot`); the image's entry point
    /// when absent.
    #[serde(default)]
    pub program: Option<String>,
    /// The arguments, each a fixed text in which only [`PLACEHOLDERS`] are
    /// replaced.
    pub args: Vec<String>,
    /// Processors a build asks the scheduler for, in thousandths.
    #[serde(default = "default_cpu")]
    pub cpu_millis: u64,
    /// Memory, in MiB.
    #[serde(default = "default_memory")]
    pub memory_mb: u64,
    /// Scratch disk, in MiB.
    #[serde(default = "default_disk")]
    pub disk_mb: u64,
    /// The longest a build may run, in minutes.
    #[serde(default = "default_timeout")]
    pub timeout_minutes: u64,
}

fn default_cpu() -> u64 {
    2000
}
fn default_memory() -> u64 {
    4096
}
fn default_disk() -> u64 {
    10 * 1024
}
fn default_timeout() -> u64 {
    60
}

/// One export a project's builds may use.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Export {
    /// The engine's own name for it (for Godot, a preset's name in
    /// `export_presets.cfg`, such as `Linux` or `Web`).
    pub preset: String,
    /// The file the build writes, kept as its artifact
    /// (`space-rocks.x86_64`).
    pub file: String,
}

/// `[[studio.games.projects]]`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Project {
    /// Its id ([`valid_slug`]).
    pub id: String,
    /// The name people read.
    pub name: String,
    /// The engine's id.
    pub engine: String,
    /// The git repository, fetched by the agent over https, http, ssh or
    /// git.
    pub repository: String,
    /// The directory of the repository that holds the project, when it is
    /// not the root.
    #[serde(default)]
    pub path: Option<String>,
    /// The exports its builds may use.
    pub exports: Vec<Export>,
}

/// `[studio.games]`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GamesSettings {
    /// The `[pool.profiles.<name>]` builds run under.
    #[serde(default)]
    pub profile: Option<String>,
    /// How projects are built.
    #[serde(default)]
    pub engines: Vec<Engine>,
    /// The projects.
    #[serde(default)]
    pub projects: Vec<Project>,
}

/// Whether `text` is safe as a fixed piece of a program's arguments: not
/// empty, without control characters, at most 256 bytes.
fn plain(text: &str) -> bool {
    !text.is_empty() && text.len() <= 256 && !text.chars().any(char::is_control)
}

/// Whether `preset` may be an export preset's name: letters, digits,
/// spaces, `.`, `_`, `-` and `(` `)`, not starting with `-`.
#[must_use]
pub fn valid_preset(preset: &str) -> bool {
    plain(preset)
        && preset.len() <= 64
        && !preset.starts_with(['-', ' '])
        && preset
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, ' ' | '.' | '_' | '-' | '(' | ')'))
}

impl GamesSettings {
    /// Whether builds can run: a profile, an engine and a project.
    #[must_use]
    pub fn configured(&self) -> bool {
        self.profile.is_some() && !self.engines.is_empty() && !self.projects.is_empty()
    }

    /// Checks every engine and project.
    ///
    /// # Errors
    ///
    /// A sentence that names the key at fault.
    pub fn validate(&self) -> Result<(), String> {
        let mut seen = std::collections::BTreeSet::new();
        for (index, engine) in self.engines.iter().enumerate() {
            let at = format!("studio.games.engines[{index}]");
            if !valid_slug(&engine.id) || !seen.insert(engine.id.as_str()) {
                return Err(format!("{at}.id must be a lowercase id, used once"));
            }
            if !plain(&engine.name) || engine.image.starts_with('-') || !plain(&engine.image) {
                return Err(format!("{at}: name and image must be plain text"));
            }
            if let Some(program) = &engine.program {
                if !plain(program)
                    || program.starts_with('-')
                    || program.contains(char::is_whitespace)
                {
                    return Err(format!("{at}.program must be a program's name or path"));
                }
            }
            if engine.args.is_empty() || engine.args.len() > 64 {
                return Err(format!("{at}.args must have 1 to 64 arguments"));
            }
            for (number, arg) in engine.args.iter().enumerate() {
                if !plain(arg) {
                    return Err(format!("{at}.args[{number}] must be plain text"));
                }
                // Only the three placeholders: any other brace is refused.
                let rest = PLACEHOLDERS.iter().fold(arg.clone(), |text, placeholder| {
                    text.replace(placeholder, "")
                });
                if rest.contains(['{', '}']) {
                    return Err(format!(
                        "{at}.args[{number}] holds a placeholder other than {{project}}, {{preset}} and {{output}}"
                    ));
                }
            }
            if !engine.args.iter().any(|arg| arg.contains("{output}")) {
                return Err(format!(
                    "{at}.args must say where the build goes: {{output}}"
                ));
            }
            if engine.cpu_millis == 0 || engine.memory_mb == 0 || engine.disk_mb == 0 {
                return Err(format!(
                    "{at}: cpu_millis, memory_mb and disk_mb must be more than 0"
                ));
            }
            if !(1..=TIMEOUT_MAX_MINUTES).contains(&engine.timeout_minutes) {
                return Err(format!(
                    "{at}.timeout_minutes must be from 1 to {TIMEOUT_MAX_MINUTES}"
                ));
            }
        }
        let mut seen = std::collections::BTreeSet::new();
        for (index, project) in self.projects.iter().enumerate() {
            let at = format!("studio.games.projects[{index}]");
            if !valid_slug(&project.id) || !seen.insert(project.id.as_str()) {
                return Err(format!("{at}.id must be a lowercase id, used once"));
            }
            if !plain(&project.name) {
                return Err(format!("{at}.name must be plain text"));
            }
            if !self
                .engines
                .iter()
                .any(|engine| engine.id == project.engine)
            {
                return Err(format!(
                    "{at}.engine \"{}\" is not a [[studio.games.engines]] id",
                    project.engine
                ));
            }
            let scheme = ["https://", "http://", "ssh://", "git://"]
                .iter()
                .any(|scheme| project.repository.starts_with(scheme))
                || (project.repository.contains('@') && project.repository.contains(':'));
            if !plain(&project.repository)
                || !scheme
                || project.repository.contains(char::is_whitespace)
            {
                return Err(format!(
                    "{at}.repository must be a git address over https, http, ssh or git"
                ));
            }
            if let Some(path) = &project.path {
                if !valid_artifact_name(path) {
                    return Err(format!("{at}.path must be a plain relative path"));
                }
            }
            if project.exports.is_empty() || project.exports.len() > 16 {
                return Err(format!("{at}.exports must list 1 to 16 exports"));
            }
            let mut presets = std::collections::BTreeSet::new();
            for (number, export) in project.exports.iter().enumerate() {
                if !valid_preset(&export.preset) || !presets.insert(export.preset.as_str()) {
                    return Err(format!(
                        "{at}.exports[{number}].preset must be a name of letters, digits, spaces, . _ - ( ), used once"
                    ));
                }
                if !valid_artifact_name(&export.file) || export.file.contains('/') {
                    return Err(format!(
                        "{at}.exports[{number}].file must be a plain file name"
                    ));
                }
            }
        }
        Ok(())
    }
}

/// `POST /api/v1/studio/games/{project}/builds`: what to build.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BuildRequest {
    /// The export's preset, one the project lists.
    pub export: String,
    /// The commit to build, by its full id (40 or 64 hexadecimal digits).
    pub commit: String,
}

/// The arguments of `engine` for `project`'s `export`: the template with
/// its three placeholders replaced.
#[must_use]
pub fn arguments(engine: &Engine, project: &Project, export: &Export) -> Vec<String> {
    let project_dir = match &project.path {
        Some(path) => format!("/work/{PROJECT_DIR}/{path}"),
        None => format!("/work/{PROJECT_DIR}"),
    };
    let output = format!("/work/{OUTPUT_DIR}/{}", export.file);
    engine
        .args
        .iter()
        .map(|arg| {
            arg.replace("{project}", &project_dir)
                .replace("{preset}", &export.preset)
                .replace("{output}", &output)
        })
        .collect()
}

/// The name of a build's task, by which a project's builds are found.
#[must_use]
pub fn task_name(project: &str) -> String {
    format!("build-{project}")
}

/// The pool task that builds `project_id` as `request` says, under the
/// settings' profile: its commit as an input, its build as artifacts, its
/// needs from the engine. It names no machine.
///
/// # Errors
///
/// A sentence: the part not configured, an unknown project or export, a
/// commit that is not a full id.
pub fn build_request(
    settings: &GamesSettings,
    project_id: &str,
    request: &BuildRequest,
) -> Result<TaskRequest, String> {
    let Some(profile) = &settings.profile else {
        return Err("builds are not configured: set [studio.games] profile".into());
    };
    let Some(project) = settings
        .projects
        .iter()
        .find(|project| project.id == project_id)
    else {
        return Err("no such project".into());
    };
    let Some(engine) = settings
        .engines
        .iter()
        .find(|engine| engine.id == project.engine)
    else {
        return Err("the project's engine is not configured".into());
    };
    let Some(export) = project
        .exports
        .iter()
        .find(|export| export.preset == request.export)
    else {
        return Err("the project has no such export".into());
    };
    let full = matches!(request.commit.len(), 40 | 64)
        && request
            .commit
            .chars()
            .all(|c| c.is_ascii_digit() || ('a'..='f').contains(&c));
    if !full {
        return Err(
            "commit must be a full commit id: 40 or 64 lowercase hexadecimal digits".into(),
        );
    }
    let mut container = ContainerSpec::new(&engine.image);
    container.command.clone_from(&engine.program);
    container.args = arguments(engine, project, export);
    let mut task = TaskRequest::new(
        &task_name(&project.id),
        TASK_KIND,
        profile,
        TaskSpec::Container(container),
    );
    task.inputs = vec![Input::Git {
        url: project.repository.clone(),
        commit: request.commit.clone(),
        path: Some(PROJECT_DIR.into()),
    }];
    task.artifacts = Some(OUTPUT_DIR.into());
    task.requirements.cpu_millis = engine.cpu_millis;
    task.requirements.memory_bytes = engine.memory_mb << 20;
    task.requirements.disk_bytes = engine.disk_mb << 20;
    task.requirements.timeout_seconds = engine.timeout_minutes * 60;
    task.retry = RetryPolicy::Idempotent;
    task.priority = Priority::Normal;
    Ok(task)
}

/// One project, in `GET /api/v1/studio/games`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProjectView {
    /// Its id.
    pub id: String,
    /// The name people read.
    pub name: String,
    /// The engine's name.
    pub engine: String,
    /// Its repository.
    pub repository: String,
    /// The exports a build may use.
    pub exports: Vec<String>,
    /// Its newest builds, newest first.
    pub builds: Vec<super::PoolJob>,
}

/// `GET /api/v1/studio/games`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GamesView {
    /// Whether `[studio.games]` has a profile, an engine and a project.
    pub configured: bool,
    /// Whether the machine pool is on.
    pub pool: bool,
    /// The projects, in configuration order.
    pub projects: Vec<ProjectView>,
    /// Whether the builds could be read: `failed` with why, else ready.
    pub builds: crate::Section<()>,
}

#[cfg(test)]
mod tests;
