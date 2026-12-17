//! Whether the lab is ready for an update, from the providers that exist:
//! no critical alert firing, and every other workload of the item's scope
//! rolled out. paapeOS's own parts: the server and its agents.

use super::LabHealth;
use paapeos_core::ports::{ProviderResult, Providers};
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
    /// Where updates stand; off when `[updates]` is.
    ///
    /// # Errors
    ///
    /// When the state store cannot be read.
    pub async fn updates_overview(
        &self,
    ) -> Result<paapeos_core::updates::view::Overview, paapeos_core::updates::view::Refusal> {
        match self.updates() {
            Some(updates) => updates.overview().await,
            None => Ok(paapeos_core::updates::view::Overview::default()),
        }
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
                &Err(super::refused(
                    paapeos_core::updates::view::RefusalKind::Disabled,
                    "updates are off",
                )),
                &[],
                false,
            ));
        };
        let status = updates.item(&item).await;
        let runs = updates.runs(Some(&item), 20).await.unwrap_or_default();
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
