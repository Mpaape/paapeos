//! `paapeos login --user` against a server that asks for a code after the
//! password (ADR 90): what is sent, what is kept, and what is said.

use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde_json::{json, Value};
use std::io::Write as _;
use std::path::Path;
use std::process::{Command, Output, Stdio};
use std::sync::{Arc, Mutex};

/// What was sent to it.
type Sent = Arc<Mutex<Vec<Value>>>;

async fn password(State(sent): State<Sent>, Json(ask): Json<Value>) -> (StatusCode, Json<Value>) {
    let right = ask["password"] == "a long walk home";
    sent.lock().unwrap().push(ask);
    let body = match right {
        true => json!({ "error": "second_factor", "ticket": "the ticket" }),
        false => json!({ "error": "wrong_password" }),
    };
    (StatusCode::UNAUTHORIZED, Json(body))
}

async fn code(State(sent): State<Sent>, Json(ask): Json<Value>) -> (StatusCode, Json<Value>) {
    let body = match ask["code"].as_str().unwrap() {
        "123456" => {
            sent.lock().unwrap().push(ask);
            let credential = json!({
                "access_token": "paapeos_device_a_b", "token_type": "Bearer",
                "expires_in": 3600, "session": "s1", "name": "ana", "role": "member"
            });
            return (StatusCode::OK, Json(credential));
        }
        "late" => json!({ "error": "sign_in_over" }),
        _ => json!({ "error": "wrong_code" }),
    };
    sent.lock().unwrap().push(ask);
    (StatusCode::UNAUTHORIZED, Json(body))
}

async fn server() -> (String, Sent) {
    let sent = Sent::default();
    let version = json!({
        "name": "paapeos", "version": "0.19.0", "api": 1,
        "features": ["password", "second_factor"]
    });
    let app = Router::new()
        .route("/api/v1/version", get(move || async move { Json(version) }))
        .route("/api/v1/session/password", post(password))
        .route("/api/v1/session/code", post(code))
        .with_state(sent.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (url, sent)
}

/// Signs in as ana with `lines` on the standard input.
async fn login(home: &Path, url: &str, lines: &str) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_paapeos"));
    for name in ["URL", "TOKEN", "TOKEN_FILE", "TOKEN_CMD", "CA_CERT", "LANG"] {
        command.env_remove(format!("PAAPEOS_{name}"));
    }
    command
        .env("PAAPEOS_CONFIG", home.join("config.toml"))
        .env("PAAPEOS_STATE_DIR", home.join("state"))
        .args(["--lang", "en", "--url", url, "login", "--user", "ana"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let lines = lines.to_string();
    let ran = tokio::task::spawn_blocking(move || {
        let mut child = command.spawn().unwrap();
        let mut input = child.stdin.take().unwrap();
        input.write_all(lines.as_bytes()).unwrap();
        drop(input);
        child.wait_with_output().unwrap()
    });
    ran.await.unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_code_is_asked_after_the_password_and_nothing_typed_is_kept() {
    let (url, sent) = server().await;
    let home = tempfile::TempDir::with_prefix("paapeos-cli-login-").unwrap();
    let config = home.path().join("config.toml");
    for (code, said) in [
        ("000000", "Wrong code, or one already used."),
        ("late", "The sign-in was not completed."),
    ] {
        let refused = login(home.path(), &url, &format!("a long walk home\n{code}\n")).await;
        let text = String::from_utf8_lossy(&refused.stderr).into_owned();
        assert!(!refused.status.success() && text.contains(said), "{text}");
        assert!(!config.exists(), "nothing is kept");
    }
    let done = login(home.path(), &url, "a long walk home\n 123456 \n").await;
    assert!(done.status.success(), "{done:?}");
    let kept = std::fs::read_to_string(&config).unwrap();
    assert!(kept.contains("paapeos_device_a_b"), "{kept}");
    let said = format!("{kept} {done:?}");
    for secret in ["a long walk", "123456", "the ticket"] {
        assert!(!said.contains(secret), "{secret}: {said}");
    }
    let sent = std::mem::take(&mut *sent.lock().unwrap());
    assert_eq!(sent.len(), 6);
    assert_eq!(sent[5], json!({ "ticket": "the ticket", "code": "123456" }));

    let wrong = login(home.path(), &url, "not this one\n").await;
    let text = String::from_utf8_lossy(&wrong.stderr).into_owned();
    assert!(text.contains("Wrong name or password."), "{text}");
}
