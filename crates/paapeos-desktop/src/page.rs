//! The program's own pages, before the shell opens: the server's address
//! on the first run, the name and the password, the code to approve, and
//! what went wrong. They are drawn here, in the person's language, and talk
//! back to the program only through [`Message`].
//!
//! Everything the server sent (the code, the address, a reason) is written
//! as text, never as markup, and the QR code the server drew is shown as an
//! image, so its markup never enters the page. A password is never written on
//! a page: it is typed on one, and leaves it in one message.

use crate::failure::{self, Failure, Sheet};
use crate::signin::{AsksCode, CodeRefused, Refused, TypedCode};
use paapeos_core::presentation::i18n::{I18n, Lang};
use paapeos_core::session::PasswordSignIn;
use serde::Deserialize;

/// A page of the program.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Screen {
    /// Which server, on the first run or after "change the server".
    Address {
        /// What is in the field.
        value: String,
        /// Why the last address was refused, if it was.
        problem: Option<String>,
    },
    /// Reaching the server.
    Connecting {
        /// The server's address.
        url: String,
    },
    /// A name and a password, for a server that takes them (ADR 89).
    Password {
        /// The server's address.
        url: String,
        /// What is in the field of the name.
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
    /// Waiting for a person to approve the code.
    SignIn {
        /// The code.
        user_code: String,
        /// The digits whoever approves compares, when the server sent some.
        verification: Option<String>,
        /// Where to approve it.
        verification_uri: String,
        /// The QR code of the approval link, as the server drew it (SVG).
        qr_svg: Option<String>,
        /// Seconds until the code expires.
        expires_in: u64,
        /// The server let everybody in until now: the page says that it no
        /// longer does.
        now: bool,
        /// The server also takes a name and a password: the page leads back
        /// to them.
        password: bool,
    },
    /// Signed in.
    Kept {
        /// The vault could not keep the credential: it lasts this run only.
        run_only: bool,
    },
    /// Playing on a gaming computer.
    Play {
        /// The computer's name; empty while it has not been read.
        computer: String,
        /// How far it got.
        state: Play,
    },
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
    /// Nobody this computer trusts signed the server's certificate: the
    /// authority the server says is the house's, for a person to compare.
    Untrusted {
        /// The server's address.
        url: String,
        /// The authority's SHA-256 fingerprint.
        fingerprint: String,
    },
    /// The server could not be used, and what can be done (ADR 60).
    Failure(Failure),
    /// The report of a failure, before and after it is sent.
    Report(Sheet),
    /// Something of the program's own went wrong.
    Problem {
        /// What, in a sentence.
        message: String,
    },
}

/// How far a download got.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Download {
    /// It is on its way. The page's function `paapeosProgress(done, total)`
    /// moves its bar.
    Running,
    /// It is in a folder of the person's.
    Saved {
        /// The folder.
        folder: String,
    },
    /// It is in the program's own folder, from where another program opens
    /// it or keeps it (on a phone).
    Here {
        /// No program could be opened for it.
        unopened: bool,
    },
    /// There is no file.
    Failed {
        /// Why, in a sentence.
        message: String,
    },
}

/// How far starting the streaming program got.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Play {
    /// Reading the computer, or waiting for it to answer.
    Waiting,
    /// The program was started.
    Started {
        /// The streaming program's name.
        program: String,
    },
    /// The program was not found on this system.
    Missing {
        /// The streaming program's name.
        program: String,
    },
    /// The computer is off and nothing is waking it.
    Off,
    /// It could not be done.
    Failed {
        /// Why, in a sentence.
        message: String,
    },
}

