//! The client's own pages, before the shell opens: the server's address,
//! the code to approve and what went wrong, in the person's language. They
//! follow the desktop client's pages, whose style and script they use, and
//! talk back only through [`paapeos_desktop::page::Message`].
//!
//! Everything typed or sent by the server is written as text, never as
//! markup.

use crate::auth::FinishError;
use crate::entry::Refusal;
use crate::update::Failure;
use paapeos_client::ClientError;
use paapeos_core::apps::Version;
use paapeos_core::failure::Client;
use paapeos_core::presentation::format::bytes;
use paapeos_core::presentation::i18n::{I18n, Lang};
use paapeos_desktop::failure::{self, Failure as Failed, Sheet};
use paapeos_desktop::page::{download, escape, sign_out, Download, PROGRESS, SCRIPT, STYLE};
use paapeos_desktop::signin::{SignInError, SignedOut};

/// Why the address page is shown again.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Problem {
    /// What was typed cannot be used.
    Refused(Refusal),
    /// The server could not be used, and what can be done (ADR 60).
    Failed(Failed),
    /// Nobody this phone trusts signed the server's certificate: the page
    /// says how to install the household's authority.
    Untrusted {
        /// The server's address.
        url: String,
    },
    /// The server answered something the client cannot go on with.
    Server {
        /// The server's address.
        url: String,
        /// What it said.
        reason: String,
    },
    /// The server accepts this device and leaves its visual shell off.
    ShellOff,
    /// A person denied the sign-in.
    Denied,
    /// The code expired before it was approved.
    Expired,
    /// This device signed out, and a person may still have something to do.
    SignedOut(SignedOut),
    /// The credential could not be forgotten.
    Forget {
        /// What the system said.
        reason: String,
    },
    /// The credential could not be kept.
    Vault {
        /// What the system said.
        reason: String,
    },
}

impl Problem {
    /// What to say about `error`, met while talking to `url`.
    #[must_use]
    pub fn client(url: &str, error: &ClientError) -> Problem {
        if error.untrusted_authority() {
            return Problem::Untrusted { url: url.into() };
        }
        match Failed::met(Client::Phone, "connecting", url, error) {
            Some(failure) => Problem::Failed(failure),
            None => Problem::Server {
                url: url.to_owned(),
                reason: error.to_string(),
            },
        }
    }

    /// The server at `url` no longer accepts this device.
    #[must_use]
    pub fn revoked(url: &str) -> Problem {
        Problem::Failed(Failed::signed_out(Client::Phone, "sign_in", url))
    }

    /// The client itself failed before it was done with the server at `url`.
    #[must_use]
    pub fn inside(url: &str) -> Problem {
        Problem::Failed(Failed::inside(Client::Phone, "connecting", url))
    }

    /// What to say about a sign-in at `url` that did not finish.
    #[must_use]
    pub fn finish(url: &str, error: &FinishError) -> Problem {
        match error {
            FinishError::Client(error) | FinishError::Approval(SignInError::Client(error)) => {
                Problem::client(url, error)
            }
            FinishError::Approval(SignInError::Denied) => Problem::Denied,
            FinishError::Approval(SignInError::Expired) => Problem::Expired,
            FinishError::Approval(error) => Problem::Server {
                url: url.to_owned(),
                reason: error.to_string(),
            },
            FinishError::Vault(error) => Problem::Vault {
                reason: error.to_string(),
            },
        }
    }

