//! Pools of room (ADR 88): each a vessel filled as far as it is in use, with
//! the mark of its limit, and under them the devices, by the machine that
//! holds them.

use super::gauges::cut;
use super::mark::{hatch, mark, State};
use super::mini::level;
use super::pieces::{fitted, length};
use super::svg::{
    arc, area, circle, dark, document, f2, halo, line, lit, text, Ids, Type, FLAT, INK, NIGHT, NOW,
    RIM, SOFT, WARN,
};
use super::{Frame, Words};
use paapeos_core::presentation::figure::{Device, DeviceGroup, Pool};
use paapeos_core::presentation::format;

/// From one device to the next, and the most of them in a row.
const STEP: f64 = 27.0;
const ROW: f64 = 346.0;

/// How much of `pool` is in use, from 0 to 1; `None` when its size was not
/// read.
fn used(pool: &Pool) -> Option<f64> {
    // The precision lost above 2^53 bytes does not show in a drawing.
    let share = |part: u64| part as f64 / pool.capacity as f64;
    let held = pool.parts.iter().map(|part| part.bytes).sum::<u64>();
    (pool.capacity > 0).then(|| share(held).clamp(0.0, 1.0))
}

/// Where a pool is drawn, and whether it is the first.
#[derive(Clone, Copy)]
struct Place {
    x: f64,
    y: f64,
    r: f64,
    first: bool,
}

/// The first one large, and the others in a column at its side.
fn places(pools: &[Pool], frame: Frame) -> Vec<Place> {
    let (cx, cy, whole) = frame.place();
    let first = |x, y, r| Place {
        x,
        y,
        r,
        first: true,
    };
    let Some((main, others)) = pools.split_first() else {
        return Vec::new();
    };
    if others.is_empty() {
        return vec![first(cx, cy - whole * 0.22, whole * 0.9)];
    }
    // The room the names and the words of one take beside its circle.
    const WORDS: f64 = 62.0;
    let most = main.capacity.max(1);
    let sizes: Vec<f64> = others
        .iter()
        .map(|pool| {
            (pool.capacity as f64 / most as f64)
                .sqrt()
                .clamp(0.32, 0.52)
        })
        .map(|share| share * whole * 0.76)
        .collect();
    let words = WORDS * sizes.len() as f64;
    let tall: f64 = sizes.iter().map(|r| 2.0 * r).sum();
    let fits = ((whole * 2.7 - words) / tall).min(1.0);
    let mut y = cy - whole * 0.27 - (tall * fits + words) / 2.0;
    let mut out = vec![first(cx - whole * 0.48, cy - whole * 0.27, whole * 0.75)];
    for r in sizes.into_iter().map(|r| r * fits) {
        y += 24.0 + r;
        let x = cx + whole * 0.88;
        let first = false;
        out.push(Place { x, y, r, first });
        y += r + WORDS - 24.0;
    }
    out
}

pub(super) fn paint(
    pools: &[Pool],
    devices: &[DeviceGroup],
    frame: Frame,
    words: &Words,
) -> String {
    let mut ids = Ids::default();
    let mut out = String::new();
    for (pool, place) in pools.iter().zip(places(pools, frame)) {
        out += &vessel(&mut ids, pool, place, words);
    }
    out += &shelf(devices, frame, words);
    document(frame, &out, "")
}

/// Half the width of a circle at the height `y`.
fn half(r: f64, from_middle: f64) -> f64 {
    (r * r - from_middle * from_middle).max(0.0).sqrt()
}

