//! What the desktop's and the phone's own pages say when something went wrong
//! (ADR 60), and the report a person may send: one mapping and one drawing
//! for the two applications.
//!
//! [`Failure`] is what the page of a failure says, [`Sheet`] what the page of
//! a report says, and [`Desk`] decides which of them is shown. The kinds, the
//! codes, what can be done and the cleaning of a report are
//! [`paapeos_core::failure`]'s, and the sentences are in the locales.

use crate::page::{button, escape};
use paapeos_client::reports::{about, lines, watch, App, Shelf, Trail, Why};
use paapeos_client::{ClientError, Trouble};
use paapeos_core::failure::{code, Client, FailureKind, Remedy, Report, NOTE_MAX};
use paapeos_core::presentation::i18n::{I18n, Lang};
use std::path::PathBuf;

/// A failure met while talking to the server, before the shell opens.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failure {
    client: Client,
    kind: FailureKind,
    status: Option<u16>,
    place: &'static str,
    url: String,
    said: String,
    untrusted: bool,
    /// What is wrong with the way there, when it is known better than that
    /// nobody answers.
    trouble: Option<Trouble>,
    /// The version of a server this program does not fit.
    misfit: Option<String>,
}

impl Failure {
    /// What to say about `error`, met by `client` in its place `place` while
    /// talking to the server at `url`. `None` when nothing was asked, because
    /// the client's own configuration is wrong.
    ///
    /// # Examples
    ///
    /// ```
    /// use paapeos_client::ClientError;
    /// use paapeos_core::failure::Client;
    /// use paapeos_desktop::failure::Failure;
    ///
    /// let error = ClientError::Unreachable("connection refused".into());
    /// let url = "https://paapeos.homelab.example/";
    /// let failure = Failure::met(Client::Desktop, "connecting", url, &error);
    /// assert_eq!(failure.unwrap().code(), "D-NET-000");
    /// ```
    #[must_use]
    pub fn met(
        client: Client,
        place: &'static str,
        url: &str,
        error: &ClientError,
    ) -> Option<Failure> {
        let (kind, status) = error.failure()?;
        // Only the server itself is asked here, no service behind it: these
        // come from what stands in front of a server that is away.
        let kind = match kind {
            FailureKind::Service => FailureKind::Unreachable,
            kind => kind,
        };
        Some(Failure {
            client,
            kind,
            status,
            place,
            url: url.to_string(),
            said: error.to_string(),
            untrusted: error.untrusted_authority(),
            trouble: error.trouble().filter(|trouble| {
                !trouble.passes()
                    && !matches!(trouble, Trouble::UnknownAuthority | Trouble::Elsewhere)
            }),
            misfit: match error {
                ClientError::Incompatible { server, .. } => Some(server.clone()),
                _ => None,
            },
        })
    }

    /// The server at `url` no longer accepts this device.
    #[must_use]
    pub fn signed_out(client: Client, place: &'static str, url: &str) -> Failure {
        Failure {
            client,
            kind: FailureKind::SignIn,
            status: Some(401),
            place,
            url: url.to_string(),
            said: ClientError::Unauthorized(url.to_string()).to_string(),
            untrusted: false,
            trouble: None,
            misfit: None,
        }
    }

    /// The client itself failed in `place`, before the server at `url` was
    /// done with: what was being done ended without an answer.
    #[must_use]
    pub fn inside(client: Client, place: &'static str, url: &str) -> Failure {
        Failure {
            client,
            kind: FailureKind::Inside,
            status: None,
            place,
            url: url.to_string(),
            said: "it ended without an answer".to_string(),
            untrusted: false,
            trouble: None,
            misfit: None,
        }
    }

    /// The kind of failure it is.
    #[must_use]
    pub fn kind(&self) -> FailureKind {
        self.kind
    }

    /// The short code a person can quote, such as `D-NET-000`.
    #[must_use]
    pub fn code(&self) -> String {
        code(self.client, self.kind, self.status)
    }

    /// What the machine said, for whoever opens the details.
    #[must_use]
    pub fn said(&self) -> &str {
        &self.said
    }

    /// Whether a report of it can reach the server now: something answers,
    /// and accepts this device.
    #[must_use]
    pub fn can_report(&self) -> bool {
        !matches!(self.kind, FailureKind::Unreachable | FailureKind::SignIn)
    }

    /// The same failure met again: the page already says it.
    fn same(&self, other: &Failure) -> bool {
        (self.kind, self.status, self.place, &self.url)
            == (other.kind, other.status, other.place, &other.url)
            && self.untrusted == other.untrusted
    }
}

/// The seconds to wait before each new try; the last goes on for ever.
const WAITS: [u32; 3] = [5, 10, 30];