/// What a page of the program sends back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Message {
    /// The address typed on the address page.
    Address(String),
    /// Try again.
    Retry,
    /// The page of a failure asks again, nobody having pressed anything.
    KeepTrying,
    /// See the report of the failure.
    Report,
    /// Send the report, with this line of the person's own.
    ReportSend(String),
    /// Leave the report.
    ReportClose,
    /// Leave the report and throw it away.
    ReportDiscard,
    /// Show the address page.
    ChangeAddress,
    /// Sign in with this name and this password. Which device it is, the
    /// program adds.
    Password(PasswordSignIn),
    /// The code typed after the password: the app's, or a recovery code.
    Code(TypedCode),
    /// Type a recovery code in its place.
    WithRecovery,
    /// Type the code of the app after all.
    WithApp,
    /// Sign in with another device.
    WithDevice,
    /// Back from a code to the name and the password.
    WithPassword,
    /// Go on to the shell.
    Continue,
    /// Trust the house's authority: the person compared its fingerprint.
    Trust,
    /// Leave the play page for the shell.
    Back,
    /// Try to play again.
    PlayAgain,
    /// Sign this device out: the person confirmed it.
    SignOut,
    /// Stop the download.
    DownloadCancel,
    /// Download it again.
    DownloadRetry,
    /// Open the downloaded file in another program.
    DownloadOpen,
    /// Send the downloaded file to another program, to keep it.
    DownloadSend,
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum Wire {
    Address { value: String },
    Retry,
    KeepTrying,
    Report,
    ReportSend { note: String },
    ReportClose,
    ReportDiscard,
    ChangeAddress,
    Password { name: String, password: String },
    Code { code: String },
    WithRecovery,
    WithApp,
    WithDevice,
    WithPassword,
    Continue,
    Trust,
    Back,
    PlayAgain,
    SignOut,
    DownloadCancel,
    DownloadRetry,
    DownloadOpen,
    DownloadSend,
}

/// What the bar of a declared service's screen asks the client to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BarAction {
    /// Leave the service's screen and return to paapeOS.
    Back,
    /// Close the service's screen.
    Close,
}

/// Reads what the bar of [`service_bar_page`] sent, or `None` for anything
/// else.
#[must_use]
pub fn bar_action(text: &str) -> Option<BarAction> {
    #[derive(Deserialize)]
    #[serde(tag = "kind", deny_unknown_fields)]
    enum Wire {
        #[serde(rename = "service_back")]
        Back,
        #[serde(rename = "service_close")]
        Close,
    }
    Some(match serde_json::from_str::<Wire>(text).ok()? {
        Wire::Back => BarAction::Back,
        Wire::Close => BarAction::Close,
    })
}

/// Height of the slim bar above a declared service's page, in logical pixels.
pub const SERVICE_BAR_HEIGHT: f64 = 44.0;

/// A rectangle of the client's window, in logical pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BarRect {
    /// Distance from the left edge.
    pub x: f64,
    /// Distance from the top edge.
    pub y: f64,
    /// Width.
    pub width: f64,
    /// Height.
    pub height: f64,
}

/// Where the bar of the client and the page of a service stand in its window.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ServiceAreas {
    /// The client's bar at the top.
    pub bar: BarRect,
    /// The service's page under it.
    pub page: BarRect,
}

/// Splits a service's window of `width` and `height` into the client's bar,
/// [`SERVICE_BAR_HEIGHT`] high, and the page under it.
#[must_use]
pub fn service_areas(width: f64, height: f64) -> ServiceAreas {
    let width = width.max(0.0);
    let height = height.max(0.0);
    let bar = SERVICE_BAR_HEIGHT.min(height);
    ServiceAreas {
        bar: BarRect {
            x: 0.0,
            y: 0.0,
            width,
            height: bar,
        },
        page: BarRect {
            x: 0.0,
            y: bar,
            width,
            height: (height - bar).max(0.0),
        },
    }
}

/// The client's own page for the bar above a declared service's page: 44
/// pixels high, with **Back to paapeOS** and **Close**. It is a web view of
/// its own above the service's, so the page of the service never contains it
/// and cannot cover or remove it.
#[must_use]
pub fn service_bar_page(i18n: &I18n, lang: Lang) -> String {
    let back = escape(i18n.t(lang, "desktop.play.back"));
    let close = escape(i18n.t(lang, "shell.close"));
    let code = lang.code();
    const STYLE: &str = "html,body{margin:0;height:100%;overflow:hidden;background:#111318;color:#e8eaee;font:14px/1 system-ui,sans-serif}\
.service-bar{box-sizing:border-box;height:44px;display:flex;align-items:center;gap:4px;padding:0 4px;border-bottom:1px solid #3a3f4a}\
.service-bar button{height:44px;min-width:44px;margin:0;padding:0 12px;border:0;border-radius:0;background:transparent;color:#e8eaee;font:inherit;cursor:pointer}\
.service-bar button.close{margin-left:auto}";
    format!(
        "<!doctype html><html lang=\"{code}\"><head><meta charset=\"utf-8\">\
         <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\
         <title>paapeOS</title><style>{STYLE}</style></head>\
         <body><nav class=\"service-bar\" role=\"toolbar\" aria-label=\"paapeOS\">\
         <button type=\"button\" aria-label=\"{back}\" data-send=\"service_back\">{back}</button>\
         <button type=\"button\" class=\"close\" aria-label=\"{close}\" data-send=\"service_close\">{close}</button>\
         </nav><script>{SCRIPT}</script></body></html>"
    )
}

