//! What the terminal says when something went wrong (ADR 60): one plain
//! line, what to do, a code to quote, and the cause for whoever asks. And
//! `paapeos report`, which shows what waits and sends it once the person says
//! so.

use crate::commands::{confirm, Ctx};
use crate::config::Settings;
use crate::explain::Explained;
use crate::render::{Line, Role};
use crate::text::clean;
use crate::{CliError, Texts};
use paapeos_client::reports::{about, lines, App, Shelf, Trail, Why};
use paapeos_client::ClientError;
use paapeos_core::failure::{code, Client, FailureKind};
use paapeos_core::presentation::i18n::I18n;
use serde_json::json;
use std::io::IsTerminal;

/// What a failure says in a terminal, already cleaned.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Told {
    /// What happened, in one plain line.
    pub line: String,
    /// What to do about it.
    pub todo: Option<String>,
    /// The server's own sentence, when `line` is not it already.
    pub said: Option<String>,
    /// The code to quote, such as `C-NET-000`; `None` when the server was
    /// not asked at all.
    pub code: Option<String>,
    /// What the machine said, for whoever looks for the cause.
    pub cause: String,
    /// Whether whoever looks after the house may want to hear of it: not a
    /// refusal, nor something that is not there.
    pub reportable: bool,
}

impl Told {
    /// What happened and its code, in one line.
    #[must_use]
    pub fn short(&self) -> String {
        match &self.code {
            Some(code) => format!("{} · {code}", self.line),
            None => self.line.clone(),
        }
    }
}

/// What to say about `error`.
///
/// A server that explains in its own words why it does not do something is
/// quoted. Otherwise the sentences are those of every other client.
///
/// # Examples
///
/// ```
/// use paapeos_cli::{failure::told, Texts};
/// use paapeos_client::ClientError;
/// use paapeos_core::presentation::i18n::Lang;
///
/// let away = ClientError::Unreachable("connection refused".into());
/// let told = told(&away, &Texts::new(Lang::En));
/// assert_eq!(told.line, "The server is not answering.");
/// assert_eq!(told.code.as_deref(), Some("C-NET-000"));
/// ```
#[must_use]
pub fn told(error: &ClientError, texts: &Texts) -> Told {
    let cause = clean(&error.to_string());
    let Some((kind, status)) = error.failure() else {
        return Told {
            line: cause.clone(),
            todo: None,
            said: None,
            code: None,
            cause,
            reportable: false,
        };
    };
    let said = error.said().map(clean);
    // The machine pool, the apps, the actions... say why in a sentence.
    let explains = matches!(
        error,
        ClientError::Refused { .. }
            | ClientError::AppRefused { .. }
            | ClientError::CommsRefused { .. }
            | ClientError::Action { .. }
            | ClientError::Mcp { .. }
    );
    let refuses = explains
        || matches!(kind, FailureKind::Refused | FailureKind::Missing)
        || (kind == FailureKind::Unreadable && status.is_some());
    let service = texts.t("failure.a_service");
    let say = |key: String| about(&texts.t(&key), &service);
    let title = say(format!("failure.{}.title", kind.slug()));
    let todo = match kind {
        FailureKind::Unreachable
        | FailureKind::Slow
        | FailureKind::SignIn
        | FailureKind::Service => Some(say(format!("cli.failure.{}", kind.slug()))),
        _ => Some(say(format!("failure.{}.text", kind.slug()))),
    };
    let (line, todo, said) = match said {
        Some(said) if refuses => {
            let todo = match error.envelope() {
                Some(envelope) => Some(clean(&envelope.hint)).filter(|hint| !hint.is_empty()),
                None => todo.filter(|_| {
                    kind == FailureKind::Refused || (kind == FailureKind::Missing && !explains)
                }),
            };
            (said, todo, None)
        }
        said => (title, todo, said),
    };
    Told {
        line,
        todo,
        said: said.filter(|_| matches!(kind, FailureKind::Service | FailureKind::Inside)),
        code: Some(code(Client::Terminal, kind, status)),
        cause,
        reportable: !refuses && kind != FailureKind::SignIn,
    }
}

