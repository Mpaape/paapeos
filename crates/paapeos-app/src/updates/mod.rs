//! Updates (ADR 34): the use case that scans what is installed, decides by
//! risk and policy, and applies one change at a time, safely.
//!
//! - [`Updates::scan`] asks every inventory, the registry, the advisory
//!   sources and the exploit signals, decides each item with
//!   [`paapeos_core::updates::policy::decide`] and keeps the result in the
//!   state store, so a restart shows it at once.
//! - [`Updates::look`] reads the indexes of apps and programs (ADR 59)
//!   every twelve hours, or at once when a person scans; [`Looks`] is what
//!   it found, for whoever installs from them. [`Updates::index_add`] and
//!   [`Updates::install`] add an index and install an app of one, and
//!   [`AppUpdater`] updates it.
//! - [`Programs`] are what an operator asked the server to keep for the
//!   house's devices, updated as items of their own.
//! - [`Updates::tick`] is called every few seconds by the server: it scans
//!   when one is due and, while `[updates] apply` is on and nothing stopped
//!   it, applies what is due in the quiet night or the monthly window.
//! - Every change is a [`Run`], journaled before each step;
//!   [`Updates::recover`] finishes or undoes what a stopped server left.
//! - The operator's actions ([`Updates::apply_now`], [`Updates::postpone`],
//!   ...) are audited: a refusal once, then `requested` and the result.

mod apply;
mod indexes;
mod install;
mod lab;
mod machines;
mod notify;
mod programs;
mod scan;
#[cfg(test)]
mod tests;

pub(crate) use indexes::SERVER_KEY;
pub use indexes::{Looked, Looks, Offered};
pub use install::{AppUpdater, IndexInstall};
pub(crate) use lab::{cut_event, keeps_page, told_address};
pub use lab::{told_app, AppsInventory, PoolPackages, ProvidersLab, ServerInventory};
pub use machines::MachineUpdater;
pub use programs::{Kept, KeptFile, KeptPrograms, KeptVersion, ProgramUpdater, Programs};

