//! Things by how far they can be reached from (ADR 88): a dot each, in the
//! zone it answers in, the closest in the middle. What answers from further
//! than was declared has a beam from the zone declared outwards, its mark and
//! its name. What needs somebody for another reason has its mark where it
//! stands, among the others: its name is in the list, and so is one that would
//! cover another name of the drawing.

use super::mark::{hatch, mark, State};
use super::svg::{
    area, circle, dark, document, esc, halo, line, polar, sector, text, Anchor, Ids, Type, FLAT,
    INK, NIGHT, RIM, SOFT, WARN,
};
use super::{Frame, Words};
use paapeos_core::presentation::figure::{Extent, Reached};

/// Half the angle of a beam.
const BEAM: f64 = 9.0;
/// The most of what needs somebody that is named on the drawing.
const NAMED: usize = 4;
/// The angles of a circle a dot may stand at, every so many degrees.
const EVERY: usize = 5;
/// How far from a mark of the middle the edge of a dot stays.
const APART: f64 = 7.5;
/// How far under the edge of a zone its name is written.
const ZONE_NAME: f64 = 16.0;

/// The room a name takes: left, top, right and bottom.
#[derive(Debug, Clone, Copy)]
struct Room(f64, f64, f64, f64);

impl Room {
    /// Of letters of `size` that stand on `y`, `long` from `x` on.
    fn new(x: f64, y: f64, long: f64, size: f64) -> Room {
        Room(x, y - size * 0.8, x + long, y + size * 0.25)
    }

    fn covers(&self, other: &Room) -> bool {
        self.0 < other.2 && other.0 < self.2 && self.1 < other.3 && other.1 < self.3
    }
}

/// The room of the name of a zone, whose middle is `x`.
fn zone_room(x: f64, y: f64, name: &str) -> Room {
    let long = name.chars().count() as f64 * 7.6;
    Room::new(x - long / 2.0, y, long, 12.0)
}

/// The zones of a drawing, from the inside: the server itself only when
/// something answers no further.
fn zones(things: &[Reached]) -> Vec<(Extent, f64)> {
    if things.iter().any(|thing| thing.reach == Extent::Server) {
        vec![
            (Extent::Server, 0.24),
            (Extent::Network, 0.5),
            (Extent::Vpn, 0.75),
            (Extent::Outside, 1.0),
        ]
    } else {
        vec![
            (Extent::Network, 0.36),
            (Extent::Vpn, 0.68),
            (Extent::Outside, 1.0),
        ]
    }
}

fn said(extent: Extent) -> &'static str {
    match extent {
        Extent::Server => "figure.zone_server",
        Extent::Vpn => "figure.zone_vpn",
        Extent::Outside => "figure.zone_outside",
        _ => "figure.zone_network",
    }
}

/// One that needs somebody: it was measured, and is not as declared.
fn wrong(thing: &Reached) -> bool {
    thing.measured && !thing.declared
}

/// Where a beam stands: the angle of the one at `at` of `count`, the first at
/// the lower right.
fn towards(at: usize, count: usize) -> f64 {
    // Within 60 to 300: the names of the zones are at the top.
    let step = 240.0 / count.max(1) as f64;
    60.0 + (118.0 - 60.0 + at as f64 * step) % 240.0
}

