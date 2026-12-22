//! Telling people: one monthly summary, and an alert only for an exploited
//! advisory that could not be fixed alone (ADR 34, 8).

use super::Updates;
use paapeos_core::comms::{Message, MessageKind, Priority, Recipient};
use paapeos_core::model::time;
use paapeos_core::updates::policy::{When, Why};
use paapeos_core::updates::run::{Run, RunState};
use paapeos_core::updates::slots;
use paapeos_core::updates::view::Scan;

/// The source name messages are published under.
const SOURCE: &str = "updates";
const DAY: u64 = 86_400;

impl Updates {
    async fn send(
        &self,
        kind: MessageKind,
        priority: Priority,
        subject: &str,
        text: &str,
        key: &str,
    ) {
        let Some(comms) = &self.comms else {
            return;
        };
        for user in &self.settings.notify {
            let message = Message {
                kind,
                priority,
                recipient: Recipient::User(user.clone()),
                subject: subject.chars().take(150).collect(),
                text: text.chars().take(16_000).collect(),
                html: None,
                dedup_key: Some(key.chars().take(200).collect()),
            };
            if let Err(error) = comms.publish(SOURCE, message).await {
                tracing::warn!(%error, "[updates]: a message could not be queued");
            }
        }
    }

    /// An alert for each exploited advisory on an item that will not be
    /// fixed alone, once per item and advisory.
    pub(super) async fn alert_exploited(&self, scan: &Scan) {
        if self.comms.is_none() || self.settings.notify.is_empty() {
            return;
        }
        for status in &scan.items {
            let alone =
                self.settings.apply && matches!(status.decision.when, When::Tonight | When::Window);
            if alone {
                continue;
            }
            for advisory in status
                .advisories
                .iter()
                .filter(|a| a.exploited == Some(true))
            {
                let key = format!("{} {}", status.installed.item, advisory.name());
                let Ok(fresh) = self
                    .change_meta(|meta| {
                        if meta.alerted.contains(&key) {
                            false
                        } else {
                            meta.alerted.push(key.clone());
                            let extra = meta.alerted.len().saturating_sub(1000);
                            meta.alerted.drain(..extra);
                            true
                        }
                    })
                    .await
                else {
                    continue;
                };
                if !fresh {
                    continue;
                }
                let why = match status.decision.why {
                    Why::UpToDate => "no fixed version is available yet".to_string(),
                    why if !self.settings.apply => {
                        format!("applying updates is off ({})", why.as_str())
                    }
                    why => format!("it is not automatic ({})", why.as_str()),
                };
                self.send(
                    MessageKind::Alert,
                    Priority::High,
                    &format!("Exploited vulnerability in {}", status.installed.item.name),
                    &format!(
                        "{} affects {} ({}), and is known to be exploited.\nIt will not be fixed alone: {why}.\nOpen Updates to decide.",
                        advisory.name(),
                        status.installed.item,
                        advisory.package
                    ),
                    &format!("updates:alert:{key}"),
                )
                .await;
            }
        }
    }

    /// An alert when a run had to put the previous version back, or could
    /// not, or changed what cannot be put back, and applying stopped.
    pub(super) async fn alert_failed(&self, run: &Run) {
        let subject = match run.state {
            RunState::Broken => format!("Update of {} needs you", run.item.name),
            RunState::Failed => format!("Update of {} failed", run.item.name),
            _ => format!("Update of {} was undone", run.item.name),
        };
        self.send(
            MessageKind::Alert,
            Priority::High,
            &subject,
            &format!(
                "{} {} → {}: {}.\nUpdates are stopped until an operator resumes them.",
                run.item,
                run.from,
                run.to,
                run.detail.clone().unwrap_or_default()
            ),
            &format!("updates:run:{}", run.id),
        )
        .await;
    }

    /// The monthly summary, once after each window.
    pub(super) async fn summarise(&self, now: u64) {
        let Ok((window, _)) = self.schedule().await else {
            return;
        };
        let next = slots::window(&window, now);
        let previous = slots::window(&window, next.start.saturating_sub(36 * DAY));
        let last = if next.start <= now {
            None
        } else {
            Some(previous)
        };
        let Some(last) = last.filter(|w| w.end <= now) else {
            return;
        };
        let Ok(due) = self
            .change_meta(|meta| match meta.summary_for {
                // A new installation starts counting from now.
                None => {
                    meta.summary_for = Some(last.start);
                    false
                }
                Some(sent) if sent >= last.start => false,
                Some(_) => {
                    meta.summary_for = Some(last.start);
                    true
                }
            })
            .await
        else {
            return;
        };
        if !due || self.comms.is_none() || self.settings.notify.is_empty() {
            return;
        }
        let since = last.start.saturating_sub(31 * DAY);
        let runs: Vec<Run> = self
            .runs(None, 1000)
            .await
            .unwrap_or_default()
            .into_iter()
            .filter(|r| r.started >= since)
            .collect();
        let count = |state: RunState| runs.iter().filter(|r| r.state == state).count();
        let waiting: Vec<String> = self
            .last_scan()
            .await
            .ok()
            .flatten()
            .map(|scan| {
                scan.items
                    .iter()
                    .filter(|s| s.candidate.is_some() && s.decision.when == When::Manual)
                    .map(|s| {
                        format!(
                            "- {}: {} ({})",
                            s.installed.item,
                            s.candidate.as_ref().map_or("", |c| c.version.as_str()),
                            s.decision.why.as_str()
                        )
                    })
                    .collect()
            })
            .unwrap_or_default();
        let mut text = format!(
            "Updates since {}:\n- {} updated\n- {} proposed as change requests\n- {} undone after a failed check\n- {} failed\n- {} not started\n",
            &time::rfc3339(since)[..10],
            count(RunState::Succeeded),
            count(RunState::Proposed),
            count(RunState::Restored) + count(RunState::Broken),
            count(RunState::Failed),
            count(RunState::Skipped),
        );
        if waiting.is_empty() {
            text.push_str("\nNothing waits for you.\n");
        } else {
            text.push_str(&format!("\n{} wait for you:\n", waiting.len()));
            text.push_str(&waiting.join("\n"));
            text.push('\n');
        }
        self.send(
            MessageKind::Digest,
            Priority::Normal,
            "Monthly updates summary",
            &text,
            &format!("updates:summary:{}", last.start),
        )
        .await;
    }
}
