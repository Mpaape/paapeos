//! The rules against measurements: recorded on a real network of two switches
//! and a router, with invented names and addresses, and invented ones for the
//! networks nobody here has.

use super::fit::{disagrees, fit, Fit, Reading, Verdict, HOP};
use super::invented::{Device, Layout};
use super::memory::{Memory, Round, ROUNDS_KEPT};
use super::points::{self, likely, Likely};
use super::report::{Answer, Burst, Look, NetworkReport, TurnResult, NEIGHBOURS_MAX};
use super::{slopes, MacAddr};
use std::collections::BTreeMap;

/// The machines of the second switch.
const RACK: [&str; 4] = ["alfa", "beta", "gama", "vault"];

#[derive(serde::Deserialize)]
struct Row {
    from: String,
    to: String,
    answer: Answer,
    times: Vec<Vec<u32>>,
}

/// Three rounds as they were measured.
fn recorded() -> Vec<Round> {
    let rounds: Vec<Vec<Row>> =
        serde_json::from_str(include_str!("fixtures/recorded.json")).unwrap();
    let layout = Layout::two_switches();
    let round = |(at, rows): (usize, Vec<Row>)| {
        let mut round = Round {
            at: 1_000 + 600 * at as u64,
            ..Round::default()
        };
        let mut by: BTreeMap<String, Vec<(MacAddr, Burst)>> = BTreeMap::new();
        for row in rows {
            let burst = Burst {
                address: Some(layout.address(&row.to)),
                answer: row.answer,
                sizes: vec![56, 256, 456, 656, 856, 1056, 1256, 1456],
                times: row.times,
            };
            by.entry(row.from)
                .or_default()
                .push((layout.device(&row.to), burst));
        }
        for (from, bursts) in by {
            let bursts: Vec<_> = bursts.iter().map(|(to, burst)| (*to, burst)).collect();
            round.add(layout.device(&from), &bursts);
        }
        round
    };
    rounds.into_iter().enumerate().map(round).collect()
}

/// Whether what `fit` says is true: the machines of the rack at one point,
/// everything else at another. Answers how much it says.
fn right(layout: &Layout, fit: &Fit) -> usize {
    let mut said = 0;
    for (at, a) in layout.devices.iter().enumerate() {
        for b in &layout.devices[at + 1..] {
            let together = RACK.contains(&a.name) == RACK.contains(&b.name);
            match fit.verdict(layout.device(a.name), layout.device(b.name)) {
                Verdict::Together => assert!(together, "{} and {} together", a.name, b.name),
                Verdict::Apart => assert!(!together, "{} and {} apart", a.name, b.name),
                Verdict::Unsure | Verdict::Unseen => continue,
            }
            said += 1;
        }
    }
    said
}

#[test]
fn the_recorded_rounds_say_what_is_true_and_only_once_there_are_three() {
    let layout = Layout::two_switches();
    let mut memory = Memory::default();
    let mut rounds = recorded().into_iter();
    for round in rounds.by_ref().take(2) {
        assert!(memory.hear(round).is_empty());
        assert_eq!(right(&layout, &memory.found().fit), 0, "said too early");
    }
    memory.hear(rounds.next().unwrap());
    let found = memory.found();
    assert!(!found.misfit && found.fit.holds);
    let [edge] = found.fit.edges.as_slice() else {
        panic!("{:?}", found.fit.edges)
    };
    // Something is between them; how many cables, nobody says.
    assert!(edge.sure && (24.0..42.0).contains(&edge.us), "{edge:?}");
    // The four machines are apart from the router and from the desk: eight
    // pairs, and some of those that are together.
    assert!(right(&layout, &found.fit) >= 9);
    // The phone answers, and its place is not measured.
    assert!(!found.fit.devices.contains(&layout.device("phone")));
    let likely = memory.likely();
    assert_eq!(likely[&layout.device("phone")], Likely::Air);
    for name in RACK {
        assert_eq!(likely[&layout.device(name)], Likely::Cable, "{name}");
    }
}

