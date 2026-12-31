//! The client's own pages, before the shell opens: the server's address, the
//! person's name and their password, the code to approve and what went wrong,
//! in the person's language. They look like the server's own page of signing
//! in ([`gate`]), share what they can with the desktop client's, and talk back
//! only through [`paapeos_desktop::page::Message`] and [`gate::Message`].
//!
//! Everything typed or sent by the server is written as text, never as
//! markup. A password is not written on a page at all.

use crate::auth::FinishError;
use crate::entry::Refusal;
use crate::gate::{self, Moon, Panel};
use crate::update::{Failure, Newer};
use paapeos_client::ClientError;
use paapeos_core::apps::Version;
use paapeos_core::failure::Client;
use paapeos_core::presentation::format::bytes;
use paapeos_core::presentation::i18n::{I18n, Lang};
use paapeos_desktop::failure::{self, Failure as Failed, Sheet};
use paapeos_desktop::page::{
    code_field, code_words, download, escape, show_password, sign_out, Download, NAME_FIELD,
    PASSWORD_FIELD, PROGRESS,
};
use paapeos_desktop::signin::{
    AsksCode, CodeError, CodeRefused, PasswordError, Refused, SignInError, SignedOut,
};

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
    /// The server no longer accepts this device.
    Revoked,
    /// Whoever approves refused the request.
    Denied,
    /// Whoever approves gave another verification code.
    Mismatch,
    /// Nobody answered in the time the request had.
    Expired {
        /// That time.
        minutes: u64,
    },
    /// The server takes no request from here for a while.
    TooMany,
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
        if matches!(error, ClientError::Status { status: 429, .. }) {
            return Problem::TooMany;
        }
        match Failed::met(Client::Phone, "connecting", url, error) {
            Some(failure) => Problem::Failed(failure),
            None => Problem::Server {
                url: url.to_owned(),
                reason: error.to_string(),
            },
        }
    }

    /// The client itself failed before it was done with the server at `url`.
    #[must_use]
    pub fn inside(url: &str) -> Problem {
        Problem::Failed(Failed::inside(Client::Phone, "connecting", url))
    }

    /// What to say about a sign-in at `url` that did not finish, whose request
    /// had `lasts` seconds.
    #[must_use]
    pub fn finish(url: &str, error: &FinishError, lasts: u64) -> Problem {
        match error {
            FinishError::Client(error)
            | FinishError::Password(PasswordError::Client(error))
            | FinishError::Code(CodeError::Client(error))
            | FinishError::Approval(SignInError::Client(error)) => Problem::client(url, error),
            FinishError::Approval(SignInError::Denied) => Problem::Denied,
            FinishError::Approval(SignInError::Mismatch) => Problem::Mismatch,
            FinishError::Approval(SignInError::Expired) => Problem::Expired {
                minutes: lasts.div_ceil(60),
            },
            FinishError::Password(_) | FinishError::Code(_) | FinishError::Approval(_) => {
                Problem::Server {
                    url: url.to_owned(),
                    reason: error.to_string(),
                }
            }
            FinishError::Vault(error) => Problem::Vault {
                reason: error.to_string(),
            },
        }
    }

    /// The title of the page of a request that is over; `None` for what the
    /// address may repair.
    fn over(&self) -> Option<&'static str> {
        match self {
            Problem::Revoked => Some("client.removed.title"),
            Problem::Denied | Problem::Mismatch | Problem::TooMany => Some("end.refused.title"),
            Problem::Expired { .. } => Some("end.expired.title"),
            _ => None,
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
            Problem::Revoked => t("client.removed"),
            Problem::Denied => t("end.refused"),
            Problem::Mismatch => t("end.mismatch"),
            Problem::Expired { minutes } => {
                t("end.expired").replace("{minutes}", &minutes.to_string())
            }
            Problem::TooMany => t("client.too_many"),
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
    /// Who asks to be let in. The page says to which server: an address may
    /// have come from a link, and nothing is sent before the person answers.
    Name {
        /// The server's address.
        url: String,
        /// The name in the field.
        name: String,
        /// The name given cannot be used.
        wrong: bool,
    },
    /// Who signs in, with their password, on a server that takes them (ADR
    /// 89). The page says to which server they go.
    Password {
        /// The server's address.
        url: String,
        /// The name in the field.
        name: String,
        /// Why they are asked for again, if they are.
        refused: Option<Refused>,
        /// The server let everybody in until now: the page says that it no
        /// longer does.
        now: bool,
    },
    /// The code of the authenticator app, or a recovery code, after the right
    /// password of a user who has a second factor (ADR 90).
    Code {
        /// The server's address.
        url: String,
        /// The sign-in that waits for it.
        asks: AsksCode,
        /// A recovery code is typed.
        recovery: bool,
        /// Why it is asked for again, if it is.
        refused: Option<CodeRefused>,
    },
    /// Waiting for a person to approve this device.
    Approval {
        /// The server's address.
        url: String,
        /// The digits whoever approves compares, as a person reads them; none
        /// from a server older than they are.
        verification: Option<String>,
        /// The code of the request, for such a server.
        user_code: String,
        /// Where a person gives it.
        verification_uri: String,
        /// The address that opens this very request.
        link: String,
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

impl Screen {
    /// Whether the link of a server may take the place of this page: it only
    /// asks for an address or for who signs in. Behind any other something is
    /// open, is being asked or waits for an answer, and any page may hold such
    /// a link.
    #[must_use]
    pub fn gives_way(&self) -> bool {
        matches!(
            self,
            Screen::Address { .. } | Screen::Name { .. } | Screen::Password { .. }
        )
    }

    /// The server that this page asks for, or asks who signs in to.
    fn server(&self) -> Option<&str> {
        match self {
            Screen::Address { value, .. } => Some(value),
            Screen::Name { url, .. } | Screen::Password { url, .. } => Some(url),
            _ => None,
        }
    }

    /// The name of the page in a report: never what is on it.
    #[must_use]
    pub fn place(&self) -> &'static str {
        match self {
            Screen::Address { .. } => "address",
            Screen::Connecting { .. } => "connecting",
            Screen::Name { .. }
            | Screen::Password { .. }
            | Screen::Code { .. }
            | Screen::Approval { .. } => "sign_in",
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
/// assert!(html.contains("paapeos.example.org"));
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[must_use]
pub fn render(screen: &Screen, i18n: &I18n, lang: Lang) -> String {
    render_beside(screen, Beside::default(), i18n, lang)
}

/// What the client knows beside what a page is about.
#[derive(Debug, Clone, Copy, Default)]
pub struct Beside<'a> {
    /// It remembers a server: the page of the address also has a button to
    /// look there for a newer version of the client.
    pub remembering: bool,
    /// A server hands out a newer version of the client: the pages that ask
    /// for that server, and who signs in to it, offer it above the form.
    pub newer: Option<&'a Newer>,
}

/// [`render`], with what the client knows beside it.
#[must_use]
pub fn render_beside(screen: &Screen, beside: Beside<'_>, i18n: &I18n, lang: Lang) -> String {
    let newer = beside
        .newer
        .filter(|newer| screen.server() == Some(newer.server.as_str()))
        .map(|newer| {
            let says = i18n.t(lang, "android.newer");
            (
                says.replace("{version}", &newer.version.to_string()),
                newer.page(),
            )
        });
    let moon = match &newer {
        Some((says, page)) => Moon::Newer {
            says,
            act: i18n.t(lang, "android.update.start"),
            page,
        },
        None => Moon::Hour,
    };
    draw(screen, i18n, lang, moon, beside.remembering)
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

/// `url` as a person reads it: without what goes without saying.
fn shown(url: &str) -> &str {
    let address = url.strip_prefix("https://").unwrap_or(url);
    address.trim_end_matches('/')
}

/// The address of the server, with its name.
fn server(url: &str, i18n: &I18n, lang: Lang) -> String {
    format!(
        "<p class=\"labelled\"><span>{}</span><b>{}</b></p>",
        escape(i18n.t(lang, "client.server")),
        escape(shown(url))
    )
}

/// A control of a panel, which sends `kind`; `primary` for the first thing
/// to do.
fn control(kind: &str, primary: bool, text: &str) -> String {
    let look = if primary { " primary" } else { "" };
    format!("<button class=\"button{look}\" data-send=\"{kind}\">{text}</button>")
}

/// A field of a form, its name in it. `kind` is its other attributes.
fn field(id: &str, name: &str, kind: &str, value: &str) -> String {
    format!(
        "<label class=\"field\"><span>{name}</span>\
         <input id=\"{id}\" name=\"{id}\" {kind} required value=\"{}\"></label>",
        escape(value)
    )
}

/// The note in the place of a control: a line for each sentence.
fn note(sentences: &[&str]) -> String {
    let mut out = String::from("<div class=\"note\">");
    for sentence in sentences {
        out += &format!("<p>{}</p>", escape(sentence));
    }
    out + "</div>"
}

fn address(
    value: &str,
    problem: Option<&Problem>,
    i18n: &I18n,
    lang: Lang,
    moon: Moon<'_>,
    remembering: bool,
) -> String {
    let t = |key: &str| escape(i18n.t(lang, key));
    let problem = problem
        .map(|problem| problem.text(i18n, lang))
        .filter(|text| !text.is_empty());
    let look = if remembering {
        format!(
            "<button data-send=\"update_look\">{}</button>",
            t("android.update.look")
        )
    } else {
        String::new()
    };
    gate::panel(
        lang,
        moon,
        &Panel {
            title: &t("client.server"),
            zone: &format!(
                "<form id=\"address\">{}</form>",
                field(
                    "url",
                    &t("client.address"),
                    "type=\"text\" inputmode=\"url\" autocomplete=\"url\" \
                     autocapitalize=\"none\" spellcheck=\"false\"",
                    shown(value),
                )
            ),
            acts: &format!(
                "<button type=\"submit\" form=\"address\" class=\"button primary\">{}</button>{}",
                t("client.continue"),
                match &problem {
                    Some(problem) => format!(
                        "<p class=\"problem\" role=\"alert\">{}</p>",
                        escape(problem)
                    ),
                    None => note(&[i18n.t(lang, "client.address_lead")]),
                },
            ),
            last: &format!(
                "<button type=\"button\" data-certificate>{}</button>{look}",
                t("programs.certificate")
            ),
        },
    )
}

fn name(url: &str, value: &str, wrong: bool, i18n: &I18n, lang: Lang, moon: Moon<'_>) -> String {
    let t = |key: &str| escape(i18n.t(lang, key));
    // What is wrong takes the place of the sentence: the server stays.
    let lead = if wrong {
        format!("<p class=\"wrong\" role=\"alert\">{}</p>", t("end.name"))
    } else {
        format!("<p>{}</p>", t("auth.device_lead"))
    };
    gate::panel(
        lang,
        moon,
        &Panel {
            title: &t("auth.title"),
            zone: &format!(
                "<form id=\"who\">{}</form>",
                field(
                    "name",
                    &t("auth.name"),
                    "type=\"text\" autocomplete=\"given-name\" maxlength=\"40\"",
                    value,
                )
            ),
            acts: &format!(
                "<button type=\"submit\" form=\"who\" class=\"button primary\">{}</button>\
                 <div class=\"note\">{lead}{}</div>",
                t("auth.with_device"),
                server(url, i18n, lang),
            ),
            last: &format!(
                "<button data-send=\"change_address\">{}</button>",
                t("client.other_server")
            ),
        },
    )
}

/// The page of a name and a password. The way of who has none is the button
/// below: another device, for the name in the field.
fn with_password(
    url: &str,
    value: &str,
    refused: Option<Refused>,
    now: bool,
    i18n: &I18n,
    lang: Lang,
    moon: Moon<'_>,
) -> String {
    let t = |key: &str| escape(i18n.t(lang, key));
    let said = match refused {
        Some(refused) => format!(
            "<p class=\"problem\" role=\"alert\">{}</p>",
            escape(&refused.text(i18n, lang))
        ),
        None if now => format!("<p role=\"status\">{}</p>", t("desktop.signin.now")),
        None => String::new(),
    };
    gate::fields(
        lang,
        moon,
        &Panel {
            title: &t("auth.title"),
            zone: &format!(
                "{}{said}<form id=\"sign-in\">\
                 <label class=\"field\"><span>{}</span><input {NAME_FIELD} value=\"{}\"></label>\
                 <div class=\"field secret\"><input {PASSWORD_FIELD}>\
                 <label for=\"password\">{}</label>{}</div></form>",
                server(url, i18n, lang),
                t("auth.name"),
                escape(value),
                t("auth.password"),
                show_password(i18n, lang),
            ),
            acts: &format!(
                "<button type=\"submit\" form=\"sign-in\" class=\"button primary\" data-busy=\"{}\">{}</button>\
                 <button type=\"button\" class=\"button\" data-device>{}</button>",
                t("client.connecting"),
                t("auth.title"),
                t("auth.with_device"),
            ),
            last: &format!(
                "<button data-send=\"change_address\">{}</button>",
                t("client.other_server")
            ),
        },
    )
}

/// The page of a code after the password: the server's own, beside the address
/// of the server.
fn with_code(
    url: &str,
    recovery: bool,
    refused: Option<CodeRefused>,
    i18n: &I18n,
    lang: Lang,
) -> String {
    let t = |key: &str| escape(i18n.t(lang, key));
    let (name, other, way) = code_words(recovery);
    let said = match refused {
        Some(refused) => format!(
            "<p class=\"problem\" role=\"alert\">{}</p>",
            escape(&refused.text(recovery, i18n, lang))
        ),
        None => String::new(),
    };
    gate::panel(
        lang,
        Moon::Hour,
        &Panel {
            title: &t("second.title"),
            zone: &format!(
                "{}{said}<form id=\"by-code\"><label class=\"field\"><span>{}</span>\
                 <input {}></label></form>",
                server(url, i18n, lang),
                t(name),
                code_field(recovery),
            ),
            acts: &format!(
                "<button type=\"submit\" form=\"by-code\" class=\"button primary\" data-busy=\"{}\">{}</button>{}",
                t("client.connecting"),
                t("auth.title"),
                control(other, false, &t(way)),
            ),
            last: &format!("<button data-send=\"name_again\">{}</button>", t("auth.back")),
        },
    )
}

/// What the page of a request that waits shows.
struct Request<'a> {
    url: &'a str,
    verification: Option<&'a str>,
    user_code: &'a str,
    verification_uri: &'a str,
    link: &'a str,
    expires_in: u64,
    now: bool,
}

fn approval(request: &Request<'_>, i18n: &I18n, lang: Lang) -> String {
    let t = |key: &str| escape(i18n.t(lang, key));
    // Without a verification code the request is opened by its own code, on
    // the page that asks for it.
    let (code, place) = match request.verification {
        Some(code) => (code, request.url),
        None => (request.user_code, request.verification_uri),
    };
    let code_name = i18n.t(lang, "wait.code").replace("{code}", code);
    let tell = t("wait.tell").replace("{code}", &format!("<b>{}</b>", escape(code)));
    let expires = i18n
        .t(lang, "client.app_continues")
        .replace("{minutes}", &request.expires_in.div_ceil(60).to_string());
    // The way in on this very phone: its browser signs in as the server
    // offers, and answers this request.
    let browser = if ["https://", "http://"]
        .iter()
        .any(|scheme| request.link.starts_with(scheme))
    {
        format!(
            "<a href=\"{}\">{}</a>",
            escape(request.link),
            t("client.in_browser")
        )
    } else {
        String::new()
    };
    let mut told: Vec<&str> = expires.split_inclusive(". ").map(str::trim).collect();
    if request.now {
        // It stands where the sentence about what follows did: the note has
        // two lines.
        told.truncate(1);
        told.insert(0, i18n.t(lang, "desktop.signin.now"));
    }
    gate::panel(
        lang,
        Moon::Code(code, &code_name),
        &Panel {
            title: &t("wait.title"),
            zone: &format!(
                "<p>{tell}</p>{}<progress class=\"time\" data-left max=\"{left}\" \
                 value=\"{left}\" aria-label=\"{}\"></progress>",
                server(place, i18n, lang),
                escape(&expires),
                left = request.expires_in,
            ),
            acts: &format!(
                "{}{}",
                note(&told),
                control("name_again", false, &t("wait.cancel"))
            ),
            last: &browser,
        },
    )
}

/// The page of a request that is over, or of a device let in no longer.
fn over(problem: &Problem, title: &str, i18n: &I18n, lang: Lang, moon: Moon<'_>) -> String {
    let t = |key: &str| escape(i18n.t(lang, key));
    gate::panel(
        lang,
        moon,
        &Panel {
            title: &t(title),
            zone: &format!(
                "<div role=\"alert\"><p>{}</p></div>",
                escape(&problem.text(i18n, lang))
            ),
            acts: &format!(
                "{}{}",
                control("retry", true, &t("end.again")),
                control("name_again", false, &t("auth.back"))
            ),
            last: &format!(
                "<button data-send=\"change_address\">{}</button>",
                t("client.other_server")
            ),
        },
    )
}

/// The page for `screen`, with `moon` where a page that is not about a code has
/// the hour.
fn draw(screen: &Screen, i18n: &I18n, lang: Lang, moon: Moon<'_>, remembering: bool) -> String {
    let t = |key: &str| escape(i18n.t(lang, key));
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
        Screen::Address { value, problem } => {
            let title = problem.as_ref().and_then(Problem::over);
            return match (problem, title) {
                (Some(problem), Some(title)) => over(problem, title, i18n, lang, moon),
                _ => address(value, problem.as_ref(), i18n, lang, moon, remembering),
            };
        }
        Screen::Connecting { url } => {
            return gate::panel(
                lang,
                Moon::Hour,
                &Panel {
                    title: &t("client.connecting"),
                    zone: &server(url, i18n, lang),
                    // Where Cancel is on the page that follows.
                    acts: &format!(
                        "{}{}",
                        note(&[]),
                        control("change_address", false, &t("client.other_server"))
                    ),
                    last: "",
                },
            );
        }
        Screen::Name {
            url,
            name: value,
            wrong,
        } => return name(url, value, *wrong, i18n, lang, moon),
        Screen::Password {
            url,
            name,
            refused,
            now,
        } => return with_password(url, name, *refused, *now, i18n, lang, moon),
        Screen::Code {
            url,
            asks: _,
            recovery,
            refused,
        } => return with_code(url, *recovery, *refused, i18n, lang),
        Screen::Approval {
            url,
            verification,
            user_code,
            verification_uri,
            link,
            expires_in,
            now,
        } => {
            let request = Request {
                url,
                verification: verification.as_deref(),
                user_code,
                verification_uri,
                link,
                expires_in: *expires_in,
                now: *now,
            };
            return approval(&request, i18n, lang);
        }
        Screen::Update(page) => update(page, i18n, lang),
        Screen::SignOut { doing } => sign_out(*doing, i18n, lang),
        Screen::Download { name, state } => download(name, state, i18n, lang),
    };
    gate::shared(lang, moon, &body)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::update;

    /// The page of a client that remembers a server.
    fn remembering(screen: &Screen, i18n: &I18n, lang: Lang) -> String {
        let beside = Beside {
            remembering: true,
            ..Beside::default()
        };
        render_beside(screen, beside, i18n, lang)
    }

    /// The page of a request that waits, with this verification code.
    fn waiting(verification: Option<&str>, now: bool) -> Screen {
        Screen::Approval {
            url: "https://paapeos.example.org/".into(),
            verification: verification.map(Into::into),
            user_code: "BCDF-GHJK".into(),
            verification_uri: "https://paapeos.example.org/device".into(),
            link: "https://paapeos.example.org/device?code=BCDF-GHJK".into(),
            expires_in: 300,
            now,
        }
    }

    /// The page that asks Bo for a password.
    fn password(refused: Option<Refused>, now: bool) -> Screen {
        Screen::Password {
            url: "https://paapeos.example.org/".into(),
            name: "Bo".into(),
            refused,
            now,
        }
    }

    /// The page that asks Bo for a code.
    fn code(recovery: bool, refused: Option<CodeRefused>) -> Screen {
        Screen::Code {
            url: "https://paapeos.example.org/".into(),
            asks: AsksCode::new("Bo", "the ticket", 1_800_000_000),
            recovery,
            refused,
        }
    }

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
            Problem::inside(&url()),
            Problem::Revoked,
            Problem::Denied,
            Problem::Mismatch,
            Problem::Expired { minutes: 5 },
            Problem::TooMany,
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
        screens.extend([false, true].map(|wrong| Screen::Name {
            url: url(),
            name: "Bo".into(),
            wrong,
        }));
        screens.push(password(None, false));
        screens.push(password(None, true));
        screens.push(password(Some(Refused::Wrong), false));
        screens.push(password(Some(Refused::TooMany { wait: 100 }), false));
        screens.push(password(Some(Refused::Over), false));
        screens.push(code(false, None));
        screens.push(code(false, Some(CodeRefused::Wrong)));
        screens.push(code(true, None));
        screens.push(code(true, Some(CodeRefused::Wrong)));
        screens.push(code(true, Some(CodeRefused::TooMany { wait: 100 })));
        screens.extend([false, true].map(|now| waiting(Some("47"), now)));
        screens.push(waiting(None, false));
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

    /// Writes every page to the directory `PAAPEOS_ANDROID_PAGES`, when it is
    /// set, to be looked at in a browser beside `docs/design/reference`.
    #[test]
    fn the_pages_can_be_looked_at() {
        let Ok(directory) = std::env::var("PAAPEOS_ANDROID_PAGES") else {
            return;
        };
        let i18n = I18n::load().unwrap();
        for (number, screen) in every_screen().iter().enumerate() {
            let page = remembering(screen, &i18n, Lang::Pt);
            let name = format!("{number:02}-{}.html", screen.place());
            std::fs::write(std::path::Path::new(&directory).join(name), page).unwrap();
        }
    }

    #[test]
    fn every_text_of_every_page_is_there_in_three_languages() {
        let i18n = I18n::load().unwrap();
        for screen in every_screen() {
            let pages = Lang::ALL.map(|lang| remembering(&screen, &i18n, lang));
            for (page, lang) in pages.iter().zip(Lang::ALL) {
                assert!(page.contains(&format!("lang=\"{}\"", lang.code())));
                for missing in [
                    "android.",
                    "desktop.",
                    "auth.",
                    "client.",
                    "{url}",
                    "{wait}",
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
            Screen::Name {
                url: hostile.clone(),
                name: hostile.clone(),
                wrong: false,
            },
            Screen::Password {
                url: hostile.clone(),
                name: hostile.clone(),
                refused: None,
                now: false,
            },
            Screen::Approval {
                url: hostile.clone(),
                verification: None,
                user_code: hostile.clone(),
                verification_uri: format!("https://example.org/{hostile}"),
                link: format!("https://example.org/{hostile}"),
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
        let mut script = waiting(Some("47"), true);
        if let Screen::Approval { link, .. } = &mut script {
            *link = "javascript:alert(1)".into();
        }
        assert!(!render(&script, &i18n, Lang::En).contains("href="));
        for page in ["javascript:alert(1)", "http://example.org/"] {
            let refused = Screen::Update(UpdatePage::Refused {
                reason: Failure::Sum,
                page: Some(page.into()),
            });
            assert!(!render(&refused, &i18n, Lang::En).contains("href="));
        }
    }

    #[test]
    fn the_code_is_shown_large_and_the_browser_of_the_phone_opens_the_request() {
        let i18n = I18n::load().unwrap();
        let page = render(&waiting(Some("47"), false), &i18n, Lang::Pt);
        for part in [
            "aria-label=\"Código de verificação 47\">47</p>",
            "<h1>Aguardando aprovação</h1>",
            "Informe o código <b>47</b> ao administrador.",
            "<span>Servidor</span><b>paapeos.example.org</b>",
            "href=\"https://paapeos.example.org/device?code=BCDF-GHJK\">Continuar no navegador</a>",
            "data-send=\"name_again\">Cancelar</button>",
            "<p>Expira em 5 minutos.</p><p>O aplicativo continua após a aprovação.</p>",
        ] {
            assert!(page.contains(part), "{part}");
        }
        // The note, then Cancel where every page that waits has it, and the
        // browser in the last line.
        let places = [
            "class=\"note\"",
            ">Cancelar<",
            "class=\"last\"",
            ">Continuar no",
        ]
        .map(|part| page.find(part).expect(part));
        assert!(places.is_sorted(), "{places:?}");
        assert!(
            render(&waiting(Some("482 913"), false), &i18n, Lang::En).contains("moon code long")
        );
        // A server that let everybody in until now says that it no longer does.
        let now = render(&waiting(Some("47"), true), &i18n, Lang::Pt);
        assert!(now.contains(
            "<p>Este servidor agora exige autenticação.</p><p>Expira em 5 minutos.</p></div>"
        ));
        // The link leaves for the browser, and nothing else does.
        assert!(matches!(
            crate::links::decide(
                "https://paapeos.example.org/device?code=BCDF-GHJK",
                crate::links::View::Own { shell: None },
                None
            ),
            crate::links::Step::System(_)
        ));
        // A server older than the verification code opens the request by its
        // own code, on the page that asks for it.
        let older = render(&waiting(None, false), &i18n, Lang::En);
        assert!(older.contains("Give the code <b>BCDF-GHJK</b> to the administrator."));
        assert!(older.contains("<span>Server</span><b>paapeos.example.org/device</b>"));
    }

    #[test]
    fn a_link_takes_the_place_only_of_a_page_that_asks_for_an_address_or_a_name() {
        for screen in every_screen() {
            let asks = matches!(screen.place(), "address")
                || matches!(screen, Screen::Name { .. } | Screen::Password { .. });
            assert_eq!(screen.gives_way(), asks, "{}", screen.place());
        }
        // The first start signs in by itself: until it is answered, a link
        // must not lead this device away from its server.
        let url = "https://paapeos.example.org/".to_owned();
        assert!(!Screen::Connecting { url }.gives_way());
        assert!(!waiting(Some("47"), false).gives_way());
    }

    #[test]
    fn the_name_is_asked_beside_the_address_of_the_server() {
        let i18n = I18n::load().unwrap();
        let screen = |wrong| Screen::Name {
            url: "https://paapeos.example.org/".into(),
            name: "Bo".into(),
            wrong,
        };
        for wrong in [false, true] {
            let page = render(&screen(wrong), &i18n, Lang::Pt);
            assert!(page.contains("<h1>Entrar</h1>"));
            assert!(page.contains("value=\"Bo\""));
            assert!(page.contains("<b>paapeos.example.org</b>"));
            assert_eq!(page.contains("role=\"alert\""), wrong);
        }
        // Whatever is not the ordinary address is said whole.
        assert_eq!(
            shown("https://example.org:8443/paapeos/"),
            "example.org:8443/paapeos"
        );
        assert_eq!(shown("http://127.0.0.1:8480/"), "http://127.0.0.1:8480");
    }

    /// The server's page, with the way back that a browser has of its own; and
    /// what names the sign-in is never on it.
    #[test]
    fn the_code_of_the_app_is_asked_as_the_server_asks_it() {
        let i18n = I18n::load().unwrap();
        let page = render(&code(false, None), &i18n, Lang::Pt);
        for part in [
            "<h1>Verificação em duas etapas</h1>",
            "<b>paapeos.example.org</b>",
            "<span>Código do aplicativo de autenticação</span>",
            "autocomplete=\"one-time-code\" inputmode=\"numeric\"",
            "data-sends=\"6\"",
            "data-send=\"with_recovery\">Usar um código de recuperação</button>",
            "data-send=\"name_again\">Voltar</button>",
        ] {
            assert!(page.contains(part), "{part}");
        }
        assert!(!page.contains("role=\"alert\""));
        let page = render(&code(true, Some(CodeRefused::Wrong)), &i18n, Lang::Pt);
        for part in [
            "<span>Código de recuperação</span>",
            "Código incorreto ou já usado.",
            "data-send=\"with_app\">Usar o aplicativo de autenticação</button>",
        ] {
            assert!(page.contains(part), "{part}");
        }
        assert!(!page.contains("inputmode=\"numeric\""));
        for screen in every_screen() {
            let page = render(&screen, &i18n, Lang::Pt);
            assert!(!page.contains("the ticket") && !format!("{screen:?}").contains("the ticket"));
        }
    }

    #[test]
    fn a_name_and_a_password_are_asked_beside_the_address_of_the_server() {
        let i18n = I18n::load().unwrap();
        let page = render(&password(None, false), &i18n, Lang::Pt);
        for part in [
            "<h1>Entrar</h1>",
            "<span>Servidor</span><b>paapeos.example.org</b>",
            "<span>Nome</span>",
            "autocomplete=\"username\" autocapitalize=\"none\"",
            "enterkeyhint=\"next\" value=\"Bo\">",
            "<label for=\"password\">Senha</label>",
            "type=\"password\" required autocomplete=\"current-password\" enterkeyhint=\"go\">",
            "aria-pressed=\"false\" aria-label=\"Mostrar senha\" data-hides=\"Ocultar senha\"",
            "form=\"sign-in\" class=\"button primary\" data-busy=\"Conectando\">Entrar</button>",
            "class=\"button\" data-device>Entrar com outro dispositivo</button>",
            "data-send=\"change_address\">Outro servidor</button>",
        ] {
            assert!(page.contains(part), "{part}");
        }
        // One field below the other, then the button that sends and the way
        // of who has no password.
        let places = [
            "id=\"name\"",
            "id=\"password\"",
            ">Entrar</button>",
            ">Entrar com outro dispositivo<",
            ">Outro servidor<",
        ]
        .map(|part| page.find(part).expect(part));
        assert!(places.is_sorted(), "{places:?}");
        assert!(!page.contains("role=\"alert\""));
        // The stylesheet and the script of the server's page are what draws
        // the button that shows the password: 56 by 56.
        for part in [".show {", ".secret input {", "all(\"[data-show]\")"] {
            assert!(page.contains(part), "{part}");
        }
        let now = render(&password(None, true), &i18n, Lang::Pt);
        assert!(now.contains("role=\"status\">Este servidor agora exige autenticação.</p>"));
    }

    #[test]
    fn a_password_that_was_not_taken_is_said_and_only_the_name_is_kept() {
        let i18n = I18n::load().unwrap();
        for (refused, said) in [
            (Refused::Wrong, "Nome ou senha incorretos."),
            (
                Refused::TooMany { wait: 100 },
                "Muitas tentativas. Tente de novo em 2 min.",
            ),
        ] {
            let page = render(&password(Some(refused), false), &i18n, Lang::Pt);
            assert!(
                page.contains(&format!("role=\"alert\">{said}</p>")),
                "{said}"
            );
            let form = page.split("<form").nth(1).unwrap();
            let form = form.split("</form>").next().unwrap();
            assert_eq!(form.matches("value=").count(), 1, "{form}");
            assert!(form.contains("value=\"Bo\""), "{form}");
        }
    }

    #[test]
    fn a_request_that_is_over_says_how_and_asks_again() {
        let i18n = I18n::load().unwrap();
        for (problem, title, text) in [
            (
                Problem::Denied,
                "Acesso recusado",
                "O administrador recusou a solicitação.",
            ),
            (
                Problem::Mismatch,
                "Acesso recusado",
                "O código informado não confere.",
            ),
            (
                Problem::Expired { minutes: 5 },
                "Solicitação expirada",
                "Nenhuma aprovação em 5 minutos.",
            ),
            (
                Problem::Revoked,
                "Acesso removido",
                "O servidor não aceita mais este dispositivo.",
            ),
            (
                Problem::client(
                    "https://paapeos.example.org/",
                    &ClientError::Status {
                        status: 429,
                        message: "wait".into(),
                    },
                ),
                "Acesso recusado",
                "Muitas solicitações. Aguarde alguns minutos.",
            ),
        ] {
            let screen = Screen::Address {
                value: "https://paapeos.example.org/".into(),
                problem: Some(problem),
            };
            let page = render(&screen, &i18n, Lang::Pt);
            assert!(page.contains(&format!("<h1>{title}</h1>")), "{title}");
            assert!(page.contains(text), "{text}");
            for kind in ["retry", "name_again", "change_address"] {
                assert!(page.contains(&format!("data-send=\"{kind}\"")), "{kind}");
            }
        }
    }

    #[test]
    fn every_button_about_updates_sends_a_message_the_client_reads() {
        let i18n = I18n::load().unwrap();
        let mut sent = std::collections::BTreeSet::new();
        for screen in every_screen() {
            let page = remembering(&screen, &i18n, Lang::En);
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
            crate::links::decide(trust, crate::links::View::Own { shell: None }, None),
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
        assert!(remembering(&screen, &i18n, Lang::En).contains("update_look"));
        assert!(!render(&screen, &i18n, Lang::En).contains("update_look"));
    }

    #[test]
    fn the_systems_language_is_used_when_paapeos_speaks_it() {
        assert_eq!(language(Some("pt-BR")), Lang::Pt);
        assert_eq!(language(Some("es-419")), Lang::Es);
        assert_eq!(language(Some("de-DE")), Lang::En);
        assert_eq!(language(None), Lang::En);
    }

    /// Where the hour of the phone is written.
    const HOUR: &str = "<p class=\"day\" data-day></p>\
                        <p class=\"moon hour\" data-hour aria-hidden=\"true\"></p>";

    #[test]
    fn a_newer_version_takes_the_place_of_the_hour_and_of_nothing_else() {
        let i18n = I18n::load().unwrap();
        let newer = Newer {
            server: "https://paapeos.example.org/".into(),
            version: "99.1.0".parse().unwrap(),
        };
        let beside = Beside {
            remembering: false,
            newer: Some(&newer),
        };
        let offer = "<a class=\"offer\" href=\"https://paapeos.example.org/get/android?start=1\">\
                     <span><b>Versão 99.1.0 disponível</b></span><i>Atualizar</i></a>";
        for screen in every_screen() {
            let page = render_beside(&screen, beside, &i18n, Lang::Pt);
            let asks = matches!(
                screen,
                Screen::Address { .. } | Screen::Name { .. } | Screen::Password { .. }
            );
            assert_eq!(page.contains(offer), asks, "{screen:?}");
            let without = render(&screen, &i18n, Lang::Pt);
            if asks {
                assert_eq!(page.replace(offer, ""), without.replace(HOUR, ""));
            } else {
                assert_eq!(page, without);
            }
        }
        // Another server hands out its own.
        let other = Screen::Address {
            value: "https://other.example.org/".into(),
            problem: None,
        };
        let page = render_beside(&other, beside, &i18n, Lang::Pt);
        assert_eq!(page, render(&other, &i18n, Lang::Pt));
        // The button leads to the server's page in the browser.
        assert!(matches!(
            crate::links::decide(&newer.page(), crate::links::View::Own { shell: None }, None),
            crate::links::Step::System(_)
        ));
    }
}
