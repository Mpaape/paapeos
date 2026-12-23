//! The project's update index, `index.json` ([ADR 59]): one entry per program
//! and per app of the project, each with its own version.
//!
//! Everything here is pure: the caller reads the release's files, the app
//! manifests and the previous index, and writes what [`write()`] gives back.
//! The format and its rules are those of [`paapeos_core::updates::index`].
//!
//! [ADR 59]: https://github.com/Mpaape/paapeos/blob/main/docs/adr/0059-updates-of-apps-and-programs.md

use crate::Generated;
use paapeos_core::apps::{Manifest, Translations, Version};
use paapeos_core::updates::index::{Entry, EntryKind, Index, IndexFile, ServerRange};
use paapeos_core::updates::index::{FORMAT, PROJECT};
use paapeos_provenance::Tag;
use sha2::{Digest, Sha256};

/// What an index is written from.
#[derive(Debug, Clone, Copy)]
pub struct Inputs<'a> {
    /// The release's version, such as `0.14.0`.
    pub version: &'a str,
    /// The release's tag: `v0.14.0`, or `android-v0.14.1` for a release of
    /// that program alone.
    pub tag: &'a str,
    /// The repository, `owner/name`, whose releases hold the files.
    pub repository: &'a str,
    /// The files of the release.
    pub files: &'a [ReleaseFile],
    /// The manifests of the project's apps.
    pub apps: &'a [AppManifest],
    /// The index of the release before; `None` for the first one, which is
    /// never of one program alone.
    pub previous: Option<&'a Index>,
}

/// One file of a release.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReleaseFile {
    /// Its name.
    pub name: String,
    /// Its size in bytes.
    pub size: u64,
    /// Its SHA-256, 64 lower-case hexadecimal digits.
    pub sha256: String,
}

impl ReleaseFile {
    /// The file `name` holding `bytes`.
    #[must_use]
    pub fn new(name: impl Into<String>, bytes: &[u8]) -> ReleaseFile {
        ReleaseFile {
            name: name.into(),
            size: bytes.len() as u64,
            sha256: Sha256::digest(bytes)
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect(),
        }
    }
}

/// One app manifest, as it is in the repository.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppManifest {
    /// Where it was read, to name it in a refusal.
    pub path: String,
    /// What it holds.
    pub text: String,
}

/// What a release publishes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Written {
    /// The index.
    pub index: Index,
    /// The index as `index.json` holds it.
    pub json: String,
    /// The manifests to publish beside it: those of the apps whose version
    /// is new. The others stay where an earlier release put them.
    pub files: Vec<Generated>,
}

