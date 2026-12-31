use super::*;
use crate::logs::LogBuffer;
use crate::state::TempDir;
use paapeos_core::pool::{
    ContainerSpec, EnvVar, MachineId, NetworkAccess, ProcessSpec, TaskId, VmSpec,
};
use std::sync::{Arc, Mutex};

fn attempt() -> AttemptRef {
    AttemptRef {
        task: TaskId(12),
        generation: 2,
        machine: MachineId(3),
        incarnation: 5,
    }
}

fn job(scratch: &Path, spec: TaskSpec) -> Job {
    let env = spec
        .env()
        .iter()
        .filter_map(|var| Some((var.name.clone(), var.value.clone()?)))
        .collect();
    Job {
        attempt: attempt(),
        spec,
        env,
        scratch: scratch.to_path_buf(),
        requirements: Requirements::default(),
        gpus: Vec::new(),
        machine_gpus: Vec::new(),
        image: None,
        artifacts: None,
    }
}

fn log(cap: usize, secrets: &[&str]) -> SharedLog {
    Arc::new(Mutex::new(LogBuffer::new(
        secrets.iter().map(|s| (*s).to_string()).collect(),
        cap,
    )))
}

/// Everything the buffer holds, as (standard output, standard error). It
/// takes the pieces out of the buffer, as sending them would.
fn drain(log: &SharedLog) -> (String, String) {
    let mut buffer = log.lock().unwrap();
    let (mut out, mut err) = (String::new(), String::new());
    while !buffer.is_empty() {
        let pieces = buffer.take();
        for piece in &pieces {
            match piece.stream {
                LogStream::Stderr => err.push_str(&piece.text),
                _ => out.push_str(&piece.text),
            }
        }
        buffer.ack(pieces.last().unwrap().seq);
    }
    (out, err)
}

fn control() -> (watch::Sender<Control>, watch::Receiver<Control>) {
    watch::channel(Control::default())
}

use std::path::Path;

#[test]
fn a_lease_runs_out_on_whichever_clock_says_so_first() {
    let now = Instant::now();
    let later = now + Duration::from_secs(60);
    let wall = std::time::SystemTime::now();
    let lease = Lease::after(now, Duration::from_secs(60));
    assert!(!lease.ran_out(now));
    assert!(lease.ran_out(later));
    // Slept: the wall clock went on, the monotonic one did not.
    let slept = Lease::on_clocks(later, wall - Duration::from_secs(1));
    assert!(slept.ran_out(now));
    let control = Control {
        stop: None,
        lease: Some(slept),
    };
    assert_eq!(control.stop_at(now), Some(Stop::Fence));
    // A renewal is kept when it lasts longer.
    assert!(Lease::after(now, Duration::from_secs(90)).outlasts(&lease));
    assert!(!lease.outlasts(&Lease::after(now, Duration::from_secs(90))));
}

#[test]
fn a_path_must_stay_inside_the_scratch_directory() {
    let base = Path::new("scratch");
    assert_eq!(inside(base, "src/app").unwrap(), base.join("src/app"));
    assert!(inside(base, "./src").is_ok());
    for bad in ["", "/etc", "\\x", "a/../../b", "..", "C:\\x"] {
        assert!(inside(base, bad).is_err(), "{bad}");
    }
}

#[test]
fn a_process_starts_from_a_minimal_environment() {
    let dir = TempDir::new("env");
    let bin = dir.0.join("bin");
    let tool = fake_program(&bin, "tool");
    let executor = ProcessExecutor::with_search_path(Some(bin.clone().into_os_string()));
    let mut spec = ProcessSpec::new("tool");
    spec.args = vec!["--flag".into()];
    spec.env = vec![
        EnvVar::plain("MODE", "fast"),
        EnvVar::plain("PAAPEOS_TASK", "spoofed"),
    ];
    spec.workdir = Some("sub/dir".into());
    let prepared = executor
        .prepare(&job(&dir.0, TaskSpec::Process(spec)))
        .unwrap();
    let line = &prepared.command;
    assert_eq!(line.program, tool, "found in the agent's own search path");
    assert_eq!(line.cwd, dir.0.join("sub/dir"));
    assert!(line.cwd.is_dir());
    let get = |name: &str| {
        line.env
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v.as_str())
    };
    assert_eq!(get("MODE"), Some("fast"));
    assert_eq!(get("PAAPEOS_TASK"), Some("12"), "the agent's own wins");
    assert_eq!(get("PAAPEOS_ATTEMPT"), Some("2"));
    assert_eq!(get("TMPDIR"), Some(dir.0.display().to_string().as_str()));
    assert!(
        get("CARGO_MANIFEST_DIR").is_none(),
        "nothing else of the agent's"
    );
    assert!(prepared.stop.is_none());

    // A relative path runs from the working directory, not the agent's.
    let mut spec = ProcessSpec::new("./build");
    spec.workdir = Some("src".into());
    let prepared = executor
        .prepare(&job(&dir.0, TaskSpec::Process(spec)))
        .unwrap();
    assert_eq!(prepared.command.program, dir.0.join("src").join("./build"));

    // A program the agent cannot find is refused before anything runs.
    let missing = executor
        .prepare(&job(&dir.0, TaskSpec::Process(ProcessSpec::new("nothing"))))
        .unwrap_err();
    assert_eq!(missing.kind, RefusalKind::RunnerUnavailable);

    let container = TaskSpec::Container(ContainerSpec::new("example.org/x:1"));
    let refused = executor.prepare(&job(&dir.0, container)).unwrap_err();
    assert_eq!(refused.kind, RefusalKind::Unsupported);
    assert!(executor.enforces().time && !executor.enforces().memory);
}

