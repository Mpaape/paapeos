//! Reports of failures (ADR 60) as the desktop, the phone's client and the
//! terminal make them: where the person has been, what waits for their
//! consent, and the note a program that ends by itself leaves behind.
//!
//! Nothing here is sent by itself. [`Shelf`] keeps at most two small files in
//! a private directory of the application: a report that could not be sent,
//! and what [`watch`] wrote as the program ended. The next start offers them.
//!
//! # Examples
//!
//! ```
//! use paapeos_client::reports::{App, Shelf, Trail, Why};
//! use paapeos_core::failure;
//!
//! let app = App::new(failure::Client::Terminal, "0.14.0", "linux");
//! let trail = Trail::default();
//! trail.visit("overview");
//! let report = app.report("overview", "C-APP-500".into(), &trail);
//!
//! let directory = std::env::temp_dir().join("paapeos-reports-example");
//! let shelf = Shelf::new(directory.clone());
//! shelf.keep(&report)?;
//! assert_eq!(shelf.waiting(), [(Why::Unsent, report)]);
//! shelf.discard(Why::Unsent);
//! assert!(shelf.waiting().is_empty());
//! # std::fs::remove_dir_all(directory)?;
//! # Ok::<(), std::io::Error>(())
//! ```

use crate::{Client, ClientError};
use paapeos_core::failure::{self, FailureKind, Report, STEPS_MAX};
use paapeos_core::model::time;
use paapeos_core::presentation::i18n::{I18n, Lang};
use serde::Deserialize;
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

/// The largest file read back: a report is far smaller.
const FILE_MAX: u64 = 16 * 1024;
/// How many bytes the note of a program that ended may have.
const ENDED_MAX: usize = 2048;

/// A report the server took.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Received {
    /// The report's id.
    pub id: String,
    /// What it is counted with: `D-APP-000@shell`.
    pub key: String,
}

impl Client {
    /// `POST /api/v1/reports`: sends `report`, cleaned, to the person's own
    /// server.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`].
    pub async fn report(&self, report: &Report) -> Result<Received, ClientError> {
        let body = report.clone().cleaned();
        self.send_json(reqwest::Method::POST, "api/v1/reports", Some(&body))
            .await
    }
}

/// The names of the last places of the application a person was in, the
/// oldest first. Only names written in the program can be put in it, so it
/// never holds an address or a title.
#[derive(Debug, Clone, Default)]
pub struct Trail(Arc<Mutex<Vec<&'static str>>>);

impl Trail {
    /// Notes that the person is now in `place`; the same place again is not
    /// another step.
    pub fn visit(&self, place: &'static str) {
        let mut places = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if places.last() == Some(&place) {
            return;
        }
        if places.len() == STEPS_MAX {
            places.remove(0);
        }
        places.push(place);
    }

    /// The places, as a report carries them: the server's places have no
    /// hyphen.
    #[must_use]
    pub fn steps(&self) -> Vec<String> {
        let places = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        places.iter().map(|place| place.replace('-', "_")).collect()
    }
}

/// What a report says of the application itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct App {
    client: failure::Client,
    version: &'static str,
    system: String,
}

impl App {
    /// The application `client`, of this version, on this system
    /// (`Android 14`).
    #[must_use]
    pub fn new(client: failure::Client, version: &'static str, system: &str) -> App {
        App {
            client,
            version,
            system: system.to_string(),
        }
    }

    /// Which application it is.
    #[must_use]
    pub fn client(&self) -> failure::Client {
        self.client
    }

    /// The report, cleaned, of a failure with `code` in `place`, now.
    #[must_use]
    pub fn report(&self, place: &str, code: String, trail: &Trail) -> Report {
        Report {
            client: self.client,
            version: self.version.to_string(),
            system: self.system.clone(),
            // The server's places have no hyphen.
            place: place.replace('-', "_"),
            code,
            at: time::rfc3339(time::now_unix()),
            steps: trail.steps(),
            note: None,
            ended: None,
        }
        .cleaned()
    }
}

