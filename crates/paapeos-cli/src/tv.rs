//! `paapeos tv pack`: the web package (`.wgt`) a Samsung television
//! installs, made from the television module's files (ADR 38).
//!
//! A `.wgt` is a Zip archive with `config.xml` at its root. The archive is
//! written here, with no other program: entries in the order of their
//! names, no dates, so the same files give the same bytes. What belongs to
//! one household (the server's address, what the diagnosis page tries) is
//! written into the copy of the page that goes in the package, never into
//! the repository's files.
//!
//! The package is not signed: a television only installs a package signed
//! with the certificates of its owner, and that step is done with Samsung's
//! own tool for now (see `docs/how-to/try-the-tv-prototype.md`).

use crate::args::TvCommand;
use crate::CliError;
use flate2::write::DeflateEncoder;
use flate2::{Compression, Crc};
use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};

/// The page of the package, where the settings are written.
const PAGE: &str = "index.html";
/// The manifest of the package.
const MANIFEST: &str = "config.xml";
/// The package id the repository's manifest carries.
const DEFAULT_PACKAGE: &str = "PaapeOSTV0";
/// What a signature is called inside a package: made by the signing tool,
/// never packed from a directory.
const SIGNATURES: [&str; 3] = ["author-signature.xml", "signature1.xml", "signature2.xml"];

/// What to pack and with which settings.
#[derive(Debug, Clone, Default)]
pub struct Pack {
    /// The directory of the page, the manifest and the style sheet
    /// (`crates/paapeos-tv/app`).
    pub app: PathBuf,
    /// The directory `wasm-bindgen` wrote the module and its glue into.
    pub module: PathBuf,
    /// The paapeOS server the television asks.
    pub server: Option<String>,
    /// A media address the diagnosis page asks the player to open.
    pub probe_media: Option<String>,
    /// The id of another application the diagnosis page tries to open.
    pub probe_app: Option<String>,
    /// The package id: ten letters or digits, the television's name for
    /// the application.
    pub package: Option<String>,
    /// The version written in the manifest.
    pub version: String,
}

