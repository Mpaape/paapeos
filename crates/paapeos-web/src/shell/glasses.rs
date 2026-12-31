//! The glasses of the home: what plays, the machines, and the first number
//! of the apps a person uses every day. Each carries one thing that was read,
//! and leads to where it is told whole. What has nothing to say has no glass:
//! none is drawn empty and none is filled with an example.

use super::dials::{dial_id, DIALS};
use super::home::{Home, Item, Number, Open};
use super::icons::{tile_of, Icon};
use super::page::{href, opens, Tx};
use crate::auth::Caller;
use crate::Shared;
use maud::{html, Html};
use paapeos_core::api::Overview;
use paapeos_core::model::{Module, Playback};
use paapeos_core::Section;

/// The most glasses on the home.
const MOST: usize = 4;

/// What plays now, on every media server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Playing {
    /// The title.
    title: String,
    /// The device it plays on.
    place: Option<String>,
    /// How many more play.
    more: usize,
}

/// One glass.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Glass {
    /// The window it opens, by the key of its app.
    key: String,
    /// The name of that app.
    name: String,
    open: Open,
    /// What the number is of.
    label: String,
    value: String,
    /// What the value is out of, smaller beside it.
    of: String,
    note: String,
    /// The app whose small dial stands on it, by key.
    dial: Option<String>,
    icon: Icon,
}

/// Whether `one` is on: a server that does not say how it stands is believed.
fn is_on(one: &Playback) -> bool {
    one.state
        .as_deref()
        .is_none_or(|state| matches!(state, "playing" | "buffering"))
}

fn first(all: Vec<Playback>) -> Option<Playing> {
    let mut on = all.into_iter().filter(is_on);
    let one = on.next()?;
    Some(Playing {
        title: one.title,
        place: one.player.filter(|name| !name.is_empty()),
        more: on.count(),
    })
}

/// What plays now, for who is shown the media; `None` when nothing does, and
/// when nobody answered in time.
pub(super) async fn playing(state: &Shared, caller: &Caller) -> Option<Playing> {
    if !state
        .service
        .shows(Module::Media, caller.principal.as_ref())
    {
        return None;
    }
    let limit = DIALS.min(state.server.deadline());
    let media = tokio::time::timeout(limit, state.service.media())
        .await
        .ok()?;
    let all = media
        .servers
        .into_iter()
        .filter_map(|server| match server.playing {
            Section::Ready(all) => Some(all),
            _ => None,
        });
    first(all.flatten().collect())
}

/// The machines: how many answer, and what is worst among them, in the words
/// of their own screen.
fn machines(tx: &Tx<'_>, home: &Home, overview: Option<&Overview>) -> Option<Glass> {
    let Section::Ready(all) = &overview?.machines else {
        return None;
    };
    if all.is_empty() {
        return None;
    }
    let item = home
        .items
        .iter()
        .find(|item| item.open == Open::Module(Module::Infra))?;
    let up = all.iter().filter(|machine| machine.up).count();
    let told = home.numbers.get(&item.key);
    Some(Glass {
        key: item.key.clone(),
        name: item.name.clone(),
        open: item.open.clone(),
        label: tx.t("shell.kind.machine"),
        value: up.to_string(),
        of: tx.t("glass.of").replace("{all}", &all.len().to_string()),
        note: told.map_or_else(String::new, |told| told.headline.clone()),
        dial: home.dials.contains_key(&item.key).then(|| item.key.clone()),
        icon: item.icon.clone(),
    })
}

/// The first number of an app of every day.
fn number(home: &Home, item: &Item, told: &Number) -> Glass {
    Glass {
        key: item.key.clone(),
        name: item.name.clone(),
        open: item.open.clone(),
        label: item.name.clone(),
        value: told.value.clone(),
        of: String::new(),
        note: if told.label.is_empty() {
            told.headline.clone()
        } else {
            told.label.clone()
        },
        dial: home.dials.contains_key(&item.key).then(|| item.key.clone()),
        icon: item.icon.clone(),
    }
}

