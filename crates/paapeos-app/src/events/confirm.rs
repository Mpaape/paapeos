//! When a change is told (ADR 63): once enough samples in a row agree, and
//! compared with what people were last told, which outlives a restart.
//!
//! [`Confirm`] is pure: it is given the samples and says what to tell. The
//! caller publishes each [`Telling`], writes what was told, and says so with
//! [`Confirm::settle`]; a telling that could not be published comes back with
//! the next sample.

use crate::attention::{Found, Part};
use crate::comms::clean;
use crate::Attention;
use paapeos_core::api::AttentionKind;
use paapeos_core::events::EventKind;
use paapeos_core::model::{Health, Module};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::time::Instant;

/// Where what was told is kept in the state store, one record a subject.
pub(crate) const TOLD: &str = "events/told/";

const HEALTH: &str = "health/";
const ATTENTION: &str = "attention/";

/// What people were last told of one subject.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Told {
    /// A service's health.
    Health(Health),
    /// A condition that needs attention, and is not over.
    Attention(Condition),
}

/// A condition as it was told, to tell its end with the same words.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct Condition {
    /// The [`Part`] that reported it: only that one can end it.
    part: String,
    what: AttentionKind,
    severity: Health,
    title: String,
    detail: String,
    module: Module,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    source: Option<String>,
    /// The machine it is in, when its source listed it as it was told: the
    /// condition cannot end while that source does not say it is up.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    machine: Option<String>,
    /// When it began, when its source says.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    since: Option<String>,
    /// The thing that stopped, to tell its end to whoever was told of it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    about: Option<String>,
}

impl Condition {
    fn of(item: &Attention, found: &Found, machine: Option<String>) -> Condition {
        Condition {
            part: found.part.clone(),
            what: item.kind,
            severity: item.severity,
            title: clean(&item.title, 150),
            detail: clean(&item.detail, 500),
            module: item.module,
            source: item.source.clone(),
            machine,
            since: item.since.clone(),
            about: found.about.clone(),
        }
    }

    fn event(&self, key: &str, over: bool) -> EventKind {
        EventKind::AttentionChanged {
            key: key.to_string(),
            what: self.what,
            severity: self.severity,
            title: self.title.clone(),
            detail: self.detail.clone(),
            module: self.module,
            source: self.source.clone(),
            over,
            since: self.since.clone(),
            about: self.about.clone(),
        }
    }
}

/// One thing to tell, and to remember as told.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Telling {
    /// The subject: `health/<service>` or `attention/<key>`.
    pub subject: String,
    /// What to publish; `None` when it is only remembered or forgotten.
    pub event: Option<EventKind>,
    /// What was told from now on; `None` forgets the subject.
    pub told: Option<Told>,
}

/// Samples in a row that agree on something other than what was told.
struct Streak {
    /// The part that was read.
    part: String,
    /// How it is: a health, or `None` for a condition that is not there.
    value: Option<Health>,
    seen: u32,
    /// Whether it was so already the first time its part answered.
    from_start: bool,
}

/// What was told, and the samples since that say otherwise.
pub(crate) struct Confirm {
    needed: u32,
    /// Whether what is told outlives a restart. When it does not, how things
    /// are at the first samples is where they start, and is told to nobody.
    remembers: bool,
    restored: bool,
    told: HashMap<String, Told>,
    streaks: HashMap<String, Streak>,
    /// When each part was last read, and whether it ever answered.
    read: HashMap<String, (Instant, bool)>,
    /// The services that were stopped on purpose: that they do not answer is
    /// told to nobody.
    aside: BTreeSet<String>,
}

impl Confirm {
    pub fn new(needed: u32, remembers: bool) -> Confirm {
        Confirm {
            needed: needed.max(1),
            remembers,
            restored: !remembers,
            told: HashMap::new(),
            streaks: HashMap::new(),
            read: HashMap::new(),
            aside: BTreeSet::new(),
        }
    }

    /// The services that were stopped on purpose, from now on.
    pub fn set_aside(&mut self, services: BTreeSet<String>) {
        self.aside = services;
    }

    pub fn remembers(&self) -> bool {
        self.remembers
    }

    /// Whether what was told before the start is known; until then nothing
    /// may be compared with it.
    pub fn restored(&self) -> bool {
        self.restored
    }

