//! The storage (ADR 88): how much room is left and whether the disks are
//! well. The figure has the pools, the volumes past their limit (without a
//! pool and with none past it, the fullest volumes) and the disks; the rows
//! after it hold every volume and every disk.

use super::machines::DISK_LIMIT;
use super::states::{rows, said, Answer};
use super::{robustness_health, source_failures, Texts};
use paapeos_core::api::Storage;
use paapeos_core::model::{Disk, Filesystem, Health, Module, Pool, Volume, VolumeClaim};
use paapeos_core::presentation::figure::{self, Device, DeviceGroup, Figure, Stored, POOLS_MAX};
use paapeos_core::presentation::format;
use paapeos_core::presentation::i18n::TextKey;
use paapeos_core::presentation::ui::{Card, Meter, Screen, Target};
use paapeos_core::service::Capability;
use paapeos_core::Section;

/// Something that holds files: a pool, or a file system outside one.
struct Room<'a> {
    machine: &'a str,
    /// The name of a pool, or where a file system is mounted.
    name: &'a str,
    /// Its size and what is free of it; `None` when nobody said.
    size: Option<(u64, u64)>,
    /// What the pool says of itself; a file system says nothing.
    state: Health,
    pool: bool,
    kind: &'a str,
}

impl Room<'_> {
    fn percent(&self) -> Option<f64> {
        let (size, free) = self.size?;
        super::used_percent(size, free)
    }

    fn full(&self) -> bool {
        self.percent().is_some_and(|percent| percent > DISK_LIMIT)
    }

    /// Its name for a person: a pool by its own, the disk a system runs on
    /// by its machine.
    fn called(&self) -> String {
        match (self.pool, self.name) {
            (true, name) => name.to_string(),
            (false, "/") => self.machine.to_string(),
            (false, name) => format!("{} · {name}", self.machine),
        }
    }
}

/// Whether `fs` is a file system of `pool`: what is free in it is what is
/// free in the pool.
fn of_pool(fs: &Filesystem, pool: &Pool) -> bool {
    let path = fs.mountpoint.strip_prefix('/');
    let inside = path
        .and_then(|path| path.strip_prefix(pool.name.as_str()))
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'));
    fs.fstype == "zfs" && fs.machine == pool.machine && inside
}

/// The size of `pool` and what is free of it. One that does not say has what
/// its file systems hold, and what the first of them says is free: they
/// share it.
fn size(pool: &Pool, filesystems: &[Filesystem]) -> Option<(u64, u64)> {
    if let (Some(size), Some(free)) = (pool.size_bytes, pool.free_bytes) {
        return Some((size, free)).filter(|(size, _)| *size > 0);
    }
    let own: Vec<&Filesystem> = filesystems.iter().filter(|fs| of_pool(fs, pool)).collect();
    let free = own.iter().map(|fs| fs.avail_bytes).max()?;
    let held: u64 = own
        .iter()
        .map(|fs| fs.size_bytes.saturating_sub(fs.avail_bytes))
        .sum();
    Some((held.saturating_add(free), free)).filter(|(size, _)| *size > 0)
}

/// The pools, the largest first, then what is outside them, the fullest first.
fn all_rooms<'a>(pools: &'a [Pool], filesystems: &'a [Filesystem]) -> Vec<Room<'a>> {
    let mut pooled: Vec<Room> = pools
        .iter()
        .map(|pool| Room {
            machine: &pool.machine,
            name: &pool.name,
            size: size(pool, filesystems),
            state: pool.health(),
            pool: true,
            kind: "",
        })
        .collect();
    // The one that holds the most first: it is the one drawn large.
    pooled.sort_by_key(|room| std::cmp::Reverse(room.size.map(|(size, _)| size)));
    let mut others: Vec<Room> = filesystems
        .iter()
        .filter(|fs| !pools.iter().any(|pool| of_pool(fs, pool)))
        .map(|fs| Room {
            machine: &fs.machine,
            name: &fs.mountpoint,
            size: (fs.size_bytes > 0).then_some((fs.size_bytes, fs.avail_bytes)),
            state: Health::Up,
            pool: false,
            kind: &fs.fstype,
        })
        .collect();
    let used = |room: &Room| room.percent().unwrap_or(-1.0);
    others.sort_by(|a, b| used(b).total_cmp(&used(a)));
    pooled.extend(others);
    pooled
}

