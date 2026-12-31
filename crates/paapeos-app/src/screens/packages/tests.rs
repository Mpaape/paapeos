use super::*;
use paapeos_core::model::{Principal, Role};
use paapeos_core::packages::{
    listed, Contents, FamilyRoom, Held, Kept, KindWays, Part as Piece, PartRole, Room, Step, Uses,
    Way,
};
use paapeos_core::presentation::i18n::{I18n, Lang};
use paapeos_core::section::{Failure, FailureKind};

const GB: u64 = 1024 * 1024 * 1024;

fn with<R>(role: Role, lang: Lang, run: impl FnOnce(&Texts) -> R) -> R {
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

fn view(id: &str, bytes: u64) -> RepositoryView {
    RepositoryView {
        id: id.into(),
        name: id.to_uppercase(),
        address: format!("https://{id}.example.org"),
        place: Some(Place::Network),
        offers: vec![],
        room: Room {
            families: vec![FamilyRoom {
                family: Family::Images,
                bytes,
                versions: 3,
            }],
            ..Room::default()
        },
        nearly_full: false,
        read: Some(time::now_unix() - 7_200),
        failure: None,
        left_out: 0,
        more: false,
        packages: 2,
    }
}

fn large(repository: &str, name: &str, bytes: u64) -> Largest {
    Largest {
        repository: repository.into(),
        kind: PackageKind::Image,
        name: name.into(),
        bytes,
        versions: 1,
    }
}

fn hero(blocks: &[Block]) -> (String, String, Health, String) {
    let found = blocks.iter().find_map(|block| match block {
        Block::Hero {
            eyebrow,
            headline,
            health,
            facts,
        } => Some((
            facts
                .first()
                .map(|one| one.value.clone())
                .unwrap_or_default(),
            headline.clone(),
            *health,
            eyebrow.clone(),
        )),
        _ => None,
    });
    found.expect("an answer")
}

#[test]
fn one_number_one_sentence_one_figure_and_the_list() {
    let packages = Packages {
        repositories: vec![view("nas", 30 * GB), view("cloud", 10 * GB)],
        largest: vec![
            large("nas", "lab/site", 25 * GB),
            large("cloud", "lab/api", 10 * GB),
        ],
        ..Packages::default()
    };
    let blocks = with(Role::Operator, Lang::En, |tx| {
        packages_blocks(tx, &packages)
    });
    let (number, sentence, health, detail) = hero(&blocks);
    assert_eq!((number.as_str(), health), ("40 GB", Health::Up));
    assert_eq!(sentence, "in 4 packages and images");
    assert_eq!(detail, "Read 2 h ago.");
    let Block::Figure {
        figure: Figure::Load { percent, parts, .. },
        ..
    } = &blocks[0]
    else {
        panic!("{:?}", blocks[0])
    };
    assert_eq!((*percent, parts.len()), (None, 2));
    assert_eq!(parts[0].name, "site");
    let shares: f64 = parts.iter().map(|part| part.share).sum();
    assert!((shares - 1.0).abs() < 1e-9);
    let titles: Vec<&str> = blocks
        .iter()
        .filter_map(|block| match block {
            Block::Cards { title, .. } => Some(title.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(titles, ["2 repositories", "What takes most room"]);
    let buttons = |role| {
        with(role, Lang::En, |tx| packages_blocks(tx, &packages))
            .iter()
            .filter(|block| matches!(block, Block::Form { .. }))
            .count()
    };
    assert_eq!((buttons(Role::Operator), buttons(Role::Viewer)), (1, 0));
}

#[test]
fn what_asks_for_attention_is_the_sentence() {
    let mut full = view("nas", 90 * GB);
    full.room.limit_bytes = Some(200 * GB);
    let half = Packages {
        repositories: vec![full.clone()],
        ..Packages::default()
    };
    let said = hero(&with(Role::Viewer, Lang::En, |tx| {
        packages_blocks(tx, &half)
    }));
    assert_eq!(
        said.3,
        "45% of its limit of 200 GB is in use. Read 2 h ago."
    );
    full.room.limit_bytes = Some(100 * GB);
    full.nearly_full = true;
    let mut packages = Packages {
        repositories: vec![full],
        largest: vec![large("nas", "lab/site", 90 * GB)],
        ..Packages::default()
    };
    let read = |packages: &Packages| {
        hero(&with(Role::Viewer, Lang::En, |tx| {
            packages_blocks(tx, packages)
        }))
    };
    let (_, sentence, health, _) = read(&packages);
    assert_eq!(sentence, "NAS has 90% of its limit in use");
    assert_eq!(health, Health::Degraded);

    let failure = Failure::new(FailureKind::Unreachable, "registry: connection failed");
    packages.repositories[0].failure = Some(failure.clone());
    let (number, sentence, health, detail) = read(&packages);
    assert_eq!((number.as_str(), health), ("90 GB", Health::Down));
    assert_eq!(sentence, "NAS does not answer");
    assert!(detail.starts_with("What is shown is of the last reading."));

    // One that answered is not said to be silent.
    packages.repositories[0].failure = Some(Failure::new(FailureKind::NotFound, "404"));
    assert_eq!(read(&packages).1, "NAS could not be read");

    // Never read: no number is made up.
    let mut gone = view("nas", 0);
    gone.read = None;
    gone.failure = Some(failure);
    packages.repositories = vec![gone.clone()];
    packages.largest.clear();
    assert_eq!(read(&packages).0, "");
    gone.failure = None;
    packages.repositories = vec![gone];
    assert_eq!(read(&packages).1, "Not read yet");
    assert_eq!(read(&Packages::default()).1, "No repository of packages");
}

fn held() -> RepositoryContents {
    let sum = |n: u8| format!("sha256:{}", format!("{n:02x}").repeat(32));
    let version = |tag: &str, n: u8, sent: &str| Kept {
        held: Held {
            package: format!("image:nas/lab/site@{tag}").parse().unwrap(),
            sent_at: Some(sent.into()),
            sent_by: Some("ana".into()),
            url: None,
        },
        contents: Some(Contents {
            parts: vec![Piece {
                role: PartRole::Root,
                sum: Some(sum(n).parse().unwrap()),
                size: Some(GB),
                media_type: None,
                file: None,
            }],
            platforms: vec!["linux/arm64".into()],
        }),
    };
    let kept = [
        version("1.0", 1, "2026-01-02T03:04:05Z"),
        version("1.1", 2, "2026-02-02T03:04:05Z"),
    ];
    let mut packages = listed(&kept, &Uses::default(), None);
    packages[0].versions[0].used_by = vec!["image:cluster/web/site/app".parse().unwrap()];
    RepositoryContents {
        repository: view("nas", 2 * GB),
        packages,
        uses: Known::All,
    }
}

#[test]
fn a_thing_says_its_versions_and_what_runs_them() {
    let held = held();
    let screen = with(Role::Viewer, Lang::En, |tx| {
        package(tx, &held, "image:lab/site").expect("it is there")
    });
    let (number, sentence, _, detail) = hero(&screen.blocks);
    assert_eq!(
        (number.as_str(), sentence.as_str()),
        ("2.0 GB", "in 2 versions")
    );
    assert!(detail.ends_with("1 version is in use."), "{detail}");
    let rows = screen.blocks.iter().find_map(|block| match block {
        Block::Cards { cards, .. } => Some(cards),
        _ => None,
    });
    let rows = rows.expect("the versions");
    assert_eq!(rows[0].title, "1.1", "the last sent first");
    assert_eq!(rows[0].mark, Some(Mark::Active));
    let says = rows[0].subtitle.as_ref().unwrap();
    assert!(says.contains("in use") && says.contains("ago"), "{says}");
    assert_eq!(rows[1].mark, None);
    let gone = with(Role::Viewer, Lang::En, |tx| {
        package(tx, &held, "image:lab/x")
    });
    assert!(gone.is_none());
}

#[test]
fn a_line_is_given_whole_with_its_file() {
    let source = "deb [signed-by=/etc/apt/keyrings/nas.asc] https://nas.example.org stable main";
    let given = RepositoryWays {
        repository: "nas".into(),
        name: "NAS".into(),
        address: "https://nas.example.org".into(),
        place: Some(Place::Network),
        package: None,
        kinds: vec![KindWays {
            kind: PackageKind::Deb,
            ways: vec![Way {
                system: "Debian, Ubuntu".into(),
                steps: vec![
                    Step::write(
                        StepKind::AddSource,
                        "/etc/apt/sources.list.d/nas.list",
                        source,
                    ),
                    Step::run(StepKind::SignIn, "login <user>"),
                    Step::run(StepKind::Get, "get --user <user> tool"),
                ],
            }],
        }],
    };
    let blocks = with(Role::Viewer, Lang::En, |tx| ways(tx, &given)).blocks;
    let Block::Notice {
        title,
        detail,
        code,
        ..
    } = &blocks[0]
    else {
        panic!("{:?}", blocks[0])
    };
    assert_eq!(title, "Debian, Ubuntu");
    assert_eq!(code.as_deref(), Some(source));
    assert!(detail
        .as_ref()
        .unwrap()
        .contains("/etc/apt/sources.list.d/nas.list"));
    let Block::Notice { title, detail, .. } = &blocks[1] else {
        panic!("{:?}", blocks[1])
    };
    assert_eq!(title, "", "a system is named once");
    assert!(detail.as_ref().unwrap().contains('<'));
    let Block::Notice { detail, .. } = &blocks[2] else {
        panic!("{:?}", blocks[2])
    };
    assert_eq!(*detail, None, "what to fill in is said once");
    assert!(matches!(&blocks[3], Block::Cards { cards, .. }
        if cards[0].target == Some(Target::Trust)));
}