/// An executable file named `name` in `dir` (with `.exe` on Windows).
fn fake_program(dir: &Path, name: &str) -> PathBuf {
    std::fs::create_dir_all(dir).unwrap();
    let file = dir.join(format!("{name}{}", std::env::consts::EXE_SUFFIX));
    std::fs::write(&file, "#!/bin/sh\necho \"I am the machine's\"\n").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    file
}

/// A task's `PATH` cannot make an allowed program name start another
/// program: the name is looked up in the agent's own search path first.
#[test]
fn a_tasks_path_does_not_choose_the_program() {
    let dir = TempDir::new("task-path");
    let machine_bin = dir.0.join("machine-bin");
    let ours = fake_program(&machine_bin, "cargo");
    let scratch = dir.0.join("scratch");
    let theirs = fake_program(&scratch, "cargo");
    let executor = ProcessExecutor::with_search_path(Some(machine_bin.into_os_string()));
    let mut spec = ProcessSpec::new("cargo");
    spec.env = vec![EnvVar::plain("PATH", &scratch.display().to_string())];
    let prepared = executor
        .prepare(&job(&scratch, TaskSpec::Process(spec)))
        .unwrap();
    assert_eq!(prepared.command.program, ours);
    assert_ne!(prepared.command.program, theirs);
    let path = prepared
        .command
        .env
        .iter()
        .find(|(name, _)| name == "PATH")
        .map(|(_, value)| value.clone());
    assert_eq!(
        path.as_deref(),
        Some(scratch.display().to_string().as_str()),
        "the task's PATH still reaches what its program starts"
    );
}

fn engine(kind: EngineKind) -> ContainerExecutor {
    ContainerExecutor::new(
        Engine {
            kind,
            program: PathBuf::from("/usr/bin").join(kind.command()),
            platform: None,
        },
        Duration::from_secs(7),
    )
}

#[test]
fn a_container_is_limited_and_never_shows_a_value_on_its_command_line() {
    let dir = TempDir::new("container");
    let scratch = dir.0.join("12-2-5");
    std::fs::create_dir_all(&scratch).unwrap();
    let mut spec = ContainerSpec::new("registry.example.org/build:1");
    spec.command = Some("/bin/make".into());
    spec.args = vec!["all".into()];
    spec.env = vec![
        EnvVar::sensitive("TOKEN", "hunter22-value"),
        EnvVar::sensitive("DOCKER_CONFIG", "/secret/place"),
        EnvVar::plain("DOCKER_HOST", "tcp://192.0.2.10:2375"),
    ];
    let mut job = job(&scratch, TaskSpec::Container(spec));
    job.requirements.cpu_millis = 1500;
    job.requirements.memory_bytes = 1 << 30;
    job.requirements.network = NetworkAccess::None;
    job.gpus = vec!["GPU-1".into()];
    let prepared = engine(EngineKind::Docker).prepare(&job).unwrap();
    let args = prepared.command.args.join(" ");
    assert!(
        args.starts_with("run --rm --name paapeos-12-2-5 "),
        "{args}"
    );
    assert!(args.contains("--cpus 1.500 --memory 1073741824b"), "{args}");
    assert!(args.contains(&format!("--volume {}:/work", scratch.display())));
    assert!(args.contains("--network none"));
    assert!(args.contains("--gpus device=GPU-1"));
    let file = env_file(&scratch);
    assert_eq!(
        file,
        dir.0.join("12-2-5.env"),
        "beside the scratch directory"
    );
    assert!(
        args.contains(&format!("--env-file {}", file.display())),
        "{args}"
    );
    assert!(args.ends_with("--entrypoint /bin/make registry.example.org/build:1 all"));
    assert!(!args.contains("hunter22-value") && !args.contains("192.0.2.10"));
    let written = std::fs::read_to_string(&file).unwrap();
    for line in [
        "TOKEN=hunter22-value",
        "DOCKER_CONFIG=/secret/place",
        "DOCKER_HOST=tcp://192.0.2.10:2375",
        "PAAPEOS_SCRATCH=/work",
        "PAAPEOS_TASK=12",
    ] {
        assert!(written.lines().any(|l| l == line), "{line} in {written}");
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&file).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }
    // Nothing of the task's reaches the engine's own environment.
    let env = &prepared.command.env;
    assert!(env.iter().all(|(name, _)| name != "TOKEN"));
    assert!(env.iter().all(|(_, value)| value != "hunter22-value"));
    assert!(!env.contains(&("DOCKER_HOST".into(), "tcp://192.0.2.10:2375".into())));
    assert_eq!(prepared.command.cwd, dir.0, "not the scratch directory");
    let stop = prepared.stop.unwrap();
    assert_eq!(
        stop.graceful.args,
        ["stop", "--time", "7", "paapeos-12-2-5"]
    );
    assert_eq!(stop.kill.args, ["kill", "paapeos-12-2-5"]);
    assert_eq!(stop.cleanup.args, ["rm", "--force", "paapeos-12-2-5"]);
    assert!(stop
        .kill
        .env
        .iter()
        .all(|(_, value)| value != "hunter22-value"));

    let podman = engine(EngineKind::Podman).prepare(&job).unwrap();
    assert!(podman
        .command
        .args
        .join(" ")
        .contains("--device nvidia.com/gpu=GPU-1"));

    // A line break cannot be written to an environment file.
    let mut spec = ContainerSpec::new("example.org/x:1");
    spec.env = vec![EnvVar::plain("MULTI", "one\nTWO=two")];
    let refused = engine(EngineKind::Docker)
        .prepare(&self::job(&scratch, TaskSpec::Container(spec)))
        .unwrap_err();
    assert_eq!(refused.kind, RefusalKind::Unsupported);
    let dashed = ContainerSpec::new("--privileged");
    assert!(engine(EngineKind::Docker)
        .prepare(&self::job(&scratch, TaskSpec::Container(dashed)))
        .is_err());
    let runner = engine(EngineKind::Podman).runner();
    assert_eq!(runner.kind, RunnerKind::Container);
    assert!(runner.enforces.cpu && runner.enforces.network && !runner.enforces.disk);
}