use crate::comms::Comms;
use crate::{ActionLimit, Admission, Throttle};
use paapeos_core::model::{time, AuditEvent, AuditOutcome, Principal};
use paapeos_core::ports::{AuditLog, Clock, StateStore};
use paapeos_core::updates::policy::{decide, Facts, ItemPrefs, When};
use paapeos_core::updates::run::Run;
use paapeos_core::updates::settings::{Nights, Window};
use paapeos_core::updates::slots::{self, Slot};
use paapeos_core::updates::view::{ItemStatus, Overview, Refusal, RefusalKind, Scan};
use paapeos_core::updates::{
    Advisories, ChangeProposer, ExploitSignals, ImageContents, Indexes, Inventory, ItemKind,
    ItemRef, Registry, Snapshots, Updater, UpdatesSettings,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

/// The audit names of updates.
pub mod actions {
    /// A scan asked by a person.
    pub const SCAN: &str = "updates.scan";
    /// An update asked by a person.
    pub const APPLY: &str = "updates.apply";
    /// Putting the previous version back, asked by a person.
    pub const RESTORE: &str = "updates.restore";
    /// A postponement.
    pub const POSTPONE: &str = "updates.postpone";
    /// A version skipped.
    pub const SKIP: &str = "updates.skip";
    /// An item pinned or released.
    pub const PIN: &str = "updates.pin";
    /// Automatic updates of an item on or off.
    pub const AUTO: &str = "updates.auto";
    /// The window or the nights changed.
    pub const SCHEDULE: &str = "updates.schedule";
    /// Applying resumed after a failure stopped it.
    pub const RESUME: &str = "updates.resume";
    /// Somebody else's index added.
    pub const INDEX_ADD: &str = "updates.index.add";
    /// An index a person added, removed.
    pub const INDEX_REMOVE: &str = "updates.index.remove";
    /// An app installed from an index.
    pub const INSTALL: &str = "updates.install";
    /// A program kept for the house's devices.
    pub const KEEP: &str = "updates.keep";
    /// A kept program forgotten.
    pub const FORGET: &str = "updates.forget";
    /// One step of a run: `updates.run.<state>`.
    pub const RUN: &str = "updates.run";
}

/// The actor the server's own runs are recorded as.
pub const ACTOR: &str = "updates";

const SCAN_KEY: &str = "updates.scan";
const META_KEY: &str = "updates.meta";
const PREFS_PREFIX: &str = "updates.prefs/";
const RUN_PREFIX: &str = "updates.run/";

/// Why the lab is not ready for a change. Answers `None` when it is.
#[paapeos_core::async_trait]
pub trait LabHealth: Send + Sync {
    /// What is wrong in the lab for a change to `item`, in a few words.
    async fn trouble(&self, item: &ItemRef) -> Option<String>;
}

/// The adapters updates use; each list may be empty.
#[derive(Default, Clone)]
pub struct Adapters {
    /// What is installed, by source name.
    pub inventories: Vec<(String, Arc<dyn Inventory>)>,
    /// Newer tags and digests.
    pub registry: Option<Arc<dyn Registry>>,
    /// The indexes of apps and programs (ADR 59).
    pub indexes: Option<Arc<dyn Indexes>>,
    /// The packages inside images.
    pub contents: Option<Arc<dyn ImageContents>>,
    /// Advisories of packages.
    pub advisories: Option<Arc<dyn Advisories>>,
    /// Exploitation of CVEs, by source name.
    pub signals: Vec<(String, Arc<dyn ExploitSignals>)>,
    /// What changes items.
    pub updaters: Vec<Arc<dyn Updater>>,
    /// What snapshots items.
    pub snapshots: Vec<Arc<dyn Snapshots>>,
    /// Code forges that take change requests, by service id.
    pub proposers: BTreeMap<String, Arc<dyn ChangeProposer>>,
    /// Whether the lab is ready for a change.
    pub lab: Option<Arc<dyn LabHealth>>,
}

/// What the use case keeps besides runs, scans and choices.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
struct Meta {
    /// The next run's number.
    #[serde(default)]
    next_run: u64,
    /// Why applying is stopped.
    #[serde(default)]
    stopped: Option<String>,
    /// The start of the last window a summary was sent for.
    #[serde(default)]
    summary_for: Option<u64>,
    /// Alerts already sent, `item advisory`.
    #[serde(default)]
    alerted: Vec<String>,
    /// The window as an operator chose it on a screen.
    #[serde(default)]
    window: Option<Window>,
    /// The nights as an operator chose them.
    #[serde(default)]
    nights: Option<Nights>,
    /// Newer versions already told, `item version`.
    #[serde(default)]
    announced: Vec<String>,
    /// Indexes a person added.
    #[serde(default)]
    indexes: Vec<indexes::AddedIndex>,
}

/// Who changes one item: an operator, or somebody a rule of access grants
/// the actions of the service that runs it (ADR 49), as whoever asked the
/// rule says.
#[derive(Debug, Clone, Copy)]
pub struct By<'a> {
    pub(crate) who: &'a Principal,
    pub(crate) granted: bool,
}

impl<'a> From<&'a Principal> for By<'a> {
    /// By their role alone.
    fn from(who: &'a Principal) -> By<'a> {
        By {
            who,
            granted: false,
        }
    }
}

/// The updates use case.
pub struct Updates {
    settings: UpdatesSettings,
    adapters: Adapters,
    state: Arc<dyn StateStore>,
    audit: Arc<dyn AuditLog>,
    clock: Arc<dyn Clock>,
    comms: Option<Arc<Comms>>,
    throttle: Throttle,
    limit: ActionLimit,
    /// One run at a time.
    run_lock: Arc<tokio::sync::Mutex<()>>,
    /// One writer of the meta record and the choices at a time.
    write_lock: tokio::sync::Mutex<()>,
    /// One look at the indexes at a time.
    look_lock: tokio::sync::Mutex<()>,
    /// What the looks found, for this server's version.
    looks: Looks,
    /// The programs kept for the house's devices.
    programs: Option<Arc<Programs>>,
    /// The run going on now.
    running: std::sync::Mutex<Option<Run>>,
    /// How often a change's health is looked at.
    poll: Duration,
    /// How long a change must stay healthy, with no restart, to succeed.
    settle: Duration,
}

