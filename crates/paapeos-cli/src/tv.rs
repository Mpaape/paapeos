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
//! The package is unsigned. The sign and install commands delegate to the
//! Tizen Studio CLI with the television owner's registered certificates.

mod module;

use crate::args::TvCommand;
use crate::CliError;
use flate2::write::DeflateEncoder;
use flate2::{Compression, Crc};
use paapeos_core::presentation::i18n::Lang;
use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;

/// The page of the package, where the settings are written.
const PAGE: &str = "index.html";
/// The manifest of the package.
const MANIFEST: &str = "config.xml";
/// The package id the repository's manifest carries.
const DEFAULT_PACKAGE: &str = "PaapeOSTV0";
/// What a signature is called inside a package: made by the signing tool,
/// never packed from a directory.
const SIGNATURES: [&str; 3] = ["author-signature.xml", "signature1.xml", "signature2.xml"];

/// The picture of the Samsung package, when the module file has one.
const TILE: &str = "icon.png";
/// The pictures of the Android application, in `res/`.
const ICON: &str = "mipmap-xxxhdpi/icon.png";
const BANNER: &str = "drawable-xhdpi/banner.png";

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
    /// An optional operator-supplied PEM root for the Tizen TLS worker.
    pub ca_certificate: Option<PathBuf>,
    /// A media address the diagnosis page asks the player to open.
    pub probe_media: Option<String>,
    /// The id of another application the diagnosis page tries to open.
    pub probe_app: Option<String>,
    /// The id of the application this television plays a gaming
    /// computer's stream with.
    pub stream_app: Option<String>,
    /// The language the application speaks; the television's own when
    /// not given.
    pub lang: Option<String>,
    /// What the television is called, such as the room it is in.
    pub name: Option<String>,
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
    package_files(pack, true)
}

