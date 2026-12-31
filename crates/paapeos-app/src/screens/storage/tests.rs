use super::*;
use paapeos_core::model::{Principal, Role};
use paapeos_core::presentation::i18n::{I18n, Lang};
use paapeos_core::presentation::ui::{Block, Command};
use paapeos_core::section::{Failure, FailureKind};

const GB: u64 = 1 << 30;
const TB: u64 = 1 << 40;

fn with<R>(lang: Lang, role: Role, run: impl FnOnce(&Texts) -> R) -> R {
    let i18n = I18n::load().unwrap();
    let caller = Principal {
        name: "ana".into(),
        role,
    };
    run(&Texts {
        i18n: &i18n,
        lang,
        site: "lab",
        adapters: &[],
        caller: Some(&caller),
        asker: &paapeos_core::people::NOBODY,
    })
}

fn fs(machine: &str, mountpoint: &str, fstype: &str, size: u64, avail: u64) -> Filesystem {
    Filesystem {
        machine: machine.into(),
        mountpoint: mountpoint.into(),
        fstype: fstype.into(),
        size_bytes: size,
        avail_bytes: avail,
    }
}

fn pool(name: &str, state: &str, size: Option<(u64, u64)>) -> Pool {
    Pool {
        machine: "nas".into(),
        name: name.into(),
        state: state.into(),
        size_bytes: size.map(|(size, _)| size),
        free_bytes: size.map(|(_, free)| free),
    }
}

fn disk(machine: &str, device: &str, size: u64, smart: Option<bool>) -> Disk {
    Disk {
        machine: machine.into(),
        device: device.into(),
        model: None,
        capacity_bytes: Some(size),
        smart_passed: smart,
        temperature_celsius: smart.map(|_| 39.0),
        reallocated_sectors: None,
        pending_sectors: None,
        power_on_hours: None,
        ..Disk::default()
    }
}

fn day() -> Storage {
    Storage {
        filesystems: Section::Ready(vec![
            fs("beta", "/", "ext4", 100 * GB, 9 * GB),
            fs("nas", "/tank", "zfs", 21 * TB, 20 * TB),
            fs("nas", "/tank/media", "zfs", 29 * TB, 20 * TB),
            fs("delta", "/", "ext4", 100 * GB, 26 * GB),
        ]),
        pools: Section::Ready(vec![
            pool("tank", "online", None),
            pool("spare", "online", Some((8 * TB, 3 * TB))),
        ]),
        disks: Section::Ready(vec![
            disk("nas", "sda", 8 * TB, Some(true)),
            disk("nas", "sdb", 8 * TB, None),
            disk("nas", "sdc", 8 * TB, None),
        ]),
        claims: Section::NotConfigured,
        volumes: Section::NotConfigured,
        backups: Section::NotConfigured,
        sources: Vec::new(),
        read: None,
    }
}

fn nothing(filesystems: Section<Vec<Filesystem>>) -> Storage {
    Storage {
        filesystems,
        pools: Section::Ready(Vec::new()),
        disks: Section::Ready(Vec::new()),
        claims: Section::NotConfigured,
        volumes: Section::NotConfigured,
        backups: Section::NotConfigured,
        sources: Vec::new(),
        read: None,
    }
}

fn hero(screen: &Screen) -> (String, String, String, Health) {
    screen
        .blocks
        .iter()
        .find_map(|block| match block {
            Block::Hero {
                eyebrow,
                headline,
                health,
                facts,
            } => Some((
                facts
                    .first()
                    .map_or_else(String::new, |one| format!("{} {}", one.value, one.label)),
                headline.clone(),
                eyebrow.clone(),
                *health,
            )),
            _ => None,
        })
        .unwrap()
}

fn lists(screen: &Screen) -> Vec<(&str, &[Card])> {
    screen
        .blocks
        .iter()
        .filter_map(|block| match block {
            Block::Cards { title, cards, .. } => Some((title.as_str(), cards.as_slice())),
            _ => None,
        })
        .collect()
}

fn figure(screen: &Screen) -> (&[figure::Pool], &[DeviceGroup]) {
    match &screen.blocks[0] {
        Block::Figure {
            figure: Figure::Store { pools, devices },
            ..
        } => (pools, devices),
        other => panic!("{other:?}"),
    }
}

fn places(screen: &Screen) -> Vec<&Target> {
    let target = |block| match block {
        &Block::Form {
            command: Command::Open { ref target },
            ..
        } => Some(&**target),
        _ => None,
    };
    screen.blocks.iter().filter_map(target).collect()
}

