use super::*;
use paapeos_core::model::WorkloadRef;
use paapeos_core::presentation::i18n::{I18n, Lang};

const GB: u64 = 1024 * 1024 * 1024;
/// Ten minutes into a quarter of an hour.
const NOW: u64 = 1_798_150_600 / 900 * 900 + 600;

fn with<R>(lang: Lang, run: impl FnOnce(&Texts) -> R) -> R {
    let i18n = I18n::load().unwrap();
    run(&Texts {
        i18n: &i18n,
        lang,
        site: "site",
        adapters: &[],
        caller: None,
        asker: &paapeos_core::people::NOBODY,
    })
}

fn machine_of(name: &str, [processor, memory, disk]: [u64; 3]) -> Machine {
    #[allow(clippy::cast_precision_loss)]
    let percent = |value: u64| Some(value as f64);
    Machine {
        name: name.into(),
        instance: "192.0.2.10:9100".into(),
        up: true,
        cpu_percent: percent(processor),
        memory_percent: percent(memory),
        memory_total_bytes: Some(16 * GB),
        root_avail_bytes: Some((100 - disk) * GB),
        root_size_bytes: Some(100 * GB),
    }
}

/// The day with one machine past the limit of its memory.
fn machines() -> Vec<Machine> {
    vec![
        machine_of("alfa", [38, 61, 44]),
        machine_of("beta", [22, 47, 71]),
        machine_of("gama", [57, 94, 63]),
        machine_of("delta", [71, 52, 35]),
        machine_of("eco", [12, 33, 58]),
    ]
}

fn silent(name: &str) -> Machine {
    Machine {
        up: false,
        ..machine_of(name, [50, 50, 50])
    }
}

/// The value, the sentence and the note of a screen.
fn said(blocks: &[Block]) -> (String, String, String) {
    let found = blocks.iter().find_map(|block| match block {
        Block::Hero {
            eyebrow,
            headline,
            facts,
            ..
        } => {
            let value = facts
                .first()
                .map_or_else(String::new, |fact| format!("{} {}", fact.value, fact.label));
            Some((value.trim().to_string(), headline.clone(), eyebrow.clone()))
        }
        _ => None,
    });
    found.expect("an answer")
}

fn figure_of(blocks: &[Block]) -> (&str, &Figure) {
    match &blocks[0] {
        Block::Figure { summary, figure } => (summary, figure),
        other => panic!("{other:?}"),
    }
}

fn is(value: &str, sentence: &str, note: &str) -> (String, String, String) {
    (value.into(), sentence.into(), note.into())
}

#[test]
fn the_answer_says_what_is_worst() {
    let read = |machines: Vec<Machine>| {
        with(Lang::Pt, |tx| {
            let blocks = overview(tx, &machines, &Kept::default());
            (figure_of(&blocks).0.to_string(), said(&blocks))
        })
    };
    let (summary, answer) = read(machines());
    assert_eq!(summary, "1 de 5 máquinas fora do normal: gama.");
    assert_eq!(
        answer,
        is("94 %", "gama: memória acima do limite", "O limite é 85%.")
    );
    let mut calm = machines();
    calm[2] = machine_of("gama", [41, 62, 63]);
    let (summary, answer) = read(calm.clone());
    assert_eq!(summary, "5 máquinas dentro do limite.");
    assert_eq!(
        answer,
        is("5 máquinas medidas", "Dentro do limite", "Todas respondem.")
    );
    calm.truncate(1);
    assert_eq!(
        read(calm).1,
        is(
            "1 máquina medida",
            "Dentro do limite",
            "A máquina responde."
        )
    );
    // One that stopped comes before one past its limit.
    let mut down = machines();
    down[3] = silent("delta");
    let (summary, answer) = read(down.clone());
    assert_eq!(summary, "2 de 5 máquinas fora do normal: gama, delta.");
    assert_eq!(
        answer,
        is("1 parada", "delta não responde", "As outras 4 respondem.")
    );
    down[4] = silent("eco");
    assert_eq!(
        read(down).1,
        is(
            "2 paradas",
            "delta e mais 1 não respondem",
            "As outras 3 respondem."
        )
    );
    // Asked, and nothing read yet: never a zero, never in order.
    let mut waiting = machine_of("alfa", [0, 0, 0]);
    (waiting.cpu_percent, waiting.memory_percent) = (None, Some(f64::NAN));
    waiting.root_size_bytes = None;
    assert_eq!(
        read(vec![waiting]).1,
        is("1 sem leitura", "alfa não informa leituras", "Sem leitura.")
    );
    let (summary, answer) = read(Vec::new());
    assert_eq!(summary, "Nenhuma máquina");
    assert_eq!(answer.1, "Nenhuma máquina");
}

