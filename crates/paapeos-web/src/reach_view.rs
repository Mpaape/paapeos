//! The pages of a connection that is not ready yet, and of the applications
//! a device takes before anybody signed in (ADR 86). They hold nothing of a
//! user and work without a script; `assets/gate.js` goes on by itself where
//! it can. Their layout and measures are those of `gate_view`.

use crate::gate_view::{
    applications, document, gate, lines, problem, sentence, Frame, Moon, Panel,
};
use crate::icons::icon;
use crate::percent_encode;
use crate::views::Ctx;
use maud::{html, Html};
use paapeos_app::screens::security::{Guide, Step, TrustGuide, CERTIFICATE_PATH, PROFILE_PATH};
use paapeos_core::exposure::certs::System;

/// The guide that sets up https.
const HTTPS_GUIDE: &str = concat!(
    env!("CARGO_PKG_REPOSITORY"),
    "/blob/main/docs/how-to/trust-the-house.md"
);
/// The guide that installs the application of a television.
const TV_GUIDE: &str = concat!(
    env!("CARGO_PKG_REPOSITORY"),
    "/blob/main/docs/how-to/try-the-tv-prototype.md"
);
/// The Android application's package: the only one a link is for.
const ANDROID_PACKAGE: &str = "org.paapeos.android";
/// The name the server's certificate is downloaded with.
pub(crate) const CERTIFICATE_FILE: &str = "paapeos-ca.crt";

/// `text`, with what stands between two `**` set apart: the name of
/// something to find on the reader's own screen, never broken in two.
fn marked(text: &str) -> Html {
    html! {
        @for (at, part) in text.split("**").enumerate() {
            @if at % 2 == 1 { b { (part) } } @else { (part) }
        }
    }
}

/// A panel under the hour.
fn panel(cx: &Ctx, title: &str, frame: Frame, zone: Html, acts: Html, last: Option<Html>) -> Html {
    let panel = Panel {
        title,
        close: None,
        frame,
        zone,
        acts,
        last,
    };
    gate(cx, &Moon::Hour, None, &panel)
}

fn button(href: &str, label: &str, class: &str, download: bool) -> Html {
    html! {
        a class=(class) href=(href) { @if download { (icon("download")) } (label) }
    }
}

/// Numbered steps; one that is done has no number.
fn steps(steps: &[(Option<usize>, Html)]) -> Html {
    html! {
        ol class="steps" {
            @for (number, step) in steps {
                li class=[number.is_none().then_some("done")] {
                    span class="number" aria-hidden="true" {
                        @match number { Some(number) => (number), None => (icon("done")) }
                    }
                    div { (step) }
                }
            }
        }
    }
}

/// A server with no https, reached in clear where a cookie would be lost.
/// `name` is the name it was asked for by, `authority` whether it signs its
/// own certificates.
pub(crate) fn no_https(cx: &Ctx, name: &str, authority: bool) -> Html {
    let lines = format!("[server]\npublic_url = \"https://{name}\"");
    panel(
        cx,
        cx.t("connect.no_https.title"),
        Frame::Line,
        html! {
            (sentence(cx.t("connect.no_https")))
            p class="label" { (cx.t("connect.no_https.where")) }
            div class="line lines" { code { (lines) } }
        },
        html! {
            (button("/login", cx.t("connect.retry"), "button primary", false))
            a class="button" href=(HTTPS_GUIDE) rel="noopener noreferrer" { (cx.t("connect.no_https.guide")) }
        },
        Some(html! {
            @if authority { a href="/trust" { (cx.t("programs.certificate")) } }
        }),
    )
}

/// The browser did not keep the cookie it was given by `host`.
pub(crate) fn cookies_blocked(cx: &Ctx, host: &str) -> Html {
    let allow = cx.t("connect.cookies.allow");
    let (before, after) = allow.split_once("{host}").unwrap_or((allow, ""));
    panel(
        cx,
        cx.t("connect.cookies.title"),
        Frame::Base,
        html! {
            p role="alert" { (cx.t("connect.cookies")) br; (before) b class="free" { (host) } (after) }
        },
        html! {
            (button("/login", cx.t("connect.retry"), "button primary", false))
            (button("/", cx.t("connect.back"), "button", false))
        },
        Some(applications(cx)),
    )
}