/// What a command that failed writes on standard error, line by line. The
/// cause is there only when `verbose`; `kept`, that a report of it waits.
#[must_use]
pub fn error_lines(error: &CliError, texts: &Texts, verbose: bool, kept: bool) -> Vec<String> {
    lines_of(error, texts, verbose, kept, None)
}

/// [`error_lines`], with what this command knows besides the error: which
/// server it asked, and what repairs it there ([`crate::explain`]).
pub(crate) fn lines_of(
    error: &CliError,
    texts: &Texts,
    verbose: bool,
    kept: bool,
    explained: Option<Explained>,
) -> Vec<String> {
    let CliError::Client(failure) = error else {
        // Already a plain line of the command's own.
        return vec![format!("paapeos: {}", clean(&error.to_string()))];
    };
    let mut told = told(failure, texts);
    if let Some(Explained { line, todo }) = explained {
        told = Told {
            line: clean(&line),
            todo: todo.map(|todo| clean(&todo)),
            said: None,
            ..told
        };
    }
    let mut lines = vec![format!("paapeos: {}", told.line)];
    lines.extend(told.said.iter().chain(&told.todo).map(|s| format!("  {s}")));
    if let Some(envelope) = failure.envelope() {
        if let Some(needs) = &envelope.needs {
            lines.push(format!("  needs: {}", clean(needs)));
        }
        if let Some(seconds) = envelope.retry_after {
            lines.push(format!("  retry after: {seconds} s"));
        }
    }
    if let Some(code) = &told.code {
        let mut last = vec![format!("{} {code}", texts.t("failure.code"))];
        if !verbose {
            last.push(texts.t("cli.failure.verbose"));
        }
        if kept {
            last.push(texts.t("cli.failure.report"));
        }
        lines.push(format!("  {}", last.join(" · ")));
        if verbose {
            let cause = texts.fill("cli.failure.cause", &[("cause", &told.cause)]);
            lines.push(format!("  {cause}"));
        }
    }
    lines
}

/// The terminal, as a report names it.
#[must_use]
pub fn this_app() -> App {
    App::new(
        Client::Terminal,
        env!("CARGO_PKG_VERSION"),
        std::env::consts::OS,
    )
}

/// Keeps a report of `error`, which `command` met, for `paapeos report` to
/// show and send. Returns whether one was kept.
#[must_use]
pub fn keep(error: &CliError, command: &'static str, shelf: Option<&Shelf>, texts: &Texts) -> bool {
    let (CliError::Client(failure), Some(shelf)) = (error, shelf) else {
        return false;
    };
    let told = told(failure, texts);
    // A report that could not be sent still waits: it is not about this.
    let Some(code) = told.code.filter(|_| told.reportable && command != "report") else {
        return false;
    };
    let trail = Trail::default();
    trail.visit(command);
    shelf
        .keep(&this_app().report(command, code, &trail))
        .is_ok()
}