#[test]
fn the_recorded_growths_are_those_of_the_reference() {
    let layout = Layout::two_switches();
    let growths: Vec<f64> = recorded()
        .iter()
        .map(|round| {
            let of = |one: &&super::memory::Growth| {
                (one.from, one.to) == (layout.device("vault"), layout.device("alfa"))
            };
            f64::from(round.growths.iter().find(of).unwrap().us)
        })
        .collect();
    let mean = growths.iter().sum::<f64>() / 3.0;
    // 73.1 by the scripts the method was proved with.
    assert!((mean - 73.1).abs() < 1.5, "{growths:?}");
}

#[test]
fn a_cable_that_wakes_is_taken_off_and_not_read_as_distance() {
    let layout = Layout::two_switches();
    let mut bursts: Vec<Burst> = ["alfa", "beta", "gama", "edge"]
        .map(|to| layout.burst("vault", to, 5))
        .to_vec();
    let plain = slopes::of_sender(&bursts.iter().collect::<Vec<_>>());
    assert!(plain.1.is_none());
    for time in bursts.iter_mut().flat_map(|one| &mut one.times).flatten() {
        if *time > 1400 {
            *time += 150;
        }
    }
    let (woken, step) = slopes::of_sender(&bursts.iter().collect::<Vec<_>>());
    let step = step.expect("the step is seen");
    assert!((12.0..18.0).contains(&step.costs), "{step:?}");
    for (plain, woken) in plain.0.iter().zip(&woken) {
        let (plain, woken) = (plain.as_ref().unwrap(), woken.as_ref().unwrap());
        assert!((plain.us - woken.us).abs() < 6.0, "{plain:?} {woken:?}");
    }
}

#[test]
fn too_few_times_or_sizes_say_nothing() {
    let layout = Layout::two_switches();
    let whole = layout.burst("vault", "alfa", 1);
    let mut few = whole.clone();
    few.times[3].truncate(10);
    // An echo that must be cut on its way is left out, and what is left is
    // too close together.
    let mut near = whole.clone();
    near.sizes = vec![56, 156, 256, 356, 456, 556, 656, 756];
    let silent = Burst::default();
    let (read, _) = slopes::of_sender(&[&few, &whole, &near, &silent]);
    let read: Vec<bool> = read.iter().map(Option::is_some).collect();
    assert_eq!(read, [false, true, false, false]);
    assert!(slopes::of_sender(&[]).0.is_empty());
}

/// One layout read many times: how often what was said was right, how often
/// nothing was said, and how often it was wrong. Two devices are truly at the
/// same point when their branches leave the tree of the devices at one.
fn judge(layout: &Layout, rounds: u32) -> [usize; 3] {
    let far = |a: &Device, b: &Device| layout.between(a.at, b.at);
    let others = |of: &Device| -> Vec<&Device> {
        let all = layout.devices.iter();
        all.filter(|one| one.name != of.name).collect()
    };
    let branch = |of: &Device| {
        let others = others(of);
        let pairs = others.iter().enumerate().flat_map(|(at, a)| {
            let rest = others[at + 1..].iter();
            rest.map(move |b| (*a, *b))
        });
        pairs
            .map(|(a, b)| (far(of, a) + far(of, b) - far(a, b)) / 2.0)
            .fold(f64::INFINITY, f64::min)
    };
    let mut dice = fastrand::Rng::with_seed(9);
    let mut out = [0; 3];
    for _ in 0..40 {
        let fit = fit(&layout.readings(&mut dice, rounds));
        for (at, a) in layout.devices.iter().enumerate() {
            for b in &layout.devices[at + 1..] {
                let same = (far(a, b) - branch(a) - branch(b)).abs() < 1e-6;
                let said = fit.verdict(layout.device(a.name), layout.device(b.name));
                out[match said {
                    Verdict::Unsure | Verdict::Unseen => 1,
                    Verdict::Together if same => 0,
                    Verdict::Apart if !same => 0,
                    _ => 2,
                }] += 1;
            }
        }
    }
    out
}

/// Two switches with two programs each, and a cable that costs `far`.
fn joined_by(far: f64) -> Layout {
    let device = |name, at, sends| Device {
        name,
        at,
        sends,
        answers: true,
        costs: [30.0, 40.0],
        noise: 3.0,
    };
    Layout {
        places: vec![("hall", None), ("rack", Some(("hall", far)))],
        devices: vec![
            device("edge", "hall", false),
            device("a1", "hall", true),
            device("a2", "hall", true),
            device("b1", "rack", true),
            device("b2", "rack", true),
        ],
    }
}

