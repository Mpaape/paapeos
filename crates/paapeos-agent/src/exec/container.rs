//! The container executor: a container started through the command line of
//! the container engine installed on the machine (Podman or Docker).
//!
//! The container gets the attempt's scratch directory as `/work`, starts
//! there, and is limited to the processor and memory the task asked for
//! (`--cpus`, `--memory`), and to no network when it must have none.
//!
//! The task's environment reaches the container through an `--env-file`
//! that only the agent's user can read, written beside the scratch directory
//! (never inside it, where the container could change it) and removed with
//! the attempt. It never reaches the environment of the engine's own
//! command, which runs on the machine, outside the container, as the
//! agent's user: a variable such as `LD_PRELOAD` would otherwise load a
//! library of the task's into it. Nor is it ever on the command line, where
//! other users of the machine could read it. The engine's command starts in
//! the agent's work directory, not in the scratch directory. On a system
//! with `SELinux`, Podman may need the volume relabelled, which this
//! executor does not do.

use super::{
    base_env, env_file, with_env, CommandLine, Executor, Job, Prepared, Refusal, StopCommands,
};
use paapeos_core::pool::{
    Enforcement, NetworkAccess, Os, Platform, RefusalKind, RunnerKind, TaskSpec,
};
use std::io::Write as _;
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

    /// The template of `info --format` that prints what the engine's
    /// containers run on, as `<os>/<arch>`.
    fn platform_template(self) -> &'static str {
        match self {
            EngineKind::Podman => "{{.Host.OS}}/{{.Host.Arch}}",
            EngineKind::Docker => "{{.OSType}}/{{.Architecture}}",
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
    /// The system and architecture its containers run on, as its `info`
    /// says: Linux in a virtual machine on macOS or Windows. `None` when
    /// it did not say; the machine's own are assumed.
    pub platform: Option<Platform>,
}

/// What an engine's `info` said.
enum Info {
    /// It did not answer.
    Silent,
    /// It answered, without saying what its containers run on.
    Unsaid,
    /// Its containers run on this.
    Platform(Platform),
}

impl Engine {
    /// The first engine of `kinds` (in that order) whose command is on the
    /// search path, answers `info` within twenty seconds and runs Linux
    /// containers (the only ones this executor starts); `None` when none
    /// does.
    pub async fn detect(kinds: &[EngineKind]) -> Option<Engine> {
        Engine::detect_in(kinds, std::env::var_os("PATH").as_deref()).await
    }

    /// [`Engine::detect`] in the directories of `path` (a `PATH` value).
    pub async fn detect_in(kinds: &[EngineKind], path: Option<&std::ffi::OsStr>) -> Option<Engine> {
        for &kind in kinds {
            let Some(program) = find_program(kind.command(), path) else {
                continue;
            };
            let mut engine = Engine {
                kind,
                program,
                platform: None,
            };
            match engine.info().await {
                Info::Silent => tracing::info!(
                    engine = kind.command(),
                    "found, but it does not answer: the container runner is not offered"
                ),
                Info::Platform(platform) if platform.os != Os::Linux => tracing::info!(
                    engine = kind.command(),
                    %platform,
                    "it runs containers of another system, and the container runner only runs \
                     Linux containers: it is not offered"
                ),
                Info::Platform(platform) => {
                    engine.platform = Some(platform);
                    return Some(engine);
                }
                Info::Unsaid => return Some(engine),
            }
        }
        None
    }

    /// What `<engine> info` says: the platform of its containers when
    /// `info --format` answers with one, else whether plain `info`
    /// succeeds (an engine whose `info` has no such template).
    async fn info(&self) -> Info {
        let template = self.kind.platform_template();
        if let Some(said) = self.run(&["info", "--format", template]).await {
            return Platform::parse(&said).map_or(Info::Unsaid, Info::Platform);
        }
        if self.run(&["info"]).await.is_some() {
            Info::Unsaid
        } else {
            Info::Silent
        }
    }

