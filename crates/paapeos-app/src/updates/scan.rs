//! Scanning: what is installed, what is newer, what is vulnerable.

use super::{indexes, Looked, Updates, SCAN_KEY};
use paapeos_core::updates::index::Fit;
use paapeos_core::updates::packages::{Package, PackageReport, NOTHING_WAITS};
use paapeos_core::updates::policy::{Candidate, Decision, When, Why};
use paapeos_core::updates::ports::PackageQuery;
use paapeos_core::updates::slots;
use paapeos_core::updates::version::{self, ChangeClass, Track};
use paapeos_core::updates::view::{ItemStatus, Refusal, Scan, SourceOutcome};
use paapeos_core::updates::{
    Advisory, Coverage, ImageRef, Installed, InstalledItem, SCOPE_LIBRARIES,
};
use std::collections::{BTreeMap, BTreeSet};

/// Where what an image holds is kept, by digest.
const CONTENTS_PREFIX: &str = "updates.contents/";
/// The same, for what this version of the reader reads: what an older one
/// kept is read again, and forgotten.
const CONTENTS_KEPT: &str = "updates.contents/v2/";

/// What reading an image's contents gave, as it is kept.
#[derive(serde::Serialize, serde::Deserialize)]
enum Kept {
    Read(Result<PackageReport, Coverage>),
}

/// The most advisories one item keeps.
const ADVISORIES_MAX: usize = 500;
/// The longest outside text kept.
const TEXT_MAX: usize = 300;

pub(super) fn clean(text: &str) -> String {
    text.chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .take(TEXT_MAX)
        .collect()
}

fn short(digest: &str) -> &str {
    let hex = digest.strip_prefix("sha256:").unwrap_or(digest);
    &hex[..hex.len().min(12)]
}

/// What one scan learns along the way, so each repository and image is
/// asked once.
#[derive(Default)]
struct Pass {
    tags: BTreeMap<String, Result<Vec<String>, String>>,
    digests: BTreeMap<(String, String), Result<String, String>>,
    contents: BTreeMap<String, Result<PackageReport, Coverage>>,
    outcomes: BTreeMap<String, SourceOutcome>,
    looks: BTreeMap<String, Looked>,
}

impl Pass {
    fn note(&mut self, name: &str, result: Result<(), String>) {
        let entry = self
            .outcomes
            .entry(name.to_string())
            .or_insert(SourceOutcome {
                name: name.to_string(),
                ok: true,
                detail: None,
            });
        if let Err(detail) = result {
            entry.ok = false;
            entry.detail.get_or_insert(clean(&detail));
        }
    }
}

/// The advisories affecting what a report holds.
struct Affecting {
    advisories: Vec<Advisory>,
    /// Why they are not all there may be, when they are not.
    lacks: Option<String>,
    /// Whether they are all there are for the system's own packages,
    /// whatever is missing of its libraries.
    system: bool,
}

/// The name advisories know a package by: distributions name the source one.
fn known_as(package: &Package) -> &str {
    package.source.as_ref().unwrap_or(&package.name)
}

impl Updates {
    async fn tags(&self, pass: &mut Pass, image: &ImageRef) -> Result<Vec<String>, String> {
        let key = format!("{}/{}", image.registry, image.repository);
        if let Some(found) = pass.tags.get(&key) {
            return found.clone();
        }
        let Some(registry) = &self.adapters.registry else {
            return Err("no registry adapter".to_string());
        };
        let result = registry.tags(image).await.map_err(|e| e.to_string());
        pass.note(
            "registry",
            result.as_ref().map(|_| ()).map_err(Clone::clone),
        );
        pass.tags.insert(key, result.clone());
        result
    }

    async fn digest(&self, pass: &mut Pass, image: &ImageRef, tag: &str) -> Result<String, String> {
        let key = (
            format!("{}/{}", image.registry, image.repository),
            tag.to_string(),
        );
        if let Some(found) = pass.digests.get(&key) {
            return found.clone();
        }
        let Some(registry) = &self.adapters.registry else {
            return Err("no registry adapter".to_string());
        };
        let result = registry.digest(image, tag).await.map_err(|e| e.to_string());
        pass.note(
            "registry",
            result.as_ref().map(|_| ()).map_err(Clone::clone),
        );
        pass.digests.insert(key, result.clone());
        result
    }

