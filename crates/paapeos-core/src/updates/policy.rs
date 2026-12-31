//! What to do about an item, by risk and policy: tonight, at the monthly
//! window, or only when a person asks. A pure function, [`decide`].

use super::index::{Fit, ServerRange};
use super::settings::Rule;
use super::version::{ChangeClass, Track};
use super::{Advisory, InstalledItem, Severity};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// The exploit prediction, in thousandths, from which a high advisory is
/// urgent.
pub const LIKELY_EXPLOITED: u16 = 500;

/// A person's choices about one item; they override the rules.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ItemPrefs {
    /// Updated without a person (`None`: as the rules say).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto: Option<bool>,
    /// How far it follows newer versions (`None`: as the rules say).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub track: Option<Track>,
    /// Kept at the version it has.
    #[serde(default)]
    pub pinned: bool,
    /// Versions never proposed again.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub skipped: Vec<String>,
    /// Nothing is applied before this time.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub postponed_until: Option<u64>,
}

impl ItemPrefs {
    /// Whether nothing was chosen.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        *self == ItemPrefs::default()
    }
}

/// What an item could become.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Candidate {
    /// How big a change it is.
    pub class: ChangeClass,
    /// The version people read (`1.25.4`, or the tag for a digest).
    pub version: String,
    /// What is applied, exactly (`registry/repo:1.25.4@sha256:...`).
    pub target: String,
    /// The newest version that exists, when the rule does not follow it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub beyond: Option<String>,
    /// The server versions it works with, for a version from an index.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub server: Option<ServerRange>,
}

/// When an item is updated.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum When {
    /// Nothing to do.
    UpToDate,
    /// At the next quiet night.
    Tonight,
    /// At the next monthly window.
    Window,
    /// Only when a person asks.
    Manual,
    /// Not now: pinned, skipped, postponed, or not for this server.
    Held,
}

/// Why.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Why {
    /// There is no newer version the rule follows.
    UpToDate,
    /// It fixes an advisory known to be exploited.
    Exploited,
    /// It fixes a critical advisory and the item is (or may be) exposed.
    CriticalExposed,
    /// It fixes a high advisory likely to be exploited.
    LikelyExploited,
    /// An ordinary update.
    Routine,
    /// A new major version.
    Major,
    /// A database.
    Database,
    /// A floating tag: pin it first.
    Floating,
    /// Stateful, and nothing can snapshot it.
    NoSnapshot,
    /// Its automatic updates are off.
    AutoOff,
    /// Nothing here can apply it (a machine's packages, paapeOS itself).
    NoUpdater,
    /// It is declared in a file, and none this server may change.
    FileElsewhere,
    /// Changed in git, through a change request.
    Managed,
    /// It runs paapeOS itself.
    RunsPaapeos,
    /// Its instances start one after the other: paapeOS does not update it.
    OrderedStart,
    /// A person pinned it.
    Pinned,
    /// A person skipped this version.
    Skipped,
    /// A person postponed it.
    Postponed,
    /// It needs a newer server than this one.
    ServerTooOld,
    /// It does not work with a server as new as this one.
    ServerTooNew,
}

impl Why {
    /// Its text key.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Why::UpToDate => "up_to_date",
            Why::Exploited => "exploited",
            Why::CriticalExposed => "critical_exposed",
            Why::LikelyExploited => "likely_exploited",
            Why::Routine => "routine",
            Why::Major => "major",
            Why::Database => "database",
            Why::Floating => "floating",
            Why::NoSnapshot => "no_snapshot",
            Why::AutoOff => "auto_off",
            Why::NoUpdater => "no_updater",
            Why::FileElsewhere => "file_elsewhere",
            Why::Managed => "managed",
            Why::RunsPaapeos => "runs_paapeos",
            Why::OrderedStart => "ordered_start",
            Why::Pinned => "pinned",
            Why::Skipped => "skipped",
            Why::Postponed => "postponed",
            Why::ServerTooOld => "server_too_old",
            Why::ServerTooNew => "server_too_new",
        }
    }
}

