//! Telling people: one monthly summary, an alert only for an exploited
//! advisory that could not be fixed alone (ADR 34, 8), and one notice for
//! each newer version of an app or a program (ADR 59, 5).

use super::Updates;
use paapeos_core::comms::{Message, MessageKind, Priority, Recipient, DEDUP_KEY_MAX};
use paapeos_core::model::time;
use paapeos_core::updates::index::Fit;
use paapeos_core::updates::policy::{When, Why};
use paapeos_core::updates::run::{Run, RunState};
use paapeos_core::updates::slots;
use paapeos_core::updates::view::{ItemStatus, Scan};
use paapeos_core::updates::Installed;

/// The source name messages are published under.
const SOURCE: &str = "updates";
const DAY: u64 = 86_400;

/// How many alerts, and how many announced versions, are remembered.
const REMEMBERED: usize = 1000;

/// `key` as the communications layer takes one: a character it refuses, such
/// as the space between an item and an advisory, becomes `_`, and of a key
/// that is too long the end is kept: it is what tells two apart.
fn dedup_key(key: &str) -> String {
    let extra = key.chars().count().saturating_sub(DEDUP_KEY_MAX);
    key.chars()
        .skip(extra)
        .map(|c| match c {
            '.' | '-' | ':' | '/' | '@' => c,
            c if c.is_ascii_alphanumeric() => c,
            _ => '_',
        })
        .collect()
}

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
                dedup_key: Some(dedup_key(key)),
                place: None,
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
                            let extra = meta.alerted.len().saturating_sub(REMEMBERED);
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

    /// A notice for each app and program an index offers a newer version of,
    /// once per item and version, unless that version is skipped.
    pub(super) async fn announce(&self, scan: &Scan) {
        if self.comms.is_none() || self.settings.notify.is_empty() {
            return;
        }
        let offered: Vec<(String, String, String)> = scan
            .items
            .iter()
            .filter_map(|status| {
                let (subject, text) = self.notice(status)?;
                let version = &status.candidate.as_ref()?.version;
                let key = format!("{} {version}", status.installed.item);
                (!status.prefs.skipped.contains(version)).then_some((key, subject, text))
            })
            .collect();
        if offered.is_empty() {
            return;
        }
        let Ok(fresh) = self
            .change_meta(|meta| {
                let mut fresh = offered;
                fresh.retain(|(key, ..)| !meta.announced.contains(key));
                meta.announced
                    .extend(fresh.iter().map(|(key, ..)| key.clone()));
                let extra = meta.announced.len().saturating_sub(REMEMBERED);
                meta.announced.drain(..extra);
                fresh
            })
            .await
        else {
            return;
        };
        for (key, subject, text) in fresh {
            self.send(
                MessageKind::Notice,
                Priority::Normal,
                &subject,
                &text,
                &format!("updates:new:{key}"),
            )
            .await;
        }
    }

    /// The subject and the text of the notice of an app's or a program's
    /// newer version.
    fn notice(&self, status: &ItemStatus) -> Option<(String, String)> {
        let candidate = status.candidate.as_ref()?;
        let (what, version) = match &status.installed.installed {
            Installed::App { version, .. } => ("app", version),
            Installed::Program { version, .. } => ("program", version),
            _ => return None,
        };
        let (index, _) = status.installed.installed.origin()?;
        let name = &status.installed.item.name;
        let mut text = format!(
            "The {what} {name} ({}) can go from {version} to {}, from the index {index}.\n",
            status.installed.item, candidate.version
        );
        let held = candidate.server.as_ref().and_then(|range| {
            let bound = match status.fit {
                Fit::Fits => return None,
                Fit::ServerTooOld => format!("it needs {} or newer", range.min),
                Fit::ServerTooNew => format!("it needs one older than {}", range.before.as_ref()?),
            };
            let server = self.looks.server()?;
            Some(format!(
                "It is held back: this server is paapeOS {server}, and {bound}.\n"
            ))
        });
        text.push_str(held.as_deref().unwrap_or("Open Updates to decide.\n"));
        Some((
            format!("New version of {name}: {}", candidate.version),
            text,
        ))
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
