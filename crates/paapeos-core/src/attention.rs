//! Grouping what needs attention by what caused it (ADR 63).
//!
//! One service with several symptoms is one card, and a machine or a store
//! that is down explains the services on it: they are listed inside the card
//! of the cause instead of coming back as cards of their own.

use crate::api::{Attention, AttentionKind};
use crate::model::{time, Health};
use crate::presentation::i18n::{I18n, Lang};

/// A place that runs a service: `(service id, service: id, name)` or any
/// other thing named by an [`Attention`], and the machine it runs on.
pub type Home = (String, String);

/// Whether `item` is a cause that explains what runs on `machine`.
fn cause_machine(item: &Attention) -> Option<String> {
    match item.kind {
        AttentionKind::Machine if item.severity == Health::Down => Some(item.title.clone()),
        AttentionKind::Storage if item.severity == Health::Down => item
            .title
            .split_once(" · ")
            .map(|(machine, _)| machine.to_string())
            .or_else(|| Some(item.title.clone())),
        _ => None,
    }
}

/// Whether `item` is itself a card of a cause.
fn is_cause(item: &Attention) -> bool {
    cause_machine(item).is_some()
}

/// The machine `item` runs on, when the known homes say.
fn machine_of<'a>(item: &Attention, homes: &'a [Home]) -> Option<&'a str> {
    let keys = [
        item.id.as_str(),
        item.source.as_deref().unwrap_or(""),
        item.title.as_str(),
    ];
    homes
        .iter()
        .find(|(thing, _)| {
            !thing.is_empty()
                && keys
                    .iter()
                    .any(|key| !key.is_empty() && key.eq_ignore_ascii_case(thing))
        })
        .map(|(_, machine)| machine.as_str())
}

/// The key under which two items are symptoms of one thing: the thing that
/// stopped, as the sources named it. A provider that failed is one service.
fn service_key(item: &Attention) -> Option<String> {
    let from_provider = item
        .source
        .as_deref()
        .filter(|source| item.kind == AttentionKind::Provider && !source.is_empty());
    if let Some(source) = from_provider {
        return Some(format!("service:{source}"));
    }
    (!item.id.is_empty()).then(|| item.id.clone())
}

/// How specific an item is when one of several represents the service.
fn rank(item: &Attention) -> (u8, u8) {
    let preferred = match item.kind {
        AttentionKind::Machine | AttentionKind::Storage if is_cause(item) => 0,
        AttentionKind::Other => 2,
        AttentionKind::Provider => 3,
        _ => 1,
    };
    (preferred, u8::from(item.id.is_empty()))
}

fn unix(at: &Option<String>) -> Option<u64> {
    at.as_deref().and_then(time::unix)
}

fn merge(into: &mut Attention, from: Attention) {
    into.severity = into.severity.worst(from.severity);
    let earlier = match (unix(&into.since), unix(&from.since)) {
        (Some(own), Some(other)) => other < own,
        (None, Some(_)) => true,
        _ => false,
    };
    if earlier {
        into.since = from.since.clone();
    }
    if into.known_until.is_none() {
        into.known_until = from.known_until.clone();
    }
    if into.source.is_none() {
        into.source = from.source.clone();
    }
    if into.id.is_empty() {
        into.id = from.id.clone();
    }
    into.suggestion = into.suggestion.take().or(from.suggestion);
    for name in from.told_by {
        if name != into.title && !into.told_by.contains(&name) {
            into.told_by.push(name);
        }
    }
    if !from.title.is_empty() && from.title != into.title && !into.symptoms.contains(&from.title) {
        into.symptoms.push(from.title);
    }
    if !from.detail.is_empty() && from.detail != into.detail && from.kind == AttentionKind::Alert {
        into.detail = from.detail;
    }
    for symptom in from.symptoms {
        if symptom != into.title && !into.symptoms.contains(&symptom) {
            into.symptoms.push(symptom);
        }
    }
    if !from.affects.is_empty() {
        for thing in from.affects {
            if !into.affects.contains(&thing) {
                into.affects.push(thing);
            }
        }
    }
}

struct Card {
    key: String,
    item: Attention,
}