    /// What `image` could become under `track`; the error says why newer
    /// versions were not looked for.
    async fn image_candidate(
        &self,
        pass: &mut Pass,
        image: &ImageRef,
        running: Option<&str>,
        track: Track,
    ) -> Result<Option<Candidate>, String> {
        if !self.settings.sources.registries || self.adapters.registry.is_none() {
            return Err("registries are not asked: [updates.sources] registries is off".into());
        }
        if track == Track::None {
            return Ok(None);
        }
        let tag = image.tag_or_latest().to_string();
        let current = image.digest.as_deref().or(running);
        if version::is_floating(&tag) {
            let latest = self.digest(pass, image, &tag).await?;
            return Ok(Some(match current {
                // Not pinned: pin it to what it runs (or what the tag is).
                _ if image.digest.is_none() => {
                    let digest = running.unwrap_or(&latest);
                    Candidate {
                        class: ChangeClass::Pin,
                        version: format!("{tag}@{}", short(digest)),
                        target: image.pinned(Some(&tag), digest).to_string(),
                        beyond: None,
                        server: None,
                    }
                }
                Some(digest) if digest != latest => Candidate {
                    class: ChangeClass::Digest,
                    version: format!("{tag}@{}", short(&latest)),
                    target: image.pinned(Some(&tag), &latest).to_string(),
                    beyond: None,
                    server: None,
                },
                _ => return Ok(None),
            }));
        }
        let tags = self.tags(pass, image).await?;
        let beyond = version::newest_of_all(&tag, &tags).map(|(t, _)| t);
        if let Some((newer, class)) = version::newest(&tag, &tags, track) {
            let digest = self.digest(pass, image, &newer).await?;
            return Ok(Some(Candidate {
                class,
                version: newer.clone(),
                target: image.pinned(Some(&newer), &digest).to_string(),
                beyond: beyond.filter(|b| *b != newer),
                server: None,
            }));
        }
        // No newer tag the track follows: the same tag, rebuilt?
        let latest = self.digest(pass, image, &tag).await?;
        Ok(match current {
            Some(digest) if digest != latest => Some(Candidate {
                class: ChangeClass::Digest,
                version: format!("{tag}@{}", short(&latest)),
                target: image.pinned(Some(&tag), &latest).to_string(),
                beyond,
                server: None,
            }),
            _ => beyond.map(|b| Candidate {
                // Only beyond the track: told, never applied.
                class: ChangeClass::Major,
                version: b.clone(),
                target: String::new(),
                beyond: Some(b),
                server: None,
            }),
        }
        .filter(|c| !c.target.is_empty()))
    }

    async fn image_packages(
        &self,
        pass: &mut Pass,
        image: &ImageRef,
        digest: &str,
    ) -> Result<PackageReport, Coverage> {
        if !self.settings.sources.image_contents {
            return Err(Coverage::NotChecked);
        }
        let Some(contents) = &self.adapters.contents else {
            return Err(Coverage::NotChecked);
        };
        if let Some(found) = pass.contents.get(digest) {
            return found.clone();
        }
        // An image's contents never change under one digest: what a scan
        // read is kept, so the layers are downloaded once.
        let key = format!("{CONTENTS_KEPT}{digest}");
        if let Ok(Some(Kept::Read(result))) = self.read::<Kept>(&key).await {
            pass.contents.insert(digest.to_string(), result.clone());
            return result;
        }
        let result = contents.packages(image, digest).await;
        if let Err(Coverage::Failed { reason }) = &result {
            pass.note("image_contents", Err(reason.clone()));
        } else {
            pass.note("image_contents", Ok(()));
            // A failure is tried again next time; anything else is kept.
            let _ = self.write(&key, &Kept::Read(result.clone())).await;
        }
        pass.contents.insert(digest.to_string(), result.clone());
        result
    }

    /// Forgets the contents of images no item runs or could become, and
    /// those an older reader kept.
    async fn forget_contents(&self, used: &BTreeSet<String>) {
        let Ok(keys) = self.state.keys(CONTENTS_PREFIX).await else {
            return;
        };
        for key in keys {
            if !key
                .strip_prefix(CONTENTS_KEPT)
                .is_some_and(|digest| used.contains(digest))
            {
                let _ = self.state.delete(&key).await;
            }
        }
    }

