//! `paapeos`: a command line and a terminal interface for a paapeOS server.
//! Run `paapeos --help`, or see `docs/reference/cli.md`.

fn main() -> std::process::ExitCode {
    paapeos_cli::commands::main()
}