/// The message a page sent, or `None` for anything else.
#[must_use]
pub fn read_message(text: &str) -> Option<Message> {
    Some(match serde_json::from_str::<Wire>(text).ok()? {
        Wire::Address { value } => Message::Address(value),
        Wire::Retry => Message::Retry,
        Wire::KeepTrying => Message::KeepTrying,
        Wire::Report => Message::Report,
        Wire::ReportSend { note } => Message::ReportSend(note),
        Wire::ReportClose => Message::ReportClose,
        Wire::ReportDiscard => Message::ReportDiscard,
        Wire::ChangeAddress => Message::ChangeAddress,
        // A phone's keyboard leaves a space after the name it completes.
        Wire::Password { name, password } => Message::Password(PasswordSignIn {
            name: name.trim().to_owned(),
            password,
            device: String::new(),
        }),
        Wire::Code { code } => Message::Code(TypedCode(code)),
        Wire::WithRecovery => Message::WithRecovery,
        Wire::WithApp => Message::WithApp,
        Wire::WithDevice => Message::WithDevice,
        Wire::WithPassword => Message::WithPassword,
        Wire::Continue => Message::Continue,
        Wire::Trust => Message::Trust,
        Wire::Back => Message::Back,
        Wire::PlayAgain => Message::PlayAgain,
        Wire::SignOut => Message::SignOut,
        Wire::DownloadCancel => Message::DownloadCancel,
        Wire::DownloadRetry => Message::DownloadRetry,
        Wire::DownloadOpen => Message::DownloadOpen,
        Wire::DownloadSend => Message::DownloadSend,
    })
}

/// The message a page sent, when it may speak to the program: only the
/// program's own page (a document of its own, `about:blank`), and only
/// once it has loaded, so the shell's document it replaces is gone.
#[must_use]
pub fn message_from(page: &str, loaded: bool, text: &str) -> Option<Message> {
    if !loaded || page != OWN_PAGE {
        return None;
    }
    read_message(text)
}

/// The address of the program's own pages, as the web view reports it.
pub const OWN_PAGE: &str = "about:blank";

/// The address that the engine reports when the program loads its own HTML.
/// `WebView2` reports a base64 data URL in `NavigationStarting`, even though
/// the resulting document's address is `about:blank`.
#[must_use]
pub fn native_navigation(html: &str, windows: bool) -> String {
    if windows {
        format!(
            "data:text/html;charset=utf-8;base64,{}",
            base64(html.as_bytes())
        )
    } else {
        OWN_PAGE.to_string()
    }
}