/// A variable of the task's that a dynamic loader reads (`LD_PRELOAD`)
/// would load a library of the task's into the engine's command, which runs
/// on the machine outside the container: it goes to the container only.
#[test]
fn a_loader_variable_never_reaches_the_engines_own_command() {
    let dir = TempDir::new("preload");
    let scratch = dir.0.join("1-1-1");
    std::fs::create_dir_all(&scratch).unwrap();
    let mut spec = ContainerSpec::new("registry.example.org/build:1");
    spec.env = vec![
        EnvVar::plain("LD_PRELOAD", "./x.so"),
        EnvVar::plain("LD_LIBRARY_PATH", "."),
        EnvVar::plain("GCONV_PATH", "."),
        EnvVar::plain("PATH", "."),
    ];
    for kind in [EngineKind::Docker, EngineKind::Podman] {
        let prepared = engine(kind)
            .prepare(&job(&scratch, TaskSpec::Container(spec.clone())))
            .unwrap();
        let line = &prepared.command;
        for name in ["LD_PRELOAD", "LD_LIBRARY_PATH", "GCONV_PATH"] {
            assert!(
                line.env.iter().all(|(n, _)| n != name),
                "{name} reached the engine"
            );
        }
        assert!(line.env.iter().all(|(_, value)| value != "."));
        assert_ne!(line.cwd, scratch);
        let stop = prepared.stop.unwrap();
        for helper in [&stop.graceful, &stop.kill, &stop.cleanup] {
            assert!(helper.env.iter().all(|(n, _)| n != "LD_PRELOAD"));
            assert_ne!(helper.cwd, scratch);
        }
        let written = std::fs::read_to_string(env_file(&scratch)).unwrap();
        assert!(written.lines().any(|l| l == "LD_PRELOAD=./x.so"));
    }
}

#[cfg(unix)]
#[test]
fn an_engine_is_found_on_the_search_path() {
    use std::os::unix::fs::PermissionsExt;
    let dir = TempDir::new("path");
    let program = dir.0.join("podman");
    std::fs::write(&program, b"").unwrap();
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o644)).unwrap();
    let path = std::env::join_paths([dir.0.clone()]).unwrap();
    assert_eq!(find_program("podman", Some(&path)), None, "not executable");
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(find_program("podman", Some(&path)), Some(program));
    assert_eq!(find_program("docker", Some(&path)), None);
    assert_eq!(find_program("podman", None), None);
}

/// The container runner says what its containers run on, as the engine's
/// `info` says it (Linux in a virtual machine on macOS or Windows); an
/// engine that runs only containers of another system is not offered; one
/// whose `info` has no template is, on the machine's own platform.
#[cfg(unix)]
#[tokio::test]
async fn an_engine_says_what_its_containers_run_on() {
    use std::os::unix::fs::PermissionsExt;
    let fake = |name: &str, script: &str| {
        let dir = TempDir::new(name);
        let program = dir.0.join("docker");
        std::fs::write(&program, format!("#!/bin/sh\n{script}\n")).unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
        dir
    };
    let detect = |dir: &TempDir| {
        let path = std::env::join_paths([dir.0.clone()]).unwrap();
        async move { Engine::detect_in(&[EngineKind::Docker], Some(&path)).await }
    };

    let vm = fake(
        "engine-vm",
        r#"case "$*" in *--format*) echo "linux/aarch64";; esac; exit 0"#,
    );
    let engine = detect(&vm).await.expect("a Linux engine is offered");
    let platform = Platform {
        os: paapeos_core::pool::Os::Linux,
        arch: paapeos_core::pool::Arch::Arm64,
    };
    assert_eq!(engine.platform, Some(platform));
    let runner = ContainerExecutor::new(engine, Duration::from_secs(1)).runner();
    assert_eq!(runner.platform, Some(platform));

    let windows = fake(
        "engine-windows",
        r#"case "$*" in *--format*) echo "windows/x86_64";; esac; exit 0"#,
    );
    assert_eq!(detect(&windows).await, None, "Windows containers");

    let old = fake(
        "engine-old",
        r#"case "$*" in *--format*) exit 125;; esac; exit 0"#,
    );
    let engine = detect(&old).await.expect("an engine that answers info");
    assert_eq!(engine.platform, None);

    let broken = fake("engine-broken", "exit 1");
    assert_eq!(detect(&broken).await, None);
}

