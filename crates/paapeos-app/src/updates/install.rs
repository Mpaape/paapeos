//! Apps from an index (ADR 59): the indexes a person adds, installing an
//! app one of them lists, and [`AppUpdater`], which moves an app to the
//! version its own index offers. A manifest is used only once its bytes are
//! the ones the index gives and it is the app and the version it lists.

use super::indexes::{AddedIndex, Looked, Offered, LOOKS_PREFIX};
use super::lab::item_of;
use super::{actions, refused, unavailable, Looks, Updates, ACTOR};
use crate::apps::{AppError, Apps, IndexedInstall};
use paapeos_core::api::apps::{AppRefusalKind, Installed as InstalledNow};
use paapeos_core::apps::{InstalledApp, Manifest, Origin};
use paapeos_core::model::{Principal, Role};
use paapeos_core::ports::{ProviderError, ProviderResult};
use paapeos_core::updates::index::{
    is_index_address, read_exact, EntryKind, Fit, BY_HAND, PROJECT,
};
use paapeos_core::updates::view::{Refusal, RefusalKind};
use paapeos_core::updates::{
    FileAt, IndexFailure, IndexPlace, Indexes, Installed, ItemHealth, ItemKind, ItemRef, ReadIndex,
    Updater,
};
use std::sync::Arc;
use std::time::Duration;

/// Most indexes a person may add.
const ADDED_MAX: usize = 32;
/// How long an answer waits for the scan that shows what it changed: less
/// than a client waits, or it would report as failed what was done, and an
/// app's secret, answered once, would be lost.
const SHOWN_WITHIN: Duration = Duration::from_secs(3);

/// Which app to install from which index.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IndexInstall {
    /// The index's id.
    pub index: String,
    /// The entry's key: the app's id.
    pub key: String,
    /// The address an `http` app runs at.
    pub endpoint: Option<String>,
    /// For a `native` app: the id of the `[[services]]` entry it talks to.
    pub service: Option<String>,
}

fn not_taken(failure: IndexFailure) -> Refusal {
    let kind = match failure {
        IndexFailure::Unreachable(_) => RefusalKind::Unavailable,
        _ => RefusalKind::Invalid,
    };
    refused(kind, failure.to_string())
}

fn app_refusal(error: AppError) -> Refusal {
    let kind = match &error {
        AppError::Unavailable(_) => RefusalKind::Unavailable,
        AppError::Refused(refusal) => match refusal.kind {
            AppRefusalKind::Forbidden => RefusalKind::Forbidden,
            AppRefusalKind::NotFound => RefusalKind::NotFound,
            AppRefusalKind::TooMany => RefusalKind::TooMany,
            AppRefusalKind::Invalid | AppRefusalKind::HostNotAllowed => RefusalKind::Invalid,
            AppRefusalKind::Unreachable => RefusalKind::Unavailable,
            _ => RefusalKind::Conflict,
        },
    };
    refused(kind, error.to_string())
}

/// Whether `offered` is an app that works with this server, and if not why.
fn installable(offered: &Offered, looks: &Looks) -> Result<(), Refusal> {
    let entry = &offered.entry;
    let named = format!("{} {}", entry.key, entry.version);
    if entry.kind != EntryKind::App {
        return Err(refused(
            RefusalKind::Invalid,
            format!("{named} is a program, not an app"),
        ));
    }
    let needs = match offered.fit {
        Fit::Fits => return Ok(()),
        Fit::ServerTooOld => format!("{} or newer", entry.server.min),
        Fit::ServerTooNew => match &entry.server.before {
            Some(before) => format!("older than {before}"),
            None => "of another version".to_string(),
        },
    };
    let runs = looks
        .server()
        .map_or_else(String::new, |server| format!(", and this one is {server}"));
    Err(refused(
        RefusalKind::Conflict,
        format!("{named} is held back: it works with paapeOS {needs}{runs}"),
    ))
}

/// The manifest of the app `offered`, read now: the bytes the index gives,
/// of the app and the version it lists.
async fn manifest_of(
    indexes: &dyn Indexes,
    looks: &Looks,
    offered: &Offered,
) -> Result<Manifest, Refusal> {
    installable(offered, looks)?;
    let entry = &offered.entry;
    let invalid = |message: String| refused(RefusalKind::Invalid, message);
    let file = entry
        .file("any")
        .ok_or_else(|| invalid(format!("the index gives no manifest of {}", entry.key)))?;
    let bytes = indexes
        .bytes(&FileAt::from(file))
        .await
        .map_err(not_taken)?;
    let manifest = std::str::from_utf8(&bytes)
        .map_err(|_| invalid(format!("the manifest of {} is not text", entry.key)))
        .and_then(|text| {
            Manifest::from_toml(text)
                .map_err(|error| invalid(format!("the manifest of {}: {error}", entry.key)))
        })?;
    let app = &manifest.app;
    if app.id.as_str() != entry.key || app.version != entry.version {
        return Err(invalid(format!(
            "the index lists {} {}, and the manifest it gives is of {} {}",
            entry.key, entry.version, app.id, app.version
        )));
    }
    Ok(manifest)
}