    fn text(&self, i18n: &I18n, lang: Lang) -> String {
        let t = |key| i18n.t(lang, key).to_owned();
        let at =
            |key, url: &str, reason: &str| t(key).replace("{url}", url).replace("{reason}", reason);
        match self {
            Problem::Refused(Refusal::Address) => t("android.refused.address"),
            Problem::Refused(Refusal::Insecure) => t("android.refused.https"),
            Problem::Refused(Refusal::Ticket) => t("android.refused.ticket"),
            Problem::Refused(Refusal::Invitation) => t("android.refused.invitation"),
            // It has a page of its own.
            Problem::Failed(_) => String::new(),
            Problem::Untrusted { url } => t("android.untrusted.lead").replace("{url}", url),
            Problem::Server { url, reason } => at("android.problem.server", url, reason),
            Problem::ShellOff => t("android.shell_off"),
            Problem::Denied => t("desktop.denied"),
            Problem::Expired => t("desktop.expired"),
            Problem::SignedOut(told) => told.text(i18n, lang).unwrap_or_default(),
            Problem::Forget { reason } => t("android.problem.forget").replace("{reason}", reason),
            Problem::Vault { reason } => t("android.problem.vault").replace("{reason}", reason),
        }
    }
}

/// A page of the client.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Screen {
    /// Which server.
    Address {
        /// What is in the field.
        value: String,
        /// Why it is asked again, if it is.
        problem: Option<Problem>,
    },
    /// Reaching the server.
    Connecting {
        /// The server's address.
        url: String,
    },
    /// Waiting for a person to approve the code.
    Approval {
        /// The code.
        user_code: String,
        /// Where to approve it.
        verification_uri: String,
        /// Seconds until the code expires.
        expires_in: u64,
        /// The server let everybody in until now: the page says that it no
        /// longer does.
        now: bool,
    },
    /// The report of a failure, before and after it is sent.
    Report(Sheet),
    /// About a newer version of this client.
    Update(UpdatePage),
    /// Whether to sign this device out.
    SignOut {
        /// It was confirmed, and is being done.
        doing: bool,
    },
    /// Downloading a file.
    Download {
        /// The file's name.
        name: String,
        /// How far it got.
        state: Download,
    },
}

/// A page about a newer version of this client.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdatePage {
    /// There is one: whether to install it.
    Offer {
        /// The version the server offers.
        version: Version,
        /// The version of this client.
        current: Version,
        /// The package's size in bytes.
        size: u64,
    },
    /// It is being downloaded. The page's function `paapeosProgress(done,
    /// total)` moves its bar.
    Downloading {
        /// The version.
        version: Version,
    },
    /// It did not go ahead.
    Refused {
        /// Why.
        reason: Failure,
        /// The release's page, to get the package by hand.
        page: Option<String>,
    },
    /// A person looked, and there is nothing newer.
    Nothing {
        /// The version of this client.
        current: Version,
    },
}

/// What this client's pages need beyond the desktop client's style. A
/// paragraph `go` makes its link look like a button.
const MORE_STYLE: &str = "a,li{overflow-wrap:anywhere}progress{width:100%}\
ol{text-align:left;padding-left:1.5rem}li{margin:.5rem 0}\
.go a{display:inline-block;padding:.6rem 1.25rem;border-radius:.5rem;\
background:var(--accent);color:#fff;text-decoration:none}";

impl Screen {
    /// The name of the page in a report: never what is on it.
    #[must_use]
    pub fn place(&self) -> &'static str {
        match self {
            Screen::Address { .. } => "address",
            Screen::Connecting { .. } => "connecting",
            Screen::Approval { .. } => "sign_in",
            Screen::Report(_) => "report",
            Screen::Update(_) => "update",
            Screen::SignOut { .. } => "sign_out",
            Screen::Download { .. } => "download",
        }
    }
}

/// The language of the system's locale tag, such as `pt-BR`; English when
/// there is none or paapeOS does not speak it.
#[must_use]
pub fn language(tag: Option<&str>) -> Lang {
    tag.and_then(Lang::parse).unwrap_or(Lang::En)
}

