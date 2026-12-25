//! `paapeos-release`: writes the winget manifests and the Homebrew formulas
//! of a release into a directory, from its `SHA256SUMS`.

use clap::Parser;
use paapeos_release::{
    homebrew, homebrew_desktop, winget, winget_desktop, Release, WINGET_DESKTOP_ID, WINGET_ID,
};
use std::path::PathBuf;

/// Writes the files a release publishes for package managers.
#[derive(Parser)]
#[command(version)]
struct Cli {
    /// The release's version, such as `0.12.0`.
    #[arg(long = "release")]
    release: String,
    /// The repository that publishes it, `owner/name`.
    #[arg(long)]
    repository: String,
    /// The release's `SHA256SUMS`.
    #[arg(long)]
    sums: PathBuf,
    /// Write only the winget manifests of this package, from sums that may
    /// list its installer alone.
    #[arg(long, value_parser = [WINGET_ID, WINGET_DESKTOP_ID])]
    winget: Option<String>,
    /// Where to write the files.
    #[arg(long)]
    out: PathBuf,
}

fn main() -> Result<(), String> {
    let cli = Cli::parse();
    let sums = std::fs::read_to_string(&cli.sums)
        .map_err(|error| format!("{}: {error}", cli.sums.display()))?;
    let release = Release::new(&cli.release, &cli.repository, &sums)?;
    std::fs::create_dir_all(&cli.out).map_err(|error| format!("{}: {error}", cli.out.display()))?;
    let mut files = Vec::new();
    let asked = |id: &str| cli.winget.as_deref().is_none_or(|only| only == id);
    if asked(WINGET_ID) {
        files.extend(winget(&release)?);
    }
    if asked(WINGET_DESKTOP_ID) {
        files.extend(winget_desktop(&release)?);
    }
    if cli.winget.is_none() {
        files.extend(homebrew(&release)?);
        files.extend(homebrew_desktop(&release));
    }
    for file in files {
        let path = cli.out.join(&file.name);
        std::fs::write(&path, file.text).map_err(|error| format!("{}: {error}", path.display()))?;
        println!("{}", path.display());
    }
    Ok(())
}