const IMAGE: &str = "sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

/// A virtual machine job in `dir`, from an image that is only a header, and
/// its executor.
fn vm(dir: &TempDir) -> (VmExecutor, Job) {
    let scratch = dir.0.join("12-2-5");
    std::fs::create_dir_all(scratch.join("src")).unwrap();
    std::fs::write(scratch.join("src/input"), "the input").unwrap();
    let image = dir.0.join("an,image.qcow2");
    let mut header = vec![0u8; 512];
    header[..8].copy_from_slice(b"QFI\xfb\0\0\0\x03");
    std::fs::write(&image, header).unwrap();
    let mut spec = VmSpec::new(IMAGE.parse().unwrap(), "/bin/make");
    spec.args = vec!["it's".into(), "$HOME".into()];
    spec.env = vec![
        EnvVar::sensitive("TOKEN", "hunter22-value"),
        EnvVar::plain("MULTI", "one\ntwo"),
    ];
    let mut job = job(&scratch, TaskSpec::VirtualMachine(spec));
    job.image = Some(image);
    job.artifacts = Some("out".into());
    let executor = VmExecutor::new(Emulator {
        program: "/usr/bin/qemu-system-x86_64".into(),
        arch: paapeos_core::pool::Arch::Amd64,
        firmware: None,
    });
    (executor, job)
}

#[test]
fn a_virtual_machine_is_limited_and_never_shows_a_value_on_its_command_line() {
    let dir = TempDir::new("vm");
    let (executor, mut job) = vm(&dir);
    job.requirements.cpu_millis = 1500;
    job.requirements.memory_bytes = 1 << 30;
    job.requirements.disk_bytes = 3 << 30;
    job.requirements.network = NetworkAccess::None;
    let prepared = executor.prepare(&job).unwrap();
    let args = prepared.command.args.join(" ");
    for wanted in [
        "-name paapeos-12-2-5 ",
        "-no-reboot",
        "-accel kvm -accel tcg -cpu max -smp 2 -m 1024M ",
        "an,,image.qcow2,if=none,id=root,format=qcow2,snapshot=on ",
        "file=in.tar,if=none,id=in,format=raw,readonly=on ",
    ] {
        #[cfg(target_os = "macos")]
        let wanted = &wanted.replace("kvm", "hvf");
        assert!(args.contains(wanted), "{wanted} in {args}");
    }
    assert!(args.ends_with("-nic none"), "{args}");
    assert!(!args.contains("netdev"), "{args}");
    for hidden in ["hunter22", "TOKEN", "make"] {
        assert!(!args.contains(hidden), "{hidden} in {args}");
    }
    let env = &prepared.command.env;
    assert!(env.iter().all(|(name, _)| name != "TOKEN"));
    assert!(prepared.stop.is_none(), "one process to kill");

    let disks = vm_dir(&job.scratch);
    assert_eq!(
        disks,
        dir.0.join("12-2-5.vm"),
        "beside the scratch directory"
    );
    assert_eq!(prepared.command.cwd, std::path::absolute(&disks).unwrap());
    let size = |name: &str| std::fs::metadata(disks.join(name)).unwrap().len();
    assert_eq!(size("work.img"), 3 << 30);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = |path: &Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&disks), 0o700);
        assert_eq!(mode(&disks.join("seed.img")), 0o600);
    }

    job.requirements.network = NetworkAccess::Allowed;
    let prepared = executor.prepare(&job).unwrap();
    let args = prepared.command.args.join(" ");
    assert!(args.contains("-netdev user,id=net"), "{args}");

    let runner = executor.runner();
    assert_eq!(runner.kind, RunnerKind::VirtualMachine);
    assert_eq!(runner.enforces, Enforcement::all());
    job.requirements.disk_bytes = 1;
    std::fs::write(job.scratch.join("big"), vec![0u8; 17 << 20]).unwrap();
    let refused = executor.prepare(&job).unwrap_err();
    assert!(refused.reason.contains("disk"), "{}", refused.reason);
    job.image = None;
    assert!(executor.prepare(&job).is_err());
}

