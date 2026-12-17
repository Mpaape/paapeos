use super::*;
use paapeos_core::presentation::i18n::{I18n, Lang};
use paapeos_core::studio::photos::{Photo, PhotoCounts, PhotoLibraryEntry};

fn with<T>(f: impl FnOnce(&Texts) -> T) -> T {
    let i18n = I18n::load().unwrap();
    let tx = Texts {
        i18n: &i18n,
        lang: Lang::En,
        site: "lab",
        adapters: &[],
        caller: None,
    };
    f(&tx)
}

#[test]
fn photos_say_not_configured_then_not_yours_then_lead_with_the_count() {
    with(|tx| {
        let blocks = photos_blocks(tx, &PhotosView::default());
        assert!(
            matches!(&blocks[0], Block::Notice { tone: Tone::NotConfigured, code: Some(code), .. } if code.contains("immich"))
        );
        let blocks = photos_blocks(
            tx,
            &PhotosView {
                configured: true,
                libraries: Vec::new(),
            },
        );
        assert!(matches!(
            &blocks[0],
            Block::Notice {
                tone: Tone::Empty,
                ..
            }
        ));
        let view = PhotosView {
            configured: true,
            libraries: vec![PhotoLibraryEntry {
                service: "photos".into(),
                name: "Immich".into(),
                counts: Section::Ready(PhotoCounts {
                    photos: 10,
                    videos: 2,
                }),
                recent: Section::Ready(vec![Photo {
                    id: "a".into(),
                    kind: MediaKind::Video,
                    name: "clip.mov".into(),
                    taken: Some("2026-12-01T10:00:00Z".into()),
                    favorite: true,
                    duration_ms: Some(65_000),
                }]),
                albums: Section::Ready(Vec::new()),
            }],
        };
        let blocks = photos_blocks(tx, &view);
        assert!(
            matches!(&blocks[0], Block::Hero { headline, .. } if headline == "12 photos and videos")
        );
        assert_eq!(blocks.len(), 2, "no empty album table");
        let Block::Table { rows, .. } = &blocks[1] else {
            panic!("a table")
        };
        assert_eq!(rows[0][0], Cell::text("★ clip.mov"));
        assert_eq!(rows[0][1], Cell::text("Video · 1:05"));
    });
}

#[test]
fn clocks_read_as_people_write_them() {
    assert_eq!(clock(65_000), "1:05");
    assert_eq!(clock(3_725_000), "1:02:05");
}