/// The room that holds most, of those that say their size.
fn largest<'a, 'b>(rooms: &'b [Room<'a>]) -> Option<&'b Room<'a>> {
    let sized = rooms.iter().filter(|room| room.size.is_some());
    sized.max_by_key(|room| room.size.map(|(size, _)| size))
}

/// What the figure draws of `rooms`: the pools, and of the rest only what is
/// past its limit. Where there is neither, the fullest of the rest: what was
/// read is never a hollow place. Without a pool the number of the screen is
/// of the largest room: it is drawn first, as a pool would be, so that the
/// number and the drawing beside it speak of the same thing.
fn shown<'a, 'b>(rooms: &'b [Room<'a>]) -> Vec<&'b Room<'a>> {
    let marked = rooms.iter().filter(|room| room.pool || room.full());
    let mut marked: Vec<&Room> = marked.take(POOLS_MAX).collect();
    if marked.is_empty() {
        let sized = rooms.iter().filter(|room| room.size.is_some());
        return sized.take(POOLS_MAX).collect();
    }
    let pooled = rooms.iter().any(|room| room.pool);
    if let Some(main) = largest(rooms).filter(|_| !pooled) {
        marked.retain(|room| !std::ptr::eq(*room, main));
        marked.insert(0, main);
        marked.truncate(POOLS_MAX);
    }
    marked
}

/// The figure: the rooms that are [shown], and the disks by machine.
fn drawn(tx: &Texts, rooms: &[Room], disks: &[Disk]) -> Figure {
    let pools = shown(rooms)
        .into_iter()
        .map(|room| {
            let (size, free) = room.size.unwrap_or_default();
            let state = match (room.size, room.state) {
                (None, _) => Some(Health::Unknown),
                (_, Health::Up) => None,
                (_, state) => Some(state),
            };
            let part = Stored {
                name: tx.t("storage.used"),
                bytes: size.saturating_sub(free),
            };
            figure::Pool {
                name: if !room.pool && room.name == "/" {
                    format!("{} · {}", room.machine, tx.t("storage.system_disk"))
                } else {
                    room.called()
                },
                capacity: size,
                parts: room.size.map(|_| part).into_iter().collect(),
                limit: Some(DISK_LIMIT),
                before: None,
                state,
            }
        })
        .collect();
    let mut devices: Vec<DeviceGroup> = Vec::new();
    for disk in disks {
        let device = Device {
            state: Some(disk.health()).filter(|health| *health != Health::Up),
            life: None,
        };
        match devices.iter_mut().find(|one| one.machine == disk.machine) {
            Some(group) => group.devices.push(device),
            None => devices.push(DeviceGroup {
                machine: disk.machine.clone(),
                devices: vec![device],
            }),
        }
    }
    Figure::Store { pools, devices }
}

/// The figure in words: how much of each it draws is in use, and how many
/// disks there are.
fn in_words(tx: &Texts, rooms: &[Room], disks: &[Disk]) -> String {
    let shown = shown(rooms).into_iter().map(|room| {
        let unread = || tx.t("figure.part_unread");
        let used = room.percent().map_or_else(unread, format::percent);
        format!("{} {used}", room.called())
    });
    let count = disks.len() as u64;
    let disks = (count > 0).then(|| tx.count("figure.disks", count));
    shown.chain(disks).collect::<Vec<_>>().join(" · ")
}

/// `WDC 8 TB`, or its size alone.
fn disk_name(tx: &Texts, disk: &Disk) -> String {
    let size = disk.capacity_bytes.map(|size| format::bytes(tx.lang, size));
    let model = disk.model.clone();
    match (model.filter(|model| !model.is_empty()), size) {
        (Some(model), Some(size)) => format!("{model} · {size}"),
        (Some(model), None) => model,
        (None, Some(size)) => tx.t("storage.disk_of").replace("{size}", &size),
        (None, None) => disk.device.clone(),
    }
}