pub(super) fn paint(things: &[Reached], frame: Frame, words: &Words) -> String {
    let (cx, cy, whole) = frame.place();
    let (cy, r) = (cy - whole * 0.04, whole * 1.07);
    let zones: Vec<(Extent, f64)> = zones(things)
        .into_iter()
        .map(|(extent, share)| (extent, share * r))
        .collect();
    let last = zones.len() - 1;
    // A reach nobody knows is drawn on the outermost it may have.
    let zone = |extent: Extent| zones.iter().position(|(one, _)| *one == extent);
    let inner = |at: usize| if at == 0 { 0.0 } else { zones[at - 1].1 };

    let mut out = halo(cx, cy, zones[0].1 * 1.2, 0.9);
    for (at, (_, r)) in zones.iter().enumerate().skip(1).rev() {
        let edge = if at == last {
            format!(r#"stroke="{RIM}" stroke-width="1.3" stroke-dasharray="2 5" opacity=".9""#)
        } else {
            format!(r#"stroke="{RIM}" stroke-width="1.3" opacity=".8""#)
        };
        out += &area(&circle(cx, cy, *r), FLAT, r#"fill-opacity=".08""#);
        out += &area(&circle(cx, cy, *r), "none", &edge);
    }
    out += &dark(&mut Ids::default(), (cx, cy, zones[0].1), 0.14);
    out += &line(&circle(cx, cy, zones[0].1), RIM, 2.0, "");

    let count = things.iter().filter(|thing| wrong(thing)).count();
    let (mut beams, mut top, mut names, mut controls) =
        (String::new(), String::new(), String::new(), String::new());
    // Between which angles, and from which zone on, nothing else stands.
    let mut taken: Vec<(f64, usize)> = Vec::new();
    // Where a mark stands in the middle, which has no angles to keep free.
    let mut marks: Vec<(f64, f64)> = Vec::new();
    let mut named = 0;
    // The names of the zones are always there: the others keep off them.
    let mut written: Vec<Room> = zones
        .iter()
        .map(|(extent, r)| zone_room(cx, cy - r + ZONE_NAME, words.t(said(*extent))))
        .collect();
    for (nth, thing) in things.iter().filter(|thing| wrong(thing)).enumerate() {
        let at = zone(thing.reach).unwrap_or(last);
        let angle = towards(nth, count);
        let from = thing.within.and_then(zone).filter(|within| *within < at);
        taken.push((angle, from.map_or(at, |from| from + 1)));
        let (x, y) = polar(cx, cy, f64::midpoint(inner(at), zones[at].1), angle);
        let mut sign = (x + 9.0, y - 9.0);
        if let Some(from) = from {
            let more = if at == last { 12.0 } else { 0.0 };
            let (start, end) = (zones[from].1, zones[at].1 + more);
            beams += &hatch(&sector(cx, cy, start, end, angle - BEAM, angle + BEAM));
            sign = polar(cx, cy, zones[at].1 + more + 15.0, angle);
        }
        if at == 0 {
            marks.extend([(x, y), sign]);
        }
        let edge = format!(r#"stroke="{NIGHT}" stroke-width="2""#);
        top += &area(&circle(x, y, 6.5), WARN, &edge);
        top += &mark(
            sign.0,
            sign.1,
            State::Attention,
            if from.is_some() { 10.0 } else { 6.5 },
        );
        // A name has room at the end of a beam, and none among the dots.
        if from.is_some() && named < NAMED {
            if let Some((svg, room)) = name(thing, sign, frame, &written) {
                names += &svg;
                written.push(room);
                named += 1;
            }
        }
        controls += &control(thing, (x, y), nth == 0, words);
    }
    for (at, (extent, r)) in zones.iter().enumerate() {
        let here: Vec<&Reached> = things
            .iter()
            .filter(|thing| !wrong(thing) && zone(thing.reach).unwrap_or(last) == at)
            .collect();
        let free = |angle: f64| {
            !taken
                .iter()
                .any(|(beam, from)| *from <= at && (angle - beam).abs() < BEAM + 6.0)
        };
        out += &dots(&here, (cx, cy), (inner(at), *r), &free, &marks);
        let how = Type {
            size: 12.0,
            colour: SOFT,
            ..Type::default()
        };
        names += &text(cx, cy - r + ZONE_NAME, words.t(said(*extent)), how);
    }
    document(frame, &(out + &beams + &top + &names), &controls)
}

/// The name of one that needs somebody, under its mark or over it, towards
/// the middle and within the box, and the room it takes; `None` when it would
/// cover one of those `written`.
fn name(
    thing: &Reached,
    (x, y): (f64, f64),
    frame: Frame,
    written: &[Room],
) -> Option<(String, Room)> {
    let (wide, high) = frame.size();
    let (wide, high) = (f64::from(wide), f64::from(high));
    let short = super::gauges::cut(&thing.name, 18);
    let long = short.chars().count() as f64 * 8.8;
    let right = x > wide / 2.0;
    let x = if right {
        (x + 12.0).min(wide - 6.0).max(long + 6.0)
    } else {
        (x - 12.0).max(6.0).min(wide - 6.0 - long)
    };
    let how = Type {
        size: 14.0,
        anchor: if right { Anchor::End } else { Anchor::Start },
        colour: WARN,
        name: true,
        ..Type::default()
    };
    let start = if right { x - long } else { x };
    [(y + 27.0).min(high - 6.0), (y - 16.0).max(14.0)]
        .into_iter()
        .map(|y| (y, Room::new(start, y, long, how.size)))
        .find(|(_, room)| !written.iter().any(|other| room.covers(other)))
        .map(|(y, room)| (text(x, y, &short, how), room))
}

/// The things of one zone that are in order, and those nobody could measure,
/// one path a look; `free` says which angles nothing else has, and `marks`
/// where the marks of the middle stand.
fn dots(
    things: &[&Reached],
    (cx, cy): (f64, f64),
    (from, to): (f64, f64),
    free: &dyn Fn(f64) -> bool,
    marks: &[(f64, f64)],
) -> String {
    let count = things.len();
    if count == 0 {
        return String::new();
    }
    let (size, places) = if from <= 0.0 {
        // The middle: a sunflower of `all` places, under the name of the zone,
        // with dots as small as that many places are close to each other.
        let grown = |all: usize, apart: bool| -> (f64, Vec<(f64, f64)>) {
            let size = (to * 0.62 / (all as f64).sqrt()).clamp(2.2, 5.5);
            let place = |at: usize| {
                let far = to * 0.84 * ((at as f64 + 0.5) / all as f64).sqrt();
                polar(cx, cy, far.min(to - size - 4.0), at as f64 * 137.508)
            };
            let under = |(x, y): &(f64, f64)| (x - cx).abs() > 24.0 || *y > cy - to + 24.0 + size;
            // No dot under a mark, while the zone has room for that.
            let clear = |(x, y): &(f64, f64)| {
                let near = |(mx, my): &(f64, f64)| (x - mx).hypot(y - my) < size + APART;
                !marks.iter().any(near)
            };
            let places = (0..all).map(place).filter(under);
            (
                size,
                places.filter(|place| !apart || clear(place)).collect(),
            )
        };
        // As many more as the name of the zone and the marks hide.
        let found = |apart: bool| {
            let mut tries = (count..count + 60).map(|all| grown(all, apart));
            tries.find(|(_, places)| places.len() >= count)
        };
        found(true)
            .or_else(|| found(false))
            .unwrap_or((2.2, Vec::new()))
    } else {
        let angles: Vec<f64> = (0..360 / EVERY)
            .map(|at| (at * EVERY) as f64)
            .filter(|angle| (18.0..=342.0).contains(angle) && free(*angle))
            .collect();
        let rows = if count > 24 { 2 } else { 1 };
        let size = if count > 12 { 3.6 } else { 5.0 };
        let place = |at: usize| {
            let nth = (at * angles.len() + angles.len() / 2) / count;
            // Not one line of dots from zone to zone.
            let angle = angles.get(nth).copied().unwrap_or(180.0);
            let row = (at % rows + 1) as f64 / (rows + 1) as f64;
            polar(cx, cy, from + (to - from) * row, angle)
        };
        (size, (0..count).map(place).collect())
    };
    let (mut fine, mut unread) = (String::new(), String::new());
    for (thing, (x, y)) in things.iter().zip(places) {
        if thing.measured {
            fine += &circle(x, y, size);
        } else {
            unread += &circle(x, y, size + 1.0);
        }
    }
    let mut out = String::new();
    if !fine.is_empty() {
        let edge = format!(r#"stroke="{NIGHT}" stroke-width="1.4""#);
        out += &area(&fine, if from <= 0.0 { INK } else { RIM }, &edge);
    }
    if !unread.is_empty() {
        out += &line(&unread, SOFT, 1.5, r#"stroke-dasharray="2.5 2.5""#);
    }
    out
}

/// A button over one that needs somebody, by its name and what is said of
/// it: it leads to its correction. The others are in the list.
fn control(thing: &Reached, (x, y): (f64, f64), first: bool, words: &Words) -> String {
    let Some(target) = thing
        .target
        .as_ref()
        .and_then(|target| serde_json::to_string(target).ok())
    else {
        return String::new();
    };
    format!(
        r#"<path role="button" tabindex="{}" aria-label="{}: {}" data-target="{}" d="{}"/>"#,
        if first { 0 } else { -1 },
        esc(&thing.name),
        esc(words.t("figure.attention")),
        esc(target),
        circle(x, y, 24.0),
    )
}

#[cfg(test)]
mod tests {
    use super::super::gauges::tests::{drawing, elements};
    use super::super::tests::words;
    use super::*;
    use paapeos_core::presentation::ui::Target;

    fn thing(name: &str, reach: Extent) -> Reached {
        Reached {
            name: name.into(),
            reach,
            within: None,
            declared: true,
            measured: true,
            target: Some(Target::SecurityService {
                service: name.into(),
            }),
        }
    }

    fn beyond(name: &str, from: Extent, reach: Extent) -> Reached {
        Reached {
            within: Some(from),
            declared: false,
            ..thing(name, reach)
        }
    }

    fn day() -> Vec<Reached> {
        let mut all: Vec<_> = (0..7)
            .map(|at| thing(&format!("casa-{at}"), Extent::Network))
            .collect();
        all.extend(["arquivos", "midia"].map(|name| thing(name, Extent::Vpn)));
        all.push(thing("portal", Extent::Outside));
        let unread = |mut one: Reached| {
            one.measured = false;
            one
        };
        all.push(unread(thing("fotos", Extent::Network)));
        all.push(beyond("painel", Extent::Network, Extent::Outside));
        all
    }

    fn drawn(things: &[Reached]) -> String {
        paint(things, Frame::Phone, &words())
    }

    #[test]
    fn only_what_goes_beyond_its_declaration_is_named_with_a_beam() {
        let svg = drawn(&day());
        let drawing = drawing(&svg);
        assert_eq!(drawing.matches("url(#hach)").count(), 1);
        assert!(drawing.contains(">painel<") && !drawing.contains(">portal<"));
        for zone in [">rede<", ">VPN<", ">internet<"] {
            assert!(drawing.contains(zone), "{zone}");
        }
        assert!(!drawing.contains(">este servidor<"));
        // It is the one that leads somewhere from the drawing.
        assert_eq!(svg.matches(r#"role="button""#).count(), 1);
        assert!(svg.contains(r#"aria-label="painel: Pede atenção""#));
        assert!(svg.contains("security_service"));
        let calm: Vec<_> = day().into_iter().filter(|one| !wrong(one)).collect();
        let calm = drawn(&calm);
        assert!(!calm.contains("url(#hach)") && !calm.contains("role="));
    }

    /// The middles of the circles of a path.
    fn middles(drawn: &str) -> Vec<(f64, f64)> {
        let number = |text: &str| text.parse::<f64>().unwrap();
        let middle = |piece: &str| {
            let (start, rest) = piece.split_once('a')?;
            let (x, y) = start.split_once(' ')?;
            let r = rest.split(' ').next()?;
            Some((number(x) + number(r), number(y)))
        };
        drawn.split('M').skip(1).filter_map(middle).collect()
    }

    #[test]
    fn what_needs_somebody_without_a_beam_has_its_mark_and_its_name_in_the_list() {
        let names = ["legendas", "livraria", "indexadores"];
        let astray = |name: &str| Reached {
            declared: false,
            ..thing(name, Extent::Network)
        };
        let mut all: Vec<_> = (0..30)
            .map(|at| thing(&format!("casa-{at}"), Extent::Network))
            .collect();
        all.extend(names.map(astray));
        for frame in [Frame::Phone, Frame::Wide] {
            let svg = paint(&all, frame, &words());
            let drawing = drawing(&svg);
            assert!(!drawing.contains("url(#hach)"), "{frame:?}");
            for name in names {
                // Three names do not fit among thirty dots: none is written.
                assert!(!drawing.contains(&format!(">{name}<")), "{frame:?} {name}");
                // Each leads to its correction all the same.
                let leads = format!(r#"aria-label="{name}: "#);
                assert!(svg.contains(&leads), "{frame:?} {name}");
            }
        }
        // One that goes beyond its declaration is named, however many stand
        // before it.
        all.extend(["estante", "cofre"].map(astray));
        all.push(beyond("painel", Extent::Network, Extent::Outside));
        let svg = drawn(&all);
        let drawing = drawing(&svg);
        assert!(drawing.contains(">painel<") && !drawing.contains(">legendas<"));
    }

    #[test]
    fn no_dot_of_the_middle_stands_under_a_mark() {
        let fine: Vec<Reached> = (0..30)
            .map(|at| thing(&format!("casa-{at}"), Extent::Network))
            .collect();
        let fine: Vec<&Reached> = fine.iter().collect();
        let marks = [(20.0, -25.0), (29.0, -34.0), (-30.0, 10.0)];
        let free = |_: f64| true;
        let near = |drawn: &str| {
            let under = |(x, y): &(f64, f64)| {
                let close = |(mx, my): &(f64, f64)| (x - mx).hypot(y - my) < 12.0;
                marks.iter().any(close)
            };
            middles(drawn).iter().filter(|dot| under(dot)).count()
        };
        let bare = dots(&fine, (0.0, 0.0), (0.0, 72.0), &free, &[]);
        let apart = dots(&fine, (0.0, 0.0), (0.0, 72.0), &free, &marks);
        assert!(near(&bare) > 0, "{bare}");
        assert_eq!(near(&apart), 0, "{apart}");
        assert_eq!(middles(&apart).len(), 30);
        // The places it takes are closer to each other, and the dots smaller:
        // none stands on another.
        let stand = middles(&apart);
        let radius = |drawn: &str| {
            let first = drawn.split_once('M').unwrap().1;
            let arc = first.split_once('a').unwrap().1;
            arc.split(' ').next().unwrap().parse::<f64>().unwrap()
        };
        let size = radius(&apart);
        assert!(size <= radius(&bare), "{size}");
        for (at, (x, y)) in stand.iter().enumerate() {
            for (ox, oy) in &stand[..at] {
                assert!((x - ox).hypot(y - oy) > 2.0 * size, "{apart}");
            }
        }
        // With no room left for that, every one is drawn all the same.
        let everywhere: Vec<(f64, f64)> = (0..400)
            .map(|at| (f64::from(at % 20), f64::from(at / 20)))
            .map(|(column, row)| (column * 8.0 - 76.0, row * 8.0 - 76.0))
            .collect();
        let crowded = dots(&fine, (0.0, 0.0), (0.0, 72.0), &free, &everywhere);
        assert_eq!(middles(&crowded).len(), 30);
    }

    #[test]
    fn a_beam_starts_where_the_declaration_ends() {
        let start = |from| {
            let svg = drawn(&[beyond("painel", from, Extent::Outside)]);
            let beam = svg.split(r#"fill="url(#hach)""#).next().unwrap();
            let beam = beam.rsplit(r#"d=""#).next().unwrap().to_string();
            // `...L x y A r r`: the inner edge.
            let inner = beam.split('L').nth(1).unwrap().split('A').nth(1).unwrap();
            inner.split(' ').next().unwrap().parse::<f64>().unwrap()
        };
        let (network, vpn) = (start(Extent::Network), start(Extent::Vpn));
        assert!((network - 149.8 * 0.36).abs() < 0.1, "{network}");
        assert!((vpn - 149.8 * 0.68).abs() < 0.1, "{vpn}");
    }

    #[test]
    fn what_answers_to_its_server_alone_has_a_zone_of_its_own() {
        let mut all = day();
        all.push(thing("banco", Extent::Server));
        assert!(drawing(&drawn(&all)).contains(">este servidor<"));
    }

    /// The names of a drawing, each with the room it takes.
    fn rooms(drawing: &str) -> Vec<(String, Room)> {
        let one = |name: &str| {
            let value = |key: &str| name.split(key).nth(1).unwrap().split('"').next().unwrap();
            let number = |key: &str| value(key).parse::<f64>().unwrap();
            let (x, y, size) = (number(" x=\""), number(" y=\""), number("font-size=\""));
            let words = name.split('>').nth(1).unwrap().split('<').next().unwrap();
            let letter = if size > 12.5 { 8.8 } else { 7.6 };
            let long = words.chars().count() as f64 * letter;
            let from = match value("text-anchor=\"") {
                "start" => x,
                "end" => x - long,
                _ => x - long / 2.0,
            };
            (words.to_string(), Room::new(from, y, long, size))
        };
        drawing.split("<text").skip(1).map(one).collect()
    }

    #[test]
    fn no_name_covers_another() {
        for frame in [Frame::Phone, Frame::Wide] {
            for count in 1..=12 {
                for reach in [Extent::Vpn, Extent::Outside] {
                    let mut all: Vec<_> = day().into_iter().filter(|one| !wrong(one)).collect();
                    all.extend((0..count).map(|at| {
                        let name = format!("servico-comprido-{at:02}");
                        beyond(&name, Extent::Network, reach)
                    }));
                    let svg = paint(&all, frame, &words());
                    let names = rooms(&drawing(&svg));
                    for (at, (name, room)) in names.iter().enumerate() {
                        for (other, taken) in &names[..at] {
                            assert!(
                                !room.covers(taken),
                                "{frame:?} {count} {reach:?}: {name} {room:?} / {other} {taken:?}"
                            );
                        }
                    }
                    // Of those there is room for some, and every one has its
                    // button.
                    assert!(names.len() > 3, "{frame:?} {count}: {names:?}");
                    let buttons = svg.matches(r#"role="button""#).count();
                    assert_eq!(buttons, count, "{frame:?}");
                }
            }
        }
    }

    #[test]
    fn sixty_services_are_a_small_drawing_in_the_box() {
        let zones = [Extent::Network, Extent::Vpn, Extent::Outside];
        for wrong in [0, 1, 6, 60] {
            let all: Vec<_> = (0..60)
                .map(|at| {
                    let name = format!("servico-de-nome-comprido-{at:02}");
                    if at < wrong {
                        beyond(&name, Extent::Network, Extent::Outside)
                    } else {
                        thing(&name, zones[at % 3])
                    }
                })
                .collect();
            let svg = drawn(&all);
            if wrong < 10 {
                assert!(svg.len() < 12 * 1024, "{wrong}: {}", svg.len());
                assert!(elements(&svg) < 150);
            }
            for name in drawing(&svg).split("<text ").skip(1) {
                let value = |key: &str| name.split(key).nth(1).unwrap().split('"').next().unwrap();
                let x: f64 = value("x=\"").parse().unwrap();
                let words = name.split('>').nth(1).unwrap().split('<').next().unwrap();
                let long = words.chars().count() as f64 * 8.8;
                let (from, to) = match value("text-anchor=\"") {
                    "start" => (x, x + long),
                    "end" => (x - long, x),
                    _ => (x - long / 2.0, x + long / 2.0),
                };
                assert!(from >= 0.0 && to <= 390.0, "{words}: {from} {to}");
            }
        }
        assert_eq!(drawn(&day()), drawn(&day()));
    }
}
