//! The detector against an invented network whose machines beat as agents do.

use super::*;
use crate::events::Bus;
use paapeos_core::detect::invented::Layout;
use paapeos_core::detect::report::{Announced, Answer, Burst, Kind, Medium, Neighbour};
use paapeos_core::detect::MacAddr;
use paapeos_core::ports::{EventLog, ManualClock};
use paapeos_store::MemoryStore;
use std::net::Ipv4Addr;

/// The machines of the invented network that run an agent.
const AGENTS: [&str; 5] = ["desk", "alfa", "beta", "gama", "vault"];

struct Lab {
    detector: Detector,
    store: Arc<MemoryStore>,
    clock: Arc<ManualClock>,
    layout: Layout,
    /// A device that is in the tables and answers nothing.
    gone: Option<&'static str>,
    /// A device that answers two of the machines in a way of its own.
    odd: Option<&'static str>,
    /// What every machine has in its table besides the devices.
    strangers: Vec<Neighbour>,
    /// Whom the last round timed.
    asked: Vec<Ipv4Addr>,
    echoes: usize,
}

impl Lab {
    async fn new(layout: Layout) -> Lab {
        let store = Arc::new(MemoryStore::default());
        let clock = Arc::new(ManualClock::new(1_000_000));
        let bus = Bus::new(store.clone(), clock.clone(), 100, 8).await;
        let detector = Detector::new(store.clone(), clock.clone());
        let detector = detector.with_events(Arc::new(bus.unwrap()));
        detector.set_rules(on()).await.unwrap();
        Lab {
            detector,
            store,
            clock,
            layout,
            gone: None,
            odd: None,
            strangers: Vec::new(),
            asked: Vec::new(),
            echoes: 0,
        }
    }

    fn agents(&self) -> Vec<(u64, &'static str)> {
        let all = self.layout.devices.iter().map(|one| one.name);
        let all = all.filter(|name| AGENTS.contains(name));
        all.map(|name| {
            let id = AGENTS.iter().position(|one| *one == name).unwrap();
            (id as u64, name)
        })
        .collect()
    }

    fn look(&self, name: &str) -> NetworkReport {
        let mut neighbours = self.layout.neighbours(name);
        neighbours.extend(&self.strangers);
        NetworkReport {
            look: Some(Look {
                seat: Some(self.layout.seat(name)),
                neighbours,
            }),
            result: None,
        }
    }

    /// Every agent beats once, and does the turn it is given; ten seconds go
    /// by.
    async fn beat(&mut self) {
        self.clock.advance(10);
        for (id, name) in self.agents() {
            let caller = Caller {
                watcher: Watcher::Machine(id),
                name: Some(name),
                able: true,
            };
            let turn = self.detector.hear(&caller, Some(self.look(name))).await;
            let Some(turn) = turn else { continue };
            let seed = self.clock.now_unix();
            if turn.decks > 0 {
                self.asked.clone_from(&turn.targets);
            }
            // Later the larger the echo, as no place on a tree would make it.
            let later: u32 = match name {
                "alfa" => 60,
                "gama" => 45,
                _ => 0,
            };
            let times = turn.targets.iter().filter_map(|at| self.layout.at(*at));
            let bursts: Vec<_> = times
                .map(|to| {
                    let mut burst = self.layout.burst(name, to, seed);
                    if self.gone == Some(to) {
                        burst = Burst {
                            address: burst.address,
                            ..Burst::default()
                        };
                    }
                    if self.odd == Some(to) {
                        for (size, times) in burst.sizes.iter().zip(&mut burst.times) {
                            // In tenths of a microsecond, for 1400 bytes.
                            let more = later * u32::from(*size) / 140;
                            times.iter_mut().for_each(|one| *one += more);
                        }
                    }
                    if turn.decks == 0 && burst.answer == Answer::Timed {
                        burst.answer = Answer::Heard;
                        burst.sizes.truncate(1);
                        burst.times.truncate(1);
                    }
                    burst
                })
                .collect();
            self.echoes += bursts.iter().flat_map(|one| &one.times).flatten().count();
            let announced = if turn.names {
                vec![(self.layout.address("printer"), printer())]
            } else {
                Vec::new()
            };
            let result = TurnResult {
                id: turn.id,
                bursts,
                announced,
                failed: None,
            };
            let report = NetworkReport {
                look: None,
                result: Some(result),
            };
            self.detector.hear(&caller, Some(report)).await;
        }
    }

