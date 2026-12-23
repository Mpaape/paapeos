//! The virtual machine executor (ADR 58): one attempt, one QEMU process,
//! one machine that is thrown away with it.
//!
//! The task runs inside, as the guest's administrator, in `/work`. What
//! goes in and out passes through files in a directory only the agent's user
//! can read, beside the scratch directory and removed with the attempt:
//!
//! | File | In the guest |
//! |---|---|
//! | `seed.img` | a FAT volume labelled `CIDATA`: what the image's cloud-init runs, and the task's program, arguments and environment |
//! | `in.tar` | a disk that holds the scratch directory as a tar archive |
//! | `work.img` | an empty disk as large as the task asked for, mounted at `/work` |
//! | `out.img` | a disk whose first sector says how the task ended; a tar archive of the files it keeps follows |
//!
//! The image itself is never written: what the guest changes goes to a
//! temporary file in the same directory. The environment, secrets included,
//! is only in the seed volume, never on the command line.
//!
//! The task's output comes through a virtio port to the emulator's standard
//! output, with nothing else in it. The guest's console goes to the
//! emulator's standard error, of which only the end is kept
//! ([`Console`]) and told when the guest did not do its part.

use super::container::{find_program, said};
use super::{
    base_env, directory_inside, vm_dir, with_env, CommandLine, Console, Ended, Executor, Job,
    Prepared, Refusal,
};
use crate::logs::{self, SharedLog};
use crate::state::create_private_dir;
use paapeos_core::pool::{
    Arch, Enforcement, NetworkAccess, Os, Platform, RefusalKind, RunnerKind, TaskSpec, VmSpec,
};
use std::fs::File;
use std::io::{self, Read as _, Seek as _, SeekFrom, Write as _};
use std::path::{Path, PathBuf};

const SEED: &str = "seed.img";
const INPUT: &str = "in.tar";
const WORK: &str = "work.img";
const OUTPUT: &str = "out.img";

const MIB: u64 = 1 << 20;
/// The disk of a task that asked for none: enough for small files, and
/// sparse on the machine.
const WORK_DEFAULT_BYTES: u64 = 1024 * MIB;
/// The least a file system is made on.
const WORK_MIN_BYTES: u64 = 16 * MIB;
/// The first sector of the output disk.
const STATUS_BYTES: u64 = 512;

/// What the image's cloud-init runs in the guest, once.
const GUEST: &str = r#"#!/bin/sh
# Written by paapeos-agent: runs one task, then turns the machine off.
modprobe -a virtio_console vfat ext4 2>/dev/null
disk() {
  for at in /sys/block/vd*; do
    [ "$(cat "$at/serial")" = "$1" ] && echo "/dev/${at##*/}"
  done
}
out=$(disk out)
say() { printf '%-511s\n' "paapeos $*" > "$out"; sync; }
off() { sync; poweroff -f > /dev/null 2>&1; echo o > /proc/sysrq-trigger; sleep 60; }
fail() { say "failed $*"; off; }
port=
for at in /sys/class/virtio-ports/*; do
  [ "$(cat "$at/name")" = paapeos ] && port=/dev/${at##*/}
done
[ -n "$port" ] || fail "it has no virtio console for the output"
exec > "$port" 2>&1 < /dev/null
mkdir -p /run/paapeos /work
mount -t vfat -o ro "$(disk seed)" /run/paapeos || fail "it cannot read the seed volume"
work=$(disk work)
mkfs.ext4 -q -F "$work" && mount "$work" /work || fail "it cannot make the working disk"
rmdir /work/lost+found
tar -xof "$(disk in)" -C /work || fail "it cannot unpack the files of the task"
export HOME="${HOME:-/root}"
say started
(cd /work && . /run/paapeos/task.sh)
code=$?
cd /
kept=none
if [ -f /run/paapeos/keep ]; then
  if (printf '%-511s\n' "paapeos started"; tar -cf - -C /work "$(cat /run/paapeos/keep)") > "$out"
  then kept=kept; else kept=lost; fi