fn package_files(pack: &Pack, tizen: bool) -> Result<BTreeMap<String, Vec<u8>>, PackError> {
    let use_worker = tizen
        && (pack.ca_certificate.is_some()
            || (pack.module.join("paapeos_tv_tls.js").is_file()
                && pack
                    .server
                    .as_deref()
                    .is_none_or(|server| server.starts_with("https://"))));
    let mut files = BTreeMap::new();
    for (name, bytes) in read_dir(&pack.app)? {
        files.insert(name, bytes);
    }
    // From the module's directory, only what a television loads.
    let mut module = 0;
    for (name, bytes) in read_dir(&pack.module)? {
        if name.starts_with("paapeos_tv_tls") {
            if use_worker
                && matches!(
                    name.as_str(),
                    "paapeos_tv_tls.js" | "paapeos_tv_tls_bg.wasm"
                )
            {
                files.insert(name, bytes);
            }
            continue;
        }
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
    let page = if use_worker {
        configure_worker(
            &mut files,
            page,
            pack.ca_certificate.as_deref(),
            pack.server.as_deref(),
        )?
    } else {
        page
    };
    let page = filled(
        page,
        "paapeos-server",
        pack.server.as_deref().map(origin).transpose()?,
    )?;
    let page = filled(page, "paapeos-probe-media", pack.probe_media.clone())?;
    let page = filled(page, "paapeos-probe-app", pack.probe_app.clone())?;
    let page = filled(page, "paapeos-stream-app", pack.stream_app.clone())?;
    let page = filled(page, "paapeos-lang", language(pack.lang.as_deref())?)?;
    let page = filled(page, "paapeos-name", pack.name.clone())?;
    files.insert(PAGE.to_owned(), page.into_bytes());

    let mut manifest = text(&mut files, MANIFEST)?;
    manifest = replaced(
        manifest,
        MANIFEST,
        r#" version="0.0.0""#,
        &format!(r#" version="{}""#, attribute(&pack.version)),
    )?;
    if files.contains_key(TILE) {
        manifest = replaced(
            manifest,
            MANIFEST,
            "<name>paapeOS</name>",
            &format!("<name>paapeOS</name>\n    <icon src=\"{TILE}\"/>"),
        )?;
    }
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

/// What an Android TV application is made from, and with which settings:
/// the same page and module as [`Pack`], plus the host sources and the
/// manifest template of the Android application.
#[derive(Debug, Clone, Default)]
pub struct AndroidPack {
    /// The directory of the page and the style sheet (`crates/paapeos-tv/app`).
    pub app: PathBuf,
    /// The directory `wasm-bindgen` wrote the module and its glue into.
    pub module: PathBuf,
    /// The directory of `AndroidManifest.xml` and the Java host sources
    /// (`crates/paapeos-tv/android`).
    pub android: PathBuf,
    /// The paapeOS server the television asks.
    pub server: Option<String>,
    /// A media address the diagnosis page asks the player to open.
    pub probe_media: Option<String>,
    /// The id of another application the diagnosis page tries to open.
    pub probe_app: Option<String>,
    /// The id of the application this television plays a gaming
    /// computer's stream with.
    pub stream_app: Option<String>,
    /// The language the application speaks; the television's own when
    /// not given.
    pub lang: Option<String>,
    /// What the television is called, such as the room it is in.
    pub name: Option<String>,
    /// The application id, such as `org.paapeos.tv`.
    pub package: Option<String>,
    /// The version written in the manifest.
    pub version: String,
}

/// The files of an Android TV application, by name in the package: the
/// manifest at the root and the page, style sheet and module under
/// `assets/`, with the settings written in. The Tizen manifest of the
/// page directory is not Android's, and the television script of the
/// page (`$WEBAPIS`) is not loaded there, so both are left out.
///
/// # Errors
///
/// As [`files`], and for an application id or a version that does not fit.
pub fn android_files(pack: &AndroidPack) -> Result<BTreeMap<String, Vec<u8>>, PackError> {
    let base = package_files(
        &Pack {
            app: pack.app.clone(),
            module: pack.module.clone(),
            server: pack.server.clone(),
            ca_certificate: None,
            probe_media: pack.probe_media.clone(),
            probe_app: pack.probe_app.clone(),
            stream_app: pack.stream_app.clone(),
            lang: pack.lang.clone(),
            name: pack.name.clone(),
            package: None,
            version: pack.version.clone(),
        },
        false,
    )?;
    if let Some(media) = &pack.probe_media {
        origin(media)?;
    }
    let package = android_package(pack.package.as_deref())?;
    let mut out = BTreeMap::new();
    for (name, bytes) in base {
        if name == MANIFEST || name == TILE {
            continue;
        }
        if name == PAGE {
            let page = String::from_utf8(bytes)
                .map_err(|_| PackError::Setting(format!("{PAGE} is not UTF-8")))?;
            let page = page.replace("<script src=\"$WEBAPIS/webapis/webapis.js\"></script>", "");
            out.insert("assets/index.html".to_owned(), page.into_bytes());
        } else {
            out.insert(format!("assets/{name}"), bytes);
        }
    }
    let manifest_path = pack.android.join("AndroidManifest.xml");
    let manifest = std::fs::read_to_string(&manifest_path)
        .map_err(|error| PackError::Read(manifest_path.clone(), error))?;
    let mut manifest = replaced(manifest, "AndroidManifest.xml", "__PACKAGE__", &package)?;
    // The pictures, when the module file has them: a television without a
    // banner shows the name on a plain tile.
    let res = pack.android.join("res");
    if res.is_dir() {
        for name in [ICON, BANNER] {
            let path = res.join(name);
            let bytes = std::fs::read(&path).map_err(|error| PackError::Read(path, error))?;
            out.insert(format!("res/{name}"), bytes);
        }
        manifest = replaced(
            manifest,
            "AndroidManifest.xml",
            r#"android:label="paapeOS""#,
            r#"android:label="paapeOS" android:icon="@mipmap/icon" android:banner="@drawable/banner""#,
        )?;
    }
    let manifest = replaced(
        manifest,
        "AndroidManifest.xml",
        "__VERSION_CODE__",
        &version_code(&pack.version)?.to_string(),
    )?;
    let manifest = replaced(
        manifest,
        "AndroidManifest.xml",
        "__VERSION_NAME__",
        &attribute(&pack.version),
    )?;
    let server = pack
        .server
        .as_deref()
        .map(origin)
        .transpose()?
        .unwrap_or_default();
    let manifest = replaced(
        manifest,
        "AndroidManifest.xml",
        "__SERVER__",
        &attribute(&server),
    )?;
    let manifest = replaced(
        manifest,
        "AndroidManifest.xml",
        "__PROBE_MEDIA__",
        &attribute(pack.probe_media.as_deref().unwrap_or_default()),
    )?;
    let manifest = replaced(
        manifest,
        "AndroidManifest.xml",
        "__PROBE_APP__",
        &attribute(pack.probe_app.as_deref().unwrap_or_default()),
    )?;
    let manifest = replaced(
        manifest,
        "AndroidManifest.xml",
        "__STREAM_APP__",
        &attribute(pack.stream_app.as_deref().unwrap_or_default()),
    )?;
    let manifest = replaced(
        manifest,
        "AndroidManifest.xml",
        "__LANG__",
        language(pack.lang.as_deref())?
            .as_deref()
            .unwrap_or_default(),
    )?;
    let manifest = replaced(
        manifest,
        "AndroidManifest.xml",
        "__NAME__",
        &attribute(pack.name.as_deref().unwrap_or_default()),
    )?;
    out.insert("AndroidManifest.xml".to_owned(), manifest.into_bytes());
    Ok(out)
}

/// The language a package is made to speak, as the page takes it.
fn language(given: Option<&str>) -> Result<Option<String>, PackError> {
    given
        .map(|tag| {
            Lang::parse(tag)
                .map(|lang| lang.code().to_owned())
                .ok_or_else(|| PackError::Setting(format!("\"{tag}\" is not en, es or pt")))
        })
        .transpose()
}

/// An Android application id: at least two dot-separated segments of
/// lowercase letters, digits and underscores, each starting with a letter
/// or an underscore.
fn android_package(given: Option<&str>) -> Result<String, PackError> {
    let id = given.unwrap_or("org.paapeos.tv");
    let valid = {
        let mut segments = id.split('.');
        let mut count = 0;
        let mut ok = true;
        for segment in &mut segments {
            count += 1;
            let mut chars = segment.chars();
            let first = chars
                .next()
                .is_some_and(|c| c.is_ascii_lowercase() || c == '_');
            ok &= first
                && segment
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
        }
        ok && count >= 2
    };
    if !valid {
        return Err(PackError::Setting(format!(
            "\"{id}\" is not an Android application id (dot-separated lowercase segments)"
        )));
    }
    Ok(id.to_owned())
}

/// The number Android compares to tell a newer package, the same as
/// `versionCodeOf` in `packaging/android/build.gradle`: `1.2.3` is
/// `1020399`, and its pre-releases come before it (`1.2.3-rc.1` is
/// `1020361`). Both are held to `packaging/android/version-codes.txt`.
fn version_code(version: &str) -> Result<u32, PackError> {
    let refused = || {
        PackError::Setting(format!(
            "\"{version}\" has no Android version code: it is major.minor.patch, minor and patch \
             at most 99, then nothing, -alpha.N or -beta.N (N at most 29) or -rc.N (N at most 38)"
        ))
    };
    let number = |text: &str, most: u32| {
        text.parse::<u32>()
            .ok()
            .filter(|number| *number <= most && text.bytes().all(|b| b.is_ascii_digit()))
            .ok_or_else(refused)
    };
    let (numbers, stage) = match version.split_once('-') {
        None => (version, 99),
        Some((numbers, stage)) => {
            let (name, count) = stage.split_once('.').unwrap_or((stage, "0"));
            let stage = match name {
                "alpha" => number(count, 29)?,
                "beta" => 30 + number(count, 29)?,
                "rc" => 60 + number(count, 38)?,
                _ => return Err(refused()),
            };
            (numbers, stage)
        }
    };
    let parts: Vec<&str> = numbers.split('.').collect();
    let [major, minor, patch] = parts[..] else {
        return Err(refused());
    };
    // Android's highest code is 2100000000.
    let code = number(major, 2099)? * 1_000_000
        + number(minor, 99)? * 10_000
        + number(patch, 99)? * 100
        + stage;
    // Zero is no version code.
    Ok(code.max(1))
}

/// Who signs an Android TV application.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Signer<'a> {
    /// A debug key made for the occasion and thrown away.
    Debug,
    /// The key `alias` of the owner's keystore.
    Owner {
        /// The keystore.
        keystore: &'a Path,
        /// The name of the key in it.
        alias: &'a str,
    },
    /// Nobody: it is signed elsewhere, before anything installs it.
    Nobody,
}

/// Builds the Android TV application at `out`, with the SDK's own tools
/// (`javac`, `d8`, `aapt2`, `zipalign`, `apksigner`, all named by the SDK
/// at `sdk` or `ANDROID_HOME`): the host sources are compiled, dexed and
/// packaged with the files of [`android_files`], aligned and signed.
/// A debug key is made in the staging directory and thrown away with it; the
/// password of the owner's comes from `PAAPEOS_ANDROID_KEYSTORE_PASSWORD`.
///
/// # Errors
///
/// [`PackError`] when a file cannot be read or written, the SDK or a JDK
/// is not there, or a tool fails (its own words are in the error).
pub fn build_android(
    pack: &AndroidPack,
    sdk: Option<&Path>,
    signer: Signer<'_>,
    out: &Path,
) -> Result<(), PackError> {
    let staging = std::env::temp_dir().join(format!(
        "paapeos-android-tv-{}-{}",
        std::process::id(),
        out.file_stem()
            .map(|stem| stem.to_string_lossy().replace('-', "_"))
            .unwrap_or_else(|| "app".to_owned())
    ));
    let _ = std::fs::remove_dir_all(&staging);
    let result = build_android_in(pack, sdk, signer, out, &staging);
    let _ = std::fs::remove_dir_all(&staging);
    result
}

fn build_android_in(
    pack: &AndroidPack,
    sdk: Option<&Path>,
    signer: Signer<'_>,
    out: &Path,
    staging: &Path,
) -> Result<(), PackError> {
    let root = sdk_root(sdk)?;
    let build_tools = newest_dir(&root.join("build-tools"))?;
    let platform = newest_dir(&root.join("platforms"))?;
    let android_jar = platform.join("android.jar");
    if !android_jar.is_file() {
        return Err(PackError::Setting(format!(
            "no android.jar in {}",
            platform.display()
        )));
    }
    let write = |relative: &str, bytes: &[u8]| -> Result<PathBuf, PackError> {
        let path = staging.join(relative);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|error| PackError::Read(parent.to_owned(), error))?;
        }
        std::fs::write(&path, bytes).map_err(|error| PackError::Read(path.clone(), error))?;
        Ok(path)
    };
    let _ = std::fs::remove_dir_all(staging);
    std::fs::create_dir_all(staging).map_err(|error| PackError::Read(staging.to_owned(), error))?;
    for (name, bytes) in android_files(pack)? {
        write(&name, &bytes)?;
    }
    // The host sources, compiled as they are kept in the repository.
    let java_root = pack.android.join("java");
    let mut sources = Vec::new();
    for source in files_under(&java_root)? {
        let relative = source.strip_prefix(&java_root).unwrap_or(&source);
        let target = staging.join("src").join(relative);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|error| PackError::Read(parent.to_owned(), error))?;
        }
        std::fs::copy(&source, &target).map_err(|error| PackError::Read(source.clone(), error))?;
        sources.push(target);
    }
    if sources.is_empty() {
        return Err(PackError::Setting(format!(
            "no Java host sources in {}",
            java_root.display()
        )));
    }
    let classes = staging.join("classes");
    let mut javac = vec![
        "-encoding".to_owned(),
        "UTF-8".to_owned(),
        "-cp".to_owned(),
        android_jar.to_string_lossy().into_owned(),
        "-d".to_owned(),
        classes.to_string_lossy().into_owned(),
    ];
    javac.extend(
        sources
            .iter()
            .map(|path| path.to_string_lossy().into_owned()),
    );
    run_tool(&jdk_tool("javac"), &javac, None)?;
    let mut class_files = Vec::new();
    collect_files(&classes, "class", &mut class_files)?;
    let dex_dir = staging.join("dex");
    std::fs::create_dir_all(&dex_dir).map_err(|error| PackError::Read(dex_dir.clone(), error))?;
    let mut d8 = vec![
        "-cp".to_owned(),
        build_tools
            .join("lib")
            .join("d8.jar")
            .to_string_lossy()
            .into_owned(),
        "com.android.tools.r8.D8".to_owned(),
        "--output".to_owned(),
        dex_dir.to_string_lossy().into_owned(),
    ];
    d8.extend(
        class_files
            .iter()
            .map(|path| path.to_string_lossy().into_owned()),
    );
    run_tool(&jdk_tool("java"), &d8, None)?;
    let base = staging.join("base.apk");
    let aapt2 = build_tools.join(exe_name("aapt2"));
    let mut link = vec![
        "link".to_owned(),
        "-o".to_owned(),
        base.to_string_lossy().into_owned(),
        "-I".to_owned(),
        android_jar.to_string_lossy().into_owned(),
        "--manifest".to_owned(),
        staging
            .join("AndroidManifest.xml")
            .to_string_lossy()
            .into_owned(),
        "--min-sdk-version".to_owned(),
        "26".to_owned(),
        "--target-sdk-version".to_owned(),
        "35".to_owned(),
        "-A".to_owned(),
        staging.join("assets").to_string_lossy().into_owned(),
    ];
    let res = staging.join("res");
    if res.is_dir() {
        let compiled = staging.join("res.zip").to_string_lossy().into_owned();
        run_tool(
            &aapt2,
            &[
                "compile".to_owned(),
                "--dir".to_owned(),
                res.to_string_lossy().into_owned(),
                "-o".to_owned(),
                compiled.clone(),
            ],
            None,
        )?;
        link.push(compiled);
    }
    run_tool(&aapt2, &link, None)?;
    std::fs::copy(dex_dir.join("classes.dex"), staging.join("classes.dex"))
        .map_err(|error| PackError::Read(dex_dir.join("classes.dex"), error))?;
    run_tool(
        &build_tools.join(exe_name("aapt")),
        &[
            "add".to_owned(),
            base.to_string_lossy().into_owned(),
            "classes.dex".to_owned(),
        ],
        Some(staging),
    )?;
    let aligned = staging.join("aligned.apk");
    run_tool(
        &build_tools.join(exe_name("zipalign")),
        &[
            "-f".to_owned(),
            "4".to_owned(),
            base.to_string_lossy().into_owned(),
            aligned.to_string_lossy().into_owned(),
        ],
        None,
    )?;
    if let Some(parent) = out.parent().filter(|parent| !parent.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent)
            .map_err(|error| PackError::Read(parent.to_owned(), error))?;
    }
    let (keystore_path, alias, password) = match signer {
        Signer::Nobody => {
            return std::fs::copy(&aligned, out)
                .map(drop)
                .map_err(|error| PackError::Read(out.to_owned(), error));
        }
        Signer::Owner { keystore, alias } => {
            let password = std::env::var("PAAPEOS_ANDROID_KEYSTORE_PASSWORD").map_err(|_| {
                PackError::Setting(
                    "set PAAPEOS_ANDROID_KEYSTORE_PASSWORD for the keystore's password".to_owned(),
                )
            })?;
            (keystore.to_path_buf(), alias.to_owned(), password)
        }
        Signer::Debug => {
            let path = staging.join("debug.keystore");
            run_tool(
                &jdk_tool("keytool"),
                &[
                    "-genkeypair".to_owned(),
                    "-keystore".to_owned(),
                    path.to_string_lossy().into_owned(),
                    "-alias".to_owned(),
                    "androiddebugkey".to_owned(),
                    "-keyalg".to_owned(),
                    "RSA".to_owned(),
                    "-keysize".to_owned(),
                    "2048".to_owned(),
                    "-validity".to_owned(),
                    "10000".to_owned(),
                    "-storepass".to_owned(),
                    "android".to_owned(),
                    "-keypass".to_owned(),
                    "android".to_owned(),
                    "-dname".to_owned(),
                    "CN=Android Debug,O=Android,C=US".to_owned(),
                ],
                None,
            )?;
            (path, "androiddebugkey".to_owned(), "android".to_owned())
        }
    };
    let apksigner = build_tools.join("lib").join("apksigner.jar");
    run_tool(
        &jdk_tool("java"),
        &[
            "-jar".to_owned(),
            apksigner.to_string_lossy().into_owned(),
            "sign".to_owned(),
            "--ks".to_owned(),
            keystore_path.to_string_lossy().into_owned(),
            "--ks-key-alias".to_owned(),
            alias,
            "--ks-pass".to_owned(),
            format!("pass:{password}"),
            "--key-pass".to_owned(),
            format!("pass:{password}"),
            "--out".to_owned(),
            out.to_string_lossy().into_owned(),
            aligned.to_string_lossy().into_owned(),
        ],
        None,
    )?;
    run_tool(
        &jdk_tool("java"),
        &[
            "-jar".to_owned(),
            apksigner.to_string_lossy().into_owned(),
            "verify".to_owned(),
            out.to_string_lossy().into_owned(),
        ],
        None,
    )
}

