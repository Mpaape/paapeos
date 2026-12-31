//! The storage (ADR 88): how much room is left and whether the disks are
//! well. The figure has the pools, the volumes past their limit (without a
//! pool and with none past it, the fullest volumes) and the disks; the rows
//! after it hold every volume and every disk.

use super::machines::DISK_LIMIT;
use super::states::{rows, said, Answer};
use super::{read_ago, robustness_health, source_failures, Texts};
use paapeos_core::api::Storage;
use paapeos_core::model::{
    time, Backup, Disk, Filesystem, Health, Module, Pool, Volume, VolumeClaim,
};
use paapeos_core::presentation::figure::{self, Device, DeviceGroup, Figure, Stored, POOLS_MAX};
use paapeos_core::presentation::format;
use paapeos_core::presentation::ui::{
    Action, Block, Card, CardStyle, Meter, Screen, Status, Target,
};
use paapeos_core::service::{is_backup_page, Capability, ServiceInfo};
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

/// How a disk is, beside its pool: sectors that wait to be read again are a
/// line of the disk, unless they grow or a pool of its machine is not well.
/// One whose report is old is not known to be in order.
fn state(disk: &Disk, rooms: &[Room], now: u64) -> Health {
    let health = match disk.health() {
        Health::Up if disk.old(now).is_some() => Health::Unknown,
        Health::Up if by_its_pool(disk, rooms) => Health::Degraded,
        health => health,
    };
    if disk.temperature_high() {
        health.worst(Health::Degraded)
    } else {
        health
    }
}

fn by_its_pool(disk: &Disk, rooms: &[Room]) -> bool {
    let unwell = |room: &Room| matches!(room.state, Health::Down | Health::Degraded);
    disk.pending_sectors.unwrap_or(0) > 0
        && rooms
            .iter()
            .any(|room| room.pool && room.machine == disk.machine && unwell(room))
}