/// What needs attention, grouped: one card for each service with its
/// symptoms inside, and one card for each machine or store that is down with
/// the services on it listed in `affects`.
///
/// `homes` says which machine each thing runs on, by service id, `service:`
/// id, name or app name.
///
/// # Examples
///
/// ```
/// use paapeos_core::api::{Attention, AttentionKind};
/// use paapeos_core::attention::group;
/// use paapeos_core::model::{Health, Module};
///
/// let machine = Attention {
///     kind: AttentionKind::Machine,
///     severity: Health::Down,
///     title: "nas".into(),
///     module: Module::Infra,
///     id: "machine:nas".into(),
///     ..Attention::default()
/// };
/// let app = Attention {
///     kind: AttentionKind::App,
///     severity: Health::Degraded,
///     title: "Plex".into(),
///     module: Module::Apps,
///     source: Some("plex".into()),
///     id: "service:plex".into(),
///     ..Attention::default()
/// };
/// let out = group(vec![app, machine], &[("service:plex".into(), "nas".into())]);
/// assert_eq!(out.len(), 1);
/// assert_eq!(out[0].affects, ["Plex"]);
/// ```
#[must_use]
pub fn group(items: Vec<Attention>, homes: &[Home]) -> Vec<Attention> {
    let mut cards: Vec<Card> = Vec::new();
    for item in items {
        let Some(key) = service_key(&item) else {
            cards.push(Card {
                key: String::new(),
                item,
            });
            continue;
        };
        match cards.iter_mut().find(|card| card.key == key) {
            Some(card) => {
                if rank(&item) < rank(&card.item) {
                    let old = std::mem::replace(&mut card.item, item);
                    let mut old = old;
                    if old.title == card.item.title {
                        old.title = String::new();
                    }
                    merge(&mut card.item, old);
                } else {
                    merge(&mut card.item, item);
                }
            }
            None => cards.push(Card { key, item }),
        }
    }

    // A machine that is down explains its stores and everything on it. A
    // store that is down explains what runs on the same machine when no
    // machine of its own is down.
    let machine_causes: Vec<(String, String)> = cards
        .iter()
        .filter(|card| card.item.kind == AttentionKind::Machine && is_cause(&card.item))
        .map(|card| (card.item.title.to_lowercase(), card.item.title.clone()))
        .collect();
    let machine_has = |machine: &str| {
        machine_causes
            .iter()
            .find(|(key, _)| key == &machine.to_lowercase())
            .is_some()
    };
    let store_causes: Vec<(String, String)> = cards
        .iter()
        .filter(|card| {
            card.item.kind == AttentionKind::Storage
                && is_cause(&card.item)
                && cause_machine(&card.item).is_some_and(|machine| !machine_has(&machine))
        })
        .filter_map(|card| {
            let machine = cause_machine(&card.item)?;
            Some((machine.to_lowercase(), card.item.title.clone()))
        })
        .collect();

    let cause_index = |title: &str| {
        cards
            .iter()
            .position(|card| card.item.title == title && is_cause(&card.item))
    };
    let mut attached: std::collections::BTreeSet<usize> = std::collections::BTreeSet::new();
    let mut add_affected: Vec<Vec<String>> = vec![Vec::new(); cards.len()];

    // Stores on a machine that is down are symptoms of the machine.
    for (at, card) in cards.iter().enumerate() {
        if card.item.kind != AttentionKind::Storage || !is_cause(&card.item) {
            continue;
        }
        let Some(machine) = cause_machine(&card.item) else {
            continue;
        };
        if !machine_has(&machine) {
            continue;
        }
        if let Some(target) = cards.iter().position(|other| {
            other.item.kind == AttentionKind::Machine
                && other.item.title.eq_ignore_ascii_case(&machine)
                && is_cause(&other.item)
        }) {
            if at != target {
                attached.insert(at);
                if !add_affected[target].contains(&card.item.title) {
                    add_affected[target].push(card.item.title.clone());
                }
            }
        }
    }

    for (at, card) in cards.iter().enumerate() {
        if is_cause(&card.item) || attached.contains(&at) {
            continue;
        }
        let Some(machine) = machine_of(&card.item, homes) else {
            continue;
        };
        let target = machine_causes
            .iter()
            .find(|(key, _)| key == &machine.to_lowercase())
            .and_then(|(_, title)| cause_index(title))
            .or_else(|| {
                store_causes
                    .iter()
                    .find(|(on, _)| on == &machine.to_lowercase())
                    .and_then(|(_, title)| cause_index(title))
            });
        if let Some(target) = target {
            attached.insert(at);
            if !add_affected[target].contains(&card.item.title) {
                add_affected[target].push(card.item.title.clone());
            }
        }
    }

    let mut out = Vec::new();
    // The causes first, each with everything it explains, then the rest.
    for (at, mut card) in cards.iter().enumerate() {
        if attached.contains(&at) {
            continue;
        }
        if is_cause(&card.item) {
            let mut affects = add_affected[at].clone();
            for thing in card.item.affects.drain(..) {
                if !affects.contains(&thing) {
                    affects.push(thing);
                }
            }
            card.item.affects = affects;
            out.push(card.item.clone());
        }
    }
    for (at, card) in cards.iter().enumerate() {
        if attached.contains(&at) || is_cause(&card.item) {
            continue;
        }
        out.push(card.item.clone());
    }
    out
}