/// Accepts the exact pending native navigation once. An arbitrary URL,
/// even another HTML data URL, cannot consume the pending navigation.
pub fn take_native_navigation(expected: &mut Option<String>, address: &str) -> bool {
    if expected.as_deref() == Some(address) {
        expected.take();
        true
    } else {
        false
    }
}
/// The page for `screen`, in `lang`.
///
/// # Examples
///
/// ```
/// use paapeos_core::presentation::i18n::{I18n, Lang};
/// use paapeos_desktop::page::{render, Screen};
///
/// let i18n = I18n::load()?;
/// let html = render(&Screen::Kept { run_only: false }, &i18n, Lang::En);
/// assert!(html.contains("Signed in"));
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[must_use]
pub fn render(screen: &Screen, i18n: &I18n, lang: Lang) -> String {
    let t = |key: &str| escape(i18n.t(lang, key));
    let body = match screen {
        Screen::Address { value, problem } => format!(
            "<h1>{}</h1><p>{}</p>\
             <form id=\"address\"><label for=\"url\">{}</label>\
             <input id=\"url\" name=\"url\" type=\"text\" inputmode=\"url\" autocomplete=\"url\" \
             required autofocus value=\"{}\">{}\
             <button type=\"submit\">{}</button></form>",
            t("desktop.address.title"),
            t("desktop.address.lead"),
            t("desktop.address.label"),
            escape(value),
            problem
                .as_deref()
                .map(|problem| format!(
                    "<p class=\"problem\" role=\"alert\">{}</p>",
                    escape(problem)
                ))
                .unwrap_or_default(),
            t("desktop.address.open"),
        ),
        Screen::Connecting { url } => format!(
            "<p class=\"quiet\">{}</p>",
            escape(&i18n.t(lang, "desktop.connecting").replace("{url}", url))
        ),
        Screen::Password {
            url,
            name,
            refused,
            now,
        } => with_password(url, name, *refused, *now, i18n, lang),
        Screen::Code {
            url,
            asks: _,
            recovery,
            refused,
        } => with_code(url, *recovery, *refused, i18n, lang),
        Screen::SignIn {
            user_code,
            verification,
            verification_uri,
            qr_svg,
            expires_in,
            now,
            password,
        } => {
            format!(
                "<h1>{}</h1>{}<p>{}</p>{}<p class=\"code\">{}</p>{}<p>{}</p><p class=\"quiet\">{}</p>{}",
                t("desktop.signin.title"),
                asks_now(*now, i18n, lang),
                escape(
                    &i18n
                        .t(lang, "desktop.signin.lead")
                        .replace("{uri}", verification_uri)
                ),
                qr_svg
                    .as_deref()
                    .map(|svg| format!(
                        "<img class=\"qr\" alt=\"\" src=\"data:image/svg+xml;base64,{}\">",
                        base64(svg.as_bytes())
                    ))
                    .unwrap_or_default(),
                escape(user_code),
                verification
                    .as_deref()
                    .map(|code| format!(
                        "<p class=\"quiet\">{}</p><p class=\"code\">{}</p>",
                        t("client.verification"),
                        escape(code)
                    ))
                    .unwrap_or_default(),
                t("desktop.signin.check"),
                escape(
                    &i18n
                        .t(lang, "desktop.signin.waiting")
                        .replace("{minutes}", &expires_in.div_ceil(60).to_string())
                ),
                if *password {
                    button("with_password", true, i18n.t(lang, "auth.back"))
                } else {
                    String::new()
                },
            )
        }
        Screen::Kept { run_only } => format!(
            "<h1>{}</h1>{}<button data-send=\"continue\">{}</button>",
            t("desktop.kept.title"),
            if *run_only {
                format!("<p>{}</p>", t("desktop.kept.run_only"))
            } else {
                String::new()
            },
            t("desktop.continue"),
        ),
        Screen::Play { computer, state } => {
            let say = |key: &str, program: &str| {
                escape(
                    &i18n
                        .t(lang, key)
                        .replace("{computer}", computer)
                        .replace("{program}", program),
                )
            };
            let line = match state {
                Play::Waiting => format!("<p>{}</p>", t("desktop.play.waiting")),
                Play::Started { program } => {
                    format!("<p>{}</p>", say("desktop.play.started", program))
                }
                Play::Missing { program } => format!(
                    "<p class=\"problem\" role=\"alert\">{}</p>",
                    say("desktop.play.missing", program)
                ),
                Play::Off => format!(
                    "<p class=\"problem\" role=\"alert\">{}</p>",
                    t("desktop.play.off")
                ),
                Play::Failed { message } => format!(
                    "<p class=\"problem\" role=\"alert\">{}</p>",
                    escape(message)
                ),
            };
            let again = match state {
                Play::Waiting | Play::Started { .. } => String::new(),
                _ => format!(
                    "<button data-send=\"play_again\">{}</button> ",
                    t("desktop.problem.retry")
                ),
            };
            format!(
                "<h1>{}</h1>{line}{again}<button class=\"plain\" data-send=\"back\">{}</button>",
                if computer.is_empty() {
                    t("desktop.play.title")
                } else {
                    escape(computer)
                },
                t("desktop.play.back"),
            )
        }
        Screen::SignOut { doing } => sign_out(*doing, i18n, lang),
        Screen::Download { name, state } => download(name, state, i18n, lang),
        Screen::Untrusted { url, fingerprint } => format!(
            "<h1>{}</h1><p>{}</p><p>{}</p><p class=\"print\">{}</p>\
             <button class=\"plain\" data-send=\"trust\">{}</button> \
             <button data-send=\"change_address\">{}</button>",
            t("desktop.untrusted.title"),
            escape(
                &i18n
                    .t(lang, "connect.unknown_authority")
                    .replace("{url}", url)
            ),
            t("desktop.untrusted.compare"),
            escape(fingerprint),
            t("desktop.untrusted.same"),
            t("desktop.untrusted.other"),
        ),
        Screen::Failure(failure) => failure::page(failure, i18n, lang),
        Screen::Report(sheet) => failure::sheet(sheet, i18n, lang),
        Screen::Problem { message } => format!(
            "<h1>{}</h1><p class=\"problem\" role=\"alert\">{}</p>\
             <button data-send=\"retry\">{}</button> \
             <button class=\"plain\" data-send=\"change_address\">{}</button>",
            t("desktop.problem.title"),
            escape(message),
            t("desktop.problem.retry"),
            t("desktop.problem.address"),
        ),
    };
    format!(
        "<!doctype html><html lang=\"{}\"><head><meta charset=\"utf-8\">\
         <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\
         <title>paapeOS</title><style>{STYLE}</style></head>\
         <body><main>{body}</main><script>{SCRIPT}</script></body></html>",
        lang.code()
    )
}

