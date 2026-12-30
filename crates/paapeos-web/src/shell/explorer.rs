//! What the explorer of the files is made of in a browser (ADR 93), read
//! when somebody opens the files and not with the page: its scripts and its
//! stylesheet, the glyphs of Phosphor, the drawings of a folder and of a
//! sheet, and PDF.js, which draws a PDF on any device, one without a viewer
//! of its own included. What it shows and changes is in the API of the files.

use super::{CSS, JS};

const SVG: &str = "image/svg+xml";

macro_rules! file {
    ($path:literal) => {
        include_bytes!(concat!("../../assets/shell/files/", $path)).as_slice()
    };
}

/// The file `name` of `/shell/assets`, with its type, when it is one of
/// these.
pub(super) fn asset(name: &str) -> Option<(&'static str, &'static [u8])> {
    Some(match name {
        "files-parts.js" => (JS, file!("files-parts.js")),
        "files.js" => (JS, file!("files.js")),
        "files-do.js" => (JS, file!("files-do.js")),
        "files-send.js" => (JS, file!("files-send.js")),
        "files-see.js" => (JS, file!("files-see.js")),
        "files.css" => (CSS, file!("files.css")),
        "files-glyphs.svg" => (SVG, file!("phosphor/glyphs.svg")),
        "files-folder.svg" => (SVG, file!("files-folder.svg")),
        "files-sheet.svg" => (SVG, file!("files-sheet.svg")),
        "pdf.min.mjs" => (JS, file!("pdfjs/pdf.min.mjs")),
        "pdf.worker.min.mjs" => (JS, file!("pdfjs/pdf.worker.min.mjs")),
        // The names PDF.js asks for beside it: scanned pages, where the
        // policy of the page runs no WebAssembly.
        "jbig2_nowasm_fallback.js" => (JS, file!("pdfjs/jbig2_nowasm_fallback.js")),
        "openjpeg_nowasm_fallback.js" => (JS, file!("pdfjs/openjpeg_nowasm_fallback.js")),
        _ => return None,
    })
}
