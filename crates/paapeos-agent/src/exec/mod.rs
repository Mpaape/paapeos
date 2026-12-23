//! The executors: how the agent runs an attempt, behind one trait.
//!
//! An [`Executor`] turns a [`Job`] into a command line ([`Prepared`]),
//! never a shell command; [`supervise`] runs it and is the same for every
//! executor: the program's whole process tree is killed when the attempt
//! is cancelled, runs out of time, or loses its lease, and its output
//! goes to the attempt's [`LogBuffer`](crate::logs::LogBuffer).
//!
//! - [`ProcessExecutor`]: a process of the machine's system. It enforces
//!   only the time limit.
//! - [`ContainerExecutor`]: a container, through the command line of a
//!   container engine (Docker or Podman) found on the machine. It enforces
//!   processor, memory, time and network limits. Without an engine that
//!   answers, the machine does not announce this runner. The task's
//!   environment reaches the container through a private file
//!   ([`env_file`]), never the environment of the engine's own command.
//! - [`VmExecutor`]: a virtual machine of the attempt's own, one QEMU
//!   process. It enforces every limit. Offered where the emulator answers.

mod container;
mod process;
pub mod tree;
mod vm;

pub use container::{engine_reads, find_program, ContainerExecutor, Engine, EngineKind};
pub use process::{directory_inside, inside, ProcessExecutor};
pub use vm::{Emulator, VmExecutor};

use crate::logs::{self, SharedLog};
use paapeos_core::pool::{
    AttemptRef, Enforcement, Gpu, LogStream, Platform, RefusalKind, Requirements, Runner,
    RunnerKind, TaskSpec,
};
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};
use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::sync::watch;
use tokio::time::Instant;

/// One attempt, ready to run: what to run, where, with what, for how long.
#[derive(Clone)]
pub struct Job {
    /// The attempt.
    pub attempt: AttemptRef,
    /// What to run.
    pub spec: TaskSpec,
    /// The task's environment, values and resolved secrets.
    pub env: Vec<(String, String)>,
    /// The attempt's scratch directory, removed afterwards.
    pub scratch: PathBuf,
    /// What it may use.
    pub requirements: Requirements,
    /// The GPU devices it holds, by id.
    pub gpus: Vec<String>,
    /// The GPUs of the machine.
    pub machine_gpus: Vec<Gpu>,
    /// The image its virtual machine starts from, on this machine and
    /// checked, when its spec names one.
    pub image: Option<PathBuf>,
    /// The directory of the scratch space whose files are kept.
    pub artifacts: Option<String>,
}

impl std::fmt::Debug for Job {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Job")
            .field("attempt", &self.attempt)
            .field("spec", &self.spec)
            .field(
                "env",
                &self.env.iter().map(|(name, _)| name).collect::<Vec<_>>(),
            )
            .field("scratch", &self.scratch)
            .field("gpus", &self.gpus)
            .finish_non_exhaustive()
    }
}

impl Job {
    /// The variables the agent adds for every task.
    #[must_use]
    pub fn agent_env(&self) -> Vec<(String, String)> {
        let mut env = vec![
            ("PAAPEOS_TASK".to_string(), self.attempt.task.to_string()),
            (
                "PAAPEOS_ATTEMPT".to_string(),
                self.attempt.generation.to_string(),
            ),
        ];
        env.extend(crate::gpu::environment(&self.machine_gpus, &self.gpus));
        env
    }
}

/// Why an executor will not run a job. Nothing ran.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    /// Why, as the pool names it.
    pub kind: RefusalKind,
    /// Why, in words.
    pub reason: String,
}

impl Refusal {
    /// A refusal of `kind`.
    #[must_use]
    pub fn new(kind: RefusalKind, reason: impl Into<String>) -> Refusal {
        Refusal {
            kind,
            reason: reason.into(),
        }
    }
}

/// A command line to run: a program and its arguments, never a shell.
#[derive(Clone, PartialEq, Eq)]
pub struct CommandLine {
    /// The program, by name (looked up in the `PATH` of `env`) or by path.
    pub program: PathBuf,
    /// Its arguments.
    pub args: Vec<String>,
    /// Its whole environment: nothing of the agent's own is inherited.
    pub env: Vec<(String, String)>,
    /// Where it starts.
    pub cwd: PathBuf,
}

impl std::fmt::Debug for CommandLine {
    /// Prints the names of the variables, never their values.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CommandLine")
            .field("program", &self.program)
            .field("args", &self.args)
            .field(
                "env",
                &self.env.iter().map(|(name, _)| name).collect::<Vec<_>>(),
            )
            .field("cwd", &self.cwd)
            .finish()
    }
}