/// The page for `screen`, in `lang`.
///
/// # Examples
///
/// ```
/// use paapeos_android::page::{render, Screen};
/// use paapeos_core::presentation::i18n::{I18n, Lang};
///
/// let screen = Screen::Connecting { url: "https://paapeos.example.org/".into() };
/// let html = render(&screen, &I18n::load()?, Lang::En);
/// assert!(html.contains("Connecting to https://paapeos.example.org/"));
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[must_use]
pub fn render(screen: &Screen, i18n: &I18n, lang: Lang) -> String {
    draw(screen, i18n, lang, false)
}

/// [`render`] for a client that remembers a server: its address page also
/// has a button to look there for a newer version of the client.
#[must_use]
pub fn render_remembering(screen: &Screen, i18n: &I18n, lang: Lang) -> String {
    draw(screen, i18n, lang, true)
}

/// A button that sends the message `kind`.
fn button(kind: &str, plain: bool, text: &str) -> String {
    let class = if plain { " class=\"plain\"" } else { "" };
    format!("<button{class} data-send=\"{kind}\">{text}</button>")
}

/// The address `uri`, as a link when it is one a browser opens: never a
/// script.
fn link(uri: &str, text: &str, schemes: &[&str]) -> Option<String> {
    schemes
        .iter()
        .any(|scheme| uri.starts_with(scheme))
        .then(|| format!("<a href=\"{}\">{}</a>", escape(uri), escape(text)))
}

fn update(page: &UpdatePage, i18n: &I18n, lang: Lang) -> String {
    let t = |key: &str| escape(i18n.t(lang, key));
    match page {
        UpdatePage::Offer {
            version,
            current,
            size,
        } => format!(
            "<h1>{}</h1><p>{}</p><p class=\"quiet\">{}</p>{}{}{}",
            t("android.update.title"),
            escape(
                &i18n
                    .t(lang, "android.update.lead")
                    .replace("{version}", &version.to_string())
                    .replace("{size}", &bytes(lang, *size))
                    .replace("{current}", &current.to_string())
            ),
            t("android.update.permission"),
            button("update_start", false, &t("android.update.start")),
            button("update_later", true, &t("android.update.later")),
            button("update_silence", true, &t("android.update.silence")),
        ),
        UpdatePage::Downloading { version } => {
            let title = escape(
                &i18n
                    .t(lang, "android.update.downloading")
                    .replace("{version}", &version.to_string()),
            );
            format!(
                "<h1 id=\"what\">{title}</h1>\
                 <progress id=\"progress\" aria-labelledby=\"what\" max=\"1\" value=\"0\"></progress>\
                 <p>{}</p>{PROGRESS}",
                button("update_cancel", true, &t("android.update.cancel")),
            )
        }
        UpdatePage::Refused { reason, page } => format!(
            "<h1>{}</h1><p class=\"problem\" role=\"alert\">{}</p>{}{}{}",
            t("android.update.stopped"),
            escape(&reason.text(i18n, lang)),
            page.as_deref()
                .and_then(|page| link(page, i18n.t(lang, "android.update.page"), &["https://"]))
                .map(|link| format!("<p>{link}</p>"))
                .unwrap_or_default(),
            button("update_retry", false, &t("desktop.problem.retry")),
            button("update_later", true, &t("android.update.later")),
        ),
        UpdatePage::Nothing { current } => format!(
            "<h1>{}</h1><p>{}</p>{}",
            t("android.update.nothing"),
            escape(
                &i18n
                    .t(lang, "android.update.nothing.lead")
                    .replace("{current}", &current.to_string())
            ),
            button("update_later", false, &t("android.update.back")),
        ),
    }
}