/// Runs one SDK or JDK tool; its failure is the error, with its words.
fn run_tool(program: &Path, arguments: &[String], cwd: Option<&Path>) -> Result<(), PackError> {
    let mut command = Command::new(program);
    command.args(arguments);
    if let Some(dir) = cwd {
        command.current_dir(dir);
    }
    let output = command.output().map_err(|error| {
        PackError::Setting(format!("cannot run {}: {error}", program.display()))
    })?;
    if output.status.success() {
        return Ok(());
    }
    let said = String::from_utf8_lossy(&output.stderr);
    let said = if said.trim().is_empty() {
        String::from_utf8_lossy(&output.stdout).into_owned()
    } else {
        said.into_owned()
    };
    Err(PackError::Setting(format!(
        "{} failed ({}): {}",
        program.display(),
        output.status,
        said.trim()
    )))
}

/// The Android SDK root: the one given, else `ANDROID_HOME` or
/// `ANDROID_SDK_ROOT`.
fn sdk_root(given: Option<&Path>) -> Result<PathBuf, PackError> {
    if let Some(path) = given {
        return Ok(path.to_path_buf());
    }
    for name in ["ANDROID_HOME", "ANDROID_SDK_ROOT"] {
        if let Ok(value) = std::env::var(name) {
            if !value.trim().is_empty() {
                return Ok(PathBuf::from(value));
            }
        }
    }
    Err(PackError::Setting(
        "no Android SDK: give --sdk or set ANDROID_HOME".to_owned(),
    ))
}

