//! Runs a [`Plan`]. Each step that changes something records how to undo
//! it; when a step fails, what this run did is undone, newest first, and
//! the [`Failure`] says what could not be.
//!
//! Files are written beside their place and renamed over it, after the
//! old one is kept aside, so a binary or a unit is never half written.
//! Temporary names are made with `O_EXCL`, which never follows a link
//! someone left there.

use crate::plan::{Owner, Plan, Step};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// How the executor behaves.
#[derive(Clone, Copy, Debug)]
pub struct Options {
    /// Gives files and directories their owners (as root). Off in tests,
    /// which run as an ordinary user in a temporary root.
    pub set_owners: bool,
}

/// A secret handed to a [`Step::Setup`] through its variable.
pub struct Secret<'a> {
    /// The variable's name.
    pub env: &'a str,
    /// Its value; never printed.
    pub value: &'a str,
}

/// A plan that did not finish.
#[derive(Debug)]
pub struct Failure {
    /// The step that failed.
    pub step: String,
    /// Why.
    pub error: String,
    /// What this run did and then undid.
    pub undone: Vec<String>,
    /// What stays changed: done and not undoable, or whose undo failed.
    pub left: Vec<String>,
}

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} failed: {}", self.step, self.error)?;
        if self.undone.is_empty() {
            write!(f, "\nnothing had been changed before it")?;
        } else {
            write!(f, "\nundone: {}", self.undone.join("; "))?;
        }
        if !self.left.is_empty() {
            write!(f, "\nleft as it is: {}", self.left.join("; "))?;
        }
        Ok(())
    }
}

impl std::error::Error for Failure {}

/// How to undo one done step.
enum Undo {
    /// Nothing to undo.
    None,
    /// Done, and cannot be undone: said if the plan fails.
    Kept(String),
    /// Run a command.
    Command(Vec<String>),
    /// Remove a directory this run made.
    RemoveDir(PathBuf),
    /// Put back a file this run replaced (`Some(backup)`) or remove one it
    /// made (`None`).
    Restore(PathBuf, Option<PathBuf>),
    /// Put back a file this run moved aside to remove it.
    Unremove(PathBuf, PathBuf),
    /// Make again a directory this run removed because it was empty.
    MakeDir(PathBuf),
    /// Windows services.
    StartService(String),
    /// Stop a Windows service this run started.
    StopService(String),
    /// Delete a Windows service this run registered.
    DeleteService(String),
}

/// What a done step leaves to clean up once the whole plan succeeded.
enum Cleanup {
    /// A backup or a removed file, deleted at the end.
    Delete(PathBuf),
}

