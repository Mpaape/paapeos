//! The screens of the app: its places and the detail a row opens (ADR 87).
//!
//! `all` lists the bookmarks, each a row that opens `one`, with adding one as
//! its main button. `by_site` says how many each site has. `one` shows a
//! bookmark, with a button that removes it and goes back to the list.

use crate::{say, Bookmark};
use paapeos_app_sdk::ui::{Block, Card, CardStyle, Cell, Column, Command, Meter, Tone};
use paapeos_app_sdk::{button, form, main_button, place, place_of, AppError, Caller, Manifest};

/// The blocks of `screen` about `item`; `None` for a screen that is not here.
pub fn blocks(
    manifest: &Manifest,
    items: &[Bookmark],
    caller: &Caller,
    screen: &str,
    item: Option<&str>,
) -> Result<Option<Vec<Block>>, AppError> {
    Ok(Some(match screen {
        "all" => all(manifest, items, caller)?,
        "by_site" => by_site(items, caller),
        "one" => one(manifest, items, caller, item)?,
        _ => return Ok(None),
    }))
}

/// What a bookmark is called in a target: its title may hold any character,
/// and an item only letters, digits, `_`, `.` and `-`.
fn name(bookmark: &Bookmark) -> String {
    format!("b{}", bookmark.id)
}

/// The host of an address, without its port.
fn site(url: &str) -> &str {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    let host = rest.split(['/', '?', '#']).next().unwrap_or(rest);
    host.split(':').next().unwrap_or(host)
}

fn none(caller: &Caller) -> Block {
    Block::Notice {
        title: String::new(),
        tone: Tone::Empty,
        text: say(
            caller,
            "No bookmarks yet.",
            "Todavía no hay marcadores.",
            "Ainda não há favoritos.",
        ),
        detail: None,
        code: None,
    }
}

fn all(manifest: &Manifest, items: &[Bookmark], caller: &Caller) -> Result<Vec<Block>, AppError> {
    let mut blocks = if items.is_empty() {
        vec![none(caller)]
    } else {
        let row = |item: &Bookmark| {
            Ok(Card {
                title: item.title.clone(),
                subtitle: Some(site(&item.url).to_string()),
                target: Some(place_of(manifest, "one", name(item))?),
                ..Card::default()
            })
        };
        vec![Block::Cards {
            title: String::new(),
            style: CardStyle::Row,
            cards: items.iter().map(row).collect::<Result<_, AppError>>()?,
        }]
    };
    let title = say(caller, "New bookmark", "Marcador nuevo", "Novo favorito");
    let add = form(manifest, "add", title, [("url", "https://")])?;
    blocks.extend(main_button(add));
    Ok(blocks)
}

/// A row for each site, the one with most bookmarks first, with its share.
fn by_site(items: &[Bookmark], caller: &Caller) -> Vec<Block> {
    if items.is_empty() {
        return vec![none(caller)];
    }
    let mut sites: Vec<(&str, u32)> = Vec::new();
    for item in items {
        let site = site(&item.url);
        match sites.iter_mut().find(|(known, _)| *known == site) {
            Some((_, count)) => *count += 1,
            None => sites.push((site, 1)),
        }
    }
    sites.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
    let every: u32 = sites.iter().map(|(_, count)| count).sum();
    vec![Block::Cards {
        title: String::new(),
        style: CardStyle::Row,
        cards: sites
            .into_iter()
            .map(|(site, count)| Card {
                title: site.to_string(),
                meters: vec![Meter {
                    label: count.to_string(),
                    percent: Some(f64::from(count) * 100.0 / f64::from(every)),
                    ..Meter::default()
                }],
                ..Card::default()
            })
            .collect(),
    }]
}

fn one(
    manifest: &Manifest,
    items: &[Bookmark],
    caller: &Caller,
    item: Option<&str>,
) -> Result<Vec<Block>, AppError> {
    let found = item.and_then(|item| items.iter().find(|one| name(one) == item));
    let Some(found) = found else {
        // Listed under the section without one, or removed since.
        return Ok(vec![Block::Notice {
            title: String::new(),
            tone: Tone::Empty,
            text: say(
                caller,
                "Choose a bookmark from the list.",
                "Elija un marcador de la lista.",
                "Escolha um favorito na lista.",
            ),
            detail: None,
            code: None,
        }]);
    };
    let mut remove = button(manifest, "remove", [("title", found.title.clone())])?;
    if let Cell::Command {
        command: Command::Call { then, .. },
        ..
    } = &mut remove
    {
        // Once it is gone there is nothing to show here.
        *then = Some(Box::new(place(manifest, "all")?));
    }
    Ok(vec![Block::Table {
        title: found.title.clone(),
        note: None,
        columns: vec![
            Column::text(say(caller, "Address", "Dirección", "Endereço")),
            Column::text(""),
        ],
        rows: vec![vec![
            Cell::link(found.url.clone(), Some(&found.url)),
            remove,
        ]],
    }])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bookmark_keeps_its_name_when_another_goes() {
        let kept = |title: &str, id| Bookmark {
            id,
            title: title.into(),
            url: String::new(),
            ..Bookmark::default()
        };
        // Two of a list written before they had a number.
        let mut items = vec![kept("a/b ? é", 0), kept("Docs", 7), kept("Maps", 0)];
        crate::number(&mut items);
        let names: Vec<String> = items.iter().map(name).collect();
        assert_eq!(names, ["b8", "b7", "b9"]);
        items.remove(0);
        items.push(kept("Wiki", 0));
        crate::number(&mut items);
        let names: Vec<String> = items.iter().map(name).collect();
        assert_eq!(names, ["b7", "b9", "b10"]);
    }

    #[test]
    fn a_site_is_the_host_of_an_address() {
        for url in [
            "https://docs.example.org/a?b#c",
            "http://docs.example.org:8080",
        ] {
            assert_eq!(site(url), "docs.example.org");
        }
    }
}
