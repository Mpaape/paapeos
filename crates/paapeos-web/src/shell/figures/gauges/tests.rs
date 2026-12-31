use super::super::tests::words;
use super::*;
use paapeos_core::model::Health;

/// The day with one machine past the limit of its memory.
pub(in super::super) fn day() -> Vec<Gauged> {
    [
        ("alfa", [38.0, 61.0, 44.0], None),
        ("beta", [22.0, 47.0, 71.0], None),
        ("gama", [57.0, 94.0, 63.0], Some(Health::Degraded)),
        ("delta", [71.0, 52.0, 35.0], None),
        ("eco", [12.0, 33.0, 58.0], None),
    ]
    .into_iter()
    .map(|(name, values, state)| thing(name, values, state))
    .collect()
}

fn thing(name: &str, values: [f64; 3], state: Option<Health>) -> Gauged {
    let limits = [90.0, 85.0, 90.0];
    let values = values.into_iter().zip(limits);
    Gauged {
        name: name.into(),
        state,
        target: Some(Target::Machine {
            machine: name.into(),
            measure: None,
        }),
        values: values
            .map(|(percent, limit)| {
                Some(Reading {
                    percent,
                    limit: Some(limit),
                })
            })
            .collect(),
    }
}

pub(in super::super) fn measures() -> Vec<String> {
    ["Processador", "Memória", "Disco"].map(String::from).into()
}

fn drawn(things: &[Gauged]) -> String {
    paint(&measures(), things, Frame::Phone, &words())
}

