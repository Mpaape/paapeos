//! Killing a task's whole process tree, not only the process the agent
//! started.
//!
//! - **Unix:** every task starts in a process group of its own, and the
//!   agent signals the group (`SIGTERM` to ask, `SIGKILL` to end). A
//!   process that leaves the group on purpose (`setsid`) escapes it.
//! - **Windows:** every task is held in a job object, assigned while its
//!   first process is still suspended, so whatever it starts is in the job
//!   too, also after its parent exits. Killing terminates the job. The job
//!   dies with its last handle, so the tasks of an agent that crashes do
//!   not outlive it.

use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};
use tokio::process::{ChildStderr, ChildStdout, Command};

/// A started task: its first process and everything that one starts, killed
/// as one.
#[derive(Debug)]
pub struct TaskTree {
    /// On Unix the leader of the task's process group.
    #[cfg(not(windows))]
    child: tokio::process::Child,
    #[cfg(windows)]
    child: Box<dyn process_wrap::tokio::ChildWrapper>,
    #[cfg(windows)]
    job: process_wrap::tokio::JobObjectHandle,
    pid: Option<u32>,
}

impl TaskTree {
    /// Starts `command` as the root of a tree of its own.
    ///
    /// # Errors
    ///
    /// When the program cannot be started; nothing of it runs then.
    #[cfg(not(windows))]
    pub fn spawn(mut command: Command) -> std::io::Result<TaskTree> {
        #[cfg(unix)]
        command.process_group(0);
        let child = command.spawn()?;
        let pid = child.id();
        Ok(TaskTree { child, pid })
    }

    /// Starts `command` as the root of a tree of its own.
    ///
    /// # Errors
    ///
    /// When the program cannot be started, or cannot be put in a job
    /// object; nothing of it runs then.
    #[cfg(windows)]
    pub fn spawn(command: Command) -> std::io::Result<TaskTree> {
        use process_wrap::tokio::{
            CommandWrap, CreationFlags, JobObject, JobObjectChild, KillOnDrop,
        };

        // CREATE_NEW_PROCESS_GROUP: a Ctrl-C at the agent's console does
        // not reach the task; CREATE_NO_WINDOW: no console pops up.
        let child = CommandWrap::from(command)
            .wrap(CreationFlags(0x0000_0200 | 0x0800_0000))
            .wrap(JobObject)
            .wrap(KillOnDrop)
            .spawn()?;
        // Returning early drops the child, which kills it (`KillOnDrop`).
        let job = (child.as_ref() as &dyn std::any::Any)
            .downcast_ref::<JobObjectChild>()
            .ok_or_else(|| std::io::Error::other("the task has no job object"))?
            .job_handle()
            .clone();
        let pid = child.id();
        Ok(TaskTree { child, job, pid })
    }

    /// The process id of the first process, the leader.
    #[must_use]
    pub fn id(&self) -> Option<u32> {
        self.pid
    }

    /// The leader's standard output, the first time it is asked for.
    pub fn take_stdout(&mut self) -> Option<ChildStdout> {
        #[cfg(not(windows))]
        let out = &mut self.child.stdout;
        #[cfg(windows)]
        let out = self.child.stdout();
        out.take()
    }

    /// The leader's standard error, the first time it is asked for.
    pub fn take_stderr(&mut self) -> Option<ChildStderr> {
        #[cfg(not(windows))]
        let err = &mut self.child.stderr;
        #[cfg(windows)]
        let err = self.child.stderr();
        err.take()
    }

    /// Waits for the leader to exit, whatever else of the tree still runs.
    ///
    /// # Errors
    ///
    /// When the system cannot say how it ended.
    pub async fn wait(&mut self) -> std::io::Result<std::process::ExitStatus> {
        #[cfg(not(windows))]
        let leader = &mut self.child;
        // Not the wrapper's own `wait`, which returns once the job is empty.
        #[cfg(windows)]
        let leader = self.child.inner_mut();
        leader.wait().await
    }

    /// Asks the tree to stop: `SIGTERM` to its process group on Unix.
    /// Windows has no such request; there it does nothing, and the caller
    /// kills after its grace period.
    pub fn terminate(&self) {
        #[cfg(unix)]
        if let Some(pid) = self.pid {
            signal_group(pid, nix::sys::signal::Signal::SIGTERM);
        }
    }