fi
say "ended $code $kept"
off
"#;

/// The emulator found on the machine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Emulator {
    /// Its command, by full path.
    pub program: PathBuf,
    /// The architecture it runs: the machine's own.
    pub arch: Arch,
    /// The firmware a guest starts with, where the emulator brings none.
    pub firmware: Option<PathBuf>,
}

impl Emulator {
    /// The emulator of the machine's own architecture on the search path,
    /// when it answers and has what a guest needs to start; `None` on a
    /// system this executor does not run on.
    pub async fn detect() -> Option<Emulator> {
        if !cfg!(any(target_os = "linux", target_os = "macos")) {
            return None;
        }
        Emulator::detect_in(Arch::current(), std::env::var_os("PATH").as_deref()).await
    }

    /// [`Emulator::detect`] for `arch`, in the directories of `path` (a
    /// `PATH` value).
    pub async fn detect_in(arch: Arch, path: Option<&std::ffi::OsStr>) -> Option<Emulator> {
        let name = match arch {
            Arch::Amd64 => "qemu-system-x86_64",
            Arch::Arm64 => "qemu-system-aarch64",
            _ => return None,
        };
        let program = find_program(name, path)?;
        let env = base_env(&std::env::temp_dir());
        if said(&program, &["--version"], env).await.is_none() {
            tracing::info!(
                emulator = name,
                "found, but it does not answer: the virtual machine runner is not offered"
            );
            return None;
        }
        let firmware = match arch {
            Arch::Arm64 => {
                let found = arm64_firmware(&program);
                if found.is_none() {
                    tracing::info!(
                        emulator = name,
                        "found, but not the UEFI firmware its guests start with: the virtual \
                         machine runner is not offered"
                    );
                    return None;
                }
                found
            }
            _ => None,
        };
        Some(Emulator {
            program,
            arch,
            firmware,
        })
    }
}

/// The UEFI firmware for 64-bit ARM guests: the one that comes with the
/// emulator, or the package a system has for it.
fn arm64_firmware(program: &Path) -> Option<PathBuf> {
    let beside = program
        .parent()
        .and_then(Path::parent)
        .map(|prefix| prefix.join("share/qemu/edk2-aarch64-code.fd"));
    beside
        .into_iter()
        .chain(
            [
                "/usr/share/qemu-efi-aarch64/QEMU_EFI.fd",
                "/usr/share/edk2/aarch64/QEMU_EFI.fd",
                "/usr/share/AAVMF/AAVMF_CODE.fd",
            ]
            .map(PathBuf::from),
        )
        .find(|path| path.is_file())
}

/// Runs a task in a virtual machine of its own. It enforces every limit:
/// processors (whole ones, rounded up), memory, the size of `/work`, time,
/// and no network.
#[derive(Debug, Clone)]
pub struct VmExecutor {
    emulator: Emulator,
}

impl VmExecutor {
    /// An executor that uses `emulator`.
    #[must_use]
    pub fn new(emulator: Emulator) -> VmExecutor {
        VmExecutor { emulator }
    }

