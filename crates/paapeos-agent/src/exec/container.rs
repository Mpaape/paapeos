//! The container executor: a container started through the command line of
//! the container engine installed on the machine (Podman or Docker).
//!
//! The container gets the attempt's scratch directory as `/work`, starts
//! there, and is limited to the processor and memory the task asked for
//! (`--cpus`, `--memory`), and to no network when it must have none. Values
//! of the task's environment reach it through the environment of the
//! engine's command, never on its command line (where other users of the
//! machine could read them), except for the few names the engine itself
//! reads, which must not be sensitive. On a system with `SELinux`, Podman may
//! need the volume relabelled, which this executor does not do.

use super::{base_env, with_env, CommandLine, Executor, Job, Prepared, Refusal, StopCommands};
use paapeos_core::pool::{Enforcement, NetworkAccess, RefusalKind, RunnerKind, TaskSpec};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// A container engine's kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EngineKind {
    /// Podman.
    Podman,
    /// Docker.
    Docker,
}

impl EngineKind {
    /// The engine's command.
    #[must_use]
    pub fn command(self) -> &'static str {
        match self {
            EngineKind::Podman => "podman",
            EngineKind::Docker => "docker",
        }
    }
}

/// A container engine found on the machine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Engine {
    /// Its kind.
    pub kind: EngineKind,
    /// Its command, by full path.
    pub program: PathBuf,
}

impl Engine {
    /// The first engine of `kinds` (in that order) whose command is on the
    /// search path and answers `info` within twenty seconds; `None` when
    /// none does.
    pub async fn detect(kinds: &[EngineKind]) -> Option<Engine> {
        let path = std::env::var_os("PATH");
        for &kind in kinds {
            let Some(program) = find_program(kind.command(), path.as_deref()) else {
                continue;
            };
            let engine = Engine { kind, program };
            if engine.answers().await {
                return Some(engine);
            }
            tracing::info!(
                engine = kind.command(),
                "found, but it does not answer: the container runner is not offered"
            );
        }
        None
    }

    /// Whether `<engine> info` succeeds.
    async fn answers(&self) -> bool {
        let mut command = tokio::process::Command::new(&self.program);
        command
            .arg("info")
            .env_clear()
            .envs(engine_env())
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .kill_on_drop(true);
        matches!(
            tokio::time::timeout(Duration::from_secs(20), command.status()).await,
            Ok(Ok(status)) if status.success()
        )
    }
}

/// The full path of `name` in the directories of `path` (a `PATH` value),
/// trying the extensions of `PATHEXT` on Windows.
#[must_use]
pub fn find_program(name: &str, path: Option<&std::ffi::OsStr>) -> Option<PathBuf> {
    let extensions: Vec<String> = if cfg!(windows) {
        std::env::var("PATHEXT")
            .unwrap_or_else(|_| ".EXE;.CMD;.BAT;.COM".into())
            .split(';')
            .filter(|ext| !ext.is_empty())
            .map(str::to_ascii_lowercase)
            .collect()
    } else {
        vec![String::new()]
    };
    std::env::split_paths(path?)
        .flat_map(|dir| {
            extensions
                .iter()
                .map(move |ext| dir.join(format!("{name}{ext}")))
        })
        .find(|candidate| is_program(candidate))
}

fn is_program(path: &Path) -> bool {
    let Ok(metadata) = std::fs::metadata(path) else {
        return false;
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        metadata.is_file() && metadata.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        metadata.is_file()
    }
}

/// The variables of the agent's own that an engine's command needs: where
/// its daemon or socket is, its configuration, the proxy.
fn engine_env() -> Vec<(String, String)> {
    std::env::vars()
        .filter(|(name, _)| engine_reads(name))
        .collect()
}

/// Whether the engine's command reads the variable `name` itself, so that
/// a task's variable of that name would change what the command does.
#[must_use]
pub fn engine_reads(name: &str) -> bool {
    let upper = name.to_ascii_uppercase();
    [
        "DOCKER_",
        "CONTAINER_",
        "CONTAINERS_",
        "PODMAN_",
        "BUILDAH_",
        "XDG_",
        "SSL_CERT_",
    ]
    .iter()
    .any(|prefix| upper.starts_with(prefix))
        || matches!(
            upper.as_str(),
            "HOME"
                | "PATH"
                | "TMPDIR"
                | "REGISTRY_AUTH_FILE"
                | "DBUS_SESSION_BUS_ADDRESS"
                | "HTTP_PROXY"
                | "HTTPS_PROXY"
                | "NO_PROXY"
                | "ALL_PROXY"
        )
}

/// Runs a task's container with the engine of the machine. It enforces
/// processor, memory, time and network limits; not disk.
#[derive(Debug, Clone)]
pub struct ContainerExecutor {
    engine: Engine,
    grace: Duration,
}

