//! Whether the lab is ready for an update, from the providers that exist:
//! no critical alert firing, and every other workload of the item's scope
//! rolled out. paapeOS's own parts: the server and its agents.

use super::{refused, LabHealth};
use paapeos_core::access::Level;
use paapeos_core::model::{AuditOutcome, Principal};
use paapeos_core::ports::{ProviderResult, Providers};
use paapeos_core::service::Capability;
use paapeos_core::updates::run::Run;
use paapeos_core::updates::view::{Overview, Refusal, RefusalKind, Scan};
use paapeos_core::updates::{Installed, InstalledItem, Inventory, ItemKind, ItemRef};
use std::time::Duration;

/// The lab's health as the providers tell it.
pub struct ProvidersLab {
    providers: Providers,
    limit: Duration,
}

impl ProvidersLab {
    /// Over `providers`, each asked within `limit`.
    #[must_use]
    pub fn new(providers: Providers, limit: Duration) -> ProvidersLab {
        ProvidersLab { providers, limit }
    }
}

#[paapeos_core::async_trait]
impl LabHealth for ProvidersLab {
    async fn trouble(&self, item: &ItemRef) -> Option<String> {
        for source in &self.providers.alerts {
            match tokio::time::timeout(self.limit, source.alerts()).await {
                Ok(Ok(alerts)) => {
                    if let Some(alert) = alerts
                        .iter()
                        .find(|a| a.severity.eq_ignore_ascii_case("critical"))
                    {
                        return Some(format!("the critical alert {} is firing", alert.name));
                    }
                }
                _ => return Some(format!("the alerts of {} cannot be read", source.source)),
            }
        }
        if item.kind == ItemKind::Image {
            for source in self
                .providers
                .cluster
                .iter()
                .filter(|s| s.source == item.source)
            {
                match tokio::time::timeout(self.limit, source.workloads()).await {
                    Ok(Ok(workloads)) => {
                        if let Some(sick) = workloads.iter().find(|w| {
                            w.scope == item.scope && w.name != item.name && !w.rolled_out()
                        }) {
                            return Some(format!(
                                "{}/{} is not healthy ({} of {} ready)",
                                sick.scope, sick.name, sick.ready, sick.desired
                            ));
                        }
                    }
                    _ => return Some(format!("the workloads of {} cannot be read", item.source)),
                }
            }
        }
        None
    }
}

/// paapeOS itself: this server's version.
pub struct ServerInventory {
    version: String,
}

impl ServerInventory {
    /// The server running `version`.
    #[must_use]
    pub fn new(version: &str) -> ServerInventory {
        ServerInventory {
            version: version.to_string(),
        }
    }
}

#[paapeos_core::async_trait]
impl Inventory for ServerInventory {
    async fn installed(&self) -> ProviderResult<Vec<InstalledItem>> {
        Ok(vec![InstalledItem {
            item: ItemRef::new(ItemKind::Paapeos, "paapeos", "server", "paaped", None),
            installed: Installed::Paapeos {
                version: self.version.clone(),
            },
            traits: paapeos_core::updates::Traits::default(),
            health: None,
        }])
    }
}

impl crate::Service {
    /// Whether this caller gets as far as `level` with `item` (ADR 49): an
    /// image is what the service that reports it holds.
    fn grants_item(&self, item: &ItemRef, level: Level) -> bool {
        item.kind != ItemKind::Image || self.grants(&item.source, Some(Capability::Cluster), level)
    }

    /// `scan` without the items and the sources hidden from this caller, and
    /// with nothing to apply where they are not granted to.
    pub(crate) fn cut_scan(&self, mut scan: Scan) -> Scan {
        scan.items
            .retain(|status| self.grants_item(&status.installed.item, Level::Read));
        for status in &mut scan.items {
            status.appliable &= self.grants_item(&status.installed.item, Level::Operate);
        }
        scan.sources.retain(|source| {
            source
                .name
                .strip_prefix("inventory:")
                .is_none_or(|id| self.grants(id, Some(Capability::Cluster), Level::Read))
        });
        scan
    }

    /// `overview`, cut the same way.
    pub(crate) fn cut_overview(&self, mut overview: Overview) -> Overview {
        overview.scan = overview.scan.map(|scan| self.cut_scan(scan));
        overview.running = overview
            .running
            .filter(|run| self.grants_item(&run.item, Level::Read));
        // The reason names the item that failed.
        overview.stopped = overview.stopped.map(|reason| {
            let hidden = reason
                .split_whitespace()
                .filter_map(|word| word.trim_end_matches(':').parse::<ItemRef>().ok())
                .any(|item| !self.grants_item(&item, Level::Read));
            if hidden {
                "an update of something you are not shown failed".to_string()
            } else {
                reason
            }
        });
        overview
    }

