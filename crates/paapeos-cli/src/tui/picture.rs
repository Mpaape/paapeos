//! The picture of the overview: the approved night city, with one arc for
//! each area round its moon. Only for a terminal that takes pixels (kitty's
//! protocol or sixel); never in half blocks, and on no other screen.

use super::figures::cells::Sign;
use image::{DynamicImage, ImageFormat, Rgb, RgbImage};
use ratatui::layout::{Rect, Size};
use ratatui_image::picker::{Picker, ProtocolType};
use ratatui_image::protocol::Protocol;
use ratatui_image::Resize;

/// The wallpaper of the server's own shell.
const CITY: &[u8] = include_bytes!("../../../paapeos-web/assets/night-city.webp");
/// The centre of its moon, and the radius of the arcs round it.
const MOON: (f64, f64) = (1222.0, 241.0);
const RADIUS: f64 = 236.0;
/// What is shown on each side of the centre: the arcs and a little more.
const SIDE: f64 = 254.0;
/// The degrees the arcs take on each side of the top.
const REACH: f64 = 118.0;

const INK: [f64; 3] = [240.0, 244.0, 255.0];
const ATTENTION: [f64; 3] = [255.0, 194.0, 75.0];
const STOPPED: [f64; 3] = [255.0, 107.0, 120.0];
const UNREAD: [f64; 3] = [180.0, 191.0, 230.0];
const NIGHT: [f64; 3] = [8.0, 7.0, 15.0];

/// Whether what the environment says is a terminal that may take pictures.
/// Inside tmux or screen, which pass few of them on, none does. `WezTerm` is
/// not one: `ratatui-image` gives it neither of the two protocols used here,
/// so it would be asked and never get a picture.
fn may_take(term: &str, program: &str, windows_terminal: bool, inside: bool) -> bool {
    let known = ["kitty", "ghostty", "foot"]
        .iter()
        .any(|name| term.contains(name));
    !inside && (known || windows_terminal || program == "ghostty")
}

/// What draws pictures in this terminal, when it takes them: the environment
/// says that it may, and the terminal itself that it does. Asked before any
/// key is read, since it answers on the same input.
#[must_use]
pub fn picker() -> Option<Picker> {
    let get = |name: &str| std::env::var(name).unwrap_or_default();
    let inside = !get("TMUX").is_empty() || !get("STY").is_empty();
    let windows_terminal = !get("WT_SESSION").is_empty();
    if !may_take(&get("TERM"), &get("TERM_PROGRAM"), windows_terminal, inside) {
        return None;
    }
    let takes = |picker: &Picker| {
        matches!(
            picker.protocol_type(),
            ProtocolType::Kitty | ProtocolType::Sixel
        )
    };
    Picker::from_query_stdio().ok().filter(takes)
}

/// What a picture was made of: made again only when it changes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Made {
    /// How each area is, in order.
    pub areas: Vec<Sign>,
    /// Its size in cells.
    pub size: Size,
}

/// A picture ready to be drawn.
pub struct Picture {
    /// What it was made of.
    pub made: Made,
    /// The bytes for the terminal.
    pub protocol: Protocol,
}

impl Picture {
    /// Makes the picture for a place. It takes some tens of milliseconds, so
    /// never on the thread that draws. `None` when it cannot be made.
    #[must_use]
    pub fn make(picker: &Picker, made: Made) -> Option<Picture> {
        let font = picker.font_size();
        let wide = u32::from(made.size.width) * u32::from(font.width);
        let high = u32::from(made.size.height) * u32::from(font.height);
        let picture = paint(&made.areas, wide, high)?;
        let picture = DynamicImage::ImageRgb8(picture);
        let protocol = picker
            .new_protocol(picture, made.size, Resize::Fit(None))
            .ok()?;
        Some(Picture { made, protocol })
    }

    /// Whether it is the one for this place.
    #[must_use]
    pub fn fits(&self, place: Rect) -> bool {
        self.made.size == Size::new(place.width, place.height)
    }

    /// Whether it is the one asked for last. Several are made at once while
    /// the areas arrive, and one asked for earlier may be ready later: it
    /// says how things were, and is not shown.
    #[must_use]
    pub fn answers(&self, asked: Option<&Made>) -> bool {
        asked == Some(&self.made)
    }
}

/// The picture in pixels, cut so that every arc is on it.
fn paint(areas: &[Sign], wide: u32, high: u32) -> Option<RgbImage> {
    if wide == 0 || high == 0 {
        return None;
    }
    let mut city = image::load_from_memory_with_format(CITY, ImageFormat::WebP)
        .ok()?
        .into_rgb8();
    arcs(&mut city, areas);
    let (most_wide, most_high) = (f64::from(city.width()), f64::from(city.height()));
    // As wide as the arcs, as tall as that makes it; less when the picture
    // is not so tall.
    let ratio = f64::from(wide) / f64::from(high);
    let cut_high = (SIDE * 2.0 / ratio).min(most_high);
    let cut_wide = (cut_high * ratio).min(most_wide);
    let left = (MOON.0 - cut_wide / 2.0).clamp(0.0, most_wide - cut_wide);
    // Inside the picture, so the casts cannot truncate.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let [x, w, h] = [left, cut_wide, cut_high].map(|value| value as u32);
    let cut = image::imageops::crop_imm(&city, x, 0, w.max(1), h.max(1)).to_image();
    let filter = image::imageops::FilterType::Triangle;
    Some(image::imageops::resize(&cut, wide, high, filter))
}