/// What the page of `failure` shows. A kind that may pass is asked again by
/// itself, while the page is open.
#[must_use]
pub fn page(failure: &Failure, i18n: &I18n, lang: Lang) -> String {
    let t = |key: &str| i18n.t(lang, key).to_string();
    let service = t("failure.a_service");
    let say = |part: &str| {
        let key = format!("failure.{}.{part}", failure.kind.slug());
        about(&t(&key), &service)
    };
    let text = if failure.untrusted {
        t("desktop.untrusted").replace("{url}", &failure.url)
    } else if let Some(server) = &failure.misfit {
        t("connect.too_old")
            .replace("{own}", env!("CARGO_PKG_VERSION"))
            .replace("{server}", server)
    } else if let Some(trouble) = failure.trouble {
        t(trouble.key()).replace("{url}", &failure.url)
    } else {
        say("text")
    };
    // Behind these pages there is only the choice of the server, and the
    // state of the services is in the shell.
    let mut actions: Vec<(&str, String)> = failure
        .kind
        .remedies()
        .iter()
        .filter_map(|remedy| match remedy {
            Remedy::Retry => Some(("retry", t("failure.do.retry"))),
            Remedy::SignIn => Some(("retry", t("failure.do.sign_in"))),
            Remedy::Back => Some(("change_address", t("desktop.problem.address"))),
            Remedy::Status => None,
        })
        .collect();
    if !actions.iter().any(|(kind, _)| *kind == "retry") {
        actions.push(("retry", t("failure.do.retry")));
    }
    if failure.can_report() {
        actions.push(("report", t("failure.do.report")));
    }
    let actions: String = actions
        .iter()
        .enumerate()
        .map(|(n, (kind, text))| button(kind, n > 0, text))
        .collect();
    let again = if failure.kind.recovers() {
        let waits = WAITS.map(|wait| (wait * 1000).to_string()).join(",");
        format!(
            "<script>(function(){{var waits=[{waits}],n=0;(function next(){{setTimeout(function(){{\
             window.ipc.postMessage('{{\"kind\":\"keep_trying\"}}');n++;next();\
             }},waits[Math.min(n,waits.length-1)]);}})();}})();</script>"
        )
    } else {
        String::new()
    };
    format!(
        "<div role=\"alert\"><h1>{}</h1><p>{}</p></div>{actions}\
         <p class=\"quiet small\">{} <code>{}</code></p>\
         <details><summary>{}</summary><p>{}</p><p>{}</p></details>{again}",
        escape(&say("title")),
        escape(&text),
        escape(&t("failure.code")),
        escape(&failure.code()),
        escape(&t("failure.do.details")),
        escape(&failure.url),
        escape(&failure.said),
    )
}

/// The page of a report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sheet {
    /// What would be sent, already cleaned.
    pub report: Report,
    /// Why it was kept from an earlier start; `None` for the failure the
    /// person is looking at.
    pub kept: Option<Why>,
    /// How far it got.
    pub state: Sending,
}

/// How far sending a report got.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Sending {
    /// The person is looking at it.
    Asking,
    /// It is on its way.
    Doing,
    /// The server took it.
    Sent,
    /// The server did not answer: it waits for the next start.
    Kept,
    /// The server refused it, for this reason.
    Refused(String),
}

/// What the page of a report shows: every line that would be sent and, while
/// it is asked about, a field for a line of the person's own.
#[must_use]
pub fn sheet(sheet: &Sheet, i18n: &I18n, lang: Lang) -> String {
    let t = |key: &str| i18n.t(lang, key).to_string();
    let (title, leave) = match sheet.kept {
        Some(Why::Ended) => (t("reports.ended.title"), "report_discard"),
        Some(Why::Unsent) => (t("reports.unsent.title"), "report_discard"),
        None => (t("failure.do.report"), "report_close"),
    };
    let on = |text: String, class: &str| {
        let close = match sheet.kept {
            Some(_) => t("desktop.continue"),
            None => t("failure.do.back"),
        };
        format!(
            "<h1>{}</h1><p class=\"{class}\" role=\"status\">{}</p>{}",
            escape(&title),
            escape(&text),
            button("report_close", false, &close)
        )
    };
    match &sheet.state {
        Sending::Asking => {
            let list: String = lines(&sheet.report, i18n, lang)
                .iter()
                .map(|(name, value)| format!("<dt>{}</dt><dd>{}</dd>", escape(name), escape(value)))
                .collect();
            let leave = match leave {
                "report_discard" => button(leave, true, &t("reports.discard")),
                _ => button(leave, true, &t("failure.do.back")),
            };
            format!(
                "<h1>{}</h1><p>{}</p><dl>{list}</dl>\
                 <form id=\"report\"><label for=\"note\">{}</label>\
                 <textarea id=\"note\" rows=\"3\" maxlength=\"{NOTE_MAX}\"></textarea>\
                 <button type=\"submit\">{}</button></form>{leave}",
                escape(&title),
                escape(&t("reports.preview")),
                escape(&t("reports.note")),
                escape(&t("failure.do.send")),
            )
        }
        Sending::Doing => format!("<p class=\"quiet\">{}</p>", escape(&t("reports.sending"))),
        Sending::Sent => on(t("failure.sent"), ""),
        Sending::Kept => on(t("reports.kept"), "problem"),
        Sending::Refused(why) => on(format!("{} {why}", t("reports.not_sent")), "problem"),
    }
}

