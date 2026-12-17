//! Lists `docs/reference/*.md` into `$OUT_DIR/pages.rs`, one entry per
//! page with its text included, so a page added to the directory is served
//! without a change of code.

use std::fmt::Write as _;
use std::path::PathBuf;

fn main() {
    let dir = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("set by cargo"))
        .join("../../docs/reference");
    println!("cargo::rerun-if-changed={}", dir.display());
    let mut pages: Vec<PathBuf> = std::fs::read_dir(&dir)
        .expect("docs/reference is readable")
        .map(|entry| entry.expect("a directory entry").path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "md"))
        .collect();
    pages.sort_by_key(|path| path.file_stem().map(std::ffi::OsStr::to_os_string));
    let mut out = String::from("&[\n");
    for path in pages {
        println!("cargo::rerun-if-changed={}", path.display());
        let slug = path
            .file_stem()
            .and_then(|stem| stem.to_str())
            .expect("a page's name is UTF-8");
        let text = std::fs::read_to_string(&path).expect("a page is UTF-8");
        let title = text
            .lines()
            .find_map(|line| line.strip_prefix("# "))
            .unwrap_or(slug)
            .trim();
        let absolute = path.canonicalize().expect("the page exists");
        writeln!(
            out,
            "    Page {{ slug: {slug:?}, title: {title:?}, text: include_str!({:?}) }},",
            absolute.display().to_string()
        )
        .expect("writing to a string");
    }
    out.push(']');
    let target = PathBuf::from(std::env::var("OUT_DIR").expect("set by cargo")).join("pages.rs");
    std::fs::write(target, out).expect("OUT_DIR is writable");
}