/// Why a report waits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Why {
    /// The program ended by itself.
    Ended,
    /// It could not be sent, or nobody has seen it yet.
    Unsent,
}

impl Why {
    fn file(self) -> &'static str {
        match self {
            Why::Ended => "ended.json",
            Why::Unsent => "report.json",
        }
    }
}

/// The private directory where reports wait for the person's consent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shelf(PathBuf);

impl Shelf {
    /// The reports in `directory`, which is made when one is kept.
    #[must_use]
    pub fn new(directory: PathBuf) -> Shelf {
        Shelf(directory)
    }

    /// Keeps `report`, cleaned, in the place of the one that waited.
    ///
    /// # Errors
    ///
    /// When the directory or the file cannot be written.
    pub fn keep(&self, report: &Report) -> std::io::Result<()> {
        private_directory(&self.0)?;
        let text = serde_json::to_vec(&report.clone().cleaned())?;
        let path = self.0.join(Why::Unsent.file());
        let temporary = path.with_extension("new");
        private_file(&temporary)?.write_all(&text)?;
        fs::rename(temporary, path)
    }

    /// What waits, cleaned: how the program ended first. A file that cannot
    /// be understood is removed, or it would be in the way for ever.
    #[must_use]
    pub fn waiting(&self) -> Vec<(Why, Report)> {
        [Why::Ended, Why::Unsent]
            .into_iter()
            .filter_map(|why| {
                let mut text = String::new();
                File::open(self.0.join(why.file()))
                    .ok()?
                    .take(FILE_MAX)
                    .read_to_string(&mut text)
                    .ok()?;
                match serde_json::from_str::<Report>(&text) {
                    Ok(report) => Some((why, report.cleaned())),
                    Err(_) => {
                        self.discard(why);
                        None
                    }
                }
            })
            .collect()
    }

    /// Forgets the report that waits for this reason.
    pub fn discard(&self, why: Why) {
        // One that stays is offered again.
        let _ = fs::remove_file(self.0.join(why.file()));
    }
}

/// Everything `report` holds, line by line, as the name of each line and what
/// it says: what a person sees before it is sent.
#[must_use]
pub fn lines(report: &Report, i18n: &I18n, lang: Lang) -> Vec<(String, String)> {
    let client = serde_json::to_value(report.client).unwrap_or_default();
    let client = format!("reports.client.{}", client.as_str().unwrap_or_default());
    let line = |name: &str, value: String| {
        let key = format!("reports.field.{name}");
        (i18n.t(lang, &key).to_string(), value)
    };
    let mut lines = vec![
        line("application", i18n.t(lang, &client).to_string()),
        line("version", report.version.clone()),
        line("system", report.system.clone()),
        line("place", report.place.clone()),
        line("code", report.code.clone()),
        line("time", report.at.clone()),
        line("steps", report.steps.join(" → ")),
    ];
    if let Some(site) = &report.ended {
        lines.push(line("ended", site.clone()));
    }
    if let Some(note) = &report.note {
        lines.push(line("note", note.clone()));
    }
    lines
}

/// A sentence of the locales about a failure, naming the `service` it is
/// about where it says `{service}`, with a capital where that begins it.
///
/// # Examples
///
/// ```
/// use paapeos_client::reports::about;
///
/// assert_eq!(about("{service} is away.", "a service"), "A service is away.");
/// assert_eq!(about("paapeOS is not.", "a service"), "paapeOS is not.");
/// ```
#[must_use]
pub fn about(sentence: &str, service: &str) -> String {
    let mut letters = service.chars();
    match (sentence.strip_prefix("{service}"), letters.next()) {
        (Some(rest), Some(first)) => {
            let first = first.to_uppercase();
            format!(
                "{first}{}{}",
                letters.as_str(),
                rest.replace("{service}", service)
            )
        }
        _ => sentence.replace("{service}", service),
    }
}