#[test]
fn a_pool_that_does_not_say_its_size_has_that_of_its_file_systems() {
    with(Lang::Pt, Role::Viewer, |tx| {
        let screen = storage(tx, &day());
        let (pools, devices) = figure(&screen);
        // What the two file systems hold, and what is free for both.
        assert_eq!(pools[0].capacity, 30 * TB);
        assert_eq!(pools[0].parts[0].bytes, 10 * TB);
        // Then the pool that said it, and only the disk past its limit.
        let names: Vec<_> = pools.iter().map(|pool| pool.name.as_str()).collect();
        assert_eq!(names, ["tank", "spare", "beta · disco do sistema"]);
        assert_eq!(devices[0].devices.len(), 3);
        assert_eq!(devices[0].devices[0].state, None);
        assert_eq!(devices[0].devices[1].state, Some(Health::Unknown));

        let (number, sentence, detail, health) = hero(&screen);
        assert_eq!(number, "20 TB livres");
        assert_eq!(sentence, "beta está com o disco em 91%");
        assert_eq!(
            detail,
            "tank tem 20 TB livres de 30 TB. 2 dos 3 discos de nas não informam o estado."
        );
        assert_eq!(health, Health::Degraded);
        assert!(matches!(places(&screen)[0], Target::Machine { machine, .. } if machine == "beta"));

        // The file systems of a pool are not told again beside it.
        let lists = lists(&screen);
        assert_eq!(lists[0].0, "4 volumes");
        let titles: Vec<_> = lists[0].1.iter().map(|one| one.title.as_str()).collect();
        assert_eq!(titles, ["tank", "spare", "beta", "delta"]);
        assert_eq!(lists[0].1[2].value.as_deref(), Some("91%"));
        assert!(lists[0].1[2].status.is_some() && lists[0].1[3].status.is_none());
        // Equal disks that say the same are one row.
        assert_eq!(lists[1].0, "3 discos");
        assert_eq!(lists[1].1[0].value.as_deref(), Some("em ordem"));
        assert_eq!(lists[1].1[1].title, "2 discos de 8,0 TB");
    });
}

#[test]
fn a_pool_nobody_measured_is_no_reading_and_no_zero() {
    with(Lang::En, Role::Viewer, |tx| {
        let mut data = day();
        data.filesystems = Section::Ready(Vec::new());
        data.pools = Section::Ready(vec![pool("tank", "online", None)]);
        let screen = storage(tx, &data);
        let (pools, _) = figure(&screen);
        assert_eq!(pools[0].state, Some(Health::Unknown));
        assert!(pools[0].parts.is_empty());
        let (number, sentence, ..) = hero(&screen);
        assert_eq!((number.as_str(), sentence.as_str()), ("", "No reading"));
        let row = &lists(&screen)[0].1[0];
        assert_eq!(row.subtitle.as_deref(), Some("nas · no reading"));
        assert!(row.value.is_none() && row.meters.is_empty());
    });
}

#[test]
fn the_worst_is_said_first() {
    with(Lang::En, Role::Viewer, |tx| {
        let mut data = day();
        let Section::Ready(disks) = &mut data.disks else {
            unreachable!()
        };
        disks[2].smart_passed = Some(false);
        let (_, sentence, _, health) = hero(&storage(tx, &data));
        assert_eq!(sentence, "Disk of 8.0 TB of nas failed its self-assessment");
        assert_eq!(health, Health::Down);
        data.disks = Section::NotConfigured;
        data.pools = Section::Ready(vec![pool("tank", "degraded", None)]);
        assert_eq!(hero(&storage(tx, &data)).1, "tank is degraded");
        // In order: how much is in use.
        data.pools = Section::Ready(vec![pool("tank", "online", None)]);
        let Section::Ready(rooms) = &mut data.filesystems else {
            unreachable!()
        };
        rooms.remove(0);
        let (_, sentence, _, health) = hero(&storage(tx, &data));
        assert_eq!(
            (sentence.as_str(), health),
            ("tank: 33% in use", Health::Up)
        );
    });
}

