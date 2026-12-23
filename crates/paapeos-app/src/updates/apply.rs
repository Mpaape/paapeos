//! Applying: one run at a time, journaled before each step, checked
//! after, put back when it got worse, resumed or undone after a restart.

use super::{actions, refused, By, Updates, ACTOR, RUN_PREFIX};
use paapeos_core::model::AuditOutcome;
use paapeos_core::updates::index::Fit;
use paapeos_core::updates::policy::When;
use paapeos_core::updates::run::{recover, Recovery, Run, RunState, Trigger};
use paapeos_core::updates::slots;
use paapeos_core::updates::view::{ItemStatus, Refusal, RefusalKind};
use paapeos_core::updates::{ImageRef, ItemHealth, ItemRef, ProposedChange, Updater};
use std::sync::Arc;

impl Updates {
    /// Writes `run` to the journal (before the step it names is taken) and
    /// audits the step. An end is audited first: whoever reads that a run
    /// ended finds how in the audit log, and a server that stops in between
    /// tells the end twice, once it goes on with the run, rather than never.
    async fn journal(&self, run: &mut Run, state: RunState) -> Result<(), Refusal> {
        run.state = state;
        run.updated = self.clock.now_unix();
        let told = if state.ended() {
            self.audit_step(run).await
        } else {
            Ok(())
        };
        self.write(&format!("{RUN_PREFIX}{}", run.id), run).await?;
        *self
            .running
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) =
            (!state.ended()).then(|| run.clone());
        if !state.ended() {
            self.audit_step(run).await?;
        }
        told
    }

    async fn audit_step(&self, run: &Run) -> Result<(), Refusal> {
        let outcome = match run.state {
            RunState::Succeeded | RunState::Proposed => AuditOutcome::Succeeded,
            RunState::Failed | RunState::Restored | RunState::Broken => {
                AuditOutcome::Failed(run.detail.clone().unwrap_or_default())
            }
            RunState::Skipped => AuditOutcome::Refused(run.detail.clone().unwrap_or_default()),
            _ => AuditOutcome::Requested,
        };
        let actor = match &run.trigger {
            Trigger::Person { name } | Trigger::Return { name } => name.as_str(),
            Trigger::Night | Trigger::Window => ACTOR,
        };
        let target = format!("{} {} → {}", run.item, run.from, run.to);
        self.record(
            actor,
            &format!("{}.{}", actions::RUN, run.state.as_str()),
            &target,
            outcome,
        )
        .await
    }

    async fn new_run(
        &self,
        status: &ItemStatus,
        from: String,
        to: String,
        version: String,
        trigger: Trigger,
        restore: Option<String>,
    ) -> Result<Run, Refusal> {
        let number = self
            .change_meta(|meta| {
                meta.next_run += 1;
                meta.next_run
            })
            .await?;
        let now = self.clock.now_unix();
        let run = Run {
            id: format!("run-{number:010}"),
            item: status.installed.item.clone(),
            from,
            to,
            version,
            state: RunState::Planned,
            trigger,
            started: now,
            updated: now,
            deadline: None,
            before: None,
            snapshot: None,
            proposal: None,
            fixes: status.fixes.clone(),
            detail: None,
            restore,
        };
        // Written at once, so whoever asked sees it before it starts.
        self.write(&format!("{RUN_PREFIX}{}", run.id), &run).await?;
        Ok(run)
    }

    async fn end(
        &self,
        run: &mut Run,
        state: RunState,
        detail: impl Into<String>,
    ) -> Result<(), Refusal> {
        run.detail = Some(detail.into());
        self.journal(run, state).await?;
        // A version that had to be put back is not offered again.
        if state.stops_the_window() && !matches!(run.trigger, Trigger::Return { .. }) {
            self.skip_version(&run.item, &run.version).await?;
        }
        if state.stops_the_window() {
            self.stop(run).await?;
        }
        Ok(())
    }

    /// Stops every update after `run`, until an operator resumes them, and
    /// says so.
    async fn stop(&self, run: &Run) -> Result<(), Refusal> {
        let reason = format!(
            "{} {} on {}: {}",
            run.id,
            run.state.as_str(),
            run.item,
            run.detail.clone().unwrap_or_default()
        );
        self.change_meta(|meta| meta.stopped = Some(reason)).await?;
        self.alert_failed(run).await;
        Ok(())
    }

    /// Lets go of what `run`'s change held; answers what a person should
    /// know of it.
    async fn finish(&self, updater: &dyn Updater, run: &Run) -> Option<String> {
        self.patiently(self.deadline(), || updater.finish(&run.item))
            .await
            .unwrap_or_else(|error| Some(format!("what it held is still held: {error}")))
    }

    /// Calls `call` until it answers or `deadline` passes, waiting longer
    /// between tries (from the poll interval to 30 s): a cluster's API
    /// that is not up yet after a power cut, or a moment of trouble, must
    /// not end an undo or a recovery.
    async fn patiently<T, F, Fut>(&self, deadline: u64, mut call: F) -> Result<T, String>
    where
        F: FnMut() -> Fut,
        Fut: std::future::Future<Output = paapeos_core::ports::ProviderResult<T>>,
    {
        let mut wait = self.poll;
        loop {
            match call().await {
                Ok(value) => return Ok(value),
                Err(error) if self.clock.now_unix() >= deadline => return Err(error.to_string()),
                Err(_) => {
                    tokio::time::sleep(wait).await;
                    wait = (wait * 2).min(std::time::Duration::from_secs(30));
                }
            }
        }
    }

    /// Adds `version` to what is never offered again for `item`.
    async fn skip_version(&self, item: &ItemRef, version: &str) -> Result<(), Refusal> {
        {
            let _guard = self.write_lock.lock().await;
            let mut prefs = self.prefs(item).await?;
            if prefs.skipped.iter().any(|v| v == version) {
                return Ok(());
            }
            prefs.skipped.push(version.to_string());
            let extra = prefs.skipped.len().saturating_sub(20);
            prefs.skipped.drain(..extra);
            self.write(&format!("{}{item}", super::PREFS_PREFIX), &prefs)
                .await?;
        }
        self.redecide_all().await
    }

    /// Watches `item` until it is no worse than `before`, it fails, or the
    /// deadline passes.
    async fn watch(
        &self,
        updater: &dyn Updater,
        item: &ItemRef,
        before: &ItemHealth,
        deadline: u64,
    ) -> Result<(), String> {
        // Healthy once is not enough: it must stay so for the settling time,
        // with no container of the new version restarting.
        // What says it does not settle is done at its first healthy read.
        let mut settling: Option<(tokio::time::Instant, u64)> = None;
        loop {
            tokio::time::sleep(self.poll).await;
            match updater.health(item).await {
                Ok(health) if health.failing => {
                    return Err(if updater.can_restore() {
                        "an instance of the new version cannot start".to_string()
                    } else {
                        "the change failed".to_string()
                    })
                }
                Ok(health) if health.no_worse_than(before) && !updater.settles() => return Ok(()),
                Ok(health) if health.no_worse_than(before) => match settling {
                    None => settling = Some((tokio::time::Instant::now(), health.restarts)),
                    Some((_, restarts)) if health.restarts > restarts => {
                        return Err(format!(
                            "its containers restarted {} time(s) after it looked healthy",
                            health.restarts - restarts
                        ))
                    }
                    Some((since, _)) if since.elapsed() >= self.settle => return Ok(()),
                    Some(_) => {}
                },
                Ok(health) if settling.is_some() => {
                    return Err(format!(
                        "it stopped being healthy while settling: {} of {} ready",
                        health.ready, health.desired
                    ))
                }
                Ok(health) if self.clock.now_unix() >= deadline => {
                    return Err(format!(
                        "not healthy in time: {} of {} ready{}",
                        health.ready,
                        health.desired,
                        if health.rolled_out {
                            ""
                        } else {
                            ", not rolled out"
                        }
                    ))
                }
                Err(error) if self.clock.now_unix() >= deadline => {
                    return Err(format!("its health cannot be read: {error}"))
                }
                _ => {}
            }
        }
    }

    fn deadline(&self) -> u64 {
        self.clock.now_unix() + self.settings.health_minutes * 60
    }

    /// Puts `run.from` back and watches it; ends `restored` or `broken`, or
    /// `failed` where nothing can be put back. Either stops the window.
    async fn restore(
        &self,
        updater: &dyn Updater,
        run: &mut Run,
        why: String,
    ) -> Result<(), Refusal> {
        if !updater.can_restore() {
            let why = noted(why, self.finish(updater, run).await);
            self.end(run, RunState::Failed, why).await?;
            return self.stop(run).await;
        }
        run.detail = Some(why.clone());
        run.deadline = Some(self.deadline());
        self.journal(run, RunState::Restoring).await?;
        let previous = run.previous().to_string();
        let deadline = run.deadline.unwrap_or(0);
        let item = run.item.clone();
        if let Err(error) = self
            .patiently(deadline, || updater.apply(&item, &previous))
            .await
        {
            return self
                .end(
                    run,
                    RunState::Broken,
                    format!("{why}; putting it back failed: {error}"),
                )
                .await;
        }
        let before = run.before.unwrap_or(ItemHealth {
            ready: 0,
            desired: 0,
            rolled_out: true,
            failing: false,
            restarts: 0,
        });
        match self
            .watch(updater, &run.item, &before, run.deadline.unwrap_or(0))
            .await
        {
            Ok(()) => self.end(run, RunState::Restored, why).await,
            Err(after) => {
                self.end(
                    run,
                    RunState::Broken,
                    format!("{why}; after putting it back: {after}"),
                )
                .await
            }
        }
    }

    /// Verifies a change already made, and restores it when it got worse.
    async fn verify(&self, updater: &dyn Updater, run: &mut Run) -> Result<(), Refusal> {
        run.deadline = Some(self.deadline() + updater.takes().as_secs());
        self.journal(run, RunState::Verifying).await?;
        let before = run.before.unwrap_or(ItemHealth {
            ready: 0,
            desired: 0,
            rolled_out: true,
            failing: false,
            restarts: 0,
        });
        match self
            .watch(updater, &run.item, &before, run.deadline.unwrap_or(0))
            .await
        {
            Ok(()) => {
                run.detail = self.finish(updater, run).await.or(run.detail.take());
                self.journal(run, RunState::Succeeded).await
            }
            Err(why) => self.restore(updater, run, why).await,
        }
    }

    /// Carries a planned run through, holding the run lock.
    async fn carry(&self, status: &ItemStatus, mut run: Run) -> Result<Run, Refusal> {
        let item = status.installed.item.clone();
        self.journal(&mut run, RunState::Planned).await?;
        // Declared in git: propose there, never drift.
        if let Some(managed) = self.settings.managed_for(&item) {
            let Some(proposer) = self.adapters.proposers.get(&managed.forge) else {
                self.end(
                    &mut run,
                    RunState::Skipped,
                    format!("no code forge {}", managed.forge),
                )
                .await?;
                return Ok(run);
            };
            let change = ProposedChange {
                repository: managed.repository.clone(),
                path: managed.path.clone(),
                base: managed.branch.clone(),
                branch: format!(
                    "paapeos/update-{}-{}",
                    item.name,
                    run.version
                        .chars()
                        .map(|c| if c.is_ascii_alphanumeric() || c == '.' {
                            c
                        } else {
                            '-'
                        })
                        .collect::<String>()
                ),
                old: run.from.clone(),
                new: run.to.clone(),
                title: format!("Update {} to {}", item, run.version),
                body: format!(
                    "paapeOS proposes this update.\n\nFrom: `{}`\nTo: `{}`\nFixes: {}\n",
                    run.from,
                    run.to,
                    if run.fixes.is_empty() {
                        "none known".to_string()
                    } else {
                        run.fixes.join(", ")
                    }
                ),
            };
            match proposer.propose(&change).await {
                Ok(url) => {
                    run.proposal = Some(url);
                    self.journal(&mut run, RunState::Proposed).await?;
                }
                Err(error) => {
                    self.end(
                        &mut run,
                        RunState::Failed,
                        format!("the change request failed: {error}"),
                    )
                    .await?;
                }
            }
            return Ok(run);
        }
        let Some(updater) = self.updater_for(&item).cloned() else {
            self.end(&mut run, RunState::Skipped, "nothing here can change it")
                .await?;
            return Ok(run);
        };
        // What its adapter cautions against: an ordered start is never
        // changed here; paapeOS itself only when a person asks.
        if let Some(caution) = status.installed.traits.caution {
            let person = matches!(run.trigger, Trigger::Person { .. } | Trigger::Return { .. });
            if !(caution.person_may() && person) {
                let why = match caution {
                    paapeos_core::updates::Caution::OrderedStart => "its instances start one after the other, so a broken version would block putting the previous one back: update it by hand",
                    paapeos_core::updates::Caution::RunsPaapeos => "it runs paapeOS itself, and nothing would be left to put it back: only a person updates it",
                };
                self.end(&mut run, RunState::Skipped, format!("refused: {why}"))
                    .await?;
                return Ok(run);
            }
        }
        // Putting the previous version back is what a broken lab needs:
        // the lab's, the item's health and the snapshot do not hold it.
        let returning = matches!(run.trigger, Trigger::Return { .. });
        // Nothing starts when the lab is unhealthy.
        if let (Some(lab), false) = (&self.adapters.lab, returning) {
            if let Some(trouble) = lab.trouble(&item).await {
                self.end(
                    &mut run,
                    RunState::Skipped,
                    format!("the lab is not healthy: {trouble}"),
                )
                .await?;
                return Ok(run);
            }
        }
        // What an earlier run could not let go of: no other run goes on now.
        // Where it still cannot, the item reads as changing, and this one is
        // not started.
        let _ = updater.finish(&item).await;
        if let Err(why) = unchanged(updater.as_ref(), &run).await {
            self.end(&mut run, RunState::Skipped, why).await?;
            return Ok(run);
        }
        let before = match updater.health(&item).await {
            Ok(health) if health.healthy() || returning => health,
            Ok(health) => {
                self.end(
                    &mut run,
                    RunState::Skipped,
                    format!(
                        "it is not healthy: {} of {} ready",
                        health.ready, health.desired
                    ),
                )
                .await?;
                return Ok(run);
            }
            Err(error) => {
                self.end(
                    &mut run,
                    RunState::Skipped,
                    format!("its health cannot be read: {error}"),
                )
                .await?;
                return Ok(run);
            }
        };
        run.before = Some(before);
        self.journal(&mut run, RunState::Checked).await?;
        // A snapshot first, for what keeps data.
        if status.installed.traits.stateful && !returning {
            let may_go_without = self
                .settings
                .rule_for(&item)
                .without_snapshot
                .unwrap_or(false);
            match self.adapters.snapshots.iter().find(|s| s.can(&item)) {
                Some(snapshots) => {
                    self.journal(&mut run, RunState::Snapshotting).await?;
                    match snapshots.snapshot(&item, &run.id).await {
                        Ok(name) => run.snapshot = Some(name),
                        // The owner said it may go without one.
                        Err(error) if may_go_without => {
                            run.detail = Some(format!("no snapshot was taken: {error}"));
                        }
                        Err(error) => {
                            self.end(
                                &mut run,
                                RunState::Failed,
                                format!("the snapshot failed: {error}"),
                            )
                            .await?;
                            return Ok(run);
                        }
                    }
                    // It can take minutes, to fail as well: what somebody
                    // changed since is not written over.
                    if let Err(why) = unchanged(updater.as_ref(), &run).await {
                        self.end(&mut run, RunState::Skipped, why).await?;
                        return Ok(run);
                    }
                }
                None if may_go_without => {}
                None => {
                    self.end(
                        &mut run,
                        RunState::Skipped,
                        "it keeps data and nothing can snapshot it: refused (a rule may allow it with without_snapshot = true)",
                    )
                    .await?;
                    return Ok(run);
                }
            }
        }
        self.journal(&mut run, RunState::Applying).await?;
        if let Err(error) = updater.apply(&item, &run.to).await {
            // Did it happen anyway?
            let current = updater.current(&item).await;
            let same = |text: &str| {
                current
                    .as_ref()
                    .is_ok_and(|current| ImageRef::same(current, text))
            };
            // Where nothing can be put back, a refused change is one that was
            // never asked for.
            if same(&run.from) || !updater.can_restore() {
                let note = self.finish(updater.as_ref(), &run).await;
                self.end(
                    &mut run,
                    RunState::Failed,
                    noted(format!("the change was refused: {error}"), note),
                )
                .await?;
                return Ok(run);
            }
            if !same(&run.to) {
                self.restore(
                    updater.as_ref(),
                    &mut run,
                    format!("the change failed: {error}"),
                )
                .await?;
                return Ok(run);
            }
        }
        self.verify(updater.as_ref(), &mut run).await?;
        Ok(run)
    }

    /// Starts a run of `status` toward its candidate; waits for its end.
    pub(super) async fn update(
        &self,
        status: &ItemStatus,
        trigger: Trigger,
    ) -> Result<Run, Refusal> {
        let run = self.update_started(status, trigger).await?;
        self.carry(status, run).await
    }

    /// Updates `item` now, as an operator asked; the run goes on after the
    /// answer, which is the run as planned.
    ///
    /// # Errors
    ///
    /// A [`Refusal`]: not an operator, read-only, nothing to apply, or
    /// another run going on.
    pub async fn apply_now(
        self: &Arc<Self>,
        by: impl Into<By<'_>>,
        item: &ItemRef,
    ) -> Result<Run, Refusal> {
        let by = by.into();
        self.audited(by, actions::APPLY, &item.to_string(), true, async {
            let status = self.item(item).await?;
            let guard = self.run_lock.clone_lock()?;
            let this = self.clone();
            let trigger = Trigger::Person {
                name: by.who.name.clone(),
            };
            let (tx, rx) = tokio::sync::oneshot::channel();
            tokio::spawn(async move {
                let _guard = guard;
                let _ = this.update_reporting(&status, trigger, tx).await;
            });
            rx.await
                .unwrap_or_else(|_| Err(refused(RefusalKind::Unavailable, "the run stopped")))
        })
        .await
    }

    /// Runs `status` and sends the run once it is planned (or the refusal).
    async fn update_reporting(
        &self,
        status: &ItemStatus,
        trigger: Trigger,
        tx: tokio::sync::oneshot::Sender<Result<Run, Refusal>>,
    ) -> Result<Run, Refusal> {
        let started = self.update_started(status, trigger).await;
        match started {
            Ok(run) => {
                let _ = tx.send(Ok(run.clone()));
                self.carry(status, run).await
            }
            Err(refusal) => {
                let _ = tx.send(Err(refusal.clone()));
                Err(refusal)
            }
        }
    }

    async fn update_started(&self, status: &ItemStatus, trigger: Trigger) -> Result<Run, Refusal> {
        let Some(candidate) = &status.candidate else {
            return Err(refused(RefusalKind::NotFound, "it is up to date"));
        };
        if candidate.target.is_empty() || !status.appliable {
            return Err(refused(
                RefusalKind::Conflict,
                "nothing here can apply this update: it is shown for a person to do",
            ));
        }
        // Asked again now: the server may be another version since the scan.
        if self.looks.fits(Some(candidate)) != Fit::Fits {
            return Err(refused(
                RefusalKind::Conflict,
                format!(
                    "{} {} does not work with this version of paapeOS",
                    status.installed.item, candidate.version
                ),
            ));
        }
        let (from, restore) = match &status.installed.installed {
            paapeos_core::updates::Installed::App { exact, .. }
            | paapeos_core::updates::Installed::Program { exact, .. } => (exact.clone(), None),
            paapeos_core::updates::Installed::Image { image, running } => (
                image.to_string(),
                // An unpinned tag may have moved since: what ran is the tag
                // at the digest it ran.
                match (&image.digest, running) {
                    (None, Some(digest)) => Some(image.pinned(None, digest).to_string()),
                    _ => None,
                },
            ),
            paapeos_core::updates::Installed::Packages(report) => (report.runs().to_string(), None),
            paapeos_core::updates::Installed::Paapeos { .. } => {
                return Err(refused(
                    RefusalKind::Conflict,
                    "nothing here applies updates of paapeOS itself",
                ))
            }
        };
        self.new_run(
            status,
            from,
            candidate.target.clone(),
            candidate.version.clone(),
            trigger,
            restore,
        )
        .await
    }

    /// Puts back the version `item` ran before its last successful update,
    /// as an operator asked.
    ///
    /// # Errors
    ///
    /// A [`Refusal`]: not an operator, read-only, no update to return from,
    /// or another run going on.
    pub async fn restore_now(
        self: &Arc<Self>,
        by: impl Into<By<'_>>,
        item: &ItemRef,
    ) -> Result<Run, Refusal> {
        let by = by.into();
        self.audited(by, actions::RESTORE, &item.to_string(), true, async {
            let updater = self.updater_for(item);
            if let Some(why) = updater.and_then(|updater| updater.never_returns()) {
                return Err(refused(RefusalKind::Conflict, why));
            }
            let last = self
                .runs(Some(item), 50)
                .await?
                .into_iter()
                .find(|r| r.state == RunState::Succeeded)
                .ok_or_else(|| refused(RefusalKind::NotFound, "no update of it to return from"))?;
            let mut status = self.item(item).await?;
            status.fixes.clear();
            if self.settings.managed_for(item).is_none() && self.updater_for(item).is_none() {
                return Err(refused(RefusalKind::Conflict, "nothing here can change it"));
            }
            let guard = self.run_lock.clone_lock()?;
            // The version a person returned from is not offered again.
            self.skip_version(item, &last.version).await?;
            let run = self
                .new_run(
                    &status,
                    last.to.clone(),
                    last.previous().to_string(),
                    format!("back from {}", last.version),
                    Trigger::Return {
                        name: by.who.name.clone(),
                    },
                    None,
                )
                .await?;
            let this = self.clone();
            let planned = run.clone();
            tokio::spawn(async move {
                let _guard = guard;
                let _ = this.carry(&status, run).await;
            });
            Ok(planned)
        })
        .await
    }

    /// Finishes or undoes every run a stopped server left unfinished, in
    /// the background; answers how many it found.
    ///
    /// # Errors
    ///
    /// When the state store cannot be read.
    pub async fn recover(self: &Arc<Self>) -> Result<usize, Refusal> {
        let unfinished: Vec<Run> = self
            .runs(None, usize::MAX)
            .await?
            .into_iter()
            .filter(|run| !run.state.ended())
            .collect();
        let found = unfinished.len();
        if found == 0 {
            return Ok(0);
        }
        let guard = self.run_lock.clone_lock()?;
        let this = self.clone();
        tokio::spawn(async move {
            let _guard = guard;
            for run in unfinished {
                if let Err(error) = this.resume_run(run).await {
                    tracing::warn!(%error, "[updates]: a run could not be recovered");
                }
            }
        });
        Ok(found)
    }

    async fn resume_run(&self, mut run: Run) -> Result<(), Refusal> {
        let Some(updater) = self.updater_for(&run.item).cloned() else {
            return self
                .end(
                    &mut run,
                    RunState::Broken,
                    "found unfinished after a restart, and nothing here can read it now",
                )
                .await;
        };
        let item = run.item.clone();
        let current = match self
            .patiently(self.deadline(), || updater.current(&item))
            .await
        {
            Ok(current) => current,
            Err(error) => {
                return self
                    .end(
                        &mut run,
                        RunState::Broken,
                        format!("found unfinished after a restart, and it cannot be read: {error}"),
                    )
                    .await
            }
        };
        // Compared as images, however the cluster writes them; what a
        // restore writes counts as what it ran.
        let current = if ImageRef::same(&current, &run.to) {
            run.to.clone()
        } else if ImageRef::same(&current, &run.from) || ImageRef::same(&current, run.previous()) {
            run.from.clone()
        } else {
            current
        };
        let next = match recover(run.state, &current, &run.from, &run.to) {
            // Nothing is put back there: a run that was being verified ends
            // as one that went wrong, and an earlier one asked for nothing.
            Some(Recovery::Abandon | Recovery::Restore) if !updater.can_restore() => {
                Some(if run.state == RunState::Verifying {
                    Recovery::Restore
                } else {
                    Recovery::Abandon
                })
            }
            next => next,
        };
        match next {
            None => Ok(()),
            Some(Recovery::Abandon) => {
                let note = self.finish(updater.as_ref(), &run).await;
                let why = "the server stopped before the change was made".to_string();
                self.end(&mut run, RunState::Failed, noted(why, note)).await
            }
            Some(Recovery::Verify) => self.verify(updater.as_ref(), &mut run).await,
            Some(Recovery::Restore) => {
                let why = format!("the server stopped in the middle ({})", run.state.as_str());
                self.restore(updater.as_ref(), &mut run, why).await
            }
        }
    }

    /// One pass of the background loop: scans when due, applies what the
    /// night or the window holds, and sends the monthly summary.
    pub async fn tick(self: &Arc<Self>) {
        if !self.settings.enabled {
            return;
        }
        let now = self.clock.now_unix();
        if self.scan_due(now).await {
            if let Err(error) = self.scan().await {
                tracing::warn!(%error, "[updates]: the scan failed");
            }
        }
        self.summarise(now).await;
        if !self.settings.apply {
            return;
        }
        let Ok(meta) = self.meta().await else {
            return;
        };
        if meta.stopped.is_some() {
            return;
        }
        let Ok((window, nights)) = self.schedule().await else {
            return;
        };
        let w = slots::window(&window, now);
        let n = slots::night(&nights, now);
        let (in_window, in_night) = (w.holds(now), n.holds(now));
        if !in_window && !in_night {
            return;
        }
        let since = if in_window { w.start } else { n.start };
        let Ok(Some(scan)) = self.last_scan().await else {
            return;
        };
        let Ok(guard) = self.run_lock.clone_lock() else {
            return;
        };
        let recent = self.runs(None, 500).await.unwrap_or_default();
        for scanned in scan.items {
            // Decided again from a person's choices as they are now: a pin,
            // a skip or a postponement made since the scan holds.
            let mut status = scanned;
            match self.prefs(&status.installed.item).await {
                Ok(prefs) => status.prefs = prefs,
                Err(_) => continue,
            }
            self.redecide(&mut status, w, n, self.clock.now_unix());
            let due = match status.decision.when {
                When::Tonight => true,
                When::Window => in_window,
                _ => false,
            };
            let Some(candidate) = &status.candidate else {
                continue;
            };
            let tried = recent.iter().any(|r| {
                r.item == status.installed.item && r.to == candidate.target && r.started >= since
            });
            if !due || tried {
                continue;
            }
            let trigger = if in_window {
                Trigger::Window
            } else {
                Trigger::Night
            };
            if let Err(error) = self.update(&status, trigger).await {
                tracing::info!(item = %status.installed.item, %error, "[updates]: not applied");
            }
            if matches!(self.meta().await, Ok(meta) if meta.stopped.is_some())
                || self.clock.now_unix() >= if in_window { w.end } else { n.end }
            {
                break;
            }
        }
        drop(guard);
    }
}

/// Whether the item of `run` still runs what the run starts from; else why
/// not.
async fn unchanged(updater: &dyn Updater, run: &Run) -> Result<(), String> {
    match updater.current(&run.item).await {
        Ok(current) if ImageRef::same(&current, &run.from) => Ok(()),
        Ok(current) => Err(format!(
            "it runs {current} now, not what was scanned: scan again"
        )),
        Err(error) => Err(format!("it cannot be read: {error}")),
    }
}

/// `why`, with what a person should know besides.
fn noted(why: String, note: Option<String>) -> String {
    match note {
        Some(note) => format!("{why}: {note}"),
        None => why,
    }
}

/// The run lock, held as an owned guard so a spawned run keeps it.
trait CloneLock {
    fn clone_lock(&self) -> Result<tokio::sync::OwnedMutexGuard<()>, Refusal>;
}

impl CloneLock for Arc<tokio::sync::Mutex<()>> {
    fn clone_lock(&self) -> Result<tokio::sync::OwnedMutexGuard<()>, Refusal> {
        self.clone().try_lock_owned().map_err(|_| {
            refused(
                RefusalKind::Conflict,
                "another update is going on: one at a time",
            )
        })
    }
}