    /// The emulator's arguments. Files of the attempt are named as they are
    /// in its directory, where the emulator starts.
    fn args(&self, job: &Job, image: &Path) -> Vec<String> {
        let needs = &job.requirements;
        let mut args: Vec<String> = Vec::new();
        let mut add = |words: &[&str]| args.extend(words.iter().map(ToString::to_string));
        add(&["-name", &guest_name(job)]);
        add(&["-nodefaults", "-no-user-config", "-no-reboot"]);
        add(&["-display", "none"]);
        match self.emulator.arch {
            Arch::Arm64 => add(&["-machine", "virt,gic-version=max"]),
            // Some systems do not start without a screen to write to.
            _ => add(&["-machine", "q35", "-vga", "std"]),
        }
        if let Some(firmware) = &self.emulator.firmware {
            add(&["-bios", &firmware.display().to_string()]);
        }
        // The first that works here: without hardware support a guest still
        // runs, many times slower.
        let hardware = if cfg!(target_os = "macos") {
            "hvf"
        } else {
            "kvm"
        };
        add(&["-accel", hardware, "-accel", "tcg", "-cpu", "max"]);
        add(&["-smp", &needs.cpu_millis.div_ceil(1000).max(1).to_string()]);
        add(&["-m", &format!("{}M", needs.memory_bytes / MIB)]);
        add(&["-chardev", "file,id=console,path=/dev/stderr"]);
        add(&["-serial", "chardev:console"]);
        // Not `stdio`: its input ends at once, and the guest would wait for
        // ever for somebody to listen.
        add(&["-chardev", "file,id=task,path=/dev/stdout"]);
        add(&["-device", "virtio-serial-pci"]);
        add(&["-device", "virtserialport,chardev=task,name=paapeos"]);
        let image = image.display().to_string().replace(',', ",,");
        let drives = [
            ("root", image.as_str(), "format=qcow2,snapshot=on"),
            ("seed", SEED, "format=raw,readonly=on"),
            ("in", INPUT, "format=raw,readonly=on"),
            ("work", WORK, "format=raw,cache=unsafe"),
            ("out", OUTPUT, "format=raw,cache=unsafe"),
        ];
        for (id, file, how) in drives {
            add(&["-drive", &format!("file={file},if=none,id={id},{how}")]);
            let first = if id == "root" { ",bootindex=0" } else { "" };
            add(&[
                "-device",
                &format!("virtio-blk-pci,drive={id},serial={id}{first}"),
            ]);
        }
        if needs.network == NetworkAccess::Allowed {
            add(&["-netdev", "user,id=net"]);
            add(&["-device", "virtio-net-pci,netdev=net,romfile="]);
        } else {
            add(&["-nic", "none"]);
        }
        args
    }
}

impl Executor for VmExecutor {
    fn kind(&self) -> RunnerKind {
        RunnerKind::VirtualMachine
    }

    fn enforces(&self) -> Enforcement {
        Enforcement::all()
    }

    fn platform(&self) -> Option<Platform> {
        Some(Platform {
            os: Os::Linux,
            arch: self.emulator.arch,
        })
    }

    fn prepare(&self, job: &Job) -> Result<Prepared, Refusal> {
        let TaskSpec::VirtualMachine(spec) = &job.spec else {
            return Err(Refusal::new(
                RefusalKind::Unsupported,
                "the virtual machine runner only runs virtual machines",
            ));
        };
        let Some(image) = &job.image else {
            return Err(Refusal::new(
                RefusalKind::InputUnavailable,
                format!("image {} is not on this machine", spec.image),
            ));
        };
        check_image(image)?;
        let unwritable = |error: io::Error| {
            Refusal::new(
                RefusalKind::RunnerUnavailable,
                format!("cannot write the virtual machine's disks: {error}"),
            )
        };
        let image = std::path::absolute(image).map_err(unwritable)?;
        let dir = std::path::absolute(vm_dir(&job.scratch)).map_err(unwritable)?;
        // Left by an earlier start: start afresh.
        let _ = std::fs::remove_dir_all(&dir);
        create_private_dir(&dir).map_err(unwritable)?;

        let input = pack(&job.scratch, &dir.join(INPUT)).map_err(unwritable)?;
        let asked = job.requirements.disk_bytes;
        if asked > 0 && input > asked.max(WORK_MIN_BYTES) {
            return Err(Refusal::new(
                RefusalKind::Unsupported,
                format!("the task's inputs take {input} bytes, more than the {asked} bytes of disk it asked for"),
            ));
        }
        let work = if asked > 0 {
            asked.max(WORK_MIN_BYTES)
        } else {
            WORK_DEFAULT_BYTES.max(input.saturating_mul(2))
        };
        sparse(&dir.join(WORK), work).map_err(unwritable)?;
        // An archive of small files is larger than they are.
        let kept = job.artifacts.as_ref().map_or(0, |_| work.saturating_mul(2));
        sparse(&dir.join(OUTPUT), kept.saturating_add(MIB)).map_err(unwritable)?;
        let seed = seed(job, spec).map_err(unwritable)?;
        private(&dir.join(SEED))
            .and_then(|mut file| file.write_all(&seed))
            .map_err(unwritable)?;

        Ok(Prepared {
            command: CommandLine {
                program: self.emulator.program.clone(),
                args: self.args(job, &image),
                // What the guest writes to its image goes to TMPDIR.
                env: base_env(&dir),
                cwd: dir,
            },
            stop: None,
            console: Some(Console::default()),
        })
    }

