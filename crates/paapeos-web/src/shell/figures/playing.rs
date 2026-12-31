//! A title in play, and what arrives:
//! [`Figure::Playing`](paapeos_core::presentation::figure::Figure::Playing).
//! The stage is the title's own picture, or a dark one with its name; a title
//! that arrives is its cover, and one without a cover is a line with its bar.
//! Under a cover lies the sign of a film, for when its picture does not come:
//! its name stands beside it or under it already.

use super::pieces::{button, length, picture, plane, slab, within, wrap_words, Leads};
use super::svg::{area, circle, line, sized, text, Anchor, Ids, Type, INK, NIGHT, NOW, RIM, SOFT};
use super::{Frame, Words};
use paapeos_core::presentation::figure::{Arriving, Figure};
use paapeos_core::presentation::format;

type Slab = (f64, f64, f64, f64);

const DARK: &str = "#461424";
/// What is written over a picture, on a dark ground: light in every theme.
const LIGHT: &str = "#ffffff";
/// The box of a computer: the stage, and the column of what arrives.
const WIDE: (f64, f64) = (940.0, 400.0);
/// The width of a telephone's.
const PHONE: f64 = 390.0;
/// How tall one without a cover is, and one with it in the column.
const LINE: f64 = 58.0;
const BESIDE: f64 = 94.0;
/// The size of a name under a cover of a telephone.
const NAME: f64 = 12.5;
/// The corner of a cover.
const ROUND: f64 = 12.0;

pub(super) fn paint(figure: &Figure, frame: Frame, words: &Words) -> String {
    let Figure::Playing {
        title, arriving, ..
    } = figure
    else {
        return String::new();
    };
    let wide = frame == Frame::Wide;
    let staged = title.is_some();
    let ids = &mut Ids::default();
    let (mut out, mut controls) = (String::new(), String::new());
    if staged {
        let place = match (wide, arriving.is_empty()) {
            (true, false) => (0.0, 0.0, 664.0, WIDE.1),
            (true, true) => (0.0, 0.0, WIDE.0, WIDE.1),
            (false, _) => (22.0, 4.0, 346.0, 206.0),
        };
        out += &stage(ids, figure, place, words);
    }
    // A telephone has room for the covers or for the lines; the rest is in
    // the rows of the screen.
    let covers = arriving.iter().any(|one| one.picture.is_some());
    let shown: Vec<&Arriving> = arriving
        .iter()
        .filter(|one| wide || !covers || one.picture.is_some())
        .collect();
    let (cells, foot) = cells(&shown, staged, wide);
    if staged && !cells.is_empty() {
        let head = Type {
            size: 14.5,
            anchor: Anchor::Start,
            name: true,
            ..Type::default()
        };
        let (x, y) = if wide { (692.0, 14.0) } else { (22.0, 238.0) };
        out += &text(x, y, words.t("figure.arriving"), head);
    }
    for (at, (one, cell)) in shown.into_iter().zip(cells).enumerate() {
        out += &if one.picture.is_none() || (wide && staged) {
            beside(ids, one, cell)
        } else {
            cover(ids, one, cell)
        };
        let leads = one.target.as_ref().map_or(Leads::List, Leads::To);
        let says = match far(one) {
            Some(far) => format!("{}: {far}", one.title),
            None => one.title.clone(),
        };
        controls += &button(&slab(cell, ROUND), at, &says, &leads);
    }
    let size = if wide { WIDE } else { (PHONE, foot) };
    sized(size, &out, &controls)
}

/// How much of one is here, in words; nothing while none of it is.
fn far(one: &Arriving) -> Option<String> {
    (one.share > 0.0).then(|| format::percent(one.share * 100.0))
}

