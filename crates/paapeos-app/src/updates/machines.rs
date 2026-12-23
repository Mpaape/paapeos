//! The security packages of the pool's machines (ADR 56): a run drains a
//! machine, waits for what runs on it, asks its agent, and watches until it
//! is back online with nothing security pending. Packages cannot be put
//! back, and nothing here says so.

use crate::pool::{Pool, PoolError};
use paapeos_core::api::pool::MachineView;
use paapeos_core::pool::{Connectivity, MaintenanceState};
use paapeos_core::ports::{ProviderError, ProviderResult};
use paapeos_core::updates::packages::{PackageReport, NOTHING_WAITS};
use paapeos_core::updates::{ItemHealth, ItemKind, ItemRef, Updater};
use std::sync::Arc;
use std::time::Duration;

/// How long a machine's attempts may take to end before a run gives up, and
/// how long its package manager then has: small computers are slow.
const AN_HOUR: Duration = Duration::from_secs(60 * 60);

fn unreachable(error: PoolError) -> ProviderError {
    ProviderError::Unreachable(format!("the pool: {error}"))
}

/// What a machine that is being emptied, and was not asked yet, runs, as far
/// as its run goes: neither what it ran nor what it is to become, whatever a
/// person did to it meanwhile.
const NOT_ASKED: &str = "not asked for its security updates yet";

/// What `report` still says against a run that ended: security updates
/// pending, or nobody knows. Nothing when nothing waits.
fn left(report: Option<&PackageReport>) -> Option<String> {
    let report = report?;
    match report.pending.iter().filter(|p| p.security).count() {
        0 if report.pending_unknown => {
            Some("the package manager could not say what still waits".into())
        }
        0 => None,
        waiting => Some(format!("security updates still wait: {waiting}")),
    }
}

/// Installs the security updates of machines whose administrator allows it.
pub struct MachineUpdater {
    pool: Arc<Pool>,
    poll: Duration,
    patience: Duration,
}

impl MachineUpdater {
    /// Over `pool`, which must keep package reports.
    #[must_use]
    pub fn new(pool: Arc<Pool>) -> MachineUpdater {
        MachineUpdater {
            pool,
            poll: Duration::from_secs(3),
            patience: AN_HOUR,
        }
    }

    /// Looks this often whether a drained machine is idle, and gives up
    /// after `patience` (3 seconds and an hour by default).
    #[must_use]
    pub fn with_patience(mut self, poll: Duration, patience: Duration) -> MachineUpdater {
        self.poll = poll;
        self.patience = patience;
        self
    }

    async fn machine(&self, item: &ItemRef) -> ProviderResult<MachineView> {
        let list = self.pool.machines().await.map_err(unreachable)?;
        list.machines
            .into_iter()
            .find(|view| view.machine.name == item.name)
            .ok_or_else(|| ProviderError::NotFound(format!("no machine {} in the pool", item.name)))
    }
}

#[paapeos_core::async_trait]
impl Updater for MachineUpdater {
    fn handles(&self, item: &ItemRef) -> bool {
        item.kind == ItemKind::Packages && item.source == "pool"
    }

    /// Once the machine was asked, what it is asked to become: a server that
    /// starts again then watches the run instead of taking it for undone.
    /// Before that nothing was changed, and the run is to end.
    async fn current(&self, item: &ItemRef) -> ProviderResult<String> {
        let id = self.machine(item).await?.machine.id;
        let ask = self.pool.maintenance(id).await.map_err(unreachable)?;
        if let Some(ask) = ask {
            let now = if ask.asked { NOTHING_WAITS } else { NOT_ASKED };
            return Ok(now.to_string());
        }
        match self.pool.package_report(id).await {
            Some(report) => Ok(report.runs().to_string()),
            None => Err(ProviderError::Invalid(
                "it has not reported its packages".into(),
            )),
        }
    }

    async fn apply(&self, item: &ItemRef, _target: &str) -> ProviderResult<()> {
        let machine = self.machine(item).await?.machine;
        self.pool
            .begin_maintenance(&machine)
            .await
            .map_err(unreachable)?;
        let began = tokio::time::Instant::now();
        while !self.pool.is_idle(machine.id).await.map_err(unreachable)? {
            if began.elapsed() >= self.patience {
                return Err(ProviderError::Invalid(format!(
                    "work still runs on it after {} minutes",
                    self.patience.as_secs() / 60
                )));
            }
            tokio::time::sleep(self.poll).await;
        }
        self.pool
            .ask_maintenance(machine.id)
            .await
            .map_err(unreachable)
    }

    async fn health(&self, item: &ItemRef) -> ProviderResult<ItemHealth> {
        let view = self.machine(item).await?;
        let id = view.machine.id;
        let ask = self.pool.maintenance(id).await.map_err(unreachable)?;
        let (rolled_out, failing) = match ask {
            Some(ask) => match ask.state {
                MaintenanceState::Failed => (false, true),
                MaintenanceState::Done if ask.reported => {
                    let left = left(self.pool.package_report(id).await.as_ref()).is_some();
                    (!left, left)
                }
                _ => (false, false),
            },
            None => (true, false),
        };
        Ok(ItemHealth {
            ready: u64::from(view.connectivity == Connectivity::Online),
            desired: 1,
            rolled_out,
            failing,
            restarts: 0,
        })
    }

    fn never_returns(&self) -> Option<&'static str> {
        Some("its previous version cannot be put back")
    }

    fn can_restore(&self) -> bool {
        false
    }

    fn takes(&self) -> Duration {
        AN_HOUR
    }

    async fn finish(&self, item: &ItemRef) -> ProviderResult<Option<String>> {
        let view = match self.machine(item).await {
            Ok(view) => view,
            Err(ProviderError::NotFound(why)) => return Ok(Some(why)),
            Err(error) => return Err(error),
        };
        let id = view.machine.id;
        let Some(ask) = self.pool.maintenance(id).await.map_err(unreachable)? else {
            return Ok(None);
        };
        let report = self.pool.package_report(id).await;
        let left = left(report.as_ref());
        let note = match ask.state {
            _ if !ask.asked => None,
            MaintenanceState::Failed => Some(
                ask.detail
                    .unwrap_or_else(|| "the machine did not say why".into()),
            ),
            MaintenanceState::Done if !ask.reported => {
                Some("it has not reported its packages since".into())
            }
            MaintenanceState::Done if left.is_some() => left,
            MaintenanceState::Done => report
                .is_some_and(|report| report.reboot_required)
                .then(|| "restart the machine to finish: paapeOS does not restart it".into()),
            _ if view.connectivity == Connectivity::Online => {
                Some("the machine never said that it ended".into())
            }
            _ => Some("the machine is not online".into()),
        };
        self.pool.end_maintenance(id).await.map_err(unreachable)?;
        Ok(note)
    }
}

#[cfg(test)]
mod tests;
