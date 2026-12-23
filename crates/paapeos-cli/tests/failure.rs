//! What the program itself writes when a command fails, and the report that
//! waits after it (ADR 60).

use std::path::Path;
use std::process::{Command, Output};

/// Runs the program with its own configuration and state in `home`.
fn paapeos(home: &Path, args: &[&str]) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_paapeos"));
    for name in ["URL", "TOKEN", "TOKEN_FILE", "TOKEN_CMD", "CA_CERT", "LANG"] {
        command.env_remove(format!("PAAPEOS_{name}"));
    }
    command
        .env("PAAPEOS_CONFIG", home.join("config.toml"))
        .env("PAAPEOS_STATE_DIR", home.join("state"))
        .args(["--lang", "en"])
        .args(args)
        .stdin(std::process::Stdio::null())
        .output()
        .unwrap()
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8(bytes.to_vec())
        .unwrap()
        .replace("\r\n", "\n")
}

/// The address of a port nobody listens on.
fn nobody() -> String {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    format!("http://{}", listener.local_addr().unwrap())
}

#[test]
fn a_command_whose_server_is_away_says_what_to_do_and_leaves_a_report() {
    let home = std::env::temp_dir().join(format!("paapeos-cli-failure-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    let url = nobody();

    let failed = paapeos(&home, &["--url", &url, "infra"]);
    assert_eq!(failed.status.code(), Some(5));
    assert_eq!(text(&failed.stdout), "");
    assert_eq!(
        text(&failed.stderr),
        "paapeos: The server is not answering.\n  \
         It may be turned off or restarting, or this computer may be off the network. \
         Check the address, then try again.\n  \
         Code C-NET-000 · --verbose says the cause · paapeos report sends it to your server\n"
    );

    let verbose = paapeos(&home, &["--url", &url, "infra", "--verbose"]);
    let said = text(&verbose.stderr);
    assert!(said.contains("Cause: cannot reach the server"), "{said}");

    let json = paapeos(&home, &["--url", &url, "infra", "--json"]);
    let answer: serde_json::Value = serde_json::from_slice(&json.stdout).unwrap();
    assert_eq!(answer["error"]["kind"], "unreachable");
    assert_eq!(answer["error"]["code"], "C-NET-000");

    // It is shown, and nothing is sent without a yes.
    let shown = paapeos(&home, &["--url", &url, "report", "--note", "twice today"]);
    assert_eq!(shown.status.code(), Some(2));
    let lines = text(&shown.stdout);
    for line in [
        "Application: Terminal",
        "Place: infra",
        "Code: C-NET-000",
        "Steps: infra",
        "Note: twice today",
    ] {
        assert!(lines.contains(line), "{line} in {lines}");
    }
    assert!(!lines.contains("127.0.0.1"), "{lines}");
    // One that cannot be sent still waits, and is not itself reported.
    let unsent = paapeos(&home, &["--url", &url, "report", "--yes"]);
    assert_eq!(unsent.status.code(), Some(5));
    let waiting = paapeos(&home, &["report", "--json"]);
    let waiting: serde_json::Value = serde_json::from_slice(&waiting.stdout).unwrap();
    assert_eq!(waiting["waiting"][0]["place"], "infra");

    let discarded = paapeos(&home, &["report", "--discard"]);
    assert_eq!(text(&discarded.stdout), "Thrown away: C-NET-000\n");
    let none = paapeos(&home, &["report"]);
    assert_eq!(none.status.code(), Some(0));
    assert_eq!(text(&none.stdout), "○ No report is waiting to be sent.\n");
    std::fs::remove_dir_all(home).unwrap();
}
