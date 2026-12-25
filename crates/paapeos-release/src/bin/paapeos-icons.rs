//! `paapeos-icons`: writes every file of the application's icon from its one
//! drawing, `crates/paapeos-web/assets/icon.svg`. Run it after the drawing
//! changes, and commit what it wrote.

use clap::Parser;
use paapeos_release::icon::files;
use std::path::PathBuf;

/// Writes the files of the application's icon.
#[derive(Parser)]
#[command(version)]
struct Cli {
    /// The root of this repository.
    #[arg(long, default_value = ".")]
    repository: PathBuf,
}

fn main() -> Result<(), String> {
    let cli = Cli::parse();
    for (name, bytes) in files(&cli.repository)? {
        let path = cli.repository.join(name);
        if let Some(directory) = path.parent() {
            std::fs::create_dir_all(directory)
                .map_err(|error| format!("{}: {error}", directory.display()))?;
        }
        std::fs::write(&path, &bytes).map_err(|error| format!("{}: {error}", path.display()))?;
        println!("{name}  {}", bytes.len());
    }
    Ok(())
}