impl ContainerExecutor {
    /// An executor that uses `engine`, and lets a container `grace` to stop
    /// when asked.
    #[must_use]
    pub fn new(engine: Engine, grace: Duration) -> ContainerExecutor {
        ContainerExecutor { engine, grace }
    }

    fn line(&self, args: Vec<String>, env: Vec<(String, String)>, cwd: &Path) -> CommandLine {
        CommandLine {
            program: self.engine.program.clone(),
            args,
            env,
            cwd: cwd.to_path_buf(),
        }
    }
}

/// `millis` thousandths of a processor as `--cpus` writes them.
fn cpus(millis: u64) -> String {
    format!("{}.{:03}", millis / 1000, millis % 1000)
}

impl Executor for ContainerExecutor {
    fn kind(&self) -> RunnerKind {
        RunnerKind::Container
    }

    fn enforces(&self) -> Enforcement {
        Enforcement {
            cpu: true,
            memory: true,
            time: true,
            network: true,
            disk: false,
        }
    }

    fn prepare(&self, job: &Job) -> Result<Prepared, Refusal> {
        let TaskSpec::Container(spec) = &job.spec else {
            return Err(Refusal::new(
                RefusalKind::Unsupported,
                "the container runner only runs containers",
            ));
        };
        if spec.image.starts_with('-') {
            return Err(Refusal::new(
                RefusalKind::Unsupported,
                "an image reference cannot start with '-'",
            ));
        }
        let attempt = job.attempt;
        let name = format!(
            "paapeos-{}-{}-{}",
            attempt.task, attempt.generation, attempt.incarnation
        );
        let requirements = &job.requirements;
        let mut args: Vec<String> = vec![
            "run".into(),
            "--rm".into(),
            "--name".into(),
            name.clone(),
            "--label".into(),
            format!("paapeos.attempt={}", attempt.key()),
            "--cpus".into(),
            cpus(requirements.cpu_millis),
            "--memory".into(),
            format!("{}b", requirements.memory_bytes),
            "--workdir".into(),
            "/work".into(),
            "--volume".into(),
            format!("{}:/work", job.scratch.display()),
        ];
        if requirements.network == NetworkAccess::None {
            args.extend(["--network".into(), "none".into()]);
        }
        if !job.gpus.is_empty() {
            match self.engine.kind {
                EngineKind::Docker => {
                    args.extend(["--gpus".into(), format!("device={}", job.gpus.join(","))]);
                }
                EngineKind::Podman => {
                    for id in &job.gpus {
                        args.extend(["--device".into(), format!("nvidia.com/gpu={id}")]);
                    }
                }
            }
        }
        // Inside the container the scratch directory is /work.
        let mut task_env = with_env(
            job.env.clone(),
            job.agent_env()
                .into_iter()
                .chain([("PAAPEOS_SCRATCH".to_string(), "/work".to_string())]),
        );
        task_env.retain(|(name, _)| !name.is_empty());
        let sensitive: Vec<&str> = job
            .spec
            .env()
            .iter()
            .filter(|var| var.sensitive)
            .map(|var| var.name.as_str())
            .collect();
        let mut passed = Vec::new();
        for (name, value) in task_env {
            if engine_reads(&name) {
                if sensitive.contains(&name.as_str()) {
                    return Err(Refusal::new(
                        RefusalKind::Unsupported,
                        format!(
                            "{name} is read by the container engine itself, so a sensitive \
                             value of it would show on its command line"
                        ),
                    ));
                }
                args.extend(["--env".into(), format!("{name}={value}")]);
            } else {
                args.extend(["--env".into(), name.clone()]);
                passed.push((name, value));
            }
        }
        if let Some(command) = &spec.command {
            args.extend(["--entrypoint".into(), command.clone()]);
        }
        args.push(spec.image.clone());
        args.extend(spec.args.iter().cloned());

        let cli_env = with_env(with_env(base_env(&job.scratch), engine_env()), passed);
        let quiet_env = with_env(base_env(&job.scratch), engine_env());
        let grace = self.grace.as_secs().to_string();
        Ok(Prepared {
            command: self.line(args, cli_env, &job.scratch),
            stop: Some(StopCommands {
                graceful: self.line(
                    vec!["stop".into(), "--time".into(), grace, name.clone()],
                    quiet_env.clone(),
                    &job.scratch,
                ),
                kill: self.line(
                    vec!["kill".into(), name.clone()],
                    quiet_env.clone(),
                    &job.scratch,
                ),
                cleanup: self.line(
                    vec!["rm".into(), "--force".into(), name],
                    quiet_env,
                    &job.scratch,
                ),
            }),
        })
    }
}
