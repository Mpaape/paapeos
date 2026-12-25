//! The television's module as one file of a release,
//! `paapeos-tv-module-<version>.zip` (ADR 38, ADR 46): everything
//! `paapeos tv pack` and `pack-android` make a package from, so that whoever
//! packs one builds nothing. The pictures of the packages are drawn as SVG in
//! `crates/paapeos-tv/art` and rendered here, with the mark of the application's
//! icon (`icon`).
//!
//! The same files give the same bytes: the names are in order, and the
//! archive holds no date and nothing of the computer that wrote it.

use crate::icon;
use std::collections::BTreeMap;
use std::io::{Cursor, Write as _};
use std::path::Path;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, DateTime, ZipWriter};

/// What `wasm-bindgen` writes: the application, and the worker that brings
/// TLS to a Samsung television.
const BUILT: [&str; 4] = [
    "paapeos_tv.js",
    "paapeos_tv_bg.wasm",
    "paapeos_tv_tls.js",
    "paapeos_tv_tls_bg.wasm",
];

/// Android's icon, from the drawing of the application's icon.
const ICON: (&str, u32) = ("android/res/mipmap-xxxhdpi/icon.png", 192);

/// The pictures with the name: the drawing, where it goes, and its size in
/// pixels. Each takes the mark of the application's icon where it says.
const PICTURES: [(&str, &str, u32, u32); 2] = [
    ("tile.svg", "app/icon.png", 512, 423),
    (
        "banner.svg",
        "android/res/drawable-xhdpi/banner.png",
        320,
        180,
    ),
];

/// The files of the module file, by name. `repository` is the root of this
/// repository, and `built` the directory `wasm-bindgen` wrote both modules
/// into.
///
/// # Errors
///
/// A sentence when a file cannot be read, a module was not built, or a
/// drawing cannot be rendered.
pub fn files(repository: &Path, built: &Path) -> Result<BTreeMap<String, Vec<u8>>, String> {
    let television = repository.join("crates/paapeos-tv");
    let mut files = BTreeMap::new();
    files.insert("LICENSE".to_string(), read(&repository.join("LICENSE"))?);
    gather(&television.join("app"), "app", &mut files)?;
    gather(&television.join("android"), "android", &mut files)?;
    for name in BUILT {
        files.insert(format!("module/{name}"), read(&built.join(name))?);
    }
    let source = repository.join(icon::SOURCE);
    let named = |error: String| format!("{}: {error}", source.display());
    let drawing = String::from_utf8(read(&source)?).map_err(|error| named(error.to_string()))?;
    let (name, side) = ICON;
    let picture = icon::rendered(drawing.as_bytes(), side, side).map_err(named)?;
    files.insert(name.to_string(), picture);
    let mark = icon::mark(&drawing)?;
    for (drawing, name, width, height) in PICTURES {
        let path = television.join("art").join(drawing);
        let named = |error: String| format!("{}: {error}", path.display());
        let drawing = String::from_utf8(read(&path)?).map_err(|error| named(error.to_string()))?;
        if !drawing.contains(icon::PLACE) {
            return Err(named(format!("no place for the mark, {}", icon::PLACE)));
        }
        let drawing = drawing.replace(icon::PLACE, &mark);
        let picture = icon::rendered(drawing.as_bytes(), width, height).map_err(named)?;
        files.insert(name.to_string(), picture);
    }
    Ok(files)
}

fn read(path: &Path) -> Result<Vec<u8>, String> {
    std::fs::read(path).map_err(|error| format!("{}: {error}", path.display()))
}

/// Every file under `directory`, named from `prefix`. What starts with a dot
/// is an editor's or a system's, and stays out.
fn gather(
    directory: &Path,
    prefix: &str,
    files: &mut BTreeMap<String, Vec<u8>>,
) -> Result<(), String> {
    let failed = |error: std::io::Error| format!("{}: {error}", directory.display());
    for entry in std::fs::read_dir(directory).map_err(failed)? {
        let path = entry.map_err(failed)?.path();
        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or_else(|| format!("{}: not a plain name", path.display()))?;
        if name.starts_with('.') {
            continue;
        }
        let name = format!("{prefix}/{name}");
        if path.is_dir() {
            gather(&path, &name, files)?;
        } else {
            files.insert(name, read(&path)?);
        }
    }
    Ok(())
}

/// The files as a Zip archive, the same bytes for the same files.
///
/// # Errors
///
/// A sentence when the archive cannot be written.
pub fn archive(files: &BTreeMap<String, Vec<u8>>) -> Result<Vec<u8>, String> {
    let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
    let options = SimpleFileOptions::default()
        .compression_method(CompressionMethod::Deflated)
        .compression_level(Some(9))
        .last_modified_time(DateTime::default())
        .unix_permissions(0o644);
    let failed = |error: &dyn std::fmt::Display| error.to_string();
    for (name, bytes) in files {
        writer
            .start_file(name.as_str(), options)
            .map_err(|error| failed(&error))?;
        writer.write_all(bytes).map_err(|error| failed(&error))?;
    }
    Ok(writer
        .finish()
        .map_err(|error| failed(&error))?
        .into_inner())
}
