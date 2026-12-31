//! The small dials of the home (ADR 88): each is the figure of an app's first
//! screen, read for whoever opens the page, and stands for the app wherever
//! its icon does. With it comes the first number that screen says, for the
//! glasses of the home.

use super::figures;
use super::home::{Home, Item, Number, Open, NETWORK};
use super::icons::tile_of;
use crate::auth::Caller;
use crate::Shared;
use maud::{html, Html};
use paapeos_core::presentation::i18n::Lang;
use paapeos_core::presentation::ui::{Block, Screen, Target};
use std::collections::BTreeMap;
use std::time::Duration;

/// How long the page waits for the small dials: an app whose screen takes
/// longer keeps its icon until the page is drawn again.
pub(super) const DIALS: Duration = Duration::from_secs(1);

/// What the first screens of the apps of a home say, by the key of each app.
#[derive(Default)]
pub(super) struct Seen {
    /// The small dial of each that has a figure.
    pub(super) dials: BTreeMap<String, String>,
    /// The first number of each that says one.
    pub(super) numbers: BTreeMap<String, Number>,
}

/// The first number `screen` says: the first fact of its headline.
fn number(screen: &Screen) -> Option<Number> {
    let hero = screen.blocks.iter().find_map(|block| match block {
        Block::Hero {
            headline, facts, ..
        } => Some((headline, facts.first()?)),
        _ => None,
    });
    let (headline, fact) = hero?;
    // What there is none of is no news.
    let some = fact.value.chars().any(|c| matches!(c, '1'..='9'));
    some.then(|| Number {
        value: fact.value.clone(),
        label: fact.label.clone(),
        headline: headline.clone(),
    })
}

/// What the apps of `home` say first, each read from its first screen, built
/// for `caller` as that screen is. An app without a figure or a number is
/// absent.
pub(super) async fn read(state: &Shared, caller: &Caller, lang: Lang, home: &Home) -> Seen {
    let asker = caller.asker();
    let texts = &state.texts_as(lang, &asker);
    let dial = |item: &Item| {
        let (key, open) = (item.key.clone(), item.open.clone());
        let item_is_network = key == NETWORK;
        async move {
            let target = match open {
                Open::Module(module) => {
                    // The home says no age: an old reading is not drawn on it.
                    let screen = state.service.screen_at_a_glance(module, texts);
                    return Some((key, Box::pin(screen).await?));
                }
                Open::Network(tab) if item_is_network => Target::Network { tab },
                Open::AppScreen { app, screen }
                | Open::Site {
                    first: Some((app, screen)),
                    ..
                } => Target::AppScreen {
                    app,
                    screen,
                    item: None,
                },
                Open::Section(id) => {
                    let screen =
                        crate::controllers::personal::section_screen(state, caller, lang, &id);
                    return Some((key, Box::pin(screen).await?.1));
                }
                _ => return None,
            };
            let screen = crate::controllers::pages::place_screen(state, caller, texts, &target);
            Some((key, Box::pin(screen).await?.1))
        }
    };
    let limit = DIALS.min(state.server.deadline());
    let asked = home.items.iter().map(|item| {
        let one = dial(item);
        async move { tokio::time::timeout(limit, one).await.ok().flatten() }
    });
    let mut seen = Seen::default();
    for (key, screen) in futures::future::join_all(asked).await.into_iter().flatten() {
        if let Some(number) = number(&screen) {
            seen.numbers.insert(key.clone(), number);
        }
        if let Some(dial) = figures::dial(&screen) {
            seen.dials.insert(key, dial);
        }
    }
    seen
}

/// The id of an app's small dial on the page.
pub(super) fn dial_id(key: &str) -> String {
    format!("dl-{}", key.replace(':', "-"))
}

/// An app's icon: its small dial, when its screen has a figure, else its own.
pub(super) fn icon(home: &Home, item: &Item) -> Html {
    if !home.dials.contains_key(&item.key) {
        return tile_of(&item.icon, &item.name);
    }
    html! {
        span class="ic dl" {
            svg viewBox="0 0 40 40" aria-hidden="true" { use href={ "#" (dial_id(&item.key)) } {} }
        }
    }
}

/// The small dials, once each: an app stands in several places of the page.
pub(super) fn sheet(home: &Home) -> Html {
    html! {
        svg id="dials" width="0" height="0" aria-hidden="true" {
            @for (key, drawn) in &home.dials {
                symbol id=(dial_id(key)) viewBox="0 0 40 40" { (Html::from_already_escaped(drawn.clone())) }
            }
        }
    }
}
