//! What an alert says, counted here and not read from its words.
//!
//! A source writes the text of an alert once, when the alert begins: "failing
//! for 3 min" is still what it says six hours later. So a duration in it is
//! taken out ([`tell`]), and how long an alert lasts is counted from the start
//! that its source gives. The labels say what it is about ([`Known::of`]), by
//! the name people know it by, and the same thing told by two sources has one
//! id. A source that no longer answers takes its alerts with it: what it last
//! said is kept as not known since then ([`Memory`]).

use crate::attention::Asked;
use crate::same_address;
use paapeos_core::model::{time, Alert, App, Check, LostAlert, Machine};
use paapeos_core::service::ServiceInfo;
use paapeos_core::Section;
use regex::Regex;
use std::collections::BTreeMap;
use std::sync::{LazyLock, Mutex, PoisonError};

#[cfg(test)]
mod tests;

/// A number and a unit of time, once or more: `3 min`, `1h30m`, `2 days and 4
/// hours`.
const SPAN: &str = r"\d+(?:[.,]\d+)?\s*(?:seconds?|secs?|segundos?|minutes?|minutos?|mins?|hours?|hrs?|horas?|days?|d[ií]as?|weeks?|semanas?|s|m|h|d|w)";

/// The durations of a sentence, with the words that lead to them.
static DURING: LazyLock<Option<Regex>> = LazyLock::new(|| {
    let many = format!(r"{SPAN}(?:[\s,]*(?:and|e|y)?\s*{SPAN})*\b");
    let leads = r"in\s+the\s+(?:last|past)|for|since|after|within|during|in|h[áa]|faz|por|durante|desde\s+hace|hace|em|en|n[ao]s\s+[úu]ltim[ao]s|en\s+l[ao]s\s+[úu]ltim[ao]s";
    let about = r"(?:(?:for\s+)?(?:more|longer|less)\s+than|at\s+least|about|almost|mais\s+de|m[áa]s\s+de|menos\s+de|cerca\s+de)";
    Regex::new(&format!(
        r"(?i)\s*[(\[]?\s*(?:\b(?:{leads})\s+(?:{about}\s+)?{many}(?:\s+(?:ago|now|already|atr[áa]s))?|\b{many}\s+(?:ago|atr[áa]s)|[(\[]\s*{many}\s*[)\]])\s*[)\]]?"
    ))
    .ok()
});

/// Any other duration, and whether the word before it says it is a limit,
/// which is as true now as it was then.
static LEFT: LazyLock<Option<Regex>> = LazyLock::new(|| {
    Regex::new(&format!(
        r"(?i)((?:above|below|under|over|than|exceed(?:s|ed|ing)?|limit(?:\s+of)?|threshold(?:\s+of)?|every|acima\s+de|abaixo\s+de|encima\s+de|debajo\s+de|(?:mais|m[áa]s|menos)\s+de|cada|[<>=])\s*)?\b{SPAN}\b"
    ))
    .ok()
});

/// Words that say something stopped, and does not only do badly.
static STOPPED: LazyLock<Option<Regex>> = LazyLock::new(|| {
    Regex::new(
        r"(?i)down(?:$|[^l])|unreachable|offline|not\s*(?:responding|answering|reachable)|no\s*response|target\s*missing|absent|fora\s+do\s+ar|n[ãa]o\s+responde|no\s+responde|inacess[íi]ve|inaccesible|ca[íi]d[oa]",
    )
    .ok()
});

/// Words that say something fails, of a thing that is only checked, stored or
/// run: of a machine they may be about anything on it.
static FAILS: LazyLock<Option<Regex>> = LazyLock::new(|| {
    Regex::new(
        r"(?i)fail|unhealthy|unavailable|indispon|falh|fall[aóo]|crash|mismatch|not\s*ready|degraded|fault|sector|self.?test|self.?assess",
    )
    .ok()
});

