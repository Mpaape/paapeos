//! An invented day for the tests: machines alfa, beta, gama, delta and eco,
//! at 22:16 of 24 December 2026, with two things stopped and three that ask
//! for attention; and the same day in order.

use super::app::{App, Msg, Place, Tab};
use crate::Texts;
use paapeos_core::model::{Health, Module};
use paapeos_core::presentation::figure::{
    Deck, Device, DeviceGroup, Extent, Figure, Gauged, History, Job, Lane, Link, Node, Part, Pool,
    Reached, Reading, Role, Running, Span, Stored, Task, Worker,
};
use paapeos_core::presentation::i18n::Lang;
use paapeos_core::presentation::ui::{Block, Cell, Column, Command, Fact, Screen, Target};

/// 2026-12-24 22:16 UTC.
pub const NOW: u64 = 1_798_150_560;
const MB: f64 = 1024.0 * 1024.0;
const TB: u64 = 1024 * 1024 * 1024 * 1024;

/// The prototype's wave: `n` values around `b`.
fn wave(n: u32, b: f64, a: f64, s: f64) -> Vec<Option<f64>> {
    (0..n)
        .map(|i| {
            let i = f64::from(i);
            let at = (i * 0.55 + s).sin() * 0.5
                + (i * 0.21 + s * 2.0).sin() * 0.6
                + (i * 1.7 + s).sin() * 0.25;
            Some((b + a * at).max(0.5))
        })
        .collect()
}

fn hero(value: &str, sentence: &str, note: &str, health: Health) -> Block {
    Block::Hero {
        eyebrow: note.into(),
        headline: sentence.into(),
        health,
        facts: vec![Fact {
            value: value.into(),
            label: String::new(),
        }],
    }
}

fn screen(module: Module, title: &str, blocks: Vec<Block>) -> Screen {
    Screen {
        module,
        title: title.into(),
        blocks,
    }
}

/// Where a machine leads.
pub fn machine(name: &str) -> Target {
    Target::Studio {
        // Any place that opens stands for the machine's own.
        part: match name {
            "gama" => paapeos_core::studio::StudioPart::ALL[1],
            _ => paapeos_core::studio::StudioPart::ALL[0],
        },
    }
}

pub fn gauges(calm: bool) -> Figure {
    let all: [(&str, [f64; 3]); 5] = [
        ("alfa", [38.0, 61.0, 44.0]),
        ("beta", [22.0, 47.0, 71.0]),
        (
            "gama",
            if calm {
                [41.0, 62.0, 63.0]
            } else {
                [57.0, 94.0, 63.0]
            },
        ),
        ("delta", [71.0, 52.0, 35.0]),
        ("eco", [12.0, 33.0, 58.0]),
    ];
    let reading = |(percent, limit): (f64, f64)| {
        Some(Reading {
            percent,
            limit: Some(limit),
        })
    };
    Figure::Gauges {
        measures: vec!["processador".into(), "memória".into(), "disco".into()],
        things: all
            .into_iter()
            .map(|(name, values)| Gauged {
                name: name.into(),
                state: (name == "gama" && !calm).then_some(Health::Degraded),
                target: Some(machine(name)),
                values: values
                    .into_iter()
                    .zip([90.0, 85.0, 90.0])
                    .map(reading)
                    .collect(),
            })
            .collect(),
    }
}

/// The memory of gama over a day, and what fills it.
pub fn load() -> Figure {
    let points = [
        48, 49, 48, 51, 50, 52, 55, 54, 56, 55, 58, 61, 60, 62, 64, 63, 67, 71, 74, 79, 83, 88, 91,
        94,
    ];
    let parts = [
        ("indexador", 5.9),
        ("banco", 3.1),
        ("fotos", 2.2),
        ("cofre", 1.1),
        ("painel", 0.9),
        ("cópias", 0.7),
        ("nomes", 0.6),
        ("agenda", 0.5),
    ];
    Figure::Load {
        measure: "Memória".into(),
        unit: "%".into(),
        percent: Some(94.0),
        limit: Some(85.0),
        before: Some(71.0),
        parts: parts
            .into_iter()
            .map(|(name, size)| Part {
                name: name.into(),
                share: size / 16.0,
                value: Some(format!("{size:.1} GB").replace('.', ",")),
                state: (name == "indexador").then_some(Health::Degraded),
                target: None,
            })
            .collect(),
        history: Some(History {
            every: 3600,
            points: points.into_iter().map(|p| Some(f64::from(p))).collect(),
            full_in: None,
        }),
        others: Vec::new(),
    }
}