/// Runs `plan`, printing each step to `out` as it starts.
///
/// # Errors
///
/// A [`Failure`] when a step fails; what this run did was undone as far as
/// it could be, and the failure says what was left.
pub fn execute(
    plan: &Plan,
    secrets: &[Secret<'_>],
    options: Options,
    out: &mut dyn Write,
) -> Result<(), Failure> {
    let mut done: Vec<(String, Undo)> = Vec::new();
    let mut cleanup: Vec<Cleanup> = Vec::new();
    let total = plan.steps.len();
    for (index, step) in plan.steps.iter().enumerate() {
        let _ = writeln!(out, "[{}/{total}] {step}", index + 1);
        match run(step, secrets, options, &mut cleanup, out) {
            Ok(undo) => done.push((step.to_string(), undo)),
            Err(error) => {
                if let Step::Command { may_fail: true, .. } = step {
                    let _ = writeln!(out, "      (did not succeed, which is fine here: {error})");
                    continue;
                }
                let mut failure = undo_all(plan, step.to_string(), error, done);
                // Backups the undo put back are already gone. One that is
                // still here is the only copy of a file that could not be
                // put back: it is kept, and said.
                for Cleanup::Delete(path) in cleanup {
                    if std::fs::symlink_metadata(&path).is_ok() {
                        failure
                            .left
                            .push(format!("the old file is kept at {}", path.display()));
                    }
                }
                return Err(failure);
            }
        }
    }
    for Cleanup::Delete(path) in cleanup {
        if let Err(error) = std::fs::remove_file(&path) {
            if error.kind() != std::io::ErrorKind::NotFound {
                let _ = writeln!(out, "      could not delete {}: {error}", path.display());
            }
        }
    }
    Ok(())
}

fn undo_all(plan: &Plan, step: String, error: String, done: Vec<(String, Undo)>) -> Failure {
    let mut undone = Vec::new();
    let mut left = Vec::new();
    for (what, undo) in done.into_iter().rev() {
        let result = match undo {
            Undo::None => continue,
            Undo::Kept(why) => {
                left.push(why);
                continue;
            }
            Undo::Command(argv) => run_command(&argv).map(|_| ()),
            Undo::RemoveDir(path) => remove_tree(&path),
            Undo::Restore(path, Some(backup)) => rename(&backup, &path),
            Undo::Restore(path, None) => std::fs::remove_file(&path).map_err(|e| e.to_string()),
            Undo::Unremove(path, aside) => rename(&aside, &path),
            Undo::MakeDir(path) => std::fs::create_dir(&path).map_err(|e| e.to_string()),
            Undo::StartService(name) => windows::start(&name),
            Undo::StopService(name) => windows::stop(&name, std::time::Duration::from_secs(60)),
            Undo::DeleteService(name) => windows::delete(&name),
        };
        match result {
            Ok(()) => undone.push(what),
            Err(error) => left.push(format!("{what} (its undo failed: {error})")),
        }
    }
    for argv in &plan.after_undo {
        if let Err(error) = run_command(argv) {
            left.push(format!("{} (failed: {error})", argv.join(" ")));
        }
    }
    Failure {
        step,
        error,
        undone,
        left,
    }
}

fn run(
    step: &Step,
    secrets: &[Secret<'_>],
    options: Options,
    cleanup: &mut Vec<Cleanup>,
    out: &mut dyn Write,
) -> Result<Undo, String> {
    match step {
        Step::Command { argv, undo, .. } => {
            run_command(argv)?;
            Ok(match undo {
                Some(undo) => Undo::Command(undo.clone()),
                None if trivially_undone(argv) => Undo::None,
                None => Undo::Kept(format!("{step}")),
            })
        }
        Step::Directory { path, mode, owner } => directory(path, *mode, owner, options),
        Step::Binary { from, to } => {
            let mut source =
                std::fs::File::open(from).map_err(|e| format!("{}: {e}", from.display()))?;
            replace(to, 0o755, &Owner::Root, options, cleanup, |file| {
                std::io::copy(&mut source, file).map(|_| ())
            })
        }
        Step::File {
            path,
            contents,
            mode,
            owner,
        } => replace(path, *mode, owner, options, cleanup, |file| {
            file.write_all(contents.as_bytes())
        }),
        Step::Remove { path } => {
            if std::fs::symlink_metadata(path).is_err() {
                return Ok(Undo::None);
            }
            let aside = beside(path, "removed");
            rename(path, &aside)?;
            cleanup.push(Cleanup::Delete(aside.clone()));
            Ok(Undo::Unremove(path.clone(), aside))
        }
        Step::RemoveEmptyDir { path } => match std::fs::remove_dir(path) {
            Ok(()) => Ok(Undo::MakeDir(path.clone())),
            Err(_) => Ok(Undo::None),
        },
        Step::Purge { path } => {
            remove_tree(path)?;
            Ok(Undo::Kept(format!("{} was deleted", path.display())))
        }
        Step::Setup {
            argv,
            account,
            secret_env,
            cwd,
        } => {
            let secret = secrets
                .iter()
                .find(|secret| secret.env == *secret_env)
                .ok_or_else(|| format!("{secret_env} was not given"))?;
            setup(argv, account.as_deref(), secret, cwd, options, out)?;
            Ok(Undo::Kept(format!("{step}")))
        }
        Step::WindowsService {
            name,
            display,
            binary,
            args,
            account,
            exists,
        } => {
            windows::register(name, display, binary, args, account, *exists)?;
            Ok(if *exists {
                Undo::Kept(format!("{step}"))
            } else {
                Undo::DeleteService(name.clone())
            })
        }
        Step::WaitUntilFails { argv, timeout } => {
            let started = std::time::Instant::now();
            while run_command(argv).is_ok() {
                if started.elapsed() > *timeout {
                    return Err(format!("`{}` still finds it", argv.join(" ")));
                }
                std::thread::sleep(std::time::Duration::from_millis(250));
            }
            Ok(Undo::None)
        }
        Step::StartWindowsService { name } => {
            windows::start(name)?;
            Ok(Undo::StopService(name.clone()))
        }
        Step::StopWindowsService { name, timeout } => {
            windows::stop(name, *timeout)?;
            Ok(Undo::StartService(name.clone()))
        }
        Step::DeleteWindowsService { name } => {
            windows::delete(name)?;
            Ok(Undo::Kept(format!("{step}")))
        }
    }
}

/// Commands whose effect needs no undo of its own: a reload, or a detail
/// of an account whose creation is undone as a whole.
fn trivially_undone(argv: &[String]) -> bool {
    let args: Vec<&str> = argv.iter().map(String::as_str).collect();
    matches!(
        args.as_slice(),
        ["systemctl", "daemon-reload"]
            | ["launchctl", "enable", ..]
            | ["icacls", ..]
            | ["takeown", ..]
    ) || (args.first() == Some(&"dscl") && args.len() > 4)
}

fn run_command(argv: &[String]) -> Result<(), String> {
    let (program, args) = argv.split_first().ok_or("an empty command")?;
    let output = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .output()
        .map_err(|error| format!("cannot run {program}: {error}"))?;
    if output.status.success() {
        return Ok(());
    }
    let stderr = String::from_utf8_lossy(&output.stderr);
    let stdout = String::from_utf8_lossy(&output.stdout);
    let said = if stderr.trim().is_empty() {
        stdout.trim().to_string()
    } else {
        stderr.trim().to_string()
    };
    Err(format!("{program} ended with {}: {said}", output.status))
}

fn rename(from: &Path, to: &Path) -> Result<(), String> {
    std::fs::rename(from, to).map_err(|error| {
        format!(
            "cannot move {} to {}: {error}",
            from.display(),
            to.display()
        )
    })
}

/// Removes a directory and what is in it without following links (a link
/// is removed, not what it points to); a missing one is fine.
fn remove_tree(path: &Path) -> Result<(), String> {
    match std::fs::symlink_metadata(path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(format!("{}: {error}", path.display())),
        Ok(metadata) if metadata.is_dir() => {
            std::fs::remove_dir_all(path).map_err(|error| format!("{}: {error}", path.display()))
        }
        Ok(_) => std::fs::remove_file(path).map_err(|error| format!("{}: {error}", path.display())),
    }
}

/// A name beside `path` that nobody else uses: hidden, with this process's
/// id and a counter.
fn beside(path: &Path, what: &str) -> PathBuf {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let name = path
        .file_name()
        .map_or_else(String::new, |name| name.to_string_lossy().into_owned());
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    path.with_file_name(format!(".{name}.paapeos-{what}-{}-{n}", std::process::id()))
}

/// Makes `path`'s missing parents (mode 0755, root's), returning the ones
/// made, outermost first.
fn parents(path: &Path, options: Options) -> Result<Vec<PathBuf>, String> {
    let mut missing = Vec::new();
    let mut dir = path.parent();
    while let Some(current) = dir {
        if current.as_os_str().is_empty() || std::fs::symlink_metadata(current).is_ok() {
            break;
        }
        missing.push(current.to_path_buf());
        dir = current.parent();
    }
    missing.reverse();
    for dir in &missing {
        make_dir(dir, 0o755)?;
        set_owner(dir, &Owner::Root, options)?;
    }
    Ok(missing)
}

fn make_dir(path: &Path, mode: u32) -> Result<(), String> {
    #[cfg(unix)]
    let builder = {
        use std::os::unix::fs::DirBuilderExt;
        let mut builder = std::fs::DirBuilder::new();
        builder.mode(mode);
        builder
    };
    #[cfg(not(unix))]
    let builder = std::fs::DirBuilder::new();
    builder
        .create(path)
        .map_err(|error| format!("cannot make {}: {error}", path.display()))?;
    set_mode(path, mode)
}

fn set_mode(path: &Path, mode: u32) -> Result<(), String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode))
            .map_err(|error| format!("cannot set the mode of {}: {error}", path.display()))
    }
    #[cfg(not(unix))]
    {
        let _ = (path, mode);
        Ok(())
    }
}