    /// What was told before the start, by subject.
    pub fn restore(&mut self, told: HashMap<String, Told>) {
        self.told = told;
        self.restored = true;
    }

    /// `telling` was told: published, or only to be remembered.
    pub fn settle(&mut self, telling: Telling) {
        self.streaks.remove(&telling.subject);
        match telling.told {
            Some(told) => self.told.insert(telling.subject, told),
            None => self.told.remove(&telling.subject),
        };
    }

    /// Notes that `part` was read at `at`: `None` when that reading was seen
    /// already, else whether the part never answered before.
    fn reading(&mut self, part: &str, at: Instant, answered: bool) -> Option<bool> {
        let before = self.read.get(part).copied();
        if before.is_some_and(|(last, _)| at <= last) {
            return None;
        }
        let ever = before.is_some_and(|(_, ever)| ever);
        self.read.insert(part.to_string(), (at, ever || answered));
        Some(!ever)
    }

    /// Counts one more sample of `subject` with `value`, read from `part`.
    /// Once enough agree, whether it was so since the part first answered.
    fn count(
        &mut self,
        subject: &str,
        part: &str,
        value: Option<Health>,
        first: bool,
    ) -> Option<bool> {
        let streak = match self.streaks.get_mut(subject) {
            Some(streak) if streak.value == value => {
                streak.seen = streak.seen.saturating_add(1);
                streak
            }
            other => {
                let from_start = first && other.is_none();
                let streak = Streak {
                    part: part.to_string(),
                    value,
                    seen: 1,
                    from_start,
                };
                self.streaks
                    .entry(subject.to_string())
                    .insert_entry(streak)
                    .into_mut()
            }
        };
        (streak.seen >= self.needed).then_some(streak.from_start)
    }

    /// Forgets the subjects under `prefix` that `keep` refuses.
    fn forgotten(&mut self, prefix: &str, keep: impl Fn(&str, &Told) -> bool) -> Vec<Telling> {
        let gone = self.told.iter().filter(|(subject, told)| {
            subject
                .strip_prefix(prefix)
                .is_some_and(|id| !keep(id, told))
        });
        gone.map(|(subject, _)| Telling {
            subject: subject.clone(),
            event: None,
            told: None,
        })
        .collect()
    }

    /// One sample of the health of every service, read at `at`.
    pub fn health(&mut self, at: Instant, samples: &[(String, Health)]) -> Vec<Telling> {
        let mut out = self.forgotten(HEALTH, |subject, _| {
            samples.iter().any(|(id, _)| id == subject)
        });
        if self.reading(HEALTH, at, true).is_none() {
            return out;
        }
        for (id, health) in samples {
            let subject = format!("{HEALTH}{id}");
            // What was told of it before stays until it is back.
            if self.aside.contains(id) && *health != Health::Up {
                self.streaks.remove(&subject);
                continue;
            }
            let from = match self.told.get(&subject) {
                Some(Told::Health(told)) => Some(*told),
                _ => None,
            };
            if from == Some(*health) {
                self.streaks.remove(&subject);
                continue;
            }
            if self.count(&subject, HEALTH, Some(*health), false).is_none() {
                continue;
            }
            // One nobody was ever told of is told when it is not well;
            // without a memory every start would tell it again.
            let begins_badly = self.remembers && matches!(health, Health::Down | Health::Degraded);
            let from = from.or(begins_badly.then_some(Health::Unknown));
            out.push(Telling {
                event: from.map(|from| EventKind::HealthChanged {
                    subject: id.clone(),
                    from,
                    to: *health,
                }),
                told: Some(Told::Health(*health)),
                subject,
            });
        }
        out
    }

