//! What went wrong, as the television says it (ADR 60): the kind and the code
//! of a request that gave nothing to show, the sentences, the actions, the
//! wait before each new try, the places visited and the report a person may
//! send.
//!
//! The kinds, the codes and the cleaning of a report are
//! [`paapeos_core::failure`]'s. The sentences are those of the server's
//! locales, and are in [`crate::words`] too because the server may be the
//! thing that is gone.

use crate::words::Tr;
use paapeos_core::failure::{code, Client, FailureKind, Remedy, Report, STEPS_MAX};

/// What the network half knows of a request that gave nothing to show.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// No answer the application may read.
    NoAnswer,
    /// Something answers with a certificate this device does not take.
    Certificate,
    /// The server answered with a status that is not a success.
    Status(u16),
    /// An answer this build cannot read.
    Unreadable,
}

impl Outcome {
    /// What `why`, the machine's reason for having no answer, comes to. Only
    /// the TLS worker says that it was the certificate: a browser tells a
    /// page no more than that it failed.
    #[must_use]
    pub fn no_answer(why: &str) -> Outcome {
        if why.contains("invalid peer certificate") {
            Outcome::Certificate
        } else {
            Outcome::NoAnswer
        }
    }

    /// The title and the one sentence of it in the place called `place`.
    #[must_use]
    pub fn says(self, tr: Tr, place: &str) -> (String, String) {
        match self {
            Outcome::Certificate => (
                tr.certificate_title.to_owned(),
                tr.certificate_text.to_owned(),
            ),
            _ => says(tr, self.kind(), place),
        }
    }

    /// The kind of failure it is.
    #[must_use]
    pub fn kind(self) -> FailureKind {
        match self {
            Outcome::NoAnswer | Outcome::Certificate => FailureKind::Unreachable,
            Outcome::Status(status) => FailureKind::from_status(status),
            Outcome::Unreadable => FailureKind::Unreadable,
        }
    }

    /// The short code a person can quote, such as `T-NET-000`.
    ///
    /// # Examples
    ///
    /// ```
    /// use paapeos_tv::failure::Outcome;
    ///
    /// assert_eq!(Outcome::NoAnswer.code(), "T-NET-000");
    /// assert_eq!(Outcome::Status(502).code(), "T-SVC-502");
    /// ```
    #[must_use]
    pub fn code(self) -> String {
        let status = match self {
            Outcome::Status(status) => Some(status),
            Outcome::NoAnswer | Outcome::Certificate | Outcome::Unreadable => None,
        };
        code(Client::Tv, self.kind(), status)
    }
}

/// The title and the sentence of a kind; a `{service}` is still in them.
fn sentences(tr: Tr, kind: FailureKind) -> (&'static str, &'static str) {
    use FailureKind::{Inside, Missing, Refused, Service, SignIn, Slow, Unreachable, Unreadable};
    match kind {
        Unreachable => (tr.unreachable_title, tr.unreachable_text),
        Slow => (tr.slow_title, tr.slow_text),
        SignIn => (tr.session_title, tr.session_text),
        Refused => (tr.refused_title, tr.refused_text),
        Missing => (tr.missing_title, tr.missing_text),
        Service => (tr.service_down_title, tr.service_down_text),
        Unreadable => (tr.unreadable_title, tr.unreadable_text),
        Inside => (tr.inside_title, tr.inside_text),
    }
}

/// The text with its first letter a capital.
fn capital(text: String) -> String {
    let mut letters = text.chars();
    match letters.next() {
        Some(first) => first.to_uppercase().chain(letters).collect(),
        None => text,
    }
}

/// The title and the one sentence of a failure of `kind` in the place called
/// `place` (one of [`PLACES`]).
#[must_use]
pub fn says(tr: Tr, kind: FailureKind, place: &str) -> (String, String) {
    let service = match place {
        "home" | "library" | "title" | "details" | "film" => tr.service_media,
        "requests" | "search" => tr.service_requests,
        "games" => tr.service_games,
        _ => tr.service_other,
    };
    let (title, sentence) = sentences(tr, kind);
    (
        capital(title.replace("{service}", service)),
        sentence.replace("{service}", service),
    )
}

/// Something that can be chosen on the screen of a failure and on the ones it
/// opens.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    /// Ask again.
    Retry,
    /// Return to where the person was.
    Back,
    /// Sign in again.
    SignIn,
    /// Look at the report.
    Report,
    /// What the machine said.
    Details,
    /// Send the report.
    Send,
    /// Throw away a report kept from before.
    Discard,
}

impl Action {
    /// What its tile says.
    #[must_use]
    pub fn label(self, tr: Tr) -> &'static str {
        match self {
            Action::Retry => tr.retry,
            Action::Back => tr.back,
            Action::SignIn => tr.sign_in,
            Action::Report => tr.report,
            Action::Details => tr.details,
            Action::Send => tr.send,
            Action::Discard => tr.discard,
        }
    }
}