/// How many of what needs a person stopped, and how many otherwise ask for
/// attention.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Counts {
    /// Items whose severity is [`Health::Down`].
    pub stopped: usize,
    /// Items that ask for attention without having stopped.
    pub attention: usize,
}

impl Counts {
    /// The counts of `items`, read the same way everywhere.
    #[must_use]
    pub fn of(items: &[Attention]) -> Counts {
        let mut counts = Counts::default();
        for item in items {
            if item.severity == Health::Down {
                counts.stopped += 1;
            } else {
                counts.attention += 1;
            }
        }
        counts
    }

    /// Every item that needs a person.
    #[must_use]
    pub fn total(self) -> usize {
        self.stopped + self.attention
    }
}

/// One line of the state: one item, or several of the same kind counted
/// together.
#[derive(Debug, Clone, PartialEq)]
pub struct Line<'a> {
    /// What kind of problem the line is about.
    pub kind: AttentionKind,
    /// The worst state among its items.
    pub severity: Health,
    /// The items it joins.
    pub items: Vec<&'a Attention>,
}

impl Line<'_> {
    /// How many items the line stands for.
    #[must_use]
    pub fn count(&self) -> usize {
        self.items.len()
    }

    /// The names of its items, in order.
    #[must_use]
    pub fn titles(&self) -> Vec<&str> {
        self.items.iter().map(|item| item.title.as_str()).collect()
    }

    /// When the earliest of its items began, or was last known, RFC 3339.
    #[must_use]
    pub fn since(&self) -> Option<&str> {
        self.items
            .iter()
            .filter_map(|item| {
                item.known_until
                    .as_deref()
                    .or(item.since.as_deref())
                    .filter(|at| !at.is_empty())
            })
            .min_by_key(|at| time::unix(at).unwrap_or(u64::MAX))
    }

    /// What the line is, in words, with its count when it joins several.
    #[must_use]
    pub fn text(&self, i18n: &I18n, lang: Lang) -> String {
        let kind = self.kind.text_key().trim_start_matches("attention.");
        let key = format!("attention.line.{kind}");
        let mut said = i18n.count(lang, &key, self.count() as u64);
        if self.count() == 1 {
            let name = self.items.first().map_or("", |item| item.title.as_str());
            said = said.replace("{name}", name);
        }
        // Its source is away: how it is now is not known.
        if self.items.iter().all(|item| item.known_until.is_some()) {
            said = format!("{said}: {}", i18n.t(lang, "attention.not_known"));
        }
        said
    }
}

/// What one item is, in words, as the same line every front end shows.
#[must_use]
pub fn text_of(i18n: &I18n, lang: Lang, item: &Attention) -> String {
    Line {
        kind: item.kind,
        severity: item.severity,
        items: vec![item],
    }
    .text(i18n, lang)
}