/// What an application keeps about its failures and its reports.
#[derive(Debug)]
pub struct Desk {
    app: App,
    /// Where reports wait; `None` when the system names no place for them.
    shelf: Option<Shelf>,
    trail: Trail,
    /// What waited when the application started and was not offered yet.
    waiting: Vec<(Why, Report)>,
    /// The failure the person is looking at, or was before its report.
    failure: Option<Failure>,
    sheet: Option<Sheet>,
}

impl Desk {
    /// The desk of the application `app`, whose reports wait in
    /// `directory`. From now on a panic leaves a note there.
    #[must_use]
    pub fn open(app: App, directory: Option<PathBuf>) -> Desk {
        let shelf = directory.map(Shelf::new);
        let trail = Trail::default();
        let waiting = shelf.as_ref().map(Shelf::waiting).unwrap_or_default();
        if let Some(shelf) = &shelf {
            watch(shelf, &app, &trail);
        }
        Desk {
            app,
            shelf,
            trail,
            waiting,
            failure: None,
            sheet: None,
        }
    }

    /// Notes that the person is now in another place, `place`, and no longer
    /// looks at a failure or a report.
    pub fn visit(&mut self, place: &'static str) {
        self.trail.visit(place);
        self.failure = None;
        self.sheet = None;
    }

    /// Takes a failure to show. `false` when the page already says it: it
    /// stays as it is, with its details open if they were.
    pub fn failed(&mut self, failure: &Failure) -> bool {
        if self.failure.as_ref().is_some_and(|now| now.same(failure)) {
            return false;
        }
        self.trail.visit(failure.place);
        self.failure = Some(failure.clone());
        true
    }

    /// The next report kept from an earlier start, to offer it.
    pub fn offer(&mut self) -> Option<Sheet> {
        if self.waiting.is_empty() {
            return None;
        }
        let (why, report) = self.waiting.remove(0);
        self.show(report, Some(why))
    }

    /// The report of the failure the person is looking at.
    pub fn ask(&mut self) -> Option<Sheet> {
        let failure = self.failure.as_ref()?;
        let report = self.app.report(failure.place, failure.code(), &self.trail);
        self.show(report, None)
    }

    fn show(&mut self, report: Report, kept: Option<Why>) -> Option<Sheet> {
        self.sheet = Some(Sheet {
            report,
            kept,
            state: Sending::Asking,
        });
        self.sheet.clone()
    }

    /// Whether the person is looking at a report: nothing takes its place
    /// until they leave it.
    #[must_use]
    pub fn is_open(&self) -> bool {
        self.sheet.is_some()
    }

    /// The person wants it sent, with this line of their own: what to send,
    /// and the page meanwhile.
    pub fn send(&mut self, note: &str) -> Option<(Report, Sheet)> {
        let sheet = self.sheet.as_mut()?;
        if sheet.state != Sending::Asking {
            return None;
        }
        let note = note.trim();
        if !note.is_empty() {
            sheet.report.note = Some(note.to_string());
            sheet.report = sheet.report.clone().cleaned();
        }
        sheet.state = Sending::Doing;
        Some((sheet.report.clone(), sheet.clone()))
    }

    /// What became of sending it. One nobody answered waits for the next
    /// start.
    pub fn answered(&mut self, result: Result<(), ClientError>) -> Option<Sheet> {
        let sheet = self.sheet.as_mut()?;
        let shelf = self.shelf.as_ref();
        let discard = |why: Option<Why>| {
            if let (Some(shelf), Some(why)) = (shelf, why) {
                shelf.discard(why);
            }
        };
        sheet.state = match result {
            Ok(()) => {
                discard(sheet.kept);
                Sending::Sent
            }
            Err(error) if passes(&error) => {
                match shelf.map(|shelf| shelf.keep(&sheet.report)) {
                    Some(Ok(())) => {
                        // It took the place of another one that was not sent:
                        // answering that one now would remove this.
                        self.waiting.retain(|(why, _)| *why != Why::Unsent);
                        // It waits as one that was not sent, with the note.
                        discard(sheet.kept.filter(|why| *why == Why::Ended));
                        Sending::Kept
                    }
                    _ => Sending::Refused(error.to_string()),
                }
            }
            Err(error) => {
                discard(sheet.kept);
                Sending::Refused(
                    error
                        .said()
                        .map_or_else(|| error.to_string(), str::to_string),
                )
            }
        };
        Some(sheet.clone())
    }

    /// The person leaves the report, and throws it away when it was kept and
    /// `discard`. Returns the failure to go back to, if it came from one.
    pub fn close(&mut self, discard: bool) -> Option<Failure> {
        let sheet = self.sheet.take()?;
        if let (true, Some(shelf), Some(why)) = (discard, &self.shelf, sheet.kept) {
            shelf.discard(why);
        }
        self.failure.take()
    }
}

/// Whether the server may take the same report another time.
fn passes(error: &ClientError) -> bool {
    error.failure().is_some_and(|(kind, status)| {
        kind.recovers()
            || matches!(kind, FailureKind::SignIn | FailureKind::Inside)
            || status == Some(429)
    })
}

#[cfg(test)]
mod tests;