/// How the name of a file says what it runs on.
enum Naming {
    /// `paaped-<arch>`.
    Server,
    /// `<stem>-<version>-<target>.tar.gz` or `.zip`.
    Archive(&'static str),
    /// `<stem>-<version>-<abi>.apk`.
    Package(&'static str),
    /// `<stem>-<version><ending>`: one file, for one platform.
    One(&'static str, &'static str, &'static str),
}

impl Naming {
    /// The platform of the file `name` of release `version`, when it is one
    /// of this program's. A system's package (`.deb`, `.rpm`, `.msi`, an
    /// image archive) wraps a program that is already listed.
    fn platform(&self, version: &str, name: &str) -> Option<&'static str> {
        let after = |stem: &str| name.strip_prefix(&format!("{stem}-{version}-"));
        let target = match self {
            Naming::Server => name.strip_prefix("paaped-")?,
            Naming::Archive(stem) => {
                let rest = after(stem)?;
                rest.strip_suffix(".tar.gz")
                    .or_else(|| rest.strip_suffix(".zip"))?
            }
            Naming::Package(stem) => after(stem)?.strip_suffix(".apk")?,
            Naming::One(stem, ending, platform) => {
                return (name == format!("{stem}-{version}{ending}")).then_some(platform);
            }
        };
        Some(match target {
            "amd64" | "x86_64-unknown-linux-musl" | "x86_64-unknown-linux-gnu" => "linux-x86_64",
            "arm64" | "aarch64-unknown-linux-musl" => "linux-aarch64",
            "x86_64-apple-darwin" => "macos-x86_64",
            "aarch64-apple-darwin" => "macos-aarch64",
            "x86_64-pc-windows-msvc" => "windows-x86_64",
            "aarch64-linux-android" | "arm64-v8a" => "android-arm64",
            "x86_64" => "android-x86_64",
            _ => return None,
        })
    }
}

/// One program of the project. Its names and descriptions are in English,
/// Spanish and Portuguese.
struct Program {
    key: &'static str,
    name: [&'static str; 3],
    description: [&'static str; 3],
    naming: Naming,
}

/// The programs of the project, in the order the index lists them.
const PROGRAMS: [Program; 7] = [
    Program {
        key: "server",
        name: ["Server", "Servidor", "Servidor"],
        description: [
            "The paapeOS server, one static program for Linux.",
            "El servidor de paapeOS, un solo programa estático para Linux.",
            "O servidor do paapeOS, um único programa estático para Linux.",
        ],
        naming: Naming::Server,
    },
    Program {
        key: "command",
        name: ["Command line", "Línea de comandos", "Linha de comando"],
        description: [
            "The paapeos command: the server from a terminal.",
            "La orden paapeos: el servidor desde una terminal.",
            "O comando paapeos: o servidor em um terminal.",
        ],
        naming: Naming::Archive("paapeos"),
    },
    Program {
        key: "agent",
        name: ["Machine agent", "Agente de máquina", "Agente de máquina"],
        description: [
            "Joins a computer or a phone to the pool of machines.",
            "Une un ordenador o un teléfono al grupo de máquinas.",
            "Junta um computador ou um celular ao grupo de máquinas.",
        ],
        naming: Naming::Archive("paapeos-agent"),
    },
    Program {
        key: "desktop",
        name: [
            "Desktop client",
            "Cliente de escritorio",
            "Cliente para computador",
        ],
        description: [
            "paapeOS in a window of its own on a computer.",
            "paapeOS en una ventana propia en un ordenador.",
            "O paapeOS em uma janela própria no computador.",
        ],
        naming: Naming::Archive("paapeos-desktop"),
    },
    Program {
        key: "android",
        name: ["Android client", "Cliente Android", "Cliente Android"],
        description: [
            "paapeOS on an Android phone.",
            "paapeOS en un teléfono Android.",
            "O paapeOS em um celular Android.",
        ],
        naming: Naming::Package("paapeos-android"),
    },
    Program {
        key: "android-tv",
        name: ["Android TV", "Android TV", "Android TV"],
        description: [
            "paapeOS on a television with Android TV.",
            "paapeOS en un televisor con Android TV.",
            "O paapeOS em uma TV com Android TV.",
        ],
        naming: Naming::One("paapeos-android-tv", ".apk", "android-tv"),
    },
    Program {
        key: "tv-module",
        name: ["Television module", "Módulo de televisión", "Módulo de TV"],
        description: [
            "What the paapeos command makes a television's application from, a Samsung one's too.",
            "Con lo que la orden paapeos hace la aplicación de un televisor, también de uno Samsung.",
            "Com o que o comando paapeos faz o aplicativo de uma TV, também de uma Samsung.",
        ],
        naming: Naming::One("paapeos-tv-module", ".zip", "television"),
    },
];

/// The index of a release, from its files and the project's manifests.
///
/// A program with files in this release gets the release's version and
/// works with servers from `<major>.<minor>.0` (from the release itself
/// when that is a pre-release before it). A program with none keeps the
/// entry of the previous index. An app whose version did not change keeps
/// its entry too, and with it the file an earlier release published.
///
/// A release of one program alone changes that program's entry and keeps
/// every other one of the previous index, the apps included.
///
/// # Errors
///
/// A sentence when the tag is not one of `version`, a release of one program
/// has no previous index, no file of that program, or something of another
/// program or app, a manifest is not valid, its `app.paapeos` is not `>=a`
/// or `>=a, <b`, a manifest changed under a version already published, a
/// version is lower than the previous one, other files would be published
/// under the same version, or the result is not an index a server reads.
pub fn write(inputs: &Inputs<'_>) -> Result<Written, String> {
    let version: Version = inputs
        .version
        .parse()
        .map_err(|error| format!("{:?}: {error}", inputs.version))?;
    let releases = format!("https://github.com/{}/releases", inputs.repository);
    let download = |name: &str| format!("{releases}/download/{}/{name}", inputs.tag);
    let previous = |key: &str| inputs.previous.and_then(|index| index.entry(key));
    let tag = Tag::parse(inputs.tag)
        .filter(|tag| tag.version() == inputs.version)
        .ok_or_else(|| {
            format!(
                "the tag {:?} is not one of the version {}",
                inputs.tag, inputs.version
            )
        })?;
    // The one program released, and the index it goes into.
    let alone = match &tag {
        Tag::Release(_) => None,
        Tag::Program { program, .. } => {
            let index = inputs.previous.ok_or_else(|| {
                format!("{tag} releases {program} alone and there is no index of a release before: make a full release first")
            })?;
            Some((*program, index))
        }
    };

    let mut entries = Vec::new();
    for program in &PROGRAMS {
        let mut files: Vec<IndexFile> = inputs
            .files
            .iter()
            .filter_map(|file| {
                Some(IndexFile {
                    platform: program
                        .naming
                        .platform(inputs.version, &file.name)?
                        .to_string(),
                    url: download(&file.name),
                    size: file.size,
                    sha256: file.sha256.clone(),
                })
            })
            .collect();
        if let Some((alone, _)) = alone {
            if program.key != alone && !files.is_empty() {
                return Err(format!(
                    "{tag} has files of {}, which belong to a full release",
                    program.key
                ));
            }
            if program.key == alone && files.is_empty() {
                return Err(format!("{tag} has no file of {alone}"));
            }
        }
        if files.is_empty() {
            entries.extend(previous(program.key).cloned());
            continue;
        }
        files.sort_by(|a, b| a.platform.cmp(&b.platform));
        let mut min = Version {
            major: version.major,
            minor: version.minor,
            patch: 0,
            pre: Vec::new(),
            build: String::new(),
        };
        if version < min {
            min = version.clone();
        }
        entries.push(Entry {
            key: program.key.to_string(),
            kind: EntryKind::Program,
            name: program.name[0].to_string(),
            names: translated(program.name),
            description: program.description[0].to_string(),
            descriptions: translated(program.description),
            version: version.clone(),
            server: ServerRange { min, before: None },
            page: Some(format!("{releases}/tag/{}", inputs.tag)),
            files,
        });
    }

    let mut apps = Vec::new();
    let mut published = Vec::new();
    for source in inputs.apps {
        let path = &source.path;
        let manifest = Manifest::from_toml(&source.text).map_err(|e| format!("{path}: {e}"))?;
        let app = manifest.app;
        let key = app.id.to_string();
        // No requirement: any server.
        let (min, before) = match &app.paapeos {
            None => ("0.0.0".parse().map_err(|e| format!("{e}"))?, None),
            Some(requirement) => requirement.range().ok_or_else(|| {
                format!(
                    "{path}: app.paapeos \"{requirement}\" must be \">=a\" or \">=a, <b\": an index cannot say any other"
                )
            })?,
        };
        let name = format!("app-{key}-{}.toml", app.version);
        let file = ReleaseFile::new(name.as_str(), source.text.as_bytes());
        if let Some(old) = previous(&key).filter(|old| old.version == app.version) {
            if old.file("any").map(|old| &old.sha256) != Some(&file.sha256) {
                return Err(format!(
                    "{path}: not the manifest published as {key} {}: raise app.version",
                    app.version
                ));
            }
            apps.push(old.clone());
            continue;
        }
        if alone.is_some() {
            return Err(format!(
                "{path}: {key} {} is not in the index of the release before, and {tag} may not change it: it belongs to a full release",
                app.version
            ));
        }
        apps.push(Entry {
            key,
            kind: EntryKind::App,
            name: app.name,
            names: app.names,
            description: app.summary.unwrap_or_default(),
            descriptions: app.summaries,
            version: app.version,
            server: ServerRange { min, before },
            page: None,
            files: vec![IndexFile {
                platform: "any".to_string(),
                url: download(&name),
                size: file.size,
                sha256: file.sha256,
            }],
        });
        published.push(Generated {
            name,
            text: source.text.clone(),
        });
    }
    if let Some((_, index)) = alone {
        // Every app stays, whether or not its manifest was given.
        let kept = |entry: &&Entry| PROGRAMS.iter().all(|program| program.key != entry.key);
        apps = index.entries.iter().filter(kept).cloned().collect();
    }
    apps.sort_by(|a, b| a.key.cmp(&b.key));
    published.sort_by(|a, b| a.name.cmp(&b.name));
    entries.extend(apps);

    let index = Index {
        format: FORMAT,
        id: PROJECT.to_string(),
        name: "paapeOS".to_string(),
        names: Translations::default(),
        release: Some(inputs.tag.to_string()),
        entries,
    };
    let mut json = serde_json::to_string_pretty(&index).map_err(|e| e.to_string())?;
    json.push('\n');
    // Read back as a server reads it, the size of the file included.
    Index::from_json(json.as_bytes()).map_err(|e| e.to_string())?;
    if let Some(previous) = inputs.previous {
        previous.successor(&index).map_err(|e| e.to_string())?;
    }
    Ok(Written {
        index,
        json,
        files: published,
    })
}

fn translated([_, es, pt]: [&str; 3]) -> Translations {
    Translations {
        es: Some(es.to_string()),
        pt: Some(pt.to_string()),
    }
}
