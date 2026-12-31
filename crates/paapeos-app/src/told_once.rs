//! One fact, told once, when two programs report it (ADR 92): two that measure
//! the same machines, or a pair that keeps the same alerts. The first source
//! of the configuration that says it is the one that is read. How each source
//! answered is said apart, as before.

use paapeos_core::api::{Attention, NetSource};
use paapeos_core::model::{Alert, Bandwidth, Disk, Filesystem, Machine, Pool};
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

/// The alerts, each by its name and all its labels.
pub(crate) fn alerts(section: &mut Section<Vec<Alert>>) {
    first_of(section, |one| (one.name.clone(), one.labels.clone()));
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

/// What needs attention, without what another source said in the same words.
/// Each source is still followed apart for the notices.
pub(crate) fn attention(items: &mut Vec<Attention>) {
    let mut kept: Vec<Attention> = Vec::with_capacity(items.len());
    for item in items.drain(..) {
        let said = kept.iter().any(|one| {
            one.source != item.source
                && one.kind == item.kind
                && one.module == item.module
                && one.title == item.title
                && one.detail == item.detail
        });
        if !said {
            kept.push(item);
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
