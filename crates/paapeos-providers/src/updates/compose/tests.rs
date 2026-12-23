//! The inventory over the engine the Docker tests serve, and the updater
//! over an engine and a `docker compose` that keep what was brought up.

use super::*;
use axum::extract::{Path as Named, State};
use paapeos_core::config::Config;
use serde_json::json;
use std::sync::{Arc, Mutex};

const NEW: &str = "docker.io/library/nginx:1.25.4@sha256:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
const FILE: &str = "\
services:
  web:
    # The site.
    image: nginx:1.25.3
  api:
    image: nginx:1.25.30
";

#[tokio::test]
async fn services_are_items_with_what_they_run_and_keep() {
    let (docker, asked) = crate::docker::tests::serve().await;
    let images = DockerImages::new("nas", docker, Some("registry.example.org/lab/site:2"));
    let items = images.installed().await.unwrap();
    let names: Vec<String> = items.iter().map(|i| i.item.to_string()).collect();
    assert_eq!(names, ["image:nas/shop/db", "image:nas/shop/web"]);
    let (db, web) = (&items[0], &items[1]);
    assert!(db.traits.database && db.traits.stateful && db.traits.in_a_file);
    assert!(db.health.unwrap().healthy());
    assert_eq!(db.traits.caution, None);
    // The engine has its image under no name of a registry.
    assert!(matches!(
        &db.installed,
        Installed::Image { running: None, .. }
    ));
    assert!(!web.traits.stateful, "it may not write to its only mount");
    assert_eq!(web.traits.caution, Some(Caution::RunsPaapeos));
    assert!(!web.health.unwrap().healthy(), "its health check fails");
    let Installed::Image { image, running } = &web.installed else {
        panic!()
    };
    assert_eq!(image.to_string(), "registry.example.org/lab/site:1.0.0");
    assert_eq!(
        running.as_deref(),
        Some(format!("sha256:{}", "d".repeat(64)).as_str())
    );
    let asked = asked.lock().unwrap();
    assert!(
        !asked.iter().any(|uri| uri.contains("bbb222")),
        "a one-off command is no service"
    );
}

#[test]
fn the_container_this_runs_in_is_known_by_its_host_name_file() {
    let id = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    let inside = format!("700 690 0:60 / / rw - overlay overlay rw\n712 700 8:1 /var/lib/docker/containers/{id}/hostname /etc/hostname rw,relatime - ext4 /dev/sda1 rw\n");
    assert_eq!(own_container(&inside), Some(id));
    // The machine itself sees its containers' mounts, and is in none.
    let outside =
        format!("90 25 0:50 / /var/lib/docker/containers/{id}/mounts/shm rw - tmpfs shm rw\n");
    assert_eq!(own_container(&outside), None);
}

#[test]
fn a_service_is_ready_only_while_it_runs_and_its_check_passes() {
    let with = |status: &str, code: i64, check: Option<&str>, restarts: u64| {
        let mut container =
            json!({"RestartCount": restarts, "State": {"Status": status, "ExitCode": code}});
        if let Some(check) = check {
            container["State"]["Health"] = json!({"Status": check});
        }
        health_of(&[container])
    };
    assert!(with("running", 0, None, 0).healthy());
    assert!(with("running", 0, Some("healthy"), 0).healthy());
    for check in ["starting", "unhealthy"] {
        let health = with("running", 0, Some(check), 0);
        assert!(!health.healthy() && !health.failing, "{check}");
    }
    let ended = with("exited", 0, None, 0);
    assert!(!ended.healthy(), "a service that ends well is not up");
    assert!(with("exited", 1, None, 0).failing);
    assert!(!with("restarting", 1, None, 1).failing);
    assert!(with("restarting", 1, None, CRASHES).failing);
}

#[test]
fn the_text_changes_in_its_one_place_or_nowhere() {
    let files = |texts: &[&str]| -> Vec<(PathBuf, String)> {
        texts
            .iter()
            .map(|text| (PathBuf::from("compose.yaml"), (*text).to_string()))
            .collect()
    };
    let (file, text) = edited(
        &files(&["services:\n", FILE]),
        "nginx:1.25.3",
        "nginx:1.25.4",
    )
    .unwrap();
    assert_eq!(file, 1);
    assert_eq!(text, FILE.replace("nginx:1.25.3\n", "nginx:1.25.4\n"));
    let refused = |texts: &[&str]| {
        edited(&files(texts), "nginx:1.25.3", "x")
            .unwrap_err()
            .to_string()
    };
    assert!(refused(&["services:\n"]).contains("no file of"));
    assert!(refused(&["    image: nginx:${TAG}\n"]).contains("comes from a variable"));
    assert!(refused(&["    image: ${IMAGE:-nginx:1.25.3}\n"]).contains("comes from a variable"));
    assert!(refused(&[FILE, FILE]).contains("in 2 places"));
}

