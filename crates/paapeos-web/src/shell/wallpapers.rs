//! The built-in wallpapers of the visual shell, drawn here as SVG: paapeOS's
//! own drawings, made by code from a fixed seed, with no letters, marks,
//! images nor real places. The lower third is always calm: that is where
//! the names sit.

use paapeos_core::shell::theme::WallpaperName;
use std::fmt::Write;

/// A small seeded generator, so a drawing is the same every time.
struct Seed(u32);

impl Seed {
    fn next(&mut self) -> f64 {
        self.0 = self.0.wrapping_add(0x6D2B_79F5);
        let s = self.0;
        let mut t = (s ^ (s >> 15)).wrapping_mul(1 | s);
        t = t.wrapping_add((t ^ (t >> 7)).wrapping_mul(61 | t)) ^ t;
        f64::from(t ^ (t >> 14)) / 4_294_967_296.0
    }

    fn between(&mut self, a: f64, b: f64) -> f64 {
        a + (b - a) * self.next()
    }

    fn whole(&mut self, a: f64, b: f64) -> i64 {
        // Small drawing coordinates: the cast cannot lose anything.
        #[allow(clippy::cast_possible_truncation)]
        let value = self.between(a, b).round() as i64;
        value
    }

    fn pick<'a>(&mut self, list: &[&'a str]) -> &'a str {
        // Within the list's length: the cast cannot lose anything.
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let index = (self.next() * list.len() as f64) as usize;
        list[index.min(list.len() - 1)]
    }
}

/// A number with at most one decimal, as short as it can be written.
fn n(value: f64) -> String {
    let rounded = (value * 10.0).round() / 10.0;
    if rounded.fract() == 0.0 {
        format!("{rounded:.0}")
    } else {
        format!("{rounded:.1}")
    }
}

const OPEN: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="1440" height="900" viewBox="0 0 1440 900" preserveAspectRatio="xMidYMid slice">"#;

/// The SVG of a wallpaper, in its light or dark variant.
#[must_use]
pub(crate) fn svg(name: WallpaperName, dark: bool) -> String {
    match name {
        WallpaperName::Tide | WallpaperName::Dune => waves(name == WallpaperName::Tide, dark),
        WallpaperName::Mist => mist(dark),
        // The painted ones are served as their pictures: this is what stands
        // for them where only a drawing is asked for.
        WallpaperName::City
        | WallpaperName::CityDay
        | WallpaperName::CityBlue
        | WallpaperName::CityGraphite => city(dark),
        WallpaperName::Horizon
        | WallpaperName::Circuit
        | WallpaperName::Pane
        | WallpaperName::Orbit => neon(name, dark),
    }
}

/// `name-light.svg` or `name-dark.svg`.
pub(crate) fn from_file(file: &str) -> Option<(WallpaperName, bool)> {
    let stem = file.strip_suffix(".svg")?;
    let (name, variant) = stem.rsplit_once('-')?;
    let dark = match variant {
        "light" => false,
        "dark" => true,
        _ => return None,
    };
    Some((WallpaperName::parse(name)?, dark))
}