/// Where each that arrives stands, and the foot of a telephone's box: a
/// column beside the stage; else the covers in a row and, under them, those
/// without one, a line each.
fn cells(arriving: &[&Arriving], staged: bool, wide: bool) -> (Vec<Slab>, f64) {
    if wide && staged {
        let mut y = 26.0;
        let column = arriving.iter().map(|one| {
            let tall = if one.picture.is_some() { BESIDE } else { LINE };
            let cell = (692.0, y, 248.0, tall - 10.0);
            y += tall;
            cell
        });
        return (column.collect(), WIDE.1);
    }
    let covers = arriving.iter().filter(|one| one.picture.is_some()).count();
    let (x, top, w) = match (wide, staged) {
        (true, _) => (0.0, 0.0, WIDE.0),
        (false, true) => (22.0, 252.0, 346.0),
        (false, false) => (22.0, 8.0, 346.0),
    };
    // Four of them fill the row; fewer are no larger than they can be read.
    let (gap, most) = if wide { (20.0, 200.0) } else { (10.0, 100.0) };
    #[expect(clippy::cast_precision_loss, reason = "at most four")]
    let own = ((w + gap) / covers.max(1) as f64 - gap).min(most);
    // On a telephone a name longer than its cover goes on in a second line.
    let long = |one: &&Arriving| {
        one.picture.is_some() && {
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let most = (own / (NAME * 0.56)).max(2.0) as usize;
            wrap_words(&one.title, most).len() > 1
        }
    };
    let second = !wide && arriving.iter().any(long);
    let tall = own * 1.5 + 44.0 + if second { NAME * 1.3 } else { 0.0 };
    // Those without one stand under them, or beside them on a computer.
    #[expect(clippy::cast_precision_loss, reason = "at most four")]
    let row = covers as f64 * (own + gap);
    let (left, room) = if wide { (row, w - row) } else { (x, w) };
    let mut under = top
        + if covers > 0 && !wide {
            tall + 10.0
        } else {
            0.0
        };
    let mut from = x;
    let cells = arriving.iter().map(|one| {
        if one.picture.is_some() {
            let cell = (from, top, own, tall);
            from += own + gap;
            cell
        } else {
            let cell = (left, under, room.min(560.0), LINE - 10.0);
            under += LINE;
            cell
        }
    });
    let cells = cells.collect();
    (cells, under.max(214.0) + 6.0)
}

/// How far something is, as a line in a box.
fn bar(x: f64, y: f64, w: f64, share: f64, tall: f64) -> String {
    let track = line(
        &format!("M{x:.1} {y:.1}h{w:.1}"),
        INK,
        tall,
        r#"stroke-opacity=".28" stroke-linecap="round""#,
    );
    if share <= 0.0 {
        return track;
    }
    track
        + &line(
            &format!("M{x:.1} {y:.1}h{:.1}", w * share.min(1.0)),
            NOW,
            tall,
            r#"stroke-linecap="round""#,
        )
}

