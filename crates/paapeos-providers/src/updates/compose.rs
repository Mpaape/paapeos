//! Docker Compose for updates: the images of the services an engine runs
//! (an inventory), and, for the projects `[[updates.compose]]` lists, the
//! change of one service's image (an updater).
//!
//! The updater edits the file a person wrote: the exact text of the image,
//! in the one place it is, and nothing else. What the files mean is what
//! `docker compose config` says, before and after the edit; what brings the
//! service up is `docker compose up`. Neither goes through a shell.

use super::forge::occurrences;
use super::kubernetes::is_database;
use crate::docker::{parse_container, Docker};
use crate::http::{self, text};
use paapeos_core::config::ServiceEntry;
use paapeos_core::ports::{ProviderError, ProviderResult};
use paapeos_core::updates::settings::ComposeEntry;
use paapeos_core::updates::{
    Caution, ImageRef, Installed, InstalledItem, Inventory, ItemHealth, ItemKind, ItemRef, Traits,
    Updater,
};
use paapeos_core::workload::Phase;
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio::io::AsyncWriteExt;

/// The label with the hash of the definition a container was made from.
const HASH_LABEL: &str = "com.docker.compose.config-hash";
/// How long reading the files may take.
const READ_LIMIT: Duration = Duration::from_secs(60);
/// How long bringing a service up may take: it downloads the image.
const UP_LIMIT: Duration = Duration::from_secs(30 * 60);
/// Restarts after which a container that restarts is taken for broken.
const CRASHES: u64 = 3;

/// The container this process runs in, by its id, when an engine made it:
/// engines mount `/etc/hostname` from a directory named after it.
fn own_container(mounts: &str) -> Option<&str> {
    mounts
        .lines()
        .map(|line| line.split(' ').collect::<Vec<_>>())
        .find(|fields| fields.get(4) == Some(&"/etc/hostname"))?
        .get(3)?
        .split('/')
        .find(|part| part.len() == 64 && part.bytes().all(|b| b.is_ascii_hexdigit()))
}

fn myself() -> Option<String> {
    let mounts = std::fs::read_to_string("/proc/self/mountinfo").ok()?;
    own_container(&mounts).map(str::to_string)
}

fn is(container: &Value, id: Option<&str>) -> bool {
    id.is_some() && container.get("Id").and_then(Value::as_str) == id
}

/// The image `container` was made to run, as its definition wrote it.
fn image_of(container: &Value) -> Option<String> {
    text(container, "/Config/Image")
}

/// Whether `container` keeps data: a volume or a directory of the machine
/// that it may write to.
fn keeps_data(container: &Value) -> bool {
    container
        .get("Mounts")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .any(|mount| {
            matches!(mount["Type"].as_str(), Some("volume" | "bind")) && mount["RW"] != false
        })
}

/// How the containers of one service are doing. Every one of them is
/// wanted: one that ended, even well, is not ready.
fn health_of(containers: &[Value]) -> ItemHealth {
    let mut health = ItemHealth {
        ready: 0,
        desired: containers.len() as u64,
        rolled_out: true,
        failing: false,
        restarts: 0,
    };
    for container in containers {
        let instance = parse_container(container);
        let status = |at| text(container, at).unwrap_or_default();
        let starting = status("/State/Health/Status") == "starting";
        let crashing = status("/State/Status") == "restarting" && instance.restarts >= CRASHES;
        health.ready += u64::from(instance.ready && !starting);
        health.failing |= instance.phase == Phase::Failed || crashing;
        health.restarts += instance.restarts;
    }
    health.rolled_out = health.ready >= health.desired;
    health
}

/// The images the Compose services of an engine run: an inventory.
pub struct DockerImages {
    source: String,
    docker: Docker,
    container: Option<String>,
    repository: Option<String>,
}

impl DockerImages {
    /// The inventory of the engine `source`; `self_image` is the image
    /// paapeOS is published as, to know its own service by.
    #[must_use]
    pub fn new(source: &str, docker: Docker, self_image: Option<&str>) -> DockerImages {
        DockerImages {
            source: source.to_string(),
            docker,
            container: myself(),
            repository: self_image
                .and_then(|image| image.parse::<ImageRef>().ok())
                .map(|image| format!("{}/{}", image.registry, image.repository)),
        }
    }

