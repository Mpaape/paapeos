//! The process executor: a program of the machine's own system.

use super::{base_env, with_env, CommandLine, Executor, Job, Prepared, Refusal};
use paapeos_core::pool::{Enforcement, RefusalKind, RunnerKind, TaskSpec};
use std::path::{Component, Path, PathBuf};

/// Runs a task's program directly (never through a shell), in the
/// attempt's scratch directory, with a minimal environment. It enforces
/// the time limit only: processor, memory, disk and network limits need
/// isolation it does not have, so a task that requires them is never
/// placed on it.
#[derive(Debug, Clone, Copy, Default)]
pub struct ProcessExecutor;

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
            Some(dir) => inside(&job.scratch, dir)?,
            None => job.scratch.clone(),
        };
        std::fs::create_dir_all(&cwd).map_err(|error| {
            Refusal::new(
                RefusalKind::Unsupported,
                format!("cannot create the working directory: {error}"),
            )
        })?;
        let command = Path::new(&spec.command);
        let has_separator = spec.command.contains('/') || spec.command.contains('\\');
        let program = if has_separator && command.is_relative() {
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