/// Where a reader stands on the way to trusting the server's certificate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Trusting {
    /// The certificate is not known yet, as far as anybody can tell.
    Unknown,
    /// Installing it; whether its download has started.
    Install(bool),
    /// Comparing the installed one with another device's.
    Check,
    /// They are not the same.
    Differs,
}

/// The page that precedes the browser's own warning (ADR 33, ADR 86). It is
/// served in clear, so it prints no fingerprint: whoever could change the
/// page could print the true one beside a false file.
pub(crate) struct Certificate<'a> {
    pub(crate) at: Trusting,
    pub(crate) system: System,
    /// Whether the reader's browser may be a Mac's.
    pub(crate) mac: bool,
    /// The steps of the other systems, as Settings shows them.
    pub(crate) guides: &'a [Guide],
    /// What the device calls the certificate once it is installed.
    pub(crate) name: &'a str,
    /// The https address this page stands before.
    pub(crate) to: &'a str,
    /// The https address that answers when the certificate is trusted.
    pub(crate) probe: &'a str,
    /// Where the page's own steps are, going on to `to`.
    pub(crate) here: &'a str,
}

impl Certificate<'_> {
    fn step(&self, step: &str, system: System) -> String {
        format!(
            "/trust?step={step}&system={}&to={}",
            system.slug(),
            self.here
        )
    }
}

fn system_name<'a>(cx: &'a Ctx, system: System) -> &'a str {
    cx.t(match system {
        System::Apple => "trust.iphone",
        System::Android => "trust.system.android",
        System::Windows => "trust.system.windows",
        System::Linux => "trust.system.linux",
    })
}

/// Its page in the state `page.at`.
pub(crate) fn certificate(cx: &Ctx, page: &Certificate) -> Html {
    let system = page.system;
    let phone = matches!(system, System::Android | System::Apple);
    let others = System::ALL
        .into_iter()
        .filter(|other| *other != system)
        .filter(|other| !phone || matches!(other, System::Android | System::Apple));
    let last = html! {
        @for other in others {
            a href=(page.step("install", other)) { (system_name(cx, other)) }
        }
        noscript { a href=(page.to) { (cx.t("connect.continue_https")) } }
    };
    let check = page.step("check", system);
    let get = cx.t(match system {
        System::Apple => "trust.download_profile",
        // Its command downloads the certificate too.
        System::Linux => "trust.install.title",
        _ => "trust.download_certificate",
    });
    let started = format!("{}&start=1", page.step("install", system));
    match page.at {
        Trusting::Unknown => panel(
            cx,
            cx.t("trust.unknown.title"),
            Frame::Base,
            html! {
                // The browser may know the certificate already: then it goes on.
                div data-probe=(page.probe) data-then=(page.to) { (sentence(cx.t("trust.unknown"))) }
            },
            html! {
                @if system == System::Linux {
                    (button(&page.step("install", system), get, "button primary", false))
                } @else {
                    (button(&started, get, "button primary", true))
                }
                (button(&check, cx.t("trust.installed"), "button", false))
            },
            Some(last),
        ),
        Trusting::Install(done) => {
            // Trusted now: the comparison comes next, and is not skipped.
            let probe = html! { div data-probe=(page.probe) data-then=(check) hidden {} };
            let to_check = |primary| {
                let class = if primary { "button primary" } else { "button" };
                button(&check, cx.t("trust.check.title"), class, false)
            };
            let acts = html! {
                @if done || system == System::Linux {
                    (to_check(true))
                    // Under the tallest one there is no place for it.
                    @if done && system != System::Android {
                        (button(&started, cx.t("install.again"), "button", false))
                    }
                } @else {
                    (button(&started, get, "button primary", true))
                    (to_check(false))
                }
            };
            let (frame, zone) = install(cx, page, done);
            panel(
                cx,
                cx.t("trust.install.title"),
                frame,
                html! { (probe) (zone) },
                acts,
                Some(last),
            )
        }
        Trusting::Check => {
            let own = cx.t(match system {
                System::Android => "trust.check.android",
                System::Apple => "trust.check.apple",
                System::Windows | System::Linux => "trust.check.computer",
            });
            panel(
                cx,
                cx.t("trust.check.title"),
                Frame::Line,
                steps(&[
                    (Some(1), marked(own)),
                    (Some(2), marked(cx.t("trust.check.other"))),
                    (Some(3), html! { (cx.t("trust.check.compare")) }),
                ]),
                html! {
                    (button(page.to, cx.t("trust.same"), "button primary", false))
                    (button(&page.step("differs", system), cx.t("trust.differ"), "button", false))
                },
                Some(html! {
                    a href=(started) { (cx.t("install.again")) }
                    noscript { a href=(page.to) { (cx.t("connect.continue_https")) } }
                }),
            )
        }
        Trusting::Differs => {
            let remove = cx.t(match system {
                System::Android => "trust.differ.android",
                System::Apple => "trust.differ.apple",
                System::Windows | System::Linux => "trust.differ.computer",
            });
            panel(
                cx,
                cx.t("trust.differ.title"),
                Frame::Base,
                html! {
                    p class="problem" role="alert" { (icon("alert")) span { (lines(cx.t("trust.differ.warn"))) } }
                    p class="named" { (marked(&remove.replace("{name}", page.name))) }
                },
                // Never to the page that goes on by itself: the certificate
                // that differs may still be installed, and https answers.
                button(&check, cx.t("connect.back"), "button", false),
                None,
            )
        }
    }
}

