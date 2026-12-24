//! The `paapeos` command, for the test that runs an app's workflows and the
//! guides' commands in a shell (`app_sdk_end_to_end.rs`): the same `main` as
//! the command that ships, built beside the server's tests.

fn main() -> std::process::ExitCode {
    paapeos_cli::commands::main()
}
