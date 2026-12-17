//! The system's store of trusted authorities, on Linux, macOS and Windows
//! (ADR 33). Each system gives a [`Plan`]: the exact steps, shown first
//! with `--dry-run`, then carried out by [`execute`], which undoes the
//! steps already taken when one fails.
//!
//! What differs between systems is here, and a system without a store
//! paapeOS knows says so instead of failing halfway.

use std::path::{Path, PathBuf};

/// One step of a plan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    /// Write `contents` to `path`.
    Write {
        /// The file.
        path: PathBuf,
        /// What goes in it.
        contents: String,
    },
    /// Remove `path`.
    Remove {
        /// The file.
        path: PathBuf,
    },
    /// Run a program of the system.
    Run {
        /// The program.
        program: String,
        /// Its arguments.
        args: Vec<String>,
    },
}

impl std::fmt::Display for Step {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Step::Write { path, .. } => write!(f, "write {}", path.display()),
            Step::Remove { path } => write!(f, "remove {}", path.display()),
            Step::Run { program, args } => write!(f, "run {program} {}", args.join(" ")),
        }
    }
}

/// The steps that install or remove the authority, in order.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Plan {
    /// The steps.
    pub steps: Vec<Step>,
}

/// Runs a program; a fake in the tests.
pub trait Runner {
    /// Runs `program` with `args`, and answers its standard output, or why
    /// it failed.
    ///
    /// # Errors
    ///
    /// A message when it cannot be started or exits with a failure.
    fn run(&self, program: &str, args: &[String]) -> Result<String, String>;
}

/// Runs programs of the system.
pub struct System;

impl Runner for System {
    fn run(&self, program: &str, args: &[String]) -> Result<String, String> {
        let output = std::process::Command::new(program)
            .args(args)
            .output()
            .map_err(|e| format!("{program}: {e}"))?;
        if output.status.success() {
            Ok(String::from_utf8_lossy(&output.stdout).into_owned())
        } else {
            Err(format!(
                "{program}: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            ))
        }
    }
}

/// The authority as the store is given it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Authority {
    /// Its PEM.
    pub pem: String,
    /// The uppercase hex SHA-1 of its DER: how macOS and Windows name it.
    pub thumbprint: String,
    /// The SHA-256 fingerprint, `AB:CD:...`.
    pub fingerprint: String,
}

impl Authority {
    /// The authority of `pem`, when it holds a certificate.
    #[must_use]
    pub fn of(pem: &str) -> Option<Authority> {
        use sha1::{Digest, Sha1};
        let der = paapeos_core::exposure::certs::der_of(pem)?;
        let thumbprint: String = Sha1::digest(&der)
            .iter()
            .map(|b| format!("{b:02X}"))
            .collect();
        Some(Authority {
            pem: paapeos_core::exposure::certs::pem(&der),
            thumbprint,
            fingerprint: paapeos_core::exposure::certs::fingerprint(&der),
        })
    }

    /// The file name it is installed under: the same for the same
    /// authority, so installing twice replaces, and removing finds it.
    #[must_use]
    pub fn file_name(&self) -> String {
        format!(
            "paapeos-house-{}.crt",
            self.fingerprint.replace(':', "")[..16].to_ascii_lowercase()
        )
    }
}

/// A store of trusted authorities.
pub trait Store {
    /// Its name, as the person reads it.
    fn name(&self) -> String;
    /// The steps that install `authority`.
    fn install(&self, authority: &Authority) -> Plan;
    /// The steps that remove `authority`.
    fn remove(&self, authority: &Authority) -> Plan;
    /// Whether `authority` is installed.
    ///
    /// # Errors
    ///
    /// A message when the store cannot be read.
    fn holds(&self, authority: &Authority, runner: &dyn Runner) -> Result<bool, String>;
}

/// One kind of Linux anchors directory, with the command that rebuilds the
/// system bundle from it.
struct Anchors {
    dir: &'static str,
    refresh: &'static [&'static str],
    family: &'static str,
}

