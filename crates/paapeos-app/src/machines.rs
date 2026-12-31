//! The machines with what is kept of them, and one machine with what fills
//! it (ADR 88).

use crate::screens::history::Thing;
use crate::screens::machines::{self, AgentState, Day, Kept, One};
use crate::screens::Texts;
use crate::{joined, Service};
use futures::future::join_all;
use paapeos_core::model::{
    time, Machine, Principal, Workload, WorkloadKind, WorkloadMemory, WorkloadVerb,
};
use paapeos_core::ports::Measure;
use paapeos_core::presentation::ui::Screen;
use paapeos_core::Section;
use std::collections::HashMap;

impl Service {
    /// The machines of the pool that report whether an agent hears from them.
    pub(crate) async fn pool_agents(&self) -> Vec<AgentState> {
        let Some(pool) = self.pool() else {
            return Vec::new();
        };
        let Ok(list) = pool.machines().await else {
            return Vec::new();
        };
        list.machines
            .into_iter()
            .map(|view| AgentState {
                name: view.machine.name,
                connectivity: view.connectivity,
            })
            .collect()
    }

    /// The last day of `machine`, up to `now`.
    async fn day_of(&self, machine: &str, now: u64) -> Day {
        let kept = self.measures_at(now);
        Day::read(|measure| kept.day(Thing::Machine(machine), measure)).await
    }

    /// What is kept of `machines`, for the figure and its rows.
    pub(crate) async fn kept_of(&self, machines: &Section<Vec<Machine>>) -> Kept {
        let now = time::now_unix();
        let machines = machines.ready().map_or(&[][..], Vec::as_slice);
        let days = machines.iter().map(|machine| async move {
            (machine.name.clone(), self.day_of(&machine.name, now).await)
        });
        Kept {
            days: join_all(days).await.into_iter().collect(),
            now,
        }
    }

    /// The memory each workload has in use on each machine, from every
    /// cluster that says so, reused for a few seconds.
    async fn workload_memory(&self) -> Section<Vec<WorkloadMemory>> {
        let read = || async {
            let read = joined(
                &self.providers.cluster,
                "memory",
                self.limit,
                |source| async move {
                    let mut memory = source.memory().await?;
                    for one in &mut memory {
                        one.workload.source.clone_from(&source.source);
                    }
                    Ok(memory)
                },
            );
            read.await.0
        };
        self.caches.memory.get(read).await
    }

    /// Whether `caller` gets the button that restarts `workload`.
    pub(crate) fn restarts(&self, caller: Option<&Principal>, workload: &Workload) -> bool {
        WorkloadKind::ALL.contains(&workload.kind)
            && workload.can(WorkloadVerb::Restart)
            && self.may_restart(caller, &workload.source, &workload.scope)
    }

    /// The screen of the machine called `name`, with `measure` shown, or its
    /// memory; `None` when no source reports it.
    pub async fn machine_screen(
        &self,
        tx: &Texts<'_>,
        name: &str,
        measure: Option<&str>,
    ) -> Option<Screen> {
        let (infra, memory, agents) =
            tokio::join!(self.infra(), self.workload_memory(), self.pool_agents());
        let machines = infra.machines.ready().map_or(&[][..], Vec::as_slice);
        let nodes = infra.nodes.ready().map_or(&[][..], Vec::as_slice);
        let known = machines
            .iter()
            .any(|machine| machine.name.eq_ignore_ascii_case(name))
            || nodes
                .iter()
                .any(|node| node.name.eq_ignore_ascii_case(name))
            || agents
                .iter()
                .any(|agent| agent.name.eq_ignore_ascii_case(name));
        if !known {
            return None;
        }
        let now = time::now_unix();
        let kept = self.measures_at(now);
        let (day, month) = tokio::join!(
            self.day_of(name, now),
            kept.month(Thing::Machine(name), Measure::Disk)
        );
        let days = HashMap::from([(name.to_string(), day.clone())]);
        let kept_day = Kept { days, now };
        let known = machines::gather(machines, nodes, &agents, &kept_day)
            .into_iter()
            .find(|known| known.name.eq_ignore_ascii_case(name))?;
        let state = known.state();
        let machine = known.monitor.clone().unwrap_or_else(|| Machine {
            name: name.to_string(),
            instance: name.to_string(),
            up: false,
            cpu_percent: None,
            memory_percent: None,
            memory_total_bytes: None,
            root_avail_bytes: None,
            root_size_bytes: None,
        });
        let one = One {
            machine: &machine,
            day: &day,
            month: month.as_deref().unwrap_or_default(),
            memory: &memory,
            workloads: infra.workloads.ready().map_or(&[], Vec::as_slice),
            now,
        };
        Some(machines::machine_with(
            tx,
            &one,
            measure,
            &|workload| self.restarts(tx.caller, workload),
            Some(state),
        ))
    }
}