#[test]
fn invented_networks_are_read_without_a_wrong_word() {
    let mut one_cable = Layout::two_switches();
    one_cable.places = vec![
        ("edge", None),
        ("hall", Some(("edge", HOP))),
        ("rack", Some(("edge", HOP))),
    ];
    let one_cable = one_cable.moved("edge", "edge");
    for (what, layout, least) in [
        ("a switch each side of the router", one_cable.clone(), 200),
        (
            "the desk turned off",
            one_cable.clone().without("desk"),
            200,
        ),
        (
            "a printer beside the desk",
            one_cable.with("printer", "hall"),
            300,
        ),
        ("two switches in a row", joined_by(HOP), 200),
        ("a slow cable between them", joined_by(10.0 * HOP), 200),
    ] {
        let [right, silent, wrong] = judge(&layout, 3);
        assert_eq!(wrong, 0, "{what}: {right} right, {silent} silent");
        assert!(right >= least, "{what}: {right} right, {silent} silent");
    }
}

#[test]
fn a_fast_cable_between_switches_is_not_seen_and_the_map_says_so() {
    // The limit that is written beside every "joined at the same point".
    let layout = joined_by(HOP / 10.0);
    let [_, _, wrong] = judge(&layout, 3);
    assert!(wrong > 100, "{wrong}");
}

#[test]
fn one_measuring_point_or_two_rounds_say_nothing() {
    let mut dice = fastrand::Rng::with_seed(3);
    let layout = Layout::two_switches();
    assert_eq!(right(&layout, &fit(&layout.readings(&mut dice, 2))), 0);
    let mut alone = layout;
    for one in &mut alone.devices {
        one.sends = one.name == "alfa";
    }
    let fit = fit(&alone.readings(&mut dice, 6));
    assert_eq!(
        fit.verdict(alone.device("beta"), alone.device("edge")),
        Verdict::Unseen
    );
    assert!(points::of(&fit, Some(alone.device("edge"))).is_empty());
    assert!(points::of(&Fit::default(), None).is_empty());
}

#[test]
fn a_pair_that_is_missing_costs_words_and_not_truth() {
    let layout = Layout::two_switches();
    let mut dice = fastrand::Rng::with_seed(4);
    let whole = layout.readings(&mut dice, 6);
    for missing in 0..whole.len() {
        let mut some = whole.clone();
        some.remove(missing);
        assert!(right(&layout, &fit(&some)) > 0, "without pair {missing}");
    }
}

#[test]
fn measurements_that_disagree_with_each_other_say_nothing() {
    let layout = Layout::two_switches();
    let mut dice = fastrand::Rng::with_seed(6);
    let mut readings: Vec<Reading> = layout.readings(&mut dice, 3);
    // What no tree explains: one way and another, each with its own error.
    for (at, one) in readings.iter_mut().enumerate() {
        one.us += [0.0, 60.0, -45.0, 90.0][at % 4];
    }
    let fit = fit(&readings);
    assert!(!fit.holds);
    assert_eq!(right(&layout, &fit), 0);
    assert!(points::of(&fit, Some(layout.device("edge"))).is_empty());

    let mut memory = Memory::default();
    for seed in 0..3 {
        let mut round = layout.growths(seed, 1_000 + seed);
        for (at, one) in round.growths.iter_mut().enumerate() {
            one.us += [0.0, 60.0, -45.0, 90.0][at % 4];
        }
        memory.hear(round);
    }
    assert!(memory.found().misfit);
    // A network that settles is read again.
    for seed in 10..13 {
        memory.hear(layout.growths(seed, 2_000 + seed));
    }
    assert!(!memory.found().misfit);
    assert!(right(&layout, &memory.found().fit) > 5);
}

/// One round of `layout` in which `device` answers two of the machines later
/// the larger the echo, as no place on a tree would make it.
fn bent(layout: &Layout, device: &str, seed: u64) -> Round {
    let mut round = layout.growths(seed, 1_000 + 600 * seed);
    let (to, [one, other]) = (layout.device(device), ["alfa", "gama"]);
    for growth in round.growths.iter_mut().filter(|growth| growth.to == to) {
        let more = if growth.from == layout.device(one) {
            60.0
        } else if growth.from == layout.device(other) {
            55.0
        } else {
            continue;
        };
        growth.us += more;
        growth.replicas.iter_mut().for_each(|drawn| *drawn += more);
    }
    round
}