/// The steps that install the certificate on `page.system`, `done` when its
/// download has started.
fn install(cx: &Ctx, page: &Certificate, done: bool) -> (Frame, Html) {
    let get = |file: &str, url: &str| {
        if done {
            (
                None,
                html! { (cx.t("trust.downloaded").replace("{file}", file)) },
            )
        } else {
            let label = if url == PROFILE_PATH {
                "trust.download_profile"
            } else {
                "trust.download_certificate"
            };
            (Some(1), html! { (cx.t(label)) })
        }
    };
    match page.system {
        System::Android => {
            let dialog = system_dialog(
                cx,
                [
                    "trust.android.private",
                    "trust.android.private_text",
                    "trust.android.private_no",
                    "trust.android.private_yes",
                ],
                None,
            );
            let select = cx
                .t("trust.android.select")
                .replace("{file}", CERTIFICATE_FILE);
            let zone = steps(&[
                get(CERTIFICATE_FILE, CERTIFICATE_PATH),
                (
                    Some(2),
                    html! {
                        (marked(cx.t("trust.android.find")))
                        (dialog)
                        small { (cx.t("trust.android.warning")) }
                    },
                ),
                (Some(3), marked(&select)),
            ]);
            // Two controls stand under the steps until the file is there.
            (if done { Frame::Tall } else { Frame::Form }, zone)
        }
        System::Apple => {
            let full = cx.t("trust.iphone.full").replace("{name}", page.name);
            let mut list = vec![
                get("paapeos.mobileconfig", PROFILE_PATH),
                (Some(2), marked(cx.t("trust.iphone.install"))),
                (Some(3), marked(&full)),
            ];
            if page.mac {
                let mac = cx.t("trust.mac.install");
                list.push((Some(4), html! { "Mac: " (marked(mac)) }));
            }
            let frame = if page.mac { Frame::Form } else { Frame::Line };
            (frame, steps(&list))
        }
        system => {
            let guide = page.guides.iter().find(|guide| guide.system == system);
            let mut list = Vec::new();
            for step in guide.iter().flat_map(|guide| &guide.steps) {
                let number = Some(list.len() + 1);
                list.push(match step {
                    Step::Download { url, .. } if system != System::Linux => {
                        get(CERTIFICATE_FILE, url)
                    }
                    step => (number, one_step(step)),
                });
            }
            (Frame::Form, steps(&list))
        }
    }
}

fn one_step(step: &Step) -> Html {
    match step {
        Step::Download { label, url } => html! { a href=(url) { (label) } },
        Step::Do(text) => html! { (text) },
        Step::Run(command) => html! { div class="line" { code { (command) } } },
    }
}

/// A picture of the system's own dialog, shown before it appears, with the
/// button to press marked: `texts` are its title, its sentence and its two
/// buttons, and `switch` what is turned on after it.
fn system_dialog(cx: &Ctx, texts: [&str; 4], switch: Option<&str>) -> Html {
    let [title, text, no, yes] = texts.map(|key| cx.t(key));
    html! {
        div class="system" role="img" aria-label=(format!("{}: {title}. {text} {yes}.", cx.t("install.android_screen"))) {
            strong { (title) }
            p { (text) }
            div class="answers" { span { (no) } span class="press" { (yes) } }
            @if let Some(key) = switch { div class="switch" { (cx.t(key)) i {} } }
        }
    }
}

