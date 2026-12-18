use super::*;

const SCREEN: Area = Area {
    x: 0,
    y: 0,
    width: 1920,
    height: 1080,
};
const RIGHT: Area = Area {
    x: 1920,
    y: 0,
    width: 2560,
    height: 1440,
};

fn placement(x: i32, y: i32, width: u32, height: u32) -> Placement {
    Placement {
        x,
        y,
        width,
        height,
        maximized: false,
        fullscreen: false,
    }
}

#[test]
fn a_place_on_a_screen_is_kept() {
    let fitted = placement(100, 80, 1280, 800).fit(&[SCREEN, RIGHT]);
    assert_eq!(fitted.position, Some((100, 80)));
    assert_eq!(fitted.size, (1280, 800));
    let on_the_right = placement(2000, 100, 1600, 1000).fit(&[SCREEN, RIGHT]);
    assert_eq!(on_the_right.position, Some((2000, 100)));
}

#[test]
fn a_place_on_a_screen_that_is_gone_is_dropped() {
    // The second screen was unplugged.
    let fitted = placement(2000, 100, 1600, 1000).fit(&[SCREEN]);
    assert_eq!(fitted.position, None, "the system places it");
    assert_eq!(fitted.size, (1600, 1000));
    // Barely a corner left on screen is as good as gone.
    assert_eq!(
        placement(1900, 1060, 800, 600).fit(&[SCREEN]).position,
        None
    );
}

#[test]
fn a_size_is_kept_within_reason() {
    assert_eq!(
        placement(0, 0, 10, 10).fit(&[SCREEN]).size,
        (MIN_WIDTH, MIN_HEIGHT)
    );
    assert_eq!(
        placement(0, 0, 9000, 9000).fit(&[SCREEN]).size,
        (1920, 1080)
    );
    // Without any screen known, only the minimum applies.
    assert_eq!(placement(0, 0, 9000, 9000).fit(&[]).size, (9000, 9000));
}

#[test]
fn maximised_and_full_screen_survive() {
    let mut kept = placement(0, 0, 1280, 800);
    kept.maximized = true;
    let fitted = kept.fit(&[SCREEN]);
    assert!(fitted.maximized && !fitted.fullscreen);
}

#[test]
fn it_is_written_and_read_back_and_a_bad_file_is_ignored() {
    let dir = std::env::temp_dir().join(format!("paapeos-desktop-place-{}", std::process::id()));
    let path = dir.join("desktop.toml");
    assert_eq!(Placement::load(&path), None, "nothing written yet");
    let kept = placement(-50, 20, 1024, 700);
    kept.save(&path).unwrap();
    assert_eq!(Placement::load(&path), Some(kept));
    std::fs::write(&path, "window = 3").unwrap();
    assert_eq!(Placement::load(&path), None);
    std::fs::remove_dir_all(&dir).unwrap();
}
