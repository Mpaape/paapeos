//! The process executor: a program of the machine's own system.

use super::{base_env, find_program, with_env, CommandLine, Executor, Job, Prepared, Refusal};
use paapeos_core::pool::{Enforcement, RefusalKind, RunnerKind, TaskSpec};
use std::ffi::OsString;
use std::path::{Component, Path, PathBuf};

/// Runs a task's program directly (never through a shell), in the
/// attempt's scratch directory, with a minimal environment. It enforces
/// the time limit only: processor, memory, disk and network limits need
/// isolation it does not have, so a task that requires them is never
/// placed on it.
///
/// A program named without a path is looked up in the agent's own search
/// path, before the task's variables are applied: a task's `PATH` changes
/// what its program finds, never which program starts, so a profile that
/// allows `cargo` runs the machine's `cargo`, not one from the task's
/// inputs.
#[derive(Debug, Clone)]
pub struct ProcessExecutor {
    search_path: Option<OsString>,
}

impl Default for ProcessExecutor {
    /// Looks programs up in the agent's own `PATH`.
    fn default() -> Self {
        ProcessExecutor::with_search_path(std::env::var_os("PATH"))
    }
}

impl ProcessExecutor {
    /// An executor that looks programs up in `search_path` (a `PATH`
    /// value), whatever the tasks set.
    #[must_use]
    pub fn with_search_path(search_path: Option<OsString>) -> ProcessExecutor {
        ProcessExecutor { search_path }
    }
}

impl Executor for ProcessExecutor {
    fn kind(&self) -> RunnerKind {
        RunnerKind::Process
    }

    fn enforces(&self) -> Enforcement {
        Enforcement {
            time: true,
            ..Enforcement::default()
        }
    }

    fn prepare(&self, job: &Job) -> Result<Prepared, Refusal> {
        let TaskSpec::Process(spec) = &job.spec else {
            return Err(Refusal::new(
                RefusalKind::Unsupported,
                "the process runner only runs processes",
            ));
        };
        let cwd = match &spec.workdir {
            Some(dir) => directory_inside(&job.scratch, dir)?,
            None => job.scratch.clone(),
        };
        let command = Path::new(&spec.command);
        let has_separator = spec.command.contains('/') || spec.command.contains('\\');
        let program = if !has_separator && !command.is_absolute() {
            find_program(&spec.command, self.search_path.as_deref()).ok_or_else(|| {
                Refusal::new(
                    RefusalKind::RunnerUnavailable,
                    format!(
                        "{} is not in the search path of this machine's agent",
                        spec.command
                    ),
                )
            })?
        } else if command.is_relative() {
            cwd.join(command)
        } else {
            command.to_path_buf()
        };
        let env = with_env(
            with_env(base_env(&job.scratch), job.env.iter().cloned()),
            job.agent_env(),
        );
        Ok(Prepared {
            command: CommandLine {
                program,
                args: spec.args.clone(),
                env,
                cwd,
            },
            stop: None,
            console: None,
        })
    }
}

/// `relative` inside `base`: refused when it is absolute, names a drive, or
/// climbs out with `..`.
///
/// # Errors
///
/// A [`Refusal`] of kind `unsupported`.
pub fn inside(base: &Path, relative: &str) -> Result<PathBuf, Refusal> {
    let path = Path::new(relative);
    let plain = !relative.is_empty()
        && !relative.starts_with(['/', '\\'])
        // A drive (`C:`) or an alternate stream on Windows; refused
        // everywhere, so that a task means the same on every machine.
        && !relative.contains(':')
        && path
            .components()
            .all(|part| matches!(part, Component::Normal(_) | Component::CurDir))
        && !relative.split(['/', '\\']).any(|part| part == "..");
    if plain {
        Ok(base.join(path))
    } else {
        Err(Refusal::new(
            RefusalKind::Unsupported,
            format!("{relative:?} is not a path inside the scratch directory"),
        ))
    }
}

/// The directory `relative` inside `base`, created if it is missing, and
/// truly inside: besides the rules of [`inside`], no part of it that exists
/// may be a symbolic link (an earlier input could have made one that points
/// out of the scratch directory), and once created it must resolve to a
/// place under `base`.
///
/// # Errors
///
/// A [`Refusal`] of kind `unsupported` for a path that leaves `base`, and of
/// kind `runner_unavailable` when the directory cannot be created.
pub fn directory_inside(base: &Path, relative: &str) -> Result<PathBuf, Refusal> {
    let target = inside(base, relative)?;
    let outside = || {
        Refusal::new(
            RefusalKind::Unsupported,
            format!("{relative:?} goes through a symbolic link out of the scratch directory"),
        )
    };
    let mut walked = base.to_path_buf();
    for part in Path::new(relative).components() {
        if let Component::Normal(part) = part {
            walked.push(part);
            match std::fs::symlink_metadata(&walked) {
                Ok(metadata) if metadata.file_type().is_symlink() => return Err(outside()),
                Ok(_) => {}
                // Nothing there yet: what follows is created as plain
                // directories.
                Err(_) => break,
            }
        }
    }
    std::fs::create_dir_all(&target).map_err(|error| {
        Refusal::new(
            RefusalKind::RunnerUnavailable,
            format!("cannot create {relative:?} in the scratch directory: {error}"),
        )
    })?;
    let real_base = std::fs::canonicalize(base).map_err(|_| outside())?;
    let real_target = std::fs::canonicalize(&target).map_err(|_| outside())?;
    if real_target.starts_with(&real_base) {
        Ok(target)
    } else {
        Err(outside())
    }
}