    /// How the guest said the task ended, and the files it kept, back in the
    /// scratch directory.
    fn finish(&self, job: &Job, prepared: &Prepared, ended: Ended, log: &SharedLog) -> Ended {
        let output = vm_dir(&job.scratch).join(OUTPUT);
        let status = status(&output);
        let started = matches!(status, Some(Status::Started | Status::Ended { .. }));
        let ended = match (ended, status) {
            (Ended::Exited { success: true, .. }, Some(Status::Ended { code, kept })) => {
                match (code, &job.artifacts) {
                    (0, Some(dir)) if !kept => Ended::Broken(format!(
                        "the files the task left could not be taken out of its virtual machine: \
                         {dir} is no longer a directory there, or needs more room than twice \
                         the size of /work"
                    )),
                    (0, Some(dir)) => match unpack(&output, &job.scratch, dir) {
                        Ok(()) => exited(code),
                        Err(error) => Ended::Broken(format!(
                            "the files the task left could not be taken out of its virtual \
                             machine: {error}"
                        )),
                    },
                    _ => exited(code),
                }
            }
            (Ended::Exited { .. }, Some(Status::Failed(reason))) => Ended::Broken(format!(
                "the virtual machine could not run the task: {reason}"
            )),
            (Ended::Exited { success: true, .. }, _) => {
                Ended::Broken("the virtual machine stopped before the task ended".into())
            }
            (Ended::Exited { code, signal, .. }, _) => Ended::Broken(format!(
                "the emulator failed ({})",
                match (code, signal) {
                    (Some(code), _) => format!("code {code}"),
                    (None, Some(signal)) => format!("signal {signal}"),
                    (None, None) => "no code".into(),
                }
            )),
            (other, _) => other,
        };
        let console = prepared.console.as_ref().map(Console::text);
        let console = console.as_deref().unwrap_or_default().trim();
        if matches!(ended, Ended::TimedOut(_)) && !started {
            logs::note(
                log,
                "the virtual machine never began the task: does its image run cloud-init?",
            );
        }
        let explain = match ended {
            Ended::Broken(_) => true,
            Ended::TimedOut(_) => !started,
            _ => false,
        };
        if explain && !console.is_empty() {
            logs::note(log, &format!("the end of its console:\n{console}"));
        }
        ended
    }
}

fn exited(code: i32) -> Ended {
    Ended::Exited {
        success: code == 0,
        code: Some(code),
        signal: None,
    }
}

/// The attempt, as the guest and the list of processes name it.
fn guest_name(job: &Job) -> String {
    let attempt = job.attempt;
    format!(
        "paapeos-{}-{}-{}",
        attempt.task, attempt.generation, attempt.incarnation
    )
}

/// A new file only the agent's user can read.
fn private(path: &Path) -> io::Result<File> {
    let mut options = File::options();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path)
}

/// An empty disk of `bytes` (rounded up to a whole MiB) that takes no room
/// until it is written.
fn sparse(path: &Path, bytes: u64) -> io::Result<()> {
    private(path)?.set_len(bytes.div_ceil(MIB).saturating_mul(MIB))
}