/// Where the page of the certificate leads once it is done.
pub(crate) enum After<'a> {
    /// To signing in.
    SignIn,
    /// To the reader's home: they are signed in.
    GoOn(&'a str),
}

/// The page of the server's certificate over https (ADR 33): the steps of
/// the reader's system with one button, the fingerprint to compare, and the
/// other systems. Read `in_clear`, from a server that has no https address,
/// it prints no fingerprint either, and says where to compare.
pub(crate) fn trust(
    cx: &Ctx,
    guide: &TrustGuide,
    known: bool,
    after: &After<'_>,
    in_clear: bool,
) -> Html {
    let (to, next) = match after {
        After::SignIn => ("/login", cx.t("trust.sign_in")),
        After::GoOn(home) => (*home, cx.t("trust.go_on")),
    };
    let title = cx.t("trust.title");
    let fingerprint = match &guide.fingerprint {
        Ok(fingerprint) => fingerprint,
        Err(nothing) => {
            let go = button(to, next, "button primary", false);
            return panel(cx, title, Frame::Base, sentence(nothing), go, None);
        }
    };
    let (mine, others) = guide.guides.split_at(usize::from(known));
    let numbered = |guide: &Guide| {
        let list: Vec<_> = guide.steps.iter().map(one_step).collect();
        let list: Vec<_> = list
            .into_iter()
            .enumerate()
            .map(|(at, step)| (Some(at + 1), step))
            .collect();
        steps(&list)
    };
    let download = mine.first().and_then(|guide| {
        guide.steps.iter().find_map(|step| match step {
            Step::Download { label, url } => Some((label, url)),
            _ => None,
        })
    });
    panel(
        cx,
        title,
        Frame::Form,
        html! {
            (sentence(cx.t("trust.lead")))
            @for guide in mine {
                p class="label" { (guide.name) }
                (numbered(guide))
            }
            @if in_clear {
                details open {
                    summary { (cx.t("trust.check.title")) }
                    p { (marked(cx.t("trust.check.other"))) }
                    p { (cx.t("trust.check.compare")) }
                }
            } @else {
                details open {
                    summary { (cx.t("trust.compare_title")) }
                    p { (cx.t("trust.compare")) }
                    p { (cx.t("trust.compare_alone")) }
                    div class="line" { code { (fingerprint) } }
                    @if let Some(qr) = crate::qr::svg(&format!("SHA-256 {fingerprint}"), cx.t("trust.compare_title")) {
                        p { (cx.t("trust.qr_note")) }
                        div class="well" { div class="qr" { (Html::from_already_escaped(qr)) } }
                    }
                }
            }
            details open[!known] {
                summary { (cx.t(if known { "trust.others" } else { "trust.choose" })) }
                @for guide in others {
                    p class="label" { (guide.name) }
                    (numbered(guide))
                }
                p { (cx.t("trust.profile")) " " (guide.profile) }
            }
        },
        html! {
            @if let Some((label, url)) = download { (button(url, label, "button primary", true)) }
            (button(to, next, if download.is_some() { "button" } else { "button primary" }, false))
        },
        None,
    )
}

// ----------------------------------------------------------- applications

/// A file a device may take.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct File {
    pub(crate) name: String,
    pub(crate) version: String,
    /// Its size as people read it; none when the server does not keep it.
    pub(crate) size: Option<String>,
    pub(crate) href: String,
}

/// One line of the page that leads somewhere.
pub(crate) struct Row<'a> {
    pub(crate) icon: &'a str,
    pub(crate) title: &'a str,
    pub(crate) text: String,
    pub(crate) href: String,
    /// Whether it downloads a file at once.
    pub(crate) file: bool,
}

/// What a reader's own device takes.
pub(crate) enum Own<'a> {
    /// The file; for an Android phone its button also opens the steps.
    File(&'a File, String),
    /// Steps, or a choice, on a page of their own.
    Steps {
        text: &'a str,
        label: &'a str,
        href: String,
    },
    /// The server keeps none and cannot say where one is.
    Nothing,
}

