//! The package reports machines' agents send (ADR 34),
//! kept apart from the machines' records: a machine's record is written on
//! every heartbeat and listed by the API, a report can hold thousands of
//! packages. A report is written only when what it says changed.

use super::Pool;
use paapeos_core::pool::MachineId;
use paapeos_core::ports::StateStore;
use paapeos_core::updates::packages::PackageReport;
use std::sync::Arc;

const PREFIX: &str = "pool.packages/";

fn key(machine: MachineId) -> String {
    format!("{PREFIX}{}", machine.0)
}

impl Pool {
    /// Keeps the package reports agents send in `state`. Without it they
    /// are dropped: nothing reads them.
    #[must_use]
    pub fn with_package_reports(mut self, state: Arc<dyn StateStore>) -> Pool {
        self.packages = Some(state);
        self
    }

    /// Keeps `report` for `machine`, when reports are kept and it says
    /// something new. A failure to keep it never fails the agent's call.
    pub(super) async fn keep_packages(&self, machine: MachineId, report: Option<PackageReport>) {
        let (Some(state), Some(mut report)) = (&self.packages, report) else {
            return;
        };
        if report.at == 0 {
            report.at = self.now();
        }
        let key = key(machine);
        if let Ok(Some(bytes)) = state.get(&key).await {
            if let Ok(mut kept) = serde_json::from_slice::<PackageReport>(&bytes) {
                // Lists that grew old meanwhile are news too.
                let runs = kept.runs() == report.runs();
                kept.at = report.at;
                if runs && kept == report {
                    return;
                }
            }
        }
        if let Ok(bytes) = serde_json::to_vec(&report) {
            let _ = state.put(&key, bytes).await;
        }
    }

    /// Keeps the report that came with a registration of `machine`. Its agent
    /// reads what is installed for it and does not ask the package manager,
    /// whatever one of 0.14.0 or older says: what waits stays what was last
    /// known, with how old the lists were that said it, while the same
    /// packages are installed, and is unknown otherwise.
    pub(super) async fn keep_registered(&self, machine: MachineId, report: Option<PackageReport>) {
        let Some(mut report) = report else {
            return;
        };
        match self.package_report(machine).await {
            Some(kept)
                if (&kept.os, &kept.format, &kept.packages)
                    == (&report.os, &report.format, &report.packages) =>
            {
                report.pending = kept.pending;
                report.pending_unknown = kept.pending_unknown;
                report.lists_refreshed_at = kept.lists_refreshed_at;
            }
            _ => {
                report.pending.clear();
                report.pending_unknown = true;
            }
        }
        self.keep_packages(machine, Some(report)).await;
    }

    /// The last package report of `machine`, when one was kept.
    pub async fn package_report(&self, machine: MachineId) -> Option<PackageReport> {
        let state = self.packages.as_ref()?;
        let bytes = state.get(&key(machine)).await.ok()??;
        serde_json::from_slice(&bytes).ok()
    }
}