    /// The digest `container` runs of `image`, as its registry knows it.
    async fn running(&self, image: &ImageRef, container: &Value) -> ProviderResult<Option<String>> {
        let id = text(container, "/Image").unwrap_or_default();
        let digests: Vec<String> = self
            .docker
            .repo_digests(&id)
            .await?
            .iter()
            .filter_map(|known| known.parse::<ImageRef>().ok())
            .filter(|known| {
                known.registry == image.registry && known.repository == image.repository
            })
            .filter_map(|known| known.digest)
            .collect();
        Ok(match &image.digest {
            Some(pinned) if digests.contains(pinned) => Some(pinned.clone()),
            _ => digests.into_iter().next(),
        })
    }
}

#[paapeos_core::async_trait]
impl Inventory for DockerImages {
    async fn installed(&self) -> ProviderResult<Vec<InstalledItem>> {
        let mut items = Vec::new();
        for ((project, service), containers) in self.docker.services(|_, _| true).await? {
            let item = ItemRef::new(ItemKind::Image, &self.source, project, service, None);
            let Some(container) = containers.first().filter(|_| item.is_valid()) else {
                continue;
            };
            // Made from an image's id, it names no registry.
            let Some(image) = image_of(container)
                .filter(|image| !image.starts_with("sha256:"))
                .and_then(|image| image.parse::<ImageRef>().ok())
            else {
                continue;
            };
            let running = self.running(&image, container).await?;
            let runs_paapeos = containers.iter().any(|c| is(c, self.container.as_deref()))
                || self.repository.as_deref()
                    == Some(&format!("{}/{}", image.registry, image.repository));
            // A job that ended well has nothing to be healthy.
            let ended = containers.iter().all(|c| {
                c.pointer("/State/Status").is_some_and(|s| s == "exited")
                    && parse_container(c).phase == Phase::Stopped
            });
            items.push(InstalledItem {
                item,
                traits: Traits {
                    stateful: containers.iter().any(keeps_data),
                    database: is_database(&image),
                    exposed: None,
                    in_a_file: true,
                    caution: runs_paapeos.then_some(Caution::RunsPaapeos),
                },
                health: (!ended).then(|| health_of(&containers)),
                installed: Installed::Image { image, running },
                product: None,
            });
        }
        Ok(items)
    }
}

/// The `docker` command, told which engine to use.
#[paapeos_core::async_trait]
trait Command: Send + Sync {
    /// What it prints when it is run with `arguments` and reads `input`.
    async fn run(
        &self,
        arguments: &[String],
        input: &str,
        limit: Duration,
    ) -> ProviderResult<String>;
}

struct DockerCommand {
    engine: String,
}

#[paapeos_core::async_trait]
impl Command for DockerCommand {
    async fn run(
        &self,
        arguments: &[String],
        input: &str,
        limit: Duration,
    ) -> ProviderResult<String> {
        let mut command = tokio::process::Command::new("docker");
        command
            .args(arguments)
            .env("DOCKER_HOST", &self.engine)
            // It would win over the engine named here.
            .env_remove("DOCKER_CONTEXT")
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .kill_on_drop(true);
        let ran = async {
            let mut child = command.spawn()?;
            let mut stdin = child.stdin.take();
            let feed = async {
                if let Some(stdin) = &mut stdin {
                    // One that ends without reading says why itself.
                    let _ = stdin.write_all(input.as_bytes()).await;
                }
                drop(stdin);
            };
            futures::join!(feed, child.wait_with_output()).1
        };
        let output = tokio::time::timeout(limit, ran)
            .await
            .map_err(|_| {
                ProviderError::Timeout(format!(
                    "docker compose did not end within {} s",
                    limit.as_secs()
                ))
            })?
            .map_err(|error| {
                ProviderError::Unsupported(match error.kind() {
                    std::io::ErrorKind::NotFound => {
                        "there is no docker command where this server runs".to_string()
                    }
                    _ => format!("the docker command cannot be run: {error}"),
                })
            })?;
        if output.status.success() {
            return Ok(String::from_utf8_lossy(&output.stdout).into_owned());
        }
        // Its last words. Never its output, which holds the environment of
        // the services.
        let said = String::from_utf8_lossy(&output.stderr);
        let lines: Vec<&str> = said.lines().map(str::trim).collect();
        let last = lines[lines.len().saturating_sub(3)..].join(" ");
        Err(ProviderError::Invalid(format!(
            "docker compose: {}",
            last.chars().take(500).collect::<String>()
        )))
    }
}