/// The page of the applications.
pub(crate) struct Applications<'a> {
    /// The reader's device by its name, and what it takes.
    pub(crate) own: Option<(&'a str, Own<'a>)>,
    /// The page's address as a QR code, for a phone, on a computer.
    pub(crate) qr: Option<&'a str>,
    pub(crate) others: Vec<Row<'a>>,
    /// Whether the server's certificate is of its own authority.
    pub(crate) authority: bool,
    /// What else is kept, for who signed in.
    pub(crate) more: Vec<Row<'a>>,
    /// Said first: what keeps the applications from working here.
    pub(crate) problem: Option<&'a str>,
    /// The reader's home, when somebody is signed in.
    pub(crate) home: Option<&'a str>,
}

fn row(row: &Row) -> Html {
    html! {
        a class="row" href=(row.href) {
            (icon(row.icon))
            span { (row.title) small { (row.text) } }
            @if row.file { (icon("download")) } @else { span class="go" { (icon("forward")) } }
        }
    }
}

/// The certificate's line: for devices that do not know it.
pub(crate) fn certificate_row<'a>(cx: &'a Ctx) -> Row<'a> {
    Row {
        icon: "shield",
        title: cx.t("programs.certificate"),
        text: cx.t("programs.certificate_hint").to_string(),
        href: "/trust".to_string(),
        file: false,
    }
}

/// The page of a device's own kind: `intro` under the title and the rows in
/// groups, each with a label.
fn list(
    cx: &Ctx,
    title: &str,
    intro: Option<&str>,
    main: &Html,
    groups: &[(&str, &[Row])],
    onward: (&str, &str),
) -> Html {
    document(
        cx,
        title,
        None,
        "applications",
        &html! {
            div class="sky" {}
            main id="main" class="page" {
                a class="wordmark" href="/" { "paapeOS" }
                h1 { (title) }
                @if let Some(intro) = intro { p class="intro" { (intro) } }
                (main)
                @for (label, rows) in groups {
                    @if !rows.is_empty() {
                        h2 class="label" { (label) }
                        div class="rows" { @for one in *rows { (row(one)) } }
                    }
                }
                (button(onward.0, onward.1, "button onward", false))
            }
        },
    )
}

/// The applications: the reader's own device first, then the others.
pub(crate) fn applications_page(cx: &Ctx, page: &Applications) -> Html {
    // The file's name on a line of its own.
    let from = cx.t("programs.from_project").replace("{file}", "");
    let own = html! {
        @if let Some(problem_) = page.problem { (problem(problem_)) }
        @if page.own.is_some() || page.qr.is_some() {
            div class="cards" {
                @if let Some((device, own)) = &page.own {
                    section class="card own" {
                        h2 { (device) }
                        @match own {
                            Own::File(file, href) => {
                                // The name of the project's own file has the version in it.
                                @match &file.size {
                                    Some(size) => { p { "paapeOS " (file.version) " · " (size) } },
                                    None => { p class="from" { (from.trim_end()) br; (file.name) } },
                                }
                                (button(href, cx.t("auth.get_app"), "button primary", true))
                            },
                            Own::Steps { text, label, href } => {
                                p { (text) }
                                (button(href, label, "button primary", false))
                            },
                            Own::Nothing => {
                                p { (cx.t("programs.unavailable")) }
                                (button("/login", cx.t("programs.in_browser"), "button primary", false))
                            },
                        }
                    }
                }
                @if let Some(qr) = page.qr {
                    section class="card on-computer" {
                        div class="qr" { (Html::from_already_escaped(qr.into())) }
                        div { h2 { "Android" } p { (cx.t("programs.qr")) } }
                    }
                }
            }
        }
    };
    let certificate = [certificate_row(cx)];
    let groups = [
        (cx.t("programs.others"), page.others.as_slice()),
        (
            cx.t("programs.server"),
            if page.authority {
                &certificate[..]
            } else {
                &[]
            },
        ),
        (cx.t("programs.more"), page.more.as_slice()),
    ];
    let (intro, onward) = match page.home {
        Some(home) => (None, (home, cx.t("auth.back"))),
        None => (
            Some(cx.t("programs.public")),
            ("/login", cx.t("auth.title")),
        ),
    };
    list(cx, cx.t("programs.title"), intro, &own, &groups, onward)
}

