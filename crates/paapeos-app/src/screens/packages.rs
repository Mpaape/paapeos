//! Packages and images (ADR 91): how much room they take, and what takes it.
//! The figure is what is kept, by the room of each thing; the list has the
//! repositories, and the lines a device uses one with are a place of their
//! own.

use super::states::{rows, said, Answer};
use super::Texts;
use paapeos_core::model::{time, Health, Module};
use paapeos_core::packages::{
    Family, Known, Largest, PackageKind, PackageView, Packages, Place, RepositoryContents,
    RepositoryView, RepositoryWays, StepKind, VersionView,
};
use paapeos_core::presentation::figure::{Figure, Part};
use paapeos_core::presentation::format;
use paapeos_core::presentation::ui::{Block, Card, Command, Mark, Meter, Screen, Target, Tone};
use paapeos_core::section::{Failure, FailureKind};
use paapeos_core::service::Capability;
use serde_json::json;

/// How many of the things that take most room the first list names.
const NAMED: usize = 12;

fn load(tx: &Texts, percent: Option<f64>, parts: Vec<Part>) -> Figure {
    Figure::Load {
        measure: tx.t("packages.kept"),
        unit: "%".into(),
        percent,
        limit: None,
        before: None,
        parts,
        history: None,
        others: Vec::new(),
    }
}

fn place(repository: Option<&str>, package: Option<String>) -> Target {
    Target::Packages {
        repository: repository.map(str::to_string),
        package,
    }
}

/// `image:lab/site`, as a place names a thing.
fn thing(kind: PackageKind, name: &str) -> String {
    format!("{}:{name}", kind.slug())
}

/// `site` of `team/site`: what a disc has room for.
fn short(name: &str) -> &str {
    name.rsplit('/').next().unwrap_or(name)
}

/// One part of a figure, whose shares are of `all`, the sum of every part: a
/// layer that two things have is in both.
fn part(tx: &Texts, name: &str, bytes: u64, all: u64, target: Option<Target>) -> Part {
    // The precision lost above 2^53 bytes does not show in a share.
    #[allow(clippy::cast_precision_loss)]
    let share = bytes as f64 / all.max(1) as f64;
    Part {
        name: name.to_string(),
        share,
        value: Some(format::bytes(tx.lang, bytes)),
        state: None,
        target,
    }
}

/// `138 GB`, or `138 GB at least` as a detail says it.
fn at_least(tx: &Texts, at_least: bool) -> Option<String> {
    at_least.then(|| tx.t("packages.at_least"))
}

/// "Read 2 hours ago."
fn read_ago(tx: &Texts, read: Option<u64>, now: u64) -> Option<String> {
    let ago = tx.lasting(now.saturating_sub(read?));
    Some(tx.with("packages.read_ago", &[("time", &ago)]))
}

/// "NAS does not answer", or that it could not be read when it did answer.
fn silence(tx: &Texts, name: &str, failure: &Failure) -> String {
    let answered = matches!(
        failure.kind,
        FailureKind::Unauthorized | FailureKind::NotFound | FailureKind::Invalid
    );
    let key = if answered {
        "packages.unreadable"
    } else {
        "place.off"
    };
    tx.with(key, &[("name", name)])
}

/// The button that reads again, for whoever may.
fn again(tx: &Texts, repository: Option<&str>) -> Vec<Block> {
    if !tx.caller.is_some_and(|caller| caller.role.may_act()) {
        return Vec::new();
    }
    let arguments = repository.map_or_else(|| json!({}), |id| json!({ "repository": id }));
    let read = Command::call("packages_read", arguments).then(place(repository, None));
    tx.press(tx.t("packages.read_now"), read).into()
}

/// The button that leads to the lines of a device.
fn on_a_device(tx: &Texts, repository: &str, package: Option<String>) -> [Block; 2] {
    let target = Target::PackageWays {
        repository: repository.to_string(),
        package,
    };
    tx.goes(tx.t("packages.use"), target)
}