#[test]
fn hot_disks_are_marked_and_too_hot_ones_ask_for_attention() {
    with(Lang::En, Role::Viewer, |tx| {
        let mut data = day();
        let disk = |device: &str, celsius: f64| Disk {
            model: Some(format!("Model {device}")),
            temperature_celsius: Some(celsius),
            ..disk("nas", device, 8 * TB, Some(true))
        };
        data.disks = Section::Ready(vec![
            disk("sda", 48.0),
            disk("sdb", 52.0),
            disk("sdc", 56.0),
            disk("sdd", 61.0),
        ]);
        let screen = storage(tx, &data);
        let (_, sentence, _, health) = hero(&screen);
        assert_eq!(health, Health::Down);
        assert!(sentence.contains("too hot"), "{sentence}");
        assert!(sentence.contains("61 °C"), "{sentence}");
        let cards = lists(&screen)[1].1;
        let card = |device: &str| {
            cards
                .iter()
                .find(|card| card.lines.iter().any(|line| line.starts_with(device)))
                .unwrap_or_else(|| panic!("no row for {device}"))
        };
        let cool = card("sda");
        assert!(cool.status.is_none());
        assert_eq!(cool.value.as_deref(), Some("in order"));
        for (device, temperature, severity) in [
            ("sdb", "52 °C", Health::Degraded),
            ("sdc", "56 °C", Health::Degraded),
            ("sdd", "61 °C", Health::Down),
        ] {
            let row = card(device);
            assert_eq!(
                row.status
                    .as_ref()
                    .map(|status| (status.health, status.label.as_str())),
                Some((severity, "High temperature"))
            );
            assert!(
                row.subtitle
                    .as_deref()
                    .unwrap_or_default()
                    .contains(temperature),
                "{device}: {:?}",
                row.subtitle
            );
            assert!(row.value.is_none());
        }
        let failed = card("sdd");
        assert!(!failed
            .subtitle
            .as_deref()
            .unwrap_or_default()
            .contains("failed its self-assessment"));
        let (_, devices) = figure(&screen);
        assert_eq!(devices[0].devices[0].state, None);
        assert_eq!(devices[0].devices[1].state, Some(Health::Degraded));
        assert_eq!(devices[0].devices[2].state, Some(Health::Degraded));
        assert_eq!(devices[0].devices[3].state, Some(Health::Down));
    });
}

#[test]
fn without_a_pool_the_fullest_volumes_are_drawn_and_none_is_marked() {
    with(Lang::Pt, Role::Viewer, |tx| {
        let one = nothing(Section::Ready(vec![fs(
            "servidor",
            "/",
            "ext4",
            480 * GB,
            310 * GB,
        )]));
        let screen = storage(tx, &one);
        let (pools, _) = figure(&screen);
        let [disc] = pools else {
            panic!("{pools:?}");
        };
        assert_eq!(disc.name, "servidor · disco do sistema");
        assert_eq!((disc.capacity, disc.state), (480 * GB, None));
        assert_eq!(disc.parts[0].bytes, 170 * GB);
        let (number, sentence, _, health) = hero(&screen);
        assert_eq!(number, "310 GB livres");
        assert_eq!(sentence, "servidor: 35% em uso");
        assert_eq!(health, Health::Up);

        // Of many, the fullest first, and no more than the figure holds.
        let many = (0..6).map(|at| {
            fs(
                &format!("m{at}"),
                "/",
                "ext4",
                100 * GB,
                (20 + at * 10) * GB,
            )
        });
        let screen = storage(tx, &nothing(Section::Ready(many.collect())));
        let (pools, _) = figure(&screen);
        let names: Vec<_> = pools.iter().map(|pool| pool.name.as_str()).collect();
        let disk = "disco do sistema";
        let wanted = [0, 1, 2, 3].map(|at| format!("m{at} · {disk}"));
        assert_eq!(names, wanted);
        assert!(pools.iter().all(|pool| pool.state.is_none()));

        // One is past its limit: it is drawn beside the largest, which the
        // number of the screen is of, and not in its place.
        let three = [
            fs("arquivos", "/", "ext4", 480 * GB, 322 * GB),
            fs("sala", "/", "ext4", 238 * GB, 38 * GB),
            fs("oficina", "/", "ext4", 238 * GB, 18 * GB),
        ];
        let screen = storage(tx, &nothing(Section::Ready(three.to_vec())));
        let (pools, _) = figure(&screen);
        let names: Vec<_> = pools.iter().map(|pool| pool.name.as_str()).collect();
        assert_eq!(
            names,
            [format!("arquivos · {disk}"), format!("oficina · {disk}")]
        );
        assert_eq!(pools[0].parts[0].bytes, 158 * GB);
        let (number, sentence, note, _) = hero(&screen);
        assert_eq!(number, "322 GB livres");
        assert!(sentence.starts_with("oficina"), "{sentence}");
        assert!(note.starts_with("arquivos tem 322 GB livres"), "{note}");

        // The largest is the one past its limit: once.
        let two = [
            fs("arquivos", "/", "ext4", 480 * GB, 20 * GB),
            fs("sala", "/", "ext4", 238 * GB, 100 * GB),
        ];
        let screen = storage(tx, &nothing(Section::Ready(two.to_vec())));
        let (pools, _) = figure(&screen);
        let names: Vec<_> = pools.iter().map(|pool| pool.name.as_str()).collect();
        assert_eq!(names, [format!("arquivos · {disk}")]);
    });
}