#[test]
fn the_default_registry_stays_as_it_was_written() {
    assert_eq!(
        written_like("nginx:1", "docker.io/library/nginx:2"),
        "nginx:2"
    );
    assert_eq!(
        written_like("lab/site:1", "docker.io/lab/site:2"),
        "lab/site:2"
    );
    assert_eq!(
        written_like("docker.io/lab/site:1", "docker.io/lab/site:2"),
        "docker.io/lab/site:2"
    );
    assert_eq!(
        written_like("192.0.2.10:5000/x:1", "192.0.2.10:5000/x:2"),
        "192.0.2.10:5000/x:2"
    );
}

#[test]
fn the_command_is_given_the_services_engine_or_the_one_named() {
    let read = |service: &str, compose: &str| {
        let config = Config::from_toml(&format!(
            "[[services]]\nid = 'nas'\nadapter = 'docker'\n{service}\n[updates]\nenabled = true\napply = true\n\
             [[updates.compose]]\nservice = 'nas'\nproject = 'shop'\nfiles = ['/srv/shop/compose.yaml']\n{compose}\n"
        ))
        .unwrap();
        engine_of(&config.updates.compose[0], &config.services[0])
    };
    let plain = "url = 'http://192.0.2.20:2375'";
    assert_eq!(read(plain, "").unwrap(), "tcp://192.0.2.20:2375");
    let socket = "engine = 'unix:///var/run/docker.sock'";
    assert_eq!(read(plain, socket).unwrap(), "unix:///var/run/docker.sock");
    for other in [
        "url = 'https://192.0.2.20:2376'",
        "url = 'http://192.0.2.20/engine'",
    ] {
        assert!(read(other, "").unwrap_err().contains("set engine"));
        assert!(read(other, socket).is_ok());
    }
}

/// An engine and its `docker compose`, over the files of a directory.
#[derive(Default)]
struct World {
    /// The services' containers, by service.
    containers: Mutex<Vec<(String, Value)>>,
    /// What was asked of the command, without what every call has.
    ran: Mutex<Vec<String>>,
    /// What `up` fails with, once each.
    fails: Mutex<Vec<&'static str>>,
}

fn container(service: &str, image: &str) -> Value {
    json!({
        "Id": format!("{service}1"), "RestartCount": 0,
        "Config": {"Image": image, "Labels": {
            "com.docker.compose.project": "shop", "com.docker.compose.service": service,
            "com.docker.compose.config-hash": format!("hash-of-{image}"),
        }},
        "State": {"Status": "running", "ExitCode": 0},
    })
}

/// What Compose reads in the files these tests write: a service per name of
/// two spaces, its `image` or `build` under it, `$IMAGE` for a variable.
fn meaning(files: &[String]) -> Value {
    let mut config = json!({"services": {}});
    let mut service = String::new();
    for file in files {
        let text = std::fs::read_to_string(file).unwrap();
        for line in text.lines().filter(|line| !line.trim().starts_with('#')) {
            if let Some((key, value)) = line.strip_prefix("    ").and_then(|l| l.split_once(": ")) {
                config["services"][&service][key] = json!(value.replace("$IMAGE", "nginx:1.25.3"));
            } else if let Some(name) = line.strip_prefix("  ").and_then(|l| l.strip_suffix(':')) {
                service = name.to_string();
            }
        }
    }
    config
}

struct Fake(Arc<World>);