/// The guest finds what to do on a FAT volume with the label cloud-init
/// looks for, and the task's files in a tar archive.
#[test]
fn a_virtual_machine_is_told_what_to_run_on_its_seed_volume() {
    use std::io::Read as _;
    let dir = TempDir::new("vm-seed");
    let (executor, job) = vm(&dir);
    executor.prepare(&job).unwrap();
    let disks = vm_dir(&job.scratch);

    let seed = std::fs::File::options()
        .read(true)
        .write(true)
        .open(disks.join("seed.img"))
        .unwrap();
    let seed = fatfs::FileSystem::new(seed, fatfs::FsOptions::new()).unwrap();
    let label = seed.read_volume_label_from_root_dir_as_bytes().unwrap();
    assert_eq!(label.as_ref(), Some(b"CIDATA     "));
    let read = |name: &str| {
        let mut text = String::new();
        let mut file = seed.root_dir().open_file(name).unwrap();
        file.read_to_string(&mut text).unwrap();
        text
    };
    assert!(read("user-data").starts_with("#!/bin/sh\n"));
    assert!(read("meta-data").contains("instance-id: paapeos-12-2-5\n"));
    assert_eq!(read("keep"), "./out");
    let task = read("task.sh");
    for line in [
        "export TOKEN='hunter22-value'\n",
        "export MULTI='one\ntwo'\n",
        "export PAAPEOS_SCRATCH='/work'\n",
        "export PAAPEOS_TASK='12'\n",
    ] {
        assert!(task.contains(line), "{line} in {task}");
    }
    assert!(
        task.ends_with("\nexec '/bin/make' 'it'\\''s' '$HOME'\n"),
        "{task}"
    );

    let unpacked = dir.0.join("unpacked");
    let input = std::fs::File::open(disks.join("in.tar")).unwrap();
    tar::Archive::new(input).unpack(&unpacked).unwrap();
    assert_eq!(
        std::fs::read_to_string(unpacked.join("src/input")).unwrap(),
        "the input"
    );
}

/// What the guest left on the output disk, as its script writes it.
fn output(job: &Job, status: &str, files: &[(&str, tar::EntryType, &str)]) {
    use std::io::{Seek as _, Write as _};
    let mut archive = tar::Builder::new(Vec::new());
    for (name, kind, text) in files {
        let mut header = tar::Header::new_gnu();
        header.set_entry_type(*kind);
        header.set_mode(0o644);
        header.set_size(text.len() as u64);
        if *kind == tar::EntryType::Symlink {
            header.set_link_name("/etc/passwd").unwrap();
        }
        header.set_cksum();
        archive
            .append_data(&mut header, name, text.as_bytes())
            .unwrap();
    }
    let mut disk = std::fs::File::options()
        .write(true)
        .open(vm_dir(&job.scratch).join("out.img"))
        .unwrap();
    disk.write_all(format!("{status:<511}\n").as_bytes())
        .unwrap();
    disk.write_all(&archive.into_inner().unwrap()).unwrap();
    disk.rewind().unwrap();
}

#[test]
fn a_virtual_machine_ends_as_its_guest_says() {
    use tar::EntryType::{Regular, Symlink};
    let dir = TempDir::new("vm-end");
    let (executor, job) = vm(&dir);
    let clean = || Ended::Exited {
        success: true,
        code: Some(0),
        signal: None,
    };
    let finish = |ended: Ended| {
        let prepared = executor.prepare(&job).unwrap();
        (prepared, ended)
    };
    let log = log(1 << 20, &["hunter22-value"]);

    // The task's own code, not the emulator's.
    let (prepared, ended) = finish(clean());
    output(&job, "paapeos ended 3 kept", &[]);
    assert_eq!(
        executor.finish(&job, &prepared, ended, &log),
        Ended::Exited {
            success: false,
            code: Some(3),
            signal: None
        }
    );

    // The machine stopped, or never began: said, with its console.
    for status in ["", "paapeos started"] {
        let (prepared, ended) = finish(clean());
        output(&job, status, &[]);
        let console = prepared.console.as_ref().unwrap();
        console.add(&[b'.'; 5000]);
        console.add(b"Kernel panic hunter22-value");
        let ended = executor.finish(&job, &prepared, ended, &log);
        assert!(matches!(ended, Ended::Broken(_)), "{ended:?}");
        let said: String = log
            .lock()
            .unwrap()
            .take()
            .iter()
            .map(|p| p.text.as_str())
            .collect();
        assert!(said.contains("Kernel panic"), "{said}");
        assert!(!said.contains("hunter22-value"));
        *log.lock().unwrap() = LogBuffer::new(vec!["hunter22-value".into()], 1 << 20);
    }

    let (prepared, _) = finish(clean());
    let failed = Ended::Exited {
        success: false,
        code: Some(1),
        signal: None,
    };
    let ended = executor.finish(&job, &prepared, failed, &log);
    assert!(
        matches!(&ended, Ended::Broken(why) if why.contains("code 1")),
        "{ended:?}"
    );

    // Files it could not keep are not a success.
    let (prepared, ended) = finish(clean());
    output(&job, "paapeos ended 0 lost", &[]);
    let ended = executor.finish(&job, &prepared, ended, &log);
    assert!(
        matches!(&ended, Ended::Broken(why) if why.contains("out is no longer a directory")),
        "{ended:?}"
    );

    // A stop stays what it was.
    let (prepared, _) = finish(clean());
    assert_eq!(
        executor.finish(&job, &prepared, Ended::Stopped(Stop::Cancel), &log),
        Ended::Stopped(Stop::Cancel)
    );

    // Kept files come back as files, links do not, and nothing leaves the
    // scratch directory.
    let (prepared, ended) = finish(clean());
    output(
        &job,
        "paapeos ended 0 kept",
        &[
            ("./out/result", Regular, "done"),
            ("./out/link", Symlink, ""),
        ],
    );
    let ended = executor.finish(&job, &prepared, ended, &log);
    assert!(matches!(ended, Ended::Exited { success: true, .. }));
    let kept = crate::artifacts::collect(&job.scratch, "out").unwrap();
    assert_eq!(kept.len(), 1, "{kept:?}");
    assert_eq!(kept[0].0, "result");
    assert_eq!(std::fs::read_to_string(&kept[0].1).unwrap(), "done");
    assert!(!job.scratch.join("out/link").exists());
}