/// The worst that is so, as the sentence of the screen, and how bad it is.
fn worst(tx: &Texts, rooms: &[Room], disks: &[Disk]) -> Option<(String, Health)> {
    let disk = |health| {
        let one = disks.iter().find(|disk| disk.health() == health)?;
        let key = match health {
            Health::Down => "storage.disk_failed",
            _ => "storage.disk_worn",
        };
        let text = tx
            .t(key)
            .replace("{disk}", &disk_name(tx, one))
            .replace("{machine}", &one.machine);
        Some((text, health))
    };
    let pool = |health| {
        let one = rooms
            .iter()
            .find(|room| room.pool && room.state == health)?;
        let key = match health {
            Health::Down => "storage.pool_down",
            _ => "storage.pool_degraded",
        };
        Some((tx.t(key).replace("{name}", one.name), health))
    };
    let full = || {
        let room = rooms.iter().find(|room| room.full())?;
        let text = tx
            .t("storage.past")
            .replace("{name}", &room.called())
            .replace("{percent}", &format::percent(room.percent()?));
        Some((text, Health::Degraded))
    };
    disk(Health::Down)
        .or_else(|| pool(Health::Down))
        .or_else(|| pool(Health::Degraded))
        .or_else(full)
        .or_else(|| disk(Health::Degraded))
}

fn free_of(tx: &Texts, key: &str, (size, free): (u64, u64)) -> String {
    tx.t(key)
        .replace("{free}", &format::bytes(tx.lang, free))
        .replace("{size}", &format::bytes(tx.lang, size))
}

/// The room of the first one, the worst that is so, and which disks say
/// nothing.
fn answer(tx: &Texts, rooms: &[Room], disks: &[Disk]) -> Answer {
    let known = |room: &&Room| room.size.is_some();
    let pool = rooms.iter().filter(|room| room.pool).find(known);
    let main = pool.or_else(|| largest(rooms));
    let number = main.and_then(|room| {
        let (_, free) = room.size?;
        let unit = tx.t("storage.unit_free");
        Some((format::bytes(tx.lang, free), unit))
    });
    let holds = main.and_then(|room| {
        let text = free_of(tx, "storage.free_detail", room.size?);
        Some(text.replace("{name}", &room.called()))
    });
    let silent = |machine: &str| {
        let own = disks.iter().filter(|disk| disk.machine == machine);
        let quiet = own.clone().filter(|disk| disk.health() == Health::Unknown);
        (quiet.count(), own.count())
    };
    let quiet = disks
        .iter()
        .find(|disk| disk.health() == Health::Unknown)
        .map(|disk| {
            let (count, total) = silent(&disk.machine);
            tx.t("storage.disks_silent")
                .replace("{n}", &count.to_string())
                .replace("{total}", &total.to_string())
                .replace("{machine}", &disk.machine)
        });
    let detail: Vec<String> = holds.into_iter().chain(quiet).collect();
    let (sentence, health) = worst(tx, rooms, disks).unwrap_or_else(|| {
        let used = main.and_then(|room| Some((room.called(), room.percent()?)));
        let text = used.map_or_else(
            || tx.t("figure.no_reading"),
            |(name, percent)| {
                tx.t("storage.in_use")
                    .replace("{name}", &name)
                    .replace("{percent}", &format::percent(percent))
            },
        );
        (text, Health::Up)
    });
    Answer {
        number,
        sentence,
        detail: detail.join(" "),
        health,
    }
}

fn room_row(tx: &Texts, room: &Room) -> Card {
    let says = room.size.map(|size| free_of(tx, "storage.free_row", size));
    let says = says.unwrap_or_else(|| tx.t("figure.part_unread"));
    let state = match room.size {
        None => Health::Unknown,
        Some(_) if room.full() && room.state == Health::Up => Health::Degraded,
        Some(_) => room.state,
    };
    let percent = room.percent();
    Card {
        title: room.called(),
        subtitle: Some(if room.pool {
            format!("{} · {says}", room.machine)
        } else {
            says
        }),
        value: percent.map(format::percent),
        meters: percent
            .map(|percent| Meter {
                label: tx.t("storage.used"),
                percent: Some(percent),
                limit: Some(DISK_LIMIT),
                usual: None,
            })
            .into_iter()
            .collect(),
        status: said(state, tx.t("figure.attention")).map(|mut status| {
            if state == Health::Unknown {
                status.label = tx.t("figure.no_reading");
            }
            status
        }),
        target: (!room.pool).then(|| disk_of(room)),
        lines: (!room.kind.is_empty())
            .then(|| format!("{} · {}", room.name, room.kind))
            .into_iter()
            .collect(),
        ..Card::default()
    }
}