/// Commands that stop what a [`CommandLine`] started outside its own
/// process tree (a container, which its engine runs).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StopCommands {
    /// Asks it to stop, then kills it after the grace period.
    pub graceful: CommandLine,
    /// Kills it at once.
    pub kill: CommandLine,
    /// Removes what is left of it.
    pub cleanup: CommandLine,
}

/// The end of what a program said on its standard error, when that is not
/// the task's output: the console of a virtual machine.
#[derive(Debug, Clone, Default)]
pub struct Console(Arc<Mutex<Vec<u8>>>);

impl Console {
    /// How much of it is kept.
    const KEPT_BYTES: usize = 4096;

    fn add(&self, bytes: &[u8]) {
        if let Ok(mut kept) = self.0.lock() {
            kept.extend_from_slice(bytes);
            let extra = kept.len().saturating_sub(Console::KEPT_BYTES);
            kept.drain(..extra);
        }
    }

    /// What is kept, as text.
    #[must_use]
    pub fn text(&self) -> String {
        self.0
            .lock()
            .map(|kept| String::from_utf8_lossy(&kept).into_owned())
            .unwrap_or_default()
    }
}

/// What an executor prepared for a job.
#[derive(Debug, Clone)]
pub struct Prepared {
    /// What to start.
    pub command: CommandLine,
    /// How to stop what it starts beyond its process tree.
    pub stop: Option<StopCommands>,
    /// Where the end of its standard error is kept instead of going to the
    /// attempt's log; `None` when that is the task's output too.
    pub console: Option<Console>,
}

/// How the agent runs one kind of task.
pub trait Executor: Send + Sync {
    /// The runner it is.
    fn kind(&self) -> RunnerKind;

    /// The limits it enforces.
    fn enforces(&self) -> Enforcement;

    /// The command line for `job`.
    ///
    /// # Errors
    ///
    /// A [`Refusal`] when it cannot run the job; nothing ran.
    fn prepare(&self, job: &Job) -> Result<Prepared, Refusal>;

    /// What `job` comes to once the command ended as `ended` says, before
    /// its output and its files are reported: for an executor whose command
    /// is not the task's program itself. The default changes nothing.
    fn finish(&self, job: &Job, prepared: &Prepared, ended: Ended, log: &SharedLog) -> Ended {
        let _ = (job, prepared, log);
        ended
    }

    /// The system and architecture its tasks run on when they are not the
    /// machine's own (a container engine that runs Linux in a virtual
    /// machine); `None`, the default, for the machine's.
    fn platform(&self) -> Option<Platform> {
        None
    }

    /// The runner as the machine announces it.
    fn runner(&self) -> Runner {
        Runner {
            kind: self.kind(),
            enforces: self.enforces(),
            platform: self.platform(),
        }
    }
}

/// Why the agent stops an attempt before it ends by itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stop {
    /// The task was cancelled: ask it to stop, kill it after the grace
    /// period, and report it cancelled.
    Cancel,
    /// Its lease ran out: kill it at once and report it fenced.
    Fence,
    /// The server does not know it, or it is no longer current: kill it at
    /// once and report nothing.
    Forget,
    /// The agent is stopping: ask it to stop, kill it after the grace
    /// period, and report it fenced.
    Shutdown,
}

impl Stop {
    /// Whether the program gets the grace period to stop by itself.
    #[must_use]
    pub fn graceful(self) -> bool {
        matches!(self, Stop::Cancel | Stop::Shutdown)
    }
}

/// How often a lease that has not run out on the monotonic clock is
/// looked at on the wall clock.
const WALL_CHECK: Duration = Duration::from_secs(1);

/// When a lease runs out, on two clocks. The monotonic clock is not moved
/// by a change of the system's time, but it stops while the machine sleeps
/// (on Linux and macOS); the wall clock goes on. The lease has run out once
/// either says so, so a laptop that wakes after its lease kills the attempt
/// within a second, whatever its next heartbeat says. A wall clock set
/// forward only fences early, never late.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Lease {
    at: Instant,
    wall: SystemTime,
}

impl Lease {
    /// The lease that runs out `length` after `start`, a moment already
    /// passed (when the request that brought it was sent).
    #[must_use]
    pub fn after(start: Instant, length: Duration) -> Lease {
        let now = SystemTime::now();
        let since = Instant::now().saturating_duration_since(start);
        let wall_start = now.checked_sub(since).unwrap_or(now);
        Lease {
            at: start + length,
            // Too far to say: it has run out, the safe side.
            wall: wall_start.checked_add(length).unwrap_or(wall_start),
        }
    }