#[cfg(unix)]
fn ids(owner: &Owner) -> Result<(u32, u32), String> {
    let id = |flag: &str, account: &str| -> Result<u32, String> {
        // A new account may take a moment to be seen (macOS's directory
        // services cache).
        for attempt in 0..20 {
            let output = Command::new("id")
                .args([flag, account])
                .output()
                .map_err(|error| format!("cannot run id: {error}"))?;
            if let Ok(id) = String::from_utf8_lossy(&output.stdout).trim().parse() {
                return Ok(id);
            }
            if attempt < 19 {
                std::thread::sleep(std::time::Duration::from_millis(250));
            }
        }
        Err(format!("the account {account} does not exist"))
    };
    match owner {
        Owner::Root => Ok((0, 0)),
        Owner::RootGroup(account) => Ok((0, id("-g", account)?)),
        Owner::Account(account) => Ok((id("-u", account)?, id("-g", account)?)),
    }
}

fn set_owner(path: &Path, owner: &Owner, options: Options) -> Result<(), String> {
    if !options.set_owners {
        return Ok(());
    }
    #[cfg(unix)]
    {
        let (uid, gid) = ids(owner)?;
        std::os::unix::fs::lchown(path, Some(uid), Some(gid))
            .map_err(|error| format!("cannot give {} to {owner}: {error}", path.display()))
    }
    #[cfg(not(unix))]
    {
        let _ = (path, owner);
        Ok(())
    }
}