/// How to install the authority of the server at `url` on this phone. What
/// is compared is what was installed: the server's page and its file come
/// over a connection nobody verified, and only one of them may be genuine.
fn untrusted(problem: &Problem, url: &str, i18n: &I18n, lang: Lang) -> String {
    let t = |key: &str| escape(i18n.t(lang, key));
    let page = format!("{}/trust", url.trim_end_matches('/'));
    let open = escape(
        &i18n
            .t(lang, "android.untrusted.open")
            .replace("{page}", &page),
    );
    format!(
        "<h1>{}</h1><p class=\"problem\" role=\"alert\">{}</p>\
         <ol><li>{open}</li><li>{} {} {}</li><li>{}</li><li>{}</li></ol>{}{}{}",
        t("android.untrusted.title"),
        escape(&problem.text(i18n, lang)),
        t("android.untrusted.download"),
        t("trust.android.1"),
        t("android.untrusted.names"),
        t("android.untrusted.compare"),
        t("android.untrusted.back"),
        link(&page, i18n.t(lang, "android.untrusted.page"), &["https://"])
            .map(|link| format!("<p class=\"go\">{link}</p>"))
            .unwrap_or_default(),
        button("retry", false, &t("desktop.problem.retry")),
        button("change_address", true, &t("desktop.problem.address")),
    )
}

