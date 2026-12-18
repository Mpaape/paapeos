//! Window icons: the program's own, and a service's logo as the shell
//! draws it, rasterised from SVG without reading anything it refers to.

use resvg::{tiny_skia, usvg};
use tao::window::Icon;

/// The side of a service's icon, in pixels.
const SIDE: u32 = 128;

/// The program's icon.
pub fn own() -> Option<Icon> {
    let png = include_bytes!("../../paapeos-web/assets/icon-192.png");
    let mut decoder = png::Decoder::new(std::io::Cursor::new(&png[..]));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::ALPHA);
    let mut reader = decoder.read_info().ok()?;
    let mut buffer = vec![0; reader.output_buffer_size()?];
    let info = reader.next_frame(&mut buffer).ok()?;
    buffer.truncate(info.buffer_size());
    if info.color_type != png::ColorType::Rgba || info.bit_depth != png::BitDepth::Eight {
        return None;
    }
    Icon::from_rgba(buffer, info.width, info.height).ok()
}

/// A logo drawn as SVG, as an icon; `None` for what is not one.
pub fn from_svg(svg: &[u8]) -> Option<Icon> {
    let resolvers = usvg::Resolvers {
        image_href: usvg::ImageHrefResolver {
            resolve_data: Box::new(|_, _, _, _| None),
            resolve_string: Box::new(|_, _, _| None),
        },
    };
    let tree = usvg::Tree::from_data(svg, &usvg::Options::default(), &resolvers).ok()?;
    let size = tree.size();
    let scale = SIDE as f32 / size.width().max(size.height()).max(1.0);
    let mut pixmap = tiny_skia::Pixmap::new(SIDE, SIDE)?;
    let offset_x = (SIDE as f32 - size.width() * scale) / 2.0;
    let offset_y = (SIDE as f32 - size.height() * scale) / 2.0;
    resvg::render(
        &tree,
        tiny_skia::Transform::from_scale(scale, scale).post_translate(offset_x, offset_y),
        &mut pixmap.as_mut(),
    );
    let rgba: Vec<u8> = pixmap
        .pixels()
        .iter()
        .flat_map(|pixel| {
            let color = pixel.demultiply();
            [color.red(), color.green(), color.blue(), color.alpha()]
        })
        .collect();
    Icon::from_rgba(rgba, SIDE, SIDE).ok()
}
