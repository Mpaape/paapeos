//! A user made in Settings whom the configuration file names, end to end
//! (ADR 44, ADR 49): the real `paaped` binary. The file gives a new user
//! nothing by their name. The server starts all the same, says so in its log,
//! in `--check` and in Settings, and gives it when an administrator says so.

mod support;

use serde_json::{json, Value};
use std::io::Write as _;
use std::process::{Command, Stdio};
use support::house::{act, browser, device_of, get_as, page, version};
use support::{toml_string, Lab, LabOptions, TempDir, OPERATOR_TOKEN, VIEWER_TOKEN};

/// What an operator writes in the file for ana: a folder shared with them,
/// which they may write in, and a service they may use.
fn for_ana(folder: &std::path::Path) -> String {
    format!(
        "\n[[services]]\nid = \"shared\"\nadapter = \"folder\"\n[services.options]\n\
         path = {}\nreaders = [\"ana\", \"operator\"]\nwriters = {{ ana = [\"all\"] }}\n\n\
         [[services]]\nid = \"wiki\"\nadapter = \"web\"\nurl = \"http://127.0.0.1:9\"\n\n\
         [access.services.wiki]\npeople = {{ ana = \"open\" }}\n",
        toml_string(&folder.display().to_string())
    )
}

/// A server where ana was made in Settings, and whose file then names them.
async fn named(tag: &str) -> Lab {
    let mut lab = Lab::start(tag).await;
    let v = version(&lab).await;
    let (status, added) = act(
        &lab,
        "people_add",
        json!({ "name": "ana", "role": "member", "version": v }),
    )
    .await;
    assert_eq!(status, 200, "{added}");
    lab.kill().await;
    let folder = lab.dir.path().join("shared");
    std::fs::create_dir_all(&folder).unwrap();
    lab.configure(|text| text + &for_ana(&folder));
    lab.restart().await;
    lab
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_server_starts_when_the_file_lets_a_user_made_in_settings_write() {
    let lab = named("names-writers").await;
    let ana = device_of(&lab, "ana").await;
    let (status, files) = get_as(&lab, "api/v1/files", &ana).await;
    assert_eq!(status, 200, "{files}");
    assert!(!files.contains("shared"), "nothing is given: {files}");
    let (_, files) = get_as(&lab, "api/v1/files", OPERATOR_TOKEN).await;
    assert!(files.contains("shared"), "the folder is there: {files}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn it_is_told_that_the_file_names_a_user_made_in_settings() {
    let lab = named("names-told").await;
    let log = lab.server_log();
    for key in ["services.shared", "access.services.wiki"] {
        assert!(
            log.lines()
                .any(|line| line.contains("WARN") && line.contains(key) && line.contains("ana")),
            "{key}: {log}"
        );
    }
    let cookie = browser(&lab, OPERATOR_TOKEN).await;
    for path in [
        "settings/people",
        "settings/people/ana",
        "settings/services/wiki",
    ] {
        let (status, people) = page(&lab, path, &cookie).await;
        assert_eq!(status, 200, "{people}");
        assert!(people.contains("access.services.wiki"), "{path}: {people}");
    }
    let (_, settings) = get_as(&lab, "api/v1/settings", OPERATOR_TOKEN).await;
    let settings: Value = serde_json::from_str(&settings).unwrap();
    assert_eq!(settings["named_in_file"].as_array().unwrap().len(), 2);
}

/// `paaped --check` of the lab's file, or of `text` given on the standard
/// input: whether it passed, and what it said.
async fn check(lab: &Lab, text: Option<String>) -> (bool, String) {
    let config = match &text {
        Some(_) => "-".into(),
        None => lab.dir.path().join("config.toml"),
    };
    let mut command = Command::new(env!("CARGO_BIN_EXE_paaped"));
    command
        .arg("--check")
        .arg("--config")
        .arg(config)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let done = tokio::task::spawn_blocking(move || {
        let mut child = command.spawn().unwrap();
        let mut input = child.stdin.take().unwrap();
        input
            .write_all(text.unwrap_or_default().as_bytes())
            .unwrap();
        drop(input);
        child.wait_with_output().unwrap()
    })
    .await
    .unwrap();
    let said = [done.stdout, done.stderr].concat();
    let said = String::from_utf8_lossy(&said).into_owned();
    (done.status.success(), said)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn check_reads_the_settings_of_the_server_that_runs_or_says_that_it_did_not() {
    let mut lab = named("names-check").await;
    // The server runs and holds its state: the command asks it.
    let (passed, said) = check(&lab, None).await;
    assert!(passed, "{said}");
    assert!(said.contains("saved in the server (version 1)"), "{said}");
    assert!(
        said.contains("warning: ") && said.contains("[services.shared] names \"ana\""),
        "{said}"
    );
    // A new file, given as a container takes it, before it is the server's.
    let text = std::fs::read_to_string(lab.dir.path().join("config.toml")).unwrap();
    let text = text.replace("[access.services.wiki]", "[access.links.wiki]");
    let (passed, said) = check(&lab, Some(text)).await;
    assert!(passed, "{said}");
    assert!(said.contains("[access.links.wiki] names \"ana\""), "{said}");
    // Where there is no state of the server, it is said that the file alone
    // was checked.
    let elsewhere = lab.dir.path().join("elsewhere");
    lab.kill().await;
    lab.configure(|text| {
        let path = lab.dir.path().join("state.redb");
        let there = toml_string(&path.display().to_string());
        assert!(text.contains(&there));
        text.replace(&there, &toml_string(&elsewhere.display().to_string()))
    });
    let (passed, said) = check(&lab, None).await;
    assert!(passed, "{said}");
    assert!(said.contains("were not read"), "{said}");
    assert!(!elsewhere.exists(), "a check writes nothing");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_the_file_says_is_given_by_the_button_and_kept_and_undone() {
    let mut lab = named("names-given").await;
    let ana = device_of(&lab, "ana").await;
    let v = version(&lab).await;
    // Of a name the file gives nothing to, there is nothing to give.
    let (status, none) = act(
        &lab,
        "people_from_file",
        json!({ "name": "viewer", "version": v }),
    )
    .await;
    assert_eq!(status, 404, "{none}");
    let (status, one) = act(
        &lab,
        "people_from_file",
        json!({ "name": "ana", "key": "services.shared", "version": v }),
    )
    .await;
    assert_eq!(status, 200, "{one}");
    let folder = |name: &str| json!({ "source": "shared", "path": name });
    let made = support::house::act_as(&lab, "files_new_folder", &ana, folder("new"), false).await;
    assert_eq!(made.0, 200, "ana writes there: {}", made.1);
    let (status, rest) = act(
        &lab,
        "people_from_file",
        json!({ "name": "ana", "version": v + 1 }),
    )
    .await;
    assert_eq!(status, 200, "{rest}");
    let told = |settings: String| -> usize {
        let settings: Value = serde_json::from_str(&settings).unwrap();
        settings["named_in_file"].as_array().unwrap().len()
    };
    let (_, settings) = get_as(&lab, "api/v1/settings", OPERATOR_TOKEN).await;
    assert_eq!(told(settings), 0);

    lab.restart().await;
    let (_, files) = get_as(&lab, "api/v1/files", &ana).await;
    assert!(files.contains("shared"), "{files}");
    // The history takes it back, and it is told again.
    let (status, back) = act(
        &lab,
        "settings_restore",
        json!({ "to": v, "version": v + 2 }),
    )
    .await;
    assert_eq!(status, 200, "{back}");
    let (_, files) = get_as(&lab, "api/v1/files", &ana).await;
    assert!(!files.contains("shared"), "{files}");
    let (_, settings) = get_as(&lab, "api/v1/settings", OPERATOR_TOKEN).await;
    assert_eq!(told(settings), 2);
}

/// A folder somebody was taken out of in Settings, by an entry that this
/// version of the server cannot build any more: the file still names them, and
/// it stays closed.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_service_left_out_never_gives_back_what_was_taken_away() {
    let folder = TempDir::new("names-closed-folder");
    let extra = format!(
        "[[services]]\nid = \"shared\"\nadapter = \"folder\"\n[services.options]\n\
         path = {}\nreaders = [\"viewer\", \"operator\"]\n",
        toml_string(&folder.path().display().to_string())
    );
    let options = LabOptions {
        extra,
        ..LabOptions::default()
    };
    let mut lab = Lab::start_with("names-closed", options).await;
    let sees = |files: &str| files.contains("shared");
    let (_, files) = get_as(&lab, "api/v1/files", VIEWER_TOKEN).await;
    assert!(sees(&files), "{files}");
    let v = version(&lab).await;
    let (status, unlinked) = act(
        &lab,
        "people_link",
        json!({ "name": "viewer", "service": "shared", "as": "reader", "linked": false, "version": v }),
    )
    .await;
    assert_eq!(status, 200, "{unlinked}");
    lab.kill().await;
    {
        let stores = paapeos_store::open(&paapeos_store::StateSettings {
            path: Some(lab.dir.path().join("state.redb")),
            ..Default::default()
        })
        .unwrap();
        let key = paapeos_app::settings::CURRENT_KEY;
        let saved = stores.state.get(key).await.unwrap().unwrap();
        let mut saved: Value = serde_json::from_slice(&saved).unwrap();
        saved["overlay"]["services"]["shared"]["entry"]["adapter"] = json!("gone");
        let saved = serde_json::to_vec(&saved).unwrap();
        stores.state.put(key, saved).await.unwrap();
    }
    lab.restart().await;
    let (_, settings) = get_as(&lab, "api/v1/settings", OPERATOR_TOKEN).await;
    let settings: Value = serde_json::from_str(&settings).unwrap();
    assert_eq!(settings["left_out"][0]["key"], "services.shared");
    for token in [VIEWER_TOKEN, OPERATOR_TOKEN] {
        let (_, files) = get_as(&lab, "api/v1/files", token).await;
        assert!(!sees(&files), "closed to everybody: {files}");
        let (status, listing) = get_as(&lab, "api/v1/files/shared", token).await;
        assert_eq!(status, 404, "{listing}");
    }
}
