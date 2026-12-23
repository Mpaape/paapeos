//! Security updates the server asks of a machine (ADR 56): what was asked
//! and how it stands. It is kept beside the package reports, so that a
//! server that starts again goes on with the same run, and never asks twice.

use super::{actions, provider, Pool, PoolError};
use paapeos_core::model::{Principal, Role};
use paapeos_core::pool::{Machine, MachineId, MaintenanceReport, MaintenanceState};
use paapeos_core::ports::ProviderError;
use serde::{Deserialize, Serialize};

fn key(machine: MachineId) -> String {
    format!("pool.maintenance/{}", machine.0)
}

/// One run of security updates on one machine.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Maintenance {
    /// What the heartbeats name it.
    run: String,
    /// Whether this run drained the machine, and so lifts the drain.
    drained: bool,
    /// Whether the machine was asked: not before its attempts ended.
    pub asked: bool,
    /// How it stands, as the agent said.
    pub state: MaintenanceState,
    /// Why it failed.
    pub detail: Option<String>,
    /// Whether the machine reported its packages after it ended.
    pub reported: bool,
}

impl Pool {
    /// What is asked of `machine` now, if anything.
    ///
    /// # Errors
    ///
    /// When the state store cannot be read.
    pub(crate) async fn maintenance(
        &self,
        machine: MachineId,
    ) -> Result<Option<Maintenance>, PoolError> {
        let mut known = self.maintenance.lock().await;
        if let Some(ask) = known.get(&machine) {
            return Ok(Some(ask.clone()));
        }
        let Some(state) = &self.packages else {
            return Ok(None);
        };
        let Some(bytes) = state.get(&key(machine)).await.map_err(provider)? else {
            return Ok(None);
        };
        let ask: Maintenance = serde_json::from_slice(&bytes)
            .map_err(|error| provider(ProviderError::Invalid(error.to_string())))?;
        known.insert(machine, ask.clone());
        Ok(Some(ask))
    }

    /// Writes what is asked of `machine`, to the store first: what a
    /// heartbeat reads is always kept.
    async fn write_maintenance(
        &self,
        machine: MachineId,
        ask: Option<Maintenance>,
    ) -> Result<(), PoolError> {
        let mut known = self.maintenance.lock().await;
        let Some(state) = &self.packages else {
            return Err(PoolError::Unavailable(
                "package reports are not kept".into(),
            ));
        };
        match ask {
            Some(ask) => {
                let bytes = serde_json::to_vec(&ask)
                    .map_err(|error| PoolError::Unavailable(error.to_string()))?;
                state.put(&key(machine), bytes).await.map_err(provider)?;
                known.insert(machine, ask);
            }
            None => {
                state.delete(&key(machine)).await.map_err(provider)?;
                known.remove(&machine);
            }
        }
        Ok(())
    }

    /// Begins a run on `machine`: it is drained, unless it was already, and
    /// asked for nothing yet.
    ///
    /// # Errors
    ///
    /// When the stores cannot be written, or the machine left the pool.
    pub(crate) async fn begin_maintenance(&self, machine: &Machine) -> Result<(), PoolError> {
        // The drain of a run that could not lift it is still a run's.
        let left = self.maintenance(machine.id).await?;
        let ask = Maintenance {
            // The machine's version makes two runs of one second differ.
            run: format!("{}-{}", self.now(), machine.version),
            drained: !machine.drain || left.is_some_and(|ask| ask.drained),
            asked: false,
            state: MaintenanceState::Waiting,
            detail: None,
            reported: false,
        };
        // Before the drain, so that whoever finds the drain finds whose it is.
        self.write_maintenance(machine.id, Some(ask)).await?;
        if !machine.drain {
            self.drain_for_updates(machine.id, true).await?;
        }
        Ok(())
    }

    /// Lets the heartbeats of `machine` name its run from now on.
    ///
    /// # Errors
    ///
    /// When the state store cannot be written, or no run was begun.
    pub(crate) async fn ask_maintenance(&self, machine: MachineId) -> Result<(), PoolError> {
        let Some(ask) = self.maintenance(machine).await? else {
            return Err(PoolError::Unavailable("no run was begun".into()));
        };
        self.write_maintenance(machine, Some(Maintenance { asked: true, ..ask }))
            .await
    }

    /// Ends the run of `machine`: the drain is lifted if the run set it, and
    /// nothing more is asked.
    ///
    /// # Errors
    ///
    /// When the stores cannot be written; the run is then still there.
    pub(crate) async fn end_maintenance(&self, machine: MachineId) -> Result<(), PoolError> {
        let Some(ask) = self.maintenance(machine).await? else {
            return Ok(());
        };
        if ask.drained {
            let kept = self.store.machine(machine).await.map_err(provider)?;
            // One that left the pool has no drain to lift.
            if kept.is_some_and(|machine| machine.drain) {
                self.drain_for_updates(machine, false).await?;
            }
        }
        self.write_maintenance(machine, None).await
    }

    async fn drain_for_updates(&self, machine: MachineId, drain: bool) -> Result<(), PoolError> {
        let actor = Principal {
            name: crate::updates::ACTOR.to_string(),
            role: Role::Operator,
        };
        let verb = if drain { "drain" } else { "resume" };
        let target = format!("machine {machine}: {verb} for its security updates");
        self.change_machine(&actor, actions::DRAIN, &target, machine, |machine| {
            Ok(machine.drained(drain))
        })
        .await
        .map(|_| ())
    }

    /// Whether nothing runs on `machine`, or is about to.
    ///
    /// # Errors
    ///
    /// When the pool's store cannot be read.
    pub(crate) async fn is_idle(&self, machine: MachineId) -> Result<bool, PoolError> {
        Ok(self.attempts_on(machine).await?.is_empty())
    }

    /// Takes what a heartbeat of `machine` says of its run, and whether a
    /// package report came with it; answers the run to name in the answer.
    pub(super) async fn hear_maintenance(
        &self,
        machine: MachineId,
        heard: Option<MaintenanceReport>,
        packages: bool,
    ) -> Option<String> {
        let mut known = self.maintenance.lock().await;
        let ask = known.get_mut(&machine).filter(|ask| ask.asked)?;
        let ended = |state| matches!(state, MaintenanceState::Done | MaintenanceState::Failed);
        let was = ask.clone();
        if let Some(heard) = heard.filter(|heard| heard.run == ask.run && !ended(ask.state)) {
            if ended(heard.state) {
                ask.state = heard.state;
                ask.detail = heard.detail;
            }
        }
        ask.reported |= packages && ended(ask.state);
        if *ask != was {
            // Not kept, it is only heard again after a restart.
            if let (Some(state), Ok(bytes)) = (&self.packages, serde_json::to_vec(ask)) {
                let _ = state.put(&key(machine), bytes).await;
            }
        }
        (!(ended(ask.state) && ask.reported)).then(|| ask.run.clone())
    }
}