#[paapeos_core::async_trait]
impl Command for Fake {
    async fn run(&self, arguments: &[String], input: &str, _: Duration) -> ProviderResult<String> {
        assert_eq!(
            arguments[..5],
            ["compose", "--project-name", "shop", "--profile", "*"]
        );
        let mut rest = &arguments[5..];
        if let [flag, _, stdin @ ..] = rest {
            if flag == "--project-directory" {
                assert_eq!(stdin[..4], ["--file", "-", "config", "--hash"]);
                let config: Value = serde_json::from_str(input).unwrap();
                let image = config["services"][&stdin[4]]["image"].as_str().unwrap();
                return Ok(format!("{} hash-of-{image}\n", stdin[4]));
            }
        }
        let mut files = Vec::new();
        while let [flag, file, after @ ..] = rest {
            if flag != "--file" {
                break;
            }
            files.push(file.clone());
            rest = after;
        }
        let ran = rest.join(" ");
        self.0.ran.lock().unwrap().push(ran.clone());
        let config = meaning(&files);
        let service = rest.last().unwrap().clone();
        let image = config["services"][&service]["image"]
            .as_str()
            .unwrap_or_default()
            .to_string();
        if ran.starts_with("config --format") {
            if config.to_string().contains("not-valid") {
                return Err(ProviderError::Invalid("docker compose: not valid".into()));
            }
            return Ok(config.to_string());
        }
        assert_eq!(ran, format!("up --detach --no-deps {service}"));
        if let Some(error) = self.0.fails.lock().unwrap().pop() {
            return Err(ProviderError::Invalid(error.to_string()));
        }
        let mut containers = self.0.containers.lock().unwrap();
        containers.retain(|(name, _)| *name != service);
        containers.push((service.clone(), container(&service, &image)));
        Ok(String::new())
    }
}

struct Lab {
    world: Arc<World>,
    updater: ComposeUpdater,
    file: PathBuf,
}

impl Drop for Lab {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(self.file.parent().unwrap());
    }
}

impl Lab {
    fn text(&self) -> String {
        std::fs::read_to_string(&self.file).unwrap()
    }

    fn ups(&self) -> usize {
        let ran = self.world.ran.lock().unwrap();
        ran.iter().filter(|ran| ran.starts_with("up")).count()
    }
}