/// Why a package was not made.
#[derive(Debug, thiserror::Error)]
pub enum PackError {
    /// A file or directory could not be read.
    #[error("{0}: {1}")]
    Read(PathBuf, std::io::Error),
    /// A file the package needs is not there.
    #[error("{0} is missing: {1}")]
    Missing(String, &'static str),
    /// A file's name cannot go in a package.
    #[error("{0}: a file's name in the package is letters, digits, '.', '-' and '_' only")]
    Name(String),
    /// The place a setting is written to is not in the file.
    #[error("{0} has no {1} to fill in")]
    Placeholder(&'static str, String),
    /// A setting is not what it must be.
    #[error("{0}")]
    Setting(String),
    /// The archive would not fit the format.
    #[error("the package is too large for a Zip archive without extensions")]
    TooLarge,
}

/// The files of a package, by name, with the settings written in.
///
/// # Errors
///
/// [`PackError`] when a directory cannot be read, a needed file is missing,
/// a name does not fit, or a setting is refused.
pub fn files(pack: &Pack) -> Result<BTreeMap<String, Vec<u8>>, PackError> {
    let mut files = BTreeMap::new();
    for (name, bytes) in read_dir(&pack.app)? {
        files.insert(name, bytes);
    }
    // From the module's directory, only what a television loads.
    let mut module = 0;
    for (name, bytes) in read_dir(&pack.module)? {
        if name.ends_with(".wasm") || name.ends_with(".js") {
            module += usize::from(name.ends_with(".wasm"));
            files.insert(name, bytes);
        }
    }
    if module == 0 {
        return Err(PackError::Missing(
            pack.module.display().to_string(),
            "no .wasm there; run wasm-bindgen first",
        ));
    }
    for name in files.keys() {
        if SIGNATURES.contains(&name.as_str()) {
            return Err(PackError::Setting(format!(
                "{name} is a signature: it is made after packing, not packed"
            )));
        }
    }

    let page = text(&mut files, PAGE)?;
    let page = filled(
        page,
        "paapeos-server",
        pack.server.as_deref().map(origin).transpose()?,
    )?;
    let page = filled(page, "paapeos-probe-media", pack.probe_media.clone())?;
    let page = filled(page, "paapeos-probe-app", pack.probe_app.clone())?;
    files.insert(PAGE.to_owned(), page.into_bytes());

    let mut manifest = text(&mut files, MANIFEST)?;
    manifest = replaced(
        manifest,
        MANIFEST,
        r#" version="0.0.0""#,
        &format!(r#" version="{}""#, attribute(&pack.version)),
    )?;
    if let Some(package) = &pack.package {
        if package.len() != 10 || !package.bytes().all(|b| b.is_ascii_alphanumeric()) {
            return Err(PackError::Setting(format!(
                "the package id \"{package}\" is not ten letters or digits"
            )));
        }
        if !manifest.contains(DEFAULT_PACKAGE) {
            return Err(PackError::Placeholder(MANIFEST, DEFAULT_PACKAGE.to_owned()));
        }
        manifest = manifest.replace(DEFAULT_PACKAGE, package);
    }
    // The application may reach the server and the media it was told of,
    // and nothing else.
    let mut reach = Vec::new();
    for address in [&pack.server, &pack.probe_media].into_iter().flatten() {
        let origin = origin(address)?;
        if !reach.contains(&origin) {
            reach.push(origin);
        }
    }
    let access: String = reach
        .iter()
        .map(|origin| {
            format!(
                "    <access origin=\"{}\" subdomains=\"false\"/>\n",
                attribute(origin)
            )
        })
        .collect();
    manifest = replaced(
        manifest,
        MANIFEST,
        "</widget>",
        &format!("{access}</widget>"),
    )?;
    files.insert(MANIFEST.to_owned(), manifest.into_bytes());
    Ok(files)
}

/// The package: the files of [`files`] as a Zip archive.
///
/// # Errors
///
/// As [`files`], and [`PackError::TooLarge`].
pub fn package(pack: &Pack) -> Result<Vec<u8>, PackError> {
    zip(&files(pack)?)
}

/// Every file directly in a directory, by name. Names starting with a dot
/// are left out; any other name that does not fit a package is an error.
fn read_dir(dir: &Path) -> Result<Vec<(String, Vec<u8>)>, PackError> {
    let read = |error| PackError::Read(dir.to_owned(), error);
    let mut found = Vec::new();
    for entry in std::fs::read_dir(dir).map_err(read)? {
        let entry = entry.map_err(read)?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') || !entry.file_type().map_err(read)?.is_file() {
            continue;
        }
        if !name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
        {
            return Err(PackError::Name(name));
        }
        let bytes =
            std::fs::read(entry.path()).map_err(|error| PackError::Read(entry.path(), error))?;
        found.push((name, bytes));
    }
    Ok(found)
}

fn text(files: &mut BTreeMap<String, Vec<u8>>, name: &'static str) -> Result<String, PackError> {
    let bytes = files
        .remove(name)
        .ok_or_else(|| PackError::Missing(name.to_owned(), "the package needs it at its root"))?;
    String::from_utf8(bytes).map_err(|_| PackError::Setting(format!("{name} is not UTF-8")))
}

fn replaced(text: String, file: &'static str, from: &str, to: &str) -> Result<String, PackError> {
    if text.matches(from).count() != 1 {
        return Err(PackError::Placeholder(file, from.to_owned()));
    }
    Ok(text.replace(from, to))
}

/// Writes a setting into the page's `<meta>` element of that name. With no
/// value the element stays empty, and the application says what is missing.
fn filled(page: String, name: &str, value: Option<String>) -> Result<String, PackError> {
    let empty = format!(r#"<meta name="{name}" content="">"#);
    let value = value.unwrap_or_default();
    replaced(
        page,
        PAGE,
        &empty,
        &format!(r#"<meta name="{name}" content="{}">"#, attribute(&value)),
    )
}

/// Text made safe inside an attribute of HTML or XML.
fn attribute(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('"', "&quot;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// The origin of an address: its scheme, host and port.
fn origin(address: &str) -> Result<String, PackError> {
    let refused = || {
        PackError::Setting(format!(
            "\"{address}\" is not an address that starts with https:// or http://"
        ))
    };
    let (scheme, rest) = address.split_once("://").ok_or_else(refused)?;
    let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
    if !matches!(scheme, "https" | "http")
        || host.is_empty()
        || host.contains(['@', ' ', '"', '<', '>'])
    {
        return Err(refused());
    }
    Ok(format!("{scheme}://{host}"))
}

/// A Zip archive of the files, in the order of their names: deflated when
/// that is smaller, stored otherwise, with no dates and no extensions, as
/// the widget packaging format asks.
fn zip(files: &BTreeMap<String, Vec<u8>>) -> Result<Vec<u8>, PackError> {
    fn short(value: usize) -> Result<[u8; 2], PackError> {
        u16::try_from(value)
            .map(u16::to_le_bytes)
            .map_err(|_| PackError::TooLarge)
    }
    fn long(value: usize) -> Result<[u8; 4], PackError> {
        u32::try_from(value)
            .map(u32::to_le_bytes)
            .map_err(|_| PackError::TooLarge)
    }
    // 1980-01-01 00:00, the first date the format can say.
    const NO_DATE: [u8; 4] = [0, 0, 0x21, 0];
    let mut archive = Vec::new();
    let mut directory = Vec::new();
    for (name, bytes) in files {
        let mut crc = Crc::new();
        crc.update(bytes);
        let mut encoder = DeflateEncoder::new(Vec::new(), Compression::best());
        // Writing to memory does not fail.
        let deflated = encoder
            .write_all(bytes)
            .and_then(|()| encoder.finish())
            .unwrap_or_default();
        let (method, data): (u16, &[u8]) = if !deflated.is_empty() && deflated.len() < bytes.len() {
            (8, &deflated)
        } else {
            (0, bytes)
        };
        // What the two headers of an entry share: version needed (2.0),
        // flags, method, date, checksum, sizes, lengths of name and extra.
        let mut common = Vec::new();
        common.extend(20_u16.to_le_bytes());
        common.extend(0_u16.to_le_bytes());
        common.extend(method.to_le_bytes());
        common.extend(NO_DATE);
        common.extend(crc.sum().to_le_bytes());
        common.extend(long(data.len())?);
        common.extend(long(bytes.len())?);
        common.extend(short(name.len())?);
        common.extend(0_u16.to_le_bytes());

        let offset = long(archive.len())?;
        archive.extend(0x0403_4b50_u32.to_le_bytes());
        archive.extend(&common);
        archive.extend(name.as_bytes());
        archive.extend(data);

        directory.extend(0x0201_4b50_u32.to_le_bytes());
        directory.extend(20_u16.to_le_bytes());
        directory.extend(&common);
        // Comment length, disk, internal and external attributes.
        directory.extend([0; 10]);
        directory.extend(offset);
        directory.extend(name.as_bytes());
    }
    let start = long(archive.len())?;
    let count = short(files.len())?;
    let size = long(directory.len())?;
    archive.extend(directory);
    archive.extend(0x0605_4b50_u32.to_le_bytes());
    archive.extend([0; 4]);
    archive.extend(count);
    archive.extend(count);
    archive.extend(size);
    archive.extend(start);
    archive.extend(0_u16.to_le_bytes());
    Ok(archive)
}

/// `paapeos tv pack`: writes the package and says what is in it.
///
/// # Errors
///
/// [`CliError::Usage`] with the reason a package was not made, or the
/// error of writing it.
pub fn run(command: &TvCommand, out: &mut dyn Write) -> Result<(), CliError> {
    let TvCommand::Pack {
        app,
        module,
        out: file,
        server,
        probe_media,
        probe_app,
        package_id,
    } = command;
    let pack = Pack {
        app: app.clone(),
        module: module.clone(),
        server: server.clone(),
        probe_media: probe_media.clone(),
        probe_app: probe_app.clone(),
        package: package_id.clone(),
        version: env!("CARGO_PKG_VERSION").to_owned(),
    };
    let listed = files(&pack).map_err(|error| CliError::Usage(error.to_string()))?;
    let package = package(&pack).map_err(|error| CliError::Usage(error.to_string()))?;
    std::fs::write(file, &package)?;
    writeln!(out, "{}: {} bytes", file.display(), package.len())?;
    for (name, bytes) in &listed {
        writeln!(out, "  {name}  {}", bytes.len())?;
    }
    writeln!(
        out,
        "Not signed. A television installs it only signed with its owner's certificates:\n  \
         tizen package -t wgt -s <profile> -- {}",
        file.display()
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::read::DeflateDecoder;
    use std::io::Read;

    fn temp(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("paapeos-tv-pack-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("a temporary directory");
        dir
    }

    /// The repository's own page, manifest and style, and a module made up
    /// of bytes that deflate and bytes that do not.
    fn lab(name: &str) -> Pack {
        let module = temp(name);
        std::fs::write(
            module.join("paapeos_tv.js"),
            "let wasm_bindgen;\n".repeat(200),
        )
        .expect("js");
        let mut state = 0x9e37_79b9_u32;
        let noise: Vec<u8> = (0..4000)
            .map(|_| {
                state ^= state << 13;
                state ^= state >> 17;
                state ^= state << 5;
                state.to_le_bytes()[1]
            })
            .collect();
        std::fs::write(module.join("paapeos_tv_bg.wasm"), noise).expect("wasm");
        std::fs::write(module.join("paapeos_tv.d.ts"), "not packed").expect("ts");
        std::fs::write(module.join(".hidden"), "not packed").expect("hidden");
        Pack {
            app: Path::new(env!("CARGO_MANIFEST_DIR")).join("../paapeos-tv/app"),
            module,
            version: "1.2.3".to_owned(),
            ..Pack::default()
        }
    }

    /// Reads an archive back by its central directory, checking every
    /// checksum: what any unzip does.
    fn unzip(archive: &[u8]) -> BTreeMap<String, Vec<u8>> {
        let u16_at = |at: usize| usize::from(u16::from_le_bytes([archive[at], archive[at + 1]]));
        let u32_at = |at: usize| {
            u32::from_le_bytes([
                archive[at],
                archive[at + 1],
                archive[at + 2],
                archive[at + 3],
            ])
        };
        let end = archive.len() - 22;
        assert_eq!(
            u32_at(end),
            0x0605_4b50,
            "the end record is the last 22 bytes"
        );
        let count = u16_at(end + 10);
        let mut at = u32_at(end + 16) as usize;
        assert_eq!(at + u32_at(end + 12) as usize, end);
        let mut files = BTreeMap::new();
        for _ in 0..count {
            assert_eq!(u32_at(at), 0x0201_4b50);
            let (method, crc) = (u16_at(at + 10), u32_at(at + 16));
            let (packed, size) = (u32_at(at + 20) as usize, u32_at(at + 24) as usize);
            let name_len = u16_at(at + 28);
            let local = u32_at(at + 42) as usize;
            let name =
                String::from_utf8(archive[at + 46..at + 46 + name_len].to_vec()).expect("a name");
            assert_eq!(u32_at(local), 0x0403_4b50);
            assert_eq!(
                &archive[local + 4..local + 30],
                &archive[at + 6..at + 32],
                "{name}: both headers agree"
            );
            let data = &archive[local + 30 + name_len..local + 30 + name_len + packed];
            let bytes = match method {
                0 => data.to_vec(),
                8 => {
                    let mut out = Vec::new();
                    DeflateDecoder::new(data)
                        .read_to_end(&mut out)
                        .expect("deflate");
                    out
                }
                other => panic!("{name}: method {other} is not allowed in a widget"),
            };
            assert_eq!(bytes.len(), size, "{name}");
            let mut sum = Crc::new();
            sum.update(&bytes);
            assert_eq!(sum.sum(), crc, "{name}");
            files.insert(name, bytes);
            at += 46 + name_len;
        }
        assert_eq!(at, end);
        files
    }

    #[test]
    fn the_package_reads_back_as_the_files_that_went_in() {
        let pack = lab("round-trip");
        let archive = package(&pack).expect("a package");
        let read = unzip(&archive);
        assert_eq!(read, files(&pack).expect("files"));
        assert_eq!(
            read.keys().map(String::as_str).collect::<Vec<_>>(),
            [
                "config.xml",
                "index.html",
                "paapeos_tv.js",
                "paapeos_tv_bg.wasm",
                "tv.css"
            ]
        );
        // The same files give the same bytes.
        assert_eq!(archive, package(&pack).expect("again"));
        // Text is deflated; bytes that do not shrink are stored.
        assert!(archive.len() < read.values().map(Vec::len).sum::<usize>());
        let name_at = archive
            .windows(18)
            .position(|w| w == b"paapeos_tv_bg.wasm")
            .expect("its entry");
        assert_eq!(archive[name_at - 22..name_at - 20], [0, 0], "stored");
    }

    #[test]
    fn the_settings_are_written_in_the_package_and_nowhere_else() {
        let pack = Pack {
            server: Some("https://paapeos.example.org:8443/".to_owned()),
            probe_media: Some("https://media.example.org/a film.mkv?x=\"1\"&y=<2>".to_owned()),
            probe_app: Some("org.example.player".to_owned()),
            package: Some("Ab3dEf6hIj".to_owned()),
            ..lab("settings")
        };
        let files = files(&pack).expect("files");
        let page = String::from_utf8(files[PAGE].clone()).expect("text");
        assert!(page.contains(
            r#"<meta name="paapeos-server" content="https://paapeos.example.org:8443">"#
        ));
        assert!(page.contains(
            r#"<meta name="paapeos-probe-media" content="https://media.example.org/a film.mkv?x=&quot;1&quot;&amp;y=&lt;2&gt;">"#
        ));
        assert!(page.contains(r#"<meta name="paapeos-probe-app" content="org.example.player">"#));
        let manifest = String::from_utf8(files[MANIFEST].clone()).expect("text");
        assert!(manifest.contains(r#" version="1.2.3""#));
        assert!(
            manifest.contains(r#"<tizen:application id="Ab3dEf6hIj.paapeos" package="Ab3dEf6hIj""#)
        );
        assert!(manifest.contains(
            "    <access origin=\"https://paapeos.example.org:8443\" subdomains=\"false\"/>\n    \
             <access origin=\"https://media.example.org\" subdomains=\"false\"/>\n</widget>"
        ));
        // The repository's own files still say nothing of anyone.
        let source = std::fs::read_to_string(pack.app.join(PAGE)).expect("the page");
        assert!(source.contains(r#"<meta name="paapeos-server" content="">"#));
        assert!(!std::fs::read_to_string(pack.app.join(MANIFEST))
            .expect("the manifest")
            .contains("<access"));
    }

    #[test]
    fn with_no_settings_the_package_reaches_nothing() {
        let files = files(&lab("bare")).expect("files");
        let manifest = String::from_utf8(files[MANIFEST].clone()).expect("text");
        assert!(!manifest.contains("<access"));
        assert!(manifest.contains(DEFAULT_PACKAGE));
        let page = String::from_utf8(files[PAGE].clone()).expect("text");
        assert_eq!(page.matches(r#"content="">"#).count(), 3);
    }

    #[test]
    fn what_cannot_be_packed_is_refused_with_the_reason() {
        let refused = |pack: &Pack| package(pack).expect_err("refused").to_string();

        let pack = Pack {
            package: Some("short".to_owned()),
            ..lab("package-id")
        };
        assert!(refused(&pack).contains("ten letters or digits"));

        for address in [
            "paapeos.example.org",
            "ftp://example.org",
            "https://",
            "https://a@example.org",
        ] {
            let pack = Pack {
                server: Some(address.to_owned()),
                ..lab("address")
            };
            assert!(refused(&pack).contains(address), "{address}");
        }

        let pack = lab("no-module");
        std::fs::remove_file(pack.module.join("paapeos_tv_bg.wasm")).expect("removed");
        assert!(refused(&pack).contains("run wasm-bindgen first"));

        let pack = lab("signature");
        std::fs::write(pack.module.join("signature1.xml.js"), "").expect("written");
        assert!(
            package(&pack).is_ok(),
            "only the exact names are signatures"
        );
        let app = temp("signed-app");
        for name in [PAGE, MANIFEST] {
            std::fs::copy(pack.app.join(name), app.join(name)).expect("copied");
        }
        std::fs::write(app.join("author-signature.xml"), "").expect("written");
        let pack = Pack {
            app: app.clone(),
            ..pack
        };
        assert!(refused(&pack).contains("made after packing"));

        std::fs::remove_file(app.join("author-signature.xml")).expect("removed");
        std::fs::write(app.join("a b.css"), "").expect("written");
        assert!(refused(&pack).contains("a b.css"));
        std::fs::remove_file(app.join("a b.css")).expect("removed");

        std::fs::remove_file(app.join(MANIFEST)).expect("removed");
        assert!(refused(&pack).contains("config.xml is missing"));

        let missing = Pack {
            app: app.join("nowhere"),
            ..pack
        };
        assert!(refused(&missing).contains("nowhere"));
    }
}