pub(crate) fn refused(kind: RefusalKind, message: impl Into<String>) -> Refusal {
    Refusal::new(kind, message)
}

fn no_item(item: &ItemRef) -> Refusal {
    refused(RefusalKind::NotFound, format!("no item {item}"))
}

fn unavailable(what: &str, error: impl std::fmt::Display) -> Refusal {
    refused(RefusalKind::Unavailable, format!("{what}: {error}"))
}

impl Updates {
    /// The use case over its adapters and stores.
    #[must_use]
    pub fn new(
        settings: UpdatesSettings,
        adapters: Adapters,
        state: Arc<dyn StateStore>,
        audit: Arc<dyn AuditLog>,
        clock: Arc<dyn Clock>,
    ) -> Updates {
        let settle = Duration::from_secs(settings.settle_seconds);
        Updates {
            settings,
            adapters,
            looks: Looks::unversioned(state.clone()),
            programs: None,
            state,
            audit,
            clock,
            comms: None,
            throttle: Throttle::default(),
            limit: ActionLimit::default(),
            run_lock: Arc::new(tokio::sync::Mutex::new(())),
            write_lock: tokio::sync::Mutex::new(()),
            look_lock: tokio::sync::Mutex::new(()),
            running: std::sync::Mutex::new(None),
            poll: Duration::from_secs(3),
            settle,
        }
    }

    /// Sends the monthly summary and the alerts through `comms`.
    #[must_use]
    pub fn with_comms(mut self, comms: Arc<Comms>) -> Updates {
        self.comms = Some(comms);
        self
    }

    /// The version of this server: an app or a program that does not work
    /// with it is held back. Without one nothing is.
    #[must_use]
    pub fn with_version(mut self, version: &str) -> Updates {
        self.looks = self.looks.of(version);
        self
    }

    /// Looks at a change's health this often (3 s by default).
    #[must_use]
    pub fn with_poll(mut self, poll: Duration) -> Updates {
        self.poll = poll;
        self
    }

    /// Requires a change to stay healthy this long (`[updates]
    /// settle_seconds` by default).
    #[must_use]
    pub fn with_settle(mut self, settle: Duration) -> Updates {
        self.settle = settle;
        self
    }

    /// The actions a caller may take in a short time.
    #[must_use]
    pub fn with_limit(mut self, limit: ActionLimit) -> Updates {
        self.limit = limit;
        self
    }

    /// The configuration it runs with.
    #[must_use]
    pub fn settings(&self) -> &UpdatesSettings {
        &self.settings
    }

    // ---- the state store -------------------------------------------------

    async fn read<T: for<'de> Deserialize<'de>>(&self, key: &str) -> Result<Option<T>, Refusal> {
        match self.state.get(key).await {
            Ok(Some(bytes)) => serde_json::from_slice(&bytes)
                .map(Some)
                .map_err(|e| unavailable("the state store holds an unreadable record", e)),
            Ok(None) => Ok(None),
            Err(error) => Err(unavailable("the state store", error)),
        }
    }

    async fn write<T: Serialize>(&self, key: &str, value: &T) -> Result<(), Refusal> {
        let bytes = serde_json::to_vec(value).map_err(|e| unavailable("encoding", e))?;
        self.state
            .put(key, bytes)
            .await
            .map_err(|error| unavailable("the state store", error))
    }

    async fn meta(&self) -> Result<Meta, Refusal> {
        Ok(self.read(META_KEY).await?.unwrap_or_default())
    }

    /// Changes the meta record under the write lock.
    async fn change_meta<T>(&self, change: impl FnOnce(&mut Meta) -> T) -> Result<T, Refusal> {
        let _guard = self.write_lock.lock().await;
        let mut meta = self.meta().await?;
        let answer = change(&mut meta);
        self.write(META_KEY, &meta).await?;
        Ok(answer)
    }