    /// Where updates stand; off when `[updates]` is.
    ///
    /// # Errors
    ///
    /// When the state store cannot be read.
    pub async fn updates_overview(&self) -> Result<Overview, Refusal> {
        match self.updates() {
            Some(updates) => Ok(self.cut_overview(updates.overview().await?)),
            None => Ok(Overview::default()),
        }
    }

    /// The runs this caller may see, newest first, at most `limit`; only
    /// `item`'s when given. None while updates are off.
    ///
    /// # Errors
    ///
    /// When the state store cannot be read.
    pub async fn updates_runs(
        &self,
        item: Option<&ItemRef>,
        limit: usize,
    ) -> Result<Vec<Run>, Refusal> {
        let Some(updates) = self.updates() else {
            return Ok(Vec::new());
        };
        // Only a view leaves some out, and then the next ones count.
        let read = if self.view.is_some() {
            usize::MAX
        } else {
            limit
        };
        let mut runs = updates.runs(item, read).await?;
        runs.retain(|run| self.grants_item(&run.item, Level::Read));
        runs.truncate(limit);
        Ok(runs)
    }

    /// Refuses the change `action` of an item this caller is not granted to
    /// operate, admitted and audited as the change itself would be.
    ///
    /// # Errors
    ///
    /// The refusal: the one of an item that does not exist when it is hidden.
    pub(crate) async fn may_update(
        &self,
        actor: &Principal,
        action: &str,
        item: &ItemRef,
    ) -> Result<(), Refusal> {
        if self.grants_item(item, Level::Operate) {
            return Ok(());
        }
        let refusal = if self.grants_item(item, Level::Read) {
            refused(
                RefusalKind::Forbidden,
                "you are granted to see this, not to update it",
            )
        } else {
            super::no_item(item)
        };
        if let Some(updates) = self.updates() {
            let target = item.to_string();
            updates.operator(actor, action, &target, false).await?;
            let outcome = AuditOutcome::Refused(refusal.message.clone());
            updates
                .record(&actor.name, action, &target, outcome)
                .await?;
        }
        Err(refusal)
    }

    /// The updates screen, for `tx.caller`.
    pub async fn updates_screen(
        &self,
        tx: &crate::screens::Texts<'_>,
    ) -> paapeos_core::presentation::ui::Screen {
        crate::screens::updates::updates(tx, &self.updates_overview().await)
    }

    /// One item of updates as a screen; `None` when `item` is no item
    /// reference.
    pub async fn updates_item_screen(
        &self,
        item: &str,
        tx: &crate::screens::Texts<'_>,
    ) -> Option<paapeos_core::presentation::ui::Screen> {
        let item: ItemRef = item.parse().ok()?;
        let Some(updates) = self.updates() else {
            return Some(crate::screens::updates::item(
                tx,
                &Err(refused(RefusalKind::Disabled, "updates are off")),
                &[],
                false,
            ));
        };
        let status = if self.grants_item(&item, Level::Read) {
            updates.item(&item).await.map(|mut status| {
                status.appliable &= self.grants_item(&item, Level::Operate);
                status
            })
        } else {
            Err(super::no_item(&item))
        };
        let runs = self.updates_runs(Some(&item), 20).await.unwrap_or_default();
        Some(crate::screens::updates::item(
            tx,
            &status,
            &runs,
            updates.settings().apply,
        ))
    }
}

/// The packages machines of the pool reported: one item per machine whose
/// agent read its package database.
pub struct PoolPackages {
    pool: std::sync::Arc<crate::pool::Pool>,
}

impl PoolPackages {
    /// Over `pool`.
    #[must_use]
    pub fn new(pool: std::sync::Arc<crate::pool::Pool>) -> PoolPackages {
        PoolPackages { pool }
    }
}

#[paapeos_core::async_trait]
impl Inventory for PoolPackages {
    async fn installed(&self) -> ProviderResult<Vec<InstalledItem>> {
        let list = self.pool.machines().await.map_err(|error| {
            paapeos_core::ports::ProviderError::Unreachable(format!("the pool: {error}"))
        })?;
        let mut items = Vec::new();
        for view in list.machines {
            let machine = view.machine;
            let Some(report) = self.pool.package_report(machine.id).await else {
                continue;
            };
            items.push(InstalledItem {
                item: ItemRef::new(ItemKind::Packages, "pool", "machines", &machine.name, None),
                installed: Installed::Packages(report),
                traits: paapeos_core::updates::Traits {
                    stateful: true,
                    database: false,
                    exposed: None,
                    caution: None,
                },
                health: None,
            });
        }
        Ok(items)
    }
}