fn directory(path: &Path, mode: u32, owner: &Owner, options: Options) -> Result<Undo, String> {
    match std::fs::symlink_metadata(path) {
        Ok(metadata) if metadata.is_dir() => {
            // It is there (an upgrade): the right owner and mode again.
            set_mode(path, mode)?;
            set_owner(path, owner, options)?;
            Ok(Undo::None)
        }
        Ok(_) => Err(format!(
            "{} exists and is not a directory (a link is never followed)",
            path.display()
        )),
        Err(_) => {
            let made = parents(path, options)?;
            make_dir(path, mode)?;
            set_owner(path, owner, options)?;
            // Undoing removes the outermost directory this run made.
            Ok(Undo::RemoveDir(
                made.into_iter()
                    .next()
                    .unwrap_or_else(|| path.to_path_buf()),
            ))
        }
    }
}

/// Writes `path` beside it and renames it over it; the old file is kept as
/// a hard link (or a copy) until the plan ends, for the undo.
fn replace(
    path: &Path,
    mode: u32,
    owner: &Owner,
    options: Options,
    cleanup: &mut Vec<Cleanup>,
    write: impl FnOnce(&mut std::fs::File) -> std::io::Result<()>,
) -> Result<Undo, String> {
    let made = parents(path, options)?;
    if let Ok(metadata) = std::fs::symlink_metadata(path) {
        if metadata.is_dir() {
            return Err(format!("{} is a directory", path.display()));
        }
    }
    let new = beside(path, "new");
    let result = (|| {
        let mut open = std::fs::OpenOptions::new();
        open.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            open.mode(0o600);
        }
        let mut file = open
            .open(&new)
            .map_err(|error| format!("cannot write {}: {error}", new.display()))?;
        write(&mut file)
            .and_then(|()| file.sync_all())
            .map_err(|error| format!("cannot write {}: {error}", new.display()))?;
        drop(file);
        set_mode(&new, mode)?;
        set_owner(&new, owner, options)
    })();
    if let Err(error) = result {
        let _ = std::fs::remove_file(&new);
        return Err(error);
    }
    let backup = if std::fs::symlink_metadata(path).is_ok() {
        let backup = beside(path, "old");
        if std::fs::hard_link(path, &backup).is_err() {
            std::fs::copy(path, &backup)
                .map_err(|error| format!("cannot keep a copy of {}: {error}", path.display()))?;
        }
        cleanup.push(Cleanup::Delete(backup.clone()));
        Some(backup)
    } else {
        None
    };
    if let Err(error) = rename(&new, path) {
        let _ = std::fs::remove_file(&new);
        return Err(error);
    }
    Ok(match (backup, made.into_iter().next()) {
        (None, Some(dir)) => Undo::RemoveDir(dir),
        (backup, _) => Undo::Restore(path.to_path_buf(), backup),
    })
}