/// The engine the command of `entry` is given: the one it names, or the
/// address of `service`.
fn engine_of(entry: &ComposeEntry, service: &ServiceEntry) -> Result<String, String> {
    if let Some(engine) = &entry.engine {
        return Ok(engine.clone());
    }
    service
        .url
        .as_deref()
        .filter(|_| service.token_file.is_none())
        .and_then(|url| url::Url::parse(url).ok())
        .filter(|url| url.scheme() == "http" && url.path() == "/")
        .and_then(|url| {
            let port = url.port_or_known_default()?;
            Some(format!("tcp://{}:{port}", url.host_str()?))
        })
        .ok_or_else(|| {
            format!(
                "[[updates.compose]] {}: the docker command cannot use the address of {}: set engine (such as unix:///var/run/docker.sock)",
                entry.project, entry.service
            )
        })
}

/// The files with the one place that holds `old` holding `new`: which file
/// changes, and what it becomes.
fn edited(files: &[(PathBuf, String)], old: &str, new: &str) -> ProviderResult<(usize, String)> {
    let places: Vec<(usize, usize)> = files
        .iter()
        .enumerate()
        .flat_map(|(file, (_, text))| occurrences(text, old).into_iter().map(move |at| (file, at)))
        .collect();
    match places.as_slice() {
        [(file, at)] => {
            let text = &files[*file].1;
            let changed = format!("{}{new}{}", &text[..*at], &text[at + old.len()..]);
            Ok((*file, changed))
        }
        [] => {
            let variable = files.iter().flat_map(|(_, text)| text.lines()).any(|line| {
                let line = line.trim_start();
                line.starts_with("image:") && line.contains('$')
            });
            Err(ProviderError::Invalid(if variable {
                format!("no file has the text {old}, and an image there comes from a variable: change the variable by hand")
            } else {
                format!("no file of [[updates.compose]] has the text {old}: change it by hand, or list the file that has it")
            }))
        }
        _ => Err(ProviderError::Invalid(format!(
            "the text {old} is in {} places, and only one may change: change it by hand",
            places.len()
        ))),
    }
}

/// `target` with its registry left out where `old` left it out.
fn written_like(old: &str, target: &str) -> String {
    ["docker.io/library/", "docker.io/"]
        .into_iter()
        .find(|prefix| target.starts_with(prefix) && !old.starts_with("docker.io/"))
        .map_or(target, |prefix| &target[prefix.len()..])
        .to_string()
}

/// Writes `path` whole or not at all, with the owner and permissions it had.
fn write(path: &Path, text: &str) -> std::io::Result<()> {
    use std::io::Write;
    // A link stays one.
    let path = std::fs::canonicalize(path)?;
    let had = std::fs::metadata(&path)?;
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let temporary = path.with_file_name(format!(".{name}.paapeos"));
    let _ = std::fs::remove_file(&temporary);
    let written = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temporary)
        .and_then(|mut file| {
            #[cfg(unix)]
            {
                use std::os::unix::fs::MetadataExt;
                std::os::unix::fs::fchown(&file, Some(had.uid()), Some(had.gid()))?;
            }
            file.set_permissions(had.permissions())?;
            file.write_all(text.as_bytes())?;
            file.sync_all()
        })
        .and_then(|()| std::fs::rename(&temporary, &path));
    if written.is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
    written
}

/// A change made to a file, to take back.
struct Edit<'a> {
    path: &'a Path,
    before: &'a str,
    after: String,
}

impl Edit<'_> {
    /// `error`, once the file is as it was; it says so when it is not.
    fn undone(&self, error: ProviderError) -> ProviderError {
        let path = self.path.display();
        let left = match std::fs::read_to_string(self.path) {
            Ok(now) if now != self.after => format!("{path} was changed meanwhile and is left"),
            Ok(_) => match write(self.path, self.before) {
                Ok(()) => return error,
                Err(why) => format!("{path} could not be put back: {why}"),
            },
            Err(why) => format!("{path} cannot be read to put it back: {why}"),
        };
        ProviderError::Invalid(format!("{error}; {left}"))
    }
}

/// What changes the images of one Compose project, in its files.
pub struct ComposeUpdater {
    source: String,
    project: String,
    files: Vec<PathBuf>,
    docker: Docker,
    command: Box<dyn Command>,
    container: Option<String>,
}