#[test]
fn one_device_that_answers_as_it_likes_is_left_out_and_blanks_nothing() {
    let base = Layout::two_switches();
    let layout = base.clone().with("printer", "hall");
    let (printer, edge) = (layout.device("printer"), layout.device("edge"));
    let mut memory = Memory::default();
    for seed in 0..4 {
        assert!(memory.hear(bent(&layout, "printer", seed)).is_empty());
        assert_eq!(memory.odd(), Some(printer));
    }
    // The others keep what parts them, and nothing is said of it. Nothing is
    // said to be together meanwhile: it might have told two of them apart.
    let found = memory.found().clone();
    assert!(!found.misfit && found.fit.holds, "{found:?}");
    assert!((6..=8).contains(&right(&base, &found.fit)));
    assert_eq!(found.fit.verdict(printer, edge), Verdict::Unseen);
    let alfa = layout.device("alfa");
    assert_eq!(found.fit.verdict(alfa, edge), Verdict::Apart);
    assert!(found.fit.all(alfa, Verdict::Together).is_empty());
    assert_eq!(points::of(&found.fit, Some(edge)).len(), 2);
    // Rounds that were kept with its times in them are read the same way.
    let rounds: Vec<Round> = (0..3).map(|seed| bent(&layout, "printer", seed)).collect();
    let kept = serde_json::json!({ "rounds": rounds });
    let mut kept: Memory = serde_json::from_value(kept).unwrap();
    let found = kept.found().clone();
    assert_eq!((found.odd, found.misfit), (Some(printer), false));
    assert!((6..=8).contains(&right(&base, &found.fit)));
    // Once it answers as the others do, three rounds place it.
    assert!(hear(&mut memory, &layout, 4, 6).is_empty());
    assert_eq!(memory.odd(), None);
    let found = memory.found();
    let said = found.fit.verdict(printer, layout.device("alfa"));
    assert_eq!(said, Verdict::Apart);
    assert!(right(&layout, &found.fit) >= 9);
}

/// `memory` after `rounds` more rounds of `layout`, ten minutes apart, and
/// what they said that moved.
fn hear(memory: &mut Memory, layout: &Layout, from: u64, rounds: u64) -> Vec<String> {
    let mut out = Vec::new();
    for seed in from..from + rounds {
        for one in memory.hear(layout.growths(seed, 1_000 + 600 * seed)) {
            let device = layout.devices.iter();
            let mut device = device.filter(|d| layout.device(d.name) == one.device);
            out.push(device.next().unwrap().name.to_string());
        }
    }
    out
}

#[test]
fn a_cable_that_moves_is_told_once_after_three_new_rounds() {
    let layout = Layout::two_switches();
    let mut memory = Memory::default();
    assert!(hear(&mut memory, &layout, 0, 6).is_empty());
    assert_eq!(memory.rounds(), ROUNDS_KEPT);
    let moved = layout.moved("gama", "hall");
    assert!(hear(&mut memory, &moved, 6, 1).is_empty());
    let (doubted, rounds) = memory.doubted();
    let gama = std::collections::BTreeSet::from([moved.device("gama")]);
    assert_eq!((doubted, rounds), (&gama, 1));
    assert!(hear(&mut memory, &moved, 7, 1).is_empty());
    assert_eq!(hear(&mut memory, &moved, 8, 1), ["gama"]);
    assert!(!memory.doubts());
    let gone = &memory.moves()[0];
    assert!(gone.from.contains(&moved.device("alfa")), "{gone:?}");
    assert!(hear(&mut memory, &moved, 9, 6).is_empty(), "told again");
    assert_eq!(memory.moves().len(), 1);
    let since = memory.since(moved.device("gama"), moved.device("alfa"));
    assert_eq!(since, Some(1_000 + 600 * 8));
    // What is kept says the same once it is read again.
    let kept = serde_json::to_string(&memory).unwrap();
    let mut read: Memory = serde_json::from_str(&kept).unwrap();
    assert_eq!(read.found(), memory.found());
}