/// A button that sends the message `kind`, `plain` when it is not the first
/// thing to do.
pub(crate) fn button(kind: &str, plain: bool, text: &str) -> String {
    let class = if plain { " class=\"plain\"" } else { "" };
    format!(
        "<button{class} data-send=\"{kind}\">{}</button> ",
        escape(text)
    )
}

/// That the server let everybody in until `now`.
fn asks_now(now: bool, i18n: &I18n, lang: Lang) -> String {
    if !now {
        return String::new();
    }
    let said = escape(i18n.t(lang, "desktop.signin.now"));
    format!("<p role=\"status\">{said}</p>")
}

/// What the field of the name of a user, `#name`, says to a phone's keyboard
/// and to whatever keeps passwords. The name may be the address of an
/// account.
pub const NAME_FIELD: &str = "id=\"name\" name=\"name\" type=\"text\" required maxlength=\"254\" \
autocomplete=\"username\" autocapitalize=\"none\" spellcheck=\"false\" enterkeyhint=\"next\"";
/// The same of the field of their password, `#password`.
pub const PASSWORD_FIELD: &str = "id=\"password\" name=\"password\" type=\"password\" required \
autocomplete=\"current-password\" enterkeyhint=\"go\"";

/// The button inside the field `#password`, which shows what was typed there
/// while it is on. The script that turns it draws it: `SHOW` here, the
/// server's own on a phone.
#[must_use]
pub fn show_password(i18n: &I18n, lang: Lang) -> String {
    format!(
        "<button type=\"button\" class=\"show\" hidden data-show=\"password\" aria-pressed=\"false\" \
         aria-label=\"{}\" data-hides=\"{}\"><svg viewBox=\"0 0 24 24\" width=\"24\" height=\"24\" \
         aria-hidden=\"true\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"1.8\">\
         <path d=\"M2.5 12S6 5.5 12 5.5 21.5 12 21.5 12 18 18.5 12 18.5 2.5 12 2.5 12z\"/>\
         <circle cx=\"12\" cy=\"12\" r=\"3\"/></svg></button>",
        escape(i18n.t(lang, "auth.password_show")),
        escape(i18n.t(lang, "auth.password_hide")),
    )
}