/// The title in play, or to go on with: its picture, where it plays and how
/// far it has gone.
fn stage(ids: &mut Ids, figure: &Figure, place: Slab, words: &Words) -> String {
    let Figure::Playing {
        title: Some(title),
        picture: still,
        place: device,
        position,
        left,
        ..
    } = figure
    else {
        return String::new();
    };
    let (x, y, w, h) = place;
    let large = w > 400.0;
    let round = if large { 26.0 } else { 20.0 };
    let under = named(title, place, round, if large { 34.0 } else { 21.0 });
    let mut out = match still {
        Some(path) => picture(ids, path, place, round, &under),
        None => under,
    };
    let size = if large { 14.5 } else { 12.5 };
    let said = |anchor| Type {
        size,
        anchor,
        colour: LIGHT,
        name: true,
        ..Type::default()
    };
    if let Some(device) = device {
        let room = w * 0.6;
        let wide = length(device, size);
        let size = if wide > room && wide > 0.0 {
            size * room / wide
        } else {
            size
        };
        let wide = length(device, size) + 48.0;
        let chip = (x + 14.0, y + 14.0, wide, size + 18.0);
        out += &plane(chip, chip.3 / 2.0, NIGHT, r#"fill-opacity=".66""#);
        let middle = chip.1 + chip.3 / 2.0;
        let screen = format!(
            "M{0:.1} {1:.1}h15v10h-15zM{2:.1} {3:.1}h7",
            chip.0 + 12.0,
            middle - 7.0,
            chip.0 + 16.0,
            middle + 7.0
        );
        out += &line(
            &screen,
            LIGHT,
            1.6,
            r#"stroke-linejoin="round" stroke-linecap="round""#,
        );
        out += &text(
            chip.0 + 35.0,
            middle + size * 0.35,
            device,
            said(Anchor::Start),
        );
    }
    if let Some(position) = position {
        // Under the words, so that they are read on any picture.
        let foot = (x, y + h - 66.0, w, 66.0);
        let ground = plane(foot, 0.0, NIGHT, r#"fill-opacity=".62""#);
        out += &within(ids, place, round, &ground);
        let (from, wide, level) = (x + 22.0, w - 44.0, y + h - 22.0);
        out += &bar(from, level, wide, *position, 5.0);
        out += &area(&circle(from + wide * position, level, 7.0), NOW, "");
        if let Some(time) = gone(*position, *left, words) {
            out += &text(x + w - 22.0, level - 16.0, &time, said(Anchor::End));
        }
    }
    let rim = format!(r#"stroke="{RIM}" stroke-opacity=".45" stroke-width="1.2""#);
    out + &plane(place, round, "none", &rim)
}

/// How long it has played and how long it is, from what is left of it and the
/// part that has gone by.
fn gone(position: f64, left: Option<u32>, words: &Words) -> Option<String> {
    let left = f64::from(left?);
    if position >= 0.995 {
        return None;
    }
    let whole = left / (1.0 - position);
    Some(
        words
            .t("figure.time_of")
            .replace("{done}", &time(whole - left))
            .replace("{total}", &time(whole)),
    )
}

/// `48 min`, `1 h 14`.
fn time(minutes: f64) -> String {
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let minutes = minutes.round().clamp(0.0, 1e6) as u32;
    if minutes < 60 {
        format!("{minutes} min")
    } else {
        format!("{} h {:02}", minutes / 60, minutes % 60)
    }
}

/// The place of the stage without its picture: a plane with the name of the
/// title in the middle, on two lines when one does not hold it.
fn named(title: &str, place: Slab, round: f64, size: f64) -> String {
    let (x, y, w, h) = place;
    let room = w - if w > 300.0 { 60.0 } else { 16.0 };
    let (lines, size) = fit_lines(title, room, size);
    let how = Type {
        size,
        name: true,
        ..Type::default()
    };
    let step = size * 1.08;
    let first = y + h / 2.0 - if lines.len() > 1 { step / 2.0 } else { 0.0 } + size * 0.3;
    let mut out = plane(place, round, DARK, "");
    for (at, line) in lines.iter().enumerate() {
        out += &text(x + w / 2.0, first + at as f64 * step, line, how);
    }
    out
}

/// The same for a cover, whose name stands beside it or under it: the sign of
/// a film, and the name once.
fn signed(place: Slab, round: f64) -> String {
    let (x, y, w, h) = place;
    let (left, top) = (x + w / 2.0 - 11.0, y + h / 2.0 - 8.0);
    let sign = format!(
        "M{left:.1} {top:.1}h22v16h-22zM{:.1} {:.1}l6 3.5l-6 3.5z",
        left + 8.5,
        top + 4.5
    );
    let how = r#"stroke-linejoin="round""#;
    plane(place, round, DARK, "") + &line(&sign, SOFT, 1.6, how)
}

/// `words` whole, in one or two lines that fit `room`, with the size that
/// makes the widest line fit when even two do not.
fn fit_lines(words: &str, room: f64, size: f64) -> (Vec<String>, f64) {
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let most = (room / (size * 0.56)).max(2.0) as usize;
    let lines = wrap_words(words, most);
    let widest = lines
        .iter()
        .map(|line| length(line, size))
        .fold(0.0, f64::max);
    let size = if widest > room && widest > 0.0 {
        size * room / widest
    } else {
        size
    };
    (lines, size)
}

/// One that arrives as its cover, with its bar on it and its name under it.
fn cover(ids: &mut Ids, one: &Arriving, (x, y, w, _): Slab) -> String {
    let small = w <= 150.0;
    let size = if small { NAME } else { 15.0 };
    let tall = w * 1.5;
    let mut out = String::new();
    if let Some(path) = &one.picture {
        let place = (x, y, w, tall);
        out += &picture(ids, path, place, ROUND, &signed(place, ROUND));
    }
    if one.share > 0.0 {
        let foot = plane(
            (x, y + tall - 26.0, w, 26.0),
            0.0,
            NIGHT,
            r#"fill-opacity=".62""#,
        );
        out += &within(ids, (x, y, w, tall), ROUND, &foot);
        out += &bar(x + 10.0, y + tall - 12.0, w - 20.0, one.share, 4.0);
    }
    let how = |size, colour, name| Type {
        size,
        anchor: Anchor::Start,
        colour,
        name,
        ..Type::default()
    };
    let mut foot = y + tall + size * 1.5;
    let (lines, size) = fit_lines(&one.title, w, size);
    for (at, line) in lines.iter().enumerate() {
        if at > 0 {
            foot += size * 1.3;
        }
        out += &text(x, foot, line, how(size, INK, true));
    }
    if let Some(far) = far(one) {
        out += &text(x, foot + size * 1.35, &far, how(size - 1.0, SOFT, false));
    }
    out
}

/// One that arrives as a row: its cover when it has one, and its name and its
/// bar at the right of it.
fn beside(ids: &mut Ids, one: &Arriving, (x, y, w, h): Slab) -> String {
    let mut out = String::new();
    let mut from = x;
    if let Some(path) = &one.picture {
        let place = (x, y, 56.0, h);
        out += &picture(ids, path, place, 10.0, &signed(place, 10.0));
        from += 70.0;
    }
    let (room, middle) = (x + w - from, y + h / 2.0);
    let (lines, size) = fit_lines(&one.title, room, 14.5);
    let name = Type {
        size,
        anchor: Anchor::Start,
        name: true,
        ..Type::default()
    };
    let step = size * 1.05;
    let first = if lines.len() > 1 {
        middle - size * 0.75
    } else {
        middle - 4.0
    };
    for (at, line) in lines.iter().enumerate() {
        out += &text(from, first + at as f64 * step, line, name);
    }
    if let Some(far) = far(one) {
        let how = Type {
            size: 13.0,
            anchor: Anchor::End,
            colour: SOFT,
            ..Type::default()
        };
        out += &bar(from + 2.0, middle + 13.0, room - 48.0, one.share, 4.0);
        out += &text(x + w, middle + 17.5, &far, how);
    } else {
        out += &bar(from + 2.0, middle + 13.0, room - 4.0, 0.0, 4.0);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shell::figures::tests::words;
    use serde_json::json;

    fn figure(value: serde_json::Value) -> Figure {
        let figure: Figure = serde_json::from_value(value).unwrap();
        figure.clean()
    }

    fn full() -> Figure {
        let one = |title: &str, share: f64, picture: Option<&str>| json!({ "title": title, "share": share, "picture": picture });
        figure(json!({ "kind": "playing", "title": "Mar\u{e9} Baixa",
            "picture": "/api/v1/media/picture/1", "where": "TV da sala", "position": 0.6,
            "left": 48, "arriving": [one("Linha 9", 0.72, Some("/api/v1/media/picture/2")),
                one("O Vale", 0.2, Some("/api/v1/media/picture/3")), one("Sal", 0.0, None),
                one("distro.iso", 0.5, None)] }))
    }

    #[test]
    fn a_cover_is_the_real_one_or_none() {
        for frame in [Frame::Phone, Frame::Wide] {
            let drawn = paint(&full(), frame, &words());
            // Two that arrive have none: they are a name and a bar.
            assert_eq!(
                drawn.matches("<image class=\"pic\"").count(),
                3,
                "{frame:?}"
            );
            assert!(drawn.contains("1 h 12 de 2 h 00"), "{drawn}");
            assert!(drawn.contains(">72%<") && !drawn.contains(">0%<"));
            assert!(drawn.len() < 12 * 1024, "{}", drawn.len());
        }
    }

    #[test]
    fn under_a_picture_is_the_cover_that_stands_there_when_it_does_not_come() {
        let still = |picture: Option<&str>| {
            figure(json!({ "kind": "playing", "title": "Mar\u{e9} Baixa", "picture": picture }))
        };
        for frame in [Frame::Phone, Frame::Wide] {
            // The stage is the one of a title without a picture, and the
            // picture lies over it.
            let bare = paint(&still(None), frame, &words());
            let own = paint(&still(Some("/api/v1/media/picture/1")), frame, &words());
            let name = "Mar\u{e9} Baixa</text>";
            let picture = own.find("<image class=\"pic\"").unwrap();
            let (under, over) = (own.find(name).unwrap(), picture);
            assert!(bare.contains(name) && under < over, "{own}");
            assert!(own.contains(&format!("fill=\"{DARK}\"")));
            // So has each that arrives with a cover.
            let drawn = paint(&full(), frame, &words());
            let covers = drawn.matches("<g class=\"cover\"><rect").count();
            assert_eq!(covers, 3, "{frame:?}: {drawn}");
        }
    }

    #[test]
    fn a_cover_without_its_picture_says_no_name_twice() {
        let one = |title: &str| json!({ "title": title, "share": 0.4, "picture": "/api/v1/media/picture/2" });
        let arriving = figure(json!({ "kind": "playing", "title": "Mar\u{e9} Baixa",
            "picture": "/api/v1/media/picture/1", "arriving": [one("Linha 9"), one("O Vale")] }));
        for frame in [Frame::Phone, Frame::Wide] {
            let drawn = paint(&arriving, frame, &words());
            // The name of each stands under its cover or beside it, and the
            // stage has the name of what plays under its picture.
            for name in ["Linha 9</text>", "O Vale</text>", "Mar\u{e9} Baixa</text>"] {
                assert_eq!(drawn.matches(name).count(), 1, "{frame:?} {name}: {drawn}");
            }
            // Under the picture of each that arrives lies the sign of a film.
            let covers = drawn.matches("<g class=\"cover\"><rect").count();
            assert_eq!(covers, 3, "{frame:?}: {drawn}");
            assert_eq!(drawn.matches("l6 3.5l-6 3.5z").count(), 2, "{frame:?}");
        }
        // A name the stage does not hold wraps in two lines, whole.
        let long = "Viagem ao centro da Terra e de volta pelo mesmo caminho";
        let stage = named(long, (22.0, 4.0, 346.0, 206.0), 20.0, 21.0);
        assert_eq!(stage.matches("</text>").count(), 2, "{stage}");
        assert!(!stage.contains('\u{2026}'), "{stage}");
        let shown: String = stage
            .split("</text>")
            .filter_map(|part| part.rsplit('>').next())
            .filter(|part| !part.is_empty())
            .collect();
        assert_eq!(
            shown.split_whitespace().collect::<Vec<_>>(),
            long.split_whitespace().collect::<Vec<_>>(),
            "{stage}"
        );
    }

    #[test]
    fn a_name_longer_than_its_cover_goes_on_in_a_second_line() {
        let (lines, size) = fit_lines("Sal", 100.0, NAME);
        assert_eq!(lines, ["Sal"]);
        assert_eq!(size, NAME);
        let (lines, _) = fit_lines("A Requested Series", 100.0, NAME);
        assert_eq!(lines, ["A Requested", "Series"]);
        // One word that no line holds is broken in two, never cut.
        let (lines, size) = fit_lines("Supercalifragilistic", 100.0, NAME);
        assert_eq!(lines, ["Supercalif", "ragilistic"]);
        assert_eq!(size, NAME);
        let (lines, _) = fit_lines("Viagem ao centro da Terra e de volta", 100.0, NAME);
        assert_eq!(
            lines
                .iter()
                .flat_map(|line| line.split_whitespace())
                .collect::<Vec<_>>(),
            ["Viagem", "ao", "centro", "da", "Terra", "e", "de", "volta"]
        );
        assert!(!lines.iter().any(|line| line.contains('\u{2026}')));
        // A narrow cover shrinks what its two lines cannot hold whole.
        let (lines, size) = fit_lines("Movimento", 30.0, NAME);
        assert_eq!(lines.concat(), "Movimento");
        assert!(size < NAME && !lines.iter().any(|line| line.contains('\u{2026}')));

        let one = |title: &str| json!({ "title": title, "share": 0.4, "picture": "/api/v1/media/picture/2" });
        let with = |titles: [&str; 2]| {
            figure(json!({ "kind": "playing", "title": "Mar\u{e9} Baixa",
                "picture": "/api/v1/media/picture/1", "arriving": titles.map(one) }))
        };
        let drawn = paint(
            &with(["A Requested Series", "O Vale"]),
            Frame::Phone,
            &words(),
        );
        assert!(
            drawn.contains(">A Requested</text>") && drawn.contains(">Series</text>"),
            "{drawn}"
        );
        // The box is taller by that line, and holds what stands in it.
        let tall = |figure: &Figure| {
            let Figure::Playing { arriving, .. } = figure else {
                unreachable!()
            };
            let all: Vec<&Arriving> = arriving.iter().collect();
            let (cells, foot) = cells(&all, true, false);
            assert!(
                cells.iter().all(|(_, y, _, tall)| y + tall <= foot),
                "{cells:?} {foot}"
            );
            foot
        };
        let short = tall(&with(["Linha 9", "O Vale"]));
        assert!(tall(&with(["A Requested Series", "O Vale"])) > short);
        // On a computer a cover is wide enough: nothing changes.
        let wide = paint(
            &with(["A Requested Series", "O Vale"]),
            Frame::Wide,
            &words(),
        );
        assert!(wide.contains("A Requested Series</text>"), "{wide}");
    }

    #[test]
    fn no_title_is_cut_with_an_ellipsis() {
        let one = |title: &str| json!({ "title": title, "share": 0.4, "picture": "/api/v1/media/picture/2" });
        let figure = figure(json!({
            "kind": "playing", "title": "Movimento da casa longa",
            "picture": "/api/v1/media/picture/1",
            "arriving": [one("A Requested Series"), one("Movimento"), one("Outro filme muito longo")]
        }));
        for frame in [Frame::Phone, Frame::Wide] {
            let drawn = paint(&figure, frame, &words());
            assert!(!drawn.contains('\u{2026}'), "{frame:?}: {drawn}");
        }
    }

    #[test]
    fn a_title_without_a_picture_is_its_name() {
        let drawn = paint(
            &figure(json!({ "kind": "playing", "title": "Mar\u{e9} Baixa" })),
            Frame::Wide,
            &words(),
        );
        assert!(!drawn.contains("class=\"pic\"") && drawn.contains("Mar\u{e9} Baixa</text>"));
        // Nothing says how far it is: no bar, and no time.
        assert!(!drawn.contains(NOW) && !drawn.contains(" min"));
    }

    #[test]
    fn what_arrives_stands_in_the_box() {
        let Figure::Playing { mut arriving, .. } = full() else {
            unreachable!()
        };
        for bare in [false, true] {
            if bare {
                arriving.iter_mut().for_each(|one| one.picture = None);
            }
            for count in 1..=4 {
                for (wide, staged) in [(true, true), (true, false), (false, true), (false, false)] {
                    let some: Vec<&Arriving> = arriving[..count].iter().collect();
                    let (all, foot) = cells(&some, staged, wide);
                    let (w, h) = if wide { WIDE } else { (PHONE, foot) };
                    assert_eq!(all.len(), count);
                    for (at, (x, y, cw, ch)) in all.iter().enumerate() {
                        let said = format!("{count} {wide} {staged}: {y} {ch} in {h}");
                        assert!(*x >= 0.0 && x + cw <= w + 0.1 && y + ch <= h, "{said}");
                        for (ox, oy, ow, oh) in &all[..at] {
                            assert!(ox + ow <= *x + 0.1 || oy + oh <= *y + 0.1, "{said}");
                        }
                    }
                }
            }
        }
    }
}