pub fn links(calm: bool) -> Figure {
    let node = |id: &str, name: &str, role, state| Node {
        id: id.into(),
        name: name.into(),
        role,
        count: None,
        state,
    };
    let link = |to: &str, rate: f64| Link {
        from: "roteador".into(),
        to: to.into(),
        rate: Some(rate * MB),
        state: None,
    };
    let scaled = |last: f64, mut all: Vec<Option<f64>>| {
        for value in all.iter_mut().flatten() {
            *value *= MB;
        }
        *all.last_mut().unwrap() = Some(last * MB);
        all
    };
    Figure::Links {
        nodes: vec![
            node("internet", "Internet", Role::Outside, None),
            node("roteador", "Roteador", Role::Router, None),
            node("dns1", "DNS 1", Role::Resolver, None),
            node(
                "dns2",
                "DNS 2",
                Role::Resolver,
                (!calm).then_some(Health::Down),
            ),
            node("alfa", "alfa", Role::Machine, None),
            node("gama", "gama", Role::Machine, None),
        ],
        links: vec![link("dns1", 0.1), link("alfa", 32.0), link("gama", 14.0)],
        received: scaled(57.0, wave(72, 38.0, 30.0, 1.2)),
        sent: scaled(6.4, wave(72, 16.0, 15.0, 3.1)),
        disagree: Vec::new(),
    }
}

pub fn store(calm: bool) -> Figure {
    let stored = |all: &[(&str, u64)]| {
        all.iter()
            .map(|(name, tenths)| Stored {
                name: (*name).into(),
                bytes: TB / 10 * tenths,
            })
            .collect()
    };
    let device = |life: f64, worn: bool| Device {
        state: worn.then_some(Health::Degraded),
        life: Some(life),
    };
    Figure::Store {
        pools: vec![
            Pool {
                name: "principal".into(),
                capacity: 29 * TB,
                parts: stored(&[
                    ("Mídia", 124),
                    ("Cópias", 42),
                    ("Arquivos", 31),
                    ("Outros", 12),
                ]),
                limit: Some(85.0),
                before: Some(66.0),
                state: None,
            },
            Pool {
                name: "reserva".into(),
                capacity: 8 * TB,
                parts: stored(&[("Cópias", 33)]),
                limit: Some(85.0),
                before: Some(38.0),
                state: None,
            },
        ],
        devices: vec![
            DeviceGroup {
                machine: "alfa".into(),
                devices: vec![device(0.82, false), device(0.8, false)],
            },
            DeviceGroup {
                machine: "gama".into(),
                devices: vec![
                    device(0.74, false),
                    device(0.12, !calm),
                    device(0.71, false),
                ],
            },
        ],
    }
}

pub fn day(calm: bool) -> Figure {
    let hours = |hours: f64| NOW - (hours * 3600.0) as u64;
    let span = |name: &str, from: f64, to: Option<f64>| Span {
        name: name.into(),
        from: hours(from),
        to: to.map(hours),
        solved: to.is_some(),
        target: None,
    };
    Figure::Day {
        now: NOW,
        since: None,
        program: None,
        slots: wave(96, 14.0, 10.0, 0.4),
        spans: if calm {
            Vec::new()
        } else {
            vec![
                span("Painel", 13.2, Some(12.75)),
                span("Fotos", 11.0 / 3.0, None),
            ]
        },
    }
}