/// What the page that asks for a name and a password shows.
fn with_password(
    url: &str,
    name: &str,
    refused: Option<Refused>,
    now: bool,
    i18n: &I18n,
    lang: Lang,
) -> String {
    let t = |key: &str| escape(i18n.t(lang, key));
    // The cursor stands where something is missing.
    let (first, second) = if name.is_empty() {
        (" autofocus", "")
    } else {
        ("", " autofocus")
    };
    format!(
        "<h1>{}</h1>{}<p class=\"quiet\">{}</p>\
         <form id=\"sign-in\"><label for=\"name\">{}</label>\
         <input {NAME_FIELD}{first} value=\"{}\">\
         <label for=\"password\">{}</label>\
         <span class=\"secret\"><input {PASSWORD_FIELD}{second}>{}</span>{}\
         <button type=\"submit\" data-busy=\"{}\">{}</button></form>{}{}{SHOW}",
        t("auth.title"),
        asks_now(now, i18n, lang),
        escape(url),
        t("auth.name"),
        escape(name),
        t("auth.password"),
        show_password(i18n, lang),
        refused
            .map(|refused| format!(
                "<p class=\"problem\" role=\"alert\">{}</p>",
                escape(&refused.text(i18n, lang))
            ))
            .unwrap_or_default(),
        t("client.connecting"),
        t("auth.title"),
        button("with_device", true, i18n.t(lang, "auth.with_device")),
        button(
            "change_address",
            true,
            i18n.t(lang, "desktop.problem.address")
        ),
    )
}

/// What the field of a code, `#code`, says to a phone's keyboard: the numbers
/// for the code of an app, whose sixth digit sends it; the letters for a
/// `recovery` code.
#[must_use]
pub fn code_field(recovery: bool) -> &'static str {
    if recovery {
        "id=\"code\" name=\"code\" type=\"text\" required maxlength=\"32\" autocomplete=\"off\" \
         autocapitalize=\"none\" autocorrect=\"off\" spellcheck=\"false\" enterkeyhint=\"go\""
    } else {
        "id=\"code\" name=\"code\" type=\"text\" required maxlength=\"32\" \
         autocomplete=\"one-time-code\" inputmode=\"numeric\" enterkeyhint=\"go\" data-sends=\"6\""
    }
}

/// The texts of the page of a code: the name of its field, and the message
/// and the words of the way to the other kind.
#[must_use]
pub fn code_words(recovery: bool) -> (&'static str, &'static str, &'static str) {
    if recovery {
        ("second.recovery_code", "with_app", "second.use_app")
    } else {
        ("second.code", "with_recovery", "second.use_recovery")
    }
}

/// What the page that asks for a code after the password shows.
fn with_code(
    url: &str,
    recovery: bool,
    refused: Option<CodeRefused>,
    i18n: &I18n,
    lang: Lang,
) -> String {
    let t = |key: &str| escape(i18n.t(lang, key));
    let (name, other, way) = code_words(recovery);
    format!(
        "<h1>{}</h1><p class=\"quiet\">{}</p>\
         <form id=\"by-code\"><label for=\"code\">{}</label><input {} autofocus>{}\
         <button type=\"submit\" data-busy=\"{}\">{}</button></form>{}{}{SENDS}",
        t("second.title"),
        escape(url),
        t(name),
        code_field(recovery),
        refused
            .map(|refused| format!(
                "<p class=\"problem\" role=\"alert\">{}</p>",
                escape(&refused.text(recovery, i18n, lang))
            ))
            .unwrap_or_default(),
        t("client.connecting"),
        t("auth.title"),
        button(other, true, i18n.t(lang, way)),
        button("with_password", true, i18n.t(lang, "auth.back")),
    )
}

/// What the page that asks whether to sign the device out shows, on a desktop
/// and on a phone. `doing` is once it was confirmed.
#[must_use]
pub fn sign_out(doing: bool, i18n: &I18n, lang: Lang) -> String {
    let t = |key: &'static str| i18n.t(lang, key);
    if doing {
        return format!(
            "<p class=\"quiet\">{}</p>",
            escape(t("desktop.signout.doing"))
        );
    }
    format!(
        "<h1>{}</h1><p>{}</p>{}{}",
        escape(t("desktop.signout.title")),
        escape(t("desktop.signout.lead")),
        button("sign_out", false, t("shell.sign_out")),
        button("back", true, t("desktop.play.back")),
    )
}