/// The newest directory in `parent` (build tools `36.0.0`, platforms
/// `android-36`): the greatest name, which is the newest for both.
fn newest_dir(parent: &Path) -> Result<PathBuf, PackError> {
    let read =
        std::fs::read_dir(parent).map_err(|error| PackError::Read(parent.to_owned(), error))?;
    let mut found: Vec<PathBuf> = Vec::new();
    for entry in read {
        let entry = entry.map_err(|error| PackError::Read(parent.to_owned(), error))?;
        if entry.path().is_dir() {
            found.push(entry.path());
        }
    }
    found.sort();
    found
        .into_iter()
        .last()
        .ok_or_else(|| PackError::Setting(format!("{} holds nothing", parent.display())))
}

/// A JDK tool by name: under `JAVA_HOME` when it is set, else on `PATH`.
fn jdk_tool(name: &str) -> PathBuf {
    let file = if cfg!(windows) {
        format!("{name}.exe")
    } else {
        name.to_owned()
    };
    std::env::var_os("JAVA_HOME")
        .map(|home| PathBuf::from(home).join("bin").join(&file))
        .unwrap_or_else(|| PathBuf::from(file))
}

/// A build-tools program's file name on this system.
fn exe_name(name: &str) -> String {
    if cfg!(windows) {
        format!("{name}.exe")
    } else {
        name.to_owned()
    }
}

/// Every file under `dir`, recursively, by path.
fn files_under(dir: &Path) -> Result<Vec<PathBuf>, PackError> {
    let mut found = Vec::new();
    collect_files(dir, "", &mut found)?;
    found.sort();
    Ok(found)
}

