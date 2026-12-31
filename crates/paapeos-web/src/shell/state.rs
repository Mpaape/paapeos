//! The state of the system in words: the name of the ring, and the sentences
//! that open from it (ADR 88).

use super::figures::sign;
use super::home::{is_service, worst, Open, NETWORK, TOOLS};
use super::page::{href, opens, PageInput};
use maud::{html, Html};
use paapeos_core::api::Attention;
use paapeos_core::model::{time, Health};
use paapeos_core::presentation::i18n::{I18n, Lang};

/// The most sentences the state of the system says before "2 more need
/// attention".
const STATE_SHOWN: usize = 3;

/// The states of what the home watches as one sentence, for who hears the
/// ring: how many of each, or that all is in order.
pub(crate) fn state_of(i18n: &I18n, lang: Lang, states: &[Health]) -> String {
    let parts: Vec<String> = [
        (Health::Down, "figure.state_stopped"),
        (Health::Degraded, "figure.state_attention"),
        (Health::Unknown, "figure.state_unread"),
        (Health::Up, "figure.state_in_order"),
    ]
    .into_iter()
    .filter_map(|(state, key)| {
        let count = states.iter().filter(|one| **one == state).count();
        (count > 0).then(|| i18n.count(lang, key, count as u64))
    })
    .collect();
    if states.is_empty() {
        return i18n.t(lang, "shell.no_health").to_string();
    }
    if states.iter().all(|one| *one == Health::Up) {
        return i18n.t(lang, "figure.state_fine").to_string();
    }
    i18n.t(lang, "figure.state")
        .replace("{states}", &parts.join(", "))
}

/// What needs a person, each in a sentence that leads to its screen, what
/// has stopped first: what the overview says, and the apps that do not
/// answer and that it does not name. Three are read at once.
pub(super) fn sentences(input: &PageInput<'_>) -> Html {
    let t = |key: &str| input.i18n.t(input.lang, key).to_string();
    struct Told<'a> {
        state: Health,
        text: String,
        open: &'a Open,
        about: Option<&'a Attention>,
    }
    let modules: Vec<Open> = input
        .attention
        .iter()
        .map(|one| Open::Module(one.module))
        .collect();
    let mut told: Vec<Told<'_>> = input
        .attention
        .iter()
        .zip(&modules)
        .map(|(one, open)| Told {
            state: one.severity,
            // One whose source is away is neither failing nor fine.
            text: match (&one.known_until, one.detail.as_str()) {
                (Some(_), _) => format!("{}: {}", one.title, t("attention.not_known")),
                (None, "") => one.title.clone(),
                // A sentence that begins with its name does not say it twice.
                (None, detail) if detail.starts_with(&one.title) => detail.to_string(),
                (None, detail) => format!("{}: {detail}", one.title),
            },
            open,
            about: Some(one),
        })
        .collect();
    for item in &input.home.items {
        let key = match worst(item.health.into_iter()) {
            Some(Health::Down) => "figure.thing_stopped",
            Some(_) => "figure.thing_attention",
            None => continue,
        };
        // A module says what needs attention in it, one thing at a time.
        let own =
            matches!(item.open, Open::Module(_)) || [TOOLS, NETWORK].contains(&item.key.as_str());
        let named = input.attention.iter().any(|one| {
            one.title == item.name || one.source.as_deref().is_some_and(|id| is_service(item, id))
        });
        if !own && !named {
            told.push(Told {
                state: item.health.unwrap_or(Health::Unknown),
                text: t(key).replace("{name}", &item.name),
                open: &item.open,
                about: None,
            });
        }
    }
    told.sort_by_key(|one| one.state != Health::Down);
    let more = told.len().saturating_sub(STATE_SHOWN);
    html! {
        @if told.is_empty() {
            p class="none" { (t(if input.health.is_none() { "shell.no_health" } else { "shell.all_good" })) }
        }
        @for (n, one) in told.iter().enumerate() {
            @let (link, outside) = href(one.open);
            a class="hl" href=(link) data-open=(opens(one.open)) hidden[n >= STATE_SHOWN]
                data-title=[one.about.map(|about| &about.title)] data-module=[one.about.map(|about| about.module.slug())]
                target=[outside.then_some("_blank")] rel=[outside.then_some("noopener noreferrer")] {
                @let since = one.about.and_then(|about| about.known_until.as_ref().or(about.since.as_ref()));
                (sign(one.state)) b { (one.text) } time datetime=[since] {}
            }
        }
        @if let Some(age) = input.overview.and_then(|all| all.read.as_ref()?.old(time::now_unix())) {
            p class="none" { (paapeos_app::screens::read_ago(input.i18n, input.lang, age)) }
        }
        @if more > 0 {
            button class="lnk all" { (input.i18n.count(input.lang, "figure.more", more as u64)) }
        }
    }
}