pub fn reach(calm: bool) -> Figure {
    use Extent::{Network, Outside, Server};
    let all = [
        ("página", Outside, true, true),
        ("arquivos", Network, false, true),
        ("cofre", Server, false, true),
        ("painel", if calm { Network } else { Outside }, false, true),
        ("fotos", Network, false, true),
        ("impressora", Network, false, false),
        ("banco", Server, false, true),
        ("acesso remoto", Outside, true, true),
        ("câmera", Network, false, false),
        ("filmes", Network, false, true),
        ("nomes", Network, false, true),
    ];
    Figure::Reach {
        things: all
            .into_iter()
            .map(|(name, reach, declared, measured)| Reached {
                name: name.into(),
                reach,
                within: None,
                declared,
                measured,
                target: None,
            })
            .collect(),
        refused: vec![12, 30],
    }
}

pub fn phase(calm: bool) -> Figure {
    Figure::Phase {
        total: 47,
        behind: if calm { 0 } else { 9 },
        urgent: if calm { 0 } else { 2 },
        job: Some(Job {
            name: "beta".into(),
            steps: ["baixar", "aplicar", "reiniciar", "verificar"]
                .map(String::from)
                .to_vec(),
            at: 2,
            failed: false,
        }),
    }
}

pub fn queue() -> Figure {
    let running = |name: &str, amount| Running {
        name: name.into(),
        amount,
    };
    Figure::Queue {
        capacity: 29.0,
        running: vec![
            running("cópia noturna", 2.5),
            running("conversão", 2.0),
            running("índice", 0.9),
        ],
        waiting: 2,
        done: 5,
        failed: 0,
        providers: vec![
            paapeos_core::presentation::figure::Provider {
                name: "alfa".into(),
                amount: 8.0,
                free: Some(2.6),
                accepting: true,
            },
            paapeos_core::presentation::figure::Provider {
                name: "delta".into(),
                amount: 5.0,
                free: None,
                accepting: false,
            },
        ],
    }
}

pub fn tasks() -> Figure {
    let task = |name: &str, share, value: &str| Task {
        name: name.into(),
        share,
        value: Some(value.into()),
        mark: None,
    };
    Figure::Tasks {
        tasks: vec![
            task("Dormir 7 h", 1.0, "7 h 20"),
            task("Caminhar", 1.0, "6.400 passos"),
            task("Beber água", 0.6, "1,2 de 2 L"),
            task("Inglês", 1.0, "20 min"),
            task("Ler", 0.0, "0 de 15 min"),
        ],
        week: vec![
            Some(vec![1.0, 1.0, 1.0, 1.0, 0.4]),
            Some(vec![1.0, 1.0, 0.5, 1.0, 1.0]),
            Some(vec![1.0, 0.3, 1.0, 0.0, 1.0]),
            Some(vec![1.0, 1.0, 0.6, 1.0, 0.0]),
            None,
            None,
            None,
        ],
    }
}

pub fn money() -> Figure {
    let spent = [
        40, 25, 60, 30, 1200, 20, 35, 60, 45, 25, 120, 30, 50, 40, 85, 35, 45, 90, 30, 45, 140, 70,
        60, 140,
    ];
    let mut left = 4000.0;
    let mut points: Vec<Option<f64>> = spent
        .iter()
        .map(|day| {
            left -= f64::from(*day);
            Some(left)
        })
        .collect();
    points.resize(31, None);
    Figure::Trace {
        points,
        plan: (1..=31)
            .map(|day| Some(4000.0 - 129.0 * f64::from(day)))
            .collect(),
        range: None,
        target: None,
        days: spent.iter().map(|day| Some(f64::from(*day))).collect(),
        whole: Some(4000.0),
        axis: None,
        named: Vec::new(),
        over: None,
    }
}