/// One arc an area: in order thin and white, wide and amber when it asks for
/// attention, dashed when nobody read it; one that has stopped is missing,
/// with a cross in its place.
fn arcs(city: &mut RgbImage, areas: &[Sign]) {
    if areas.is_empty() {
        return;
    }
    // Ten at most.
    #[allow(clippy::cast_precision_loss)]
    let each = REACH * 2.0 / areas.len() as f64;
    for (x, y, pixel) in city.enumerate_pixels_mut() {
        let (dx, dy) = (f64::from(x) - MOON.0, f64::from(y) - MOON.1);
        let far = dx.hypot(dy);
        if (far - RADIUS).abs() > 16.0 {
            continue;
        }
        let along = dx.atan2(-dy).to_degrees() + REACH;
        // Just outside the ends too, for the disc of a cross.
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let nth = (along / each).max(0.0) as usize;
        let Some(sign) = areas.get(nth).filter(|_| along >= 0.0) else {
            continue;
        };
        let within = along % each;
        // Half a gap at each end of an arc.
        let inside = (0.5..each - 0.5).contains(&within);
        let (half, colour) = match sign {
            Sign::Fine => (2.0, INK),
            Sign::Attention => (4.5, ATTENTION),
            Sign::Unread if within % 4.0 < 2.0 => (2.0, UNREAD),
            Sign::Unread => continue,
            Sign::Stopped => {
                #[allow(clippy::cast_precision_loss)]
                let middle = ((nth as f64 + 0.5) * each - REACH).to_radians();
                let at = (middle.sin() * RADIUS, -middle.cos() * RADIUS);
                cross(pixel, dx - at.0, dy - at.1);
                continue;
            }
        };
        if inside {
            blend(pixel, colour, half + 0.5 - (far - RADIUS).abs());
        }
    }
}

/// A cross on a dark disc with a light rim, seen from its centre.
fn cross(pixel: &mut Rgb<u8>, dx: f64, dy: f64) {
    let far = dx.hypot(dy);
    blend(pixel, INK, 14.5 - far);
    blend(pixel, NIGHT, 12.5 - far);
    let line = (dx.abs() - dy.abs()).abs() / std::f64::consts::SQRT_2;
    if far < 9.0 {
        blend(pixel, STOPPED, 2.5 - line);
    }
}

/// Puts `colour` over a pixel, as much of it as `cover` says.
fn blend(pixel: &mut Rgb<u8>, colour: [f64; 3], cover: f64) {
    let cover = cover.clamp(0.0, 1.0);
    for (channel, colour) in pixel.0.iter_mut().zip(colour) {
        let mixed = f64::from(*channel) * (1.0 - cover) + colour * cover;
        // Between two bytes, so the cast cannot truncate.
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let mixed = mixed.round() as u8;
        *channel = mixed;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_terminal_that_may_take_pictures_is_asked() {
        assert!(may_take("xterm-kitty", "", false, false));
        assert!(may_take("foot", "", false, false));
        assert!(may_take("xterm-256color", "ghostty", false, false));
        assert!(may_take("xterm-256color", "", true, false));
        // Asked, it would never get one.
        assert!(!may_take("xterm-256color", "WezTerm", false, false));
        assert!(!may_take("xterm-kitty", "", false, true), "inside tmux");
        assert!(!may_take("xterm-256color", "", false, false));
        assert!(!may_take("linux", "", false, false));
    }

    /// How many pixels of the ring are of a colour.
    fn of(picture: &RgbImage, colour: [f64; 3]) -> usize {
        let near = |pixel: &&Rgb<u8>| {
            let far = |(channel, colour): (&u8, f64)| (f64::from(*channel) - colour).abs();
            pixel.0.iter().zip(colour).map(far).all(|far| far < 6.0)
        };
        picture.pixels().filter(near).count()
    }

    #[test]
    fn what_is_wrong_is_on_the_picture_and_a_calm_day_has_neither_colour() {
        let mut signs = vec![Sign::Fine; 10];
        let (wide, high) = (420, 740);
        let calm = paint(&signs, wide, high).unwrap();
        assert_eq!((calm.width(), calm.height()), (wide, high));
        let before = (of(&calm, ATTENTION), of(&calm, STOPPED));
        signs[0] = Sign::Attention;
        signs[9] = Sign::Stopped;
        let bad = paint(&signs, wide, high).unwrap();
        // At both ends of the ring, which is on it whole.
        assert!(of(&bad, ATTENTION) > before.0 + 100);
        assert!(of(&bad, STOPPED) > before.1 + 20);
    }

    #[test]
    fn a_picture_is_made_for_its_place() {
        let mut picker = Picker::halfblocks();
        for protocol in [ProtocolType::Kitty, ProtocolType::Sixel] {
            picker.set_protocol_type(protocol);
            let size = Size::new(42, 37);
            let areas = vec![Sign::Fine, Sign::Stopped];
            let made = Made { areas, size };
            let picture = Picture::make(&picker, made.clone()).unwrap();
            assert!(picture.fits(Rect::new(0, 1, 42, 37)));
            assert!(!picture.fits(Rect::new(0, 1, 42, 30)));
            assert_eq!(picture.protocol.size(), size);
            // One of the same size made for an earlier reading is not it.
            assert!(picture.answers(Some(&made)));
            let later = Made {
                areas: vec![Sign::Fine, Sign::Fine],
                size,
            };
            assert!(!picture.answers(Some(&later)));
            assert!(!picture.answers(None));
        }
    }
}