#[test]
fn a_thing_a_machine_with_its_limits_and_its_place() {
    let mut machines = machines();
    machines[3] = silent("delta");
    let blocks = with(Lang::Pt, |tx| overview(tx, &machines, &Kept::default()));
    let Figure::Gauges { measures, things } = figure_of(&blocks).1 else {
        panic!("{blocks:?}");
    };
    assert_eq!(measures, &["Processador", "Memória", "Disco"]);
    let states: Vec<_> = things.iter().map(|thing| thing.state).collect();
    let (over, down) = (Some(Health::Degraded), Some(Health::Down));
    assert_eq!(states, [None, None, over, down, None]);
    let gama: Vec<_> = things[2].values.iter().flatten().collect();
    let gama: Vec<_> = gama.iter().map(|one| (one.percent, one.limit)).collect();
    let limits = [(57.0, Some(90.0)), (94.0, Some(85.0)), (63.0, Some(90.0))];
    assert_eq!(gama, limits);
    // What it said before it stopped is not what it says.
    assert_eq!(things[3].values, [None, None, None]);
    assert_eq!(things[2].target, Some(leads(&machines[2])));
}

/// A day whose last `over` quarters of an hour are at 94 and the rest at 60.
fn day(over: usize) -> Day {
    let slots = (0..96).map(|at| Some(if at >= 96 - over { 94.0 } else { 60.0 }));
    Day([Vec::new(), slots.collect(), Vec::new()])
}

#[test]
fn what_is_kept_says_since_when_and_where_it_usually_is() {
    let kept = |day: Day| Kept {
        days: HashMap::from([("gama".to_string(), day)]),
        now: NOW,
    };
    let note = |machines: &[Machine], day: Day| {
        with(Lang::Pt, |tx| said(&overview(tx, machines, &kept(day))).2)
    };
    let machines = machines();
    // The quarter that runs, and two before it.
    assert_eq!(
        note(&machines, day(3)),
        "O limite é 85%. Acima dele há 40 min."
    );
    assert_eq!(
        note(&machines, day(9)),
        "O limite é 85%. Acima dele há 2 h."
    );
    // On a server that just began, or since before the day: not known.
    let mut new = day(3);
    new.0[MEMORY][..93].fill(None);
    assert_eq!(note(&machines, new.clone()), "O limite é 85%.");
    assert!(!new.enough(MEMORY), "three readings are no day");
    assert_eq!(note(&machines, day(96)), "O limite é 85%.");
    let mut stopped = machines.clone();
    stopped[2] = silent("gama");
    let mut silence = day(0);
    silence.0[MEMORY][90..].fill(None);
    assert_eq!(note(&stopped, silence), "Sem leitura há 85 min.");

    let blocks = with(Lang::En, |tx| overview(tx, &machines, &kept(day(3))));
    let Block::Table { columns, rows, .. } = &blocks[2] else {
        panic!("{blocks:?}");
    };
    assert_eq!(columns.len(), rows[0].len());
    let Cell::Meter {
        percent,
        label,
        limit,
        usual,
    } = &rows[2][3]
    else {
        panic!("{:?}", rows[2]);
    };
    assert_eq!((*percent, *limit), (94.0, Some(85.0)));
    assert_eq!(label, "Memory 94%, limit 85%");
    assert_eq!(*usual, Some([60.0, 60.0]));
    let Cell::Trend { points, .. } = &rows[2][5] else {
        panic!("{:?}", rows[2]);
    };
    assert_eq!((points.len(), points[95]), (96, Some(0.94)));
    // Without a day of its own, a machine has no line and no usual place.
    assert_eq!(rows[0][5], Cell::Empty);
    assert!(matches!(&rows[0][3], Cell::Meter { usual: None, .. }));
    assert_eq!(rows[2].last(), Some(&Cell::text("94%")));
    // On a new server there is no column for it.
    let new = with(Lang::En, |tx| overview(tx, &machines, &Kept::default()));
    let Block::Table { columns: fewer, .. } = &new[2] else {
        panic!("{new:?}");
    };
    assert_eq!(fewer.len() + 1, columns.len());
}

fn memory(of: &[(&str, f64)]) -> Section<Vec<WorkloadMemory>> {
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_precision_loss,
        clippy::cast_sign_loss
    )]
    let bytes = |size: f64| (size * GB as f64) as u64;
    let held = of.iter().map(|(name, size)| WorkloadMemory {
        machine: "gama".into(),
        workload: WorkloadRef::new("cluster", "apps", *name),
        bytes: bytes(*size),
        cpu_millis: None,
    });
    let mut held: Vec<_> = held.collect();
    held.push(WorkloadMemory {
        machine: "alfa".into(),
        workload: WorkloadRef::new("cluster", "apps", "elsewhere"),
        bytes: GB,
        cpu_millis: None,
    });
    Section::Ready(held)
}