    async fn minutes(&mut self, minutes: usize) {
        for _ in 0..minutes * 6 {
            self.beat().await;
        }
    }

    async fn network(&self) -> SeenNetwork {
        let mut detected = self.detector.detected().await;
        assert!(detected.on && detected.networks.len() == 1, "{detected:?}");
        detected.networks.remove(0)
    }

    async fn device(&self, name: &str) -> SeenDevice {
        let address = self.layout.address(name);
        let devices = self.network().await.devices;
        let mut devices = devices.into_iter().filter(|one| one.address == address);
        devices.next().unwrap_or_else(|| panic!("no {name}"))
    }

    async fn told(&self) -> Vec<EventKind> {
        let page = self.store.read(0, 100).await.unwrap();
        page.events.into_iter().map(|event| event.kind).collect()
    }
}

fn on() -> Rules {
    Rules {
        on: true,
        also: Vec::new(),
    }
}

fn printer() -> Announced {
    Announced {
        name: Some("Upstairs".into()),
        kinds: vec![Kind::Printer],
    }
}

#[tokio::test]
async fn a_network_is_known_after_three_rounds_with_nothing_declared() {
    let mut lab = Lab::new(Layout::two_switches().with("printer", "hall")).await;
    lab.minutes(12).await;
    // Two rounds: who is there, and not where.
    let printer = lab.device("printer").await;
    assert_eq!(printer.name.as_deref(), Some("Upstairs"));
    assert_eq!((printer.kind, printer.sure), (Kind::Printer, true));
    assert!(
        matches!(printer.place, Place::Unknown(Why::Rounds(1 | 2))),
        "{printer:?}"
    );
    lab.minutes(30).await;
    let network = lab.network().await;
    assert_eq!(network.prefix, "192.0.2.0/24");
    let [router, rack] = network.points.as_slice() else {
        panic!("{network:?}")
    };
    // On the side of the router it may be its own ports; the other is a
    // switch.
    assert!(!router.switch && rack.switch && rack.up == Some(0));
    let alfa = lab.device("alfa").await;
    let Place::At { point, with, apart } = alfa.place else {
        panic!("{alfa:?}")
    };
    assert_eq!(point, 1);
    assert!(with.contains(&"beta".to_string()), "{with:?}");
    assert!(apart.contains(&"Upstairs".to_string()), "{apart:?}");
    let edge = lab.device("edge").await;
    assert!(edge.gateway && edge.kind == Kind::Router && edge.name.is_none());
    // What a machine says of itself is sure, and of the printer only likely.
    assert!(alfa.told && !lab.device("printer").await.told);
    assert!(lab.told().await.is_empty(), "nothing moved");
}

#[tokio::test]
async fn one_machine_measures_at_a_time_and_a_known_network_is_left_alone() {
    let mut lab = Lab::new(Layout::two_switches()).await;
    // Nobody finishes a turn: whoever asks meanwhile has none.
    let mut holding = Vec::new();
    lab.clock.advance(10);
    for (id, name) in lab.agents() {
        let caller = Caller {
            watcher: Watcher::Machine(id),
            name: Some(name),
            able: true,
        };
        holding.extend(lab.detector.hear(&caller, Some(lab.look(name))).await);
    }
    assert_eq!(holding.len(), 1);
    lab.minutes(120).await;
    lab.echoes = 0;
    lab.minutes(4 * 60).await;
    // Only small echoes, to know who answers: one machine asks each time.
    let looks = 4 * 6 + 1;
    assert!(lab.echoes <= looks * 5 * DECKS_OF_A_LOOK, "{}", lab.echoes);
}