/// The anchors directories of the Linux families paapeOS knows, in the
/// order they are looked for.
const LINUX: [Anchors; 4] = [
    Anchors {
        dir: "usr/local/share/ca-certificates",
        refresh: &["update-ca-certificates"],
        family: "Debian, Ubuntu, Alpine",
    },
    Anchors {
        dir: "etc/pki/ca-trust/source/anchors",
        refresh: &["update-ca-trust", "extract"],
        family: "Fedora, RHEL",
    },
    Anchors {
        dir: "etc/ca-certificates/trust-source/anchors",
        refresh: &["update-ca-trust", "extract"],
        family: "Arch",
    },
    Anchors {
        dir: "usr/share/pki/trust/anchors",
        refresh: &["update-ca-certificates"],
        family: "openSUSE",
    },
];

/// A Linux system's anchors, under `root` (`/`, or a directory in tests).
pub struct Linux {
    root: PathBuf,
    anchors: &'static Anchors,
}

impl Linux {
    /// The store of the system under `root`, or `None` when it has none of
    /// the anchors directories paapeOS knows.
    #[must_use]
    pub fn find(root: &Path) -> Option<Linux> {
        LINUX
            .iter()
            .find(|anchors| root.join(anchors.dir).is_dir())
            .map(|anchors| Linux {
                root: root.to_path_buf(),
                anchors,
            })
    }

    fn path(&self, authority: &Authority) -> PathBuf {
        self.root.join(self.anchors.dir).join(authority.file_name())
    }

    fn refresh(&self) -> Step {
        Step::Run {
            program: self.anchors.refresh[0].to_string(),
            args: self.anchors.refresh[1..]
                .iter()
                .map(|a| (*a).to_string())
                .collect(),
        }
    }
}

impl Store for Linux {
    fn name(&self) -> String {
        format!(
            "{} ({})",
            self.root.join(self.anchors.dir).display(),
            self.anchors.family
        )
    }

    fn install(&self, authority: &Authority) -> Plan {
        Plan {
            steps: vec![
                Step::Write {
                    path: self.path(authority),
                    contents: authority.pem.clone(),
                },
                self.refresh(),
            ],
        }
    }

    fn remove(&self, authority: &Authority) -> Plan {
        Plan {
            steps: vec![
                Step::Remove {
                    path: self.path(authority),
                },
                self.refresh(),
            ],
        }
    }

    fn holds(&self, authority: &Authority, _: &dyn Runner) -> Result<bool, String> {
        match std::fs::read_to_string(self.path(authority)) {
            Ok(text) => {
                Ok(Authority::of(&text).is_some_and(|a| a.fingerprint == authority.fingerprint))
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
            Err(error) => Err(error.to_string()),
        }
    }
}

/// The macOS System keychain.
pub struct Mac {
    /// Where the certificate is written before `security` reads it.
    pub scratch: PathBuf,
}

const KEYCHAIN: &str = "/Library/Keychains/System.keychain";

impl Store for Mac {
    fn name(&self) -> String {
        KEYCHAIN.to_string()
    }

    fn install(&self, authority: &Authority) -> Plan {
        let file = self.scratch.join(authority.file_name());
        Plan {
            steps: vec![
                Step::Write {
                    path: file.clone(),
                    contents: authority.pem.clone(),
                },
                Step::Run {
                    program: "security".into(),
                    args: vec![
                        "add-trusted-cert".into(),
                        "-d".into(),
                        "-r".into(),
                        "trustRoot".into(),
                        "-k".into(),
                        KEYCHAIN.into(),
                        file.display().to_string(),
                    ],
                },
                Step::Remove { path: file },
            ],
        }
    }

    fn remove(&self, authority: &Authority) -> Plan {
        Plan {
            steps: vec![Step::Run {
                program: "security".into(),
                args: vec![
                    "delete-certificate".into(),
                    "-Z".into(),
                    authority.thumbprint.clone(),
                    KEYCHAIN.into(),
                ],
            }],
        }
    }