/// `paapeos report`: shows every report that waits and sends them once the
/// person says so.
///
/// # Errors
///
/// [`CliError::Usage`] when there is nobody to ask and no `--yes`,
/// [`CliError::Cancelled`] when the answer is no, and any error of sending:
/// what was not sent still waits.
pub(crate) async fn report(
    settings: &Settings,
    note: Option<&str>,
    yes: bool,
    discard: bool,
    ctx: &mut Ctx<'_>,
) -> Result<(), CliError> {
    let shelf = settings.state_dir.clone().map(Shelf::new);
    let mut waiting = shelf.as_ref().map(Shelf::waiting).unwrap_or_default();
    if let Some(note) = note.map(str::trim).filter(|note| !note.is_empty()) {
        for (_, report) in &mut waiting {
            report.note = Some(note.to_string());
            *report = report.clone().cleaned();
        }
    }
    let shown: Vec<_> = waiting.iter().map(|(_, report)| report).collect();
    let Some(shelf) = shelf.filter(|_| !waiting.is_empty()) else {
        if ctx.json {
            return ctx.json_value(&json!({ "waiting": [] }));
        }
        let text = ctx.t("cli.report.none");
        return ctx.lines(&[Line::of(format!("○ {text}"), Role::Muted)]);
    };
    if discard {
        for (why, report) in &waiting {
            shelf.discard(*why);
            if !ctx.json {
                let code = [("code", report.code.as_str())];
                let text = ctx.texts.fill("cli.report.discarded", &code);
                ctx.lines(&[Line::of(text, Role::Muted)])?;
            }
        }
        if ctx.json {
            return ctx.json_value(&json!({ "discarded": shown }));
        }
        return Ok(());
    }
    if ctx.json && !yes {
        return ctx.json_value(&json!({ "waiting": shown }));
    }
    if !ctx.json {
        // The locale files were loaded for `ctx` already.
        let i18n = I18n::load().map_err(|error| CliError::Io(error.to_string()))?;
        for (why, report) in &waiting {
            let title = ctx.t(match why {
                Why::Ended => "reports.ended.title",
                Why::Unsent => "reports.unsent.title",
            });
            let mut text = vec![Line::of(title, Role::Heading)];
            text.extend(
                lines(report, &i18n, ctx.texts.lang())
                    .iter()
                    .map(|(name, value)| {
                        Line::of(format!("  {name}: {}", clean(value)), Role::Plain)
                    }),
            );
            text.push(Line::blank());
            ctx.lines(&text)?;
        }
    }
    if !yes {
        if !std::io::stdin().is_terminal() {
            return Err(CliError::Usage(ctx.t("cli.report.needs_yes")));
        }
        if !confirm(&ctx.t("cli.report.confirm"))? {
            return Err(CliError::Cancelled(ctx.t("cli.cancelled")));
        }
    }
    let client = crate::commands::client(settings, ctx.texts)?;
    let mut sent = Vec::new();
    for (why, report) in &waiting {
        let received = client.report(report).await?;
        shelf.discard(*why);
        if ctx.json {
            sent.push(json!({ "id": received.id, "key": received.key }));
        } else {
            let text = format!("● {} {}", ctx.t("failure.sent"), clean(&received.key));
            ctx.lines(&[Line::of(text, Role::Good)])?;
        }
    }
    if ctx.json {
        return ctx.json_value(&json!({ "sent": sent }));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use paapeos_core::api::pool::{PoolRefusal, PoolRefusalKind};
    use paapeos_core::presentation::i18n::Lang;

    fn status(status: u16, message: &str) -> ClientError {
        ClientError::Status {
            status,
            message: message.into(),
        }
    }

    /// An error of each kind, with nothing said by the server.
    fn every_kind() -> [(ClientError, &'static str, &'static str); 8] {
        let path = || "api/v1/overview".to_string();
        [
            (
                ClientError::Unreachable("refused".into()),
                "unreachable",
                "C-NET-000",
            ),
            (ClientError::Timeout(path()), "slow", "C-SLO-000"),
            (ClientError::Unauthorized(path()), "sign_in", "C-SIG-401"),
            (ClientError::Forbidden(path()), "refused", "C-REF-403"),
            (ClientError::NotFound(path()), "missing", "C-MIS-404"),
            (status(502, "api/v1/overview"), "service", "C-SVC-502"),
            (
                ClientError::Decode {
                    path: path(),
                    message: "not JSON".into(),
                },
                "unreadable",
                "C-ANS-000",
            ),
            (status(500, "api/v1/overview"), "inside", "C-APP-500"),
        ]
    }

    #[test]
    fn a_failing_command_says_the_line_the_remedy_and_the_code() {
        for lang in Lang::ALL {
            let texts = Texts::new(lang);
            for (error, slug, code) in every_kind() {
                let cause = error.to_string();
                let error = CliError::Client(error);
                let lines = error_lines(&error, &texts, false, false);
                let [line, todo, last] = &lines[..] else {
                    panic!("{lines:?}")
                };
                let title = texts.t(&format!("failure.{slug}.title"));
                let title = about(&title, &texts.t("failure.a_service"));
                assert_eq!(*line, format!("paapeos: {title}"));
                assert!(todo.starts_with("  ") && todo.trim().len() > 10, "{todo}");
                assert!(last.contains(code), "{last}");
                assert!(last.contains("--verbose"), "{last}");
                assert!(!lines.join("\n").contains("failure."), "{lines:?}");
                assert!(!lines.join("\n").contains('{'), "{lines:?}");
                // Only whoever asks is told the cause.
                assert!(!lines.join("\n").contains(&cause));
                let verbose = error_lines(&error, &texts, true, false).join("\n");
                assert!(verbose.contains(&cause) && !verbose.contains("--verbose"));
            }
        }
    }

    #[test]
    fn a_server_that_explains_a_refusal_is_quoted() {
        let texts = Texts::new(Lang::En);
        let lines = |error| error_lines(&CliError::Client(error), &texts, false, false);
        assert_eq!(
            lines(ClientError::NotFound("no service is called nope".into())),
            [
                "paapeos: no service is called nope",
                "  It may have been moved or removed.",
                "  Code C-MIS-404 · --verbose says the cause",
            ]
        );
        let off = ClientError::Refused {
            status: 404,
            refusal: PoolRefusal {
                kind: PoolRefusalKind::Disabled,
                message: "the pool is off".into(),
            },
        };
        assert_eq!(lines(off)[0], "paapeos: the pool is off");
        assert_eq!(
            lines(status(422, "a name is needed"))[0],
            "paapeos: a name is needed"
        );
        // A service that is away, with what the server knows of it.
        let away = lines(status(503, "wiki did not answer"));
        assert_eq!(away[0], "paapeos: A service is not answering paapeOS.");
        assert_eq!(away[1], "  wiki did not answer");
    }

    #[test]
    fn an_action_keeps_its_hint_and_what_it_needs() {
        use paapeos_core::api::actions::{ErrorBody, ErrorKind};
        let mut body = ErrorBody::new(ErrorKind::TooMany, "slow down");
        body.hint = "wait a little".into();
        body.retry_after = Some(30);
        let error = CliError::Client(ClientError::Action {
            status: 429,
            body: Box::new(body),
        });
        let lines = error_lines(&error, &Texts::new(Lang::En), false, false);
        assert_eq!(
            lines,
            [
                "paapeos: slow down",
                "  wait a little",
                "  retry after: 30 s",
                "  Code C-ANS-429 · --verbose says the cause",
            ]
        );
    }

    #[test]
    fn what_the_command_says_itself_stays_one_line() {
        let texts = Texts::new(Lang::En);
        let error = CliError::Usage("no server".into());
        assert_eq!(
            error_lines(&error, &texts, true, false),
            ["paapeos: no server"]
        );
        let error = CliError::Client(ClientError::Config("no \u{1b}[2J CA".into()));
        let lines = error_lines(&error, &texts, true, false);
        assert_eq!(lines.len(), 1);
        assert!(!lines[0].contains('\u{1b}'), "{lines:?}");
    }

    #[test]
    fn a_report_of_a_command_holds_its_name_and_none_of_what_it_was_given() {
        let directory =
            std::env::temp_dir().join(format!("paapeos-cli-keep-{}", std::process::id()));
        let shelf = Shelf::new(directory.clone());
        let texts = Texts::new(Lang::En);
        let kept = |error| keep(&CliError::Client(error), "messages", Some(&shelf), &texts);
        for (error, slug, _) in every_kind() {
            let private = !matches!(slug, "sign_in" | "refused" | "missing");
            assert_eq!(kept(error), private, "{slug}");
        }
        assert!(kept(ClientError::Unreachable(
            "https://media.example.org/A-Great-Film?token=hunter2".into()
        )));
        let waiting = shelf.waiting();
        let [(Why::Unsent, report)] = &waiting[..] else {
            panic!("{waiting:?}")
        };
        assert_eq!(report.key(), "C-NET-000@messages");
        assert_eq!(report.steps, ["messages"]);
        let json = serde_json::to_string(report).unwrap();
        for private in ["example", "Great", "hunter2"] {
            assert!(!json.contains(private), "{json}");
        }
        std::fs::remove_dir_all(directory).unwrap();
    }
}