/// `text` without the durations it tells, or empty when one is left that
/// cannot be taken out and is not a limit.
pub(crate) fn without_durations(text: &str) -> String {
    let (Some(during), Some(left)) = (DURING.as_ref(), LEFT.as_ref()) else {
        return String::new();
    };
    let plain = during.replace_all(text, " ");
    let told = left.captures_iter(&plain).any(|one| one.get(1).is_none());
    if told {
        return String::new();
    }
    let words: Vec<&str> = plain.split_whitespace().collect();
    let joined = words.join(" ");
    let joined = [" .", " ,", " ;", " :"]
        .iter()
        .fold(joined, |all, mark| all.replace(mark, mark.trim_start()));
    joined
        .trim_end_matches([' ', ',', ';', ':', '-', '(', '['])
        .to_string()
}

/// What something is: the name people know it by, and an id that is the same
/// whichever source speaks of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Thing {
    pub name: String,
    pub id: String,
}

impl Thing {
    fn new(kind: &str, name: &str) -> Thing {
        Thing {
            name: name.to_string(),
            id: format!("{kind}:{name}"),
        }
    }
}

/// What the other sources speak of, to find an alert's thing among it.
#[derive(Clone, Copy, Default)]
pub(crate) struct Known<'a> {
    pub services: &'a [ServiceInfo],
    pub machines: &'a [Machine],
    pub checks: &'a [Check],
    pub apps: &'a [App],
}

/// The first of `names` that `labels` has a value for.
fn label<'a>(labels: &'a BTreeMap<String, String>, names: &[&str]) -> Option<&'a str> {
    names
        .iter()
        .filter_map(|name| labels.get(*name))
        .map(String::as_str)
        .find(|value| !value.is_empty())
}

/// An address without its port: `192.0.2.7:9100` is the machine there.
fn host(instance: &str) -> &str {
    match instance.rsplit_once(':') {
        Some((host, port)) if !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()) => host,
        _ => instance,
    }
}

/// The words of `text`, in lower case: what names one service in a check, an
/// app or a host, however it is written.
fn words(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut word = String::new();
    for c in text.chars() {
        if c.is_alphanumeric() {
            word.extend(c.to_lowercase());
        } else if !word.is_empty() {
            out.push(std::mem::take(&mut word));
        }
    }
    if !word.is_empty() {
        out.push(word);
    }
    out
}