#[test]
fn what_becomes_sure_after_a_move_was_told_is_no_second_move() {
    let layout = Layout::two_switches();
    let mut memory = Memory::default();
    assert!(hear(&mut memory, &layout, 0, 6).is_empty());
    let moved = layout.moved("gama", "hall");
    let (gama, edge) = (moved.device("gama"), moved.device("edge"));
    // The router answers nothing while the cable is moved: where the machine
    // left is sure at once, and that it is with the router only later.
    let mut told = Vec::new();
    for seed in 6..9 {
        let mut round = moved.growths(seed, 1_000 + 600 * seed);
        round.growths.retain(|one| one.to != edge);
        told.extend(memory.hear(round));
    }
    let [one] = told.as_slice() else {
        panic!("{told:?}")
    };
    assert_eq!(one.device, gama);
    assert!(one.from.contains(&moved.device("alfa")) && !one.to.contains(&edge));
    assert!(hear(&mut memory, &moved, 9, 9).is_empty(), "told again");
    // It is the same move, and is written into it.
    let [kept] = memory.moves() else {
        panic!("{:?}", memory.moves())
    };
    assert!(kept.device == gama && kept.to.contains(&edge), "{kept:?}");
}

#[test]
fn a_device_that_answers_as_if_half_way_hides_no_switch() {
    let mut layout = Layout::two_switches().with("printer", "hall");
    layout.places = vec![("hall", None), ("rack", Some(("hall", 36.0)))];
    let [printer, desk, edge] = ["printer", "desk", "edge"].map(|name| layout.device(name));
    let mut dice = fastrand::Rng::with_seed(21);
    for _ in 0..8 {
        let mut readings = layout.readings(&mut dice, 24);
        // It answers the desk later the larger the echo, by half of what is
        // between the two switches: the one edge is read as two, and neither
        // is sure alone.
        let own = |one: &&mut Reading| (one.from, one.to) == (desk, printer);
        for one in readings.iter_mut().filter(own) {
            one.us += 18.0;
            one.replicas.iter_mut().for_each(|drawn| *drawn += 18.0);
        }
        let fit = fit(&readings);
        assert!(fit.holds, "{fit:?}");
        for name in RACK {
            let machine = layout.device(name);
            assert_eq!(fit.verdict(machine, desk), Verdict::Apart, "{name}");
            assert_eq!(fit.verdict(machine, edge), Verdict::Apart, "{name}");
            assert_ne!(fit.verdict(machine, printer), Verdict::Together);
        }
        assert_ne!(fit.verdict(printer, edge), Verdict::Together);
        // The switch is still drawn, apart from the router.
        let points = points::of(&fit, Some(edge));
        assert!(points.len() == 2 && points[1].beyond, "{points:?}");
        assert!(RACK.iter().all(|name| {
            let machine = layout.device(name);
            points[1].joined.contains(&machine) || points[1].near.contains(&machine)
        }));
    }
}

#[test]
fn a_computer_turned_off_takes_nothing_with_it_and_moves_nothing() {
    let layout = Layout::two_switches();
    let mut memory = Memory::default();
    hear(&mut memory, &layout, 0, 6);
    let edge = layout.device("edge");
    let apart = |memory: &mut Memory| memory.found().fit.verdict(edge, layout.device("alfa"));
    assert_eq!(apart(&mut memory), Verdict::Apart);
    // Only the desk could part the router from the machines.
    let off = layout.clone().without("desk");
    assert!(hear(&mut memory, &off, 6, 8).is_empty());
    assert_eq!(apart(&mut memory), Verdict::Apart);
    // Of something new only the desk could say on which side it is: it is not
    // placed, nothing else is lost by it, and nothing is said to have moved.
    let more = off.with("printer", "hall");
    assert!(hear(&mut memory, &more, 14, 4).is_empty());
    let printer = more.device("printer");
    let said = memory.found().fit.verdict(printer, more.device("alfa"));
    assert!(
        matches!(said, Verdict::Unsure | Verdict::Unseen),
        "{said:?}"
    );
    assert_eq!(apart(&mut memory), Verdict::Apart);
    // The desk is back, and tells.
    let back = layout.with("printer", "hall");
    assert!(hear(&mut memory, &back, 18, 3).is_empty());
    let said = memory.found().fit.verdict(printer, back.device("alfa"));
    assert_eq!(said, Verdict::Apart);
}

