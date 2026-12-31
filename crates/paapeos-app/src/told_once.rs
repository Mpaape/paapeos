//! One fact, told once, when two programs report it (ADR 92): two that measure
//! the same machines, or a pair that keeps the same alerts. The first source
//! of the configuration that says it is the one that is read. How each source
//! answered is said apart, as before.

use paapeos_core::api::{Attention, AttentionKind, NetSource};
use paapeos_core::model::{time, Alert, Bandwidth, Disk, Filesystem, Machine, Pool};
use paapeos_core::Section;
use std::collections::BTreeSet;

/// Keeps the first item of each key.
fn first_of<T, K: Ord>(section: &mut Section<Vec<T>>, key: impl Fn(&T) -> K) {
    if let Section::Ready(items) = section {
        let mut seen = BTreeSet::new();
        items.retain(|item| seen.insert(key(item)));
    }
}

/// The machines, each by the address its metrics are read at. Of two that
/// speak of one, a source that could read it is believed.
pub(crate) fn machines(section: &mut Section<Vec<Machine>>) {
    if let Section::Ready(items) = section {
        let read: BTreeSet<_> = items.iter().filter(|one| one.up).map(own).collect();
        items.retain(|one| one.up || !read.contains(&own(one)));
    }
    first_of(section, own);
}

fn own(machine: &Machine) -> (String, String) {
    (machine.name.clone(), machine.instance.clone())
}

/// The alerts, each by its name and its labels, but for those that only say
/// which of a pair speaks.
pub(crate) fn alerts(section: &mut Section<Vec<Alert>>) {
    first_of(section, crate::alerts::telling);
}

/// The pools, each by its machine and its name.
pub(crate) fn pools(section: &mut Section<Vec<Pool>>) {
    first_of(section, |one| (one.machine.clone(), one.name.clone()));
}

/// The disks, each by its machine and its device.
pub(crate) fn disks(section: &mut Section<Vec<Disk>>) {
    first_of(section, |one| (one.machine.clone(), one.device.clone()));
}

/// The filesystems, each by its machine and where it is mounted.
pub(crate) fn filesystems(section: &mut Section<Vec<Filesystem>>) {
    first_of(section, |one| (one.machine.clone(), one.mountpoint.clone()));
}

/// The sources of throughput, without one whose every interface an earlier
/// one reports: its totals are of all it reports, so it is told whole or not
/// at all.
pub(crate) fn bandwidth(sources: &mut Vec<NetSource<Bandwidth>>) {
    let mut seen = BTreeSet::new();
    sources.retain(|source| {
        let Section::Ready(data) = &source.data else {
            return true;
        };
        let own = data.interfaces.iter();
        let more = own.filter(|one| seen.insert((one.machine.clone(), one.interface.clone())));
        more.count() > 0 || data.interfaces.is_empty()
    });
}

/// Whether `a` and `b` are one failure that two sources tell, or two kinds of
/// look at one thing: its check, its alert and its own address. A source of
/// data that fails is said apart: it is not known how its things are.
fn same_failure(a: &Attention, b: &Attention) -> bool {
    let provider = |one: &Attention| one.kind == AttentionKind::Provider;
    !a.id.is_empty()
        && a.id == b.id
        && !provider(a)
        && !provider(b)
        && a.known_until.is_some() == b.known_until.is_some()
        && (a.kind != b.kind || a.source != b.source)
}

/// `into` with what `from` says of the same failure: as bad as the worse of
/// them, since the earlier, by every name it was told.
fn absorb(into: &mut Attention, from: Attention) {
    into.severity = into.severity.worst(from.severity);
    let since = |one: &Option<String>| one.as_deref().and_then(time::unix);
    let earlier = match (since(&into.since), since(&from.since)) {
        (Some(own), Some(other)) => other < own,
        (own, _) => own.is_none(),
    };
    if earlier {
        into.since = from.since;
    }
    // An alert says what is wrong; a check or an app, only where it is.
    if from.kind == AttentionKind::Alert && !from.detail.is_empty() {
        into.detail = from.detail;
    }
    into.suggestion = into.suggestion.take().or(from.suggestion);
    let names = from.told_by.into_iter().chain([from.title]);
    for name in names {
        if name != into.title && !into.told_by.contains(&name) {
            into.told_by.push(name);
        }
    }
}