impl Known<'_> {
    pub(crate) fn service(&self, name: &str) -> Option<Thing> {
        let name = name.trim();
        let is = |own: &str| own.eq_ignore_ascii_case(name);
        let exact = self
            .services
            .iter()
            .find(|one| is(&one.id) || is(&one.name));
        if let Some(found) = exact {
            return Some(Self::of_service(found));
        }
        let wanted = words(name);
        if wanted.is_empty() {
            return None;
        }
        let mut best: Option<(&ServiceInfo, (usize, usize))> = None;
        for service in self.services {
            for form in [service.id.as_str(), service.name.as_str()] {
                let own = words(form);
                if own.is_empty() || own.len() > wanted.len() {
                    continue;
                }
                if !own.iter().all(|word| wanted.contains(word)) {
                    continue;
                }
                let score = (
                    own.len(),
                    form.chars().filter(|c| c.is_alphanumeric()).count(),
                );
                if best.is_none_or(|(_, seen)| score > seen) {
                    best = Some((service, score));
                }
            }
        }
        best.map(|(service, _)| Self::of_service(service))
    }

    fn of_service(service: &ServiceInfo) -> Thing {
        Thing {
            name: service.name.clone(),
            id: format!("service:{}", service.id),
        }
    }

    /// A check: the service it is called after, when there is one.
    pub fn check(&self, group: &str, name: &str) -> Thing {
        self.service(name).unwrap_or_else(|| Thing {
            name: name.to_string(),
            id: format!("check:{group}/{name}"),
        })
    }

    /// An app or an agent at `url`: the service there, else the check that is
    /// called as it is.
    pub fn app(&self, name: &str, url: Option<&str>) -> Thing {
        let at = |url: &str| {
            let own = |one: &&ServiceInfo| {
                let own = one.url.as_deref();
                own.is_some_and(|own| same_address(own, url))
            };
            self.services.iter().find(own).map(Self::of_service)
        };
        let checked = || {
            let named = |one: &&Check| one.name.eq_ignore_ascii_case(name);
            let check = self.checks.iter().find(named)?;
            Some(self.check(&check.group, &check.name))
        };
        url.filter(|url| !url.is_empty())
            .and_then(at)
            .or_else(|| self.service(name))
            .or_else(checked)
            .unwrap_or_else(|| Thing::new("app", name))
    }

    pub fn machine(name: &str) -> Thing {
        Thing::new("machine", name)
    }

    /// A disk or a pool, by the title it is shown with.
    pub fn stored(title: &str) -> Thing {
        Thing::new("stored", title)
    }

    /// A workload or a job, by `scope/name`.
    pub fn work(title: &str) -> Thing {
        Thing::new("work", title)
    }

    /// The machine the labels name.
    fn machine_of(&self, labels: &BTreeMap<String, String>) -> Option<String> {
        if let Some(name) = label(labels, &["nodename", "node", "host", "hostname"]) {
            return Some(host(name).to_string());
        }
        let instance = label(labels, &["instance"]).filter(|one| !one.contains("://"))?;
        let known = self
            .machines
            .iter()
            .find(|one| one.instance == instance || host(&one.instance) == host(instance));
        Some(known.map_or_else(|| host(instance).to_string(), |one| one.name.clone()))
    }

    /// What `labels` say an alert is about, the most precise first.
    pub fn of(&self, labels: &BTreeMap<String, String>) -> Option<Thing> {
        // What a checker names: its check, or the service called so.
        if let Some(name) = label(labels, &["name", "endpoint", "monitor_name", "check"]) {
            let group = label(labels, &["group"]);
            let is = |one: &&Check| {
                one.name.eq_ignore_ascii_case(name)
                    && group.is_none_or(|group| one.group.eq_ignore_ascii_case(group))
            };
            if let Some(check) = self.checks.iter().find(is) {
                return Some(self.check(&check.group, &check.name));
            }
            // A part of a machine has a name too, and says which one.
            return Some(match (group, self.service(name), self.machine_of(labels)) {
                (None, None, Some(machine)) => Thing::new("part", &format!("{machine} · {name}")),
                (_, Some(service), _) => service,
                _ => self.app(name, None),
            });
        }
        let page = label(labels, &["target", "url", "instance"]);
        if let Some(url) = page.filter(|page| page.contains("://")) {
            let app = self.apps.iter().find(|app| same_address(&app.url, url));
            let name = app.map_or(url, |app| app.name.as_str());
            return Some(self.app(name, Some(url)));
        }
        let machine = self.machine_of(labels);
        let held = label(labels, &["zpool", "pool", "disk", "device"]);
        if let (Some(machine), Some(held)) = (&machine, held) {
            let held = held.strip_prefix("/dev/").unwrap_or(held);
            return Some(Self::stored(&format!("{machine} · {held}")));
        }
        if let Some(scope) = label(labels, &["namespace"]) {
            let kinds = ["deployment", "statefulset", "daemonset", "job_name", "pod"];
            if let Some(name) = label(labels, &kinds) {
                return Some(Self::work(&format!("{scope}/{name}")));
            }
        }
        machine
            .as_deref()
            .map(Self::machine)
            .or_else(|| self.service(label(labels, &["service", "app"])?))
    }
}

/// Whether `alert` says that `thing` itself stopped or fails, and not that
/// something else is wrong with it: only then is it the failure that another
/// source of the same thing tells.
fn says_stopped(alert: &Alert, thing: &Thing) -> bool {
    let is = |words: &LazyLock<Option<Regex>>| {
        let words = words.as_ref();
        words.is_some_and(|words| words.is_match(&alert.name) || words.is_match(&alert.summary))
    };
    is(&STOPPED) || (!thing.id.starts_with("machine:") && is(&FAILS))
}