fn origin_of(offered: &Offered) -> Origin {
    Origin {
        index: offered.index.clone(),
        address: offered.address.clone(),
        digest: offered.entry.digest(),
    }
}

impl Updates {
    fn indexes(&self) -> Result<&Arc<dyn Indexes>, Refusal> {
        self.adapters.indexes.as_ref().ok_or_else(|| {
            refused(
                RefusalKind::Unavailable,
                "nothing here reads indexes".to_string(),
            )
        })
    }

    /// Scans, without looking at the indexes before their time, so that
    /// what was just changed shows at once. A scan that takes long goes on
    /// after the answer. What was changed stands if it fails: the next scan
    /// shows it.
    pub(super) async fn show_the_change(self: &Arc<Self>) {
        let this = self.clone();
        let scan = tokio::spawn(async move {
            if let Err(error) = this.scan_all(false).await {
                tracing::warn!(%error, "[updates]: the scan after a change failed");
            }
        });
        let _ = tokio::time::timeout(SHOWN_WITHIN, scan).await;
    }

    /// Whether anything of the last scan came from the index `id`.
    async fn has_items_of(&self, id: &str) -> bool {
        let scan = self.last_scan().await.ok().flatten();
        scan.is_some_and(|scan| {
            scan.items
                .iter()
                .filter_map(|status| status.installed.installed.origin())
                .any(|(index, _)| index == id)
        })
    }

    /// Adds somebody else's index, by its address, and answers what it
    /// says. It is read now, and kept only when it can be.
    ///
    /// # Errors
    ///
    /// A [`Refusal`]: not an operator, off, an index that cannot be read,
    /// or one whose id another index has here already.
    pub async fn index_add(
        self: &Arc<Self>,
        principal: &Principal,
        address: &str,
    ) -> Result<ReadIndex, Refusal> {
        let address = address.trim();
        // What is not such an address may hold a password.
        let target = if is_index_address(address) {
            super::told_address("", address, true)
        } else {
            "an address no index may have".to_string()
        };
        let read = self
            .audited(principal, actions::INDEX_ADD, &target, false, async {
                if !is_index_address(address) {
                    return Err(refused(
                        RefusalKind::Invalid,
                        "an index is read from an https address (http only to the server's own machine) without credentials",
                    ));
                }
                let _guard = self.look_lock.lock().await;
                let place = IndexPlace::Other {
                    address: address.to_string(),
                };
                let read = self.indexes()?.read(&place).await.map_err(not_taken)?;
                let id = read.index.id.as_str();
                if id == PROJECT || id == BY_HAND {
                    return Err(refused(
                        RefusalKind::Invalid,
                        format!("an index somebody else publishes cannot have the id {id}"),
                    ));
                }
                let places = self.places().await?;
                if let Some(known) = places.iter().find(|known| known.id == id) {
                    return Err(refused(
                        RefusalKind::Conflict,
                        if known.place == place {
                            format!("the index {id} is here already")
                        } else {
                            format!("the index {id} is here already, at another address: remove that one first")
                        },
                    ));
                }
                if places.iter().filter(|known| known.added).count() >= ADDED_MAX {
                    return Err(refused(
                        RefusalKind::Conflict,
                        format!("{ADDED_MAX} indexes were added already: remove one first"),
                    ));
                }
                let looked = Looked {
                    place,
                    at: self.clock.now_unix(),
                    read: Some(read.clone()),
                    error: None,
                };
                self.write(&format!("{LOOKS_PREFIX}{id}"), &looked).await?;
                let added = AddedIndex {
                    id: id.to_string(),
                    address: address.to_string(),
                };
                self.change_meta(|meta| meta.indexes.push(added)).await?;
                Ok(read)
            })
            .await?;
        // An app installed from it before, when it had been removed.
        if self.has_items_of(&read.index.id).await {
            self.show_the_change().await;
        }
        Ok(read)
    }

    /// Forgets an index a person added. What was installed from it stays,
    /// and is offered nothing until the same index is added again.
    ///
    /// # Errors
    ///
    /// A [`Refusal`]: not an operator, off, no such index, or one the
    /// configuration names.
    pub async fn index_remove(
        self: &Arc<Self>,
        principal: &Principal,
        id: &str,
    ) -> Result<(), Refusal> {
        self.audited(principal, actions::INDEX_REMOVE, id, false, async {
            let _guard = self.look_lock.lock().await;
            let removed = self
                .change_meta(|meta| {
                    let before = meta.indexes.len();
                    meta.indexes.retain(|index| index.id != id);
                    meta.indexes.len() != before
                })
                .await?;
            let left = self.places().await?.iter().any(|place| place.id == id);
            match (removed, left) {
                (true, true) => Ok(()),
                (true, false) => self
                    .state
                    .delete(&format!("{LOOKS_PREFIX}{id}"))
                    .await
                    .map_err(|error| unavailable("the state store", error)),
                (false, true) => Err(refused(
                    RefusalKind::Conflict,
                    format!("the index {id} is in the configuration file: take it out there"),
                )),
                (false, false) => Err(refused(
                    RefusalKind::NotFound,
                    format!("no index {id:?} was added here"),
                )),
            }
        })
        .await?;
        if self.has_items_of(id).await {
            self.show_the_change().await;
        }
        Ok(())
    }