/// From now on, a panic leaves a note on `shelf` before the program ends:
/// the application, its version and system, the file and line of the source,
/// the last places. Never the panic's message, which may hold anything, nor
/// the environment. What the program did on a panic it still does, so the
/// usual message reaches a terminal.
///
/// Call it once, as the program starts, on the thread the program ends with:
/// a panic on another one stops a task and not the program, unless it was
/// built to abort. Without a directory to write in it does nothing.
pub fn watch(shelf: &Shelf, app: &App, trail: &Trail) {
    if private_directory(&shelf.0).is_err() {
        return;
    }
    // All that can be written now is: as the program ends, memory may be
    // what is missing.
    let code = failure::code(app.client, FailureKind::Inside, None);
    let mut report = app.report("start", code, &Trail::default());
    report.ended = None;
    let Ok(mut head) = serde_json::to_value(&report) else {
        return;
    };
    if let Some(fields) = head.as_object_mut() {
        for late in ["at", "place", "steps"] {
            fields.remove(late);
        }
    }
    let head = head.to_string();
    let Some(head) = head.strip_suffix('}').map(str::to_string) else {
        return;
    };
    let path = shelf.0.join(Why::Ended.file());
    let trail = trail.clone();
    let written = AtomicBool::new(false);
    let program = std::thread::current().id();
    let before = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |panic| {
        let ends = cfg!(panic = "abort") || std::thread::current().id() == program;
        // The first panic is the cause; what follows it is not.
        if ends && !written.swap(true, Ordering::SeqCst) {
            let mut note = [0_u8; ENDED_MAX];
            let mut rest = &mut note[..];
            let site = panic.location().map(|at| (at.file(), at.line()));
            if ended(&mut rest, &head, &trail, site).is_ok() {
                let left = rest.len();
                let text = note.get(..ENDED_MAX - left).unwrap_or_default();
                let _ = private_file(&path).and_then(|mut file| file.write_all(text));
            }
        }
        before(panic);
    }));
}

/// Writes a place's name as the server takes it, without a hyphen. Nothing is
/// allocated: the program is ending.
fn name(out: &mut impl Write, place: &str) -> std::io::Result<()> {
    for byte in place.bytes() {
        out.write_all(&[if byte == b'-' { b'_' } else { byte }])?;
    }
    Ok(())
}

/// Writes the note of a program that ends: `head`, then what is only known
/// now.
fn ended(
    out: &mut impl Write,
    head: &str,
    trail: &Trail,
    site: Option<(&str, u32)>,
) -> std::io::Result<()> {
    write!(out, "{head},\"at\":\"{}\"", time::rfc3339(time::now_unix()))?;
    // Whoever holds it may be who panicked: never wait for it.
    let steps = trail.0.try_lock();
    let steps = steps.as_ref().map_or(&[][..], |steps| steps.as_slice());
    out.write_all(b",\"place\":\"")?;
    name(out, steps.last().unwrap_or(&"start"))?;
    out.write_all(b"\",\"steps\":[")?;
    for (n, step) in steps.iter().enumerate() {
        out.write_all(if n == 0 { b"\"" } else { b",\"" })?;
        name(out, step)?;
        out.write_all(b"\"")?;
    }
    out.write_all(b"]")?;
    if let Some((file, line)) = site {
        out.write_all(b",\"ended\":\"")?;
        for byte in from_its_crate(file).bytes() {
            let safe = byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'_' | b'/');
            out.write_all(&[match byte {
                b'\\' => b'/',
                byte if safe => byte,
                _ => b'_',
            }])?;
        }
        write!(out, ":{line}\"")?;
    }
    out.write_all(b"}")
}