/// No more than this many times come back from a device that is only asked
/// whether it answers. The invented one answers as in a round.
const DECKS_OF_A_LOOK: usize = 50;

#[tokio::test]
async fn a_cable_that_moves_is_told_once() {
    let mut lab = Lab::new(Layout::two_switches()).await;
    lab.minutes(90).await;
    lab.layout = lab.layout.clone().moved("gama", "hall");
    // The next round is hours away; what follows it is not.
    lab.minutes(7 * 60).await;
    let told = lab.told().await;
    let [EventKind::DeviceMoved { device, from, to }] = told.as_slice() else {
        panic!("{told:?}")
    };
    assert_eq!(device, "gama");
    assert!(from.contains(&"alfa".to_string()), "{from:?} {to:?}");
    let network = lab.network().await;
    assert_eq!(network.moves.len(), 1);
    assert_eq!(network.moves[0].device, "gama");
}

#[tokio::test]
async fn a_device_that_stops_answering_is_absent_and_not_forgotten() {
    let mut lab = Lab::new(Layout::two_switches().with("printer", "hall")).await;
    lab.minutes(60).await;
    let there = lab.device("printer").await;
    assert!(there.present && matches!(there.place, Place::At { .. }));
    // It is still in the tables of the machines: that is not presence.
    lab.gone = Some("printer");
    lab.minutes(15).await;
    assert!(lab.device("printer").await.present, "one answer missing");
    lab.minutes(30).await;
    let gone = lab.device("printer").await;
    assert!(!gone.present && gone.answered <= there.answered + 600);
    let beta = lab.device("beta").await;
    let Place::At { apart, .. } = beta.place else {
        panic!("{beta:?}")
    };
    assert!(!apart.contains(&"Upstairs".to_string()), "{apart:?}");
    // Back within the hour, it stands where it stood.
    lab.gone = None;
    lab.minutes(11).await;
    let back = lab.device("printer").await;
    assert!(back.present && matches!(back.place, Place::At { .. }));
}

#[tokio::test]
async fn what_was_measured_outlives_the_server_and_ends_with_the_setting() {
    let mut lab = Lab::new(Layout::two_switches()).await;
    lab.minutes(60).await;
    let known = lab.network().await;
    let again = Detector::new(lab.store.clone(), lab.clock.clone());
    again.load().await.unwrap();
    again.set_rules(on()).await.unwrap();
    let detected = again.detected().await;
    assert_eq!(detected.networks[0].points, known.points);
    assert_eq!(detected.networks[0].measured, known.measured);
    // Turned off, nothing is asked and nothing is left.
    again.set_rules(Rules::default()).await.unwrap();
    assert!(again.detected().await.networks.is_empty());
    assert!(lab.store.keys(PREFIX).await.unwrap().is_empty());
    let caller = Caller {
        watcher: Watcher::Machine(1),
        name: Some("alfa"),
        able: true,
    };
    let turn = again.hear(&caller, Some(lab.look("alfa"))).await;
    assert!(turn.is_none() && again.detected().await.networks.is_empty());
}

#[tokio::test]
async fn only_the_network_of_the_server_is_measured_unless_another_is_named() {
    let lab = Lab::new(Layout::two_switches()).await;
    let caller = Caller {
        watcher: Watcher::Machine(1),
        name: Some("alfa"),
        able: true,
    };
    let elsewhere = |change: fn(&mut Seat)| {
        let mut report = lab.look("alfa");
        change(report.look.as_mut().unwrap().seat.as_mut().unwrap());
        report
    };
    for change in [
        // Reaches the server from another network.
        (|seat| seat.beside_server = false) as fn(&mut Seat),
        // Sees the inside of the computer it runs on.
        |seat| seat.inside = true,
    ] {
        let turn = lab.detector.hear(&caller, Some(elsewhere(change))).await;
        assert!(turn.is_none());
        assert!(lab.detector.detected().await.networks.is_empty());
    }
    let named = Rules {
        on: true,
        also: vec!["192.0.2.0/24".into()],
    };
    lab.detector.set_rules(named).await.unwrap();
    let report = elsewhere(|seat| seat.beside_server = false);
    assert!(lab.detector.hear(&caller, Some(report)).await.is_some());
}

