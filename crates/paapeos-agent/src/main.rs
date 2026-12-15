#![doc = include_str!("../README.md")]

use anyhow::Context;
use clap::{Parser, Subcommand};
use paapeos_client::{Client, ClientConfig};
use std::path::PathBuf;

/// The command line of the agent.
#[derive(Parser)]
#[command(name = "paapeos-agent", version, about = "paapeOS machine agent")]
struct Cli {
    /// What to do.
    #[command(subcommand)]
    command: Command,
}

/// The agent's commands.
#[derive(Subcommand)]
enum Command {
    /// Print what this machine would announce to the pool, as JSON.
    Facts,
    /// Check that a paapeOS server answers, and print its version.
    Check {
        /// The server's address, such as `https://paapeos.example.org`.
        #[arg(long, env = "PAAPEOS_SERVER")]
        server: String,
    },
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .init();
    match Cli::parse().command {
        Command::Facts => {
            println!("{}", serde_json::to_string_pretty(&facts())?);
        }
        Command::Check { server } => {
            let client = Client::new(ClientConfig::new(&server)?)?;
            let version = client
                .version()
                .await
                .with_context(|| format!("{server} does not answer"))?;
            tracing::info!(server = %client.base(), "the server answers");
            println!("{} {}", version.name, version.version);
        }
    }
    Ok(())
}

/// What the agent reads about the machine it runs on.
#[derive(Debug, serde::Serialize)]
struct Facts {
    /// The host name, when the system gives one.
    name: Option<String>,
    /// The processor architecture, as Rust names it.
    arch: &'static str,
    /// The operating system, as Rust names it.
    os: &'static str,
    /// Logical processors.
    cpu_cores: usize,
    /// Total memory.
    memory_bytes: u64,
    /// Memory that can be used without swapping.
    memory_free_bytes: u64,
    /// Where the agent keeps its machine credential, when the system has a
    /// per-user configuration directory.
    state_dir: Option<PathBuf>,
}

/// Reads the machine's facts.
fn facts() -> Facts {
    let mut system = sysinfo::System::new();
    system.refresh_memory();
    system.refresh_cpu_list(sysinfo::CpuRefreshKind::nothing());
    Facts {
        name: sysinfo::System::host_name(),
        arch: std::env::consts::ARCH,
        os: std::env::consts::OS,
        cpu_cores: system.cpus().len(),
        memory_bytes: system.total_memory(),
        memory_free_bytes: system.available_memory(),
        state_dir: dirs::config_dir().map(|dir| dir.join("paapeos-agent")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_machine_it_runs_on() {
        let facts = facts();
        assert!(facts.cpu_cores >= 1);
        assert!(facts.memory_bytes > 0);
        assert!(facts.memory_free_bytes <= facts.memory_bytes);
        assert!(!facts.arch.is_empty() && !facts.os.is_empty());
    }

    #[test]
    fn the_command_line_is_consistent() {
        use clap::CommandFactory;
        Cli::command().debug_assert();
    }
}