/// The disk of the machine `room` is on, against its limit.
fn disk_of(room: &Room) -> Target {
    Target::Machine {
        machine: room.machine.to_string(),
        measure: Some("disk".to_string()),
    }
}

/// A row for the disks of one machine that are the same and say the same.
fn disk_rows(tx: &Texts, disks: &[Disk]) -> Vec<Card> {
    let mut groups: Vec<Vec<&Disk>> = Vec::new();
    for disk in disks {
        let alike = |other: &Disk| {
            (
                &other.machine,
                &other.model,
                other.capacity_bytes,
                other.health(),
            ) == (
                &disk.machine,
                &disk.model,
                disk.capacity_bytes,
                disk.health(),
            )
        };
        match groups.iter_mut().find(|group| alike(group[0])) {
            Some(group) => group.push(disk),
            None => groups.push(vec![disk]),
        }
    }
    groups.iter().map(|group| disk_row(tx, group)).collect()
}

fn disk_row(tx: &Texts, group: &[&Disk]) -> Card {
    let (first, count) = (group[0], group.len() as u64);
    let health = first.health();
    let title = match first.capacity_bytes {
        Some(size) if count > 1 => tx
            .count("storage.disks_of", count)
            .replace("{size}", &format::bytes(tx.lang, size)),
        _ if count > 1 => tx.count("figure.disks", count),
        _ => disk_name(tx, first),
    };
    let hottest = group
        .iter()
        .filter_map(|disk| disk.temperature_celsius)
        .max_by(f64::total_cmp);
    let hours = group.iter().filter_map(|disk| disk.power_on_hours).max();
    let sectors: u64 = group
        .iter()
        .map(|disk| disk.reallocated_sectors.unwrap_or(0) + disk.pending_sectors.unwrap_or(0))
        .sum();
    let mut says = vec![first.machine.clone()];
    match health {
        Health::Unknown => says.push(tx.count("storage.no_state", count)),
        Health::Down => says.push(tx.t("storage.smart_failed")),
        _ => {}
    }
    if sectors > 0 {
        says.push(format!("{}: {sectors}", tx.t("storage.bad_sectors")));
    }
    says.extend(hottest.map(|celsius| format!("{celsius:.0} °C")));
    says.extend(hours.map(|hours| {
        let hours = hours.to_string();
        tx.t("storage.on_for").replace("{hours}", &hours)
    }));
    let label = tx.t(match health {
        Health::Unknown => "figure.no_reading",
        _ => "figure.attention",
    });
    Card {
        title,
        subtitle: Some(says.join(" · ")),
        value: (health == Health::Up).then(|| tx.t("storage.in_order")),
        status: said(health, label),
        // Which they are, one step behind.
        lines: group
            .iter()
            .map(|disk| {
                let model = disk.model.as_deref().unwrap_or_default();
                format!("{} {model}", disk.device).trim_end().to_string()
            })
            .collect(),
        ..Card::default()
    }
}

