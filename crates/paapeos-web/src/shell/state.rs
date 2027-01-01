//! The state of the system in words: the name of the ring, and the sentences
//! that open from it (ADR 88).

use super::figures::sign;
use super::home::{worst, Open, NETWORK, TOOLS};
use super::page::{href, opens, PageInput};
use maud::{html, Html};
use paapeos_core::api::Attention;
use paapeos_core::model::{time, Health};
use paapeos_core::presentation::format;
use paapeos_core::presentation::i18n::{I18n, Lang};

/// The most sentences the state of the system says before "2 more need
/// attention".
const STATE_SHOWN: usize = 3;

/// The states the ring draws: what needs a person from the overview, what
/// stopped first, and the rest of the home in order.
pub(crate) fn ring_states(watched: &[Health], attention: &[Attention], known: bool) -> Vec<Health> {
    if attention.is_empty() && !known {
        return watched.to_vec();
    }
    let mut states: Vec<Health> = attention.iter().map(|item| item.severity).collect();
    let fine = watched.len().saturating_sub(states.len());
    states.extend(std::iter::repeat_n(Health::Up, fine));
    states
}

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
/// has stopped first, with the same kind of problem counted on one line and
/// since when it is so. Three are read at once.
pub(super) fn sentences(input: &PageInput<'_>) -> Html {
    if input.overview.is_none() && input.attention.is_empty() {
        return home_sentences(input);
    }
    let t = |key: &str| input.i18n.t(input.lang, key).to_string();
    let lines = paapeos_core::attention::lines(input.attention);
    // A line may stand for several: what is folded is counted by thing.
    let folded = lines.iter().skip(STATE_SHOWN);
    let more: usize = folded.map(paapeos_core::attention::Line::count).sum();
    // It stands apart, at the end of its line: without the dot that joins it
    // to a sentence.
    let apart = |said: String| said.trim_start_matches([' ', '\u{b7}']).to_string();
    html! {
        @if lines.is_empty() {
            p class="none" { (t(if input.health.is_none() { "shell.no_health" } else { "shell.all_good" })) }
        }
        @for (n, line) in lines.iter().enumerate() {
            @if let Some(first) = line.items.first().copied() {
                @let open = Open::Module(first.module);
                @let (link, outside) = href(&open);
                @let since = line.since();
                @let when = match since {
                    Some(at) => input
                        .i18n
                        .t(input.lang, "attention.since_when")
                        .replace("{when}", &format::timestamp(at)),
                    None => t("attention.when_unknown"),
                };
                @let when = apart(when);
                @let titles = line.titles().join("|");
                a class="hl" href=(link) data-open=(opens(&open)) hidden[n >= STATE_SHOWN]
                    data-title=(first.title.as_str()) data-titles=(titles) data-module=(first.module.slug())
                    target=[outside.then_some("_blank")] rel=[outside.then_some("noopener noreferrer")] {
                    (sign(line.severity)) b { (line.text(input.i18n, input.lang)) } time datetime=[since] { (when) }
                }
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

/// The state of the apps on the home, when the overview did not answer.
fn home_sentences(input: &PageInput<'_>) -> Html {
    let t = |key: &str| input.i18n.t(input.lang, key).to_string();
    struct Told<'a> {
        state: Health,
        text: String,
        open: &'a Open,
    }
    let mut told: Vec<Told<'_>> = Vec::new();
    for item in &input.home.items {
        let key = match worst(item.health.into_iter()) {
            Some(Health::Down) => "figure.thing_stopped",
            Some(_) => "figure.thing_attention",
            None => continue,
        };
        // A module says what needs attention in it, one thing at a time.
        let own =
            matches!(item.open, Open::Module(_)) || [TOOLS, NETWORK].contains(&item.key.as_str());
        if !own {
            told.push(Told {
                state: item.health.unwrap_or(Health::Unknown),
                text: t(key).replace("{name}", &item.name),
                open: &item.open,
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
                target=[outside.then_some("_blank")] rel=[outside.then_some("noopener noreferrer")] {
                (sign(one.state)) b { (one.text) } time { (t("attention.when_unknown").trim_start_matches([' ', '\u{b7}'])) }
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