/// The drawing alone, without what it refers to and the controls over it.
pub(in super::super) fn drawing(svg: &str) -> &str {
    let at = svg.find(r#"<g class="desenho""#).unwrap();
    let to = svg.rfind(r#"<g class="alvos">"#).unwrap();
    &svg[at..to]
}

/// The tags of a drawing, in their order.
pub(in super::super) fn tags(svg: &str) -> Vec<&str> {
    svg.split('<')
        .skip(1)
        .filter_map(|tag| tag.split([' ', '>']).next())
        .collect()
}

pub(in super::super) fn elements(svg: &str) -> usize {
    tags(svg).iter().filter(|tag| !tag.starts_with('/')).count()
}

#[test]
fn a_blade_past_its_limit_breaks_the_rim() {
    let svg = drawn(&day());
    // The hatched one: gama's memory, the second of the third thing.
    let hatched = svg.split(r#"fill="url(#hach)""#).next().unwrap();
    let blade = hatched.rsplit(r#"d=""#).next().unwrap();
    let (x, y) = blade[1..]
        .split_once('A')
        .unwrap()
        .0
        .split_once(' ')
        .unwrap();
    let (x, y): (f64, f64) = (x.parse().unwrap(), y.parse().unwrap());
    let from_middle = (x - 195.0).hypot(y - 234.0);
    let long = 33.6 + (140.0 - 33.6) * 94.0 / 85.0 + 4.0;
    assert!((from_middle - long).abs() < 0.1, "{from_middle} {long}");
    assert!(from_middle > 140.0);
    assert_eq!(svg.matches("url(#hach)").count(), 1);
    // Within the limits, nothing is hatched and nothing is marked.
    let mut calm = day();
    calm[2] = thing("gama", [41.0, 62.0, 63.0], None);
    let calm = drawn(&calm);
    assert!(!calm.contains("url(#hach)") && !drawing(&calm).contains(WARN));
    // Far past it, a blade ends where the drawing has room.
    let far = drawn(&[thing("gama", [57.0, 999.0, 63.0], Some(Health::Degraded))]);
    let most = 33.6 + (140.0 - 33.6) * FAR + 4.0;
    assert!(far.contains(&format!("A{0} {0} ", f2(most))));
}

#[test]
fn a_state_is_a_shape() {
    let dashed = r#"stroke-dasharray="6 6""#;
    // Nothing yet: the place of it, hollow.
    let none = drawn(&[]);
    assert!(none.contains(dashed) && none.contains("url(#halo)"));
    assert!(!none.contains("role="));
    // Waiting: every part in its place, hollow, by its name.
    let mut waiting = day();
    for thing in &mut waiting {
        (thing.state, thing.values) = (Some(Health::Unknown), vec![None; 3]);
    }
    let waiting = drawn(&waiting);
    assert_eq!(waiting.matches(dashed).count(), 5);
    assert_eq!(waiting.matches("class=\"t b\"").count(), 5);
    assert!(waiting.contains(r#"aria-label="eco: sem leitura""#));
    // One: three blades of a third each, and no gap.
    let one = drawn(&[thing("alfa", [90.0, 85.0, 90.0], None)]);
    assert_eq!(one.matches("A139 139 0 0 1 ").count(), 3, "{one}");
    assert_eq!(elements(&one[one.find("alvos").unwrap()..]), 1);
    // Stopped: cut to night with the mark, no blade, and no rim there.
    let mut stopped = day();
    stopped[3].state = Some(Health::Down);
    stopped[3].values = vec![None; 3];
    let stopped = drawn(&stopped);
    assert!(stopped.contains("#ff6b78"));
    assert!(stopped.contains(r#"aria-label="delta: não responde""#));
    let rims = |svg: &str| {
        let rim = svg.split(r##"stroke="#ffb3c1" stroke-width="2""##).next();
        rim.unwrap()
            .rsplit("d=\"")
            .next()
            .unwrap()
            .matches('M')
            .count()
    };
    assert_eq!((rims(&drawn(&day())), rims(&stopped)), (5, 4));
    // One measure that was not read is no zero: hollow, and said.
    let mut partly = day();
    partly[0].values[1] = None;
    let partly = drawn(&partly);
    assert_eq!(partly.matches(dashed).count(), 1);
    assert!(
        partly.contains(r#"aria-label="alfa: processador 38%, memória sem leitura, disco 44%""#)
    );
}

#[test]
fn each_thing_is_a_button_with_what_it_says() {
    let svg = drawn(&day());
    let controls = &svg[svg.find("alvos").unwrap()..];
    assert_eq!(controls.matches(r#"role="button""#).count(), 5);
    assert_eq!(controls.matches(r#"tabindex="0""#).count(), 1);
    assert!(controls.contains(
        r#"aria-label="gama: processador 57%, memória 94%, disco 63%, acima do limite" data-open="machine:gama" data-ox="251" data-oy="311""#
    ), "{controls}");
}

#[test]
fn a_long_name_is_cut_and_stays_in_the_box() {
    let long = "servidor-de-arquivos-do-porao";
    let svg = drawn(&[thing(long, [38.0, 61.0, 44.0], None)]);
    assert!(
        drawing(&svg).contains(">servidor-de-arquivos-do-p\u{2026}<"),
        "{svg}"
    );
    assert!(svg.contains(&format!(r#"aria-label="{long}: "#)));
    // On every side, whatever the count, a name begins and ends in the box.
    for count in 2..=8 {
        let many: Vec<_> = (0..count)
            .map(|_| thing(long, [38.0, 61.0, 44.0], None))
            .collect();
        let svg = drawn(&many);
        for name in drawing(&svg).split("<text ").skip(1) {
            let value = |key: &str| name.split(key).nth(1).unwrap().split('"').next().unwrap();
            let x: f64 = value("x=\"").parse().unwrap();
            let words = name.split('>').nth(1).unwrap().split('<').next().unwrap();
            let wide = words.chars().count() as f64 * 15.0 * 0.62;
            let (from, to) = match value("text-anchor=\"") {
                "start" => (x, x + wide),
                "end" => (x - wide, x),
                _ => (x - wide / 2.0, x + wide / 2.0),
            };
            assert!(from >= 0.0 && to <= 390.0, "{count}: {from} {to}");
        }
    }
    // In a wider box a name stays outside the rim, on its own side.
    let wide = paint(&measures(), &day(), Frame::Wide, &words());
    let beta = drawing(&wide).split(">beta<").next().unwrap();
    let x = beta
        .rsplit("x=\"")
        .next()
        .unwrap()
        .split('"')
        .next()
        .unwrap();
    assert!(x.parse::<f64>().unwrap() > 412.0 + 200.0, "{x}");
}

/// The names a drawing writes, each with the box it takes.
fn boxes(svg: &str) -> Vec<(String, [f64; 4])> {
    boxes_of(drawing(svg))
}

/// The same of a drawing that is not a document yet.
fn boxes_of(drawing: &str) -> Vec<(String, [f64; 4])> {
    drawing
        .split("<text ")
        .skip(1)
        .map(|text| {
            let value = |key: &str| text.split(key).nth(1).unwrap().split('"').next().unwrap();
            let words = text.split('>').nth(1).unwrap().split('<').next().unwrap();
            let (x, y): (f64, f64) = (
                value("x=\"").parse().unwrap(),
                value(" y=\"").parse().unwrap(),
            );
            let wide = words.chars().count() as f64 * CHAR;
            let from = match value("text-anchor=\"") {
                "start" => x,
                "end" => x - wide,
                _ => x - wide / 2.0,
            };
            (words.into(), [from, y - 11.0, from + wide, y + 3.0])
        })
        .collect()
}

#[test]
fn names_of_one_beginning_are_told_apart_by_their_end() {
    let of = |names: &[(&str, usize)]| labels(names);
    assert_eq!(
        of(&[("node-abc-00", 7), ("node-abc-01", 7), ("node-abc-02", 7)]),
        ["\u{2026}abc-00", "\u{2026}abc-01", "\u{2026}abc-02"]
    );
    // One that fits is whole, and one alone is cut at its end.
    assert_eq!(
        of(&[("nas-1", 7), ("node-abc-00", 7), ("node-abc-01", 11)]),
        ["nas-1", "node-a\u{2026}", "node-abc-01"]
    );
    // Two families, each by its own end; less room is less of the beginning.
    assert_eq!(
        of(&[
            ("node-abc-00", 7),
            ("storage-rack-1", 7),
            ("node-abc-01", 5),
            ("storage-rack-2", 7),
        ]),
        [
            "\u{2026}abc-00",
            "\u{2026}rack-1",
            "\u{2026}c-01",
            "\u{2026}rack-2"
        ]
    );
    // What differs only at its beginning is still not written twice.
    let same = of(&[("ab-1-server-room", 6), ("ab-2-server-room", 6)]);
    assert_ne!(same[0], same[1]);
    assert_eq!(
        of(&[("igual-igual", 4), ("igual-igual", 4)])[0],
        "igu\u{2026}"
    );
}

#[test]
fn a_mark_and_a_name_never_share_a_place_and_no_two_names_are_alike() {
    for frame in [Frame::Phone, Frame::Wide] {
        for count in 1..=12 {
            for state in [None, Some(Health::Degraded), Some(Health::Down)] {
                let many: Vec<_> = (0..count)
                    .map(|at| {
                        let mut one =
                            thing(&format!("node-abc-{at:02}"), [57.0, 94.0, 63.0], state);
                        if state.is_none() {
                            one.values[1] = one.values[0];
                        }
                        one
                    })
                    .collect();
                let svg = paint(&measures(), &many, frame, &words());
                let names = boxes(&svg);
                let expected = if count <= 8 || state.is_some() {
                    count
                } else {
                    0
                };
                assert_eq!(names.len(), expected);
                for (at, (name, [x0, y0, x1, y1])) in names.iter().enumerate() {
                    let wide = f64::from(frame.size().0);
                    assert!(*x0 >= 0.0 && *x1 <= wide, "{count} {name}: {x0} {x1}");
                    assert!(names.iter().skip(at + 1).all(|(other, _)| other != name));
                    // The rim, and every mark within it, is outside the box.
                    let (cx, cy, most) = frame.place();
                    let r = most * 0.75;
                    let near = (cx.clamp(*x0, *x1), cy.clamp(*y0, *y1));
                    let away = (near.0 - cx).hypot(near.1 - cy);
                    assert!(away > r, "{count} {name}: {away} {r}");
                }
            }
        }
    }
}

/// Names of other shapes: one that is short among long ones, two that differ
/// in their last letter, numbers without a dash, names of another beginning,
/// and one that only goes on from another.
#[test]
fn machines_of_one_beginning_are_told_apart() {
    for names in [
        &["nas", "node-alder-00", "node-alder-01", "node-alder-02"][..],
        &["rack-of-the-lab-a", "rack-of-the-lab-b"],
        &["thehouseserver11", "thehouseserver12", "thehouseserver21"],
        &["storage-of-films", "backups-of-films"],
        &["machine-of-the-lab", "machine-of-the-lab-2"],
    ] {
        for frame in [Frame::Phone, Frame::Wide] {
            let one = |(at, name): (usize, &&str)| {
                let past = at == 1;
                let memory = if past { 94.0 } else { 61.0 };
                thing(name, [38.0, memory, 44.0], past.then_some(Health::Degraded))
            };
            let day: Vec<_> = names.iter().enumerate().map(one).collect();
            let seen = boxes(&paint(&measures(), &day, frame, &words()));
            assert_eq!(seen.len(), names.len(), "{seen:?}");
            let wide = f64::from(frame.size().0);
            let (cx, cy, most) = frame.place();
            for (at, (name, [x0, y0, x1, y1])) in seen.iter().enumerate() {
                assert!(*x0 >= 0.0 && *x1 <= wide, "{name}: {x0} {x1}");
                assert!(
                    seen.iter().skip(at + 1).all(|(other, _)| other != name),
                    "{seen:?}"
                );
                let near = (cx.clamp(*x0, *x1), cy.clamp(*y0, *y1));
                let away = (near.0 - cx).hypot(near.1 - cy);
                assert!(away > most * 0.75, "{name}: {away}");
            }
        }
    }
}

#[test]
fn one_named_among_many_that_begin_alike_keeps_its_end() {
    for frame in [Frame::Phone, Frame::Wide] {
        for marked in [0, 3, 6, 9, 11] {
            let many: Vec<_> = (0..12)
                .map(|at| {
                    let state = (at == marked).then_some(Health::Degraded);
                    thing(&format!("node-mini-{at:02}"), [57.0, 61.0, 63.0], state)
                })
                .collect();
            let names = boxes(&paint(&measures(), &many, frame, &words()));
            let [(name, _)] = &names[..] else {
                panic!("{names:?}");
            };
            assert!(name.ends_with(&format!("{marked:02}")), "{name}");
        }
    }
    // Written or not, the others count; one of another beginning is cut at
    // its end as before.
    let others = ["node-abc-01", "node-abc-02"];
    assert_eq!(
        labels_among(&[("node-abc-00", 7)], &others),
        ["\u{2026}abc-00"]
    );
    assert_eq!(
        labels_among(&[("storage-rack", 7)], &others),
        ["storag\u{2026}"]
    );
}

#[test]
fn beside_another_figure_no_name_reaches_it() {
    for count in 1..=8 {
        let things: Vec<_> = (0..count)
            .map(|at| thing(&format!("node-abc-{at:02}"), [57.0, 61.0, 63.0], None))
            .collect();
        let turn = Turn {
            cx: 150.0,
            cy: 340.0,
            r: 112.0,
            name: 8,
            alone: false,
            wide: 317.0,
            chosen: Some(0),
        };
        let names = boxes_of(&turbine(&mut Ids::default(), 3, &things, &turn));
        assert_eq!(names.len(), count);
        for (at, (name, [_, _, to, _])) in names.iter().enumerate() {
            assert!(*to <= 317.0, "{count} {name}: {to}");
            assert!(names.iter().skip(at + 1).all(|(other, _)| other != name));
        }
    }
}

fn fifty() -> Vec<Gauged> {
    (0..50)
        .map(|at| {
            let base = f64::from(at * 7 % 40);
            let mut one = thing(
                &format!("maq-{at:02}"),
                [20.0 + base, 30.0 + base, 25.0],
                None,
            );
            match at {
                3 => one = thing("gama", [57.0, 94.0, 63.0], Some(Health::Degraded)),
                22 => one.state = Some(Health::Down),
                36 => one.state = Some(Health::Unknown),
                _ => {}
            }
            one
        })
        .collect()
}

#[test]
fn fifty_machines_name_only_the_exceptions() {
    let svg = drawn(&fifty());
    let names: Vec<_> = drawing(&svg)
        .split("</text>")
        .filter_map(|text| text.split("<text").nth(1)?.rsplit('>').next())
        .collect();
    assert_eq!(names, ["gama", "maq-22", "maq-36"]);
    // A blade each, and each still a button that says its worst.
    assert_eq!(svg.matches(r#"role="button""#).count(), 50);
    assert!(svg.contains(r#"aria-label="gama: memória 94%, acima do limite""#));
}

#[test]
fn the_same_day_is_the_same_drawing_and_a_new_reading_the_same_elements() {
    assert_eq!(drawn(&day()), drawn(&day()));
    let mut later = day();
    for thing in &mut later {
        for value in thing.values.iter_mut().flatten() {
            value.percent *= 0.97;
        }
    }
    let (now, later) = (drawn(&day()), drawn(&later));
    assert_ne!(now, later);
    assert_eq!(tags(&now), tags(&later));
}

#[test]
fn it_is_small_and_quick() {
    for (things, bytes) in [(day(), 5 * 1024), (fifty(), 9 * 1024)] {
        let svg = drawn(&things);
        let size = drawing(&svg).len();
        assert!(size < bytes, "{} things: {size}", things.len());
        assert!(elements(drawing(&svg)) < 150);
    }
    // Names nobody wrote: what they hold is text.
    let odd = drawn(&[thing("<b>\"&", [1.0, 1.0, 1.0], None)]);
    assert!(!odd.contains("<b>") && odd.contains("machine:&lt;b&gt;&quot;&amp;"));
}

#[test]
fn an_icon_has_no_word_and_no_clip() {
    let svg = paint(&measures(), &day(), Frame::Mini, &words());
    let small = drawing(&svg);
    assert!(!small.contains("<text") && !small.contains("clip"));
    assert!(!svg.contains("role="));
}