    /// Installs the app `request` names, as its index offers it now, and
    /// answers it with its secret. It is granted nothing.
    ///
    /// # Errors
    ///
    /// A [`Refusal`]: not an operator, off, no such entry, a program, one
    /// this server's version holds back, a manifest that is not the one the
    /// index lists, or what [`Apps::install`] refuses.
    pub async fn install(
        self: &Arc<Self>,
        principal: &Principal,
        apps: &Apps,
        request: IndexInstall,
    ) -> Result<InstalledNow, Refusal> {
        let target = format!("{} from the index {}", request.key, request.index);
        let installed = self
            .audited(principal, actions::INSTALL, &target, false, async {
                let offered = self.looks.offered(&request.index, &request.key).await?;
                let indexes = self.indexes()?;
                let install = IndexedInstall {
                    manifest: manifest_of(indexes.as_ref(), &self.looks, &offered).await?,
                    origin: origin_of(&offered),
                    endpoint: request.endpoint,
                    service: request.service,
                    disabled: false,
                };
                apps.install_indexed(principal, install)
                    .await
                    .map_err(app_refusal)
            })
            .await?;
        self.show_the_change().await;
        Ok(installed)
    }
}

/// Updates the installed apps that came from an index, each only from its
/// own.
pub struct AppUpdater {
    apps: Arc<Apps>,
    looks: Looks,
    indexes: Arc<dyn Indexes>,
}

impl AppUpdater {
    /// Over the installed `apps`, what the `looks` found and the port that
    /// reads the files `indexes` list.
    #[must_use]
    pub fn new(apps: Arc<Apps>, looks: Looks, indexes: Arc<dyn Indexes>) -> AppUpdater {
        AppUpdater {
            apps,
            looks,
            indexes,
        }
    }

    /// The app that is `item`, and what is installed of it.
    async fn app(&self, item: &ItemRef) -> ProviderResult<(InstalledApp, String)> {
        let apps = self
            .apps
            .every()
            .await
            .map_err(|error| ProviderError::Unreachable(format!("the apps: {error}")))?;
        apps.into_iter()
            .find_map(|app| {
                let known = item_of(&app);
                match known.installed {
                    Installed::App { exact, .. } if known.item == *item => Some((app, exact)),
                    _ => None,
                }
            })
            .ok_or_else(|| ProviderError::NotFound(format!("{item} is not installed")))
    }

    async fn update(&self, app: &InstalledApp, target: &str) -> Result<(), Refusal> {
        let conflict = |message: &str| refused(RefusalKind::Conflict, message);
        let id = app.id().as_str();
        let origin = app
            .origin
            .as_ref()
            .ok_or_else(|| conflict("it was installed by hand: no index updates it"))?;
        let (_, version, _) = read_exact(target)
            .ok_or_else(|| refused(RefusalKind::Invalid, "it is not a version of an index"))?;
        if version < app.manifest.app.version {
            return Err(conflict(NOT_BACK));
        }
        let offered = self.looks.offered(&origin.index, id).await?;
        if offered.address != origin.address {
            return Err(conflict("its index is now at another address"));
        }
        if offered.entry.exact() != target {
            return Err(conflict(
                "the index no longer offers this version: look again",
            ));
        }
        let manifest = manifest_of(self.indexes.as_ref(), &self.looks, &offered).await?;
        // The run says who asked for it.
        let engine = Principal {
            name: ACTOR.to_string(),
            role: Role::Operator,
        };
        self.apps
            .update_indexed(&engine, id, manifest, origin_of(&offered))
            .await
            .map(|_| ())
            .map_err(app_refusal)
    }
}

/// Why an app does not go back to an earlier version.
const NOT_BACK: &str = "an app is not put back to an earlier version here: every manifest it had is kept with it, for a person to remove the app and install one by hand";

#[paapeos_core::async_trait]
impl Updater for AppUpdater {
    fn handles(&self, item: &ItemRef) -> bool {
        item.kind == ItemKind::App
    }

    async fn current(&self, item: &ItemRef) -> ProviderResult<String> {
        Ok(self.app(item).await?.1)
    }

    async fn apply(&self, item: &ItemRef, target: &str) -> ProviderResult<()> {
        let (app, _) = self.app(item).await?;
        self.update(&app, target)
            .await
            .map_err(|refusal| match refusal.kind {
                RefusalKind::Unavailable => ProviderError::Unreachable(refusal.message),
                _ => ProviderError::Invalid(refusal.message),
            })
    }

    /// An app that is installed is whole: its manifest was replaced at once
    /// or not at all.
    async fn health(&self, item: &ItemRef) -> ProviderResult<ItemHealth> {
        self.app(item).await?;
        Ok(ItemHealth {
            ready: 1,
            desired: 1,
            rolled_out: true,
            failing: false,
            restarts: 0,
        })
    }

    fn settles(&self) -> bool {
        false
    }

    fn never_returns(&self) -> Option<&'static str> {
        Some(NOT_BACK)
    }
}