/// An alert as it is told, and the id of the thing that it says stopped.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Told {
    pub alert: Alert,
    pub stopped: Option<String>,
}

/// `alert` as it is told: without the durations of its text, with what it is
/// about, and the id it is acted on by: that of its thing when it stopped,
/// else `own`.
pub(crate) fn tell(mut alert: Alert, known: &Known<'_>, own: &str) -> Told {
    let thing = known.of(&alert.labels);
    let stopped = thing
        .as_ref()
        .filter(|thing| says_stopped(&alert, thing))
        .map(|thing| thing.id.clone());
    let plain = without_durations(&alert.summary);
    let same = alert
        .summary
        .split_whitespace()
        .eq(plain.split_whitespace());
    let wrote = std::mem::replace(&mut alert.summary, plain);
    alert.wrote = (!same).then_some(wrote);
    alert.about = thing.map(|thing| thing.name);
    alert.id = stopped.clone().unwrap_or_else(|| own.to_string());
    Told { alert, stopped }
}

/// What each source says as it is told: see [`tell`].
pub(crate) fn told(asked: Asked<Vec<Alert>>, known: &Known<'_>) -> Asked<Vec<Told>> {
    let one = |(source, section): (String, Section<Vec<Alert>>)| {
        let section = match section {
            Section::Ready(alerts) => {
                let told = alerts.into_iter().map(|alert| {
                    let own = crate::attention::alert_key(&alert, &source);
                    tell(alert, known, &own)
                });
                Section::Ready(told.collect())
            }
            Section::NotConfigured => Section::NotConfigured,
            Section::Failed(failure) => Section::Failed(failure),
        };
        (source, section)
    };
    asked.into_iter().map(one).collect()
}

/// The alerts alone of what [`told`] gave.
pub(crate) fn plain(told: &Asked<Vec<Told>>) -> Asked<Vec<Alert>> {
    let one = |(source, section): &(String, Section<Vec<Told>>)| {
        let section = match section {
            Section::Ready(told) => {
                Section::Ready(told.iter().map(|one| one.alert.clone()).collect())
            }
            Section::NotConfigured => Section::NotConfigured,
            Section::Failed(failure) => Section::Failed(failure.clone()),
        };
        (source.clone(), section)
    };
    told.iter().map(one).collect()
}

/// The labels that only say which of a pair speaks.
const PAIR: [&str; 4] = ["replica", "prometheus_replica", "prometheus", "receive"];

/// What tells an alert from another, and is the same when two sources tell
/// it: its name, and its labels but for those that say who speaks.
pub(crate) fn telling(alert: &Alert) -> (String, BTreeMap<String, String>) {
    let labels = alert.labels.iter();
    let labels = labels.filter(|(name, _)| !PAIR.contains(&name.as_str()));
    let labels = labels.map(|(name, value)| (name.clone(), value.clone()));
    (alert.name.clone(), labels.collect())
}

/// What each source of alerts last said, for when it no longer answers.
#[derive(Default)]
pub(crate) struct Memory(Mutex<BTreeMap<String, (u64, Vec<Alert>)>>);

impl Memory {
    /// Keeps what every source that answered at `now` said, and gives the
    /// alerts of those that did not: neither firing nor over.
    pub fn read(&self, asked: &Asked<Vec<Alert>>, now: u64) -> Vec<LostAlert> {
        let mut kept = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let mut lost = Vec::new();
        for (source, section) in asked {
            match section {
                Section::Ready(alerts) => {
                    kept.insert(source.clone(), (now, alerts.clone()));
                }
                Section::Failed(_) => {
                    let Some((at, alerts)) = kept.get(source) else {
                        continue;
                    };
                    lost.extend(alerts.iter().map(|alert| LostAlert {
                        alert: alert.clone(),
                        source: source.clone(),
                        known_until: time::rfc3339(*at),
                    }));
                }
                Section::NotConfigured => {}
            }
        }
        lost
    }
}