    /// A lease on two clocks that disagree, as after a sleep.
    #[cfg(test)]
    pub(crate) fn on_clocks(at: Instant, wall: SystemTime) -> Lease {
        Lease { at, wall }
    }

    /// Whether it has run out at `now` on the monotonic clock, or now on
    /// the wall clock.
    #[must_use]
    pub fn ran_out(&self, now: Instant) -> bool {
        now >= self.at || SystemTime::now() >= self.wall
    }

    /// Whether it lasts longer than `other` (on the monotonic clock).
    #[must_use]
    pub fn outlasts(&self, other: &Lease) -> bool {
        self.at > other.at
    }

    /// When to look at it again: when it runs out on the monotonic clock,
    /// or sooner for the wall clock.
    fn next_check(&self, now: Instant) -> Instant {
        self.at.min(now + WALL_CHECK)
    }
}

/// Waits until `lease` has run out.
async fn lapse(lease: Lease) {
    loop {
        tokio::time::sleep_until(lease.next_check(Instant::now())).await;
        if lease.ran_out(Instant::now()) {
            return;
        }
    }
}

/// What the rest of the agent tells a running attempt.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Control {
    /// Stop it, and why.
    pub stop: Option<Stop>,
    /// When its lease runs out: kill it then, unless renewed. Before the
    /// server accepted its start, when the agent stops preparing it. `None`
    /// when it has none.
    pub lease: Option<Lease>,
}

impl Control {
    /// Why the attempt must stop at `now`: what it was told, or a fence
    /// once its lease ran out. `None` when it goes on.
    #[must_use]
    pub fn stop_at(&self, now: Instant) -> Option<Stop> {
        self.stop.or_else(|| {
            self.lease
                .filter(|lease| lease.ran_out(now))
                .map(|_| Stop::Fence)
        })
    }
}

/// Waits until `control` says to stop, or its lease runs out (a fence).
/// When nobody can tell it anything any more, it is forgotten.
pub async fn stopped(control: &mut watch::Receiver<Control>) -> Stop {
    loop {
        let now = *control.borrow_and_update();
        if let Some(stop) = now.stop_at(Instant::now()) {
            return stop;
        }
        let lapsed = async {
            match now.lease {
                Some(lease) => lapse(lease).await,
                None => std::future::pending().await,
            }
        };
        tokio::select! {
            changed = control.changed() => {
                if changed.is_err() {
                    return Stop::Forget;
                }
            }
            () = lapsed => return Stop::Fence,
        }
    }
}

/// How a supervised command ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ended {
    /// It exited by itself.
    Exited {
        /// Whether it exited with success.
        success: bool,
        /// Its exit code, when it has one.
        code: Option<i32>,
        /// The signal that ended it, on Unix.
        signal: Option<i32>,
    },
    /// What was to run the program ended without doing it, or without
    /// saying how it went, and why.
    Broken(String),
    /// It ran past its time limit and was killed.
    TimedOut(Duration),
    /// The agent stopped it.
    Stopped(Stop),
    /// The agent was told to stop it before it was started: nothing ran.
    StoppedBeforeStart(Stop),
    /// It could not be started at all: nothing ran.
    NotStarted(String),
    /// It was started, then waiting on it failed (this error): its tree
    /// was killed, and what it did is not known.
    Lost(String),
}

