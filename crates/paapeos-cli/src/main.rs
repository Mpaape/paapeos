//! `paapeos`: a command line and a terminal interface for a paapeOS server.
//! Run `paapeos --help`, or see `docs/reference/cli.md`.

#[tokio::main(flavor = "multi_thread", worker_threads = 2)]
async fn main() -> std::process::ExitCode {
    paapeos_cli::commands::main().await
}