/// The tiles of the screen of a failure, the first of them in focus: what can
/// be done about the kind, then the report and the details. `can_back` says
/// whether there is a place behind. A tile that would do nothing is not
/// offered: the television has no place with the state of the services.
#[must_use]
pub fn actions(kind: FailureKind, can_back: bool) -> Vec<Action> {
    let mut actions: Vec<Action> = kind
        .remedies()
        .iter()
        .filter_map(|remedy| match remedy {
            Remedy::Retry => Some(Action::Retry),
            Remedy::Back => can_back.then_some(Action::Back),
            Remedy::SignIn => Some(Action::SignIn),
            Remedy::Status => None,
        })
        .collect();
    // With nowhere to go back to, asking again is all there is left.
    if actions.is_empty() {
        actions.push(Action::Retry);
    }
    actions.extend([Action::Report, Action::Details]);
    actions
}

/// The seconds to wait before the next try, after `tries` of them.
#[must_use]
pub fn wait_secs(tries: u32) -> u32 {
    match tries {
        0 => 5,
        1 => 10,
        _ => 30,
    }
}

/// The names of the places of the application, as a report says them: never
/// what was in them.
pub const PLACES: [&str; 11] = [
    "home",
    "title",
    "requests",
    "games",
    "search",
    "sign_in",
    "library",
    "details",
    "film",
    "this_tv",
    "diagnosis",
];

/// The last places visited, the oldest first.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Steps(Vec<&'static str>);

impl Steps {
    /// Remembers a place. Anything that is not the name of one is ignored,
    /// and a place asked for again is one step.
    pub fn visit(&mut self, place: &str) {
        let Some(known) = PLACES.iter().find(|known| **known == place) else {
            return;
        };
        if self.0.last() == Some(known) {
            return;
        }
        self.0.push(known);
        if self.0.len() > STEPS_MAX {
            self.0.remove(0);
        }
    }

    /// The places, as a report carries them.
    #[must_use]
    pub fn list(&self) -> Vec<String> {
        self.0.iter().map(|place| (*place).to_owned()).collect()
    }
}

/// The report of a failure, cleaned: what is shown is what is sent.
#[must_use]
pub fn report(
    version: &str,
    system: &str,
    place: &str,
    code: &str,
    at: &str,
    steps: &Steps,
) -> Report {
    Report {
        client: Client::Tv,
        version: version.to_owned(),
        system: system.to_owned(),
        place: place.to_owned(),
        code: code.to_owned(),
        at: at.to_owned(),
        steps: steps.list(),
        note: None,
        ended: None,
    }
    .cleaned()
}