/// What a repository is, in a line: where it is and what it keeps.
fn described(tx: &Texts, one: &RepositoryView) -> String {
    let whereabouts = match one.place {
        Some(Place::Network) => Some(tx.t("packages.on_network")),
        Some(Place::Cloud) => Some(tx.t("packages.in_cloud")),
        _ => None,
    };
    let families = one.room.families.iter().filter_map(|room| {
        let key = match room.family {
            Family::Images => "packages.images",
            Family::Linux => "packages.linux",
            Family::Windows => "packages.windows",
            _ => return None,
        };
        Some(tx.count(key, room.versions))
    });
    let all: Vec<String> = whereabouts.into_iter().chain(families).collect();
    all.join(" \u{b7} ")
}

fn repository_row(tx: &Texts, one: &RepositoryView) -> Card {
    if let (None, Some(failure)) = (one.read, &one.failure) {
        return Card {
            title: silence(tx, &one.name, failure),
            target: Some(place(Some(&one.id), None)),
            ..tx.silent_row(&one.name, failure)
        };
    }
    #[allow(clippy::cast_precision_loss)]
    let meter = one.room.percent().map(|percent| Meter {
        label: tx.t("packages.of_limit"),
        percent: Some(percent as f64),
        ..Meter::default()
    });
    let (health, label) = match (&one.failure, one.nearly_full) {
        (Some(_), _) => (Health::Down, tx.t("figure.part_silent")),
        (None, true) => (Health::Degraded, tx.t("figure.attention")),
        (None, false) => (Health::Up, String::new()),
    };
    Card {
        title: one.name.clone(),
        subtitle: Some(if one.read.is_none() {
            tx.t("packages.not_read")
        } else {
            described(tx, one)
        }),
        value: one.read.map(|_| format::bytes(tx.lang, one.room.bytes())),
        status: said(health, label),
        meters: meter.into_iter().collect(),
        target: Some(place(Some(&one.id), None)),
        ..Card::default()
    }
}

fn largest_row(tx: &Texts, one: &Largest, whose: Option<&str>) -> Card {
    let kind = tx.t(&format!("packages.kind.{}", one.kind.slug()));
    let versions = tx.count("packages.versions", one.versions);
    let mut says = vec![kind, versions];
    says.extend(whose.map(str::to_string));
    Card {
        title: one.name.clone(),
        subtitle: Some(says.join(" \u{b7} ")),
        value: Some(format::bytes(tx.lang, one.bytes)),
        target: Some(place(
            Some(&one.repository),
            Some(thing(one.kind, &one.name)),
        )),
        ..Card::default()
    }
}

/// The place of the packages.
#[must_use]
pub fn packages(tx: &Texts, view: &Packages) -> Screen {
    screen(tx.t("packages.title"), packages_blocks(tx, view))
}

fn screen(title: String, blocks: Vec<Block>) -> Screen {
    Screen {
        module: Module::Infra,
        title,
        blocks,
    }
}

/// The blocks of [`packages`], which the section shows too.
pub fn packages_blocks(tx: &Texts, view: &Packages) -> Vec<Block> {
    let now = time::now_unix();
    let bare = || load(tx, None, Vec::new());
    let all = &view.repositories;
    if all.is_empty() {
        let (none, note) = (tx.t("packages.none"), tx.t("packages.none_note"));
        let mut blocks = tx.nothing(bare(), none, note, true);
        blocks.push(tx.not_configured(String::new(), tx.hint_for(Capability::Packages)));
        return blocks;
    }
    let read: Vec<&RepositoryView> = all.iter().filter(|one| one.read.is_some()).collect();
    if read.is_empty() {
        return unread(tx, all);
    }
    let bytes = read
        .iter()
        .fold(0u64, |sum, one| sum.saturating_add(one.room.bytes()));
    let things: u64 = read.iter().map(|one| one.packages).sum();
    let sum: u64 = view.largest.iter().map(|one| one.bytes).sum();
    let parts = view.largest.iter().map(|one| {
        let target = place(Some(&one.repository), Some(thing(one.kind, &one.name)));
        part(tx, short(&one.name), one.bytes, sum, Some(target))
    });
    let answer = answer(tx, &read, all, bytes, things, now);
    let summary = format!("{} {}", format::bytes(tx.lang, bytes), answer.sentence);
    let mut blocks = vec![
        load(tx, percent(&read), parts.collect()).block(&summary),
        answer.block(),
    ];
    // With one repository its lines are one step away; with several, each has
    // its own.
    if let [only] = all.as_slice() {
        blocks.extend(on_a_device(tx, &only.id, None));
    }
    blocks.extend(again(tx, None));
    let title = tx.count("packages.repositories", all.len() as u64);
    let list = all.iter().map(|one| repository_row(tx, one)).collect();
    blocks.extend(rows(title, list));
    let whose = |id: &str| {
        let named = all.iter().find(|one| one.id == id);
        named.filter(|_| all.len() > 1).map(|one| one.name.as_str())
    };
    let named = view.largest.iter().take(NAMED);
    let named = named.map(|one| largest_row(tx, one, whose(&one.repository)));
    blocks.extend(rows(tx.t("packages.most_room"), named.collect()));
    blocks
}

