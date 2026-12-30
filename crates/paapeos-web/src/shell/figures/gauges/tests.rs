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
    assert!(drawing(&svg).contains(">servidor-d\u{2026}<"), "{svg}");
    assert!(svg.contains(&format!(r#"aria-label="{long}: "#)));
    // On every side, whatever the count, a name begins and ends in the box,
    // and no corner of it is over the drawing or a mark.
    for count in 2..=8 {
        for state in [None, Some(Health::Degraded)] {
            let many: Vec<_> = (0..count)
                .map(|_| thing(long, [38.0, 61.0, 44.0], state))
                .collect();
            outside_the_rim(&drawn(&many));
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

/// Each name of `svg`, after looking that it is within the box of a phone and
/// outside the rim.
fn outside_the_rim(svg: &str) -> Vec<String> {
    let names = drawing(svg).split("<text ").skip(1);
    names
        .map(|name| {
            let value = |key: &str| name.split(key).nth(1).unwrap().split('"').next().unwrap();
            let number = |key: &str| -> f64 { value(key).parse().unwrap() };
            let (x, y) = (number("x=\""), number("y=\""));
            let written = name.split('>').nth(1).unwrap().split('<').next().unwrap();
            let wide = written.chars().count() as f64 * 15.0 * 0.62;
            let (from, to) = match value("text-anchor=\"") {
                "start" => (x, x + wide),
                "end" => (x - wide, x),
                _ => (x - wide / 2.0, x + wide / 2.0),
            };
            assert!(from >= 0.0 && to <= 390.0, "{written}: {from} {to}");
            // Its nearest point to the middle, from its top to its foot.
            let (left, right) = (from - 195.0, to - 195.0);
            let (top, foot) = (y - 11.0 - 234.0, y + 3.0 - 234.0);
            let near = |from: f64, to: f64| 0.0_f64.clamp(from, to);
            let away = near(left, right).hypot(near(top, foot));
            assert!(away > 140.0, "{written}: {away}");
            written.to_string()
        })
        .collect()
}

#[test]
fn machines_of_one_beginning_are_told_apart() {
    let day = |names: &[&str]| -> Vec<Gauged> {
        let one = |(at, name): (usize, &&str)| {
            let past = at == 1;
            let memory = if past { 94.0 } else { 61.0 };
            thing(name, [38.0, memory, 44.0], past.then_some(Health::Degraded))
        };
        names.iter().enumerate().map(one).collect()
    };
    for (names, written) in [
        (
            &["nas", "node-alder-00", "node-alder-01", "node-alder-02"][..],
            &["nas", "00", "01", "02"][..],
        ),
        (
            &["rack-of-the-lab-a", "rack-of-the-lab-b"],
            &["rack-of\u{2026}-a", "rack-of\u{2026}-b"],
        ),
        (
            &["thehouseserver11", "thehouseserver12", "thehouseserver21"],
            &["11", "12", "21"],
        ),
        // Those of another beginning keep it.
        (
            &["storage-of-films", "backups-of-films"],
            &["storage-of\u{2026}", "backups-of\u{2026}"],
        ),
    ] {
        let seen = outside_the_rim(&drawn(&day(names)));
        assert_eq!(seen.len(), names.len());
        for (seen, wanted) in seen.iter().zip(written) {
            assert!(seen.ends_with(wanted), "{seen} for {wanted}");
        }
        let apart: std::collections::BTreeSet<_> = seen.iter().collect();
        assert_eq!(apart.len(), names.len(), "{seen:?}");
    }
    // What another only goes on from is whole at its end too.
    let names = ["machine-of-the-lab", "machine-of-the-lab-2"];
    let cut = |name| told_apart(name, names.into_iter(), 11);
    assert_ne!(cut(names[0]), cut(names[1]));
    assert!(cut(names[1]).ends_with("-2"));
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