#[test]
fn nothing_connected_and_no_answer_are_said_apart_and_once() {
    with(Lang::Es, Role::Operator, |tx| {
        let empty = storage(tx, &nothing(Section::NotConfigured));
        let (number, sentence, _, health) = hero(&empty);
        assert_eq!(number, "");
        assert_eq!(sentence, "Ninguna máquina informa sus discos");
        assert_eq!(health, Health::Unknown);
        assert!(matches!(places(&empty)[..], [Target::Settings { .. }]));

        let error = Failure::new(FailureKind::Unreachable, "metrics: connection failed");
        let mut data = nothing(Section::Failed(error.clone()));
        data.pools = Section::Failed(error);
        let off = storage(tx, &data);
        let (number, sentence, detail, health) = hero(&off);
        assert_eq!(number, "");
        assert_eq!(sentence, "El servicio de métricas no responde");
        assert_eq!(detail, "La dirección no respondió.");
        assert_eq!(health, Health::Down);
        assert_eq!(places(&off).len(), 2);
        // The program's own words are there once, to copy.
        let json = serde_json::to_string(&off).unwrap();
        assert_eq!(json.matches("connection failed").count(), 1);
    });
    // Who may not add a service is not offered to.
    with(Lang::Es, Role::Viewer, |tx| {
        assert!(places(&storage(tx, &nothing(Section::NotConfigured))).is_empty());
    });
}

#[test]
fn the_cluster_has_a_row_for_what_is_whole_and_one_for_each_that_is_not() {
    let volume = |name: &str, robustness: &str| Volume {
        name: name.into(),
        namespace: Some("db".into()),
        claim: Some(name.into()),
        size_bytes: Some(GB),
        state: "attached".into(),
        robustness: robustness.into(),
        replicas: Some(2),
    };
    with(Lang::En, Role::Viewer, |tx| {
        let mut data = day();
        data.volumes = Section::Ready(vec![volume("a", "healthy"), volume("b", "healthy")]);
        let screen = storage(tx, &data);
        let (title, cards) = lists(&screen)[2];
        assert_eq!((title, cards.len()), ("Cluster volumes", 1));
        assert_eq!(cards[0].title, "2 in use");
        assert_eq!(cards[0].subtitle.as_deref(), Some("all copies whole"));
        data.volumes = Section::Ready(vec![volume("a", "healthy"), volume("b", "degraded")]);
        let screen = storage(tx, &data);
        let cards = lists(&screen)[2].1;
        assert_eq!(cards[0].subtitle, None);
        assert_eq!(cards[1].title, "b");
        assert!(cards[1].status.is_some());
    });
}

#[test]
fn internal_storage_names_and_states_are_sentences() {
    let mut data = day();
    data.claims = Section::Ready(vec![VolumeClaim {
        namespace: "web".into(),
        name: "pvc-1a2b".into(),
        storage_class: Some("longhorn".into()),
        capacity_bytes: None,
        requested_bytes: Some(GB),
        phase: "Pending".into(),
        volume: None,
    }]);
    data.volumes = Section::Ready(vec![Volume {
        name: "pvc-5e6f".into(),
        namespace: Some("web".into()),
        claim: None,
        size_bytes: Some(GB),
        state: "detached".into(),
        robustness: "unknown".into(),
        replicas: Some(3),
    }]);
    let i18n = I18n::load().unwrap();
    let tx = Texts {
        i18n: &i18n,
        lang: Lang::Pt,
        site: "lab",
        adapters: &[],
        caller: None,
        asker: &paapeos_core::people::NOBODY,
    };
    let screen = storage(&tx, &data);
    let cards = lists(&screen)[2].1;
    assert_eq!(cards[0].title, "Pedido de armazenamento");
    assert_eq!(cards[0].subtitle.as_deref(), Some("web · Pendente"));
    assert_eq!(cards[1].title, "Volume sem pedido");
    assert_eq!(
        cards[1].subtitle.as_deref(),
        Some("web · Sem anexo · Saúde desconhecida")
    );
    let json = serde_json::to_string(&screen).unwrap();
    assert!(!json.contains("pvc-"), "{json}");
    assert!(!json.contains("detached"), "{json}");
}