fn setup(
    argv: &[String],
    account: Option<&str>,
    secret: &Secret<'_>,
    cwd: &Path,
    options: Options,
    out: &mut dyn Write,
) -> Result<(), String> {
    let (program, args) = argv.split_first().ok_or("an empty command")?;
    let mut command = Command::new(program);
    command
        .args(args)
        .env(secret.env, secret.value)
        .current_dir(cwd)
        .stdin(Stdio::null());
    #[cfg(unix)]
    if let (Some(account), true) = (account, options.set_owners) {
        use std::os::unix::process::CommandExt;
        // Run as the account; std drops root's supplementary groups.
        let (uid, gid) = ids(&Owner::Account(account.to_string()))?;
        command.uid(uid).gid(gid);
    }
    #[cfg(not(unix))]
    let _ = (account, options);
    let output = command
        .output()
        .map_err(|error| format!("cannot run {program}: {error}"))?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    if output.status.success() {
        if let Some(first) = stdout.lines().next() {
            let _ = writeln!(out, "      {first}");
        }
        return Ok(());
    }
    let stderr = String::from_utf8_lossy(&output.stderr);
    Err(said_by(&stderr, secret.value))
}

/// What a program said when it failed: its `error:` lines (or all of
/// them), without colours and without a line that holds the secret.
fn said_by(stderr: &str, secret: &str) -> String {
    let plain = strip_ansi(stderr);
    let lines: Vec<&str> = plain
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.contains(secret))
        .collect();
    let errors: Vec<&str> = lines
        .iter()
        .copied()
        .filter(|line| line.starts_with("error:"))
        .collect();
    if errors.is_empty() {
        lines.join(" ")
    } else {
        errors.join(" ")
    }
}

/// Text without terminal colour sequences (`ESC [ ... letter`).
fn strip_ansi(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' {
            for next in chars.by_ref() {
                if next.is_ascii_alphabetic() {
                    break;
                }
            }
        } else {
            out.push(c);
        }
    }
    out
}

#[cfg(windows)]
use crate::windows;

/// Stand-ins where there is no Windows service control manager.
#[cfg(not(windows))]
mod windows {
    use std::path::Path;
    use std::time::Duration;

    const NOT_HERE: &str = "Windows services exist only on Windows";

    pub(super) fn register(
        _name: &str,
        _display: &str,
        _binary: &Path,
        _args: &[String],
        _account: &str,
        _exists: bool,
    ) -> Result<(), String> {
        Err(NOT_HERE.into())
    }
    pub(super) fn start(_name: &str) -> Result<(), String> {
        Err(NOT_HERE.into())
    }
    pub(super) fn stop(_name: &str, _timeout: Duration) -> Result<(), String> {
        Err(NOT_HERE.into())
    }
    pub(super) fn delete(_name: &str) -> Result<(), String> {
        Err(NOT_HERE.into())
    }
}

#[cfg(test)]
mod tests;