    fn holds(&self, authority: &Authority, runner: &dyn Runner) -> Result<bool, String> {
        let listed = runner.run(
            "security",
            &[
                "find-certificate".into(),
                "-a".into(),
                "-Z".into(),
                KEYCHAIN.into(),
            ],
        )?;
        Ok(listed.to_ascii_uppercase().contains(&authority.thumbprint))
    }
}

/// The Windows store of trusted root authorities of the machine.
pub struct Windows {
    /// Where the certificate is written before `certutil` reads it.
    pub scratch: PathBuf,
}

impl Store for Windows {
    fn name(&self) -> String {
        "Root (Local Machine)".to_string()
    }

    fn install(&self, authority: &Authority) -> Plan {
        let file = self.scratch.join(authority.file_name());
        Plan {
            steps: vec![
                Step::Write {
                    path: file.clone(),
                    contents: authority.pem.clone(),
                },
                Step::Run {
                    program: "certutil".into(),
                    args: vec![
                        "-addstore".into(),
                        "-f".into(),
                        "Root".into(),
                        file.display().to_string(),
                    ],
                },
                Step::Remove { path: file },
            ],
        }
    }

    fn remove(&self, authority: &Authority) -> Plan {
        Plan {
            steps: vec![Step::Run {
                program: "certutil".into(),
                args: vec![
                    "-delstore".into(),
                    "Root".into(),
                    authority.thumbprint.clone(),
                ],
            }],
        }
    }

    fn holds(&self, authority: &Authority, runner: &dyn Runner) -> Result<bool, String> {
        Ok(runner
            .run(
                "certutil",
                &["-store".into(), "Root".into(), authority.thumbprint.clone()],
            )
            .is_ok())
    }
}

/// The store of the system this runs on, or `None` with why.
///
/// # Errors
///
/// A message when the system has no store paapeOS knows.
pub fn this_system() -> Result<Box<dyn Store>, String> {
    let scratch = std::env::temp_dir();
    if cfg!(target_os = "macos") {
        Ok(Box::new(Mac { scratch }))
    } else if cfg!(windows) {
        Ok(Box::new(Windows { scratch }))
    } else {
        Linux::find(Path::new("/"))
            .map(|store| Box::new(store) as Box<dyn Store>)
            .ok_or_else(|| {
                "this system has none of the certificate stores paapeOS knows (Debian, Fedora, Arch, openSUSE, Alpine anchors): install the certificate by hand".to_string()
            })
    }
}

/// What [`execute`] did to undo a step.
enum Undo {
    Delete(PathBuf),
    Restore(PathBuf, Vec<u8>),
}

/// Carries out `plan` with `runner`. When a step fails, the files written
/// or removed so far are put back as they were, and the error says which
/// step failed. A command already run is not undone: the plans put the
/// command last, or follow it only with removing a scratch file.
///
/// # Errors
///
/// The failed step and its error.
pub fn execute(plan: &Plan, runner: &dyn Runner) -> Result<(), String> {
    let mut undo: Vec<Undo> = Vec::new();
    for step in &plan.steps {
        let done = match step {
            Step::Write { path, contents } => {
                let before = std::fs::read(path).ok();
                std::fs::write(path, contents)
                    .map(|()| {
                        undo.push(match before {
                            Some(bytes) => Undo::Restore(path.clone(), bytes),
                            None => Undo::Delete(path.clone()),
                        });
                    })
                    .map_err(|e| e.to_string())
            }
            Step::Remove { path } => match std::fs::read(path) {
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
                Err(error) => Err(error.to_string()),
                Ok(bytes) => std::fs::remove_file(path)
                    .map(|()| undo.push(Undo::Restore(path.clone(), bytes)))
                    .map_err(|e| e.to_string()),
            },
            Step::Run { program, args } => runner.run(program, args).map(|_| ()),
        };
        if let Err(error) = done {
            for each in undo.into_iter().rev() {
                let _ = match each {
                    Undo::Delete(path) => std::fs::remove_file(path),
                    Undo::Restore(path, bytes) => std::fs::write(path, bytes),
                };
            }
            return Err(format!("{step}: {error}"));
        }
    }
    Ok(())
}