    /// One sample of what needs attention: every part that was read, and
    /// what those that answered spoke of.
    ///
    /// A condition is over only when its own part answered in each of the
    /// samples and no longer spoke of it. While the part is away, or cannot
    /// say, or the machine it is in is not known to be up, the condition
    /// stays as it was told.
    pub fn attention(&mut self, parts: &[Part], found: &[Found]) -> Vec<Telling> {
        // A part that is no longer asked was taken out of the
        // configuration: nobody can say how its conditions went.
        let mut out = self.forgotten(ATTENTION, |_, told| match told {
            Told::Attention(told) => parts.iter().any(|part| part.id == told.part),
            Told::Health(_) => false,
        });
        for part in parts {
            let Some(first) = self.reading(&part.id, part.at, part.answered) else {
                continue;
            };
            if !part.answered {
                // An end needs an answer in each of its samples.
                self.streaks
                    .retain(|_, streak| streak.part != part.id || streak.value.is_some());
                continue;
            }
            let mut spoken: HashSet<String> = HashSet::new();
            for one in found.iter().filter(|one| one.part == part.id) {
                let subject = format!("{ATTENTION}{}", one.key);
                // Two the same are one condition; the first one speaks.
                if !spoken.insert(subject.clone()) {
                    continue;
                }
                let Some(item) = &one.item else {
                    self.streaks.remove(&subject);
                    continue;
                };
                let known = match self.told.get(&subject) {
                    Some(Told::Attention(told)) => Some(told),
                    _ => None,
                };
                let machine = one.machine.clone();
                let machine = machine.or_else(|| known.and_then(|told| told.machine.clone()));
                let known = known.map(|told| told.severity);
                // Told already, and not worse than told.
                if known.is_some_and(|known| known.worst(item.severity) == known) {
                    self.streaks.remove(&subject);
                    continue;
                }
                let severity = Some(item.severity);
                let Some(from_start) = self.count(&subject, &part.id, severity, first) else {
                    continue;
                };
                let starts_so = from_start && known.is_none() && !self.remembers;
                let condition = Condition::of(item, one, machine);
                out.push(Telling {
                    event: (!starts_so).then(|| condition.event(&one.key, false)),
                    told: Some(Told::Attention(condition)),
                    subject,
                });
            }
            // What was seen, never told and is gone was a passing thing.
            let told = &self.told;
            self.streaks.retain(|subject, streak| {
                streak.part != part.id || spoken.contains(subject) || told.contains_key(subject)
            });
            let told: Vec<(String, Condition)> = told
                .iter()
                .filter_map(|(subject, told)| match told {
                    Told::Attention(told) if told.part == part.id => {
                        Some((subject.clone(), told.clone()))
                    }
                    _ => None,
                })
                .collect();
            for (subject, condition) in told {
                if spoken.contains(&subject) {
                    continue;
                }
                // It went with its machine: nobody can say how it is.
                let away = |machine: &String| !part.up.contains(machine);
                if condition.machine.as_ref().is_some_and(away) {
                    self.streaks.remove(&subject);
                    continue;
                }
                if self.count(&subject, &part.id, None, false).is_none() {
                    continue;
                }
                let key = subject.strip_prefix(ATTENTION).unwrap_or(&subject);
                out.push(Telling {
                    event: Some(condition.event(key, true)),
                    told: None,
                    subject,
                });
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    /// The samples of one run of the server, a minute apart, and what was
    /// told; `restarted` goes on from what was remembered.
    struct Run {
        confirm: Confirm,
        at: Instant,
        kept: HashMap<String, Told>,
    }

    fn run(remembers: bool) -> Run {
        let mut confirm = Confirm::new(2, remembers);
        confirm.restore(HashMap::new());
        Run {
            confirm,
            at: Instant::now(),
            kept: HashMap::new(),
        }
    }

    const DISKS: &str = "disks@metrics";

    fn disk(severity: Health) -> Found {
        Found {
            key: "storage-nas-sdb".into(),
            part: DISKS.into(),
            item: Some(Attention {
                kind: AttentionKind::Storage,
                severity,
                title: "nas · sdb".into(),
                detail: "Disk\n8TB".into(),
                module: Module::Storage,
                suggestion: None,
                source: Some("metrics".into()),
                ..Attention::default()
            }),
            outage_of: None,
            machine: None,
            about: None,
        }
    }

    impl Run {
        fn told(&mut self, tellings: Vec<Telling>) -> Vec<EventKind> {
            let mut events = Vec::new();
            for telling in tellings {
                events.extend(telling.event.clone());
                match &telling.told {
                    Some(told) => self.kept.insert(telling.subject.clone(), told.clone()),
                    None => self.kept.remove(&telling.subject),
                };
                self.confirm.settle(telling);
            }
            events
        }

        fn health(&mut self, health: Health) -> Vec<EventKind> {
            self.at += Duration::from_secs(60);
            let tellings = self.confirm.health(self.at, &[("wiki".into(), health)]);
            self.told(tellings)
        }

        /// The disks as their source reports them; `None` while it is away.
        fn disks(&mut self, answer: Option<&[Found]>) -> Vec<EventKind> {
            self.at += Duration::from_secs(60);
            let part = Part {
                id: DISKS.into(),
                at: self.at,
                answered: answer.is_some(),
                up: Vec::new(),
            };
            let tellings = self.confirm.attention(&[part], answer.unwrap_or_default());
            self.told(tellings)
        }

        fn restarted(&mut self) {
            // Kept as the store keeps it.
            let kept = serde_json::to_vec(&self.kept).unwrap();
            let remembers = self.confirm.remembers;
            self.confirm = Confirm::new(2, remembers);
            if remembers {
                assert!(!self.confirm.restored());
                self.confirm.restore(serde_json::from_slice(&kept).unwrap());
            }
        }
    }

    fn went(from: Health, to: Health) -> Vec<EventKind> {
        vec![EventKind::HealthChanged {
            subject: "wiki".into(),
            from,
            to,
        }]
    }

    fn ends(events: &[EventKind]) -> Vec<bool> {
        events
            .iter()
            .map(|event| match event {
                EventKind::AttentionChanged { over, .. } => *over,
                other => panic!("{other:?}"),
            })
            .collect()
    }

    #[test]
    fn one_failed_probe_is_told_to_nobody() {
        use Health::{Down, Up};
        let mut run = run(true);
        for health in [Up, Up, Up, Down, Up, Down, Up, Up] {
            assert_eq!(run.health(health), []);
        }
    }

    #[test]
    fn a_service_that_stays_down_is_told_once_and_so_is_its_return() {
        use Health::{Down, Up};
        let mut run = run(true);
        for _ in 0..3 {
            assert_eq!(run.health(Up), []);
        }
        assert_eq!(run.health(Down), []);
        assert_eq!(run.health(Down), went(Up, Down));
        assert_eq!(run.health(Down), []);
        // One good answer is no recovery either.
        assert_eq!(run.health(Up), []);
        assert_eq!(run.health(Down), []);
        assert_eq!(run.health(Up), []);
        assert_eq!(run.health(Up), went(Down, Up));
        assert_eq!(run.health(Up), []);
    }

    #[test]
    fn a_restart_compares_with_what_people_were_told() {
        use Health::{Down, Up};
        let mut run = run(true);
        run.health(Up);
        run.health(Up);
        // It went down while the server was off.
        run.restarted();
        assert_eq!(run.health(Down), []);
        assert_eq!(run.health(Down), went(Up, Down));
        run.restarted();
        for _ in 0..3 {
            assert_eq!(run.health(Down), [], "told already");
        }
        run.restarted();
        run.health(Up);
        assert_eq!(run.health(Up), went(Down, Up));
    }

    #[test]
    fn a_service_nobody_was_told_of_is_told_when_it_is_down() {
        use Health::{Down, Unknown, Up};
        let mut new = run(true);
        new.health(Down);
        assert_eq!(new.health(Down), went(Unknown, Down));
        // With no memory it only sets where the service begins.
        let mut forgetful = run(false);
        forgetful.health(Down);
        assert_eq!(forgetful.health(Down), []);
        forgetful.health(Up);
        assert_eq!(forgetful.health(Up), went(Down, Up));
        forgetful.restarted();
        forgetful.health(Down);
        assert_eq!(forgetful.health(Down), []);
    }

    #[test]
    fn a_reading_used_twice_is_one_sample() {
        let mut run = run(true);
        run.health(Health::Up);
        run.health(Health::Up);
        run.health(Health::Down);
        let same = [("wiki".to_string(), Health::Down)];
        for _ in 0..3 {
            assert_eq!(run.confirm.health(run.at, &same), []);
        }
        assert_eq!(run.health(Health::Down), went(Health::Up, Health::Down));
    }

    #[test]
    fn a_service_taken_out_is_forgotten() {
        let mut run = run(true);
        run.health(Health::Down);
        run.health(Health::Down);
        assert_eq!(run.kept.len(), 1);
        run.at += Duration::from_secs(60);
        let tellings = run.confirm.health(run.at, &[]);
        assert_eq!(run.told(tellings), []);
        assert!(run.kept.is_empty());
    }

    #[test]
    fn a_condition_is_told_when_it_begins_and_when_it_is_over() {
        let mut run = run(true);
        let failing = [disk(Health::Down)];
        assert_eq!(run.disks(Some(&[])), []);
        assert_eq!(run.disks(Some(&failing)), []);
        assert_eq!(run.disks(Some(&[])), [], "a passing thing");
        assert_eq!(run.disks(Some(&failing)), []);
        let begun = run.disks(Some(&failing));
        assert_eq!(
            begun,
            [EventKind::AttentionChanged {
                key: "storage-nas-sdb".into(),
                what: AttentionKind::Storage,
                severity: Health::Down,
                title: "nas · sdb".into(),
                detail: "Disk 8TB".into(),
                module: Module::Storage,
                source: Some("metrics".into()),
                over: false,
                since: None,
                about: None,
            }]
        );
        for _ in 0..3 {
            assert_eq!(run.disks(Some(&failing)), [], "not at every sample");
        }
        run.restarted();
        assert_eq!(run.disks(Some(&failing)), []);
        assert_eq!(run.disks(Some(&failing)), [], "told before the restart");
        assert_eq!(run.disks(Some(&[])), []);
        let over = run.disks(Some(&[]));
        assert_eq!(ends(&over), [true]);
        assert_eq!(run.disks(Some(&[])), []);
        assert!(run.kept.is_empty());
    }

    #[test]
    fn a_source_that_is_away_ends_nothing() {
        let mut run = run(true);
        let failing = [disk(Health::Down)];
        run.disks(Some(&failing));
        assert_eq!(ends(&run.disks(Some(&failing))), [false]);
        for _ in 0..3 {
            assert_eq!(run.disks(None), []);
        }
        for _ in 0..3 {
            assert_eq!(run.disks(Some(&failing)), []);
        }
        // An end needs answers in a row: one that went away breaks it off.
        assert_eq!(run.disks(Some(&[])), []);
        assert_eq!(run.disks(None), []);
        assert_eq!(run.disks(Some(&[])), []);
        assert_eq!(ends(&run.disks(Some(&[]))), [true]);
    }

    #[test]
    fn a_source_that_cannot_say_ends_nothing_either() {
        let mut run = run(true);
        let failing = [disk(Health::Down)];
        run.disks(Some(&failing));
        run.disks(Some(&failing));
        let unknown = [Found {
            item: None,
            ..disk(Health::Down)
        }];
        for _ in 0..3 {
            assert_eq!(run.disks(Some(&unknown)), []);
        }
        assert_eq!(run.disks(Some(&failing)), []);
        assert_eq!(run.disks(Some(&failing)), []);
    }

    #[test]
    fn what_gets_worse_is_told_again_and_what_gets_better_waits_for_its_end() {
        let mut run = run(true);
        let (worn, failed) = ([disk(Health::Degraded)], [disk(Health::Down)]);
        run.disks(Some(&worn));
        assert_eq!(ends(&run.disks(Some(&worn))), [false]);
        run.disks(Some(&failed));
        assert_eq!(ends(&run.disks(Some(&failed))), [false]);
        for _ in 0..3 {
            assert_eq!(run.disks(Some(&worn)), []);
        }
    }

    #[test]
    fn without_a_memory_what_is_there_at_the_start_is_told_to_nobody() {
        let mut run = run(false);
        let failing = [disk(Health::Down)];
        run.disks(None);
        run.disks(Some(&failing));
        assert_eq!(run.disks(Some(&failing)), []);
        run.disks(Some(&[]));
        assert_eq!(ends(&run.disks(Some(&[]))), [true]);
        run.disks(Some(&failing));
        assert_eq!(ends(&run.disks(Some(&failing))), [false]);
    }

    #[test]
    fn a_source_taken_out_is_no_all_clear() {
        let mut run = run(true);
        let failing = [disk(Health::Down)];
        run.disks(Some(&failing));
        run.disks(Some(&failing));
        let tellings = run.confirm.attention(&[], &[]);
        assert_eq!(run.told(tellings), []);
        assert!(run.kept.is_empty());
    }

    #[test]
    fn what_could_not_be_published_is_told_with_the_next_sample() {
        let mut run = run(true);
        run.health(Health::Up);
        run.health(Health::Up);
        run.health(Health::Down);
        run.at += Duration::from_secs(60);
        let lost = run.confirm.health(run.at, &[("wiki".into(), Health::Down)]);
        assert_eq!(lost.len(), 1);
        assert_eq!(run.health(Health::Down), went(Health::Up, Health::Down));
    }
}