    async fn prefs(&self, item: &ItemRef) -> Result<ItemPrefs, Refusal> {
        Ok(self
            .read(&format!("{PREFS_PREFIX}{item}"))
            .await?
            .unwrap_or_default())
    }

    async fn all_prefs(&self) -> Result<BTreeMap<String, ItemPrefs>, Refusal> {
        let keys = self
            .state
            .keys(PREFS_PREFIX)
            .await
            .map_err(|error| unavailable("the state store", error))?;
        let mut all = BTreeMap::new();
        for key in keys {
            if let Some(prefs) = self.read::<ItemPrefs>(&key).await? {
                all.insert(key[PREFS_PREFIX.len()..].to_string(), prefs);
            }
        }
        Ok(all)
    }

    /// The last scan, `None` before the first.
    ///
    /// # Errors
    ///
    /// When the state store cannot be read.
    pub async fn last_scan(&self) -> Result<Option<Scan>, Refusal> {
        let mut scan: Option<Scan> = self.read(SCAN_KEY).await?;
        if let (Some(scan), Some(version)) = (&mut scan, self.looks.server()) {
            for status in &mut scan.items {
                if let paapeos_core::updates::Installed::Paapeos { version: current } =
                    &mut status.installed.installed
                {
                    *current = version.to_string();
                }
            }
        }
        Ok(scan)
    }

    /// Every run, newest first, at most `limit`; only `item`'s when given.
    ///
    /// # Errors
    ///
    /// When the state store cannot be read.
    pub async fn runs(&self, item: Option<&ItemRef>, limit: usize) -> Result<Vec<Run>, Refusal> {
        let mut keys = self
            .state
            .keys(RUN_PREFIX)
            .await
            .map_err(|error| unavailable("the state store", error))?;
        keys.reverse();
        let mut runs = Vec::new();
        for key in keys {
            if runs.len() >= limit {
                break;
            }
            if let Some(run) = self.read::<Run>(&key).await? {
                if item.is_none_or(|item| run.item == *item) {
                    runs.push(run);
                }
            }
        }
        Ok(runs)
    }

    /// The window and the nights in force: an operator's choice on a
    /// screen, or the configuration's.
    async fn schedule(&self) -> Result<(Window, Nights), Refusal> {
        let meta = self.meta().await?;
        Ok((
            meta.window.unwrap_or_else(|| self.settings.window.clone()),
            meta.nights.unwrap_or_else(|| self.settings.nights.clone()),
        ))
    }

    /// Where updates stand: the last scan, the next window and night, and
    /// whether applying is stopped.
    ///
    /// # Errors
    ///
    /// When the state store cannot be read.
    pub async fn overview(&self) -> Result<Overview, Refusal> {
        if !self.settings.enabled {
            return Ok(Overview::default());
        }
        let now = self.clock.now_unix();
        let (window, nights) = self.schedule().await?;
        let w = slots::window(&window, now);
        let n = slots::night(&nights, now);
        let scan = self.last_scan().await?;
        let items = scan.as_ref().map_or(&[][..], |scan| &scan.items);
        let indexes = self.index_views(items).await?;
        Ok(Overview {
            enabled: true,
            apply: self.settings.apply,
            stopped: self.meta().await?.stopped,
            window: Some((w.start, w.end)),
            night: Some((n.start, n.end)),
            scan,
            running: self
                .running
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .clone(),
            indexes,
        })
    }

    /// One item of the last scan.
    ///
    /// # Errors
    ///
    /// `not_found` when the last scan has no such item.
    pub async fn item(&self, item: &ItemRef) -> Result<ItemStatus, Refusal> {
        self.last_scan()
            .await?
            .and_then(|scan| scan.items.into_iter().find(|s| s.installed.item == *item))
            .ok_or_else(|| no_item(item))
    }

    // ---- deciding ---------------------------------------------------------

