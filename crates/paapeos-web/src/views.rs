//! The page shell and the few drawing helpers the renderer shares. Nothing
//! here knows a module's content: screens arrive as blocks (see `render`).

use crate::auth::Caller;
use maud::{html, Markup, DOCTYPE};
use paapeos_core::model::Module;
use paapeos_core::presentation::format;
use paapeos_core::presentation::i18n::{I18n, Lang, TextKey};

pub struct Ctx<'a> {
    pub lang: Lang,
    pub i18n: &'a I18n,
    pub title: &'a str,
    pub version: &'a str,
    pub refresh_seconds: u64,
    pub active: Module,
    /// Who is looking at the page.
    pub caller: &'a Caller,
}

impl Ctx<'_> {
    pub(crate) fn t<'k>(&'k self, key: &'k str) -> &'k str {
        self.i18n.t(self.lang, key)
    }

    /// The session's CSRF token, for forms; `None` without a session.
    pub(crate) fn csrf(&self) -> Option<&str> {
        self.caller.csrf.as_deref()
    }
}

/// Who is signed in, with a sign-out form; or a link to sign in.
fn account(cx: &Ctx) -> Markup {
    html! {
        div class="account" {
            @match (&cx.caller.principal, cx.csrf()) {
                (Some(principal), Some(csrf)) => {
                    span { (cx.t("auth.signed_in_as")) " " strong { (principal.name) } " · " (cx.t(&format!("role.{}", principal.role.slug()))) }
                    form method="post" action="/logout" class="inline" {
                        input type="hidden" name="csrf" value=(csrf);
                        button type="submit" class="link" { (cx.t("auth.sign_out")) }
                    }
                },
                (Some(principal), None) => {
                    span { (cx.t("auth.signed_in_as")) " " strong { (principal.name) } }
                },
                (None, _) => {
                    a href="/login" { (cx.t("auth.sign_in")) }
                },
            }
        }
    }
}

/// The sign-in page: one password field for the API token.
pub(crate) fn login(cx: &Ctx, next: &str, failed: bool) -> Markup {
    let title = cx.t("auth.sign_in");
    let body = html! {
        (page_head(title))
        section class="shelf" {
            @if failed {
                div class="empty failed" role="alert" { p class="empty-title" { (cx.t("auth.login_failed")) } }
            }
            form method="post" action="/login" class="login" {
                label for="token" { (cx.t("auth.token")) }
                input id="token" name="token" type="password" autocomplete="current-password" required;
                input type="hidden" name="next" value=(next);
                p class="card-foot" { (cx.t("auth.login_hint")) }
                button type="submit" class="button" { (title) }
            }
        }
    };
    layout(cx, title, body)
}

pub(crate) fn layout(cx: &Ctx, heading: &str, body: Markup) -> Markup {
    html! {
        (DOCTYPE)
        html lang=(cx.lang.code()) {
            head {
                meta charset="utf-8";
                meta name="viewport" content="width=device-width, initial-scale=1";
                meta name="color-scheme" content="dark";
                @if cx.refresh_seconds > 0 {
                    meta http-equiv="refresh" content=(cx.refresh_seconds);
                }
                title { (heading) " · " (cx.title) }
                link rel="stylesheet" href=(format!("/assets/app.css?v={}", cx.version));
            }
            body {
                a class="skip" href="#main" { (cx.t("a11y.skip")) }
                div class="shell" {
                    nav class="rail" aria-label=(cx.t("nav.label")) {
                        a class="brand" href="/" { (cx.title) }
                        ul class="rail-links" {
                            @for module in Module::ALL {
                                li {
                                    a href=(crate::routes::page_path(module)) aria-current=[(module == cx.active).then_some("page")] {
                                        (cx.t(module.text_key()))
                                    }
                                }
                            }
                        }
                        div class="rail-foot" {
                            ul class="langs" aria-label=(cx.t("lang.label")) {
                                @for lang in Lang::ALL {
                                    li {
                                        a href=(format!("/lang/{}", lang.code())) hreflang=(lang.code()) aria-current=[(lang == cx.lang).then_some("true")] {
                                            (lang.code().to_uppercase())
                                        }
                                    }
                                }
                            }
                            (account(cx))
                            span class="version" { "v" (cx.version) }
                        }
                    }
                    main id="main" {
                        @if crate::is_open(cx.caller) {
                            p class="banner warn" role="note" { (cx.t("auth.open_warning")) }
                        }
                        (body)
                    }
                }
            }
        }
    }
}

pub(crate) fn page_head(title: &str) -> Markup {
    html! {
        header class="page-head" { h1 { (title) } }
    }
}

fn load_class(percent: f64) -> &'static str {
    if percent >= 90.0 {
        "high"
    } else if percent >= 75.0 {
        "medium"
    } else {
        "low"
    }
}

pub(crate) fn meter(label: &str, percent: Option<f64>) -> Markup {
    html! {
        div class="meter" {
            div class="meter-head" {
                span { (label) }
                span class="meter-value" {
                    @match percent {
                        Some(value) => { (format::percent(value)) },
                        None => { "–" },
                    }
                }
            }
            @if let Some(value) = percent {
                div class=(format!("meter-track {}", load_class(value))) role="img" aria-label=(format!("{label} {}", format::percent(value))) {
                    div class="meter-fill" style=(format!("width:{:.0}%", value.clamp(0.0, 100.0))) {}
                }
            }
        }
    }
}

/// A meter for a table cell: the column header already names it.
pub(crate) fn usage_bar(label: &str, percent: Option<f64>) -> Markup {
    html! {
        @match percent {
            Some(value) => {
                div class="usage" {
                    div class=(format!("meter-track {}", load_class(value))) role="img" aria-label=(format!("{label} {}", format::percent(value))) {
                        div class="meter-fill" style=(format!("width:{:.0}%", value.clamp(0.0, 100.0))) {}
                    }
                    span class="meter-value" { (format::percent(value)) }
                }
            },
            None => { "–" },
        }
    }
}

pub(crate) fn hue(name: &str) -> u32 {
    name.bytes().fold(7u32, |acc, byte| {
        acc.wrapping_mul(31).wrapping_add(u32::from(byte))
    }) % 360
}

pub(crate) fn monogram(name: &str) -> String {
    name.chars()
        .filter(|c| c.is_alphanumeric())
        .take(2)
        .enumerate()
        .map(|(index, c)| {
            if index == 0 {
                c.to_uppercase().collect::<String>()
            } else {
                c.to_lowercase().collect::<String>()
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn monograms_use_the_first_two_letters() {
        assert_eq!(monogram("grafana"), "Gr");
        assert_eq!(monogram("git.example.test"), "Gi");
        assert_eq!(monogram("Q"), "Q");
    }

    #[test]
    fn hues_are_stable_and_in_range() {
        assert_eq!(hue("plex"), hue("plex"));
        assert!(hue("anything at all") < 360);
    }

    #[test]
    fn load_is_coloured_by_how_full_it_is() {
        assert_eq!(load_class(10.0), "low");
        assert_eq!(load_class(80.0), "medium");
        assert_eq!(load_class(95.0), "high");
    }
}
