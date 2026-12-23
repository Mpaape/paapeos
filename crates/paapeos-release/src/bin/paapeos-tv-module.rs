//! `paapeos-tv-module`: writes the television's module file of a release,
//! `paapeos-tv-module-<version>.zip`, from what `wasm-bindgen` wrote and this
//! repository. `packaging/tv/build.sh` runs it.

use clap::Parser;
use paapeos_release::tv_module::{archive, files};
use std::path::PathBuf;

/// Writes the television's module file.
#[derive(Parser)]
#[command(version)]
struct Cli {
    /// The root of this repository.
    #[arg(long, default_value = ".")]
    repository: PathBuf,
    /// The directory `wasm-bindgen` wrote both modules into.
    #[arg(long)]
    built: PathBuf,
    /// The file to write.
    #[arg(long)]
    out: PathBuf,
}

fn main() -> Result<(), String> {
    let cli = Cli::parse();
    let files = files(&cli.repository, &cli.built)?;
    let archive = archive(&files)?;
    std::fs::write(&cli.out, &archive)
        .map_err(|error| format!("{}: {error}", cli.out.display()))?;
    println!("{}: {} bytes", cli.out.display(), archive.len());
    for (name, bytes) in &files {
        println!("  {name}  {}", bytes.len());
    }
    Ok(())
}