pub fn weight() -> Figure {
    let points = [
        74.1, 74.1, 73.9, 73.8, 73.9, 73.8, 73.7, 73.5, 73.5, 73.6, 73.5, 73.3, 73.2, 73.2, 73.4,
        73.5, 73.3, 73.1, 73.0, 73.0, 72.9, 72.7, 72.7, 72.8, 72.9, 72.8, 72.6, 72.5, 72.5, 72.4,
    ];
    Figure::Trace {
        points: points.into_iter().map(Some).collect(),
        plan: Vec::new(),
        range: Some([71.6, 73.6]),
        target: Some(72.0),
        days: Vec::new(),
        whole: None,
        axis: None,
        named: Vec::new(),
        over: None,
    }
}

pub fn playing() -> Figure {
    let one = |title: &str, share| paapeos_core::presentation::figure::Arriving {
        title: title.into(),
        picture: None,
        share,
        target: None,
    };
    Figure::Playing {
        title: Some("Maré Baixa".into()),
        picture: None,
        place: Some("TV da sala".into()),
        position: Some(0.58),
        left: Some(48),
        arriving: vec![one("Linha 9", 0.72), one("O Vale", 0.31), one("Sal", 1.0)],
    }
}

pub fn workers(calm: bool) -> Figure {
    let one = |name: &str, step, waits| Worker {
        name: name.into(),
        state: None,
        step,
        steps: step.map(|_| 4),
        waits,
        note: None,
        value: None,
        opens: false,
    };
    Figure::Workers {
        workers: vec![
            one("Assistente", Some(2), !calm),
            one("Construtor", Some(1), false),
            one("Memória", None, false),
        ],
    }
}

pub fn decks() -> Figure {
    let deck = |name: &str, due, done| Deck {
        name: name.into(),
        due,
        done,
    };
    Figure::Decks {
        decks: vec![
            deck("Espanhol", 21, 9),
            deck("Redes", 8, 5),
            deck("Anatomia", 6, 0),
        ],
        ahead: vec![38, 22, 31, 18, 25, 40, 12, 20, 28, 16, 22, 30, 14, 19],
    }
}

/// Projects by the steps of their issues, one of them not read.
pub fn board() -> Figure {
    let lane = |name: &str, counts: [u32; 3], waiting, failing| Lane {
        name: name.into(),
        note: None,
        counts: counts.to_vec(),
        waiting,
        failing,
        state: None,
        target: None,
    };
    Figure::Board {
        steps: ["A fazer", "Em andamento", "Feito"]
            .map(String::from)
            .to_vec(),
        things: vec![
            lane("exemplo/portal", [6, 3, 12], 2, 1),
            lane("exemplo/loja", [0, 0, 21], 0, 0),
            Lane {
                state: Some(Health::Unknown),
                ..lane("exemplo/lab", [0, 0, 0], 0, 0)
            },
        ],
    }
}

/// One of every kind, on the day with something wrong.
pub fn every_kind() -> Vec<Figure> {
    vec![
        gauges(false),
        load(),
        links(false),
        store(false),
        day(false),
        reach(false),
        playing(),
        phase(false),
        tasks(),
        money(),
        weight(),
        workers(false),
        queue(),
        decks(),
        board(),
    ]
}

/// The machines' screen: its answer, its figure and its list.
pub fn machines(calm: bool) -> Screen {
    let answer = if calm {
        hero(
            "71%",
            "Todas dentro dos limites",
            "A mais ocupada é delta.",
            Health::Up,
        )
    } else {
        hero(
            "94%",
            "gama: memória acima do limite",
            "O limite é 85%. Acima dele desde 21:40.",
            Health::Degraded,
        )
    };
    let row = |name: &str, percent: f64| {
        vec![
            Cell::text(name),
            Cell::Meter {
                percent,
                label: "memória".into(),
                limit: Some(85.0),
                usual: None,
            },
        ]
    };
    let list = Block::Table {
        title: "Máquinas".into(),
        note: None,
        columns: vec![Column::text("Nome"), Column::text("Memória")],
        rows: vec![
            row("alfa", 61.0),
            row("gama", if calm { 62.0 } else { 94.0 }),
        ],
    };
    screen(
        Module::Infra,
        "Máquinas",
        vec![
            answer,
            gauges(calm).block("1 de 5 máquinas acima do limite: gama."),
            list,
        ],
    )
}

