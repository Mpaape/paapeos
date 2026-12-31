//! The adapters of updates (ADR 34): container registries (through
//! [`crate::oci`]), OSV.dev, CISA's
//! known exploited catalogue, EPSS, the images of Kubernetes clusters, their
//! change and the snapshots of their volumes before it, the images of Docker
//! Compose services and their change, change requests in Forgejo or Gitea,
//! and the packages inside image layers. [`index`] reads the indexes of apps and programs
//! (ADR 59).
//!
//! [`build`] makes them from the configuration: only what `[updates]` turns
//! on, so nothing is called that the operator did not name.

pub mod compose;
pub mod forge;
pub mod index;
pub mod kubernetes;
pub mod layers;
pub mod osv;
pub mod signals;
pub mod snapshots;

use crate::http::HttpSettings;
use paapeos_core::config::ServiceEntry;
use paapeos_core::updates::{
    Advisories, ChangeProposer, ExploitSignals, ImageContents, Inventory, Registry, Snapshots,
    Updater, UpdatesSettings,
};
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

/// The adapters [`build`] made.
#[derive(Default)]
pub struct Built {
    /// What is installed, by service id.
    pub inventories: Vec<(String, Arc<dyn Inventory>)>,
    /// Container registries.
    pub registry: Option<Arc<dyn Registry>>,
    /// The packages inside images.
    pub contents: Option<Arc<dyn ImageContents>>,
    /// Advisories.
    pub advisories: Option<Arc<dyn Advisories>>,
    /// Exploit signals, by name (`kev`, `epss`).
    pub signals: Vec<(String, Arc<dyn ExploitSignals>)>,
    /// What changes images: clusters' and Compose projects'.
    pub updaters: Vec<Arc<dyn Updater>>,
    /// What snapshots clusters' volume claims before a change.
    pub snapshots: Vec<Arc<dyn Snapshots>>,
    /// Code forges, by service id.
    pub proposers: BTreeMap<String, Arc<dyn ChangeProposer>>,
}

/// The adapters of `settings` over the `services` of the registry.
///
/// # Errors
///
/// A sentence naming the setting that is wrong: a cluster, an engine or a
/// forge that is not a service of the right adapter, or a client that cannot be built.
pub fn build(
    settings: &UpdatesSettings,
    services: &[ServiceEntry],
    http: &HttpSettings,
) -> Result<Built, String> {
    let mut built = Built::default();
    if !settings.enabled {
        return Ok(built);
    }
    let find = |id: &str| services.iter().find(|s| s.id == id);
    for service in services.iter().filter(|s| s.adapter == "kubernetes") {
        let api = kubernetes::KubeApi::new(service, None, http)
            .map_err(|e| format!("[updates] cluster {}: {e}", service.id))?;
        built.inventories.push((
            service.id.clone(),
            Arc::new(
                kubernetes::KubernetesImages::new(&service.id, api)
                    .knowing(kubernetes::Myself::detect(settings.self_image.as_deref())),
            ),
        ));
    }
    for service in services.iter().filter(|s| s.adapter == "docker") {
        let docker = compose::engine(service, http)
            .map_err(|e| format!("[updates] engine {}: {e}", service.id))?;
        built.inventories.push((
            service.id.clone(),
            Arc::new(compose::DockerImages::new(
                &service.id,
                docker,
                settings.self_image.as_deref(),
            )),
        ));
    }
    if settings.apply {
        for entry in &settings.compose {
            let service = find(&entry.service)
                .filter(|s| s.adapter == "docker")
                .ok_or_else(|| {
                    format!(
                        "[[updates.compose]] {} is not a [[services]] entry of adapter docker",
                        entry.service
                    )
                })?;
            built.updaters.push(Arc::new(compose::ComposeUpdater::new(
                entry, service, http,
            )?));
        }
        for cluster in &settings.clusters {
            let service = find(&cluster.service)
                .filter(|s| s.adapter == "kubernetes")
                .ok_or_else(|| {
                    format!(
                        "[[updates.clusters]] {} is not a [[services]] entry of adapter kubernetes",
                        cluster.service
                    )
                })?;
            let api = kubernetes::KubeApi::new(service, cluster.token_file.clone(), http)
                .map_err(|e| format!("[[updates.clusters]] {}: {e}", cluster.service))?;
            if cluster.snapshots {
                built
                    .snapshots
                    .push(Arc::new(snapshots::VolumeSnapshots::new(
                        &cluster.service,
                        cluster.namespaces.clone(),
                        cluster.snapshot_class.clone(),
                        api.clone(),
                        // As long as a change is given to become healthy.
                        Duration::from_secs(settings.health_minutes * 60),
                    )));
            }
            built
                .updaters
                .push(Arc::new(kubernetes::KubernetesUpdater::new(
                    &cluster.service,
                    cluster.namespaces.clone(),
                    api,
                )));
        }
        for managed in &settings.managed {
            if built.proposers.contains_key(&managed.forge) {
                continue;
            }
            let service = find(&managed.forge)
                .filter(|s| s.adapter == "forgejo")
                .ok_or_else(|| {
                    format!(
                        "[[updates.managed]] forge {} is not a [[services]] entry of adapter forgejo",
                        managed.forge
                    )
                })?;
            let url = service
                .url
                .as_deref()
                .ok_or_else(|| format!("[[services]] {} has no url", service.id))?;
            let client = crate::http::client(http, None).map_err(|e| e.to_string())?;
            built.proposers.insert(
                managed.forge.clone(),
                Arc::new(forge::ForgejoProposer::new(
                    client,
                    url,
                    service.token_file.clone(),
                )),
            );
        }
    }
    let timeout = Duration::from_secs(http.timeout_seconds.max(10));
    if settings.sources.registries || settings.sources.image_contents {
        let registry = Arc::new(
            crate::oci::OciRegistry::new(&settings.registries, timeout)
                .map_err(|e| e.to_string())?,
        );
        if settings.sources.image_contents {
            built.contents = Some(Arc::new(layers::LayerReader::new(
                registry.clone(),
                settings.limits.layer_mib,
                settings.limits.image_mib,
            )));
        }
        built.registry = Some(registry);
    }
    let client = || {
        let mut quiet = http.clone();
        quiet.timeout_seconds = quiet.timeout_seconds.max(30);
        crate::http::client(&quiet, None).map_err(|e| e.to_string())
    };
    if settings.sources.osv {
        built.advisories = Some(Arc::new(osv::Osv::new(
            client()?,
            &settings.sources.osv_url,
        )));
    }
    if settings.sources.kev {
        built.signals.push((
            "kev".to_string(),
            Arc::new(signals::Kev::new(client()?, &settings.sources.kev_url)),
        ));
    }
    if settings.sources.epss {
        built.signals.push((
            "epss".to_string(),
            Arc::new(signals::Epss::new(client()?, &settings.sources.epss_url)),
        ));
    }
    Ok(built)
}
