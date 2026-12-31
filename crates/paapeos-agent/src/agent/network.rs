//! What the machine sees of its network, for a server that measures it
//! (ADR 94), and the turns it gives. Apart from the heartbeats: a turn takes
//! minutes, and no lease waits for it.

use super::Session;
use paapeos_core::detect::report::{Look, NetworkReport, Turn};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;
use tokio::sync::watch;
use tokio::time::Instant;

/// How often the system's tables are read.
const LOOK_EVERY: Duration = Duration::from_secs(60);
/// After how long what is seen is told again, though nothing changed: a
/// server that started again knows it then.
const TOLD_AGAIN: Duration = Duration::from_secs(600);

/// What waits for a heartbeat, and what the last answer asked.
#[derive(Default)]
pub(super) struct Outbox {
    /// What waits; `hold` leaves the next heartbeat without it, so that no
    /// report keeps leases from being renewed.
    waiting: Mutex<(NetworkReport, bool)>,
    /// Whether the server asks, and the turn it gives.
    asked: watch::Sender<(bool, Option<Turn>)>,
}

impl Outbox {
    fn lock(&self) -> MutexGuard<'_, (NetworkReport, bool)> {
        self.waiting.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// What the next heartbeat carries.
    pub(super) fn take(&self) -> Option<NetworkReport> {
        let mut waiting = self.lock();
        if waiting.1 || !self.asked.borrow().0 {
            return None;
        }
        let report = std::mem::take(&mut waiting.0);
        (report != NetworkReport::default()).then_some(report)
    }

    /// What the answer to a heartbeat asks.
    pub(super) fn heard(&self, wants: bool, turn: Option<Turn>) {
        self.lock().1 = false;
        self.asked.send_if_modified(|asked| {
            let news = (wants, turn);
            let changed = *asked != news;
            *asked = news;
            changed
        });
    }

    /// A heartbeat failed: `report` goes again, unless the server refused it.
    pub(super) fn failed(&self, report: Option<NetworkReport>, again: bool) {
        if let Some(report) = report {
            let mut waiting = self.lock();
            waiting.0.look = waiting.0.look.take().or(report.look);
            waiting.0.result = waiting.0.result.take().or(report.result);
            waiting.1 = true;
        }
        if !again {
            self.heard(false, None);
        }
    }
}

impl Session {
    /// Leaves what the machine sees for the next heartbeat when the server
    /// asks and something changed, and carries out the turns it gives.
    pub(super) async fn network_reports(self: Arc<Self>) {
        let Some(eye) = self.agent.network.clone() else {
            return;
        };
        let mut asked = self.network.asked.subscribe();
        let mut told: Option<(Look, Instant)> = None;
        let mut looked: Option<Instant> = None;
        let mut done: Option<u64> = None;
        loop {
            let (wants, turn) = asked.borrow_and_update().clone();
            if !wants {
                // A server that asks again knows nothing.
                (told, looked) = (None, None);
                if asked.changed().await.is_err() {
                    return;
                }
                continue;
            }
            if looked.is_none_or(|at| at.elapsed() >= LOOK_EVERY) {
                let look = eye.look().await;
                looked = Some(Instant::now());
                let known = told
                    .as_ref()
                    .is_some_and(|(last, at)| *last == look && at.elapsed() < TOLD_AGAIN);
                if !known {
                    self.network.lock().0.look = Some(look.clone());
                    told = Some((look, Instant::now()));
                }
            }
            let seat = told.as_ref().and_then(|(look, _)| look.seat.clone());
            if let (Some(seat), Some(turn)) = (seat, turn.filter(|turn| done != Some(turn.id))) {
                tracing::debug!(devices = turn.targets.len(), "timing the network");
                let result = eye.measure(&seat, &turn).await;
                done = Some(turn.id);
                self.network.lock().0.result = Some(result);
            }
            tokio::select! {
                changed = asked.changed() => if changed.is_err() { return; },
                () = tokio::time::sleep(LOOK_EVERY) => {}
            }
        }
    }
}