/// The screen of gama.
pub fn gama() -> Screen {
    let restart = Cell::Command {
        label: "reiniciar um serviço".into(),
        command: Command::call("workload_restart", serde_json::json!({ "machine": "gama" }))
            .confirmed("Reiniciar indexador?"),
    };
    screen(
        Module::Infra,
        "gama",
        vec![
            load().block("Memória em 94%, limite 85%. 8 serviços."),
            Block::Table {
                title: String::new(),
                note: None,
                columns: vec![Column::text("")],
                rows: vec![vec![restart]],
            },
        ],
    )
}

/// The interface on `first`, with the whole day read.
pub fn app(first: Tab, calm: bool) -> App {
    let mut app = App::new(
        Texts::new(Lang::Pt),
        "https://paapeos.example.org".into(),
        first,
    );
    app.motion = false;
    app.now = NOW;
    let names = [
        ("infra", "Máquinas"),
        ("network", "Rede"),
        ("storage", "Armazenamento"),
        ("monitoring", "Monitoramento"),
        ("security", "Segurança"),
        ("updates", "Atualizações"),
        ("pool", "Tarefas"),
        ("goals", "Metas"),
        ("money", "Finanças"),
        ("health", "Saúde"),
    ];
    let sections = names.map(|(id, name)| (id.to_string(), name.to_string()));
    app.update(Msg::Sections(Ok(sections.to_vec())));
    let overview = screen(
        Module::Overview,
        "Visão geral",
        vec![hero(
            "34",
            "Tudo em ordem",
            "Itens acompanhados",
            Health::Up,
        )],
    );
    app.update(Msg::Screen(Module::Overview, Ok(overview)));
    app.update(Msg::Screen(Module::Infra, Ok(machines(calm))));
    let bad = |health| if calm { Health::Up } else { health };
    let modules = [
        (
            Module::Network,
            links(calm),
            hero(
                "57",
                "DNS 2 não responde",
                "Sem resposta desde 21:11. DNS 1 atende.",
                bad(Health::Down),
            ),
        ),
        (
            Module::Storage,
            store(calm),
            hero(
                "8,1 TB",
                "Livres no conjunto principal",
                "",
                bad(Health::Degraded),
            ),
        ),
        (
            Module::Monitoring,
            day(calm),
            hero(
                "3h40",
                "Fotos não responde",
                "desde 18:36",
                bad(Health::Down),
            ),
        ),
        (
            Module::Security,
            reach(calm),
            hero("1", "painel responde à internet", "", bad(Health::Degraded)),
        ),
    ];
    for (module, figure, answer) in modules {
        let blocks = vec![answer, figure.block("")];
        app.update(Msg::Screen(
            module,
            Ok(screen(module, module.slug(), blocks)),
        ));
    }
    let updates = vec![phase(calm).block("")];
    app.update(Msg::Place(
        Place::Updates,
        Ok(screen(Module::Apps, "Atualizações", updates)),
    ));
    let mut pool = crate::pool::view::tests::pool_data();
    pool.screen = vec![queue().block("")];
    app.update(Msg::Pool(Ok(pool)));
    let own = [
        (0, tasks(), hero("3", "Hoje", "", Health::Up)),
        (1, money(), hero("R$ 1.480", "", "", Health::Up)),
        (2, weight(), hero("72,4 kg", "", "", Health::Up)),
    ];
    for (index, figure, mut answer) in own {
        if let Block::Hero { facts, .. } = &mut answer {
            if index == 1 {
                facts[0].label = "7 dias".into();
            }
        }
        let blocks = vec![answer, figure.block("")];
        app.update(Msg::SectionScreen(
            index,
            Ok(screen(Module::Apps, "", blocks)),
        ));
    }
    if !calm {
        app.update(Msg::Refresh);
        app.update(Msg::Beside(machine("gama"), Ok(gama())));
    }
    app
}