fn draw(screen: &Screen, i18n: &I18n, lang: Lang, remembering: bool) -> String {
    let t = |key: &str| escape(i18n.t(lang, key));
    let change = || button("change_address", true, &t("desktop.problem.address"));
    let body = match screen {
        Screen::Address {
            problem: Some(problem @ Problem::Untrusted { url }),
            ..
        } => untrusted(problem, url, i18n, lang),
        Screen::Address {
            problem: Some(Problem::Failed(failure)),
            ..
        } => failure::page(failure, i18n, lang),
        Screen::Report(sheet) => failure::sheet(sheet, i18n, lang),
        Screen::Address {
            problem: Some(Problem::ShellOff),
            ..
        } => format!(
            "<h1>{}</h1><p class=\"problem\" role=\"alert\">{}</p>{}{}",
            t("android.shell_off.title"),
            t("android.shell_off"),
            button("retry", false, &t("desktop.problem.retry")),
            button("change_address", true, &t("shell.client.server")),
        ),
        Screen::Address { value, problem } => format!(
            "<h1>{}</h1><p>{}</p>\
             <form id=\"address\"><label for=\"url\">{}</label>\
             <input id=\"url\" name=\"url\" type=\"text\" inputmode=\"url\" autocomplete=\"url\" \
             autocapitalize=\"none\" spellcheck=\"false\" required value=\"{}\">{}\
             <button type=\"submit\">{}</button></form>{}",
            t("desktop.address.title"),
            t("android.address.lead"),
            t("desktop.address.label"),
            escape(value),
            problem
                .as_ref()
                .map(|problem| format!(
                    "<p class=\"problem\" role=\"alert\">{}</p>",
                    escape(&problem.text(i18n, lang))
                ))
                .unwrap_or_default(),
            t("desktop.address.open"),
            if remembering {
                button("update_look", true, &t("android.update.look"))
            } else {
                String::new()
            },
        ),
        Screen::Connecting { url } => format!(
            "<p class=\"quiet\">{}</p>{}",
            escape(&i18n.t(lang, "desktop.connecting").replace("{url}", url)),
            change(),
        ),
        Screen::Approval {
            user_code,
            verification_uri,
            expires_in,
            now,
        } => {
            let place = link(verification_uri, verification_uri, &["https://", "http://"])
                .unwrap_or_else(|| escape(verification_uri));
            format!(
                "<h1>{}</h1>{}<p>{}<br>{place}</p><p class=\"code\">{}</p><p>{}</p>\
                 <p class=\"quiet\">{}</p>{}",
                t("desktop.signin.title"),
                if *now {
                    format!("<p role=\"status\">{}</p>", t("desktop.signin.now"))
                } else {
                    String::new()
                },
                t("android.approve.lead"),
                escape(user_code),
                t("android.approve.check"),
                escape(
                    &i18n
                        .t(lang, "desktop.signin.waiting")
                        .replace("{minutes}", &expires_in.div_ceil(60).to_string())
                ),
                change(),
            )
        }
        Screen::Update(page) => update(page, i18n, lang),
        Screen::SignOut { doing } => sign_out(*doing, i18n, lang),
        Screen::Download { name, state } => download(name, state, i18n, lang),
    };
    format!(
        "<!doctype html><html lang=\"{}\"><head><meta charset=\"utf-8\">\
         <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\
         <title>paapeOS</title><style>{STYLE}{MORE_STYLE}</style></head>\
         <body><main>{body}</main><script>{SCRIPT}</script></body></html>",
        lang.code()
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::update;

    fn every_screen() -> Vec<Screen> {
        let url = || "https://paapeos.example.org/".to_owned();
        let reason = || "synthetic reason".to_owned();
        let mut screens: Vec<Screen> = [
            Problem::Refused(Refusal::Address),
            Problem::Refused(Refusal::Insecure),
            Problem::Refused(Refusal::Ticket),
            Problem::Refused(Refusal::Invitation),
            Problem::Untrusted { url: url() },
            Problem::Server {
                url: url(),
                reason: reason(),
            },
            Problem::ShellOff,
            Problem::revoked(&url()),
            Problem::inside(&url()),
            Problem::Denied,
            Problem::Expired,
            Problem::SignedOut(SignedOut::Unlisted),
            Problem::SignedOut(SignedOut::Untold(reason())),
            Problem::Forget { reason: reason() },
            Problem::Vault { reason: reason() },
        ]
        .into_iter()
        .map(|problem| Screen::Address {
            value: url(),
            problem: Some(problem),
        })
        .collect();
        screens.push(Screen::Connecting { url: url() });
        screens.extend([false, true].map(|doing| Screen::SignOut { doing }));
        screens.extend(
            [
                Download::Running,
                Download::Here { unopened: false },
                Download::Here { unopened: true },
                Download::Failed { message: reason() },
            ]
            .map(|state| Screen::Download {
                name: "film.mkv".into(),
                state,
            }),
        );
        screens.extend([false, true].map(|now| Screen::Approval {
            user_code: "ABCD-EFGH".into(),
            verification_uri: url(),
            expires_in: 600,
            now,
        }));
        let newer = || "1.3.0".parse().unwrap();
        let current = || "1.2.0".parse().unwrap();
        screens.push(Screen::Update(UpdatePage::Offer {
            version: newer(),
            current: current(),
            size: 31_000_000,
        }));
        screens.push(Screen::Update(UpdatePage::Downloading { version: newer() }));
        screens.push(Screen::Update(UpdatePage::Nothing { current: current() }));
        screens.extend(
            [
                Failure::Look(reason()),
                Failure::Download(reason()),
                Failure::Cancelled,
                Failure::Size,
                Failure::Sum,
                Failure::File(reason()),
                Failure::Unreadable,
                Failure::Installer,
                Failure::Refused(update::Refusal::Package),
                Failure::Refused(update::Refusal::Version),
                Failure::Refused(update::Refusal::Code),
                Failure::Refused(update::Refusal::Certificate),
                Failure::Refused(update::Refusal::Unsigned),
            ]
            .into_iter()
            .map(|reason| {
                Screen::Update(UpdatePage::Refused {
                    reason,
                    page: Some(url()),
                })
            }),
        );
        screens
    }

    #[test]
    fn every_text_of_every_page_is_there_in_three_languages() {
        let i18n = I18n::load().unwrap();
        for screen in every_screen() {
            let pages = Lang::ALL.map(|lang| render_remembering(&screen, &i18n, lang));
            for (page, lang) in pages.iter().zip(Lang::ALL) {
                assert!(page.contains(&format!("lang=\"{}\"", lang.code())));
                for missing in [
                    "android.",
                    "desktop.",
                    "{url}",
                    "{reason}",
                    "{page}",
                    "{minutes}",
                    "{version}",
                    "{current}",
                    "{size}",
                ] {
                    // The example address holds none of these.
                    assert!(!page.contains(missing), "{lang:?} {screen:?}: {missing}");
                }
            }
            assert!(pages[0] != pages[1] && pages[0] != pages[2] && pages[1] != pages[2]);
        }
    }

    #[test]
    fn what_was_typed_or_sent_is_text_and_never_markup() {
        let i18n = I18n::load().unwrap();
        let hostile = "\"><script>alert(1)</script>".to_owned();
        for screen in [
            Screen::Address {
                value: hostile.clone(),
                problem: Some(Problem::Server {
                    url: hostile.clone(),
                    reason: hostile.clone(),
                }),
            },
            Screen::Connecting {
                url: hostile.clone(),
            },
            Screen::Approval {
                user_code: hostile.clone(),
                verification_uri: format!("https://example.org/{hostile}"),
                expires_in: 60,
                now: false,
            },
            Screen::Update(UpdatePage::Refused {
                reason: Failure::Download(hostile.clone()),
                page: Some(format!("https://example.org/{hostile}")),
            }),
        ] {
            let page = render(&screen, &i18n, Lang::En);
            assert!(!page.contains("<script>alert"), "{page}");
            assert!(page.contains("&quot;&gt;&lt;script&gt;"));
        }
        let script = render(
            &Screen::Approval {
                user_code: "ABCD".into(),
                verification_uri: "javascript:alert(1)".into(),
                expires_in: 60,
                now: true,
            },
            &i18n,
            Lang::En,
        );
        assert!(!script.contains("href="));
        for page in ["javascript:alert(1)", "http://example.org/"] {
            let refused = Screen::Update(UpdatePage::Refused {
                reason: Failure::Sum,
                page: Some(page.into()),
            });
            assert!(!render(&refused, &i18n, Lang::En).contains("href="));
        }
    }

    #[test]
    fn every_button_about_updates_sends_a_message_the_client_reads() {
        let i18n = I18n::load().unwrap();
        let mut sent = std::collections::BTreeSet::new();
        for screen in every_screen() {
            let page = render_remembering(&screen, &i18n, Lang::En);
            for kind in page.split("data-send=\"update_").skip(1) {
                let kind = kind.split('"').next().unwrap();
                let message = format!("{{\"kind\":\"update_{kind}\"}}");
                assert!(update::read_message(&message).is_some(), "{kind}");
                sent.insert(kind.to_owned());
            }
        }
        assert_eq!(sent.len(), 6);
    }

    #[test]
    fn an_unknown_authority_is_told_with_the_way_to_install_it() {
        let i18n = I18n::load().unwrap();
        let url = "https://paapeos.example.org/";
        let failed = |why: &str| {
            let reason = format!("connection failed: invalid peer certificate: {why}");
            Problem::client(url, &ClientError::Unreachable(reason))
        };
        for why in ["NotValidForName", "BadSignature"] {
            let Problem::Failed(failure) = failed(why) else {
                panic!("{why}")
            };
            assert_eq!(failure.code(), "P-NET-000");
        }
        let problem = failed("UnknownIssuer");
        assert_eq!(problem, Problem::Untrusted { url: url.into() });
        let screen = |problem| Screen::Address {
            value: url.into(),
            problem: Some(problem),
        };
        let page = render(&screen(problem), &i18n, Lang::En);
        let trust = "https://paapeos.example.org/trust";
        assert!(page.contains(&format!("<a href=\"{trust}\">")));
        // The fingerprint is that of what was installed, before trying again.
        for lang in [Lang::En, Lang::Es, Lang::Pt] {
            let page = render(&screen(failed("UnknownIssuer")), &i18n, lang);
            let steps = [
                "android.untrusted.download",
                "trust.android.1",
                "android.untrusted.names",
                "android.untrusted.compare",
                "android.untrusted.back",
            ]
            .map(|key| page.find(&escape(i18n.t(lang, key))).expect(key));
            assert!(steps.is_sorted(), "{steps:?}");
        }
        for kind in ["retry", "change_address"] {
            assert!(page.contains(&format!("data-send=\"{kind}\"")));
            let message = format!("{{\"kind\":\"{kind}\"}}");
            assert!(paapeos_desktop::page::read_message(&message).is_some());
        }
        // The link leaves for the browser.
        assert!(matches!(
            crate::links::decide(trust, crate::links::View::Own, None),
            crate::links::Step::System(_)
        ));
        let hostile = Problem::Untrusted {
            url: "\"><script>alert(1)</script>".into(),
        };
        let page = render(&screen(hostile), &i18n, Lang::En);
        assert!(!page.contains("<script>alert") && !page.contains("href="));
    }

    /// The page of a kind of failure is `paapeos_desktop::failure`'s, tested
    /// there: here, that this client's problems are drawn with it.
    #[test]
    fn a_failure_says_what_to_do_and_its_code_in_every_language() {
        let i18n = I18n::load().unwrap();
        let url = "https://paapeos.example.org/";
        let status = |status| ClientError::Status {
            status,
            message: "it is off".into(),
        };
        for (error, slug, code) in [
            (
                ClientError::Unreachable("refused".into()),
                "unreachable",
                "P-NET-000",
            ),
            (ClientError::Timeout("late".into()), "slow", "P-SLO-000"),
            (
                ClientError::Unauthorized("no".into()),
                "sign_in",
                "P-SIG-401",
            ),
            (ClientError::Forbidden("no".into()), "refused", "P-REF-403"),
            (ClientError::NotFound("no".into()), "missing", "P-MIS-404"),
            (status(502), "unreachable", "P-NET-502"),
            (status(418), "unreadable", "P-ANS-418"),
            (status(500), "inside", "P-APP-500"),
        ] {
            let screen = Screen::Address {
                value: url.into(),
                problem: Some(Problem::client(url, &error)),
            };
            for lang in Lang::ALL {
                let page = render(&screen, &i18n, lang);
                for part in ["title", "text"] {
                    let key = format!("failure.{slug}.{part}");
                    let text = escape(i18n.t(lang, &key));
                    assert!(page.contains(&text), "{lang:?} {slug}: {page}");
                }
                assert!(page.contains(code), "{page}");
                assert!(page.contains("data-send=\"retry\""));
                assert!(page.contains("data-send=\"change_address\""));
                assert!(!page.contains("<form"));
            }
        }
    }

    #[test]
    fn a_house_without_the_shell_is_told_what_to_do_about_it() {
        let i18n = I18n::load().unwrap();
        let screen = Screen::Address {
            value: "https://paapeos.example.org/".into(),
            problem: Some(Problem::ShellOff),
        };
        for lang in Lang::ALL {
            let page = render(&screen, &i18n, lang);
            assert!(page.contains("shell = true"), "{page}");
            assert!(page.contains("[server]"), "{page}");
            assert!(page.contains("data-send=\"retry\""));
            assert!(page.contains("data-send=\"change_address\""));
            // Nothing to type: the address is right.
            assert!(!page.contains("<form"));
        }
        let page = render(&screen, &i18n, Lang::En);
        assert!(page.contains(">Try again<") && page.contains(">Use another server<"));
    }

    #[test]
    fn only_a_client_that_remembers_a_server_can_look_there() {
        let i18n = I18n::load().unwrap();
        let screen = Screen::Address {
            value: String::new(),
            problem: None,
        };
        assert!(render_remembering(&screen, &i18n, Lang::En).contains("update_look"));
        assert!(!render(&screen, &i18n, Lang::En).contains("update_look"));
    }

    #[test]
    fn the_systems_language_is_used_when_paapeos_speaks_it() {
        assert_eq!(language(Some("pt-BR")), Lang::Pt);
        assert_eq!(language(Some("es-419")), Lang::Es);
        assert_eq!(language(Some("de-DE")), Lang::En);
        assert_eq!(language(None), Lang::En);
    }
}