    fn updater_for(&self, item: &ItemRef) -> Option<&Arc<dyn Updater>> {
        self.adapters.updaters.iter().find(|u| u.handles(item))
    }

    fn appliable(&self, status: &ItemStatus) -> bool {
        let item = &status.installed.item;
        match item.kind {
            ItemKind::Image => {}
            kind if kind.is_indexed() => {
                return self.updater_for(item).is_some() || !self.settings.apply;
            }
            // The machine's administrator decides, on the machine: the scan
            // gives a target only where that was allowed.
            ItemKind::Packages => {
                let allowed = status
                    .candidate
                    .as_ref()
                    .is_some_and(|candidate| !candidate.target.is_empty());
                return allowed && (self.updater_for(item).is_some() || !self.settings.apply);
            }
            _ => return false,
        }
        // Read-only, nothing is built to change items: what the
        // configuration would let change is shown as what would happen.
        match self.settings.managed_for(item) {
            Some(managed) => {
                self.adapters.proposers.contains_key(&managed.forge) || !self.settings.apply
            }
            None => {
                self.updater_for(item).is_some()
                    || (!self.settings.apply && self.settings.may_change(&item.source, &item.scope))
            }
        }
    }

    /// Decides `status` again from what it holds, at `now`.
    fn redecide(&self, status: &mut ItemStatus, window: Slot, night: Slot, now: u64) {
        let item = &status.installed.item;
        let rule = self.settings.rule_for(item);
        let fixes: Vec<_> = status
            .advisories
            .iter()
            .filter(|a| status.fixes.iter().any(|name| name == a.name()))
            .cloned()
            .collect();
        status.managed = self.settings.managed_for(item).is_some();
        status.appliable = self.appliable(status);
        status.fit = self.looks.fits(status.candidate.as_ref());
        status.decision = decide(&Facts {
            item: &status.installed,
            candidate: status.candidate.as_ref(),
            fit: status.fit,
            fixes: &fixes,
            rule: &rule,
            prefs: &status.prefs,
            can_snapshot: self.adapters.snapshots.iter().any(|s| s.can(item)),
            appliable: status.appliable,
            managed: status.managed,
            now,
        });
        status.next = match status.decision.when {
            When::Tonight => Some(night.start.max(now.min(night.end))),
            When::Window => Some(window.start.max(now.min(window.end))),
            _ => None,
        };
    }

    /// Decides every item of the stored scan again (after a choice).
    async fn redecide_all(&self) -> Result<(), Refusal> {
        let _guard = self.write_lock.lock().await;
        let Some(mut scan) = self.last_scan().await? else {
            return Ok(());
        };
        let now = self.clock.now_unix();
        let (window, nights) = self.schedule().await?;
        let (w, n) = (slots::window(&window, now), slots::night(&nights, now));
        let prefs = self.all_prefs().await?;
        for status in &mut scan.items {
            status.prefs = prefs
                .get(&status.installed.item.to_string())
                .cloned()
                .unwrap_or_default();
            self.redecide(status, w, n, now);
        }
        self.write(SCAN_KEY, &scan).await
    }

    // ---- audit and permission --------------------------------------------

    async fn record(
        &self,
        actor: &str,
        action: &str,
        target: &str,
        outcome: AuditOutcome,
    ) -> Result<(), Refusal> {
        self.audit
            .record(AuditEvent {
                id: String::new(),
                at: time::rfc3339(self.clock.now_unix()),
                actor: actor.to_string(),
                action: action.to_string(),
                target: target
                    .chars()
                    .map(|c| if c.is_control() { ' ' } else { c })
                    .take(300)
                    .collect(),
                outcome,
                operation: None,
                via: None,
                reason: None,
            })
            .await
            .map_err(|error| {
                refused(
                    RefusalKind::Unavailable,
                    format!("the audit log cannot be written: {error}"),
                )
            })
    }