fn waves(tide: bool, dark: bool) -> String {
    struct P {
        sky: [&'static str; 3],
        glow: &'static str,
        go: f64,
        sun: &'static str,
        so: f64,
        layers: [&'static str; 5],
    }
    let p = match (tide, dark) {
        (true, true) => P {
            sky: ["#0a1320", "#0d2230", "#10303c"],
            glow: "#2a8f8a",
            go: 0.5,
            sun: "#bfeee6",
            so: 0.16,
            layers: ["#0f3542", "#0e404c", "#0c4a55", "#0a545e", "#085d66"],
        },
        (true, false) => P {
            sky: ["#f6eee4", "#f3e6da", "#e3eeee"],
            glow: "#ffd2a8",
            go: 0.95,
            sun: "#fff6ea",
            so: 0.9,
            layers: ["#cfe7e6", "#b7dcdc", "#9ed0d2", "#86c4c8", "#70b8be"],
        },
        (false, true) => P {
            sky: ["#15101a", "#231824", "#3a2226"],
            glow: "#c2553a",
            go: 0.42,
            sun: "#ffd9b0",
            so: 0.14,
            layers: ["#3d2428", "#46282a", "#4e2c2b", "#57302c", "#5f342d"],
        },
        (false, false) => P {
            sky: ["#f4ecf0", "#f8e6da", "#f7dcc4"],
            glow: "#ffc79a",
            go: 0.9,
            sun: "#fff3e2",
            so: 0.95,
            layers: ["#f3d3b6", "#eec5a4", "#e8b792", "#e1a981", "#d99c72"],
        },
    };
    let paths: [&str; 5] = if tide {
        [
            "M0,560 C220,500 420,612 700,560 S1180,468 1440,540 V900 H0Z",
            "M0,640 C260,598 520,702 800,640 S1240,578 1440,630 V900 H0Z",
            "M0,716 C300,670 560,762 860,716 S1260,668 1440,702 V900 H0Z",
            "M0,786 C280,750 620,822 900,780 S1300,748 1440,776 V900 H0Z",
            "M0,850 C320,824 640,882 940,850 S1320,828 1440,846 V900 H0Z",
        ]
    } else {
        [
            "M0,600 C320,470 620,520 900,610 S1300,640 1440,560 V900 H0Z",
            "M0,690 C240,640 520,560 820,660 S1220,720 1440,640 V900 H0Z",
            "M0,740 C360,700 600,660 900,730 S1280,770 1440,720 V900 H0Z",
            "M0,800 C300,760 700,750 980,800 S1320,820 1440,790 V900 H0Z",
            "M0,856 C380,830 660,838 960,858 S1340,862 1440,848 V900 H0Z",
        ]
    };
    let (sx, sy) = if tide { (1130, 310) } else { (300, 380) };
    let mut out = String::from(OPEN);
    let _ = write!(
        out,
        r#"<defs><linearGradient id="s" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="{}"/><stop offset=".5" stop-color="{}"/><stop offset="1" stop-color="{}"/></linearGradient><radialGradient id="g" cx="{sx}" cy="{sy}" r="560" gradientUnits="userSpaceOnUse"><stop offset="0" stop-color="{}" stop-opacity="{}"/><stop offset="1" stop-color="{}" stop-opacity="0"/></radialGradient><filter id="b"><feGaussianBlur stdDeviation="1.2"/></filter><filter id="sb" x="-50%" y="-50%" width="200%" height="200%"><feGaussianBlur stdDeviation="5"/></filter></defs><rect width="1440" height="900" fill="url(#s)"/><rect width="1440" height="900" fill="url(#g)"/><circle cx="{sx}" cy="{sy}" r="58" fill="{}" opacity="{}" filter="url(#sb)"/><g filter="url(#b)">"#,
        p.sky[0], p.sky[1], p.sky[2], p.glow, p.go, p.glow, p.sun, p.so
    );
    for (d, fill) in paths.iter().zip(p.layers) {
        let _ = write!(out, r#"<path d="{d}" fill="{fill}"/>"#);
    }
    out.push_str("</g></svg>");
    out
}

fn mist(dark: bool) -> String {
    let b = if dark {
        ["#22365c", "#3a2a5e", "#12424a", "#0c1018"]
    } else {
        ["#d7e4fb", "#e9dcf8", "#cfeeea", "#eef1f6"]
    };
    let mut out = String::from(OPEN);
    let _ = write!(
        out,
        r#"<defs><radialGradient id="a" cx=".18" cy=".2" r=".7"><stop offset="0" stop-color="{0}"/><stop offset=".6" stop-color="{0}" stop-opacity="0"/></radialGradient><radialGradient id="b" cx=".86" cy=".3" r=".66"><stop offset="0" stop-color="{1}"/><stop offset=".62" stop-color="{1}" stop-opacity="0"/></radialGradient><radialGradient id="c" cx=".6" cy="1" r=".8"><stop offset="0" stop-color="{2}"/><stop offset=".6" stop-color="{2}" stop-opacity="0"/></radialGradient></defs><rect width="1440" height="900" fill="{3}"/><rect width="1440" height="900" fill="url(#a)"/><rect width="1440" height="900" fill="url(#b)"/><rect width="1440" height="900" fill="url(#c)"/></svg>"#,
        b[0], b[1], b[2], b[3]
    );
    out
}

fn stops(list: &[(&str, &str, Option<f64>)]) -> String {
    list.iter()
        .map(|(offset, colour, alpha)| match alpha {
            Some(alpha) => {
                format!(r#"<stop offset="{offset}" stop-color="{colour}" stop-opacity="{alpha}"/>"#)
            }
            None => format!(r#"<stop offset="{offset}" stop-color="{colour}"/>"#),
        })
        .collect()
}

/// Horizon, Circuit, Pane and Orbit.
#[allow(clippy::too_many_lines)]
fn neon(name: WallpaperName, dark: bool) -> String {
    let mut seed = Seed(match name {
        WallpaperName::Horizon => 7,
        WallpaperName::Circuit => 41,
        WallpaperName::Pane => 93,
        _ => 12,
    });
    let strength = if dark { 1.0 } else { 0.8 };
    let mut o: Vec<String> = Vec::new();
    let neon_line = |o: &mut Vec<String>, d: &str, c: &str, w: f64, a: f64| {
        o.push(format!(
            r#"<g fill="none" stroke="{c}" stroke-linecap="round" stroke-linejoin="round"><path d="{d}" stroke-width="{}" opacity="{}" filter="url(#h)"/><path d="{d}" stroke-width="{}" opacity="{}"/></g>"#,
            n(w * 4.0),
            n(0.5 * a * strength),
            n(w),
            n(a * strength)
        ));
    };
    let light = |o: &mut Vec<String>, x: f64, y: f64, rx: f64, ry: f64, c: &str, a: f64| {
        o.push(format!(
            r#"<ellipse cx="{}" cy="{}" rx="{}" ry="{}" fill="{c}" opacity="{a}" filter="url(#n)"/>"#,
            n(x),
            n(y),
            n(rx),
            n(ry)
        ));
    };
    let (sky, neons): ([&str; 4], Vec<&str>) = match (name, dark) {
        (WallpaperName::Horizon, true) => (
            ["#0d0820", "#241b45", "#6a2470", "#1a1030"],
            vec!["#ff7edb", "#36f9f6", "#fede5d", "#f97e72"],
        ),
        (WallpaperName::Horizon, false) => (
            ["#dfe3fb", "#f0dcf3", "#ffdccf", "#eee4f6"],
            vec!["#e89ad0", "#7fcfd6", "#ffe6a8", "#ffb5a5"],
        ),
        (WallpaperName::Circuit, true) => (
            ["#0c0e11", "#12171b", "#0f1c22", "#0b0d10"],
            vec!["#5ef1ff", "#ff5ef1", "#5ea1ff", "#bd5eff"],
        ),
        (WallpaperName::Circuit, false) => (
            ["#f2f6f8", "#eaf1f4", "#e2eef1", "#f1f5f7"],
            vec!["#5cc3cf", "#d98fd2", "#86aee6", "#b79be0"],
        ),
        (WallpaperName::Pane, true) => (
            ["#0f1019", "#1a1b2e", "#262a4a", "#12131c"],
            vec!["#7aa2f7", "#bb9af7", "#f7768e", "#2ac3de", "#ff9e64"],
        ),
        (WallpaperName::Pane, false) => (
            ["#e6eaf6", "#dfe5f7", "#ebe2f3", "#eff1f7"],
            vec!["#a9c0f5", "#cdb9f4", "#f5b8c4", "#a3dbe6", "#fbcfae"],
        ),
        (_, true) => (
            ["#0a0712", "#161024", "#221432", "#0d0916"],
            vec!["#fc199a", "#61e2ff", "#af6df9", "#ffcc00"],
        ),
        (_, false) => (
            ["#ece8f7", "#f1e6f3", "#fbe6ec", "#f1eef8"],
            vec!["#eb8fc0", "#8ccbe0", "#bda0ea", "#ecd183"],
        ),
    };
    let mut extra = String::new();
    o.push(r#"<rect width="1440" height="900" fill="url(#c)"/>"#.to_string());
    match name {
        WallpaperName::Horizon => {
            let (floor, ridges) = if dark {
                ("#120a22", ["#2a1747", "#1a0f30"])
            } else {
                ("#eee6f6", ["#d9c9ea", "#e4d8f0"])
            };
            for _ in 0..90 {
                let (x, y, r, a) = (
                    seed.between(0.0, 1440.0),
                    seed.between(0.0, 300.0),
                    seed.between(0.5, 1.6),
                    seed.between(0.2, 0.8),
                );
                o.push(format!(
                    r##"<circle cx="{}" cy="{}" r="{}" fill="#fff" opacity="{}"/>"##,
                    n(x),
                    n(y),
                    n(r),
                    n(a)
                ));
            }
            light(
                &mut o,
                720.0,
                470.0,
                760.0,
                130.0,
                neons[0],
                if dark { 0.5 } else { 0.55 },
            );
            light(
                &mut o,
                720.0,
                360.0,
                320.0,
                260.0,
                neons[3],
                if dark { 0.35 } else { 0.5 },
            );
            let _ = write!(
                extra,
                r##"<linearGradient id="q" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="{}"/><stop offset=".55" stop-color="{}"/><stop offset="1" stop-color="{}"/></linearGradient><mask id="m"><rect width="1440" height="900" fill="#fff"/>"##,
                neons[2], neons[3], neons[0]
            );
            for (y, h) in [(372, 4), (396, 6), (422, 8), (450, 10), (480, 13)] {
                let _ = write!(
                    extra,
                    r##"<rect x="480" y="{y}" width="480" height="{h}" fill="#000"/>"##
                );
            }
            extra.push_str("</mask>");
            o.push(r#"<circle cx="720" cy="350" r="168" fill="url(#q)" mask="url(#m)"/>"#.into());
            let mut ridge = |o: &mut Vec<String>, y: f64, h: f64, c: &str, line: Option<&str>| {
                let mut d = format!("M-20 560V{}", n(y));
                let mut x = -20.0;
                while x < 1460.0 {
                    x += seed.between(44.0, 96.0);
                    let p = (x - 720.0).abs() / 720.0;
                    let _ = write!(
                        d,
                        "L{} {}",
                        n(x),
                        n(y - seed.between(0.2, 1.0) * h * (0.25 + p))
                    );
                }
                o.push(format!(r#"<path d="{d}L1460 560z" fill="{c}"/>"#));
                if let Some(line) = line {
                    let open = d.replacen("M-20 560V", "M-20 ", 1);
                    neon_line(o, &open, line, 1.4, 0.7);
                }
            };
            ridge(&mut o, 512.0, 150.0, ridges[0], None);
            ridge(&mut o, 530.0, 100.0, ridges[1], Some(neons[1]));
            o.push(format!(
                r#"<rect y="528" width="1440" height="372" fill="{floor}"/>"#
            ));
            let mut grid = String::new();
            for i in -22..=22 {
                let _ = write!(grid, "M{} 530L{} 900", 720 + i * 34, 720 + i * 210);
            }
            for k in 0..12 {
                let y = 530.0 + 370.0 * (f64::from(k) / 11.0).powf(2.1);
                let _ = write!(grid, "M0 {}H1440", n(y));
            }
            o.push(format!(
                r#"<g fill="none" stroke="{}"><path d="{grid}" stroke-width="5" opacity="{}" filter="url(#h)"/><path d="{grid}" stroke-width="1.3" opacity="{}"/></g>"#,
                neons[0],
                if dark { 0.28 } else { 0.25 },
                if dark { 0.5 } else { 0.55 }
            ));
            neon_line(&mut o, "M0 530H1440", neons[1], 2.0, 0.9);
        }
        WallpaperName::Circuit => {
            let trace = if dark { "#2c3942" } else { "#cbd8de" };
            light(
                &mut o,
                1020.0,
                260.0,
                460.0,
                260.0,
                neons[0],
                if dark { 0.16 } else { 0.35 },
            );
            light(
                &mut o,
                380.0,
                420.0,
                420.0,
                240.0,
                neons[1],
                if dark { 0.12 } else { 0.3 },
            );
            let (mut faint, mut nodes) = (String::new(), String::new());
            let mut strong: Vec<(String, i64, i64)> = Vec::new();
            for i in 0..74 {
                let mut x = seed.whole(0.0, 72.0) * 20;
                let mut y = seed.whole(0.0, 45.0) * 20;
                let mut d = format!("M{x} {y}");
                let mut vertical = seed.next() < 0.5;
                let dx = if seed.next() < 0.5 { 20 } else { -20 };
                let dy = if seed.next() < 0.5 { 20 } else { -20 };
                for k in 0..3 {
                    let l = seed.whole(2.0, 9.0);
                    if vertical {
                        y += l * dy;
                        let _ = write!(d, "V{y}");
                    } else {
                        x += l * dx;
                        let _ = write!(d, "H{x}");
                    }
                    if k < 2 {
                        x += dx;
                        y += dy;
                        let _ = write!(d, "L{x} {y}");
                    }
                    vertical = !vertical;
                }
                if i % 8 == 0 && y < 560 {
                    strong.push((d, x, y));
                } else {
                    faint.push_str(&d);
                    let _ = write!(nodes, "M{} {y}a4 4 0 1 0 8 0a4 4 0 1 0-8 0", x - 4);
                }
            }
            o.push(format!(
                r#"<path d="{faint}" fill="none" stroke="{trace}" stroke-width="2" stroke-linejoin="round"/><path d="{nodes}" fill="{}" stroke="{trace}" stroke-width="2"/>"#,
                if dark { "#0c0e11" } else { "#f2f6f8" }
            ));
            for (i, (d, x, y)) in strong.iter().enumerate() {
                let c = neons[i % 4];
                neon_line(&mut o, d, c, 2.0, 0.85);
                o.push(format!(r#"<circle cx="{x}" cy="{y}" r="5" fill="{c}"/>"#));
            }
            let (cx, cy, s) = (620, 250, 200);
            let mut pins = String::new();
            for i in 0..8 {
                let q = 22 + i * 22;
                let _ = write!(
                    pins,
                    "M{} {cy}v-22M{} {}v22M{cx} {}h-22M{} {}h22",
                    cx + q,
                    cx + q,
                    cy + s,
                    cy + q,
                    cx + s,
                    cy + q
                );
            }
            neon_line(&mut o, &pins, neons[2], 2.0, 0.6);
            o.push(format!(
                r#"<rect x="{cx}" y="{cy}" width="{s}" height="{s}" rx="18" fill="{}"/>"#,
                if dark { "#101519" } else { "#f8fbfc" }
            ));
            neon_line(
                &mut o,
                &format!(
                    "M{} {cy}h{}q18 0 18 18v{}q0 18-18 18h{}q-18 0-18-18v{}q0-18 18-18z",
                    cx + 18,
                    s - 36,
                    s - 36,
                    36 - s,
                    36 - s
                ),
                neons[0],
                2.2,
                0.95,
            );
            neon_line(
                &mut o,
                &format!(
                    "M{} {}a38 38 0 1 1 76 0a38 38 0 1 1-76 0M{} {}v28M{} {}v28M{} {}h28M{} {}h28",
                    cx + 62,
                    cy + 100,
                    cx + 100,
                    cy + 34,
                    cx + 100,
                    cy + 138,
                    cx + 34,
                    cy + 100,
                    cx + 138,
                    cy + 100
                ),
                neons[1],
                2.0,
                0.9,
            );
        }
        WallpaperName::Pane => {
            let water = if dark { "#dfe8ff" } else { "#ffffff" };
            light(
                &mut o,
                500.0,
                330.0,
                420.0,
                200.0,
                neons[0],
                if dark { 0.35 } else { 0.5 },
            );
            light(
                &mut o,
                1010.0,
                380.0,
                420.0,
                180.0,
                neons[1],
                if dark { 0.32 } else { 0.5 },
            );
            light(
                &mut o,
                760.0,
                560.0,
                620.0,
                70.0,
                neons[2],
                if dark { 0.25 } else { 0.4 },
            );
            for _ in 0..58 {
                let r = seed.between(12.0, 54.0);
                let y = 470.0 + (seed.next() + seed.next() - 1.0) * 240.0;
                let x = seed.between(-20.0, 1460.0);
                let c = seed.pick(&neons);
                let a = seed.between(0.12, 0.5) * if dark { 1.0 } else { 0.9 };
                o.push(format!(
                    r#"<circle cx="{}" cy="{}" r="{}" fill="{c}" opacity="{}" filter="url(#{})"/>"#,
                    n(x),
                    n(y),
                    n(r),
                    (a * 100.0).round() / 100.0,
                    if r > 34.0 { "h" } else { "f" }
                ));
            }
            let (mut threads, mut drops, mut shine) = (String::new(), String::new(), String::new());
            for i in 0..250 {
                let (x, y, r) = (
                    seed.between(0.0, 1440.0),
                    seed.between(0.0, 880.0),
                    seed.between(1.0, 4.6),
                );
                let _ = write!(
                    drops,
                    "M{} {}a{} {} 0 1 0 {} 0a{} {} 0 1 0 {} 0",
                    n(x - r),
                    n(y),
                    n(r),
                    n(r * 1.25),
                    n(2.0 * r),
                    n(r),
                    n(r * 1.25),
                    n(-2.0 * r)
                );
                if r > 2.6 {
                    let _ = write!(shine, "M{} {}h.1", n(x - r * 0.4), n(y - r * 0.5));
                }
                if i % 9 == 0 {
                    let (a, b, c, d) = (
                        seed.between(-5.0, 5.0),
                        -seed.between(30.0, 70.0),
                        seed.between(-4.0, 4.0),
                        -seed.between(90.0, 210.0),
                    );
                    let _ = write!(
                        threads,
                        "M{} {}q{} {} {} {}",
                        n(x),
                        n(y),
                        n(a),
                        n(b),
                        n(c),
                        n(d)
                    );
                }
            }
            o.push(format!(
                r##"<path d="{threads}" fill="none" stroke="{water}" stroke-width="2.6" stroke-linecap="round" opacity="{}"/><path d="{drops}" fill="{water}" opacity="{}"/><path d="{shine}" stroke="#fff" stroke-width="1.8" stroke-linecap="round" opacity="{}"/>"##,
                if dark { 0.1 } else { 0.5 },
                if dark { 0.2 } else { 0.6 },
                if dark { 0.6 } else { 0.9 }
            ));
        }
        _ => {
            let (planet, star) = if dark {
                (["#5a2a86", "#160c26"], "#e8e4ff")
            } else {
                (["#e3cff3", "#f7eef9"], "#b9abd2")
            };
            for _ in 0..190 {
                let (x, y, r, a) = (
                    seed.between(0.0, 1440.0),
                    seed.between(0.0, 900.0),
                    seed.between(0.5, 1.7),
                    seed.between(0.15, 0.85),
                );
                o.push(format!(
                    r#"<circle cx="{}" cy="{}" r="{}" fill="{star}" opacity="{}"/>"#,
                    n(x),
                    n(y),
                    n(r),
                    n(a)
                ));
            }
            light(
                &mut o,
                820.0,
                320.0,
                520.0,
                240.0,
                neons[2],
                if dark { 0.34 } else { 0.5 },
            );
            light(
                &mut o,
                520.0,
                470.0,
                360.0,
                120.0,
                neons[0],
                if dark { 0.22 } else { 0.4 },
            );
            let _ = write!(
                extra,
                r#"<radialGradient id="q" cx=".34" cy=".28" r=".85"><stop offset="0" stop-color="{}"/><stop offset="1" stop-color="{}"/></radialGradient>"#,
                planet[0], planet[1]
            );
            let ring =
                |o: &mut Vec<String>, rx: f64, ry: f64, c: &str, w: f64, a: f64, front: bool| {
                    let d = format!(
                        "M{} 340a{} {} 0 0 {} {} 0",
                        n(720.0 - rx),
                        n(rx),
                        n(ry),
                        if front { 0 } else { 1 },
                        n(2.0 * rx)
                    );
                    neon_line(o, &d, c, w, a);
                };
            o.push(r#"<g transform="rotate(-16 720 340)">"#.into());
            ring(&mut o, 300.0, 62.0, neons[1], 2.4, 0.5, false);
            ring(&mut o, 340.0, 74.0, neons[0], 1.6, 0.45, false);
            o.push(r#"<circle cx="720" cy="340" r="150" fill="url(#q)"/>"#.into());
            neon_line(&mut o, "M576 300A150 150 0 0 1 790 207", neons[0], 2.4, 0.9);
            ring(&mut o, 300.0, 62.0, neons[1], 2.4, 0.95, true);
            ring(&mut o, 340.0, 74.0, neons[0], 1.6, 0.8, true);
            o.push(format!(
                r#"<circle cx="1034" cy="368" r="9" fill="{}"/></g>"#,
                neons[3]
            ));
        }
    }
    o.push(r#"<rect y="500" width="1440" height="400" fill="url(#p)"/>"#.into());
    let b = sky[3];
    let mut out = String::from(OPEN);
    let _ = write!(
        out,
        r#"<defs><linearGradient id="c" x1="0" y1="0" x2="0" y2="1">{}</linearGradient><linearGradient id="p" x1="0" y1="0" x2="0" y2="1">{}</linearGradient><filter id="n" x="-60%" y="-120%" width="220%" height="340%"><feGaussianBlur stdDeviation="70"/></filter><filter id="h" x="-40%" y="-40%" width="180%" height="180%"><feGaussianBlur stdDeviation="7"/></filter><filter id="f" x="-40%" y="-40%" width="180%" height="180%"><feGaussianBlur stdDeviation="2"/></filter>{extra}</defs>"#,
        stops(&[
            ("0", sky[0], None),
            (".3", sky[1], None),
            (".58", sky[2], None),
            ("1", b, None)
        ]),
        stops(&[
            ("0", b, Some(0.0)),
            (".35", b, Some(0.62)),
            ("1", b, Some(0.8))
        ]),
    );
    out.push_str(&o.concat());
    out.push_str("</svg>");
    out
}

/// A night (or hazy day) city in the rain.
#[allow(clippy::too_many_lines)]
fn city(dark: bool) -> String {
    struct P {
        sky: [&'static str; 4],
        haze: &'static str,
        haze2: &'static str,
        layers: [&'static str; 4],
        windows: [&'static str; 4],
        light: f64,
        floor: &'static str,
        rain: &'static str,
        rain_a: f64,
        neons: [&'static str; 4],
    }
    let p = if dark {
        P {
            sky: ["#04040d", "#0d0a26", "#2c1150", "#5d1a5e"],
            haze: "#ff2f92",
            haze2: "#1fb8ff",
            layers: ["#2b1a52", "#1c1240", "#110c2b", "#090717"],
            windows: ["#ffb668", "#37e2ff", "#ff6bb5", "#b9c6ff"],
            light: 1.0,
            floor: "#05040d",
            rain: "#cfe3ff",
            rain_a: 0.15,
            neons: ["#ff2f92", "#27e3ff", "#9b6bff", "#ff8a3d"],
        }
    } else {
        P {
            sky: ["#c9d6f1", "#dcd5ee", "#f3d4e2", "#fbe4d6"],
            haze: "#ffd9ea",
            haze2: "#d5ecff",
            layers: ["#cfc6e4", "#beb3da", "#b0a6d0", "#a69dc9"],
            windows: ["#fff1d8", "#e4f8ff", "#ffe3f0", "#ffffff"],
            light: 0.55,
            floor: "#b3abd3",
            rain: "#7d7fae",
            rain_a: 0.16,
            neons: ["#e0428f", "#1f9fc4", "#7f5bd6", "#e07a3a"],
        }
    };
    let mut seed = Seed(20261);
    let mut o: Vec<String> = Vec::new();
    // Lit windows, kept per colour (bright and dim) until a layer is done.
    let mut lit: [(String, String); 4] = Default::default();
    let flush = |o: &mut Vec<String>, lit: &mut [(String, String); 4]| {
        for (i, (bright, dim)) in lit.iter_mut().enumerate() {
            if !bright.is_empty() {
                o.push(format!(
                    r#"<path d="{bright}" fill="{}" opacity="{:.2}"/>"#,
                    p.windows[i],
                    0.85 * p.light
                ));
            }
            if !dim.is_empty() {
                o.push(format!(
                    r#"<path d="{dim}" fill="{}" opacity="{:.2}"/>"#,
                    p.windows[i],
                    0.4 * p.light
                ));
            }
            bright.clear();
            dim.clear();
        }
    };
    let haze = |o: &mut Vec<String>, cx: i64, cy: i64, rx: i64, ry: i64, c: &str, a: f64| {
        o.push(format!(
            r#"<ellipse cx="{cx}" cy="{cy}" rx="{rx}" ry="{ry}" fill="{c}" opacity="{a}" filter="url(#n)"/>"#
        ));
    };
    let neon = |o: &mut Vec<String>, d: &str, c: &str, w: f64, a: f64| {
        o.push(format!(
            r##"<g fill="none" stroke-linecap="round" stroke-linejoin="round"><path d="{d}" stroke="{c}" stroke-width="{}" opacity="{:.2}" filter="url(#h)"/><path d="{d}" stroke="{c}" stroke-width="{}" opacity="{a}"/><path d="{d}" stroke="#fff" stroke-width="{:.1}" opacity="{:.2}"/></g>"##,
            n(w * 3.2),
            0.55 * a * p.light,
            n(w),
            w * 0.34,
            0.75 * a
        ));
    };
    let row = |o: &mut Vec<String>,
               seed: &mut Seed,
               lit: &mut [(String, String); 4],
               colour: &str,
               y0: f64,
               y1: f64,
               w0: f64,
               w1: f64,
               gap: f64,
               windows: bool| {
        let mut d = String::new();
        let mut x: i64 = -30;
        while x < 1470 {
            let w = seed.whole(w0, w1);
            let y = seed.whole(y0, y1);
            let k = seed.next();
            if k < 0.34 {
                let _ = write!(d, "M{x} 900V{y}h{w}V900z");
            } else if k < 0.62 {
                #[allow(clippy::cast_precision_loss)]
                let s = seed.whole(w as f64 * 0.18, w as f64 * 0.32);
                let h = seed.whole(14.0, 46.0);
                let _ = write!(d, "M{x} 900V{}h{s}V{y}h{}v{h}h{s}V900z", y + h, w - 2 * s);
            } else if k < 0.82 {
                let _ = write!(
                    d,
                    "M{x} 900V{}L{} {y}V900z",
                    y + seed.whole(16.0, 44.0),
                    x + w
                );
            } else {
                #[allow(clippy::cast_precision_loss, clippy::cast_possible_truncation)]
                let m = (x as f64 + w as f64 * seed.between(0.3, 0.7)).round() as i64;
                let _ = write!(
                    d,
                    "M{x} 900V{y}h{w}V900zM{} {y}v-{}h3V{y}z",
                    n(m as f64 - 1.5),
                    seed.whole(30.0, 84.0)
                );
            }
            if windows {
                let columns = (w - 14) / 9;
                let rows = (600 - y - 46) / 12;
                let alive = [0.06, 0.12, 0.2, 0.3][((seed.next() * 4.0) as usize).min(3)];
                let tone = ((seed.next() * 4.0) as usize).min(3);
                for r in 0..rows.max(0) {
                    let on = seed.next() < 0.06;
                    for i in 0..columns.max(0) {
                        #[allow(clippy::cast_precision_loss)]
                        let chance = if on {
                            0.8
                        } else {
                            alive * (1.0 - r as f64 / rows as f64 * 0.75)
                        };
                        if seed.next() < chance {
                            let path =
                                format!("M{} {}h4.5v5h-4.5z", x + 8 + i * 9, y + 46 + r * 12);
                            if seed.next() < 0.35 {
                                lit[tone].0.push_str(&path);
                            } else {
                                lit[tone].1.push_str(&path);
                            }
                        }
                    }
                }
            }
            #[allow(clippy::cast_precision_loss)]
            {
                x += w + seed.whole(-gap * 0.5, gap);
            }
        }
        o.push(format!(r#"<path d="{d}" fill="{colour}"/>"#));
    };
    let marks = |k: usize, x: f64, y: f64, s: f64| -> String {
        match k {
            0 => format!(
                "M{} {}h{}M{} {}h{}M{} {}h{}",
                n(x),
                n(y),
                n(s),
                n(x),
                n(y + s * 0.4),
                n(s * 0.6),
                n(x),
                n(y + s * 0.8),
                n(s)
            ),
            1 => format!(
                "M{} {}a{} {} 0 1 0 .1 0z",
                n(x + s / 2.0),
                n(y),
                n(s * 0.42),
                n(s * 0.42)
            ),
            2 => format!(
                "M{} {}L{} {}L{} {}z",
                n(x),
                n(y + s * 0.8),
                n(x + s / 2.0),
                n(y),
                n(x + s),
                n(y + s * 0.8)
            ),
            3 => format!(
                "M{} {}l{} {}l{} {}M{} {}l{} {}l{} {}",
                n(x),
                n(y),
                n(s / 2.0),
                n(s * 0.4),
                n(s / 2.0),
                n(-s * 0.4),
                n(x),
                n(y + s * 0.45),
                n(s / 2.0),
                n(s * 0.4),
                n(s / 2.0),
                n(-s * 0.4)
            ),
            4 => format!(
                "M{} {}q{} {} {} 0t{} 0",
                n(x),
                n(y + s * 0.4),
                n(s / 4.0),
                n(-s * 0.6),
                n(s / 2.0),
                n(s / 2.0)
            ),
            _ => format!("M{} {}h{}v{}h{}z", n(x), n(y), n(s), n(s * 0.8), n(-s)),
        }
    };
    let sign = |o: &mut Vec<String>,
                seed: &mut Seed,
                x: f64,
                y: f64,
                w: f64,
                count: usize,
                c: &str,
                c2: &str| {
        let s = w - 16.0;
        #[allow(clippy::cast_precision_loss)]
        let h = count as f64 * (s + 7.0) + 11.0;
        o.push(format!(
            r#"<rect x="{}" y="{}" width="{}" height="{}" rx="5" fill="{}" opacity="{}"/>"#,
            n(x),
            n(y),
            n(w),
            n(h),
            if dark { "#0a0718" } else { "#f4eefc" },
            if dark { 0.82 } else { 0.7 }
        ));
        neon(
            o,
            &format!(
                "M{} {}h{}q4 0 4 4v{}q0 4-4 4h{}q-4 0-4-4v{}q0-4 4-4z",
                n(x + 4.0),
                n(y),
                n(w - 8.0),
                n(h - 8.0),
                n(-(w - 8.0)),
                n(-(h - 8.0))
            ),
            c,
            2.0,
            0.9,
        );
        let mut last = usize::MAX;
        for i in 0..count {
            let mut k;
            loop {
                k = ((seed.next() * 6.0) as usize).min(5);
                if k != last {
                    break;
                }
            }
            last = k;
            #[allow(clippy::cast_precision_loss)]
            let top = y + 10.0 + i as f64 * (s + 7.0);
            neon(
                o,
                &marks(k, x + 8.0, top, s),
                if i % 2 == 1 { c2 } else { c },
                2.6,
                0.95,
            );
        }
    };

    o.push(r#"<rect width="1440" height="900" fill="url(#c)"/>"#.into());
    haze(
        &mut o,
        930,
        500,
        620,
        190,
        p.haze,
        if dark { 0.42 } else { 0.75 },
    );
    haze(
        &mut o,
        330,
        470,
        420,
        130,
        p.haze2,
        if dark { 0.22 } else { 0.7 },
    );
    o.push(r#"<circle cx="962" cy="300" r="150" fill="url(#o)"/><circle cx="962" cy="300" r="136" fill="none" stroke="url(#a)" stroke-width="9" opacity=".5" filter="url(#h)"/><circle cx="962" cy="300" r="136" fill="none" stroke="url(#a)" stroke-width="2.4" opacity=".95"/>"#.into());
    row(
        &mut o,
        &mut seed,
        &mut lit,
        p.layers[0],
        330.0,
        480.0,
        34.0,
        78.0,
        10.0,
        false,
    );
    haze(
        &mut o,
        720,
        560,
        900,
        60,
        p.haze,
        if dark { 0.28 } else { 0.6 },
    );
    row(
        &mut o,
        &mut seed,
        &mut lit,
        p.layers[1],
        300.0,
        500.0,
        48.0,
        104.0,
        22.0,
        true,
    );
    flush(&mut o, &mut lit);
    haze(
        &mut o,
        1020,
        610,
        700,
        56,
        p.haze2,
        if dark { 0.16 } else { 0.6 },
    );
    o.push(format!(
        r#"<path d="M-20 596C280 556 520 600 800 566S1260 520 1460 552v13C1260 534 1060 552 800 580S280 572-20 610z" fill="{}"/>"#,
        p.layers[2]
    ));
    neon(
        &mut o,
        "M-20 594C280 554 520 598 800 564S1260 518 1460 550",
        p.neons[0],
        1.8,
        0.75,
    );
    let tower = |o: &mut Vec<String>,
                 seed: &mut Seed,
                 lit: &mut [(String, String); 4],
                 x: i64,
                 y: i64,
                 w: i64,
                 step: i64| {
        #[allow(clippy::cast_precision_loss)]
        let wf = w as f64;
        o.push(format!(
            r#"<path d="M{x} 900V{}h{}V{y}h{}v{step}h{}V900z" fill="{}"/>"#,
            y + step,
            n(wf * 0.22),
            n(wf * 0.56),
            n(wf * 0.22),
            p.layers[2]
        ));
        let tone = ((seed.next() * 4.0) as usize).min(3);
        let columns = (w - 20) / 11;
        let rows = (560 - y - step) / 15;
        for r in 0..=rows {
            let busy = seed.next() < 0.12;
            for i in 0..columns {
                if seed.next() < if busy { 0.85 } else { 0.1 } {
                    let path = format!("M{} {}h6v6h-6z", x + 11 + i * 11, y + step + 18 + r * 15);
                    if seed.next() < 0.4 {
                        lit[tone].0.push_str(&path);
                    } else {
                        lit[tone].1.push_str(&path);
                    }
                }
            }
        }
    };
    for (x, y, w, step) in [
        (60, 210, 130, 34),
        (236, 350, 96, 22),
        (842, 262, 112, 30),
        (1010, 372, 92, 20),
        (1216, 176, 148, 40),
    ] {
        tower(&mut o, &mut seed, &mut lit, x, y, w, step);
    }
    flush(&mut o, &mut lit);
    sign(
        &mut o, &mut seed, 196.0, 280.0, 38.0, 5, p.neons[1], p.neons[0],
    );
    sign(
        &mut o, &mut seed, 806.0, 330.0, 34.0, 4, p.neons[0], p.neons[1],
    );
    sign(
        &mut o, &mut seed, 1104.0, 396.0, 32.0, 3, p.neons[2], p.neons[1],
    );
    sign(
        &mut o, &mut seed, 1172.0, 246.0, 42.0, 5, p.neons[0], p.neons[3],
    );
    neon(&mut o, "M72 244h106", p.neons[0], 2.0, 0.8);
    neon(&mut o, "M856 292h84", p.neons[1], 2.0, 0.85);
    neon(&mut o, "M1236 216h108M1236 226h64", p.neons[1], 2.0, 0.8);
    neon(&mut o, "M1020 392h70", p.neons[3], 1.8, 0.7);
    o.push(format!(
        r#"<path d="M-10 176C60 250 120 262 190 262M162 226C420 330 640 330 842 282M954 296C1040 372 1130 330 1216 236M1330 196C1390 250 1420 262 1460 262M-10 330C40 372 70 380 236 372" fill="none" stroke="{}" stroke-width="1.6" opacity="{}"/>"#,
        p.layers[3],
        if dark { 0.95 } else { 0.7 }
    ));
    for _ in 0..9 {
        let (x, y) = (seed.whole(120.0, 1340.0), seed.whole(96.0, 250.0));
        let c = p.neons[((seed.next() * 4.0) as usize).min(3)];
        let l = seed.whole(5.0, 12.0);
        let a = 0.5 + seed.next() * 0.4;
        o.push(format!(
            r#"<path d="M{x} {y}h{l}" stroke="{c}" stroke-width="2" stroke-linecap="round" opacity="{a:.2}"/>"#
        ));
    }
    o.push(r#"<rect y="520" width="1440" height="380" fill="url(#p)"/>"#.into());
    let mut reflections: [[String; 3]; 4] = Default::default();
    for (x, c, w) in [
        (215, 1, 30.0),
        (125, 0, 46.0),
        (823, 0, 30.0),
        (898, 1, 40.0),
        (1055, 3, 30.0),
        (1120, 2, 26.0),
        (1193, 0, 36.0),
        (1290, 1, 52.0),
    ] {
        let mut y = 664;
        while y < 884 {
            #[allow(clippy::cast_precision_loss)]
            let q = f64::from(y - 664) / 220.0;
            let l = w * seed.between(0.5, 1.5) * (1.0 + q * 0.5);
            let band = if q < 0.33 {
                0
            } else if q < 0.66 {
                1
            } else {
                2
            };
            #[allow(clippy::cast_precision_loss)]
            let start = f64::from(x) - l / 2.0 + seed.between(-7.0, 7.0);
            let _ = write!(reflections[c][band], "M{start:.0} {y}h{l:.0}");
            #[allow(clippy::cast_possible_truncation)]
            {
                y += seed.whole(7.0, 12.0) as i32;
            }
        }
    }
    let mut g = String::from(
        r#"<g filter="url(#r)" fill="none" stroke-linecap="round" stroke-width="3.4">"#,
    );
    let alphas = if dark {
        [0.42, 0.26, 0.12]
    } else {
        [0.34, 0.24, 0.12]
    };
    for (c, bands) in reflections.iter().enumerate() {
        for (i, d) in bands.iter().enumerate() {
            if !d.is_empty() {
                let _ = write!(
                    g,
                    r#"<path d="{d}" stroke="{}" opacity="{}"/>"#,
                    p.neons[c], alphas[i]
                );
            }
        }
    }
    g.push_str("</g>");
    o.push(g);
    let (mut g1, mut g2) = (String::new(), String::new());
    for i in 0..150 {
        let (x, y, l) = (
            seed.whole(-60.0, 1480.0),
            seed.whole(-20.0, 860.0),
            seed.whole(16.0, 52.0),
        );
        #[allow(clippy::cast_precision_loss)]
        let stroke = format!("M{x} {y}l{:.1} {l}", -(l as f64) * 0.2);
        if i % 3 == 0 {
            g2.push_str(&stroke);
        } else {
            g1.push_str(&stroke);
        }
    }
    o.push(format!(
        r#"<g stroke="{}" stroke-linecap="round" fill="none"><path d="{g1}" stroke-width="1" opacity="{}"/><path d="{g2}" stroke-width="1.6" opacity="{:.2}"/></g>"#,
        p.rain, p.rain_a, p.rain_a * 0.75
    ));
    let mut out = String::from(OPEN);
    let _ = write!(
        out,
        r#"<defs><linearGradient id="c" x1="0" y1="0" x2="0" y2="1">{}</linearGradient><linearGradient id="p" x1="0" y1="0" x2="0" y2="1">{}</linearGradient><linearGradient id="a" x1="0" y1="0" x2="1" y2="1">{}</linearGradient><radialGradient id="o">{}</radialGradient><filter id="n" x="-40%" y="-120%" width="180%" height="340%"><feGaussianBlur stdDeviation="46"/></filter><filter id="h" x="-100%" y="-100%" width="300%" height="300%"><feGaussianBlur stdDeviation="6"/></filter><filter id="r" x="-5%" y="-10%" width="110%" height="130%"><feGaussianBlur stdDeviation="5 1.6"/></filter></defs>"#,
        stops(&[
            ("0", p.sky[0], None),
            (".26", p.sky[1], None),
            (".48", p.sky[2], None),
            (".66", p.sky[3], None)
        ]),
        stops(&[
            ("0", p.floor, Some(0.0)),
            (".22", p.floor, Some(0.72)),
            (".5", p.floor, Some(0.93)),
            ("1", p.floor, Some(1.0))
        ]),
        stops(&[("0", p.neons[0], None), ("1", p.neons[1], None)]),
        stops(&[
            ("0", p.neons[0], Some(if dark { 0.34 } else { 0.16 })),
            ("1", p.neons[2], Some(if dark { 0.06 } else { 0.05 }))
        ]),
    );
    out.push_str(&o.concat());
    out.push_str("</svg>");
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_wallpaper_is_a_complete_svg_in_both_variants() {
        for name in WallpaperName::ALL {
            for dark in [false, true] {
                let drawing = svg(name, dark);
                assert!(
                    drawing.starts_with("<svg") && drawing.ends_with("</svg>"),
                    "{name:?}"
                );
                assert!(
                    !drawing.contains("NaN") && !drawing.contains("inf"),
                    "{name:?}"
                );
                assert!(
                    !drawing.contains("<text") && !drawing.contains("href"),
                    "{name:?}"
                );
                // The same every time.
                assert_eq!(drawing, svg(name, dark));
            }
        }
    }

    #[test]
    fn files_are_named_by_wallpaper_and_variant() {
        assert_eq!(
            from_file("city-dark.svg"),
            Some((WallpaperName::City, true))
        );
        assert_eq!(
            from_file("horizon-light.svg"),
            Some((WallpaperName::Horizon, false))
        );
        assert_eq!(from_file("city-dim.svg"), None);
        assert_eq!(from_file("../city-dark.svg"), None);
    }
}