    /// The advisories affecting the packages of `report`, or why they could
    /// not be told.
    async fn affecting(
        &self,
        pass: &mut Pass,
        report: &PackageReport,
    ) -> Result<Affecting, Coverage> {
        if !self.settings.sources.osv {
            return Err(Coverage::NotChecked);
        }
        let Some(source) = &self.adapters.advisories else {
            return Err(Coverage::NotChecked);
        };
        let mut seen = BTreeSet::new();
        let queries: Vec<PackageQuery> = report
            .packages
            .iter()
            .map(|p| PackageQuery {
                os: report.os.clone(),
                ecosystem: p.ecosystem,
                name: known_as(p).to_string(),
                version: p.version.clone(),
            })
            // An image of Node's repeats the same library many times over.
            .filter(|q| seen.insert((q.ecosystem, q.name.clone(), q.version.clone())))
            .collect();
        if queries.is_empty() {
            return Err(Coverage::Unsupported {
                reason: "no packages found".to_string(),
            });
        }
        match source.affecting(&queries).await {
            Ok(answers) => {
                pass.note("osv", Ok(()));
                let uncovered = format!(
                    "the advisory source does not cover {} {}",
                    report.os.id, report.os.version_id
                );
                if answers.iter().all(Option::is_none) {
                    return Err(Coverage::Unsupported { reason: uncovered });
                }
                let mut lacks: Vec<String> = report.unread.iter().map(|u| clean(u)).collect();
                // Only libraries were answered for.
                if answers.iter().any(Option::is_none) {
                    lacks.push(format!("{uncovered}: its system packages were not checked"));
                }
                if !answers.iter().flatten().all(|f| f.complete) {
                    lacks.push("the advisory source had more than one scan reads".to_string());
                }
                let system = !report.format.is_empty()
                    && queries
                        .iter()
                        .zip(&answers)
                        .filter(|(query, _)| query.ecosystem.is_none())
                        .all(|(_, answer)| answer.as_ref().is_some_and(|f| f.complete));
                let mut found: Vec<Advisory> = Vec::new();
                for advisory in answers.into_iter().flatten().flat_map(|f| f.advisories) {
                    if !found.iter().any(|a| a.id == advisory.id) {
                        found.push(advisory);
                    }
                }
                Ok(Affecting {
                    advisories: found,
                    lacks: (!lacks.is_empty()).then(|| lacks.join("; ")),
                    system,
                })
            }
            Err(error) => {
                pass.note("osv", Err(error.to_string()));
                Err(Coverage::Failed {
                    reason: clean(&error.to_string()),
                })
            }
        }
    }

    /// The coverage of a check of `scope`, full unless something `lacks`.
    fn checked(&self, scope: &str, lacks: Option<String>) -> Coverage {
        let at = self.clock.now_unix();
        match lacks {
            None => Coverage::Checked {
                at,
                scope: scope.to_string(),
            },
            Some(reason) => Coverage::Partial {
                at,
                reason: clean(&reason),
            },
        }
    }

    /// Adds what the exploit sources say to every advisory.
    async fn enrich(&self, pass: &mut Pass, statuses: &mut [ItemStatus]) {
        let cves: BTreeSet<String> = statuses
            .iter()
            .flat_map(|s| s.advisories.iter().flat_map(Advisory::cves))
            .collect();
        if cves.is_empty() {
            return;
        }
        let cves: Vec<String> = cves.into_iter().collect();
        for (name, source) in &self.adapters.signals {
            let on = match name.as_str() {
                "kev" => self.settings.sources.kev,
                "epss" => self.settings.sources.epss,
                _ => true,
            };
            if !on {
                continue;
            }
            match source.signals(&cves).await {
                Ok(signals) => {
                    pass.note(name, Ok(()));
                    for advisory in statuses.iter_mut().flat_map(|s| s.advisories.iter_mut()) {
                        for cve in advisory.cves() {
                            if let Some(signal) = signals.get(&cve) {
                                if signal.exploited.is_some() {
                                    advisory.exploited = Some(
                                        advisory.exploited == Some(true)
                                            || signal.exploited == Some(true),
                                    );
                                }
                                if let Some(epss) = signal.epss {
                                    advisory.epss = Some(advisory.epss.unwrap_or(0).max(epss));
                                }
                            }
                        }
                    }
                }
                Err(error) => pass.note(name, Err(error.to_string())),
            }
        }
    }