/// One pool: filled to where it is in use, with what it is called over it and
/// how much of it that is under it.
fn vessel(ids: &mut Ids, pool: &Pool, place: Place, words: &Words) -> String {
    let Place { x, y, r, first } = place;
    // `beta · system disk`: the second half stands under the circle.
    let (name, more) = match pool.name.split_once(" · ") {
        Some((name, more)) if !first => (name, Some(more)),
        _ => (pool.name.as_str(), None),
    };
    let how = |size, colour, name| Type {
        size,
        colour,
        name,
        ..Type::default()
    };
    let (head, note) = if first { (17.0, 14.0) } else { (14.0, 12.5) };
    // The first one has what is at both its sides: alone, the whole box.
    // What it does not hold whole is the machine alone, without which of
    // its disks this is.
    let called = if first {
        let room = 2.0 * x - 16.0;
        let machine = name.split_once(" · ").map_or(name, |(machine, _)| machine);
        let whole = length(name, head) <= room;
        fitted(if whole { name } else { machine }, room, head)
    } else {
        cut(name, 15)
    };
    let mut out = String::new();
    let over = used(pool).zip(pool.limit);
    let past = over.is_some_and(|(used, limit)| used * 100.0 > limit);
    let named = text(
        x,
        y - r - if first { 14.0 } else { 9.0 },
        &called,
        how(head, INK, true),
    );
    let under = |line: f64, words: &str, colour, name| {
        let from = y + r + if first { 24.0 } else { 17.0 };
        text(x, from + line * 16.0, words, how(note, colour, name))
    };
    let Some(used) = used(pool) else {
        let edge = format!(r#"stroke="{SOFT}" stroke-width="1.5" stroke-dasharray="6 6""#);
        out += &area(&circle(x, y, r), "none", &edge);
        out += &named;
        out += &under(0.0, words.t("figure.part_unread"), SOFT, false);
        return out;
    };
    if first {
        out += &halo(x, y, r, 0.8);
    }
    out += &dark(ids, (x, y, r), 0.12);
    let from_middle = r - 2.0 * r * level(used);
    let wide = half(r, from_middle);
    let top = y + from_middle;
    let filled = if used >= 0.995 {
        circle(x, y, r)
    } else {
        let far = u8::from(from_middle < 0.0);
        format!(
            "M{} {top}A{r} {r} 0 {far} 0 {} {top}z",
            f2(x - wide),
            f2(x + wide),
            top = f2(top),
            r = f2(r),
        )
    };
    out += &if past {
        hatch(&filled)
    } else {
        lit(ids, (x, y, r), Some(&filled), 1.0)
    };
    let across = |from_middle: f64, colour, width, more: &str| {
        let wide = half(r, from_middle);
        let path = format!(
            "M{} {}h{}",
            f2(x - wide),
            f2(y + from_middle),
            f2(2.0 * wide)
        );
        line(&path, colour, width, more)
    };
    if let Some(before) = pool.before {
        out += &across(
            r - 2.0 * r * level(before / 100.0),
            NIGHT,
            1.4,
            r#"opacity=".55""#,
        );
    }
    out += &line(&circle(x, y, r), if past { WARN } else { RIM }, 2.0, "");
    if let Some(limit) = pool.limit {
        let from_middle = r - 2.0 * r * level(limit / 100.0);
        out += &across(
            from_middle,
            INK,
            1.3,
            r#"stroke-dasharray="2 5" opacity=".8""#,
        );
        if first {
            let says = words
                .t("figure.limit_at")
                .replace("{percent}", &format::percent(limit));
            out += &text(x, y + from_middle - 7.0, &says, how(12.0, INK, false));
        }
    }
    if first {
        let mark = format!(
            "M{} {}l11 6.500l-11 6.500z",
            f2(x - wide - 15.0),
            f2(top - 6.5)
        );
        out += &area(&mark, NOW, "");
        out += &across(from_middle, NOW, 1.6, "");
    }
    let sign = match State::of(pool.state) {
        None if past => Some(State::Attention),
        state => state,
    };
    if let Some(sign) = sign {
        let size = if first { 13.0 } else { 10.0 };
        out += &mark(x + r * 0.72, y - r * 0.72, sign, size);
    }
    out += &named;
    let percent = format::percent(used * 100.0);
    if first {
        let held = pool.parts.iter().map(|part| part.bytes).sum();
        let says = words
            .t("figure.in_use_of")
            .replace("{used}", &format::bytes(words.lang, held))
            .replace("{size}", &format::bytes(words.lang, pool.capacity));
        out += &under(0.0, &says, SOFT, false);
    } else {
        out += &under(0.0, &percent, if past { WARN } else { SOFT }, past);
        if let Some(more) = more {
            out += &under(1.0, &cut(more, 20), SOFT, false);
        }
    }
    out
}

/// The devices under the pools, in one line where they fit: whole in order,
/// hatched when they wear out, hollow when they do not say.
fn shelf(groups: &[DeviceGroup], frame: Frame, words: &Words) -> String {
    let (cx, cy, whole) = frame.place();
    let count: usize = groups.iter().map(|group| group.devices.len()).sum();
    if count == 0 {
        return String::new();
    }
    let labels: Vec<String> = groups
        .iter()
        .enumerate()
        .map(|(at, group)| {
            let count = group.devices.len() as u64;
            let name = cut(&group.machine, 10);
            // The first says what they are.
            if at == 0 {
                let disks = words.i18n.count(words.lang, "figure.disks", count);
                format!("{name} · {disks}")
            } else {
                format!("{name} · {count}")
            }
        })
        .collect();
    let room = |labels: &[String], step: f64| -> Vec<f64> {
        let long = |at: usize| labels.get(at).map_or(0, |label| label.chars().count());
        let wide = |(at, group): (usize, &DeviceGroup)| {
            (group.devices.len() as f64 * step).max(long(at) as f64 * 6.6 + 8.0)
        };
        groups.iter().enumerate().map(wide).collect()
    };
    let mut widths = room(&labels, STEP);
    let named = widths.iter().sum::<f64>() <= ROW;
    let mut step = STEP;
    if !named {
        // Too many for their names: the list has them.
        let all = (count + groups.len() - 1) as f64;
        step = (ROW / all).min(STEP);
        widths = room(&[], step);
        for wide in &mut widths {
            *wide += step;
        }
    }
    let r = (step * 0.34).min(9.0);
    let y = cy + whole * 1.27;
    let mut x = cx - widths.iter().sum::<f64>() / 2.0;
    let mut row = Row::default();
    let mut out = String::new();
    for ((group, wide), label) in groups.iter().zip(widths).zip(&labels) {
        let start = x + (wide - group.devices.len() as f64 * step) / 2.0 + step / 2.0;
        for (at, device) in group.devices.iter().enumerate() {
            row.add(device, start + at as f64 * step, y, r);
        }
        if named {
            let how = Type {
                size: 12.5,
                colour: SOFT,
                ..Type::default()
            };
            out += &text(x + wide / 2.0, y + r + 22.0, label, how);
        }
        x += wide;
    }
    row.drawn() + &out
}

/// The devices of one look are one path each: many stay a small drawing.
#[derive(Default)]
struct Row {
    fine: String,
    rims: String,
    hubs: String,
    left: String,
    unread: String,
    worn: String,
    marks: String,
}

impl Row {
    fn add(&mut self, device: &Device, x: f64, y: f64, r: f64) {
        match State::of(device.state) {
            Some(State::NoReading) => self.unread += &circle(x, y, r + 1.0),
            Some(State::Stopped) => self.marks += &mark(x, y, State::Stopped, r),
            Some(_) => {
                self.worn += &circle(x, y, r);
                self.marks += &mark(x + r * 0.9, y - r * 0.95, State::Attention, r * 0.6);
            }
            None => {
                self.fine += &circle(x, y, r - 1.5);
                self.hubs += &circle(x, y, r * 0.24);
            }
        }
        // As far round as the life it has left, where it says.
        if State::of(device.state).is_none_or(|state| state == State::Attention) {
            match device.life {
                Some(life) if life < 0.999 => {
                    self.left += &arc(x, y, r + 1.5, 0.0, 359.0 * life.clamp(0.02, 1.0));
                }
                _ => self.rims += &circle(x, y, r + 1.5),
            }
        }
    }

    fn drawn(self) -> String {
        let some = |path: &str, drawn: &dyn Fn(&str) -> String| {
            if path.is_empty() {
                String::new()
            } else {
                drawn(path)
            }
        };
        some(&self.fine, &|path| area(path, FLAT, ""))
            + &some(&self.worn, &hatch)
            + &some(&self.hubs, &|path| area(path, NIGHT, ""))
            + &some(&(self.rims + &self.left), &|path| line(path, RIM, 1.3, ""))
            + &some(&self.unread, &|path| {
                line(path, SOFT, 1.5, r#"stroke-dasharray="3 3""#)
            })
            + &self.marks
    }
}

#[cfg(test)]
mod tests {
    use super::super::gauges::tests::{drawing, elements, tags};
    use super::super::tests::words;
    use super::*;
    use paapeos_core::model::Health;
    use paapeos_core::presentation::figure::{Figure, Stored};

    const TB: u64 = 1_000_000_000_000;

    fn pool(name: &str, capacity: u64, used: u64, state: Option<Health>) -> Pool {
        Pool {
            name: name.into(),
            capacity,
            parts: vec![Stored {
                name: "em uso".into(),
                bytes: used,
            }],
            limit: Some(90.0),
            before: None,
            state,
        }
    }

    fn day() -> (Vec<Pool>, Vec<DeviceGroup>) {
        let device = |state| Device { state, life: None };
        let group = |machine: &str, states: &[Option<Health>]| DeviceGroup {
            machine: machine.into(),
            devices: states.iter().map(|state| device(*state)).collect(),
        };
        let pools = vec![
            pool("tank", 30 * TB, 10 * TB, None),
            pool("reserva", 8 * TB, 5 * TB, None),
            pool("beta · disco do sistema", TB / 20, TB / 20 * 91 / 100, None),
        ];
        let unread = Some(Health::Unknown);
        let devices = vec![
            group("nas", &[None, unread, unread, unread]),
            group("delta", &[None, Some(Health::Degraded), Some(Health::Down)]),
        ];
        (pools, devices)
    }

    fn drawn(pools: &[Pool], devices: &[DeviceGroup]) -> String {
        paint(pools, devices, Frame::Phone, &words())
    }

    #[test]
    fn a_pool_is_filled_as_far_as_it_is_used_and_hatched_past_its_limit() {
        let (pools, devices) = day();
        let svg = drawn(&pools, &devices);
        let drawing = drawing(&svg);
        for said in [
            ">tank<",
            ">reserva<",
            ">beta<",
            ">disco do sistema<",
            ">91%<",
            ">limite 90%<",
            ">nas · 4 discos<",
            ">delta · 3<",
        ] {
            assert!(drawing.contains(said), "{said}: {drawing}");
        }
        // The one past its limit, and the disk that wears out.
        assert_eq!(drawing.matches("url(#hach)").count(), 2);
        assert!(elements(drawing) < 150 && drawing.len() < 12 * 1024);
        // Another reading of the same pools has the same elements.
        let mut later = pools.clone();
        later[0].parts[0].bytes = 12 * TB;
        assert_eq!(tags(&svg), tags(&drawn(&later, &devices)));
        // Half full is a level through the middle.
        let half = drawn(&[pool("tank", 2 * TB, TB, None)], &[]);
        assert!(
            half.contains("M69 203.2A126 126 0 0 0 321 203.2z"),
            "{half}"
        );
    }

    #[test]
    fn a_pool_without_a_reading_is_hollow_and_no_zero() {
        let mut unread = pool("tank", 0, 0, Some(Health::Unknown));
        unread.parts.clear();
        let svg = drawn(&[unread], &[]);
        let drawing = drawing(&svg);
        assert!(drawing.contains(r#"stroke-dasharray="6 6""#));
        assert!(drawing.contains(">sem leitura<") && !drawing.contains("0%"));
        assert!(!drawing.contains(r##"href="#tx""##));
    }

    #[test]
    fn everything_stays_in_the_box_with_one_to_four_pools() {
        let (all, devices) = day();
        for count in 1..=4 {
            let mut pools: Vec<_> = all.iter().cycle().take(count).cloned().collect();
            pools[0].name = "um-reservatorio-de-nome-muito-comprido".into();
            for (at, place) in places(&pools, Frame::Phone).into_iter().enumerate() {
                let Place { x, y, r, .. } = place;
                assert!(x - r >= 10.0 && x + r <= 380.0, "{count} {at}: {x} {r}");
                assert!(y - r >= 20.0 && y + r <= 380.0, "{count} {at}: {y} {r}");
            }
            assert!(drawn(&pools, &devices).len() < 12 * 1024);
        }
    }

    #[test]
    fn a_pool_alone_has_the_width_of_the_box_for_its_name() {
        let alone = "servidor · disco do sistema";
        let one = [pool(alone, TB, TB / 3, None)];
        assert!(drawing(&drawn(&one, &[])).contains(&format!(">{alone}<")));
        // Beside others it has what is at its sides, and is cut there.
        let long = "um-reservatorio-de-nome-muito-comprido";
        let (mut pools, devices) = day();
        pools[0].name = long.into();
        let svg = drawn(&pools, &devices);
        assert!(!drawing(&svg).contains(long), "{svg}");
        assert!(drawing(&svg).contains(">um-reservatorio-de-nome-"), "{svg}");
        // The disk of a machine, beside others: the machine whole, and not
        // its name with half of what it is.
        pools[0].name = "estacao-11 · disco do sistema".into();
        let svg = drawn(&pools, &devices);
        assert!(drawing(&svg).contains(">estacao-11<"), "{svg}");
        assert!(!drawing(&svg).contains("disco do si\u{2026}"), "{svg}");
    }

    #[test]
    fn as_many_devices_as_a_figure_takes_are_a_small_drawing() {
        let group = |machine: usize| DeviceGroup {
            machine: format!("maquina-{machine}"),
            devices: vec![
                Device {
                    state: None,
                    life: Some(0.4),
                };
                8
            ],
        };
        let (pools, _) = day();
        let groups: Vec<_> = (0..8).map(group).collect();
        let svg = drawn(&pools, &groups);
        assert!(svg.len() < 16 * 1024, "{}", svg.len());
        assert!(elements(&svg) < 150);
        // Through the block, as a screen has it.
        let figure = Figure::Store {
            pools,
            devices: groups,
        };
        assert_eq!(super::super::paint(&figure, Frame::Phone, &words()), svg);
    }
}