/// Everything a report holds, line by line.
#[must_use]
pub fn lines(tr: Tr, report: &Report) -> Vec<String> {
    let values = [
        format!("paapeOS TV {}", report.version),
        report.system.clone(),
        report.place.clone(),
        report.code.clone(),
        report.at.clone(),
        report.steps.join(", "),
    ];
    [
        tr.line_application,
        tr.line_system,
        tr.line_place,
        tr.line_code,
        tr.line_time,
        tr.line_steps,
    ]
    .iter()
    .zip(values)
    .map(|(name, value)| format!("{name}: {value}"))
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::words::words;
    use paapeos_core::presentation::i18n::{I18n, Lang};

    #[test]
    fn each_outcome_has_its_kind_and_code() {
        for (outcome, kind, code) in [
            (Outcome::NoAnswer, FailureKind::Unreachable, "T-NET-000"),
            (Outcome::Unreadable, FailureKind::Unreadable, "T-ANS-000"),
            (Outcome::Status(401), FailureKind::SignIn, "T-SIG-401"),
            (Outcome::Status(403), FailureKind::Refused, "T-REF-403"),
            (Outcome::Status(404), FailureKind::Missing, "T-MIS-404"),
            (Outcome::Status(500), FailureKind::Inside, "T-APP-500"),
            (Outcome::Status(502), FailureKind::Service, "T-SVC-502"),
            (Outcome::Status(504), FailureKind::Slow, "T-SLO-504"),
            (Outcome::Status(429), FailureKind::Unreadable, "T-ANS-429"),
        ] {
            assert_eq!(outcome.kind(), kind, "{outcome:?}");
            assert_eq!(outcome.code(), code, "{outcome:?}");
        }
    }

    /// The sentences are those of the server's locales; only a kind that
    /// recovers says how it is tried again.
    #[test]
    fn every_kind_and_action_is_said_as_the_server_says_it() {
        let i18n = I18n::load().unwrap();
        let trying = [
            (Lang::En, "It is tried again automatically."),
            (Lang::Es, "Se vuelve a intentar automáticamente."),
            (Lang::Pt, "Há novas tentativas automáticas."),
        ];
        for (lang, trying) in trying {
            let tr = words(lang);
            for kind in FailureKind::ALL {
                let (title, sentence) = sentences(tr, kind);
                let key = |part: &str| format!("failure.{}.{part}", kind.slug());
                assert_eq!(title, i18n.t(lang, &key("title")), "{lang:?}");
                if kind.recovers() {
                    assert!(sentence.ends_with(trying), "{lang:?}: {sentence}");
                } else {
                    assert_eq!(sentence, i18n.t(lang, &key("text")), "{lang:?}");
                }
                let (title, sentence) = says(tr, kind, "home");
                assert!(!title.contains('{') && !sentence.contains('{'));
            }
            for (action, key) in [
                (Action::Retry, "retry"),
                (Action::Back, "back"),
                (Action::SignIn, "sign_in"),
                (Action::Details, "details"),
                (Action::Report, "report"),
                (Action::Send, "send"),
            ] {
                let key = format!("failure.do.{key}");
                assert_eq!(action.label(tr), i18n.t(lang, &key), "{lang:?}");
            }
        }
    }

    #[test]
    fn a_certificate_that_is_not_taken_is_not_a_server_that_is_off() {
        let refused = Outcome::no_answer("invalid peer certificate: UnknownIssuer");
        assert_eq!(refused, Outcome::Certificate);
        assert_eq!(refused.code(), "T-NET-000");
        for lang in Lang::ALL {
            let off = Outcome::no_answer("cannot reach TLS server").says(words(lang), "home");
            let (title, sentence) = refused.says(words(lang), "home");
            assert_ne!(title, off.0, "{lang:?}");
            assert_ne!(sentence, off.1, "{lang:?}");
        }
    }

    #[test]
    fn a_service_is_named_by_the_place() {
        let title = |place| says(words(Lang::En), FailureKind::Service, place).0;
        assert_eq!(title("home"), "The media server is not answering paapeOS.");
        assert_eq!(
            title("search"),
            "The request service is not answering paapeOS."
        );
        assert_eq!(title("games"), "The game library is not answering paapeOS.");
        assert_eq!(title("screen"), "A service is not answering paapeOS.");
    }

    #[test]
    fn what_is_in_front_is_something_that_does_something() {
        use Action::{Back, Details, Report, Retry, SignIn};
        assert_eq!(
            actions(FailureKind::Unreachable, false),
            [Retry, Report, Details]
        );
        assert_eq!(
            actions(FailureKind::Unreachable, true),
            [Retry, Back, Report, Details]
        );
        assert_eq!(
            actions(FailureKind::SignIn, true),
            [SignIn, Back, Report, Details]
        );
        assert_eq!(
            actions(FailureKind::Service, true),
            [Retry, Back, Report, Details]
        );
        assert_eq!(
            actions(FailureKind::Missing, false),
            [Retry, Report, Details]
        );
        for kind in FailureKind::ALL {
            let actions = actions(kind, true);
            assert_eq!(actions.last(), Some(&Details));
            assert_eq!(actions[actions.len() - 2], Report);
        }
    }

    #[test]
    fn the_waits_grow_and_stay() {
        assert_eq!([0, 1, 2, 3, 900].map(wait_secs), [5, 10, 30, 30, 30]);
    }

    #[test]
    fn the_steps_hold_the_last_places_and_nothing_else() {
        let mut steps = Steps::default();
        for not in ["A Great Film", "title-4821", "sign-in", "report", ""] {
            steps.visit(not);
        }
        assert_eq!(steps.list(), Vec::<String>::new());
        steps.visit("home");
        steps.visit("home");
        steps.visit("title");
        assert_eq!(steps.list(), ["home", "title"]);
        for _ in 0..8 {
            steps.visit("search");
            steps.visit("home");
        }
        assert_eq!(steps.list().len(), STEPS_MAX);
        assert_eq!(steps.list().last().map(String::as_str), Some("home"));
    }

    #[test]
    fn the_report_is_clean_and_shown_whole() {
        let mut steps = Steps::default();
        steps.visit("home");
        steps.visit("search");
        let report = report(
            "0.14.0",
            "Tizen 8.0",
            "search",
            "T-NET-000",
            "2026-01-31T20:15:00.123Z",
            &steps,
        );
        assert_eq!(report.clone().cleaned(), report);
        assert_eq!(
            lines(words(Lang::En), &report),
            [
                "Application: paapeOS TV 0.14.0",
                "System: Tizen 8.0",
                "Place: search",
                "Code: T-NET-000",
                "Time: 2026-01-31T20:15:00.123Z",
                "Steps: home, search",
            ]
        );
        let json = serde_json::to_value(&report).unwrap();
        let mut keys: Vec<_> = json.as_object().unwrap().keys().cloned().collect();
        keys.sort();
        assert_eq!(
            keys,
            ["at", "client", "code", "place", "steps", "system", "version"]
        );
        let dirty = super::report(
            "0.14.0",
            "Tizen at 192.0.2.7",
            "A Great Film",
            "T-NET-000",
            "2026-01-31T20:15:00Z",
            &steps,
        );
        assert_eq!(dirty.system, "Tizen at [removed]");
        assert_eq!(dirty.place, "[removed]");
    }
}