impl ComposeUpdater {
    /// The updater of the project `entry` names, on the engine `service`.
    ///
    /// # Errors
    ///
    /// A sentence naming the entry: the `docker` command cannot use the
    /// service's address and no other is given, or a client cannot be built.
    pub fn new(
        entry: &ComposeEntry,
        service: &ServiceEntry,
        settings: &http::HttpSettings,
    ) -> Result<ComposeUpdater, String> {
        Ok(ComposeUpdater {
            source: entry.service.clone(),
            project: entry.project.clone(),
            files: entry.files.clone(),
            docker: engine(service, settings)
                .map_err(|e| format!("[[updates.compose]] {}: {e}", entry.project))?,
            command: Box::new(DockerCommand {
                engine: engine_of(entry, service)?,
            }),
            container: myself(),
        })
    }

    /// Runs `docker compose` for the project, over its files.
    async fn compose(&self, arguments: &[&str], limit: Duration) -> ProviderResult<String> {
        let files = self.files.iter().map(|file| file.to_string_lossy());
        let files: Vec<String> = files
            .flat_map(|file| ["--file".to_string(), file.into_owned()])
            .collect();
        self.run(&files, arguments, "", limit).await
    }

    async fn run(
        &self,
        files: &[String],
        arguments: &[&str],
        input: &str,
        limit: Duration,
    ) -> ProviderResult<String> {
        let mut all: Vec<String> = ["compose", "--project-name", &self.project, "--profile", "*"]
            .map(str::to_string)
            .to_vec();
        all.extend_from_slice(files);
        all.extend(arguments.iter().map(ToString::to_string));
        self.command.run(&all, input, limit).await
    }

    /// What the files mean now.
    async fn config(&self) -> ProviderResult<Value> {
        let said = self
            .compose(&["config", "--format", "json"], READ_LIMIT)
            .await?;
        // The reason of a parse error may quote the environment.
        serde_json::from_str(&said)
            .map_err(|_| ProviderError::Invalid("docker compose config: not JSON".to_string()))
    }

    /// The service's containers.
    async fn containers(&self, item: &ItemRef) -> ProviderResult<Vec<Value>> {
        if !self.handles(item) || !item.is_valid() {
            return Err(ProviderError::Invalid(format!(
                "{item}: not of a project [[updates.compose]] lists"
            )));
        }
        let mut found = self
            .docker
            .services(|project, service| project == item.scope && service == item.name)
            .await?;
        Ok(found
            .remove(&(item.scope.clone(), item.name.clone()))
            .unwrap_or_default())
    }

    /// Refuses a service whose files say something else than what runs, for
    /// then more than its image would change: they were edited since, others
    /// were used, or this server sees other paths or variables.
    async fn as_brought_up(
        &self,
        item: &ItemRef,
        config: &Value,
        containers: &[Value],
    ) -> ProviderResult<()> {
        // Asked of what the files mean, not of the files: over those,
        // `--hash` leaves the services' `env_file` unread, and answers
        // another hash than the one `up` puts on their containers.
        let directory = self.files.first().and_then(|file| file.parent());
        let directory = directory.unwrap_or(Path::new("/")).to_string_lossy();
        let files = ["--project-directory", &directory, "--file", "-"].map(str::to_string);
        let said = self
            .run(
                &files,
                &["config", "--hash", &item.name],
                &config.to_string(),
                READ_LIMIT,
            )
            .await?;
        let hash = said.lines().find_map(|line| {
            let mut words = line.split_whitespace();
            (words.next() == Some(&item.name)).then(|| words.next())?
        });
        let same = |container: &Value| {
            hash.is_some()
                && container
                    .pointer("/Config/Labels")
                    .and_then(|labels| labels.get(HASH_LABEL))
                    .and_then(Value::as_str)
                    == hash
        };
        if containers.iter().all(same) {
            return Ok(());
        }
        Err(ProviderError::Invalid(format!(
            "the files do not say what {} runs: they were edited since, others were used too, or this server sees them at another path or with other variables. Bring it up with exactly these files, then try again",
            item.name
        )))
    }

    fn read(&self) -> ProviderResult<Vec<(PathBuf, String)>> {
        self.files
            .iter()
            .map(|path| {
                std::fs::read_to_string(path)
                    .map(|text| (path.clone(), text))
                    .map_err(|error| {
                        ProviderError::Invalid(format!(
                            "{} cannot be read: {error}",
                            path.display()
                        ))
                    })
            })
            .collect()
    }
}