    /// Kills the tree at once. Harmless when it is gone already.
    pub fn kill(&mut self) {
        #[cfg(unix)]
        if let Some(pid) = self.pid {
            kill_group(pid);
        }
        #[cfg(not(windows))]
        let _ = self.child.start_kill();
        // Fails only when there is nothing left to terminate.
        #[cfg(windows)]
        let _ = self.job.terminate(1);
    }

    /// Waits until what [`kill`](TaskTree::kill) ended is gone: the leader
    /// on Unix, every process of the job on Windows.
    pub async fn gone(&mut self) {
        let _ = self.child.wait().await;
    }
}

/// Kills the process group `pid` leads.
#[cfg(unix)]
pub(crate) fn kill_group(pid: u32) {
    signal_group(pid, nix::sys::signal::Signal::SIGKILL);
}

#[cfg(unix)]
fn signal_group(pid: u32, signal: nix::sys::signal::Signal) {
    if let Ok(group) = i32::try_from(pid) {
        if group > 1 {
            // ESRCH (nothing left in the group) is the expected end.
            let _ = nix::sys::signal::killpg(nix::unistd::Pid::from_raw(group), signal);
        }
    }
}

/// Reads the table of processes: who is whose parent, and nothing more.
///
/// Cheap on every system, however busy: what it costs to measure the
/// processor time of a process grows with how busy the machine is (on a
/// loaded Windows machine, measuring every process took tens of seconds),
/// so that is only measured for the processes of an attempt
/// ([`refresh_usage`]). Killing a tree needs only this.
pub fn refresh_parents(system: &mut System) {
    system.refresh_processes_specifics(ProcessesToUpdate::All, true, ProcessRefreshKind::nothing());
}

/// Reads who is whose parent, then the memory and processor use of the
/// trees of `roots` only. Processor use is measured between two readings
/// of the same `system`.
pub fn refresh_usage(system: &mut System, roots: &[u32]) {
    refresh_parents(system);
    let members: Vec<Pid> = roots
        .iter()
        .flat_map(|&root| {
            let mut tree = descendants(system, root);
            tree.push(root);
            tree
        })
        .map(Pid::from_u32)
        .collect();
    if !members.is_empty() {
        system.refresh_processes_specifics(
            ProcessesToUpdate::Some(&members),
            true,
            ProcessRefreshKind::nothing().with_memory().with_cpu(),
        );
    }
}

/// Whether the process `pid` is still there (a zombie nobody reaped yet
/// counts as gone). Reads that one process only.
#[must_use]
pub fn alive(pid: u32) -> bool {
    let pid = Pid::from_u32(pid);
    let mut system = System::new();
    system.refresh_processes_specifics(
        ProcessesToUpdate::Some(&[pid]),
        true,
        ProcessRefreshKind::nothing(),
    );
    system.process(pid).is_some_and(|process| {
        !matches!(
            process.status(),
            sysinfo::ProcessStatus::Zombie | sysinfo::ProcessStatus::Dead
        )
    })
}

/// Every process below `root` in `system`'s table (not `root` itself).
#[must_use]
pub fn descendants(system: &System, root: u32) -> Vec<u32> {
    let mut children: std::collections::HashMap<u32, Vec<u32>> = std::collections::HashMap::new();
    for (pid, process) in system.processes() {
        if let Some(parent) = process.parent() {
            children
                .entry(parent.as_u32())
                .or_default()
                .push(pid.as_u32());
        }
    }
    let mut found = Vec::new();
    let mut next = vec![root];
    while let Some(pid) = next.pop() {
        for &child in children.get(&pid).map_or(&[][..], Vec::as_slice) {
            if child != root && !found.contains(&child) {
                found.push(child);
                next.push(child);
            }
        }
    }
    found
}

/// What the tree of `root` uses now: processor time in thousandths of a
/// processor, and memory.
#[must_use]
pub fn usage(system: &System, root: u32) -> (u64, u64) {
    let mut tree = descendants(system, root);
    tree.push(root);
    tree.into_iter()
        .filter_map(|pid| system.process(Pid::from_u32(pid)))
        .fold((0, 0), |(cpu, memory), process| {
            // `cpu_usage` is a percentage of one processor.
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let millis = (f64::from(process.cpu_usage().max(0.0)) * 10.0) as u64;
            (cpu + millis, memory + process.memory())
        })
}