    /// Refuses (and audits once) a caller who may not act now.
    async fn operator(
        &self,
        by: impl Into<By<'_>>,
        action: &str,
        target: &str,
        writes: bool,
    ) -> Result<(), Refusal> {
        let By {
            who: principal,
            granted,
        } = by.into();
        if !self.settings.enabled {
            return Err(refused(
                RefusalKind::Disabled,
                "updates are off: turn on [updates] enabled",
            ));
        }
        let too_many = |after: Duration| {
            refused(
                RefusalKind::TooMany,
                format!(
                    "too many update actions in a short time: try again in {} s",
                    after.as_secs().max(1)
                ),
            )
        };
        match self
            .throttle
            .admit(&principal.name, self.limit, std::time::Instant::now())
        {
            Admission::Allowed => {}
            Admission::FirstOver(after) => {
                let error = too_many(after);
                self.record(
                    &principal.name,
                    action,
                    target,
                    AuditOutcome::Refused(error.message.clone()),
                )
                .await?;
                return Err(error);
            }
            Admission::Over(after) => return Err(too_many(after)),
        }
        let refusal = if !principal.role.may_act() && !granted {
            Some(refused(
                RefusalKind::Forbidden,
                "only an operator may manage updates",
            ))
        } else if writes && !self.settings.apply {
            Some(refused(
                RefusalKind::ReadOnly,
                "applying updates is off: turn on [updates] apply",
            ))
        } else {
            None
        };
        if let Some(refusal) = refusal {
            self.record(
                &principal.name,
                action,
                target,
                AuditOutcome::Refused(refusal.message.clone()),
            )
            .await?;
            return Err(refusal);
        }
        Ok(())
    }

    /// Runs an operator's action: refused once, then `requested` and its
    /// result.
    async fn audited<T>(
        &self,
        by: impl Into<By<'_>>,
        action: &str,
        target: &str,
        writes: bool,
        work: impl std::future::Future<Output = Result<T, Refusal>>,
    ) -> Result<T, Refusal> {
        let by = by.into();
        let principal = by.who;
        self.operator(by, action, target, writes).await?;
        self.record(&principal.name, action, target, AuditOutcome::Requested)
            .await?;
        let result = work.await;
        let outcome = match &result {
            Ok(_) => AuditOutcome::Succeeded,
            Err(error) if error.kind == RefusalKind::Unavailable => {
                AuditOutcome::Failed(error.message.clone())
            }
            Err(error) => AuditOutcome::Refused(error.message.clone()),
        };
        self.record(&principal.name, action, target, outcome)
            .await?;
        result
    }

    // ---- a person's choices ----------------------------------------------

    async fn change_prefs(
        &self,
        item: &ItemRef,
        change: impl FnOnce(&mut ItemPrefs, Option<&ItemStatus>) -> Result<(), Refusal>,
    ) -> Result<ItemPrefs, Refusal> {
        let status = self.item(item).await.ok();
        {
            let _guard = self.write_lock.lock().await;
            let mut prefs = self.prefs(item).await?;
            change(&mut prefs, status.as_ref())?;
            let key = format!("{PREFS_PREFIX}{item}");
            if prefs.is_empty() {
                self.state
                    .delete(&key)
                    .await
                    .map_err(|error| unavailable("the state store", error))?;
            } else {
                self.write(&key, &prefs).await?;
            }
        }
        self.redecide_all().await?;
        self.prefs(item).await
    }

    /// Holds `item` for `days` days (0 lifts it).
    ///
    /// # Errors
    ///
    /// A [`Refusal`]: not an operator, off, or more than a year.
    pub async fn postpone(
        &self,
        by: impl Into<By<'_>>,
        item: &ItemRef,
        days: u64,
    ) -> Result<ItemPrefs, Refusal> {
        let by = by.into();
        let now = self.clock.now_unix();
        self.audited(
            by,
            actions::POSTPONE,
            &item.to_string(),
            false,
            self.change_prefs(item, |prefs, _| {
                if days > 366 {
                    return Err(refused(
                        RefusalKind::Invalid,
                        "postpone for at most 366 days",
                    ));
                }
                prefs.postponed_until = (days > 0).then(|| now + days * 86_400);
                Ok(())
            }),
        )
        .await
    }

