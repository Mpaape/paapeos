//! Telling people: one monthly summary, an alert only for an exploited
//! advisory that could not be fixed alone (ADR 34, 8), and one notice for
//! each newer version of an app or a program (ADR 59, 5).

use super::Updates;
use crate::comms::dedup_key;
use paapeos_core::comms::{Message, MessageKind, Priority, Recipient};
use paapeos_core::model::time;
use paapeos_core::updates::index::Fit;
use paapeos_core::updates::policy::{When, Why};
use paapeos_core::updates::products::products;
use paapeos_core::updates::run::{Run, RunState};
use paapeos_core::updates::slots;
use paapeos_core::updates::view::{ItemStatus, Scan};
use paapeos_core::updates::Installed;

/// The source name messages are published under.
const SOURCE: &str = "updates";
const DAY: u64 = 86_400;

/// How many alerts, and how many announced versions, are remembered.
const REMEMBERED: usize = 1000;

impl Updates {
    /// The text of `key` in the server's language (`[server] default_lang`),
    /// with each `{name}` replaced by its value; empty when there is nobody to
    /// send it to.
    fn say(&self, key: &str, values: &[(&str, &str)]) -> String {
        let Some(comms) = &self.comms else {
            return String::new();
        };
        let (texts, lang) = comms.words();
        values.iter().fold(
            texts.t(lang, &format!("updates.told.{key}")).to_owned(),
            |text, (name, value)| text.replace(&format!("{{{name}}}"), value),
        )
    }

    /// Why an update is not automatic, as the page of updates says it.
    fn why(&self, status: &ItemStatus) -> String {
        let Some(comms) = &self.comms else {
            return String::new();
        };
        let (texts, lang) = comms.words();
        let range = status.candidate.as_ref().and_then(|c| c.server.as_ref());
        let bound = range.and_then(|range| match status.fit {
            Fit::Fits => None,
            Fit::ServerTooOld => Some(&range.min),
            Fit::ServerTooNew => range.before.as_ref(),
        });
        texts
            .t(
                lang,
                &format!("updates.why.{}", status.decision.why.as_str()),
            )
            .replace(
                "{version}",
                &bound.map(ToString::to_string).unwrap_or_default(),
            )
    }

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
                    Why::UpToDate => self.say("alert_no_fix", &[]),
                    _ if !self.settings.apply => {
                        self.say("alert_apply_off", &[("why", &self.why(status))])
                    }
                    _ => self.say("alert_not_automatic", &[("why", &self.why(status))]),
                };
                self.send(
                    MessageKind::Alert,
                    Priority::High,
                    &self.say("alert", &[("name", &status.installed.item.name)]),
                    &self.say(
                        "alert_text",
                        &[
                            ("why", &why),
                            ("advisory", advisory.name()),
                            ("item", &status.installed.item.to_string()),
                            ("package", &advisory.package),
                        ],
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
        let candidate = status
            .candidate
            .as_ref()
            .filter(|_| !status.candidate_is_same())?;
        let (what, version) = match &status.installed.installed {
            Installed::App { version, .. } => ("new_app", version),
            Installed::Program { version, .. } => ("new_program", version),
            _ => return None,
        };
        let (index, _) = status.installed.installed.origin()?;
        let name = &status.installed.item.name;
        let newer = candidate.version.to_string();
        let mut text = self.say(
            what,
            &[
                ("name", name),
                ("item", &status.installed.item.to_string()),
                ("from", version),
                ("to", &newer),
                ("index", index),
            ],
        );
        let held = candidate.server.as_ref().and_then(|range| {
            let (held, bound) = match status.fit {
                Fit::Fits => return None,
                Fit::ServerTooOld => ("new_held_too_old", &range.min),
                Fit::ServerTooNew => ("new_held_too_new", range.before.as_ref()?),
            };
            let server = self.looks.server()?;
            Some(self.say(
                held,
                &[
                    ("server", &server.to_string()),
                    ("version", &bound.to_string()),
                ],
            ))
        });
        text.push('\n');
        text.push_str(&held.unwrap_or_else(|| self.say("decide", &[])));
        text.push('\n');
        Some((
            self.say("new", &[("name", name), ("version", &newer)]),
            text,
        ))
    }

    /// An alert when a run had to put the previous version back, or could
    /// not, or changed what cannot be put back, and applying stopped.
    pub(super) async fn alert_failed(&self, run: &Run) {
        let subject = match run.state {
            RunState::Broken => "run_broken",
            RunState::Failed => "run_failed",
            _ => "run_undone",
        };
        self.send(
            MessageKind::Alert,
            Priority::High,
            &self.say(subject, &[("name", &run.item.name)]),
            &self.say(
                "run_text",
                &[
                    ("item", &run.item.to_string()),
                    ("from", &run.from),
                    ("to", &run.to),
                    ("detail", run.detail.as_deref().unwrap_or_default()),
                ],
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
        let undone = count(RunState::Restored) + count(RunState::Broken);
        let waiting: Vec<String> = self
            .last_scan()
            .await
            .ok()
            .flatten()
            .map(|scan| {
                products(scan.items.iter())
                    .into_iter()
                    .filter_map(|product| {
                        let one = product.items.iter().copied().find(|s| {
                            s.candidate.is_some()
                                && !s.candidate_is_same()
                                && s.decision.when == When::Manual
                        })?;
                        let name = product.title_or(|s| s.installed.item.name.clone());
                        let version = one.candidate.as_ref().map_or("", |c| c.version.as_str());
                        Some(format!("- {name}: {version} ({})", self.why(one)))
                    })
                    .collect()
            })
            .unwrap_or_default();
        let count = |state: RunState| count(state).to_string();
        let mut text = self.say(
            "summary_text",
            &[
                ("date", &time::rfc3339(since)[..10]),
                ("updated", &count(RunState::Succeeded)),
                ("proposed", &count(RunState::Proposed)),
                ("undone", &undone.to_string()),
                ("failed", &count(RunState::Failed)),
                ("skipped", &count(RunState::Skipped)),
            ],
        );
        text.push_str("\n\n");
        if waiting.is_empty() {
            text.push_str(&self.say("summary_none", &[]));
        } else {
            let many = waiting.len().to_string();
            text.push_str(&self.say("summary_waiting", &[("count", &many)]));
            text.push('\n');
            text.push_str(&waiting.join("\n"));
        }
        text.push('\n');
        self.send(
            MessageKind::Digest,
            Priority::Normal,
            &self.say("summary", &[]),
            &text,
            &format!("updates:summary:{}", last.start),
        )
        .await;
    }
}