/// How much of their limits is taken, when every one of `read` has a limit.
fn percent(read: &[&RepositoryView]) -> Option<f64> {
    let (mut taken, mut limit) = (0u64, 0u64);
    for one in read {
        let bytes = one.room.bytes().max(one.room.counted_bytes.unwrap_or(0));
        taken = taken.saturating_add(bytes);
        limit = limit.saturating_add(one.room.limit_bytes?);
    }
    #[allow(clippy::cast_precision_loss)]
    let percent = taken as f64 * 100.0 / limit.max(1) as f64;
    (limit > 0).then_some(percent)
}

/// None was read yet: either the first time has not come, or none answers.
fn unread(tx: &Texts, all: &[RepositoryView]) -> Vec<Block> {
    let bare = load(tx, None, Vec::new());
    let failed = all
        .iter()
        .find_map(|one| Some((one, one.failure.as_ref()?)));
    let Some((one, failure)) = failed else {
        let (sentence, note) = (tx.t("packages.not_read"), tx.t("packages.not_read_note"));
        let mut blocks = tx.hollow(bare, sentence, note);
        blocks.extend(again(tx, None));
        return blocks;
    };
    let headline = silence(tx, &one.name, failure);
    let mut blocks = tx.silent(bare, (headline, None), failure, None);
    // Said once: the first is the sentence, the others are rows.
    let others = all.iter().filter(|other| other.id != one.id);
    let others = others.map(|one| repository_row(tx, one)).collect();
    blocks.extend(rows(tx.t("packages.others"), others));
    blocks
}

fn answer(
    tx: &Texts,
    read: &[&RepositoryView],
    all: &[RepositoryView],
    bytes: u64,
    things: u64,
    now: u64,
) -> Answer {
    let silent = all
        .iter()
        .find_map(|one| Some((one, one.failure.as_ref()?)));
    let full = read.iter().find(|one| one.nearly_full);
    let (sentence, health) = if let Some((one, failure)) = silent {
        (silence(tx, &one.name, failure), Health::Down)
    } else if let Some(one) = full {
        let percent = one.room.percent().unwrap_or(100).to_string();
        let said = [("name", one.name.as_str()), ("percent", percent.as_str())];
        (tx.with("packages.nearly_full", &said), Health::Degraded)
    } else {
        (tx.count("packages.in_things", things), Health::Up)
    };
    let measured = !read.iter().any(|one| one.room.at_least);
    let mut detail = Vec::new();
    // Older than what is said now, and it says so.
    if silent.is_some() {
        detail.push(tx.t("packages.as_last_read"));
    }
    // The ring says it: so do the words. Of the one that is nearly full, the
    // sentence did.
    if let (Some(percent), Health::Up) = (percent(read), health) {
        let limit: u64 = read.iter().filter_map(|one| one.room.limit_bytes).sum();
        let (percent, size) = (format::percent(percent), format::bytes(tx.lang, limit));
        let said = [("percent", percent.as_str()), ("size", size.as_str())];
        detail.push(tx.with("packages.limit_taken", &said));
    }
    detail.extend(at_least(tx, !measured));
    detail.extend(read_ago(
        tx,
        read.iter().filter_map(|one| one.read).min(),
        now,
    ));
    Answer {
        number: Some((format::bytes(tx.lang, bytes), String::new())),
        sentence,
        detail: detail.join(" "),
        health,
    }
}

