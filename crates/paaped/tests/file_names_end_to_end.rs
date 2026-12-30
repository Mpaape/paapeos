//! A user made in Settings whom the configuration file names, end to end
//! (ADR 44, ADR 49): the real `paaped` binary. The file gives a new user
//! nothing by their name. The server starts all the same, says so in its log,
//! in `--check` and in Settings, and gives it when an administrator says so.

mod support;

use serde_json::{json, Value};
use support::house::{act, browser, device_of, get_as, page, version};
use support::{toml_string, Lab, OPERATOR_TOKEN};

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