/// What the page of a download shows, on a desktop and on a phone.
#[must_use]
pub fn download(name: &str, state: &Download, i18n: &I18n, lang: Lang) -> String {
    let t = |key: &'static str| i18n.t(lang, key);
    let said = |key: &'static str| escape(&t(key).replace("{name}", name));
    let problem = |text: &str| {
        let text = escape(text);
        format!("<p class=\"problem\" role=\"alert\">{text}</p>")
    };
    let back = || button("back", true, t("desktop.play.back"));
    match state {
        Download::Running => format!(
            "<h1 id=\"what\">{}</h1><progress id=\"progress\" style=\"width:100%\" \
             aria-labelledby=\"what\"></progress><p>{}</p>{PROGRESS}",
            said("desktop.download.running"),
            button("download_cancel", true, t("android.update.cancel")),
        ),
        Download::Saved { folder } => format!(
            "<h1>{}</h1><p>{}</p>{}",
            said("desktop.download.done"),
            escape(&t("desktop.download.folder").replace("{folder}", folder)),
            button("back", false, t("desktop.play.back")),
        ),
        Download::Here { unopened } => format!(
            "<h1>{}</h1>{}<p>{}</p>{}{}{}",
            said("desktop.download.done"),
            if *unopened {
                problem(t("android.download.unopened"))
            } else {
                String::new()
            },
            escape(t("android.download.keep")),
            button("download_open", false, t("shell.open")),
            button("download_send", true, t("android.download.send")),
            back(),
        ),
        Download::Failed { message } => format!(
            "<h1>{}</h1>{}{}{}",
            said("desktop.download.stopped"),
            problem(message),
            button("download_retry", false, t("desktop.problem.retry")),
            back(),
        ),
    }
}

/// What moves the bar `#progress` of a page: `paapeosProgress(done, total)`,
/// with a `total` of 0 when nobody knows it.
pub const PROGRESS: &str = "<script>function paapeosProgress(done,total){\
var bar=document.getElementById('progress');if(bar&&total>0){bar.max=total;bar.value=done;}}</script>";

/// The script that moves the bar of a page with [`PROGRESS`].
#[must_use]
pub fn progress(done: u64, total: Option<u64>) -> String {
    let total = total.unwrap_or_default();
    format!("window.paapeosProgress&&paapeosProgress({done},{total})")
}

/// The style of the program's own pages, which the phone's client draws too.
pub const STYLE: &str = "\
:root{color-scheme:light dark;--bg:#f6f7f9;--fg:#16181d;--muted:#5b6270;--accent:#0e7490;--bad:#b42318}\
@media (prefers-color-scheme:dark){:root{--bg:#111318;--fg:#e8eaee;--muted:#a3a9b5;--accent:#2dd4bf;--bad:#f97066}}\
html,body{margin:0;height:100%;background:var(--bg);color:var(--fg);font:16px/1.5 system-ui,sans-serif}\
main{max-width:34rem;margin:0 auto;padding:12vh 1.5rem 2rem;text-align:center}\
h1{font-size:1.5rem;margin:0 0 .75rem}p{margin:.5rem 0}.quiet{color:var(--muted)}\
.problem{color:var(--bad)}.print{font:.95rem/1.6 ui-monospace,monospace;overflow-wrap:anywhere}.code{font:600 2.25rem/1.2 ui-monospace,monospace;letter-spacing:.12em;margin:1rem 0}\
.qr{width:12rem;height:12rem;background:#fff;padding:.5rem;border-radius:.5rem;margin:1rem auto 0;display:block}\
form{display:flex;flex-direction:column;gap:.5rem;text-align:left;margin-top:1.5rem}\
input,textarea{font:inherit;padding:.6rem .75rem;border:1px solid var(--muted);border-radius:.5rem;background:transparent;color:inherit}\
button{font:inherit;padding:.6rem 1.25rem;border:0;border-radius:.5rem;background:var(--accent);color:#fff;cursor:pointer;margin-top:1rem}\
button.plain{background:transparent;color:var(--accent)}button:disabled{opacity:.55;cursor:default}\
.secret{position:relative}.secret input{box-sizing:border-box;width:100%;padding-right:3.25rem}\
.show{position:absolute;right:0;top:0;width:2.75rem;height:100%;margin:0;padding:0;background:none;color:var(--muted)}\
.show[aria-pressed=true]{color:var(--accent)}.show svg{display:block;margin:auto}\
.small{font-size:.875rem;margin-top:1.5rem}details{color:var(--muted);overflow-wrap:anywhere}summary{cursor:pointer}\
dl{display:grid;grid-template-columns:auto 1fr;gap:.25rem 1rem;text-align:left}\
dt{color:var(--muted)}dd{margin:0;overflow-wrap:anywhere}";