#[tokio::test]
async fn a_machine_that_may_not_measure_is_never_asked() {
    let lab = Lab::new(Layout::two_switches()).await;
    let on_battery = Caller {
        watcher: Watcher::Machine(1),
        name: Some("alfa"),
        able: false,
    };
    let look = Some(lab.look("alfa"));
    assert!(lab.detector.hear(&on_battery, look).await.is_none());
    // Without a cable neither, and it says so of itself.
    let mut report = lab.look("beta");
    let seat = report.look.as_mut().and_then(|look| look.seat.as_mut());
    seat.unwrap().medium = Medium::Air;
    let air = Caller {
        watcher: Watcher::Machine(2),
        name: Some("beta"),
        able: true,
    };
    assert!(lab.detector.hear(&air, Some(report)).await.is_none());
    let beta = lab.device("beta").await;
    assert!(beta.told && beta.medium == Some(Medium::Air) && beta.present);
}

#[tokio::test]
async fn a_turn_that_nobody_answers_goes_to_the_next() {
    let mut lab = Lab::new(Layout::two_switches()).await;
    lab.clock.advance(10);
    let lost = lab.agents()[0];
    let caller = |(id, name): (u64, &'static str)| Caller {
        watcher: Watcher::Machine(id),
        name: Some(name),
        able: true,
    };
    let turn = lab
        .detector
        .hear(&caller(lost), Some(lab.look(lost.1)))
        .await;
    let turn = turn.expect("the first that comes has a turn");
    // What comes late, or of another turn, changes nothing.
    let stale = NetworkReport {
        look: None,
        result: Some(TurnResult {
            id: turn.id + 1,
            ..TurnResult::default()
        }),
    };
    let still = lab.detector.hear(&caller(lost), Some(stale)).await;
    assert_eq!(still, Some(turn.clone()));
    lab.clock.advance(turn.patience() + 1);
    assert!(lab.detector.hear(&caller(lost), None).await.is_none());
    lab.layout = lab.layout.clone().without(lost.1);
    lab.minutes(45).await;
    assert!(lab.network().await.measured.is_some());
}

/// The server's own place, on one of the machines of the network.
struct Own(Layout);

#[paapeos_core::async_trait]
impl Eye for Own {
    async fn look(&self) -> Look {
        Look {
            seat: Some(self.0.seat("vault")),
            neighbours: self.0.neighbours("vault"),
        }
    }

    async fn measure(&self, seat: &Seat, turn: &Turn) -> TurnResult {
        assert_eq!(seat.address, self.0.address("vault"));
        let times = turn.targets.iter().filter_map(|at| self.0.at(*at));
        TurnResult {
            id: turn.id,
            bursts: times.map(|to| self.0.burst("vault", to, turn.id)).collect(),
            ..TurnResult::default()
        }
    }
}

#[tokio::test]
async fn the_server_alone_says_who_is_there_and_never_where() {
    let lab = Lab::new(Layout::two_switches()).await;
    let own = Own(lab.layout.clone());
    for _ in 0..60 {
        lab.clock.advance(120);
        lab.detector.tick(&own, true).await;
    }
    let network = lab.network().await;
    assert_eq!((network.watchers, network.measured), (1, None));
    assert!(network.points.is_empty());
    let beta = lab.device("beta").await;
    assert!(beta.present && beta.place == Place::Unknown(Why::Side));
}

/// An address of the network that no device of it has, and an interface
/// that is nobody's.
fn stranger(address: u8, interface: [u8; 2]) -> Neighbour {
    Neighbour {
        address: Ipv4Addr::new(192, 0, 2, address),
        hardware: MacAddr::new(0, 0, 0, 1, interface[0], interface[1]),
    }
}