#[test]
fn what_more_senders_see_did_not_move() {
    let layout = Layout::two_switches();
    let mut memory = Memory::default();
    hear(&mut memory, &layout.clone().without("desk"), 0, 6);
    // The desk is turned on, and parts what looked like one point.
    assert!(hear(&mut memory, &layout, 6, 6).is_empty());
    assert!(right(&layout, &memory.found().fit) > 5);
}

#[test]
fn a_round_without_a_growth_is_none() {
    let mut memory = Memory::default();
    assert!(memory.hear(Round::default()).is_empty());
    assert_eq!((memory.rounds(), memory.doubts()), (0, false));
    assert!(memory.found().fit.devices.is_empty() && !memory.found().misfit);
}

#[test]
fn the_points_hang_from_the_side_of_the_router() {
    let layout = Layout::two_switches()
        .with("printer", "hall")
        .with("tv", "hall");
    let mut dice = fastrand::Rng::with_seed(8);
    let fit = fit(&layout.readings(&mut dice, 6));
    let points = points::of(&fit, Some(layout.device("edge")));
    let [first, second] = points.as_slice() else {
        panic!("{points:?}")
    };
    assert_eq!((first.up, first.beyond), (None, false));
    assert_eq!((second.up, second.beyond), (Some(0), true));
    assert!(first.joined.contains(&layout.device("printer")));
    let mut rack: Vec<MacAddr> = RACK.map(|name| layout.device(name)).to_vec();
    rack.sort_unstable();
    assert_eq!(second.joined, rack);
    // Without a router to start from, no point is said to be a switch.
    let points = points::of(&fit, None);
    assert!(points.len() == 2 && points.iter().all(|one| !one.beyond));
}

#[test]
fn a_round_like_the_others_does_not_disagree() {
    let layout = Layout::two_switches();
    let mut dice = fastrand::Rng::with_seed(12);
    let known = fit(&layout.readings(&mut dice, 6));
    let again = (0..100).filter(|_| disagrees(&known, &layout.readings(&mut dice, 1)).is_some());
    assert!(again.count() <= 5);
    let moved = layout.moved("beta", "hall");
    let seen = (0..100).filter(|_| disagrees(&known, &moved.readings(&mut dice, 1)).is_some());
    assert!(seen.count() >= 95);
}

#[test]
fn a_cable_is_only_likely_and_between_the_two_nothing_is_said() {
    assert_eq!(likely(&[0.0, 40.0, 154.0]), Some(Likely::Cable));
    assert_eq!(likely(&[960.0, 1238.0, 3200.0]), Some(Likely::Air));
    assert_eq!(likely(&[480.0, 700.0, 1800.0]), None);
    assert_eq!(likely(&[]), None);
}

#[test]
fn a_report_is_bounded_and_says_what_a_network_can_hold() {
    let layout = Layout::two_switches();
    let mut look = Look {
        seat: Some(layout.seat("alfa")),
        neighbours: layout.neighbours("alfa"),
    };
    let valid = |look: &Look, bursts: Vec<Burst>| {
        let report = NetworkReport {
            look: Some(look.clone()),
            result: Some(TurnResult {
                bursts,
                ..TurnResult::default()
            }),
        };
        let kept = serde_json::to_string(&report).unwrap();
        assert_eq!(
            serde_json::from_str::<NetworkReport>(&kept).unwrap(),
            report
        );
        report.validate()
    };
    let burst = layout.burst("alfa", "beta", 1);
    assert_eq!(valid(&look, vec![burst.clone()]), Ok(()));
    assert!(valid(&look, vec![burst.clone(); 33]).is_err());
    let mut wild = burst;
    wild.sizes.reverse();
    assert!(valid(&look, vec![wild]).is_err());
    look.seat.as_mut().unwrap().gateway = [198, 51, 100, 1].into();
    assert!(valid(&look, Vec::new()).is_err());
    look.seat = None;
    look.neighbours = vec![look.neighbours[0]; NEIGHBOURS_MAX + 1];
    assert!(valid(&look, Vec::new()).is_err());
}