/// One repository: what takes its room, and the way to its lines.
#[must_use]
pub fn repository(tx: &Texts, held: &RepositoryContents) -> Screen {
    let one = &held.repository;
    let now = time::now_unix();
    if one.read.is_none() {
        let mut blocks = unread(tx, std::slice::from_ref(one));
        blocks.extend(address(tx, one));
        return screen(one.name.clone(), blocks);
    }
    let sum: u64 = held.packages.iter().map(|package| package.bytes).sum();
    let to = |package: &PackageView| place(Some(&one.id), Some(thing(package.kind, &package.name)));
    let parts = held.packages.iter().filter(|package| package.bytes > 0);
    let parts = parts.map(|package| {
        let target = Some(to(package));
        part(tx, short(&package.name), package.bytes, sum, target)
    });
    let all = std::slice::from_ref(one);
    let answer = answer(tx, &[one], all, one.room.bytes(), one.packages, now);
    let summary = format!(
        "{} {}",
        format::bytes(tx.lang, one.room.bytes()),
        answer.sentence
    );
    let mut blocks = vec![
        load(tx, percent(&[one]), parts.collect()).block(&summary),
        answer.block(),
    ];
    blocks.extend(on_a_device(tx, &one.id, None));
    blocks.extend(again(tx, Some(&one.id)));
    let list = held.packages.iter().map(|package| {
        let row = Largest {
            repository: one.id.clone(),
            kind: package.kind,
            name: package.name.clone(),
            bytes: package.bytes,
            versions: package.versions.len() as u64,
        };
        let used = package
            .versions
            .iter()
            .any(|version| !version.used_by.is_empty());
        Card {
            mark: used.then_some(Mark::Active),
            ..largest_row(tx, &row, None)
        }
    });
    let title = tx.count("packages.things", one.packages);
    blocks.extend(rows(title, list.collect()));
    blocks.extend(address(tx, one));
    screen(one.name.clone(), blocks)
}

/// Where a repository is, and what of it is not shown.
fn address(tx: &Texts, one: &RepositoryView) -> Option<Block> {
    let mut cards = vec![Card {
        title: one.address.clone(),
        ..Card::default()
    }];
    let without = [
        (one.left_out > 0).then(|| tx.count("packages.left_out", one.left_out)),
        one.more.then(|| tx.t("packages.more")),
    ];
    cards.extend(without.into_iter().flatten().map(|title| Card {
        title,
        ..Card::default()
    }));
    rows(tx.t("packages.address"), cards)
}

/// One thing of a repository: its versions, and what runs each.
#[must_use]
pub fn package(tx: &Texts, held: &RepositoryContents, package: &str) -> Option<Screen> {
    let one = &held.repository;
    let found = held
        .packages
        .iter()
        .find(|found| thing(found.kind, &found.name) == package)?;
    let sum: u64 = found
        .versions
        .iter()
        .filter_map(|version| version.size)
        .sum();
    let parts = found.versions.iter().filter_map(|version| {
        let size = version.size.filter(|size| *size > 0)?;
        Some(part(tx, called(version), size, sum, None))
    });
    let running: usize = found
        .versions
        .iter()
        .filter(|version| !version.used_by.is_empty())
        .count();
    let mut detail = vec![format!(
        "{} \u{b7} {}.",
        tx.t(&format!("packages.kind.{}", found.kind.slug())),
        one.name
    )];
    if found.kind == PackageKind::Image {
        detail.push(match held.uses {
            Known::All if running == 0 => tx.t("packages.runs_nowhere"),
            Known::All | Known::Some { .. } if running > 0 => {
                tx.count("packages.running", running as u64)
            }
            _ => tx.t("packages.uses_unknown"),
        });
    }
    detail.extend(at_least(tx, found.at_least));
    let answer = Answer {
        number: Some((format::bytes(tx.lang, found.bytes), String::new())),
        sentence: tx.count("packages.in_versions", found.versions.len() as u64),
        detail: detail.join(" "),
        health: Health::Up,
    };
    let summary = format!(
        "{} {}",
        format::bytes(tx.lang, found.bytes),
        answer.sentence
    );
    let mut blocks = vec![
        load(tx, None, parts.collect()).block(&summary),
        answer.block(),
    ];
    blocks.extend(on_a_device(tx, &one.id, Some(package.to_string())));
    let title = tx.count("packages.versions", found.versions.len() as u64);
    let now = time::now_unix();
    let list = found
        .versions
        .iter()
        .map(|version| version_row(tx, version, now));
    blocks.extend(rows(title, list.collect()));
    Some(screen(found.name.clone(), blocks))
}

