//! `paapeos-release`: writes the winget manifest and the Homebrew formulas
//! of a release into a directory, from its `SHA256SUMS`.

use clap::Parser;
use paapeos_release::{homebrew, winget, Release};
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
    for file in winget(&release)?.into_iter().chain(homebrew(&release)?) {
        let path = cli.out.join(&file.name);
        std::fs::write(&path, file.text).map_err(|error| format!("{}: {error}", path.display()))?;
        println!("{}", path.display());
    }
    Ok(())
}