/// The project `shop` with `text` as its file, and `web` running `image`.
async fn lab(name: &str, text: &str, image: &str) -> Lab {
    let directory =
        std::env::temp_dir().join(format!("paapeos-compose-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&directory).unwrap();
    let file = directory.join("compose.yaml");
    std::fs::write(&file, text).unwrap();
    let world = Arc::new(World::default());
    world
        .containers
        .lock()
        .unwrap()
        .push(("web".into(), container("web", image)));
    let list = |State(world): State<Arc<World>>| async move {
        let containers = world.containers.lock().unwrap();
        axum::Json(Value::Array(
            containers
                .iter()
                .map(|(_, c)| json!({"Id": c["Id"], "Labels": c["Config"]["Labels"]}))
                .collect(),
        ))
    };
    let one = |State(world): State<Arc<World>>, Named(id): Named<String>| async move {
        let containers = world.containers.lock().unwrap();
        let found = containers.iter().find(|(_, c)| c["Id"] == *id);
        axum::Json(found.map(|(_, c)| c.clone()).unwrap_or_default())
    };
    let app = axum::Router::new()
        .route("/containers/json", axum::routing::get(list))
        .route("/containers/{id}/json", axum::routing::get(one))
        .with_state(world.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let updater = ComposeUpdater {
        source: "nas".into(),
        project: "shop".into(),
        files: vec![file.clone()],
        docker: Docker::from_settings(&url, None, &http::HttpSettings::default()).unwrap(),
        command: Box::new(Fake(world.clone())),
        container: None,
    };
    Lab {
        world,
        updater,
        file,
    }
}

fn web() -> ItemRef {
    "image:nas/shop/web".parse().unwrap()
}

#[tokio::test]
async fn an_update_rewrites_one_text_and_brings_the_service_up() {
    let lab = lab("update", FILE, "nginx:1.25.3").await;
    let updater = &lab.updater;
    assert_eq!(updater.current(&web()).await.unwrap(), "nginx:1.25.3");
    updater.apply(&web(), NEW).await.unwrap();
    let short = NEW.trim_start_matches("docker.io/library/");
    assert_eq!(
        lab.text(),
        FILE.replace("nginx:1.25.3\n", &format!("{short}\n"))
    );
    assert_eq!(updater.current(&web()).await.unwrap(), short);
    assert!(updater.health(&web()).await.unwrap().healthy());
    // Putting back is the same change, the other way.
    updater
        .apply(&web(), "docker.io/library/nginx:1.25.3")
        .await
        .unwrap();
    assert_eq!(lab.text(), FILE);
    assert_eq!(lab.ups(), 2);
    let left: Vec<_> = std::fs::read_dir(lab.file.parent().unwrap())
        .unwrap()
        .collect();
    assert_eq!(left.len(), 1, "no temporary file stays");
}

#[tokio::test]
async fn a_command_that_fails_leaves_the_file_as_it_was() {
    let lab = lab("fails", FILE, "nginx:1.25.3").await;
    lab.world.fails.lock().unwrap().push("the port is taken");
    let error = lab.updater.apply(&web(), NEW).await.unwrap_err();
    assert_eq!(error.to_string(), "the port is taken");
    assert_eq!(lab.text(), FILE);
    assert_eq!(lab.updater.current(&web()).await.unwrap(), "nginx:1.25.3");
}

#[tokio::test]
async fn a_change_stopped_halfway_is_neither_version_and_can_be_put_back() {
    // The file was written, and the service not brought up yet.
    let short = NEW.trim_start_matches("docker.io/library/");
    let half = lab(
        "halfway",
        &FILE.replace("nginx:1.25.3\n", &format!("{short}\n")),
        "nginx:1.25.3",
    )
    .await;
    let current = half.updater.current(&web()).await.unwrap();
    assert!(
        !ImageRef::same(&current, NEW) && !ImageRef::same(&current, "nginx:1.25.3"),
        "{current}"
    );
    half.updater.apply(&web(), "nginx:1.25.3").await.unwrap();
    assert_eq!(half.text(), FILE);
    // The file was put back, and its container is gone.
    let gone = lab("gone", FILE, "nginx:1.25.3").await;
    gone.world.containers.lock().unwrap().clear();
    let current = gone.updater.current(&web()).await.unwrap();
    assert_eq!(current, "nothing (its file says nginx:1.25.3)");
    assert!(gone.updater.health(&web()).await.is_err());
    gone.updater.apply(&web(), "nginx:1.25.3").await.unwrap();
    assert_eq!(gone.updater.current(&web()).await.unwrap(), "nginx:1.25.3");
}

#[tokio::test]
async fn what_it_cannot_change_safely_is_refused_and_untouched() {
    let refused = |name: &'static str, text: String, says: &'static str| async move {
        let lab = lab(name, &text, "nginx:1.25.3").await;
        let error = lab
            .updater
            .apply(&web(), NEW)
            .await
            .unwrap_err()
            .to_string();
        assert!(error.contains(says), "{name}: {error}");
        assert_eq!(lab.text(), text, "{name}");
        assert_eq!(lab.ups(), 0, "{name}");
    };
    refused(
        "variable",
        "services:\n  web:\n    image: $IMAGE\n".into(),
        "comes from a variable",
    )
    .await;
    // The one place with the text is not what the service reads.
    refused(
        "comment",
        "services:\n  web:\n    # was nginx:1.25.3\n    image: $IMAGE\n".into(),
        "would not change the image of web alone",
    )
    .await;
    refused(
        "twice",
        format!("{FILE}  old:\n    image: nginx:1.25.3\n"),
        "in 2 places",
    )
    .await;
    refused(
        "built",
        format!("{FILE}  web:\n    build: .\n"),
        "is built from its files",
    )
    .await;
    refused(
        "missing",
        "services:\n  api:\n    image: nginx:1.25.3\n".into(),
        "no service web",
    )
    .await;
}

#[tokio::test]
async fn files_that_do_not_say_what_runs_and_this_servers_own_container_are_refused() {
    let edited = lab("hash", FILE, "nginx:1.25.3").await;
    edited.world.containers.lock().unwrap()[0].1["Config"]["Labels"]
        ["com.docker.compose.config-hash"] = json!("another");
    let error = edited
        .updater
        .apply(&web(), NEW)
        .await
        .unwrap_err()
        .to_string();
    assert!(error.contains("do not say what web runs"), "{error}");
    let mut own = lab("own", FILE, "nginx:1.25.3").await;
    own.updater.container = Some("web1".into());
    let error = own
        .updater
        .apply(&web(), NEW)
        .await
        .unwrap_err()
        .to_string();
    assert!(error.contains("this server runs in"), "{error}");
    assert_eq!((edited.text(), own.text()), (FILE.into(), FILE.into()));
    assert_eq!(edited.ups() + own.ups(), 0);
    let other: ItemRef = "image:nas/other/web".parse().unwrap();
    assert!(!own.updater.handles(&other) && own.updater.apply(&other, NEW).await.is_err());
}

#[test]
fn a_file_somebody_changed_meanwhile_is_left() {
    let path =
        std::env::temp_dir().join(format!("paapeos-compose-meanwhile-{}", std::process::id()));
    std::fs::write(&path, "somebody's").unwrap();
    let edit = Edit {
        path: &path,
        before: "before",
        after: "after".into(),
    };
    let error = edit
        .undone(ProviderError::Invalid("it failed".into()))
        .to_string();
    assert!(
        error.contains("it failed") && error.contains("changed meanwhile"),
        "{error}"
    );
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "somebody's");
    std::fs::remove_file(&path).unwrap();
}