/// The files for computers.
pub(crate) fn computers(cx: &Ctx, windows: &[Row], commands: &[Row]) -> Html {
    let groups = [
        (cx.t("programs.window"), windows),
        (cx.t("programs.command"), commands),
    ];
    let back = ("/get", cx.t("auth.back"));
    list(
        cx,
        cx.t("programs.computer"),
        None,
        &html! {},
        &groups,
        back,
    )
}

/// What a television takes, and how it is installed there.
pub(crate) fn televisions(cx: &Ctx, android: &[Row], tizen: &[Row]) -> Html {
    let of = |prefix: &str| {
        let step = |n: usize| (Some(n), html! { (cx.t(&format!("{prefix}.{n}"))) });
        steps(&[step(1), step(2), step(3)])
    };
    let body = html! {
        div class="cards" {
            section class="card" {
                h2 { "Android TV" }
                (of("programs.android_tv"))
                @for one in android { (row(one)) }
            }
            section class="card" {
                h2 { "Tizen" }
                (of("programs.tizen"))
                @for one in tizen { (row(one)) }
                a class="button" href=(TV_GUIDE) rel="noopener noreferrer" { (cx.t("programs.guide")) }
            }
        }
    };
    list(
        cx,
        cx.t("programs.tv"),
        None,
        &body,
        &[],
        ("/get", cx.t("auth.back")),
    )
}

/// How an iPhone installs the application: from its browser.
pub(crate) fn iphone(cx: &Ctx, authority: bool) -> Html {
    let step = |n: usize| (Some(n), html! { (cx.t(&format!("programs.apple.{n}"))) });
    panel(
        cx,
        cx.t("install.title"),
        Frame::Line,
        steps(&[step(1), step(2), step(3)]),
        html! {
            (button("/login", cx.t("programs.in_browser"), "button primary", false))
            (button("/get", cx.t("auth.back"), "button", false))
        },
        authority.then(|| html! { a href="/trust" { (cx.t("programs.certificate")) } }),
    )
}

/// The steps of an Android phone, once its download has started; `missing`
/// when the application did not open. `base` is the server's address, which
/// is all the link that opens it holds.
pub(crate) fn android(cx: &Ctx, file: &File, base: &str, missing: bool) -> Html {
    let again = "/get/android?start=1";
    let not_there = format!("{base}/get/android?missing=1");
    let host = base.split_once("://").map_or(base, |(_, host)| host);
    // An address only Android understands, for this package alone. The page
    // to fall back on is the browser's, which takes it off.
    let open = format!(
        "intent://{host}/#Intent;scheme=paapeos;package={ANDROID_PACKAGE};S.browser_fallback_url={};end",
        percent_encode(&not_there).replace('/', "%2F")
    );
    let opens = |class: Option<&str>| {
        html! {
            a class=[class] href=(open) data-opens="/get/android?missing=1" { (cx.t("install.open_app")) }
        }
    };
    let dialog = system_dialog(
        cx,
        [
            "install.blocked",
            "install.blocked_text",
            "install.blocked_cancel",
            "install.blocked_settings",
        ],
        Some("install.blocked_allow"),
    );
    let first = cx.t("install.first_time");
    let zone = steps(&[
        (
            None,
            html! {
                (cx.t("install.started"))
                small class="file" { (file.name) @if let Some(size) = &file.size { " · " (size) } }
            },
        ),
        (
            Some(2),
            html! {
                b { (cx.t("install.open_file")) }
                (dialog)
                @if missing {
                    (problem(cx.t("install.missing")))
                } @else {
                    @let (when, asks) = first.split_once(": ").unwrap_or((first, ""));
                    small { (when) ":" br; (asks) }
                }
            },
        ),
    ]);
    let (acts, last) = if missing {
        (
            button(again, cx.t("install.again"), "button primary", true),
            opens(None),
        )
    } else {
        (
            opens(Some("button primary")),
            html! { a href=(again) { (cx.t("install.again")) } },
        )
    };
    panel(
        cx,
        cx.t("install.title"),
        Frame::Tall,
        zone,
        acts,
        Some(last),
    )
}

/// A client asked for too often from one place.
pub(crate) fn too_many_downloads(cx: &Ctx) -> Html {
    panel(
        cx,
        cx.t("programs.busy.title"),
        Frame::Base,
        html! { div role="alert" { (sentence(cx.t("programs.busy"))) } },
        button("/get", cx.t("auth.back"), "button primary", false),
        None,
    )
}