/// Writes what `scratch` holds as a tar archive at `path`, links as links,
/// and says how large it is.
fn pack(scratch: &Path, path: &Path) -> io::Result<u64> {
    let mut archive = tar::Builder::new(io::BufWriter::new(private(path)?));
    archive.follow_symlinks(false);
    archive.append_dir_all(".", scratch)?;
    let file = archive.into_inner()?.into_inner()?;
    Ok(file.metadata()?.len())
}

/// Refuses an image that is not one whole qcow2 file: one that names
/// another file would show the guest what the agent's user can read on the
/// machine.
fn check_image(image: &Path) -> Result<(), Refusal> {
    let refuse = |why: String| {
        Err(Refusal::new(
            RefusalKind::Unsupported,
            format!("{} {why}", image.display()),
        ))
    };
    let mut header = [0u8; 80];
    if let Err(error) = File::open(image).and_then(|mut file| file.read_exact(&mut header)) {
        return refuse(format!("cannot be read as an image: {error}"));
    }
    let word = |at: usize| u32::from_be_bytes(header[at..at + 4].try_into().unwrap_or_default());
    if &header[..4] != b"QFI\xfb" {
        return refuse("is not a qcow2 image".into());
    }
    let backing_file = word(8) != 0 || word(12) != 0;
    // The third incompatible feature, from version 3 on.
    let data_file = word(4) >= 3 && word(76) & 0b100 != 0;
    if backing_file || data_file {
        return refuse("is only part of an image: it names another file".into());
    }
    Ok(())
}

/// `word` as a shell reads it back unchanged.
fn quoted(word: &str) -> String {
    format!("'{}'", word.replace('\'', r"'\''"))
}

/// What the guest's shell reads to become the task's program: its
/// environment, then the program in place of the shell.
fn task_script(job: &Job, spec: &VmSpec) -> String {
    let env = with_env(
        job.env.clone(),
        job.agent_env()
            .into_iter()
            .chain([("PAAPEOS_SCRATCH".to_string(), "/work".to_string())]),
    );
    let mut script = String::new();
    for (name, value) in env.iter().filter(|(name, _)| !name.is_empty()) {
        script.push_str(&format!("export {name}={}\n", quoted(value)));
    }
    script.push_str("exec");
    for word in std::iter::once(&spec.command).chain(&spec.args) {
        script.push(' ');
        script.push_str(&quoted(word));
    }
    script.push('\n');
    script
}

/// The seed volume: a small FAT file system labelled `CIDATA`, where
/// cloud-init looks for what to do.
fn seed(job: &Job, spec: &VmSpec) -> io::Result<Vec<u8>> {
    let name = guest_name(job);
    let meta = format!("instance-id: {name}\nlocal-hostname: {name}\n");
    let task = task_script(job, spec);
    let keep = job.artifacts.as_ref().map(|dir| format!("./{dir}"));
    let mut files = vec![
        ("user-data", GUEST),
        ("meta-data", meta.as_str()),
        ("task.sh", task.as_str()),
    ];
    if let Some(keep) = &keep {
        files.push(("keep", keep));
    }
    let size = files.iter().map(|(_, text)| text.len()).sum::<usize>() + (1 << 20);
    let mut volume = io::Cursor::new(vec![0u8; size.next_multiple_of(4096)]);
    fatfs::format_volume(
        &mut volume,
        fatfs::FormatVolumeOptions::new().volume_label(*b"CIDATA     "),
    )?;
    {
        let system = fatfs::FileSystem::new(&mut volume, fatfs::FsOptions::new())?;
        for (name, text) in files {
            let mut file = system.root_dir().create_file(name)?;
            file.write_all(text.as_bytes())?;
            file.flush()?;
        }
        system.unmount()?;
    }
    Ok(volume.into_inner())
}