/// Every file under `dir` whose name ends in `.<ending>` (every file
/// when `ending` is empty), recursively.
fn collect_files(dir: &Path, ending: &str, found: &mut Vec<PathBuf>) -> Result<(), PackError> {
    let read = std::fs::read_dir(dir).map_err(|error| PackError::Read(dir.to_owned(), error))?;
    let mut entries: Vec<PathBuf> = Vec::new();
    for entry in read {
        let entry = entry.map_err(|error| PackError::Read(dir.to_owned(), error))?;
        entries.push(entry.path());
    }
    entries.sort();
    for path in entries {
        if path.is_dir() {
            collect_files(&path, ending, found)?;
        } else if ending.is_empty()
            || path
                .extension()
                .is_some_and(|ext| ext.to_string_lossy() == ending)
        {
            found.push(path);
        }
    }
    Ok(())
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

fn read_root(path: &Path) -> Result<String, PackError> {
    let bad_pem =
        || PackError::Setting("expected exactly one PEM CA certificate without keys".into());
    let input = std::fs::read_to_string(path).map_err(|e| PackError::Read(path.into(), e))?;
    let ca = input.trim();
    if ca.len() > 65536
        || !ca.starts_with("-----BEGIN CERTIFICATE-----")
        || !ca.ends_with("-----END CERTIFICATE-----")
    {
        return Err(bad_pem());
    }
    let (rest, pem) = x509_parser::pem::parse_x509_pem(ca.as_bytes()).map_err(|_| bad_pem())?;
    let (trailing, cert) =
        x509_parser::parse_x509_certificate(&pem.contents).map_err(|_| bad_pem())?;
    if !rest.is_empty() || !trailing.is_empty() || pem.label != "CERTIFICATE" || !cert.is_ca() {
        return Err(bad_pem());
    }
    Ok(ca.to_owned())
}

/// Put trust material only in the separately signed worker script. The page
/// can request a path but cannot replace the origin or the trust anchor. In a
/// package made for no server the page names the origin, which somebody wrote
/// on the television, and only the public authorities are trusted.
fn configure_worker(
    files: &mut BTreeMap<String, Vec<u8>>,
    page: String,
    path: Option<&Path>,
    server: Option<&str>,
) -> Result<String, PackError> {
    let config = match (server, path) {
        (None, None) => serde_json::Value::Null,
        _ => worker_settings(path, server)?,
    };
    const SCRIPT: &str = "paapeos_tv_tls.js";
    let mut code = text(files, SCRIPT)?;
    if !files.contains_key("paapeos_tv_tls_bg.wasm") {
        return Err(PackError::Missing(
            "paapeos_tv_tls_bg.wasm".into(),
            "build the TLS worker first",
        ));
    }
    code.push_str(&format!("\nconst serverSettings = {config};\n"));
    code.push_str(include_str!("../../paapeos-tv-tls/worker.js"));
    files.insert(SCRIPT.to_owned(), code.into_bytes());
    replaced(
        page,
        PAGE,
        "</head>",
        r#"<meta name="paapeos-tls-worker" content="true"></head>"#,
    )
}

/// The one server the worker connects to, and the root it trusts for it.
fn worker_settings(
    path: Option<&Path>,
    server: Option<&str>,
) -> Result<serde_json::Value, PackError> {
    let bad_origin = || PackError::Setting("--ca-certificate needs an HTTPS server origin".into());
    let origin = server.ok_or_else(bad_origin)?.trim_end_matches('/');
    let url = reqwest::Url::parse(origin).map_err(|_| bad_origin())?;
    if url.scheme() != "https"
        || url.path() != "/"
        || url.query().is_some()
        || url.fragment().is_some()
        || !url.username().is_empty()
        || url.password().is_some()
        || origin
            .bytes()
            .any(|b| !b.is_ascii_graphic() || matches!(b, b'\\' | b'@'))
        || origin
            .strip_prefix("https://")
            .is_none_or(|host| host.contains('/'))
    {
        return Err(bad_origin());
    }
    let host = url
        .host_str()
        .ok_or_else(bad_origin)?
        .trim_matches(['[', ']']);
    let port = url.port_or_known_default().ok_or_else(bad_origin)?;
    let ca = path.map(read_root).transpose()?;
    Ok(serde_json::json!({"origin":origin,"host":host,"port":port,"ca":ca}))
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
pub async fn run(command: &TvCommand, out: &mut dyn Write) -> Result<(), CliError> {
    match command {
        TvCommand::Sign {
            package,
            profile,
            tizen,
        } => {
            let package = widget_path(package)?;
            let tizen = tizen_cli(tizen.as_deref());
            run_tool(
                &tizen,
                &[
                    "package".to_owned(),
                    "-t".to_owned(),
                    "wgt".to_owned(),
                    "-s".to_owned(),
                    profile.clone(),
                    "--".to_owned(),
                    package.to_string_lossy().into_owned(),
                ],
                None,
            )
            .map_err(|error| CliError::Usage(error.to_string()))?;
            writeln!(out, "{}: signed with profile {profile}", package.display())?;
            return Ok(());
        }
        TvCommand::Install {
            package,
            serial,
            tizen,
        } => {
            let package = widget_path(package)?;
            let invalid_path =
                || CliError::Usage(format!("{} has no package file name", package.display()));
            let name = package.file_name().ok_or_else(invalid_path)?;
            let directory = package.parent().ok_or_else(invalid_path)?;
            let tizen = tizen_cli(tizen.as_deref());
            run_tool(
                &tizen,
                &[
                    "install".to_owned(),
                    "-s".to_owned(),
                    serial.clone(),
                    "-n".to_owned(),
                    name.to_string_lossy().into_owned(),
                    "--".to_owned(),
                    directory.to_string_lossy().into_owned(),
                ],
                None,
            )
            .map_err(|error| CliError::Usage(error.to_string()))?;
            writeln!(out, "{}: installed on {serial}", package.display())?;
            return Ok(());
        }
        TvCommand::Deploy {
            package,
            tv,
            apps2samsung,
            partner,
            samsung_cert,
            launch,
        } => {
            let package = widget_path(package)?;
            let cli = apps2samsung
                .clone()
                .unwrap_or_else(|| PathBuf::from(exe_name("apps2samsung-cli")));
            let mut arguments = vec![
                "install".to_owned(),
                package.to_string_lossy().into_owned(),
                "--tv".to_owned(),
                tv.to_string(),
                "--plain".to_owned(),
                "--no-browser".to_owned(),
            ];
            for (enabled, flag) in [
                (*partner, "--partner"),
                (*samsung_cert, "--samsung-cert"),
                (*launch, "--launch"),
            ] {
                if enabled {
                    arguments.push(flag.to_owned());
                }
            }
            run_tool(&cli, &arguments, None).map_err(|error| CliError::Usage(error.to_string()))?;
            writeln!(out, "{}: signed and installed on {tv}", package.display())?;
            return Ok(());
        }
        _ => {}
    }
    if let TvCommand::PackAndroid {
        app,
        module,
        yes,
        android,
        out: file,
        server,
        probe_media,
        probe_app,
        stream_app,
        lang,
        name,
        package_id,
        sdk,
        keystore,
        key_alias,
        unsigned,
    } = command
    {
        let signer = match (keystore, key_alias) {
            _ if *unsigned => Signer::Nobody,
            (None, _) => Signer::Debug,
            (Some(keystore), Some(alias)) => Signer::Owner { keystore, alias },
            (Some(_), None) => {
                return Err(CliError::Usage(
                    "give --key-alias with --keystore".to_owned(),
                ))
            }
        };
        let parts = module::parts(module.as_deref(), *yes).await?;
        let pack = AndroidPack {
            app: app.clone().unwrap_or_else(|| parts.app.clone()),
            module: parts.module.clone(),
            android: android.clone().unwrap_or_else(|| parts.android.clone()),
            server: server.clone(),
            probe_media: probe_media.clone(),
            probe_app: probe_app.clone(),
            stream_app: stream_app.clone(),
            lang: lang.map(|lang| lang.code().to_owned()),
            name: name.clone(),
            package: package_id.clone(),
            version: env!("CARGO_PKG_VERSION").to_owned(),
        };
        build_android(&pack, sdk.as_deref(), signer, file)
            .map_err(|error| CliError::Usage(error.to_string()))?;
        let state = if *unsigned { "unsigned" } else { "signed" };
        writeln!(out, "{}: {state} Android TV application", file.display())?;
        return Ok(());
    }
    let TvCommand::Pack {
        app,
        module,
        yes,
        out: file,
        server,
        ca_certificate,
        probe_media,
        probe_app,
        stream_app,
        lang,
        name,
        package_id,
    } = command
    else {
        unreachable!("other television commands are handled above")
    };
    let parts = module::parts(module.as_deref(), *yes).await?;
    let pack = Pack {
        app: app.clone().unwrap_or_else(|| parts.app.clone()),
        module: parts.module.clone(),
        server: server.clone(),
        ca_certificate: ca_certificate.clone(),
        probe_media: probe_media.clone(),
        probe_app: probe_app.clone(),
        stream_app: stream_app.clone(),
        lang: lang.map(|lang| lang.code().to_owned()),
        name: name.clone(),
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
         paapeos tv sign --profile <profile> {}",
        file.display()
    )?;
    Ok(())
}

fn tizen_cli(given: Option<&Path>) -> PathBuf {
    given
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from(if cfg!(windows) { "tizen.bat" } else { "tizen" }))
}

fn widget_path(path: &Path) -> Result<PathBuf, CliError> {
    if path.extension().and_then(|extension| extension.to_str()) != Some("wgt") || !path.is_file() {
        return Err(CliError::Usage(format!(
            "{} is not an existing .wgt file",
            path.display()
        )));
    }
    Ok(std::path::absolute(path)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::read::DeflateDecoder;
    use std::io::Read;

    #[test]
    fn a_version_has_the_android_code_of_the_table() {
        let table: Vec<(&str, u32)> = include_str!("../../../packaging/android/version-codes.txt")
            .lines()
            .filter(|line| !line.starts_with('#') && !line.trim().is_empty())
            .map(|line| {
                let (version, code) = line.trim().split_once(' ').expect("two columns");
                (version, code.parse().expect("a number"))
            })
            .collect();
        for (version, code) in &table {
            assert_eq!(version_code(version).expect(version), *code, "{version}");
        }
        assert!(
            table
                .iter()
                .any(|(version, _)| *version == env!("CARGO_PKG_VERSION")),
            "packaging/android/version-codes.txt has no line for this version"
        );
    }

    #[test]
    fn a_pre_release_comes_before_its_release_and_after_the_one_before() {
        let codes: Vec<u32> = [
            "1.2.2",
            "1.2.3-alpha",
            "1.2.3-alpha.29",
            "1.2.3-beta",
            "1.2.3-beta.29",
            "1.2.3-rc",
            "1.2.3-rc.38",
            "1.2.3",
            "1.3.0-alpha.1",
            "2.0.0",
        ]
        .iter()
        .map(|version| version_code(version).expect(version))
        .collect();
        assert!(codes.is_sorted_by(|a, b| a < b), "{codes:?}");
    }

    #[test]
    fn a_version_whose_code_would_meet_another_is_refused() {
        for version in [
            "1.100.0",
            "1.2.100",
            "2100.0.0",
            "1.2.3-alpha.30",
            "1.2.3-beta.30",
            "1.2.3-rc.39",
            "1.2.3-nightly.1",
            "1.2.3-rc.1.2",
            "1.2.3+build",
            "1.2.+3",
            "1.2",
            "1.2.3.4",
            "",
        ] {
            assert!(version_code(version).is_err(), "{version}");
        }
    }

    fn temp(temps: &tempfile::TempDir, name: &str) -> PathBuf {
        let dir = temps
            .path()
            .join(format!("paapeos-tv-pack-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("a temporary directory");
        dir
    }

    /// The repository's own page, manifest and style, and a module made up
    /// of bytes that deflate and bytes that do not.
    fn lab(temps: &tempfile::TempDir, name: &str) -> Pack {
        let module = temp(temps, name);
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

    #[test]
    fn private_root_is_explicit_signed_and_scoped_to_https() {
        let temps = tempfile::TempDir::with_prefix("paapeos-tv-pack-").unwrap();
        let mut p = lab(&temps, "worker");
        let ca = p.module.join("root.pem");
        let mut params = rcgen::CertificateParams::default();
        params.is_ca = rcgen::IsCa::Ca(rcgen::BasicConstraints::Unconstrained);
        let key = rcgen::KeyPair::generate().unwrap();
        let root = params.self_signed(&key).unwrap().pem();
        std::fs::write(&ca, &root).unwrap();
        p.ca_certificate = Some(ca.clone());
        p.server = Some("https://example.org:8443".into());
        assert!(files(&p).is_err());
        for name in ["paapeos_tv_tls.js", "paapeos_tv_tls_bg.wasm"] {
            std::fs::write(p.module.join(name), "worker").unwrap();
        }
        let data = files(&p).unwrap();
        let worker = std::str::from_utf8(&data["paapeos_tv_tls.js"]).unwrap();
        assert!(worker.contains("BEGIN CERTIFICATE"));
        assert!(worker.contains(r#""port":8443"#));
        assert!(std::str::from_utf8(&data[PAGE])
            .unwrap()
            .contains("paapeos-tls-worker"));
        for bad in [
            "http://example.org",
            "https://user@example.org",
            "https://example.org/path",
        ] {
            p.server = Some(bad.into());
            assert!(files(&p).is_err());
        }
        p.server = Some("https://example.org".into());
        for bad in [
            format!("{root}{}", key.serialize_pem()),
            format!("{root}{root}"),
            "junk".to_owned(),
        ] {
            std::fs::write(&ca, bad).unwrap();
            assert!(files(&p).is_err());
        }
        p.ca_certificate = None;
        let public = files(&p).unwrap();
        let worker = std::str::from_utf8(&public["paapeos_tv_tls.js"]).unwrap();
        assert!(worker.contains(r#""ca":null"#));
        assert!(!worker.contains("BEGIN CERTIFICATE"));
        // No server: one written on the television is reached through the
        // worker too, with the public authorities.
        p.server = None;
        let any = files(&p).unwrap();
        let worker = std::str::from_utf8(&any["paapeos_tv_tls.js"]).unwrap();
        assert!(worker.contains("const serverSettings = null;"));
        assert!(std::str::from_utf8(&any[PAGE])
            .unwrap()
            .contains("paapeos-tls-worker"));
        p.ca_certificate = Some(ca);
        assert!(files(&p).is_err(), "a root is for one server");
    }

    #[test]
    fn deployment_refuses_a_missing_widget_or_other_file_type() {
        let temps = tempfile::TempDir::with_prefix("paapeos-tv-pack-").unwrap();
        let dir = temp(&temps, "deployment");
        let missing = dir.join("missing.wgt");
        assert!(widget_path(&missing).is_err());
        let apk = dir.join("other.apk");
        std::fs::write(&apk, []).expect("apk");
        assert!(widget_path(&apk).is_err());
        let widget = dir.join("test package.wgt");
        std::fs::write(
            &widget,
            package(&lab(&temps, "deployment-widget")).expect("package"),
        )
        .expect("widget");
        assert_eq!(widget_path(&widget).expect("path"), widget);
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
        let temps = tempfile::TempDir::with_prefix("paapeos-tv-pack-").unwrap();
        let pack = lab(&temps, "round-trip");
        let archive = package(&pack).expect("a package");
        let read = unzip(&archive);
        assert_eq!(read, files(&pack).expect("files"));
        assert_eq!(
            read.keys().map(String::as_str).collect::<Vec<_>>(),
            [
                "archivo-OFL.txt",
                "archivo.woff2",
                "config.xml",
                "index.html",
                "night-city.png",
                "paapeos_tv.js",
                "paapeos_tv_bg.wasm",
                "tv-bootstrap.js",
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
        let temps = tempfile::TempDir::with_prefix("paapeos-tv-pack-").unwrap();
        let pack = Pack {
            server: Some("https://paapeos.example.org:8443/".to_owned()),
            probe_media: Some("https://media.example.org/a film.mkv?x=\"1\"&y=<2>".to_owned()),
            probe_app: Some("org.example.player".to_owned()),
            stream_app: Some("org.example.stream".to_owned()),
            lang: Some("pt-BR".to_owned()),
            name: Some("Living room".to_owned()),
            package: Some("Ab3dEf6hIj".to_owned()),
            ..lab(&temps, "settings")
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
        assert!(page.contains(r#"<meta name="paapeos-stream-app" content="org.example.stream">"#));
        assert!(page.contains(r#"<meta name="paapeos-lang" content="pt">"#));
        assert!(page.contains(r#"<meta name="paapeos-name" content="Living room">"#));
        let unknown = Pack {
            lang: Some("tlh".to_owned()),
            ..lab(&temps, "unknown-language")
        };
        let refused = super::files(&unknown).expect_err("a language nobody speaks here");
        assert!(refused.to_string().contains("tlh"), "{refused}");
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
    fn the_android_application_carries_the_page_as_assets() {
        let temps = tempfile::TempDir::with_prefix("paapeos-tv-pack-").unwrap();
        let pack = AndroidPack {
            android: Path::new(env!("CARGO_MANIFEST_DIR")).join("../paapeos-tv/android"),
            server: Some("https://paapeos.example.org:8443/".to_owned()),
            probe_app: Some("org.example.player".to_owned()),
            stream_app: Some("org.example.stream".to_owned()),
            lang: Some("es".to_owned()),
            name: Some("Living room".to_owned()),
            ..AndroidPack {
                app: Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("../paapeos-tv/app")
                    .to_path_buf(),
                module: lab(&temps, "android").module,
                version: "1.2.3".to_owned(),
                ..AndroidPack::default()
            }
        };
        let files = android_files(&pack).expect("files");
        assert_eq!(
            files.keys().map(String::as_str).collect::<Vec<_>>(),
            [
                "AndroidManifest.xml",
                "assets/archivo-OFL.txt",
                "assets/archivo.woff2",
                "assets/index.html",
                "assets/night-city.png",
                "assets/paapeos_tv.js",
                "assets/paapeos_tv_bg.wasm",
                "assets/tv-bootstrap.js",
                "assets/tv.css"
            ]
        );
        let manifest = String::from_utf8(files["AndroidManifest.xml"].clone()).expect("text");
        assert!(
            manifest.contains(r#"package="org.paapeos.tv""#),
            "{manifest}"
        );
        assert!(
            manifest.contains(r#"android:versionCode="1020399""#),
            "{manifest}"
        );
        assert!(
            manifest.contains(r#"android:versionName="1.2.3""#),
            "{manifest}"
        );
        assert!(
            manifest.contains("android.intent.category.LEANBACK_LAUNCHER"),
            "{manifest}"
        );
        assert!(
            manifest.contains(r#"android:value="https://paapeos.example.org:8443""#),
            "{manifest}"
        );
        assert!(
            manifest.contains(r#"android:value="org.example.player""#),
            "{manifest}"
        );
        assert!(
            manifest.contains(
                r#"android:name="paapeos.stream_app" android:value="org.example.stream""#
            ),
            "{manifest}"
        );
        assert!(
            manifest.contains(r#"android:name="paapeos.lang" android:value="es""#)
                && manifest.contains(r#"android:name="paapeos.name" android:value="Living room""#),
            "{manifest}"
        );
        assert!(
            !manifest.contains("__"),
            "every placeholder filled: {manifest}"
        );
        let page = String::from_utf8(files["assets/index.html"].clone()).expect("text");
        assert!(
            !page.contains("$WEBAPIS"),
            "no Tizen script on Android: {page}"
        );
        assert!(page.contains(
            r#"<meta name="paapeos-server" content="https://paapeos.example.org:8443">"#
        ));
    }

    #[test]
    fn each_package_has_the_pictures_of_the_module_file() {
        let temps = tempfile::TempDir::with_prefix("paapeos-tv-pack-").unwrap();
        let app = temp(&temps, "pictures-app");
        let repository = Path::new(env!("CARGO_MANIFEST_DIR")).join("../paapeos-tv");
        for name in [PAGE, MANIFEST] {
            std::fs::copy(repository.join("app").join(name), app.join(name)).expect("copied");
        }
        std::fs::write(app.join(TILE), "a tile").expect("written");
        let pack = Pack {
            app: app.clone(),
            ..lab(&temps, "pictures")
        };
        let samsung = files(&pack).expect("files");
        assert_eq!(samsung[TILE], b"a tile");
        let manifest = String::from_utf8(samsung[MANIFEST].clone()).expect("text");
        assert!(manifest.contains(r#"<icon src="icon.png"/>"#), "{manifest}");

        let android = temp(&temps, "pictures-android");
        std::fs::copy(
            repository.join("android/AndroidManifest.xml"),
            android.join("AndroidManifest.xml"),
        )
        .expect("copied");
        for name in [ICON, BANNER] {
            let path = android.join("res").join(name);
            std::fs::create_dir_all(path.parent().expect("a directory")).expect("made");
            std::fs::write(path, name).expect("written");
        }
        let files = android_files(&AndroidPack {
            app,
            module: pack.module,
            android,
            version: "1.2.3".to_owned(),
            ..AndroidPack::default()
        })
        .expect("files");
        assert_eq!(files["res/drawable-xhdpi/banner.png"], BANNER.as_bytes());
        assert_eq!(files["res/mipmap-xxxhdpi/icon.png"], ICON.as_bytes());
        assert!(!files.contains_key("assets/icon.png"), "the other's");
        let manifest = String::from_utf8(files["AndroidManifest.xml"].clone()).expect("text");
        assert!(
            manifest.contains(r#"android:icon="@mipmap/icon" android:banner="@drawable/banner""#),
            "{manifest}"
        );
    }

    #[test]
    fn an_android_application_id_that_does_not_fit_is_refused() {
        let temps = tempfile::TempDir::with_prefix("paapeos-tv-pack-").unwrap();
        let pack = AndroidPack {
            android: Path::new(env!("CARGO_MANIFEST_DIR")).join("../paapeos-tv/android"),
            package: Some("Paapeos TV".to_owned()),
            ..AndroidPack {
                app: Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("../paapeos-tv/app")
                    .to_path_buf(),
                module: lab(&temps, "android-id").module,
                version: "1.2.3".to_owned(),
                ..AndroidPack::default()
            }
        };
        let why = android_files(&pack).expect_err("refused").to_string();
        assert!(why.contains("application id"), "{why}");
    }

    #[test]
    fn with_no_settings_the_package_reaches_nothing() {
        let temps = tempfile::TempDir::with_prefix("paapeos-tv-pack-").unwrap();
        let files = files(&lab(&temps, "bare")).expect("files");
        let manifest = String::from_utf8(files[MANIFEST].clone()).expect("text");
        assert!(!manifest.contains("<access"));
        assert!(manifest.contains(DEFAULT_PACKAGE));
        let page = String::from_utf8(files[PAGE].clone()).expect("text");
        assert_eq!(page.matches(r#"content="">"#).count(), 6);
    }

    #[test]
    fn what_cannot_be_packed_is_refused_with_the_reason() {
        let temps = tempfile::TempDir::with_prefix("paapeos-tv-pack-").unwrap();
        let refused = |pack: &Pack| package(pack).expect_err("refused").to_string();

        let pack = Pack {
            package: Some("short".to_owned()),
            ..lab(&temps, "package-id")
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
                ..lab(&temps, "address")
            };
            assert!(refused(&pack).contains(address), "{address}");
        }

        let pack = lab(&temps, "no-module");
        std::fs::remove_file(pack.module.join("paapeos_tv_bg.wasm")).expect("removed");
        assert!(refused(&pack).contains("run wasm-bindgen first"));

        let pack = lab(&temps, "signature");
        std::fs::write(pack.module.join("signature1.xml.js"), "").expect("written");
        assert!(
            package(&pack).is_ok(),
            "only the exact names are signatures"
        );
        let app = temp(&temps, "signed-app");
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