/// A tag or a version as it is; of a digest, its first digits.
fn called(version: &VersionView) -> &str {
    let name = version.package.version();
    match name.strip_prefix("sha256:") {
        Some(digits) => &digits[..12.min(digits.len())],
        None => name,
    }
}

fn version_row(tx: &Texts, version: &VersionView, now: u64) -> Card {
    let used = !version.used_by.is_empty();
    let sent = version.sent_at.as_deref();
    let sent = sent.map(|at| match time::unix(at) {
        Some(at) => tx.with("time.ago", &[("time", &tx.lasting(now.saturating_sub(at)))]),
        None => format::timestamp(at),
    });
    let says = [
        used.then(|| tx.t("packages.in_use")),
        sent,
        version.sent_by.clone(),
        (!version.platforms.is_empty()).then(|| version.platforms.join(", ")),
    ];
    let says: Vec<String> = says.into_iter().flatten().collect();
    let mut lines: Vec<String> = version.used_by.iter().map(ToString::to_string).collect();
    lines.extend(version.digest.as_ref().map(ToString::to_string));
    Card {
        title: called(version).to_string(),
        subtitle: (!says.is_empty()).then(|| says.join(" \u{b7} ")),
        value: version.size.map(|size| format::bytes(tx.lang, size)),
        mark: used.then_some(Mark::Active),
        lines,
        url: version.url.clone(),
        ..Card::default()
    }
}

/// The exact lines a device uses a repository with.
#[must_use]
pub fn ways(tx: &Texts, ways: &RepositoryWays) -> Screen {
    let notice = |title: String, text: String, detail, code| Block::Notice {
        title,
        tone: Tone::Empty,
        text,
        detail,
        code,
    };
    let mut blocks = Vec::new();
    for kind in &ways.kinds {
        for way in &kind.ways {
            // Both are said once a system.
            let mut title = way.system.clone();
            let mut fill = Some(tx.t("packages.to_fill"));
            if way.steps.is_empty() {
                blocks.push(notice(title, tx.t("packages.no_steps"), None, None));
                continue;
            }
            for step in &way.steps {
                let key = match step.kind {
                    StepKind::Trust => "packages.step.trust",
                    StepKind::SignIn => "packages.step.sign_in",
                    StepKind::AddSource => "packages.step.add_source",
                    StepKind::Refresh => "packages.step.refresh",
                    StepKind::Get => "packages.step.get",
                    StepKind::Send => "packages.step.send",
                    _ => continue,
                };
                let file = step.file.as_ref();
                let file = file.map(|file| tx.with("packages.in_file", &[("file", file)]));
                let fill = if step.to_fill() { fill.take() } else { None };
                let detail: Vec<String> = file.into_iter().chain(fill).collect();
                let detail = (!detail.is_empty()).then(|| detail.join(" "));
                let code = step.text.trim_end().to_string();
                let title = std::mem::take(&mut title);
                blocks.push(notice(title, tx.t(key), detail, Some(code)));
            }
        }
    }
    if ways.place == Some(Place::Network) && ways.address.starts_with("https://") {
        let trust = Card {
            title: tx.t("security.trust_open"),
            subtitle: Some(tx.t("packages.trust_note")),
            icon: Some("security".into()),
            target: Some(Target::Trust),
            ..Card::default()
        };
        blocks.extend(rows(tx.t("packages.certificate"), vec![trust]));
    }
    let named = ways.package.as_ref().map(|package| short(package.name()));
    let name = named.unwrap_or(&ways.name);
    let title = tx.with("packages.use_title", &[("name", name)]);
    screen(title, blocks)
}

/// A screen that says there is no such repository or thing.
#[must_use]
pub fn not_found(tx: &Texts) -> Screen {
    let blocks = vec![Block::Notice {
        title: String::new(),
        tone: Tone::Empty,
        text: tx.t("packages.not_found"),
        detail: Some(tx.t("packages.not_found_note")),
        code: None,
    }];
    screen(tx.t("packages.title"), blocks)
}

#[cfg(test)]
mod tests;