const SERVICES: [(&str, f64); 8] = [
    ("agenda", 0.5),
    ("banco", 3.1),
    ("cofre", 1.1),
    ("copias", 0.7),
    ("fotos", 2.2),
    ("indexador", 5.9),
    ("nomes", 0.6),
    ("painel", 0.9),
];

fn workload(name: &str, ready: u64) -> Workload {
    Workload {
        source: "cluster".into(),
        scope: "apps".into(),
        name: name.into(),
        kind: WorkloadKind::Service,
        ready,
        desired: 1,
        verbs: vec![WorkloadVerb::Diagnose, WorkloadVerb::Restart],
        rollout: None,
    }
}

fn screen_of(
    machine_is: &Machine,
    memory: &Section<Vec<WorkloadMemory>>,
    (day, month): (&Day, &[Option<f32>]),
    measure: Option<&str>,
) -> Screen {
    let workloads = [workload("indexador", 1), workload("fotos", 0)];
    let one = One {
        machine: machine_is,
        day,
        month,
        memory,
        workloads: &workloads,
        now: NOW,
    };
    with(Lang::Pt, |tx| {
        machine(tx, &one, measure, &|workload| workload.name == "indexador")
    })
}

#[test]
fn a_machine_is_told_by_what_fills_its_memory() {
    let gama = &machines()[2];
    let screen = screen_of(gama, &memory(&SERVICES), (&day(3), &[]), None);
    assert_eq!(screen.title, "gama");
    let (summary, figure) = figure_of(&screen.blocks);
    assert_eq!(summary, "Memória em 94%, limite 85%. 8 serviços.");
    assert_eq!(
        said(&screen.blocks),
        is(
            "94 %",
            "Memória acima do limite",
            "indexador usa 5,9 GB de 16 GB."
        )
    );
    let Figure::Load {
        before,
        parts,
        others,
        ..
    } = figure
    else {
        panic!("{figure:?}");
    };
    assert_eq!(*before, Some(60.0));
    let first: Vec<_> = parts[..3]
        .iter()
        .map(|part| (&*part.name, part.state))
        .collect();
    // The largest is what fills it; one that stopped says so; the next is quiet.
    assert_eq!(
        first,
        [
            ("indexador", Some(Health::Degraded)),
            ("banco", None),
            ("fotos", Some(Health::Down))
        ]
    );
    assert_eq!(parts.len(), 8, "another machine's are not here");
    assert!((parts[0].share - 5.9 / 16.0).abs() < 0.001);
    let ids: Vec<_> = others.iter().map(|one| (&*one.id, one.percent)).collect();
    assert_eq!(
        ids,
        [
            ("memory", Some(94.0)),
            ("processor", Some(57.0)),
            ("disk", Some(63.0))
        ]
    );
    // The three largest are rows, in their order, and one may be restarted.
    let Block::Cards { cards, .. } = &screen.blocks[2] else {
        panic!("{:?}", screen.blocks);
    };
    assert_eq!(cards.len(), 3);
    for (card, part) in cards.iter().zip(parts) {
        assert_eq!((&card.title, &card.value), (&part.name, &part.value));
    }
    assert_eq!(
        cards[0].lines,
        ["5,9 GB de 16 GB de memória. Reiniciar deixa indexador fora do ar até voltar a responder."]
    );
    let restart = cards[0].command.as_ref().expect("a restart");
    assert_eq!(restart.label, "Reiniciar indexador");
    assert_eq!(restart.command.action_id(), Some("restart_workload"));
    assert!(cards[1..].iter().all(|card| card.command.is_none()));

    // In order, no part is told apart for its size.
    let calm = machine_of("gama", [41, 62, 63]);
    let screen = screen_of(&calm, &memory(&SERVICES[5..6]), (&day(0), &[]), None);
    assert_eq!(said(&screen.blocks).2, "9,9 GB de 16 GB. Limite 85%.");
    let Figure::Load { parts, .. } = figure_of(&screen.blocks).1 else {
        panic!();
    };
    assert_eq!(parts[0].state, None);
}

#[test]
fn the_largest_consumers_of_memory_and_processor_are_named() {
    let cpu = |of: &[(&str, u64)]| {
        let held: Vec<WorkloadMemory> = of
            .iter()
            .map(|(name, millis)| WorkloadMemory {
                machine: "gama".into(),
                workload: WorkloadRef::new("cluster", "apps", *name),
                bytes: GB,
                cpu_millis: Some(*millis),
            })
            .collect();
        let gama = &machines()[2];
        let screen = screen_of(gama, &Section::Ready(held), (&day(3), &[]), None);
        let blocks: Vec<_> = screen
            .blocks
            .iter()
            .filter_map(|block| match block {
                Block::Cards { title, cards, .. } => Some((title.as_str(), cards)),
                _ => None,
            })
            .collect();
        let processor = blocks
            .iter()
            .find(|(title, _)| *title == "Processador")
            .expect("the processor list");
        let names: Vec<_> = processor.1.iter().map(|card| card.title.as_str()).collect();
        assert_eq!(names, ["pico", "meio", "pouco"]);
        assert_eq!(processor.1[0].value.as_deref(), Some("1,5 CPU"));
    };
    cpu(&[("pouco", 250), ("meio", 800), ("pico", 1500), ("outro", 50)]);
}

