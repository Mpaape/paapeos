//! The small dials of the home (ADR 88): each is the figure of an app's first
//! screen, read for whoever opens the page, and stands for the app wherever
//! its icon does.

use super::figures;
use super::home::{Home, Item, Open, NETWORK};
use super::icons::tile;
use crate::auth::Caller;
use crate::Shared;
use maud::{html, Html};
use paapeos_core::presentation::i18n::Lang;
use paapeos_core::presentation::ui::Target;
use std::collections::BTreeMap;
use std::time::Duration;

/// How long the page waits for the small dials: an app whose screen takes
/// longer keeps its icon until the page is drawn again.
const DIALS: Duration = Duration::from_secs(1);

/// The small dials of `home`: each is the figure of an app's first screen,
/// built for `caller` as that screen is. An app without one is absent.
pub(super) async fn read(
    state: &Shared,
    caller: &Caller,
    lang: Lang,
    home: &Home,
) -> BTreeMap<String, String> {
    let asker = caller.asker();
    let texts = &state.texts_as(lang, &asker);
    let dial = |item: &Item| {
        let (key, open) = (item.key.clone(), item.open.clone());
        let item_is_network = key == NETWORK;
        async move {
            let target = match open {
                Open::Module(module) => Target::Module { module },
                Open::Network(tab) if item_is_network => Target::Network { tab },
                Open::AppScreen { app, screen } => Target::AppScreen {
                    app,
                    screen,
                    item: None,
                },
                Open::Section(id) => {
                    let screen =
                        crate::controllers::personal::section_screen(state, caller, lang, &id);
                    return Some((key, figures::dial(&Box::pin(screen).await?.1)?));
                }
                _ => return None,
            };
            let screen = crate::controllers::pages::place_screen(state, caller, texts, &target);
            Some((key, figures::dial(&Box::pin(screen).await?.1)?))
        }
    };
    let limit = DIALS.min(state.server.deadline());
    let asked = home.items.iter().map(|item| {
        let one = dial(item);
        async move { tokio::time::timeout(limit, one).await.ok().flatten() }
    });
    let drawn = futures::future::join_all(asked).await;
    drawn.into_iter().flatten().collect()
}

/// The id of an app's small dial on the page.
fn dial_id(key: &str) -> String {
    format!("dl-{}", key.replace(':', "-"))
}

/// An app's icon: its small dial, when its screen has a figure, else its own.
pub(super) fn icon(home: &Home, item: &Item) -> Html {
    if !home.dials.contains_key(&item.key) {
        return tile(&item.icon);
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