/// What the guest wrote in the first sector of the output disk.
#[derive(Debug, PartialEq, Eq)]
enum Status {
    /// The task began.
    Started,
    /// The guest could not begin it, and why.
    Failed(String),
    /// The task ended.
    Ended {
        /// With this exit code.
        code: i32,
        /// Whether the files it keeps are on the disk.
        kept: bool,
    },
}

/// The status on the output disk; `None` when the guest wrote none.
fn status(output: &Path) -> Option<Status> {
    let mut sector = Vec::new();
    File::open(output)
        .ok()?
        .take(STATUS_BYTES)
        .read_to_end(&mut sector)
        .ok()?;
    let text = String::from_utf8_lossy(&sector);
    let said = text.lines().next()?.strip_prefix("paapeos ")?.trim_end();
    let (what, rest) = said.split_once(' ').unwrap_or((said, ""));
    match what {
        "started" => Some(Status::Started),
        "failed" => Some(Status::Failed(rest.to_string())),
        "ended" => {
            let (code, kept) = rest.split_once(' ')?;
            Some(Status::Ended {
                code: code.parse().ok()?,
                kept: kept == "kept",
            })
        }
        _ => None,
    }
}

/// Puts the files the guest archived after its status in `scratch`, in
/// place of what was there. Only regular files: a link or a device the
/// guest made is left out.
fn unpack(output: &Path, scratch: &Path, dir: &str) -> io::Result<()> {
    std::fs::remove_dir_all(scratch)?;
    std::fs::create_dir_all(scratch)?;
    directory_inside(scratch, dir).map_err(|refusal| io::Error::other(refusal.reason))?;
    let mut disk = File::open(output)?;
    disk.seek(SeekFrom::Start(STATUS_BYTES))?;
    let mut archive = tar::Archive::new(io::BufReader::new(disk));
    for entry in archive.entries()? {
        let mut entry = entry?;
        if entry.header().entry_type().is_file() {
            entry.unpack_in(scratch)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_status_is_what_the_guest_wrote() {
        let dir = crate::state::TempDir::new("vm-status");
        let disk = dir.0.join("out");
        let read = |text: &str| {
            std::fs::write(&disk, format!("{text:<511}\nrest")).unwrap();
            status(&disk)
        };
        assert_eq!(read("paapeos started"), Some(Status::Started));
        assert_eq!(
            read("paapeos ended 3 none"),
            Some(Status::Ended {
                code: 3,
                kept: false
            })
        );
        assert_eq!(
            read("paapeos failed it cannot"),
            Some(Status::Failed("it cannot".into()))
        );
        for bad in ["", "paapeos", "paapeos ended x kept", "other started"] {
            assert_eq!(read(bad), None, "{bad}");
        }
        std::fs::write(&disk, [0u8; 1024]).unwrap();
        assert_eq!(status(&disk), None);
        assert_eq!(status(&dir.0.join("missing")), None);
    }

    #[test]
    fn a_word_reaches_the_program_as_it_was() {
        assert_eq!(quoted("a b"), "'a b'");
        assert_eq!(quoted("it's $HOME\n"), "'it'\\''s $HOME\n'");
    }

    #[test]
    fn an_image_that_names_another_file_is_refused() {
        let dir = crate::state::TempDir::new("vm-image");
        let image = dir.0.join("image.qcow2");
        let check = |change: &dyn Fn(&mut [u8])| {
            let mut header = vec![0u8; 112];
            header[..4].copy_from_slice(b"QFI\xfb");
            header[7] = 3;
            change(&mut header);
            std::fs::write(&image, header).unwrap();
            check_image(&image)
        };
        assert_eq!(check(&|_| ()), Ok(()));
        assert!(check(&|header| header[15] = 104).is_err(), "a backing file");
        assert!(check(&|header| header[79] = 4).is_err(), "a data file");
        assert!(check(&|header| header[0] = 0).is_err(), "another format");
        std::fs::write(&image, b"QFI").unwrap();
        assert!(check_image(&image).is_err());
    }
}