    /// Never proposes the version `item` is offered now again.
    ///
    /// # Errors
    ///
    /// A [`Refusal`]: not an operator, off, or nothing offered.
    pub async fn skip(&self, by: impl Into<By<'_>>, item: &ItemRef) -> Result<ItemPrefs, Refusal> {
        let by = by.into();
        self.audited(
            by,
            actions::SKIP,
            &item.to_string(),
            false,
            self.change_prefs(item, |prefs, status| {
                let Some(candidate) = status.and_then(|s| s.candidate.as_ref()) else {
                    return Err(refused(RefusalKind::NotFound, "no version is offered"));
                };
                if !prefs.skipped.contains(&candidate.version) {
                    prefs.skipped.push(candidate.version.clone());
                    // The newest 20 are kept.
                    let extra = prefs.skipped.len().saturating_sub(20);
                    prefs.skipped.drain(..extra);
                }
                Ok(())
            }),
        )
        .await
    }

    /// Keeps `item` at what it runs (`pinned`), or lets it move again.
    ///
    /// # Errors
    ///
    /// A [`Refusal`]: not an operator, or off.
    pub async fn pin(
        &self,
        by: impl Into<By<'_>>,
        item: &ItemRef,
        pinned: bool,
    ) -> Result<ItemPrefs, Refusal> {
        let by = by.into();
        self.audited(
            by,
            actions::PIN,
            &item.to_string(),
            false,
            self.change_prefs(item, |prefs, _| {
                prefs.pinned = pinned;
                Ok(())
            }),
        )
        .await
    }

    /// Turns `item`'s automatic updates on, off, or back to the rules
    /// (`None`).
    ///
    /// # Errors
    ///
    /// A [`Refusal`]: not an operator, or off.
    pub async fn auto(
        &self,
        by: impl Into<By<'_>>,
        item: &ItemRef,
        auto: Option<bool>,
    ) -> Result<ItemPrefs, Refusal> {
        let by = by.into();
        self.audited(
            by,
            actions::AUTO,
            &item.to_string(),
            false,
            self.change_prefs(item, |prefs, _| {
                prefs.auto = auto;
                Ok(())
            }),
        )
        .await
    }

    /// Chooses the monthly window and the quiet nights; `None` keeps each.
    ///
    /// # Errors
    ///
    /// A [`Refusal`]: not an operator, off, or a wrong time.
    pub async fn set_schedule(
        &self,
        principal: &Principal,
        window: Option<Window>,
        nights: Option<Nights>,
    ) -> Result<Overview, Refusal> {
        self.audited(principal, actions::SCHEDULE, "schedule", false, async {
            let (current_window, current_nights) = self.schedule().await?;
            let mut check = self.settings.clone();
            check.window = window.clone().unwrap_or(current_window);
            check.nights = nights.clone().unwrap_or(current_nights);
            check
                .validate()
                .map_err(|reason| refused(RefusalKind::Invalid, reason))?;
            self.change_meta(|meta| {
                meta.window = Some(check.window.clone());
                meta.nights = Some(check.nights.clone());
            })
            .await?;
            self.redecide_all().await?;
            self.overview().await
        })
        .await
    }

    /// Lets updates be applied again after a failure stopped them.
    ///
    /// # Errors
    ///
    /// A [`Refusal`]: not an operator, off, or applying off.
    pub async fn resume(&self, principal: &Principal) -> Result<Overview, Refusal> {
        self.audited(principal, actions::RESUME, "updates", true, async {
            self.change_meta(|meta| meta.stopped = None).await?;
            self.overview().await
        })
        .await
    }

    /// Scans now, as a person asked, and looks at every index at once.
    ///
    /// # Errors
    ///
    /// A [`Refusal`]: not an operator, off, or the store failed.
    pub async fn scan_now(&self, principal: &Principal) -> Result<Scan, Refusal> {
        self.audited(
            principal,
            actions::SCAN,
            "updates",
            false,
            self.scan_all(true),
        )
        .await
    }
}