/// What [`decide`] answers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Decision {
    /// When.
    pub when: When,
    /// Why.
    pub why: Why,
    /// Whether it fixes something urgent, whenever it is applied.
    pub urgent: bool,
}

/// Everything [`decide`] reads.
#[derive(Debug, Clone, Copy)]
pub struct Facts<'a> {
    /// The item.
    pub item: &'a InstalledItem,
    /// What it could become.
    pub candidate: Option<&'a Candidate>,
    /// Whether the candidate works with this server.
    pub fit: Fit,
    /// The advisories the candidate fixes.
    pub fixes: &'a [Advisory],
    /// The rule that matches it.
    pub rule: &'a Rule,
    /// A person's choices.
    pub prefs: &'a ItemPrefs,
    /// Whether something can snapshot it.
    pub can_snapshot: bool,
    /// Whether something here can apply a change to it.
    pub appliable: bool,
    /// Whether its change is proposed in git instead.
    pub managed: bool,
    /// Now.
    pub now: u64,
}

/// Why the advisories make it urgent, if they do.
#[must_use]
pub fn urgency(fixes: &[Advisory], exposed: Option<bool>) -> Option<Why> {
    if fixes.iter().any(|a| a.exploited == Some(true)) {
        Some(Why::Exploited)
    } else if exposed != Some(false) && fixes.iter().any(|a| a.severity == Severity::Critical) {
        Some(Why::CriticalExposed)
    } else if fixes
        .iter()
        .any(|a| a.severity >= Severity::High && a.epss.is_some_and(|e| e >= LIKELY_EXPLOITED))
    {
        Some(Why::LikelyExploited)
    } else {
        None
    }
}