    /// The status of one item, before the decision.
    async fn status_of(&self, pass: &mut Pass, installed: InstalledItem) -> ItemStatus {
        let item = installed.item.clone();
        let prefs = self.prefs(&item).await.unwrap_or_default();
        let rule = self.settings.rule_for(&item);
        let track = prefs.track.or(rule.track).unwrap_or_default();
        let mut status = ItemStatus {
            installed: installed.clone(),
            candidate: None,
            fit: Fit::Fits,
            advisories: Vec::new(),
            fixes: Vec::new(),
            coverage: Coverage::NotChecked,
            newer_error: None,
            decision: Decision {
                when: When::UpToDate,
                why: Why::UpToDate,
                urgent: false,
            },
            next: None,
            appliable: false,
            managed: false,
            prefs,
        };
        match &installed.installed {
            Installed::Image { image, running } => {
                match self
                    .image_candidate(pass, image, running.as_deref(), track)
                    .await
                {
                    Ok(candidate) => {
                        status.candidate = candidate;
                        if status.candidate_is_same() {
                            status.candidate = None;
                        }
                    }
                    Err(reason) => status.newer_error = Some(clean(&reason)),
                }
                let current = image.digest.clone().or_else(|| running.clone());
                let Some(digest) = current else {
                    status.coverage = Coverage::Unsupported {
                        reason: "the digest it runs is not known".to_string(),
                    };
                    return status;
                };
                // The packages only the system has.
                let mut system: BTreeSet<String> = BTreeSet::new();
                let now = match self.image_packages(pass, image, &digest).await {
                    Ok(report) => {
                        let (own, libraries): (Vec<_>, Vec<_>) =
                            report.packages.iter().partition(|p| p.ecosystem.is_none());
                        system.extend(own.into_iter().map(|p| known_as(p).to_string()));
                        for library in libraries {
                            system.remove(known_as(library));
                        }
                        self.affecting(pass, &report).await
                    }
                    Err(coverage) => Err(coverage),
                };
                match now {
                    Ok(found) => {
                        status.coverage = self.checked(SCOPE_LIBRARIES, found.lacks);
                        status.advisories = found.advisories;
                    }
                    Err(coverage) => status.coverage = coverage,
                }
                // Which of them the candidate fixes: those it does not have. A
                // library that was not read in it may still be there, but that
                // says nothing against its system's packages.
                if let (Some(candidate), false) = (&status.candidate, status.advisories.is_empty())
                {
                    if let Ok(target) = candidate.target.parse::<ImageRef>() {
                        if let Some(new_digest) = target.digest.clone() {
                            if let Ok(report) =
                                self.image_packages(pass, &target, &new_digest).await
                            {
                                if let Ok(after) = self.affecting(pass, &report).await {
                                    status.fixes = status
                                        .advisories
                                        .iter()
                                        .filter(|a| {
                                            after.lacks.is_none()
                                                || (after.system && system.contains(&a.package))
                                        })
                                        .filter(|a| !after.advisories.iter().any(|b| b.id == a.id))
                                        .map(|a| a.name().to_string())
                                        .collect();
                                }
                            }
                        }
                    }
                }
            }
            Installed::Packages(report) => {
                match self.affecting(pass, report).await {
                    Ok(found) => {
                        status.coverage = self.checked("os_packages", found.lacks);
                        status.advisories = found.advisories;
                    }
                    Err(coverage) => status.coverage = coverage,
                }
                if report.pending_unknown {
                    status.newer_error = Some(
                        "the machine's package manager could not say which updates wait: its lists were never refreshed, or it failed"
                            .to_string(),
                    );
                }
                let pending: Vec<_> = report.pending.iter().filter(|p| p.security).collect();
                // Empty where the machine's administrator allows nothing, or
                // where asking would find nothing to install.
                let target = if report.can_apply && report.runs() != NOTHING_WAITS {
                    NOTHING_WAITS.to_string()
                } else {
                    String::new()
                };
                let fixable: Vec<String> = status
                    .advisories
                    .iter()
                    .filter(|a| !a.fixed.is_empty())
                    .map(|a| a.name().to_string())
                    .collect();
                if pending.is_empty() && !fixable.is_empty() {
                    // The advisories name versions that fix them: updating
                    // the system's packages would.
                    status.candidate = Some(Candidate {
                        class: ChangeClass::Patch,
                        version: format!("{} fixed versions", fixable.len()),
                        target,
                        beyond: None,
                        server: None,
                    });
                    status.fixes = fixable;
                } else if !pending.is_empty() {
                    status.candidate = Some(Candidate {
                        class: ChangeClass::Patch,
                        version: format!("{} security updates", pending.len()),
                        target,
                        beyond: None,
                        server: None,
                    });
                    // Advisories name source packages, the package manager
                    // the ones built from them.
                    let names: BTreeSet<&str> = pending.iter().map(|p| p.name.as_str()).collect();
                    let sources: BTreeSet<&str> = report
                        .packages
                        .iter()
                        .filter(|p| names.contains(p.name.as_str()))
                        .map(|p| p.source.as_ref().unwrap_or(&p.name).as_str())
                        .collect();
                    status.fixes = status
                        .advisories
                        .iter()
                        .filter(|a| sources.contains(a.package.as_str()))
                        .map(|a| a.name().to_string())
                        .collect();
                }
            }
            Installed::Paapeos { version } => {
                status.coverage = Coverage::Unsupported {
                    reason: "paapeOS's own dependencies are checked where it is built".to_string(),
                };
                if let Some(image) = self
                    .settings
                    .self_image
                    .as_deref()
                    .and_then(|i| i.parse::<ImageRef>().ok())
                {
                    if self.settings.sources.registries {
                        match self.tags(pass, &image).await {
                            Ok(tags) => {
                                status.candidate =
                                    version::newest_of_all(version, &tags).map(|(newer, class)| {
                                        Candidate {
                                            class,
                                            version: newer.clone(),
                                            target: String::new(),
                                            beyond: None,
                                            server: None,
                                        }
                                    });
                            }
                            Err(reason) => status.newer_error = Some(clean(&reason)),
                        }
                    }
                } else {
                    match indexes::server_offer(&pass.looks, version, track) {
                        Ok(candidate) => status.candidate = candidate,
                        Err(reason) => status.newer_error = Some(clean(&reason)),
                    }
                }
            }
            Installed::App { version, .. } | Installed::Program { version, .. } => {
                status.coverage = Coverage::Unsupported {
                    reason: "nothing this build reads lists what an app or a program is made of"
                        .to_string(),
                };
                match indexes::offer(&pass.looks, &installed, version, track) {
                    Ok(candidate) => status.candidate = candidate,
                    Err(reason) => status.newer_error = Some(clean(&reason)),
                }
            }
        }
        status.advisories.truncate(ADVISORIES_MAX);
        for advisory in &mut status.advisories {
            advisory.summary = clean(&advisory.summary);
        }
        status
    }

