use super::*;
use paapeos_core::files::{Content, FileRoot, Listing};
use paapeos_core::model::{Principal, Role};
use paapeos_core::presentation::i18n::{I18n, Lang};
use paapeos_core::section::{Failure, FailureKind};

fn with<T>(caller: Option<&Principal>, f: impl FnOnce(&Texts) -> T) -> T {
    let i18n = I18n::load().unwrap();
    let tx = Texts {
        i18n: &i18n,
        lang: Lang::En,
        site: "lab",
        adapters: &[],
        caller,
        asker: &paapeos_core::people::NOBODY,
    };
    f(&tx)
}

fn path(text: &str) -> RelPath {
    RelPath::parse(text).unwrap()
}

fn texts_of(screen: &Screen) -> String {
    serde_json::to_string(screen).unwrap()
}

#[test]
fn roots_say_sign_in_then_what_to_add_then_not_yours_then_the_folders() {
    let member = Principal {
        name: "ana".into(),
        role: Role::Member,
    };
    let operator = Principal {
        name: "root".into(),
        role: Role::Operator,
    };
    with(None, |tx| {
        let blocks = files_blocks(tx, &FilesView::default());
        assert!(matches!(
            &blocks[0],
            Block::Notice {
                tone: Tone::NotConfigured,
                code: None,
                ..
            }
        ));
    });
    let mine = FilesView {
        configured: true,
        person: Some("ana".into()),
        roots: Vec::new(),
    };
    with(Some(&operator), |tx| {
        let blocks = files_blocks(tx, &mine);
        assert!(
            matches!(&blocks[0], Block::Notice { code: Some(code), .. } if code.contains("adapter = \"folder\""))
        );
    });
    with(Some(&member), |tx| {
        let blocks = files_blocks(tx, &mine);
        assert!(matches!(
            &blocks[0],
            Block::Notice {
                tone: Tone::Empty,
                code: None,
                ..
            }
        ));
        let view = FilesView {
            roots: vec![
                FileRoot {
                    service: "ana-files".into(),
                    name: "Ana".into(),
                    shared: false,
                    rights: Vec::new(),
                    top: Section::Ready(Entry::folder(RelPath::root(), None)),
                },
                FileRoot {
                    service: "family".into(),
                    name: "Family".into(),
                    shared: true,
                    rights: Vec::new(),
                    top: Section::Failed(Failure::new(FailureKind::Unreachable, "smb: down")),
                },
            ],
            ..mine.clone()
        };
        // The search comes first, over every source.
        assert!(matches!(
            &files_blocks(tx, &view)[0],
            Block::Form { command: Command::Open { target }, .. }
                if matches!(&**target, Target::FileSearch { source: None, .. })
        ));
        let Block::Cards { cards, .. } = &files_blocks(tx, &view)[1] else {
            panic!("cards");
        };
        assert_eq!(cards[0].eyebrow.as_deref(), Some("Yours"));
        assert_eq!(cards[1].eyebrow.as_deref(), Some("Shared"));
        // A source that is down did not answer; it is never shown empty.
        assert_eq!(cards[1].status.as_ref().unwrap().label, "Did not answer");
        assert!(matches!(cards[0].target, Some(Target::Folder { .. })));
    });
}

#[test]
fn a_folder_draws_hostile_names_on_one_line_and_pages() {
    let entries = vec![
        Entry::folder(path("docs/sub"), Some("2026-12-17T10:20:30Z".into())),
        Entry::file(path("docs/line\nbreak.txt"), 3, None),
        Entry::file(path("docs/\"quoted\".pdf"), 3, None),
    ];
    let folder_view = Folder {
        service: "ana-files".into(),
        name: "Ana".into(),
        path: path("docs"),
        offset: 0,
        listing: Listing {
            entries,
            total: 250,
            truncated: false,
            left_out: 0,
        },
    };
    with(None, |tx| {
        let screen = folder(tx, &folder_view);
        assert_eq!(screen.title, "Ana / docs");
        // A folder searches its own source.
        assert!(matches!(
            &screen.blocks[0],
            Block::Form { command: Command::Open { target }, .. }
                if matches!(&**target, Target::FileSearch { source: Some(source), .. } if source == "ana-files")
        ));
        let Block::Table { rows, .. } = &screen.blocks[1] else {
            panic!("a table");
        };
        // Up, three entries, and the next page.
        assert_eq!(rows.len(), 5);
        let texts: Vec<String> = rows
            .iter()
            .filter_map(|row| match &row[0] {
                Cell::Open { text, .. } => Some(text.clone()),
                _ => None,
            })
            .collect();
        assert!(texts.iter().all(|text| !text.contains('\n')), "{texts:?}");
        assert!(texts.iter().any(|text| text.contains("line\\nbreak.txt")));
        assert!(matches!(&rows[1][1], Cell::Text { text } if text == "2026-12-17 10:20 UTC"));
        // The entry itself keeps its real path.
        assert!(
            matches!(&rows[2][0], Cell::Open { target: Target::File { path, .. }, .. } if path.as_str() == "docs/line\nbreak.txt")
        );
        assert!(matches!(
            &rows[4][0],
            Cell::Open {
                target: Target::Folder {
                    offset: Some(3),
                    ..
                },
                ..
            }
        ));
    });
}

#[test]
fn a_file_offers_open_only_for_a_type_a_browser_may_show() {
    let item = |name: &str, inline: bool| Item {
        service: "ana-files".into(),
        source: "Ana".into(),
        entry: Entry::file(path(&format!("docs/{name}")), 1_500_000, None),
        content: Some(Content {
            content_type: if inline {
                "application/pdf"
            } else {
                "application/octet-stream"
            }
            .into(),
            kind: if inline {
                MediaKind::Pdf
            } else {
                MediaKind::Other
            },
            inline,
        }),
    };
    with(None, |tx| {
        let pdf = texts_of(&file(tx, &item("report final.pdf", true)));
        assert!(pdf.contains("/api/v1/files/ana-files/content?path=docs%2Freport%20final.pdf\""));
        assert!(pdf.contains("download=1"));
        assert!(pdf.contains("1.5 MB"));
        let page = texts_of(&file(tx, &item("page.html", false)));
        assert!(!page.contains("\"Open\""), "{page}");
        assert!(page.contains("only downloaded"));
    });
}

#[test]
fn sizes_read_for_people() {
    assert_eq!(size_text(0), "0 B");
    assert_eq!(size_text(999), "999 B");
    assert_eq!(size_text(1_000), "1.0 KB");
    assert_eq!(size_text(2_500_000_000), "2.5 GB");
}