    /// What `<engine> <args>` printed when it succeeded within twenty
    /// seconds.
    async fn run(&self, args: &[&str]) -> Option<String> {
        said(&self.program, args, engine_env()).await
    }
}

/// What `program` printed with `args` and only the environment `env`, when
/// it succeeded within twenty seconds.
pub(super) async fn said(
    program: &Path,
    args: &[&str],
    env: Vec<(String, String)>,
) -> Option<String> {
    let mut command = tokio::process::Command::new(program);
    command
        .args(args)
        .env_clear()
        .envs(env)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true);
    match tokio::time::timeout(Duration::from_secs(20), command.output()).await {
        Ok(Ok(output)) if output.status.success() => {
            Some(String::from_utf8_lossy(&output.stdout).into_owned())
        }
        _ => None,
    }
}

/// The full path of `name` in the directories of `path` (a `PATH` value),
/// trying the extensions of `PATHEXT` on Windows.
#[must_use]
pub fn find_program(name: &str, path: Option<&std::ffi::OsStr>) -> Option<PathBuf> {
    // On Windows a name without an extension is tried with each of
    // `PATHEXT`; one that has an extension is taken as it is.
    let extensions: Vec<String> = if cfg!(windows) && Path::new(name).extension().is_none() {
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

    fn platform(&self) -> Option<Platform> {
        self.engine.platform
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
        let file = env_file(&job.scratch);
        write_env_file(&file, &task_env)?;
        args.extend(["--env-file".into(), file.display().to_string()]);
        if let Some(command) = &spec.command {
            args.extend(["--entrypoint".into(), command.clone()]);
        }
        args.push(spec.image.clone());
        args.extend(spec.args.iter().cloned());

        // The engine's command runs on the machine: it gets the agent's
        // minimal environment and what the engine needs, never a variable
        // of the task's, and starts outside the scratch directory.
        let outside = job
            .scratch
            .parent()
            .map_or_else(|| job.scratch.clone(), Path::to_path_buf);
        let cli_env = with_env(base_env(&outside), engine_env());
        let grace = self.grace.as_secs().to_string();
        Ok(Prepared {
            command: self.line(args, cli_env.clone(), &outside),
            stop: Some(StopCommands {
                graceful: self.line(
                    vec!["stop".into(), "--time".into(), grace, name.clone()],
                    cli_env.clone(),
                    &outside,
                ),
                kill: self.line(vec!["kill".into(), name.clone()], cli_env.clone(), &outside),
                cleanup: self.line(vec!["rm".into(), "--force".into(), name], cli_env, &outside),
            }),
            console: None,
        })
    }
}

/// Writes `env` to `file` in the format of `--env-file` (one `NAME=value`
/// per line), readable by the agent's user only (mode `0600` on Unix).
///
/// # Errors
///
/// A [`Refusal`]: `unsupported` for a value with a line break, which the
/// format cannot hold, `runner_unavailable` when the file cannot be written.
fn write_env_file(file: &Path, env: &[(String, String)]) -> Result<(), Refusal> {
    let mut text = String::new();
    for (name, value) in env {
        if value.contains(['\n', '\r']) {
            return Err(Refusal::new(
                RefusalKind::Unsupported,
                format!("the value of {name} has a line break, which a container's environment file cannot hold"),
            ));
        }
        text.push_str(name);
        text.push('=');
        text.push_str(value);
        text.push('\n');
    }
    let unwritable = |error: std::io::Error| {
        Refusal::new(
            RefusalKind::RunnerUnavailable,
            format!("cannot write the container's environment file: {error}"),
        )
    };
    // A file left by an earlier start keeps its mode: start afresh.
    let _ = std::fs::remove_file(file);
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut out = options.open(file).map_err(unwritable)?;
    out.write_all(text.as_bytes()).map_err(unwritable)?;
    out.sync_all().map_err(unwritable)
}
