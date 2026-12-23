//! `paapeos-index`: writes `index.json` of a release, and the manifests to
//! publish beside it, from the release's files, the project's app manifests
//! and the index of the release before (ADR 59).

use clap::Parser;
use paapeos_core::updates::index::Index;
use paapeos_release::index::{write, AppManifest, Inputs, ReleaseFile};
use std::path::{Path, PathBuf};

/// Writes the index of a release.
#[derive(Parser)]
#[command(version)]
struct Cli {
    /// The release's version, such as `0.14.0`.
    #[arg(long = "release")]
    release: String,
    /// The release's tag: `v0.14.0`, or `android-v0.14.1` for a release of
    /// that program alone, which needs `--previous` and keeps every other
    /// entry of it.
    #[arg(long)]
    tag: String,
    /// The repository that publishes it, `owner/name`.
    #[arg(long)]
    repository: String,
    /// The directory that holds the release's files.
    #[arg(long)]
    dist: PathBuf,
    /// A directory whose `paapeos-app.toml` files are the project's apps.
    #[arg(long)]
    apps: Vec<PathBuf>,
    /// The index of the release before, already checked; without it this is
    /// the first one.
    #[arg(long)]
    previous: Option<PathBuf>,
    /// Where to write `index.json` and the manifests.
    #[arg(long)]
    out: PathBuf,
}

fn main() -> Result<(), String> {
    let cli = Cli::parse();
    let mut files = Vec::new();
    for path in listed(&cli.dist)? {
        if !path.is_file() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        let bytes = std::fs::read(&path).map_err(|error| failed(&path, &error))?;
        files.push(ReleaseFile::new(name, &bytes));
    }
    let mut apps = Vec::new();
    for directory in &cli.apps {
        manifests(directory, &mut apps)?;
    }
    let previous = match &cli.previous {
        None => None,
        Some(path) => {
            let bytes = std::fs::read(path).map_err(|error| failed(path, &error))?;
            Some(Index::from_json(&bytes).map_err(|error| failed(path, &error))?)
        }
    };
    let written = write(&Inputs {
        version: &cli.release,
        tag: &cli.tag,
        repository: &cli.repository,
        files: &files,
        apps: &apps,
        previous: previous.as_ref(),
    })?;
    std::fs::create_dir_all(&cli.out).map_err(|error| failed(&cli.out, &error))?;
    let index = ("index.json", &written.json);
    let beside = written
        .files
        .iter()
        .map(|file| (file.name.as_str(), &file.text));
    for (name, text) in std::iter::once(index).chain(beside) {
        let path = cli.out.join(name);
        std::fs::write(&path, text).map_err(|error| failed(&path, &error))?;
        println!("{}", path.display());
    }
    Ok(())
}

fn failed(path: &Path, error: &dyn std::fmt::Display) -> String {
    format!("{}: {error}", path.display())
}

/// What `directory` holds, in the order of the names.
fn listed(directory: &Path) -> Result<Vec<PathBuf>, String> {
    let mut paths = std::fs::read_dir(directory)
        .and_then(|entries| {
            entries
                .map(|entry| entry.map(|entry| entry.path()))
                .collect::<Result<Vec<_>, _>>()
        })
        .map_err(|error| failed(directory, &error))?;
    paths.sort();
    Ok(paths)
}

/// Every `paapeos-app.toml` under `directory`.
fn manifests(directory: &Path, found: &mut Vec<AppManifest>) -> Result<(), String> {
    for path in listed(directory)? {
        if path.is_dir() {
            manifests(&path, found)?;
        } else if path
            .file_name()
            .is_some_and(|name| name == "paapeos-app.toml")
        {
            let text = std::fs::read_to_string(&path).map_err(|error| failed(&path, &error))?;
            found.push(AppManifest {
                path: path.display().to_string(),
                text,
            });
        }
    }
    Ok(())
}
