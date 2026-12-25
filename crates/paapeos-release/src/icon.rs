//! The application's icon, everywhere it is a file: one drawing,
//! `crates/paapeos-web/assets/icon.svg`, and every size and shape a system
//! asks for made from it. `paapeos-icons` writes them; a test holds the
//! files of the repository to the drawing.
//!
//! The drawing keeps its parts in `<defs>`: the moon (`paapeos-moon`), the
//! letter (`paapeos-p`) and both with the letter's split (`paapeos-mark`).
//! The shapes here are those parts on another ground.

use resvg::{tiny_skia, usvg};
use std::collections::BTreeMap;
use std::path::Path;

/// The drawing, from the root of the repository.
pub const SOURCE: &str = "crates/paapeos-web/assets/icon.svg";

/// Where a drawing of the television's packages takes the mark.
pub const PLACE: &str = "<!--paapeos-mark-->";

/// The ground: the night of the approved look.
const GROUND: &str = "#08070f";

const OPEN: &str =
    r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 512 512" width="512" height="512">"#;

/// The parts of the drawing, as its `<defs>` element.
///
/// # Errors
///
/// A sentence when the drawing has no parts.
pub fn parts(source: &str) -> Result<&str, String> {
    let from = source.find("<defs>");
    let to = source.find("</defs>").map(|at| at + "</defs>".len());
    match (from, to) {
        (Some(from), Some(to)) if from < to => Ok(&source[from..to]),
        _ => Err(format!("{SOURCE}: the parts are in one <defs> element")),
    }
}

/// The mark alone, to stand inside another drawing: 512 units a side.
///
/// # Errors
///
/// As [`parts`].
pub fn mark(source: &str) -> Result<String, String> {
    Ok(format!(
        r##"{}<use href="#paapeos-mark"/>"##,
        parts(source)?
    ))
}

/// The letter brought to the middle, at `scale` of its size.
fn placed(scale: &str) -> String {
    format!(r#"transform="translate(256 256) scale({scale}) translate(-244 -262)""#)
}

/// The mark on the whole square, for what cuts its own shape out of it.
fn square(parts: &str, scale: &str) -> String {
    format!(
        r##"{OPEN}{parts}<rect width="512" height="512" fill="{GROUND}"/><use href="#paapeos-mark" {}/></svg>
"##,
        placed(scale)
    )
}

/// The mark with no ground: the upper layer of Android's icon, whose letter
/// stays inside the circle every launcher keeps.
fn foreground(parts: &str) -> String {
    format!(
        r##"{OPEN}{parts}<use href="#paapeos-mark" {}/></svg>
"##,
        placed("0.56")
    )
}

/// The shape alone, for a launcher that paints every icon in one colour:
/// the letter, and the moon fainter and standing off it.
fn monochrome(parts: &str) -> String {
    format!(
        r##"{OPEN}{parts}<mask id="paapeos-off"><rect width="512" height="512" fill="#fff"/><use href="#paapeos-p" fill="#000" stroke="#000" stroke-width="10"/></mask><g {}><use href="#paapeos-moon" mask="url(#paapeos-off)" opacity="0.5"/><use href="#paapeos-p" fill="#fff" stroke="#fff" stroke-width="2.2"/></g></svg>
"##,
        placed("0.56")
    )
}

/// Every file made from the drawing, by its name from the root of the
/// repository.
///
/// # Errors
///
/// A sentence when the drawing cannot be read or rendered.
pub fn files(repository: &Path) -> Result<BTreeMap<&'static str, Vec<u8>>, String> {
    let path = repository.join(SOURCE);
    let source =
        std::fs::read_to_string(&path).map_err(|error| format!("{}: {error}", path.display()))?;
    let parts = parts(&source)?;
    let maskable = square(parts, "0.74");
    let whole = square(parts, "0.9");
    let png = |svg: &str, side: u32| rendered(svg.as_bytes(), side, side);
    Ok(BTreeMap::from([
        ("crates/paapeos-web/assets/icon-192.png", png(&source, 192)?),
        ("crates/paapeos-web/assets/icon-512.png", png(&source, 512)?),
        (
            "crates/paapeos-web/assets/icon-maskable-512.png",
            png(&maskable, 512)?,
        ),
        (
            "crates/paapeos-web/assets/apple-touch-icon.png",
            png(&whole, 180)?,
        ),
        (
            "packaging/android/src/main/res/mipmap-xxxhdpi/ic_launcher_foreground.png",
            png(&foreground(parts), 432)?,
        ),
        (
            "packaging/android/src/main/res/mipmap-xxxhdpi/ic_launcher_monochrome.png",
            png(&monochrome(parts), 432)?,
        ),
        (
            "crates/paapeos-web/assets/icon-maskable.svg",
            maskable.into_bytes(),
        ),
        ("site/assets/favicon.svg", source.into_bytes()),
    ]))
}

/// A drawing as a PNG of `width` by `height` pixels, which has its shape.
/// Nothing it refers to is read.
///
/// # Errors
///
/// A sentence when the drawing is not one.
pub fn rendered(svg: &[u8], width: u32, height: u32) -> Result<Vec<u8>, String> {
    let resolvers = usvg::Resolvers {
        image_href: usvg::ImageHrefResolver {
            resolve_data: Box::new(|_, _, _, _| None),
            resolve_string: Box::new(|_, _, _| None),
        },
    };
    let tree = usvg::Tree::from_data(svg, &usvg::Options::default(), &resolvers)
        .map_err(|error| error.to_string())?;
    let size = tree.size();
    let mut pixels =
        tiny_skia::Pixmap::new(width, height).ok_or("a picture has a width and a height")?;
    #[allow(clippy::cast_precision_loss)]
    let scale = tiny_skia::Transform::from_scale(
        width as f32 / size.width(),
        height as f32 / size.height(),
    );
    resvg::render(&tree, scale, &mut pixels.as_mut());
    pixels.encode_png().map_err(|error| error.to_string())
}
