//! The application's icon: the files of the repository are the ones its one
//! drawing gives, and Android's layers keep to what a launcher shows.

use paapeos_release::icon::{files, mark, parts, rendered, PLACE, SOURCE};
use resvg::tiny_skia::Pixmap;
use std::path::{Path, PathBuf};

fn repository() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn kept(name: &str) -> Vec<u8> {
    std::fs::read(repository().join(name)).unwrap_or_else(|error| panic!("{name}: {error}"))
}

/// How far two pictures are apart: the mean difference of a channel, of 255.
fn distance(one: &Pixmap, other: &Pixmap) -> f64 {
    let sum: u64 = one
        .data()
        .iter()
        .zip(other.data())
        .map(|(a, b)| u64::from(a.abs_diff(*b)))
        .sum();
    #[allow(clippy::cast_precision_loss)]
    let mean = sum as f64 / one.data().len() as f64;
    mean
}

#[test]
fn every_file_of_the_icon_is_the_drawing_s() {
    let made = files(&repository()).unwrap();
    assert_eq!(made.len(), 8);
    for (name, bytes) in made {
        let kept = kept(name);
        if name.ends_with(".svg") {
            let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).replace("\r\n", "\n");
            assert_eq!(text(&kept), text(&bytes), "{name}: run paapeos-icons");
            continue;
        }
        // A renderer may round a pixel another way on another computer.
        let (kept, made) = (
            Pixmap::decode_png(&kept).unwrap(),
            Pixmap::decode_png(&bytes).unwrap(),
        );
        assert_eq!(
            (kept.width(), kept.height()),
            (made.width(), made.height()),
            "{name}"
        );
        let apart = distance(&kept, &made);
        assert!(apart < 1.0, "{name} is {apart} apart: run paapeos-icons");
    }
}

#[test]
fn the_letter_stays_inside_the_circle_every_launcher_keeps() {
    let made = files(&repository()).unwrap();
    for layer in ["ic_launcher_foreground.png", "ic_launcher_monochrome.png"] {
        let name = format!("packaging/android/src/main/res/mipmap-xxxhdpi/{layer}");
        let picture = Pixmap::decode_png(&made[name.as_str()]).unwrap();
        assert_eq!((picture.width(), picture.height()), (432, 432));
        // 108 units a side, of which a circle of 66 is always shown.
        let radius = 432.0 * 33.0 / 108.0;
        let mut letter = 0;
        for (at, pixel) in picture.pixels().iter().enumerate() {
            let white =
                pixel.alpha() == 255 && pixel.red().min(pixel.green()).min(pixel.blue()) > 240;
            if !white {
                continue;
            }
            letter += 1;
            #[allow(clippy::cast_precision_loss)]
            let (x, y) = ((at % 432) as f64 - 215.5, (at / 432) as f64 - 215.5);
            assert!(x.hypot(y) <= radius, "{layer}: the letter at {x}, {y}");
        }
        assert!(letter > 8000, "{layer}: {letter} pixels of letter");
    }
}

#[test]
fn the_shape_alone_has_no_ground() {
    let made = files(&repository()).unwrap();
    let picture = Pixmap::decode_png(
        &made["packaging/android/src/main/res/mipmap-xxxhdpi/ic_launcher_monochrome.png"],
    )
    .unwrap();
    let count = |wanted: fn(u8) -> bool| {
        let pixels = picture.pixels().iter();
        pixels.filter(|pixel| wanted(pixel.alpha())).count()
    };
    // Nothing, the moon (fainter) and the letter (full).
    let (clear, moon, letter) = (
        count(|alpha| alpha == 0),
        count(|alpha| (100..156).contains(&alpha)),
        count(|alpha| alpha == 255),
    );
    assert!(
        clear > 432 * 432 / 2 && moon > 4000 && letter > 8000,
        "{clear} {moon} {letter}"
    );
    assert_eq!(picture.pixel(0, 0).map(|pixel| pixel.alpha()), Some(0));
}

#[test]
fn the_television_s_pictures_take_the_mark() {
    let source = String::from_utf8(kept(SOURCE)).unwrap();
    let mark = mark(&source).unwrap();
    assert!(mark.starts_with("<defs>") && mark.contains("paapeos-p"));
    for drawing in ["banner.svg", "tile.svg"] {
        let drawing = String::from_utf8(kept(&format!("crates/paapeos-tv/art/{drawing}"))).unwrap();
        assert_eq!(drawing.matches(PLACE).count(), 1);
        rendered(drawing.replace(PLACE, &mark).as_bytes(), 64, 64).unwrap();
    }
    assert!(parts("<svg/>").unwrap_err().contains("<defs>"));
    // The ground Android paints under the upper layer is the drawing's.
    let ground = String::from_utf8(kept("packaging/android/src/main/res/values/icon.xml")).unwrap();
    assert!(source.contains("#08070f") && ground.contains("#08070F"));
}