/// What turns the button of [`show_password`] on and off. The password is
/// sent as one again, or nothing would offer to keep it.
const SHOW: &str = "<script>(function(){var b=document.querySelector('[data-show]'),\
f=document.getElementById('password'),shows=b.getAttribute('aria-label');\
var show=function(on){f.type=on?'text':'password';b.setAttribute('aria-pressed',String(on));\
b.setAttribute('aria-label',on?b.getAttribute('data-hides'):shows);};b.hidden=false;\
b.addEventListener('click',function(){show(f.type==='password');f.focus();});\
f.form.addEventListener('submit',function(){show(false);});})();</script>";

/// What sends the code of an app at its last digit. The server's own script
/// does it on a phone.
const SENDS: &str = "<script>(function(){var f=document.querySelector('[data-sends]');if(f){\
f.addEventListener('input',function(){var typed=f.value.replace(/[\\s-]/g,'');\
if(/^[0-9]+$/.test(typed)&&typed.length===Number(f.getAttribute('data-sends'))){\
f.form.requestSubmit();}});}})();</script>";

/// What makes a page's form (`#address` with its field `#url`, `#sign-in`
/// with its `#name` and `#password`, `#by-code` with its `#code`, or
/// `#report` with its `#note`) and its `data-send` buttons post a [`Message`].
/// The button of `#sign-in` and of `#by-code` rests until the program answers
/// with another page: a second press sends nothing.
pub const SCRIPT: &str = "\
(function(){var send=function(m){window.ipc.postMessage(JSON.stringify(m));};\
var f=document.getElementById('address');if(f){f.addEventListener('submit',function(e){e.preventDefault();\
send({kind:'address',value:document.getElementById('url').value});});}\
var s=document.getElementById('sign-in');if(s){var b=document.querySelector('button[type=submit]'),\
said=b.textContent,p=document.getElementById('password');\
s.addEventListener('submit',function(e){e.preventDefault();if(b.disabled){return;}\
send({kind:'password',name:document.getElementById('name').value,password:p.value});\
b.disabled=true;b.textContent=b.getAttribute('data-busy');});\
window.addEventListener('pageshow',function(e){if(e.persisted){p.value='';b.disabled=false;b.textContent=said;}});}\
var c=document.getElementById('by-code');if(c){var g=document.querySelector('button[type=submit]'),\
says=g.textContent,k=document.getElementById('code');\
c.addEventListener('submit',function(e){e.preventDefault();if(g.disabled){return;}\
send({kind:'code',code:k.value});g.disabled=true;g.textContent=g.getAttribute('data-busy');});\
window.addEventListener('pageshow',function(e){if(e.persisted){k.value='';g.disabled=false;g.textContent=says;}});}\
var r=document.getElementById('report');if(r){r.addEventListener('submit',function(e){e.preventDefault();\
send({kind:'report_send',note:document.getElementById('note').value});});}\
document.querySelectorAll('[data-send]').forEach(function(b){b.addEventListener('click',function(){\
send({kind:b.getAttribute('data-send')});});});})();";

/// `text` with the characters HTML gives a meaning escaped.
#[must_use]
pub fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c => out.push(c),
        }
    }
    out
}

/// Standard base64 with padding (RFC 4648 §4).
#[must_use]
pub fn base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b = [
            chunk[0],
            chunk.get(1).copied().unwrap_or(0),
            chunk.get(2).copied().unwrap_or(0),
        ];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        for (i, shift) in [18, 12, 6, 0].into_iter().enumerate() {
            if i <= chunk.len() {
                out.push(char::from(ALPHABET[((n >> shift) & 63) as usize]));
            } else {
                out.push('=');
            }
        }
    }
    out
}

#[cfg(test)]
mod tests;