/// Writes `new` over `old` in the one place of `files` that has it.
fn change<'a>(files: &'a [(PathBuf, String)], old: &str, new: &str) -> ProviderResult<Edit<'a>> {
    let (file, after) = edited(files, old, new)?;
    let (path, before) = &files[file];
    write(path, &after).map_err(|error| {
        ProviderError::Invalid(format!("{} cannot be written: {error}", path.display()))
    })?;
    Ok(Edit {
        path,
        before,
        after,
    })
}

/// The Docker adapter of a `[[services]]` entry.
pub(super) fn engine(
    service: &ServiceEntry,
    settings: &http::HttpSettings,
) -> ProviderResult<Docker> {
    let url = service
        .url
        .as_deref()
        .ok_or_else(|| ProviderError::Invalid(format!("{} has no url", service.id)))?;
    Docker::from_settings(url, service.token_file.clone(), settings)
}

/// The image `config` gives the service `name`.
fn declared(config: &Value, name: &str) -> ProviderResult<String> {
    let service = config
        .get("services")
        .and_then(|services| services.get(name))
        .ok_or_else(|| ProviderError::NotFound(format!("the files have no service {name}")))?;
    if service.get("build").is_some_and(|build| !build.is_null()) {
        return Err(ProviderError::Unsupported(format!(
            "the image of {name} is built from its files: build it again by hand"
        )));
    }
    text(service, "/image")
        .ok_or_else(|| ProviderError::NotFound(format!("the files give {name} no image")))
}

/// Whether every container runs `image`, and there is one.
fn all_run(containers: &[Value], image: &str) -> bool {
    !containers.is_empty()
        && containers
            .iter()
            .all(|c| image_of(c).is_some_and(|runs| ImageRef::same(&runs, image)))
}

#[paapeos_core::async_trait]
impl Updater for ComposeUpdater {
    fn handles(&self, item: &ItemRef) -> bool {
        item.kind == ItemKind::Image
            && item.source == self.source
            && item.scope == self.project
            && item.part.is_none()
    }

    /// What the files say, when it is what runs. Otherwise both, which is no
    /// image: a change stopped between the two is then neither made nor
    /// never begun, and is put back.
    async fn current(&self, item: &ItemRef) -> ProviderResult<String> {
        let containers = self.containers(item).await?;
        let image = declared(&self.config().await?, &item.name)?;
        if all_run(&containers, &image) {
            return Ok(image);
        }
        let runs = containers
            .iter()
            .filter_map(image_of)
            .find(|runs| !ImageRef::same(runs, &image))
            .unwrap_or_else(|| "nothing".to_string());
        Ok(format!("{runs} (its file says {image})"))
    }

    async fn apply(&self, item: &ItemRef, target: &str) -> ProviderResult<()> {
        let _: ImageRef = target
            .parse()
            .map_err(|e| ProviderError::Invalid(format!("{e}")))?;
        let containers = self.containers(item).await?;
        if containers.iter().any(|c| is(c, self.container.as_deref())) {
            return Err(ProviderError::Unsupported(
                "it is the container this server runs in: the command would end with it, halfway. Update it by hand".to_string(),
            ));
        }
        let config = self.config().await?;
        let old = declared(&config, &item.name)?;
        // Where they differ, a change that stopped halfway is being put
        // back, and there is nothing to compare.
        if all_run(&containers, &old) {
            self.as_brought_up(item, &config, &containers).await?;
        }
        let files = self.read()?;
        let edit = if ImageRef::same(&old, target) {
            None
        } else {
            let new = written_like(&old, target);
            let edit = change(&files, &old, &new)?;
            let mut wanted = config;
            wanted["services"][&item.name]["image"] = Value::from(new);
            match self.config().await {
                Ok(now) if now == wanted => {}
                Ok(_) => {
                    return Err(edit.undone(ProviderError::Invalid(format!(
                        "changing the text {old} would not change the image of {} alone: change it by hand",
                        item.name
                    ))))
                }
                Err(error) => return Err(edit.undone(error)),
            }
            Some(edit)
        };
        let up = ["up", "--detach", "--no-deps", &item.name];
        match self.compose(&up, UP_LIMIT).await {
            Ok(_) => Ok(()),
            Err(error) => Err(match edit {
                Some(edit) => edit.undone(error),
                None => error,
            }),
        }
    }

    async fn health(&self, item: &ItemRef) -> ProviderResult<ItemHealth> {
        let containers = self.containers(item).await?;
        if containers.is_empty() {
            return Err(ProviderError::NotFound(format!("{item}: no container")));
        }
        Ok(health_of(&containers))
    }
}

#[cfg(test)]
mod tests;