/// What the cluster keeps: how much of it is in use and whole, and each that
/// is not.
fn cluster_rows(tx: &Texts, claims: &[VolumeClaim], volumes: &[Volume]) -> Vec<Card> {
    let bound = claims
        .iter()
        .filter(|claim| claim.health() == Health::Up)
        .count();
    let used = if claims.is_empty() {
        volumes.len()
    } else {
        bound
    };
    let whole = |volume: &&Volume| robustness_health(&volume.robustness) == Health::Up;
    let mut cards = Vec::new();
    if used > 0 {
        cards.push(Card {
            title: tx.count("storage.used_volumes", used as u64),
            subtitle: (!volumes.is_empty() && volumes.iter().all(|volume| whole(&volume)))
                .then(|| tx.t("storage.copies_whole")),
            ..Card::default()
        });
    }
    cards.extend(
        claims
            .iter()
            .filter(|claim| claim.health() != Health::Up)
            .map(|claim| Card {
                title: claim.name.clone(),
                subtitle: Some(format!("{} · {}", claim.namespace, claim.phase)),
                status: said(claim.health(), claim.phase.clone()),
                ..Card::default()
            }),
    );
    cards.extend(
        volumes
            .iter()
            .filter(|volume| !whole(volume))
            .map(|volume| {
                let health = robustness_health(&volume.robustness);
                let scope = volume.namespace.iter();
                let says = scope.chain([&volume.state, &volume.robustness]);
                Card {
                    title: volume.claim.as_deref().unwrap_or(&volume.name).to_string(),
                    subtitle: Some(says.map(String::as_str).collect::<Vec<_>>().join(" · ")),
                    status: said(health, tx.t(health.text_key())),
                    ..Card::default()
                }
            }),
    );
    cards
}

fn ready<T>(data: &Section<Vec<T>>) -> &[T] {
    data.ready().map_or(&[], Vec::as_slice)
}

/// The storage screen: the figure with its answer, then every volume, every
/// disk and what the cluster keeps.
pub fn storage(tx: &Texts, data: &Storage) -> Screen {
    let (filesystems, disks) = (ready(&data.filesystems), ready(&data.disks));
    let rooms = all_rooms(ready(&data.pools), filesystems);
    let nothing = || Figure::Store {
        pools: Vec::new(),
        devices: Vec::new(),
    };
    let mut blocks = if !(rooms.is_empty() && disks.is_empty()) {
        let answer = answer(tx, &rooms, disks);
        let summary = in_words(tx, &rooms, disks);
        let mut blocks = vec![drawn(tx, &rooms, disks).block(&summary), answer.block()];
        if let Some(room) = rooms.iter().find(|room| !room.pool && room.full()) {
            let open = tx.t("storage.open_machine").replace("{name}", room.machine);
            blocks.extend(tx.goes(open, disk_of(room)));
        }
        blocks
    } else if let Some(error) = data.filesystems.failure() {
        let again = Target::Module {
            module: Module::Storage,
        };
        tx.off(nothing(), &tx.t("storage.source"), error, again)
    } else {
        let (sentence, detail) = (tx.t("storage.none"), tx.t("storage.none_note"));
        let mut blocks = tx.hollow(nothing(), sentence, detail);
        blocks.extend(tx.add_service());
        blocks
    };
    let volumes = tx.count("storage.count_volumes", rooms.len() as u64);
    let cards = rooms.iter().map(|room| room_row(tx, room)).collect();
    blocks.extend(rows(volumes, cards));
    let count = tx.count("figure.disks", disks.len() as u64);
    blocks.extend(rows(count, disk_rows(tx, disks)));
    let cards = cluster_rows(tx, ready(&data.claims), ready(&data.volumes));
    blocks.extend(rows(tx.t("storage.cluster"), cards));

    // What did not answer while others did, once each.
    if !(rooms.is_empty() && disks.is_empty()) {
        let title = tx.t("storage.filesystems");
        blocks.extend(data.filesystems.failure().map(|e| tx.failed(title, e)));
    }
    for (title, failure) in [
        ("storage.pools", data.pools.failure()),
        ("storage.disks", data.disks.failure()),
        ("storage.claims", data.claims.failure()),
        ("storage.volumes", data.volumes.failure()),
    ] {
        let said = failure.filter(|error| Some(*error) != data.filesystems.failure());
        blocks.extend(said.map(|error| tx.failed(tx.t(title), error)));
    }
    if !data.filesystems.is_configured() {
        let hint = tx.hint_for(Capability::Machines);
        blocks.push(tx.not_configured(tx.t("storage.filesystems"), hint));
        if !data.volumes.is_configured() {
            let hint = tx.hint_for(Capability::Volumes);
            blocks.push(tx.not_configured(tx.t("storage.volumes"), hint));
        }
    }
    blocks.extend(source_failures(tx, &data.sources));
    tx.screen(Module::Storage, blocks)
}

#[cfg(test)]
mod tests;