#[tokio::test]
async fn one_device_that_answers_as_it_likes_is_not_placed_and_the_others_are() {
    let mut lab = Lab::new(Layout::two_switches().with("printer", "hall")).await;
    lab.odd = Some("printer");
    lab.minutes(45).await;
    let printer = lab.device("printer").await;
    assert!(printer.present, "{printer:?}");
    assert_eq!(printer.place, Place::Unknown(Why::Misfit), "{printer:?}");
    // The switch that was found stays, and the others are apart from what
    // they are apart from. None is said to be with another meanwhile, and
    // nothing is said of the printer.
    let network = lab.network().await;
    assert!(network.points.len() == 2 && network.points[1].switch);
    let alfa = lab.device("alfa").await;
    let Place::Near { point, apart, .. } = alfa.place else {
        panic!("{alfa:?}")
    };
    assert_eq!(point, 1);
    assert!(apart.contains(&"desk".to_string()), "{apart:?}");
    assert!(!apart.contains(&"Upstairs".to_string()), "{apart:?}");
    // Once it answers as the others do, all are placed as before.
    lab.odd = None;
    lab.minutes(8 * 60).await;
    let printer = lab.device("printer").await;
    assert!(matches!(printer.place, Place::At { .. }), "{printer:?}");
    let alfa = lab.device("alfa").await;
    assert!(matches!(alfa.place, Place::At { .. }), "{alfa:?}");
    assert!(lab.told().await.is_empty(), "nothing moved");
}

/// A minute in which every machine has forty addresses in its table that no
/// device has, under interfaces it never saw, all of them before the
/// printer's.
async fn flooded(lab: &mut Lab, minute: u8) {
    lab.strangers = (0..40u8)
        .map(|at| stranger(215 + at, [minute, at]))
        .collect();
    lab.minutes(1).await;
}

#[tokio::test]
async fn addresses_that_nobody_answers_at_fill_no_store_and_take_no_turn() {
    let mut lab = Lab::new(Layout::two_switches().with("printer", "hall")).await;
    lab.minutes(25).await;
    // Somebody fills the tables of the machines while the network is new.
    for minute in 0..40 {
        flooded(&mut lab, minute).await;
    }
    let kept = {
        let networks = lab.detector.networks.lock().await;
        let mut kept = networks.values().map(|one| one.kept().devices.len());
        kept.next().unwrap_or(0)
    };
    assert_eq!(kept, network::DEVICES_KEPT);
    // Every device was timed in the last round, and all of them are placed.
    let printer = lab.layout.address("printer");
    assert!(lab.asked.contains(&printer), "{:?}", lab.asked);
    let network = lab.network().await;
    assert_eq!(network.devices.len(), 7, "{network:?}");
    assert_eq!(network.points.len(), 2);
    assert!(matches!(
        lab.device("printer").await.place,
        Place::At { .. }
    ));
    // A network that is known is not timed again for them: only the small
    // echoes that ask who answers go on.
    lab.echoes = 0;
    for minute in 40..100 {
        flooded(&mut lab, minute).await;
    }
    assert!(lab.echoes < 5_000, "{}", lab.echoes);
}

#[tokio::test]
async fn an_address_is_of_the_device_met_there_last() {
    let mut lab = Lab::new(Layout::two_switches().with("printer", "hall")).await;
    lab.minutes(45).await;
    let address = lab.layout.address("printer");
    let at = |network: &SeenNetwork| {
        let devices = network.devices.iter();
        devices.filter(|one| one.address == address).count()
    };
    assert_eq!(at(&lab.network().await), 1);
    // The printer is taken away, and something else is lent its address:
    // it answers no echo, and the printer is not shown there any more.
    lab.layout = lab.layout.clone().without("printer");
    lab.strangers = vec![Neighbour {
        address,
        hardware: MacAddr::new(0, 0, 0, 1, 0, 1),
    }];
    lab.minutes(2).await;
    assert_eq!(at(&lab.network().await), 0);
}