/// The figure: the rooms that are [shown], and the disks by machine.
fn drawn(tx: &Texts, rooms: &[Room], disks: &[Disk], now: u64) -> Figure {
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
            state: Some(state(disk, rooms, now)).filter(|health| *health != Health::Up),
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
fn worst(tx: &Texts, rooms: &[Room], disks: &[Disk], now: u64) -> Option<(String, Health)> {
    let disk = |health| {
        let one = disks
            .iter()
            .filter(|disk| state(disk, rooms, now) == health)
            .min_by_key(|disk| !disk.temperature_high())?;
        let key = match health {
            Health::Down if one.temperature_failed() => "storage.disk_hot",
            Health::Down => "storage.disk_failed",
            _ if one.temperature_high() => "storage.disk_hot",
            _ if one.reallocated_sectors.unwrap_or(0) > 0 => "storage.disk_worn",
            _ if one.pending_grew() => "storage.disk_pending",
            _ => "storage.disk_pool",
        };
        let number = |count: Option<u64>| count.unwrap_or(0).to_string();
        let temperature = one
            .temperature_celsius
            .map_or_else(String::new, |celsius| format!("{celsius:.0}"));
        let text = tx
            .t(key)
            .replace("{count}", &number(one.pending_sectors))
            .replace("{before}", &number(one.pending_before))
            .replace("{disk}", &disk_name(tx, one))
            .replace("{machine}", &one.machine)
            .replace("{temp}", &temperature);
        // A verdict of an old report says so.
        let text = match one.old(now) {
            Some(age) => format!("{text}. {}", read_ago(tx.i18n, tx.lang, age)),
            None => text,
        };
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
fn answer(tx: &Texts, rooms: &[Room], disks: &[Disk], now: u64) -> Answer {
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
    let (sentence, health) = worst(tx, rooms, disks, now).unwrap_or_else(|| {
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
fn disk_rows(tx: &Texts, rooms: &[Room], disks: &[Disk], now: u64) -> Vec<Card> {
    let mut groups: Vec<Vec<&Disk>> = Vec::new();
    for disk in disks {
        let alike = |other: &Disk| {
            (
                &other.machine,
                &other.model,
                other.capacity_bytes,
                state(other, rooms, now),
                heat(other),
                sectors(other),
            ) == (
                &disk.machine,
                &disk.model,
                disk.capacity_bytes,
                state(disk, rooms, now),
                heat(disk),
                sectors(disk),
            )
        };
        match groups.iter_mut().find(|group| alike(group[0])) {
            Some(group) => group.push(disk),
            None => groups.push(vec![disk]),
        }
    }
    let row = |group: &Vec<&Disk>| disk_row(tx, group, state(group[0], rooms, now), now);
    groups.iter().map(row).collect()
}

/// The sectors a disk replaced, and those it could not read.
fn sectors(disk: &Disk) -> (u64, u64) {
    let (replaced, pending) = (disk.reallocated_sectors, disk.pending_sectors);
    (replaced.unwrap_or(0), pending.unwrap_or(0))
}

/// How hot a disk is: normal, marked, asking for attention or failed.
fn heat(disk: &Disk) -> u8 {
    if disk.temperature_failed() {
        3
    } else if disk.temperature_needs_attention() {
        2
    } else if disk.temperature_high() {
        1
    } else {
        0
    }
}

/// What the sectors of `disk` are, in words: how many it replaced, and how
/// many wait to be read again, with since when they are that many.
fn sectors_said(tx: &Texts, disk: &Disk, now: u64) -> Vec<String> {
    let (replaced, pending) = sectors(disk);
    let mut says = Vec::new();
    if replaced > 0 {
        says.push(tx.count("storage.replaced", replaced));
    }
    if pending > 0 {
        let waits = tx.count("storage.pending", pending);
        let since = disk.pending_since.as_deref().and_then(time::unix);
        let still = since.map(|since| now.saturating_sub(since));
        let more = match (disk.pending_before, still) {
            (Some(before), _) if disk.pending_grew() => Some(
                tx.t("storage.pending_grew")
                    .replace("{before}", &before.to_string()),
            ),
            (_, Some(still)) if still >= 3600 => Some(
                tx.t("storage.pending_still")
                    .replace("{time}", &tx.lasting(still)),
            ),
            _ => None,
        };
        says.push(match more {
            Some(more) => format!("{waits}, {more}"),
            None => waits,
        });
    }
    says
}

fn disk_row(tx: &Texts, group: &[&Disk], health: Health, now: u64) -> Card {
    let (first, count) = (group[0], group.len() as u64);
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
    let hot = group.iter().any(|disk| disk.temperature_high());
    let hours = group.iter().filter_map(|disk| disk.power_on_hours).max();
    let mut says = vec![first.machine.clone()];
    match health {
        // One with an old report says how old it is, under this.
        Health::Unknown if first.old(now).is_none() => {
            says.push(tx.count("storage.no_state", count));
        }
        Health::Down if first.smart_passed == Some(false) => {
            says.push(tx.t("storage.smart_failed"));
        }
        _ => {}
    }
    // Disks that say the same number each have it.
    says.extend(sectors_said(tx, first, now));
    says.extend(first.old(now).map(|age| read_ago(tx.i18n, tx.lang, age)));
    says.extend(hottest.map(|celsius| format!("{celsius:.0} °C")));
    says.extend(hours.map(|hours| {
        let hours = hours.to_string();
        tx.t("storage.on_for").replace("{hours}", &hours)
    }));
    let label = if hot {
        tx.t("storage.hot")
    } else {
        tx.t(match health {
            Health::Unknown => "figure.no_reading",
            _ => "figure.attention",
        })
    };
    Card {
        title,
        subtitle: Some(says.join(" · ")),
        value: (health == Health::Up && !hot && sectors(first).1 == 0)
            .then(|| tx.t("storage.in_order")),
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

fn internal_name(name: &str) -> bool {
    name.starts_with("pvc-")
}

fn claim_title(tx: &Texts, name: &str) -> String {
    if internal_name(name) {
        tx.t("storage.claim_unnamed")
    } else {
        name.to_string()
    }
}

fn phase_words(tx: &Texts, phase: &str) -> String {
    let key = match phase.to_ascii_lowercase().as_str() {
        "bound" => "storage.phase.bound",
        "pending" => "storage.phase.pending",
        "lost" => "storage.phase.lost",
        "available" => "storage.phase.available",
        "released" => "storage.phase.released",
        "failed" => "storage.phase.failed",
        _ => "storage.phase.unknown",
    };
    tx.t(key)
}

fn volume_state_words(tx: &Texts, state: &str) -> String {
    let key = match state.to_ascii_lowercase().as_str() {
        "attached" => "storage.volume_state.attached",
        "detached" => "storage.volume_state.detached",
        "creating" => "storage.volume_state.creating",
        "deleting" => "storage.volume_state.deleting",
        _ => "storage.volume_state.unknown",
    };
    tx.t(key)
}

fn robustness_words(tx: &Texts, robustness: &str) -> String {
    let key = match robustness.to_ascii_lowercase().as_str() {
        "healthy" => "storage.robustness.healthy",
        "degraded" => "storage.robustness.degraded",
        "faulted" => "storage.robustness.faulted",
        _ => "storage.robustness.unknown",
    };
    tx.t(key)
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
            .map(|claim| {
                let phase = phase_words(tx, &claim.phase);
                Card {
                    title: claim_title(tx, &claim.name),
                    subtitle: Some(format!("{} · {phase}", claim.namespace)),
                    status: said(claim.health(), phase.clone()),
                    ..Card::default()
                }
            }),
    );
    cards.extend(
        volumes
            .iter()
            .filter(|volume| !whole(volume))
            .map(|volume| {
                let health = robustness_health(&volume.robustness);
                let state = volume_state_words(tx, &volume.state);
                let robustness = robustness_words(tx, &volume.robustness);
                let says: Vec<String> = volume
                    .namespace
                    .iter()
                    .cloned()
                    .chain([state, robustness.clone()])
                    .collect();
                let title = volume
                    .claim
                    .as_deref()
                    .filter(|claim| !internal_name(claim))
                    .map(str::to_string)
                    .unwrap_or_else(|| tx.t("storage.volume_unnamed"));
                Card {
                    title,
                    subtitle: Some(says.join(" · ")),
                    status: said(health, robustness),
                    ..Card::default()
                }
            }),
    );
    cards
}

fn ready<T>(data: &Section<Vec<T>>) -> &[T] {
    data.ready().map_or(&[], Vec::as_slice)
}

/// One backup: when it last finished well, and a warning when that is late.
fn backup_card(tx: &Texts, backup: &Backup, now: u64) -> Card {
    let at = backup
        .last_success
        .as_deref()
        .map(|at| match time::unix(at) {
            Some(unix) => format::timestamp(&time::rfc3339(unix)),
            None => format::timestamp(at),
        });
    let last = at.as_deref().map_or_else(
        || tx.t("storage.backup_none"),
        |at| tx.with("storage.backup_last", &[("at", at)]),
    );
    let since = backup
        .last_success
        .as_deref()
        .and_then(time::unix)
        .map(|at| tx.lasting(now.saturating_sub(at)));
    let late = backup.late(now);
    Card {
        title: backup.name.clone(),
        subtitle: backup.namespace.clone(),
        lines: vec![last],
        value: since,
        status: late.then(|| Status {
            health: Health::Degraded,
            label: tx.t("storage.backup_late"),
        }),
        ..Card::default()
    }
}

/// The backups block: every backup job that copies data, and the way to the
/// backup program when one is registered.
fn backup_block(tx: &Texts, data: &Storage, services: &[ServiceInfo], now: u64) -> Option<Block> {
    let mut cards: Vec<Card> = ready(&data.backups)
        .iter()
        .map(|backup| backup_card(tx, backup, now))
        .collect();
    for service in services.iter().filter(|service| is_backup_page(service)) {
        let Some(url) = service.url.as_deref() else {
            continue;
        };
        let label = tx.with("storage.open_backup", &[("name", &service.name)]);
        cards.push(Card {
            title: service.name.clone(),
            action: Some(Action {
                label,
                url: url.to_string(),
                target: None,
            }),
            ..Card::default()
        });
    }
    (!cards.is_empty()).then(|| Block::Cards {
        title: tx.t("storage.backups"),
        style: CardStyle::Panel,
        cards,
    })
}

/// The storage screen: the figure with its answer, then every volume, every
/// disk and what the cluster keeps.
pub fn storage(tx: &Texts, data: &Storage) -> Screen {
    storage_with(tx, data, &[])
}

/// [`storage`], with the registered services that the backups block links to.
pub fn storage_with(tx: &Texts, data: &Storage, services: &[ServiceInfo]) -> Screen {
    let (filesystems, disks) = (ready(&data.filesystems), ready(&data.disks));
    let rooms = all_rooms(ready(&data.pools), filesystems);
    let now = time::now_unix();
    let nothing = || Figure::Store {
        pools: Vec::new(),
        devices: Vec::new(),
    };
    let mut blocks = if !(rooms.is_empty() && disks.is_empty()) {
        let answer = answer(tx, &rooms, disks, now);
        let summary = in_words(tx, &rooms, disks);
        let mut blocks = vec![
            drawn(tx, &rooms, disks, now).block(&summary),
            answer.block(),
        ];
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
    blocks.extend(rows(count, disk_rows(tx, &rooms, disks, now)));
    if let Some(backups) = backup_block(tx, data, services, now) {
        blocks.push(backups);
    }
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
        ("storage.backups", data.backups.failure()),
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
    let again = Target::Module {
        module: Module::Storage,
    };
    let blocks = tx.settle_failures(blocks, "storage.off_what", again);
    tx.screen(Module::Storage, blocks)
}

#[cfg(test)]
mod tests;
