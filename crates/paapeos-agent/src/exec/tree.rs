//! Killing a task's whole process tree, not only the process the agent
//! started.
//!
//! - **Unix:** every task starts in a process group of its own, and the
//!   agent signals the group (`SIGTERM` to ask, `SIGKILL` to end). A
//!   process that leaves the group on purpose (`setsid`) escapes it.
//! - **Windows:** the agent walks the processes whose parent is the task's,
//!   recursively, and terminates them all. A process whose parent already
//!   exited is not found. (A job object would hold them all, but needs
//!   calls this crate does not make.)

use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};

/// Prepares `command` so that its process tree can be killed as one.
pub fn isolate(command: &mut tokio::process::Command) {
    #[cfg(unix)]
    {
        command.process_group(0);
    }
    #[cfg(windows)]
    {
        // CREATE_NEW_PROCESS_GROUP: a Ctrl-C at the agent's console does
        // not reach the task; CREATE_NO_WINDOW: no console pops up.
        command.creation_flags(0x0000_0200 | 0x0800_0000);
    }
    #[cfg(not(any(unix, windows)))]
    let _ = command;
}

/// Asks the tree of `pid` to stop: `SIGTERM` to its process group on Unix.
/// Windows has no such request; there it does nothing, and the caller kills
/// after its grace period.
pub fn terminate(pid: u32) {
    #[cfg(unix)]
    signal_group(pid, nix::sys::signal::Signal::SIGTERM);
    #[cfg(not(unix))]
    let _ = pid;
}

/// Kills the tree of `pid` at once. Harmless when it is gone already.
///
/// On Windows each pass reads who is whose parent and ends the whole tree
/// with one `taskkill`, awaited without holding up the agent: one program
/// started per pass, not one per process, since starting a program takes
/// about a second on a busy machine.
pub async fn kill(pid: u32) {
    #[cfg(unix)]
    kill_group(pid);
    #[cfg(windows)]
    {
        // Twice: a process may start a child while the first pass runs.
        for _ in 0..2 {
            let tree = tokio::task::spawn_blocking(move || {
                let mut system = System::new();
                refresh_parents(&mut system);
                let mut tree = descendants(&system, pid);
                if system.process(Pid::from_u32(pid)).is_some() {
                    tree.push(pid);
                }
                tree
            })
            .await
            .unwrap_or_default();
            if tree.is_empty() {
                break;
            }
            let mut taskkill = tokio::process::Command::new("taskkill");
            taskkill.arg("/F");
            for member in &tree {
                taskkill.arg("/PID").arg(member.to_string());
            }
            // CREATE_NO_WINDOW: no console pops up.
            taskkill
                .creation_flags(0x0800_0000)
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null());
            // Some may have ended meanwhile: what is left is checked again.
            let _ = taskkill.status().await;
        }
    }
    #[cfg(not(any(unix, windows)))]
    {
        let mut system = System::new();
        refresh_parents(&mut system);
        let mut tree = descendants(&system, pid);
        tree.push(pid);
        for member in tree {
            if let Some(process) = system.process(Pid::from_u32(member)) {
                process.kill();
            }
        }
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