/// Runs `prepared` until it ends, its time limit passes, its lease runs
/// out, or `control` says to stop it, and kills its whole process tree in
/// every case but a clean exit (and even then, what it left behind, see
/// [`tree`]). Its output goes to `log`. `on_start` gets the program's
/// process id once it runs.
pub async fn supervise(
    prepared: &Prepared,
    mut control: watch::Receiver<Control>,
    log: SharedLog,
    timeout: Duration,
    grace: Duration,
    on_start: impl FnOnce(Option<u32>),
) -> Ended {
    if let Some(stop) = control.borrow().stop {
        return Ended::StoppedBeforeStart(stop);
    }
    let line = &prepared.command;
    let mut command = tokio::process::Command::new(&line.program);
    command
        .args(&line.args)
        .env_clear()
        .envs(line.env.iter().map(|(k, v)| (k, v)))
        .current_dir(&line.cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let mut child = match tree::TaskTree::spawn(command) {
        Ok(child) => child,
        Err(error) => {
            return Ended::NotStarted(format!("cannot start {}: {error}", line.program.display()))
        }
    };
    let pid = child.id();
    on_start(pid);
    let readers = [
        child
            .take_stdout()
            .map(|out| tokio::spawn(pump(out, LogStream::Stdout, log.clone()))),
        child.take_stderr().map(|err| match &prepared.console {
            Some(console) => tokio::spawn(keep_end(err, console.clone())),
            None => tokio::spawn(pump(err, LogStream::Stderr, log.clone())),
        }),
    ];

    let deadline = Instant::now() + timeout;
    let far = Instant::now() + Duration::from_secs(100 * 365 * 86_400);
    let ended = loop {
        let lease = control.borrow().lease;
        let check = lease.map_or(far, |lease| lease.next_check(Instant::now()));
        tokio::select! {
            status = child.wait() => {
                break match status {
                    Ok(status) => exited(status),
                    Err(error) => Ended::Lost(error.to_string()),
                };
            }
            () = tokio::time::sleep_until(deadline) => break Ended::TimedOut(timeout),
            () = tokio::time::sleep_until(check) => {
                if lease.is_some_and(|lease| lease.ran_out(Instant::now())) {
                    break Ended::Stopped(Stop::Fence);
                }
            }
            changed = control.changed() => {
                if changed.is_err() {
                    // Nobody can stop it any more: the agent is going away.
                    break Ended::Stopped(Stop::Forget);
                }
                if let Some(stop) = control.borrow().stop {
                    break Ended::Stopped(stop);
                }
            }
        }
    };

    let graceful = matches!(ended, Ended::Stopped(stop) if stop.graceful());
    let killed = !matches!(ended, Ended::Exited { .. });
    if killed {
        if let Some(stop) = &prepared.stop {
            let which = if graceful { &stop.graceful } else { &stop.kill };
            run_quietly(which, grace + Duration::from_secs(10)).await;
        }
        // Windows has no polite request to stop: it is killed at once.
        if graceful && cfg!(unix) {
            child.terminate();
            if tokio::time::timeout(grace, child.wait()).await.is_err() {
                logs::note(&log, "it did not stop within the grace period: killed");
            }
        }
    }
    // Also after a clean exit: what the program left behind (in its group,
    // or on Windows its job) does not outlive the attempt.
    child.kill();
    let _ = tokio::time::timeout(Duration::from_secs(5), child.gone()).await;
    if let Some(stop) = &prepared.stop {
        run_quietly(&stop.cleanup, Duration::from_secs(30)).await;
    }
    // A process that escaped the group may hold the pipes open: wait a
    // little for the rest of the output, no more.
    for reader in readers.into_iter().flatten() {
        let abort = reader.abort_handle();
        if tokio::time::timeout(Duration::from_secs(2), reader)
            .await
            .is_err()
        {
            abort.abort();
        }
    }
    logs::flush_all(&log);
    ended
}

fn exited(status: std::process::ExitStatus) -> Ended {
    #[cfg(unix)]
    let signal = std::os::unix::process::ExitStatusExt::signal(&status);
    #[cfg(not(unix))]
    let signal = None;
    Ended::Exited {
        success: status.success(),
        code: status.code(),
        signal,
    }
}

/// Reads one output stream into the attempt's log, keeping a character
/// cut between two reads whole.
async fn pump(mut reader: impl AsyncRead + Unpin, stream: LogStream, log: SharedLog) {
    let mut buffer = vec![0u8; 16 * 1024];
    let mut carry: Vec<u8> = Vec::new();
    loop {
        match reader.read(&mut buffer).await {
            Ok(0) | Err(_) => break,
            Ok(read) => {
                carry.extend_from_slice(&buffer[..read]);
                let keep = logs::incomplete_tail(&carry);
                let complete = carry.len() - keep;
                if complete > 0 {
                    logs::push(&log, stream, &String::from_utf8_lossy(&carry[..complete]));
                    carry.drain(..complete);
                }
            }
        }
    }
    if !carry.is_empty() {
        logs::push(&log, stream, &String::from_utf8_lossy(&carry));
    }
    logs::flush(&log, stream);
}

/// Reads a stream to its end into `console`, which keeps the last of it.
async fn keep_end(mut reader: impl AsyncRead + Unpin, console: Console) {
    let mut buffer = vec![0u8; 16 * 1024];
    while let Ok(read @ 1..) = reader.read(&mut buffer).await {
        console.add(&buffer[..read]);
    }
}

/// Runs a helper command (stopping a container) and waits at most
/// `limit`; its output is not kept.
async fn run_quietly(line: &CommandLine, limit: Duration) {
    let mut command = tokio::process::Command::new(&line.program);
    command
        .args(&line.args)
        .env_clear()
        .envs(line.env.iter().map(|(k, v)| (k, v)))
        .current_dir(&line.cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    if let Ok(mut child) = command.spawn() {
        let _ = tokio::time::timeout(limit, child.wait()).await;
    }
}

/// The environment every task starts from: the few variables of the
/// agent's own that programs need to work (the search path, the home
/// directory, the language; on Windows the system's directories), and
/// nothing else. The agent's other variables never reach a task.
#[must_use]
pub fn base_env(scratch: &std::path::Path) -> Vec<(String, String)> {
    const KEEP: &[&str] = &[
        "PATH",
        "HOME",
        "USER",
        "LOGNAME",
        "LANG",
        "LC_ALL",
        "TZ",
        // Windows.
        "SystemRoot",
        "SystemDrive",
        "windir",
        "ComSpec",
        "PATHEXT",
        "USERPROFILE",
        "USERNAME",
        "APPDATA",
        "LOCALAPPDATA",
        "ProgramData",
        "ProgramFiles",
        "ProgramFiles(x86)",
        "NUMBER_OF_PROCESSORS",
        "PROCESSOR_ARCHITECTURE",
    ];
    // Termux: its programs live under PREFIX, and the library it preloads
    // makes a script's `#!/usr/bin/env` find them. Android's own tools need
    // the other two.
    const ANDROID: &[&str] = &["PREFIX", "LD_PRELOAD", "ANDROID_ROOT", "ANDROID_DATA"];
    let android = if cfg!(target_os = "android") {
        ANDROID
    } else {
        &[]
    };
    let mut env: Vec<(String, String)> = KEEP
        .iter()
        .chain(android)
        .filter_map(|name| {
            std::env::var(name)
                .ok()
                .map(|value| ((*name).to_string(), value))
        })
        .collect();
    let scratch = scratch.display().to_string();
    for name in ["TMPDIR", "TEMP", "TMP"] {
        env.push((name.to_string(), scratch.clone()));
    }
    env.push(("PAAPEOS_SCRATCH".to_string(), scratch));
    env
}

/// The file beside `scratch` (never inside it) where an executor may keep
/// what the attempt's container must read and its task must not change:
/// the container's environment. The agent removes it with the scratch
/// directory.
#[must_use]
pub fn env_file(scratch: &std::path::Path) -> PathBuf {
    beside(scratch, "env")
}

/// The directory beside `scratch` that holds the disks of the attempt's
/// virtual machine, the task's environment among them. The agent removes it
/// with the scratch directory.
#[must_use]
pub fn vm_dir(scratch: &std::path::Path) -> PathBuf {
    beside(scratch, "vm")
}

fn beside(scratch: &std::path::Path, extension: &str) -> PathBuf {
    let name = scratch
        .file_name()
        .map_or_else(|| "attempt".into(), |name| name.to_string_lossy());
    let dir = scratch.parent().unwrap_or(scratch);
    dir.join(format!("{name}.{extension}"))
}

/// `env` with each of `more` set, replacing a variable of the same name
/// (names ignore case on Windows).
#[must_use]
pub fn with_env(
    mut env: Vec<(String, String)>,
    more: impl IntoIterator<Item = (String, String)>,
) -> Vec<(String, String)> {
    for (name, value) in more {
        env.retain(|(existing, _)| !same_name(existing, &name));
        env.push((name, value));
    }
    env
}

fn same_name(a: &str, b: &str) -> bool {
    if cfg!(windows) {
        a.eq_ignore_ascii_case(b)
    } else {
        a == b
    }
}

/// Every executor of this machine, by the runner it is.
#[derive(Clone, Default)]
pub struct Executors {
    executors: Vec<std::sync::Arc<dyn Executor>>,
}

impl std::fmt::Debug for Executors {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_list()
            .entries(self.executors.iter().map(|e| e.runner()))
            .finish()
    }
}

impl Executors {
    /// The executors given, the first of each kind kept.
    #[must_use]
    pub fn new(executors: Vec<std::sync::Arc<dyn Executor>>) -> Executors {
        let mut kept: Vec<std::sync::Arc<dyn Executor>> = Vec::new();
        for executor in executors {
            if !kept.iter().any(|e| e.kind() == executor.kind()) {
                kept.push(executor);
            }
        }
        Executors { executors: kept }
    }

    /// The executor of `kind`, when the machine has one.
    #[must_use]
    pub fn get(&self, kind: RunnerKind) -> Option<&std::sync::Arc<dyn Executor>> {
        self.executors.iter().find(|e| e.kind() == kind)
    }

    /// The runners the machine announces.
    #[must_use]
    pub fn runners(&self) -> Vec<Runner> {
        self.executors.iter().map(|e| e.runner()).collect()
    }
}

#[cfg(test)]
mod tests;