/// The second of the two real cases: 16 sectors that wait to be read again,
/// the same 16 for three days, on a pool without errors.
#[test]
fn pending_sectors_that_stand_still_are_said_on_the_disk_and_not_in_the_headline() {
    for (lang, bad) in [
        (Lang::En, "bad sector"),
        (Lang::Es, "sectores dañados"),
        (Lang::Pt, "setores ruins"),
    ] {
        with(lang, Role::Viewer, |tx| {
            let mut data = nothing(Section::Ready(vec![fs("nas", "/tank", "zfs", TB, TB / 2)]));
            data.pools = Section::Ready(vec![pool("tank", "online", None)]);
            data.disks = Section::Ready(vec![Disk {
                pending_sectors: Some(16),
                ..disk("nas", "sdb", 8 * TB, Some(true))
            }]);
            let screen = storage(tx, &data);
            let (_, sentence, _, health) = hero(&screen);
            assert!(sentence.starts_with("tank"), "{sentence}");
            assert_eq!(health, Health::Up);
            let row = &lists(&screen)[1].1[0];
            let said = row.subtitle.clone().unwrap_or_default().to_lowercase();
            assert!(said.contains("16"), "{said}");
            assert!(!said.contains(bad), "{said}");
        });
    }
}

#[test]
fn backups_show_the_last_copy_and_warn_when_late_and_link_the_program() {
    use paapeos_core::service::ServiceInfo;
    let now = time::now_unix();
    let old = time::rfc3339(now.saturating_sub(3 * 86_400));
    let fresh = time::rfc3339(now.saturating_sub(3600));
    let backup = |name: &str, at: Option<&str>| Backup {
        name: name.into(),
        namespace: Some("nas".into()),
        last_success: at.map(str::to_string),
        every_seconds: Some(86_400),
        suspended: false,
    };
    let mut data = nothing(Section::Ready(vec![fs("nas", "/", "ext4", TB, TB / 2)]));
    data.backups = Section::Ready(vec![
        backup("nas", Some(&old)),
        backup("sala", Some(&fresh)),
    ]);
    let service = ServiceInfo {
        id: "urbackup".into(),
        name: "UrBackup".into(),
        adapter: "web".into(),
        capabilities: Vec::new(),
        modules: Vec::new(),
        url: Some("https://backup.example.org".into()),
        url_is_page: true,
        runs_on: None,
        place: None,
        health_url: None,
    };
    with(Lang::Pt, Role::Viewer, |tx| {
        let screen = storage_with(tx, &data, std::slice::from_ref(&service));
        let (title, cards) = lists(&screen)
            .into_iter()
            .find(|(title, _)| *title == "Cópias de segurança")
            .expect("the backups block");
        assert_eq!(title, "Cópias de segurança");
        assert_eq!(cards[0].title, "nas");
        assert!(cards[0]
            .status
            .as_ref()
            .is_some_and(|status| status.label == "Cópia atrasada"));
        assert!(cards[1].title == "sala" && cards[1].status.is_none());
        let link = cards.last().expect("the link to the program");
        assert_eq!(link.title, "UrBackup");
        assert_eq!(
            link.action.as_ref().map(|action| action.label.as_str()),
            Some("Abrir o UrBackup")
        );
        assert_eq!(
            link.action.as_ref().map(|action| action.url.as_str()),
            Some("https://backup.example.org")
        );
        let said = serde_json::to_string(&screen).unwrap();
        assert!(said.contains("Última cópia:"), "{said}");
        assert!(said.contains("Cópia atrasada"), "{said}");
    });
    // No backup source and no program: no block at all.
    with(Lang::Pt, Role::Viewer, |tx| {
        let screen = storage(tx, &nothing(Section::Ready(vec![])));
        assert!(!lists(&screen)
            .iter()
            .any(|(title, _)| *title == "Cópias de segurança"));
    });
}