#[test]
fn past_twelve_the_rest_is_one_part_that_leads_nowhere() {
    let names: Vec<String> = (0..20).map(|at| format!("s{at:02}")).collect();
    let many: Vec<(&str, f64)> = names.iter().map(|name| (&**name, 0.5)).collect();
    let screen = screen_of(&machines()[2], &memory(&many), (&day(3), &[]), None);
    let Figure::Load { parts, .. } = figure_of(&screen.blocks).1 else {
        panic!();
    };
    assert_eq!(parts.len(), PARTS_MAX);
    let rest = parts.last().unwrap();
    assert_eq!((&*rest.name, &rest.target), ("outros", &None));
    assert!((rest.share - 9.0 * 0.5 / 16.0).abs() < 0.001);
}

#[test]
fn another_measure_shows_how_it_went() {
    let gama = &machines()[2];
    let month: Vec<Option<f32>> = (0..32u8).map(|at| Some(32.0 + f32::from(at))).collect();
    let none = Section::NotConfigured;
    let of = |machine: &Machine, day: &Day, measure| {
        screen_of(machine, &none, (day, &month), Some(measure)).blocks
    };
    let disk = of(gama, &day(0), "disk");
    assert_eq!(
        said(&disk),
        is(
            "63 %",
            "Disco dentro do limite",
            "Cheio em 37 dias, neste ritmo."
        )
    );
    let Figure::Load { history, parts, .. } = figure_of(&disk).1 else {
        panic!();
    };
    let history = history.as_ref().expect("a month");
    assert_eq!((history.every, history.full_in), (86_400, Some(37)));
    assert!(parts.is_empty());
    // Nothing kept: whole with the present reading.
    let processor = of(gama, &Day::default(), "processor");
    assert_eq!(said(&processor).2, "Limite 90%.");
    assert!(matches!(
        figure_of(&processor).1,
        Figure::Load { history: None, before: None, percent: Some(value), .. } if *value == 57.0
    ));
    // A measure nobody offers is the memory.
    assert_eq!(said(&of(gama, &day(3), "nonsense")).0, "94 %");
    // One that stopped has its last sentence, and no present number.
    let down = of(&silent("gama"), &day(0), "memory");
    assert_eq!(said(&down), is("", "gama não responde", "Sem leitura."));
    assert!(matches!(
        figure_of(&down).1,
        Figure::Load {
            percent: None,
            history: None,
            before: None,
            ..
        }
    ));
}

#[test]
fn no_word_is_missing_in_any_language() {
    for lang in Lang::ALL {
        let texts = with(lang, |tx| {
            let machines = machines();
            let mut blocks = overview(tx, &machines, &Kept::default());
            blocks.extend(not_found(tx, "x").blocks);
            serde_json::to_string(&blocks).unwrap()
        });
        assert!(!texts.contains("\"figure."), "{lang:?}: {texts}");
        assert!(!texts.contains("{name}") && !texts.contains("{limit}"));
    }
}

/// A machine that the monitor, the cluster and the pool all name is one, and
/// one that only its agent names is there without measures.
#[test]
fn a_machine_that_several_sources_name_is_there_once() {
    let agent = |name: &str| AgentState {
        name: name.into(),
        connectivity: Connectivity::Online,
    };
    let agents = [agent("ECO"), agent("workshop")];
    let known = gather(&machines(), &[], &agents, &Kept::default());
    let names: Vec<&str> = known.iter().map(|one| one.name.as_str()).collect();
    assert_eq!(names, ["alfa", "beta", "gama", "delta", "eco", "workshop"]);
    assert_eq!(known[4].agent, Some(Connectivity::Online));
    assert!(known[4].values().iter().all(Option::is_some));
    let state = known[5].state();
    assert_eq!((state.health, state.unmeasured), (Health::Up, true));
    assert_eq!(known[5].values(), [None; 3]);
    // Only what was measured is counted as measured.
    let calm: Vec<Known> = known.into_iter().filter(|one| one.name != "gama").collect();
    let answer = with(Lang::Pt, |tx| {
        said(&overview_known(tx, &calm, &Kept::default()))
    });
    assert_eq!(
        answer,
        is(
            "4 máquinas medidas",
            "Dentro do limite",
            "1 no ar, sem medidas."
        )
    );
}