/// The glasses of `home`: what plays, the machines, then the apps of every
/// day that say a number, those with a figure of it first.
pub(super) fn all(
    tx: &Tx<'_>,
    home: &Home,
    overview: Option<&Overview>,
    on: Option<&Playing>,
) -> Vec<Glass> {
    let media = home
        .items
        .iter()
        .find(|item| item.open == Open::Module(Module::Media));
    let plays = on.zip(media).map(|(on, item)| Glass {
        key: item.key.clone(),
        name: item.name.clone(),
        open: item.open.clone(),
        label: tx.t("media.playing"),
        value: on.title.clone(),
        of: String::new(),
        note: [
            on.place.clone(),
            (on.more > 0).then(|| tx.count("glass.more", on.more)),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" \u{b7} "),
        dial: None,
        icon: item.icon.clone(),
    });
    let mut apps: Vec<(&Item, &Number)> = home
        .today()
        .filter_map(|item| Some((item, home.numbers.get(&item.key)?)))
        .collect();
    apps.sort_by_key(|(item, _)| !home.dials.contains_key(&item.key));
    let apps = apps
        .into_iter()
        .map(|(item, told)| number(home, item, told));
    plays
        .into_iter()
        .chain(machines(tx, home, overview))
        .chain(apps)
        .take(MOST)
        .collect()
}

/// Past this many characters a value is written smaller.
const LONG: usize = 9;

/// The glasses, as links to what they are of.
pub(super) fn draw(glasses: &[Glass]) -> Html {
    html! {
        div id="glasses" class={ "n" (glasses.len()) } {
            @for one in glasses {
                @let said = [one.value.as_str(), one.of.as_str()].join(" ");
                @let label = [one.label.as_str(), said.trim(), one.note.as_str()];
                @let label = label.into_iter().filter(|text| !text.is_empty()).collect::<Vec<_>>();
                @let (link, outside) = href(&one.open);
                a class="wdg v" href=(link) data-key=(one.key) data-open=(opens(&one.open))
                    data-name=(one.name) aria-label=(label.join(", "))
                    target=[outside.then_some("_blank")] rel=[outside.then_some("noopener noreferrer")] {
                    i class="gl" {}
                    span class="wd-l" { (one.label) }
                    b class={ "wd-v" @if one.value.chars().count() > LONG { " long" } } {
                        (one.value) @if !one.of.is_empty() { small { (one.of) } }
                    }
                    @if !one.note.is_empty() { span class="wd-n" { (one.note) } }
                    span class="wd-f" aria-hidden="true" {
                        @if let Some(key) = &one.dial {
                            svg viewBox="0 0 40 40" { use href={ "#" (dial_id(key)) } {} }
                        } @else { (tile_of(&one.icon, &one.name)) }
                    }
                }
            }
        }
    }
}

/// What plays, on the bar: it stands there while the home, which says it,
/// is not in sight.
pub(super) fn island(tx: &Tx<'_>, home: &Home, on: Option<&Playing>) -> Html {
    let media = home
        .items
        .iter()
        .find(|item| item.open == Open::Module(Module::Media));
    html! {
        @if let Some((on, item)) = on.zip(media) {
            a id="b-playing" class="isl" href=(href(&item.open).0) data-key=(item.key) data-open=(opens(&item.open))
                data-name=(item.name) aria-label=(format!("{}: {}", tx.t("media.playing"), on.title)) {
                span class="eq" aria-hidden="true" { i {} i {} i {} } span { (on.title) }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn one(title: &str, state: Option<&str>, player: &str) -> Playback {
        Playback {
            title: title.into(),
            user: None,
            player: Some(player.into()),
            state: state.map(Into::into),
        }
    }

    #[test]
    fn what_plays_is_what_is_on_now() {
        assert_eq!(first(Vec::new()), None);
        assert_eq!(first(vec![one("A film", Some("paused"), "TV")]), None);
        let on = first(vec![
            one("A film", Some("paused"), "Phone"),
            one("A series", Some("playing"), "TV"),
            one("A song", None, ""),
        ])
        .unwrap();
        assert_eq!(
            (on.title.as_str(), on.place.as_deref(), on.more),
            ("A series", Some("TV"), 1)
        );
        assert_eq!(first(vec![one("A song", None, "")]).unwrap().place, None);
    }
}