#[test]
fn executors_are_found_by_runner() {
    let executors = Executors::new(vec![
        Arc::new(ProcessExecutor::default()),
        Arc::new(ProcessExecutor::default()),
        Arc::new(engine(EngineKind::Docker)),
    ]);
    assert_eq!(executors.runners().len(), 2);
    assert!(executors.get(RunnerKind::Container).is_some());
    assert!(executors.get(RunnerKind::Cluster).is_none());
}

#[cfg(unix)]
mod unix {
    use super::*;

    fn shell(scratch: &Path, script: &str) -> Prepared {
        let mut spec = ProcessSpec::new("sh");
        spec.args = vec!["-c".into(), script.into()];
        spec.env = vec![EnvVar::sensitive("SECRET_VALUE", "hunter22-value")];
        ProcessExecutor::default()
            .prepare(&job(scratch, TaskSpec::Process(spec)))
            .unwrap()
    }

    /// Whether `pid` is gone (or a zombie nobody reaped yet).
    fn gone(pid: u32) -> bool {
        !tree::alive(pid)
    }

    async fn eventually_gone(pid: u32) -> bool {
        for _ in 0..50 {
            if gone(pid) {
                return true;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        false
    }

    #[tokio::test]
    async fn a_short_process_runs_and_its_output_is_kept() {
        let dir = TempDir::new("short");
        let prepared = shell(
            &dir.0,
            "echo hello; echo \"token=$SECRET_VALUE\"; echo oops >&2; \
             test -z \"$CARGO_MANIFEST_DIR\" || echo leaked; exit 3",
        );
        let log = log(1 << 20, &["hunter22-value"]);
        let (_tx, rx) = control();
        let mut started = None;
        let ended = supervise(
            &prepared,
            rx,
            log.clone(),
            Duration::from_secs(30),
            Duration::from_secs(1),
            |pid| started = pid,
        )
        .await;
        assert_eq!(
            ended,
            Ended::Exited {
                success: false,
                code: Some(3),
                signal: None
            }
        );
        assert!(started.is_some());
        let (out, err) = drain(&log);
        assert_eq!(out, "hello\ntoken=[redacted]\n");
        assert_eq!(err, "oops\n");
    }

    #[tokio::test]
    async fn a_process_that_runs_too_long_is_killed_with_its_children() {
        let dir = TempDir::new("timeout");
        let prepared = shell(&dir.0, "sleep 60 & echo $! > child; wait");
        let log = log(1 << 20, &[]);
        let (_tx, rx) = control();
        let begun = Instant::now();
        let ended = supervise(
            &prepared,
            rx,
            log,
            Duration::from_secs(1),
            Duration::from_secs(1),
            |_| {},
        )
        .await;
        assert_eq!(ended, Ended::TimedOut(Duration::from_secs(1)));
        assert!(begun.elapsed() < Duration::from_secs(10));
        let child: u32 = std::fs::read_to_string(dir.0.join("child"))
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        assert!(
            eventually_gone(child).await,
            "the background child survived"
        );
    }

    #[tokio::test]
    async fn a_cancelled_process_gets_its_grace_period_then_is_killed() {
        let dir = TempDir::new("cancel");
        // Ignores the polite request: must be killed after the grace period.
        let prepared = shell(
            &dir.0,
            "trap '' TERM; sleep 60 & echo $! > child; echo started; wait",
        );
        let log = log(1 << 20, &[]);
        let (tx, rx) = control();
        let task = tokio::spawn(async move {
            supervise(
                &prepared,
                rx,
                log.clone(),
                Duration::from_secs(60),
                Duration::from_millis(500),
                |_| {},
            )
            .await
        });
        let marker = dir.0.join("child");
        for _ in 0..50 {
            if std::fs::read_to_string(&marker).is_ok_and(|text| text.ends_with('\n')) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        tx.send_modify(|control| control.stop = Some(Stop::Cancel));
        let ended = tokio::time::timeout(Duration::from_secs(15), task)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(ended, Ended::Stopped(Stop::Cancel));
        let child: u32 = std::fs::read_to_string(marker)
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        assert!(eventually_gone(child).await);
    }

    #[tokio::test]
    async fn a_process_whose_lease_runs_out_is_fenced_unless_renewed() {
        let dir = TempDir::new("lease");
        let prepared = shell(&dir.0, "sleep 60");
        let (tx, rx) = control();
        tx.send_modify(|control| {
            control.lease = Some(Lease::after(Instant::now(), Duration::from_millis(600)));
        });
        let renew = tx.clone();
        tokio::spawn(async move {
            // One renewal, then silence: the lease runs out.
            tokio::time::sleep(Duration::from_millis(300)).await;
            renew.send_modify(|control| {
                control.lease = Some(Lease::after(Instant::now(), Duration::from_millis(900)));
            });
        });
        let begun = Instant::now();
        let ended = supervise(
            &prepared,
            rx,
            log(1 << 20, &[]),
            Duration::from_secs(60),
            Duration::from_secs(5),
            |_| {},
        )
        .await;
        assert_eq!(ended, Ended::Stopped(Stop::Fence));
        let took = begun.elapsed();
        assert!(
            took >= Duration::from_millis(1100),
            "renewal ignored: {took:?}"
        );
        assert!(
            took < Duration::from_secs(5),
            "fencing waited for grace: {took:?}"
        );
        drop(tx);
    }

    /// After a sleep the monotonic clock is behind: the lease is far off on
    /// it, but ran out on the wall clock. The attempt is fenced within a
    /// second, not when the monotonic clock catches up.
    #[tokio::test]
    async fn a_lease_that_ran_out_while_the_machine_slept_fences_the_process() {
        let dir = TempDir::new("slept");
        let prepared = shell(&dir.0, "sleep 60");
        let (tx, rx) = control();
        tx.send_modify(|control| {
            control.lease = Some(Lease::on_clocks(
                Instant::now() + Duration::from_secs(60),
                std::time::SystemTime::now() + Duration::from_millis(300),
            ));
        });
        let begun = Instant::now();
        let ended = tokio::time::timeout(
            Duration::from_secs(10),
            supervise(
                &prepared,
                rx,
                log(1 << 20, &[]),
                Duration::from_secs(60),
                Duration::from_secs(5),
                |_| {},
            ),
        )
        .await
        .expect("the lease that ran out on the wall clock was not seen");
        assert_eq!(ended, Ended::Stopped(Stop::Fence));
        assert!(
            begun.elapsed() < Duration::from_secs(3),
            "{:?}",
            begun.elapsed()
        );
        drop(tx);
    }

    #[tokio::test]
    async fn large_output_is_truncated_not_hoarded() {
        let dir = TempDir::new("large");
        let prepared = shell(&dir.0, "yes 0123456789abcdef | head -c 8000000");
        let cap = 256 * 1024;
        let log = log(cap, &[]);
        let (_tx, rx) = control();
        let ended = supervise(
            &prepared,
            rx,
            log.clone(),
            Duration::from_secs(60),
            Duration::from_secs(1),
            |_| {},
        )
        .await;
        assert!(matches!(ended, Ended::Exited { success: true, .. }));
        let mut buffer = log.lock().unwrap();
        assert!(
            buffer.pending_bytes() <= cap + 2 * paapeos_core::pool::limits::LOG_CHUNK_MAX_BYTES
        );
        assert!(buffer.dropped_bytes() > 7_000_000);
        let pieces = buffer.take();
        assert!(pieces
            .iter()
            .all(|p| p.text.len() <= paapeos_core::pool::limits::LOG_CHUNK_MAX_BYTES));
    }

    #[tokio::test]
    async fn a_missing_program_never_starts() {
        let dir = TempDir::new("missing");
        let prepared = ProcessExecutor::default()
            .prepare(&job(
                &dir.0,
                TaskSpec::Process(ProcessSpec::new("./no-such-program")),
            ))
            .unwrap();
        let (_tx, rx) = control();
        let ended = supervise(
            &prepared,
            rx,
            log(1 << 20, &[]),
            Duration::from_secs(5),
            Duration::from_secs(1),
            |_| panic!("it did not start"),
        )
        .await;
        assert!(matches!(ended, Ended::NotStarted(_)), "{ended:?}");
    }

    #[tokio::test]
    async fn an_attempt_stopped_before_it_starts_never_runs() {
        let dir = TempDir::new("before");
        let prepared = shell(&dir.0, "touch ran");
        let (tx, rx) = control();
        tx.send_modify(|control| control.stop = Some(Stop::Forget));
        let ended = supervise(
            &prepared,
            rx,
            log(1 << 20, &[]),
            Duration::from_secs(5),
            Duration::from_secs(1),
            |_| {},
        )
        .await;
        assert_eq!(ended, Ended::StoppedBeforeStart(Stop::Forget));
        assert!(!dir.0.join("ran").exists());
    }
}

#[cfg(windows)]
#[tokio::test]
async fn a_short_process_runs_on_windows() {
    let dir = TempDir::new("windows");
    let mut spec = ProcessSpec::new("cmd");
    spec.args = vec!["/C".into(), "echo hello".into()];
    let prepared = ProcessExecutor::default()
        .prepare(&job(&dir.0, TaskSpec::Process(spec)))
        .unwrap();
    let log = log(1 << 20, &[]);
    let (_tx, rx) = control();
    let ended = supervise(
        &prepared,
        rx,
        log.clone(),
        Duration::from_secs(30),
        Duration::from_secs(1),
        |_| {},
    )
    .await;
    assert!(matches!(ended, Ended::Exited { success: true, .. }));
    assert!(drain(&log).0.contains("hello"));
}

/// What the job object of a task holds, tried with PowerShell, which can
/// say the id of what it starts.
#[cfg(windows)]
mod windows_tree {
    use super::*;

    const POWERSHELL: [&str; 4] = ["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"];

    /// Starts a process that would outlive the test, its id written to `file`.
    fn linger(file: &str) -> String {
        format!(
            "$p = Start-Process -PassThru -NoNewWindow ping.exe \
             -ArgumentList '-n','120','127.0.0.1'\n\
             Set-Content {file} $p.Id\n"
        )
    }

    async fn run(scratch: &Path, script: &str, timeout: Duration) -> Ended {
        std::fs::write(scratch.join("leader.ps1"), script).unwrap();
        let mut spec = ProcessSpec::new("powershell");
        spec.args = POWERSHELL
            .iter()
            .chain(&["leader.ps1"])
            .map(|arg| (*arg).to_string())
            .collect();
        let prepared = ProcessExecutor::default()
            .prepare(&job(scratch, TaskSpec::Process(spec)))
            .unwrap();
        let (_tx, rx) = control();
        supervise(
            &prepared,
            rx,
            log(1 << 20, &[]),
            timeout,
            Duration::from_secs(1),
            |_| {},
        )
        .await
    }

    /// The process whose id `file` holds, once it was written whole.
    fn pid(scratch: &Path, file: &str) -> Option<u32> {
        let written = std::fs::read_to_string(scratch.join(file)).ok()?;
        written.trim().parse().ok()
    }

    #[tokio::test]
    async fn a_leader_that_exits_ends_the_attempt_and_takes_its_orphan() {
        let dir = TempDir::new("orphan");
        let ended = run(&dir.0, &linger("child"), Duration::from_secs(240)).await;
        assert!(
            matches!(ended, Ended::Exited { success: true, .. }),
            "{ended:?}"
        );
        // The orphan stays two minutes. From when it was there, not from the
        // start: a busy computer may need a minute to begin a PowerShell.
        let written = std::fs::metadata(dir.0.join("child")).and_then(|file| file.modified());
        let since = written.unwrap().elapsed().unwrap_or_default();
        assert!(since < Duration::from_secs(100), "{since:?}");
        assert!(!tree::alive(pid(&dir.0, "child").expect("the child's id")));
    }

    #[tokio::test]
    async fn a_timeout_kills_the_tree_also_below_a_parent_that_exited() {
        let dir = TempDir::new("job-timeout");
        std::fs::write(dir.0.join("middle.ps1"), linger("orphan")).unwrap();
        let args = POWERSHELL.map(|arg| format!("'{arg}'")).join(",");
        let script = format!(
            "{}$m = Start-Process -PassThru -NoNewWindow powershell.exe \
             -ArgumentList {args},'middle.ps1'\n\
             $m.WaitForExit()\n\
             Start-Sleep 120\n",
            linger("child")
        );
        // Two PowerShells start before the tree is whole. A busy computer may
        // need longer for that than the time limit: then it gets more.
        for timeout in [30, 90, 240].map(Duration::from_secs) {
            let ended = run(&dir.0, &script, timeout).await;
            assert_eq!(ended, Ended::TimedOut(timeout));
            if let (Some(child), Some(orphan)) = (pid(&dir.0, "child"), pid(&dir.0, "orphan")) {
                assert!(!tree::alive(child));
                assert!(!tree::alive(orphan));
                return;
            }
        }
        panic!("the processes under the leader never started");
    }

    /// Where [`agent_that_crashes`] runs its task.
    const CRASH_SCRATCH: &str = "PAAPEOS_CRASH_SCRATCH";

    /// The agent of the test below: it runs a task that stays, until it is
    /// ended. Run by anything else, it does nothing.
    #[tokio::test]
    #[ignore = "the agent a test starts and ends"]
    async fn agent_that_crashes() {
        let Some(scratch) = std::env::var_os(CRASH_SCRATCH) else {
            return;
        };
        let script = format!("{}Start-Sleep 120\n", linger("child"));
        run(Path::new(&scratch), &script, Duration::from_secs(150)).await;
    }

    #[tokio::test]
    async fn a_task_ends_when_the_agent_crashes() {
        let dir = TempDir::new("agent-crash");
        let mut agent = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "exec::tests::windows_tree::agent_that_crashes",
                "--exact",
                "--ignored",
                "--nocapture",
            ])
            .env(CRASH_SCRATCH, &dir.0)
            .stdin(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let begun = Instant::now();
        let child = loop {
            if let Some(child) = pid(&dir.0, "child") {
                break Some(child);
            }
            if begun.elapsed() > Duration::from_secs(120) {
                break None;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        };
        let ran = child.is_some_and(tree::alive);
        // As a crash ends it: nothing of the agent runs any more.
        agent.kill().unwrap();
        agent.wait().unwrap();
        let child = child.expect("the task never started");
        assert!(ran, "the task was not running");
        let ended = Instant::now();
        while tree::alive(child) {
            assert!(
                ended.elapsed() < Duration::from_secs(20),
                "the task outlived its agent"
            );
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }
}