/// The decision for one item.
///
/// In order: no candidate is up to date; one that does not work with this
/// server is held, whatever anybody chose; a person's postponement, skip and
/// pin hold it; then what is never automatic (nothing can apply it, a
/// floating tag, a major version, a database, stateful without a snapshot,
/// automatic updates off, an app or a program nobody said to update alone)
/// waits for a person; what is urgent goes tonight;
/// the rest waits for the window. A change made in git is proposed at the
/// same moment the cluster would have been changed.
///
/// # Examples
///
/// ```
/// use paapeos_core::updates::index::Fit;
/// use paapeos_core::updates::policy::{decide, Candidate, Facts, ItemPrefs, When, Why};
/// use paapeos_core::updates::settings::Rule;
/// use paapeos_core::updates::version::ChangeClass;
/// use paapeos_core::updates::{Advisory, ImageRef, Installed, InstalledItem, Severity, Traits};
///
/// let item = InstalledItem {
///     item: "image:cluster/web/site/app".parse().unwrap(),
///     installed: Installed::Image { image: "nginx:1.25.3".parse().unwrap(), running: None },
///     traits: Traits::default(),
///     health: None,
///     product: None,
/// };
/// let candidate = Candidate {
///     class: ChangeClass::Patch, version: "1.25.4".into(), target: "nginx:1.25.4".into(), beyond: None, server: None,
/// };
/// let exploited = Advisory {
///     id: "CVE-2026-0001".into(), aliases: vec![], summary: String::new(),
///     severity: Severity::High, package: "openssl".into(), fixed: vec![], url: None,
///     exploited: Some(true), epss: None,
/// };
/// let facts = Facts {
///     item: &item, candidate: Some(&candidate), fit: Fit::Fits, fixes: &[], rule: &Rule::default(),
///     prefs: &ItemPrefs::default(), can_snapshot: false, appliable: true, managed: false, now: 0,
/// };
/// assert_eq!(decide(&facts).when, When::Window);
/// let fixes = [exploited];
/// let urgent = decide(&Facts { fixes: &fixes, ..facts });
/// assert_eq!((urgent.when, urgent.why), (When::Tonight, Why::Exploited));
/// ```
#[must_use]
pub fn decide(facts: &Facts<'_>) -> Decision {
    let urgent = urgency(facts.fixes, facts.item.traits.exposed);
    let decision = |when, why| Decision {
        when,
        why,
        urgent: urgent.is_some(),
    };
    let Some(candidate) = facts.candidate else {
        return decision(When::UpToDate, Why::UpToDate);
    };
    match facts.fit {
        Fit::Fits => {}
        Fit::ServerTooOld => return decision(When::Held, Why::ServerTooOld),
        Fit::ServerTooNew => return decision(When::Held, Why::ServerTooNew),
    }
    let prefs = facts.prefs;
    if prefs.postponed_until.is_some_and(|until| until > facts.now) {
        return decision(When::Held, Why::Postponed);
    }
    if prefs.skipped.contains(&candidate.version) {
        return decision(When::Held, Why::Skipped);
    }
    if prefs.pinned {
        return decision(When::Held, Why::Pinned);
    }
    let rule = facts.rule;
    let explicit_auto = prefs.auto.or(rule.auto);
    if !facts.appliable {
        let why = if facts.item.traits.in_a_file {
            Why::FileElsewhere
        } else {
            Why::NoUpdater
        };
        return decision(When::Manual, why);
    }
    match facts.item.traits.caution {
        Some(super::Caution::RunsPaapeos) => return decision(When::Manual, Why::RunsPaapeos),
        Some(super::Caution::OrderedStart) => return decision(When::Manual, Why::OrderedStart),
        None => {}
    }
    if candidate.class == ChangeClass::Pin {
        return decision(When::Manual, Why::Floating);
    }
    if candidate.class == ChangeClass::Major && explicit_auto != Some(true) {
        return decision(When::Manual, Why::Major);
    }
    let database = rule.database.unwrap_or(facts.item.traits.database);
    if database && explicit_auto != Some(true) {
        return decision(When::Manual, Why::Database);
    }
    if facts.item.traits.stateful && !facts.can_snapshot && !rule.without_snapshot.unwrap_or(false)
    {
        return decision(When::Manual, Why::NoSnapshot);
    }
    // An app or a program waits for a person unless somebody said otherwise.
    if explicit_auto == Some(false)
        || (facts.item.item.kind.is_indexed() && explicit_auto != Some(true))
    {
        return decision(When::Manual, Why::AutoOff);
    }
    let why = match (urgent, facts.managed) {
        (_, true) => Why::Managed,
        (Some(why), false) => why,
        (None, false) => Why::Routine,
    };
    if urgent.is_some() {
        decision(When::Tonight, why)
    } else {
        decision(When::Window, why)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::updates::{Installed, Traits};

    fn item(traits: Traits) -> InstalledItem {
        InstalledItem {
            item: "image:cluster/web/site/app".parse().unwrap(),
            installed: Installed::Image {
                image: "nginx:1.25.3".parse().unwrap(),
                running: None,
            },
            traits,
            health: None,
            product: None,
        }
    }

    fn candidate(class: ChangeClass) -> Candidate {
        Candidate {
            class,
            version: "1.25.4".into(),
            target: "nginx:1.25.4".into(),
            beyond: None,
            server: None,
        }
    }

    fn advisory(severity: Severity, exploited: Option<bool>, epss: Option<u16>) -> Advisory {
        Advisory {
            id: "GHSA-x".into(),
            aliases: vec!["CVE-2026-1".into()],
            summary: String::new(),
            severity,
            package: "p".into(),
            fixed: vec![],
            url: None,
            exploited,
            epss,
        }
    }

    fn run(
        item: &InstalledItem,
        candidate: Option<&Candidate>,
        fixes: &[Advisory],
        rule: &Rule,
        prefs: &ItemPrefs,
        can_snapshot: bool,
    ) -> Decision {
        decide(&Facts {
            item,
            candidate,
            fit: Fit::Fits,
            fixes,
            rule,
            prefs,
            can_snapshot,
            appliable: true,
            managed: false,
            now: 100,
        })
    }

    #[test]
    fn risk_sets_the_slot() {
        let it = item(Traits::default());
        let c = candidate(ChangeClass::Patch);
        let none = ItemPrefs::default();
        let rule = Rule::default();
        let at = |fixes: &[Advisory]| run(&it, Some(&c), fixes, &rule, &none, false);
        assert_eq!(at(&[]).when, When::Window);
        assert_eq!(
            at(&[advisory(Severity::Critical, None, None)]).why,
            Why::CriticalExposed,
            "an unknown exposure counts as exposed"
        );
        assert_eq!(
            at(&[advisory(Severity::High, None, Some(600))]).why,
            Why::LikelyExploited
        );
        assert_eq!(
            at(&[advisory(Severity::High, None, Some(100))]).when,
            When::Window
        );
        assert_eq!(
            at(&[advisory(Severity::Low, Some(true), None)]).when,
            When::Tonight
        );
        let inside = item(Traits {
            exposed: Some(false),
            ..Traits::default()
        });
        assert_eq!(
            run(
                &inside,
                Some(&c),
                &[advisory(Severity::Critical, None, None)],
                &rule,
                &none,
                false
            )
            .when,
            When::Window,
            "critical but not exposed waits for the window"
        );
    }

    #[test]
    fn what_is_never_automatic_by_default() {
        let none = ItemPrefs::default();
        let rule = Rule::default();
        let plain = item(Traits::default());
        let major = candidate(ChangeClass::Major);
        assert_eq!(
            run(&plain, Some(&major), &[], &rule, &none, false).why,
            Why::Major
        );
        let auto = Rule {
            auto: Some(true),
            ..Rule::default()
        };
        assert_eq!(
            run(&plain, Some(&major), &[], &auto, &none, false).when,
            When::Window
        );
        let pin = candidate(ChangeClass::Pin);
        assert_eq!(
            run(&plain, Some(&pin), &[], &auto, &none, false).why,
            Why::Floating
        );
        let db = item(Traits {
            database: true,
            stateful: true,
            exposed: None,
            in_a_file: false,
            caution: None,
        });
        let patch = candidate(ChangeClass::Patch);
        let urgent = [advisory(Severity::Critical, Some(true), None)];
        let decision = run(&db, Some(&patch), &urgent, &rule, &none, true);
        assert_eq!(decision.why, Why::Database);
        assert!(decision.urgent, "urgent, and still a person's call");
        let stateful = item(Traits {
            stateful: true,
            ..Traits::default()
        });
        assert_eq!(
            run(&stateful, Some(&patch), &[], &rule, &none, false).why,
            Why::NoSnapshot
        );
        assert_eq!(
            run(&stateful, Some(&patch), &[], &rule, &none, true).when,
            When::Window
        );
        let allowed = Rule {
            without_snapshot: Some(true),
            ..Rule::default()
        };
        assert_eq!(
            run(&stateful, Some(&patch), &[], &allowed, &none, false).when,
            When::Window
        );
    }

    #[test]
    fn a_persons_choices_come_first() {
        let it = item(Traits::default());
        let c = candidate(ChangeClass::Patch);
        let rule = Rule::default();
        let urgent = [advisory(Severity::Critical, Some(true), None)];
        let later = ItemPrefs {
            postponed_until: Some(200),
            ..ItemPrefs::default()
        };
        assert_eq!(
            run(&it, Some(&c), &urgent, &rule, &later, false).why,
            Why::Postponed
        );
        let past = ItemPrefs {
            postponed_until: Some(50),
            ..ItemPrefs::default()
        };
        assert_eq!(
            run(&it, Some(&c), &urgent, &rule, &past, false).when,
            When::Tonight
        );
        let skipped = ItemPrefs {
            skipped: vec!["1.25.4".into()],
            ..ItemPrefs::default()
        };
        assert_eq!(
            run(&it, Some(&c), &[], &rule, &skipped, false).why,
            Why::Skipped
        );
        let pinned = ItemPrefs {
            pinned: true,
            ..ItemPrefs::default()
        };
        assert_eq!(
            run(&it, Some(&c), &[], &rule, &pinned, false).why,
            Why::Pinned
        );
        let off = ItemPrefs {
            auto: Some(false),
            ..ItemPrefs::default()
        };
        assert_eq!(
            run(&it, Some(&c), &[], &rule, &off, false).why,
            Why::AutoOff
        );
        let on = ItemPrefs {
            auto: Some(true),
            ..ItemPrefs::default()
        };
        let off_rule = Rule {
            auto: Some(false),
            ..Rule::default()
        };
        assert_eq!(
            run(&it, Some(&c), &[], &off_rule, &on, false).when,
            When::Window,
            "the person's choice beats the rule"
        );
        assert_eq!(run(&it, None, &[], &rule, &on, false).when, When::UpToDate);
    }

    #[test]
    fn what_its_adapter_cautions_against_waits_for_a_person() {
        let none = ItemPrefs::default();
        let auto = Rule {
            auto: Some(true),
            ..Rule::default()
        };
        let c = candidate(ChangeClass::Patch);
        let urgent = [advisory(Severity::Critical, Some(true), None)];
        for (caution, why) in [
            (crate::updates::Caution::RunsPaapeos, Why::RunsPaapeos),
            (crate::updates::Caution::OrderedStart, Why::OrderedStart),
        ] {
            let it = item(Traits {
                caution: Some(caution),
                ..Traits::default()
            });
            let decision = run(&it, Some(&c), &urgent, &auto, &none, true);
            assert_eq!((decision.when, decision.why), (When::Manual, why));
        }
    }

    #[test]
    fn nothing_to_apply_with_and_git() {
        let it = item(Traits::default());
        let c = candidate(ChangeClass::Patch);
        let base = Facts {
            item: &it,
            candidate: Some(&c),
            fit: Fit::Fits,
            fixes: &[],
            rule: &Rule::default(),
            prefs: &ItemPrefs::default(),
            can_snapshot: false,
            appliable: false,
            managed: false,
            now: 0,
        };
        assert_eq!(decide(&base).why, Why::NoUpdater);
        let beside = item(Traits {
            in_a_file: true,
            ..Traits::default()
        });
        let elsewhere = decide(&Facts {
            item: &beside,
            ..base
        });
        assert_eq!(elsewhere.why, Why::FileElsewhere);
        let git = decide(&Facts {
            appliable: true,
            managed: true,
            ..base
        });
        assert_eq!((git.when, git.why), (When::Window, Why::Managed));
    }

    #[test]
    fn an_app_waits_for_a_person_and_for_a_server_it_works_with() {
        let mut it = item(Traits::default());
        it.item = "app:apps/home/notes".parse().unwrap();
        let c = candidate(ChangeClass::Minor);
        let chosen = |auto| ItemPrefs {
            auto,
            ..ItemPrefs::default()
        };
        let rule = |auto| Rule {
            auto,
            ..Rule::default()
        };
        let at = |fit, rule: &Rule, prefs: &ItemPrefs, fixes: &[Advisory]| {
            let decision = decide(&Facts {
                item: &it,
                candidate: Some(&c),
                fit,
                fixes,
                rule,
                prefs,
                can_snapshot: false,
                appliable: true,
                managed: false,
                now: 0,
            });
            (decision.when, decision.why)
        };
        let waits = (When::Manual, Why::AutoOff);
        assert_eq!(at(Fit::Fits, &rule(None), &chosen(None), &[]), waits);
        let exploited = [advisory(Severity::High, Some(true), None)];
        assert_eq!(at(Fit::Fits, &rule(None), &chosen(None), &exploited), waits);
        assert_eq!(
            at(Fit::Fits, &rule(Some(true)), &chosen(Some(false)), &[]),
            waits
        );
        let window = (When::Window, Why::Routine);
        assert_eq!(at(Fit::Fits, &rule(Some(true)), &chosen(None), &[]), window);
        assert_eq!(at(Fit::Fits, &rule(None), &chosen(Some(true)), &[]), window);
        // Nobody's choice lets in what does not work with this server.
        let skipped = ItemPrefs {
            skipped: vec![c.version.clone()],
            pinned: true,
            ..chosen(Some(true))
        };
        for prefs in [chosen(Some(true)), skipped] {
            assert_eq!(
                at(Fit::ServerTooOld, &rule(None), &prefs, &exploited),
                (When::Held, Why::ServerTooOld)
            );
            assert_eq!(
                at(Fit::ServerTooNew, &rule(None), &prefs, &[]),
                (When::Held, Why::ServerTooNew)
            );
        }
    }
}