/// The path of a source file from its crate's folder on
/// (`paapeos-desktop/src/app.rs`), or only its name: the folders above name
/// the computer it was built on.
fn from_its_crate(file: &str) -> &str {
    let slash = |c: char| matches!(c, '/' | '\\');
    let starts = |end: usize| file[..end].rfind(slash).map_or(0, |at| at + 1);
    match file.rfind("/src/").or_else(|| file.rfind("\\src\\")) {
        Some(src) => &file[starts(src)..],
        None => &file[starts(file.len())..],
    }
}

/// Makes `directory`, readable only by its owner.
fn private_directory(directory: &Path) -> std::io::Result<()> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(directory)
}

/// Opens `path` to be written anew, readable only by its owner.
fn private_file(path: &Path) -> std::io::Result<File> {
    let mut options = File::options();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_trail_keeps_the_last_ten_places_and_no_place_twice_in_a_row() {
        let trail = Trail::default();
        for place in ["home", "home", "media", "home"] {
            trail.visit(place);
        }
        assert_eq!(trail.steps(), ["home", "media", "home"]);
        for _ in 0..10 {
            trail.visit("files");
            trail.visit("games");
        }
        assert_eq!(trail.steps().len(), STEPS_MAX);
        assert_eq!(trail.steps()[0], "files");
    }

    #[test]
    fn a_source_file_is_named_from_its_crate_on() {
        for (file, kept) in [
            (
                r"crates\paapeos-desktop\src\app.rs",
                r"paapeos-desktop\src\app.rs",
            ),
            (
                "/home/ana/.cargo/registry/src/index-1/wry-0.58.0/src/lib.rs",
                "wry-0.58.0/src/lib.rs",
            ),
            (
                "/rustc/1a2b/library/core/src/option.rs",
                "core/src/option.rs",
            ),
            ("src/main.rs", "main.rs"),
            ("/home/ana/work/tests/it.rs", "it.rs"),
        ] {
            assert_eq!(from_its_crate(file), kept);
        }
    }

    #[test]
    fn what_is_written_as_it_ends_is_a_clean_report() {
        let trail = Trail::default();
        trail.visit("sign_in");
        trail.visit("my-place");
        let head =
            r#"{"client":"phone","version":"0.14.0","system":"Android 14","code":"P-APP-000""#;
        let mut out = Vec::new();
        let site = Some((r"C:\Users\ana\it's\src\app.rs", 7));
        ended(&mut out, head, &trail, site).unwrap();
        let report: Report = serde_json::from_slice(&out).unwrap();
        assert_eq!(report.clone().cleaned(), report);
        assert_eq!(report.key(), "P-APP-000@my_place");
        assert_eq!(report.steps, ["sign_in", "my_place"]);
        assert_eq!(report.ended.as_deref(), Some("it_s/src/app.rs:7"));
        // Too long for its bound: nothing is written, and nothing panics.
        assert!(ended(&mut &mut [0_u8; 40][..], head, &trail, site).is_err());
    }

    #[test]
    fn a_file_that_makes_no_sense_is_not_offered_and_does_not_stay() {
        let directory =
            std::env::temp_dir().join(format!("paapeos-shelf-odd-{}", std::process::id()));
        fs::create_dir_all(&directory).unwrap();
        fs::write(directory.join("ended.json"), "{\"client\":").unwrap();
        let shelf = Shelf::new(directory.clone());
        assert!(shelf.waiting().is_empty());
        assert!(!directory.join("ended.json").exists());
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn every_line_of_a_report_has_its_name_in_every_language() {
        let i18n = I18n::load().unwrap();
        for client in failure::Client::ALL {
            let app = App::new(client, "0.14.0", "linux");
            let mut report = app.report("home", "D-APP-000".into(), &Trail::default());
            report.ended = Some("app.rs:1".into());
            report.note = Some("twice".into());
            for lang in Lang::ALL {
                let lines = lines(&report, &i18n, lang);
                assert_eq!(lines.len(), 9);
                for (name, value) in lines {
                    assert!(!name.contains("reports.") && !value.contains("reports."));
                }
            }
        }
    }
}