    /// Scans everything now, and keeps the result. An index is looked at
    /// only when its look is [due](Updates::look).
    ///
    /// # Errors
    ///
    /// When updates are off, or the state store cannot be written.
    pub async fn scan(&self) -> Result<Scan, Refusal> {
        self.scan_all(false).await
    }

    /// Scans; looks at every index when `force`d.
    pub(super) async fn scan_all(&self, force: bool) -> Result<Scan, Refusal> {
        if !self.settings.enabled {
            return Err(super::refused(
                paapeos_core::updates::view::RefusalKind::Disabled,
                "updates are off: turn on [updates] enabled",
            ));
        }
        let mut pass = Pass {
            looks: self.look(force).await?,
            ..Pass::default()
        };
        let looked: Vec<_> = pass
            .looks
            .iter()
            .map(|(id, looked)| (format!("index:{id}"), looked.error.clone()))
            .collect();
        for (name, error) in looked {
            pass.note(&name, error.map_or(Ok(()), Err));
        }
        let mut installed = Vec::new();
        for (name, inventory) in &self.adapters.inventories {
            let label = format!("inventory:{name}");
            match inventory.installed().await {
                Ok(items) => {
                    pass.note(&label, Ok(()));
                    installed.extend(items.into_iter().filter(|i| i.item.is_valid()));
                }
                Err(error) => pass.note(&label, Err(error.to_string())),
            }
        }
        installed.sort_by(|a, b| a.item.cmp(&b.item));
        installed.dedup_by(|a, b| a.item == b.item);
        let mut statuses = Vec::with_capacity(installed.len());
        for item in installed {
            statuses.push(self.status_of(&mut pass, item).await);
        }
        self.enrich(&mut pass, &mut statuses).await;
        let now = self.clock.now_unix();
        let (window, nights) = self.schedule().await?;
        let (w, n) = (slots::window(&window, now), slots::night(&nights, now));
        let scan = {
            // A person's choices are read again under the lock their
            // changes take, so one made while this scan ran is kept.
            let _guard = self.write_lock.lock().await;
            let prefs = self.all_prefs().await?;
            for status in &mut statuses {
                status.prefs = prefs
                    .get(&status.installed.item.to_string())
                    .cloned()
                    .unwrap_or_default();
                self.redecide(status, w, n, now);
            }
            let scan = Scan {
                at: now,
                items: statuses,
                sources: pass.outcomes.into_values().collect(),
            };
            self.write(SCAN_KEY, &scan).await?;
            scan
        };
        if self.settings.sources.image_contents {
            let used: BTreeSet<String> = pass.contents.keys().cloned().collect();
            self.forget_contents(&used).await;
        }
        self.alert_exploited(&scan).await;
        self.announce(&scan).await;
        Ok(scan)
    }

    /// Whether a scan is due at `now`.
    pub(crate) async fn scan_due(&self, now: u64) -> bool {
        match self.last_scan().await {
            Ok(Some(scan)) => now >= scan.at + self.settings.scan_hours * 3600,
            Ok(None) => true,
            Err(_) => false,
        }
    }
}