/// The lines of what needs a person: what stopped first, then what asks for
/// attention; items of the same kind and state are one line with a count, and
/// those no source confirms any more a line of their own.
#[must_use]
pub fn lines(items: &[Attention]) -> Vec<Line<'_>> {
    let mut out: Vec<Line<'_>> = Vec::new();
    for item in items {
        let stopped = item.severity == Health::Down;
        let known = item.known_until.is_none();
        let found = out.iter_mut().find(|line| {
            line.kind == item.kind
                && (line.severity == Health::Down) == stopped
                && line.items[0].known_until.is_none() == known
        });
        match found {
            Some(line) => {
                line.severity = line.severity.worst(item.severity);
                line.items.push(item);
            }
            None => out.push(Line {
                kind: item.kind,
                severity: item.severity,
                items: vec![item],
            }),
        }
    }
    out.sort_by_key(|line| match line.severity {
        Health::Down => 0,
        Health::Degraded => 1,
        Health::Unknown => 2,
        Health::Up => 3,
    });
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Module;

    fn item(kind: AttentionKind, title: &str, id: &str) -> Attention {
        Attention {
            kind,
            severity: Health::Degraded,
            title: title.into(),
            detail: String::new(),
            module: Module::Overview,
            suggestion: None,
            source: None,
            id: id.into(),
            since: None,
            known_until: None,
            told_by: Vec::new(),
            affects: Vec::new(),
            symptoms: Vec::new(),
        }
    }

    #[test]
    fn a_service_with_several_symptoms_is_one_card() {
        let mut app = item(AttentionKind::App, "Hermes", "service:hermes");
        app.source = Some("hermes".into());
        app.detail = "https://hermes.example.org".into();
        let mut check = item(AttentionKind::Check, "hermes check", "service:hermes");
        check.source = Some("checks".into());
        let mut agent = item(AttentionKind::Agent, "Hermes agent", "service:hermes");
        agent.severity = Health::Down;
        let provider = item(AttentionKind::Provider, "hermes", "service:hermes");
        let out = group(vec![provider, app, check, agent], &[]);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].severity, Health::Down);
        assert_eq!(out[0].symptoms.len(), 3);
        assert!(out[0].symptoms.contains(&"hermes check".to_string()));
        assert!(out[0].symptoms.contains(&"Hermes agent".to_string()));
    }

    #[test]
    fn a_machine_that_is_down_explains_the_services_on_it() {
        let mut machine = item(AttentionKind::Machine, "nas", "machine:nas");
        machine.severity = Health::Down;
        let mut plex = item(AttentionKind::App, "Plex", "service:plex");
        plex.source = Some("plex".into());
        let mut sonarr = item(AttentionKind::App, "Sonarr", "service:sonarr");
        sonarr.source = Some("sonarr".into());
        let mut other = item(AttentionKind::App, "Wiki", "service:wiki");
        other.source = Some("wiki".into());
        let homes = [
            ("service:plex".to_string(), "nas".to_string()),
            ("service:sonarr".to_string(), "nas".to_string()),
            ("service:wiki".to_string(), "box".to_string()),
        ];
        let out = group(vec![plex, sonarr, other, machine], &homes);
        assert_eq!(out.len(), 2);
        assert_eq!(out[0].kind, AttentionKind::Machine);
        assert_eq!(out[0].affects, ["Plex", "Sonarr"]);
        assert_eq!(out[1].title, "Wiki");
    }

    #[test]
    fn a_store_that_is_down_explains_the_services_of_its_machine() {
        let mut pool = item(AttentionKind::Storage, "nas · tank", "stored:nas · tank");
        pool.severity = Health::Down;
        let mut plex = item(AttentionKind::App, "Plex", "service:plex");
        plex.source = Some("plex".into());
        let mut wiki = item(AttentionKind::App, "Wiki", "service:wiki");
        wiki.source = Some("wiki".into());
        let homes = [
            ("service:plex".to_string(), "nas".to_string()),
            ("service:wiki".to_string(), "web".to_string()),
        ];
        let out = group(vec![plex, wiki, pool], &homes);
        assert_eq!(out.len(), 2);
        assert_eq!(out[0].kind, AttentionKind::Storage);
        assert_eq!(out[0].affects, ["Plex"]);
        assert_eq!(out[1].title, "Wiki");
    }

    #[test]
    fn a_down_machine_keeps_the_store_inside_its_card() {
        let mut machine = item(AttentionKind::Machine, "nas", "machine:nas");
        machine.severity = Health::Down;
        let mut pool = item(AttentionKind::Storage, "nas · tank", "stored:nas · tank");
        pool.severity = Health::Down;
        let mut plex = item(AttentionKind::App, "Plex", "service:plex");
        plex.source = Some("plex".into());
        let homes = [("service:plex".to_string(), "nas".to_string())];
        let out = group(vec![machine, pool, plex], &homes);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].kind, AttentionKind::Machine);
        assert!(out[0].affects.contains(&"nas · tank".to_string()));
        assert!(out[0].affects.contains(&"Plex".to_string()));
    }

    #[test]
    fn a_check_and_an_app_of_the_same_thing_are_one_card() {
        let mut check = item(AttentionKind::Check, "Plex", "check:web/Plex");
        check.severity = Health::Down;
        check.source = Some("checks".into());
        let mut app = item(AttentionKind::App, "Plex", "check:web/Plex");
        app.source = Some("apps".into());
        let out = group(vec![check, app], &[]);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].severity, Health::Down);
        assert_eq!(out[0].symptoms.len(), 0);
    }

    #[test]
    fn a_service_keeps_the_names_of_other_sources_and_the_earliest_start() {
        let mut one = item(AttentionKind::Alert, "API", "service:api");
        one.since = Some(time::rfc3339(200));
        one.source = Some("alerts".into());
        let mut two = item(AttentionKind::App, "api", "service:api");
        two.since = Some(time::rfc3339(100));
        two.source = Some("api".into());
        two.told_by.push("API alert".into());
        let out = group(vec![one, two], &[]);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].since.as_deref(), Some(time::rfc3339(100).as_str()));
        assert!(out[0]
            .symptoms
            .iter()
            .any(|name| name == "api" || name == "API"));
    }

    #[test]
    fn items_of_one_kind_are_one_line_and_what_stopped_comes_first() {
        let mut app = item(AttentionKind::App, "Plex", "service:plex");
        app.severity = Health::Degraded;
        app.detail = "https://plex.example.org".into();
        let mut other = item(AttentionKind::App, "Sonarr", "service:sonarr");
        other.severity = Health::Degraded;
        let mut job = item(AttentionKind::Job, "backup/night", "job:backup");
        job.severity = Health::Down;
        let mut machine = item(AttentionKind::Machine, "nas", "machine:nas");
        machine.severity = Health::Down;
        let items = [app, other, job, machine];
        let all = lines(&items);
        assert_eq!(all.len(), 3);
        assert_eq!(all[0].severity, Health::Down);
        assert_eq!(all[1].severity, Health::Down);
        assert_eq!(all[2].kind, AttentionKind::App);
        assert_eq!(all[2].count(), 2);
        assert_eq!(Counts::of(&items).stopped, 2);
        assert_eq!(Counts::of(&items).attention, 2);
    }

    #[test]
    fn a_line_says_what_it_is_without_an_address_and_takes_the_earliest_moment() {
        let i18n = I18n::load().unwrap();
        let mut bazarr = item(AttentionKind::SignIn, "Bazarr", "sign-in:bazarr");
        bazarr.detail = "https://bazarr.example.org".into();
        bazarr.severity = Health::Degraded;
        bazarr.since = Some(time::rfc3339(200));
        assert_eq!(text_of(&i18n, Lang::Pt, &bazarr), "Bazarr abre sem login");
        assert!(!text_of(&i18n, Lang::En, &bazarr).contains("://"));
        let mut two = item(AttentionKind::App, "Plex", "service:plex");
        two.since = Some(time::rfc3339(300));
        let mut one = item(AttentionKind::App, "Sonarr", "service:sonarr");
        one.since = Some(time::rfc3339(100));
        let items = [two, one];
        let out = lines(&items);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].since(), Some(time::rfc3339(100).as_str()));
        assert_eq!(out[0].text(&i18n, Lang::Pt), "2 aplicativos não respondem");
        assert_eq!(Counts::of(&[]).total(), 0);
        // One no source confirms any more is told apart, and says so.
        let mut lost = item(AttentionKind::App, "Lidarr", "service:lidarr");
        lost.known_until = Some(time::rfc3339(100));
        let items = [items[0].clone(), lost];
        let out = lines(&items);
        assert_eq!(out.len(), 2);
        let away = i18n.t(Lang::Pt, "attention.not_known");
        assert!(out[1].text(&i18n, Lang::Pt).ends_with(away));
        assert!(!out[0].text(&i18n, Lang::Pt).ends_with(away));
    }
}