/// What needs attention, without what another source said in the same words,
/// and with one item for each failure, whoever tells it. Each source is still
/// followed apart for the notices.
pub(crate) fn attention(items: &mut Vec<Attention>) {
    let mut kept: Vec<Attention> = Vec::with_capacity(items.len());
    for mut item in items.drain(..) {
        let said = kept.iter().any(|one| {
            one.source != item.source
                && one.kind == item.kind
                && one.module == item.module
                && one.title == item.title
                && one.detail == item.detail
        });
        if said {
            continue;
        }
        match kept.iter_mut().find(|one| same_failure(one, &item)) {
            // What was looked at says more of it than the alert about it.
            Some(one) if one.kind == AttentionKind::Alert && item.kind != AttentionKind::Alert => {
                std::mem::swap(one, &mut item);
                absorb(one, item);
            }
            Some(one) => absorb(one, item),
            None => kept.push(item),
        }
    }
    *items = kept;
}

#[cfg(test)]
mod tests {
    use super::*;
    use paapeos_core::model::BandwidthInterface;

    fn machine(name: &str, port: u16, up: bool) -> Machine {
        Machine {
            name: name.into(),
            instance: format!("192.0.2.11:{port}"),
            up,
            cpu_percent: None,
            memory_percent: None,
            memory_total_bytes: None,
            root_avail_bytes: None,
            root_size_bytes: None,
        }
    }

    #[test]
    fn a_machine_two_programs_measure_is_one() {
        let mut section = Section::Ready(vec![
            machine("alfa", 9100, false),
            machine("alfa", 9100, true),
            machine("alfa", 9100, true),
            // Of the same name, at another address, it is another one.
            machine("alfa", 9200, false),
        ]);
        machines(&mut section);
        let left = section.ready().unwrap();
        assert_eq!(
            left,
            &[machine("alfa", 9100, true), machine("alfa", 9200, false)]
        );
    }

    #[test]
    fn an_alert_of_a_pair_is_one_and_of_two_machines_are_two() {
        let alert = |instance: &str| Alert {
            name: "DiskFilling".into(),
            severity: "warning".into(),
            summary: String::new(),
            since: String::new(),
            labels: [("instance".to_string(), instance.to_string())].into(),
            ..Alert::default()
        };
        let mut section = Section::Ready(vec![alert("alfa"), alert("beta"), alert("alfa")]);
        alerts(&mut section);
        assert_eq!(section.ready().unwrap(), &[alert("alfa"), alert("beta")]);
    }

    #[test]
    fn a_source_that_adds_no_interface_is_not_told_again() {
        let source = |name: &str, interfaces: &[&str]| NetSource {
            name: name.into(),
            data: Section::Ready(Bandwidth {
                interfaces: interfaces
                    .iter()
                    .map(|interface| BandwidthInterface {
                        machine: "alfa".into(),
                        interface: (*interface).into(),
                        receive_bytes_per_second: None,
                        transmit_bytes_per_second: None,
                        up: None,
                    })
                    .collect(),
                receive_bytes_per_second: None,
                transmit_bytes_per_second: None,
            }),
        };
        let mut sources = vec![
            source("one", &["eth0", "eth1"]),
            source("two", &["eth0"]),
            source("three", &["eth0", "wan"]),
            source("empty", &[]),
        ];
        bandwidth(&mut sources);
        let names: Vec<&str> = sources.iter().map(|one| one.name.as_str()).collect();
        assert_eq!(names, ["one", "three", "empty"]);
    }
}
