//! Packaged cover art for the household's media rows.
use crate::page::{Item, Leads, Row, Shape};
use std::collections::HashMap;

#[derive(Default)]
pub(crate) struct Artwork(HashMap<String, String>);

#[derive(serde::Deserialize)]
struct Listing {
    title: String,
    #[serde(default)]
    year: String,
    #[serde(default)]
    summary: String,
}

/// Private, read-only shelves for servers that only return library counts.
/// Only a row delivered by the server can surface a matching library.
pub(crate) fn attach_libraries(data: &str, row: &mut Row) {
    if row.shape != Shape::Poster {
        return;
    }
    let Ok(mut libraries) = serde_json::from_str::<HashMap<String, Vec<Listing>>>(data) else {
        return;
    };
    for card in &mut row.items {
        if card.leads != Leads::Nowhere {
            continue;
        }
        let Some(list) = libraries
            .remove(&card.title)
            .filter(|list| !list.is_empty())
        else {
            continue;
        };
        card.leads = Leads::Group(Row {
            title: card.title.clone(),
            note: card.subtitle.clone(),
            shape: Shape::Poster,
            items: list
                .into_iter()
                .map(|item| Item {
                    title: item.title,
                    lines: [item.year, item.summary]
                        .into_iter()
                        .filter(|v| !v.is_empty())
                        .collect(),
                    ..Item::default()
                })
                .collect(),
        });
    }
}

impl Artwork {
    pub(crate) fn read(data: &str) -> Self {
        let mut files: HashMap<String, String> = serde_json::from_str(data).unwrap_or_default();
        // Only flat package files. A title never leaves the device to look up a cover.
        files.retain(|title, file| {
            !title.is_empty()
                && file.len() <= 150
                && file
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
                && matches!(
                    file.rsplit_once('.'),
                    Some((_, "jpg" | "jpeg" | "webp" | "png"))
                )
        });
        Self(files)
    }

    pub(crate) fn lookup(&self, title: &str) -> Option<(&str, &str)> {
        self.0
            .get_key_value(title)
            .or_else(|| {
                let (series, _) = title.split_once(" \u{b7} ")?;
                self.0.get_key_value(series)
            })
            .map(|(name, file)| (name.as_str(), file.as_str()))
    }

    /// Keep one tile per matching title in a table. Selecting a group
    /// reveals all original rows, including their actions, in server order.
    pub(crate) fn group(&self, row: &mut Row) {
        if row.shape != Shape::Line || self.0.is_empty() {
            return;
        }
        let mut positions = HashMap::new();
        let mut groups: Vec<(&str, Vec<Item>)> = Vec::new();
        for item in std::mem::take(&mut row.items) {
            if let Some((title, _)) = self.lookup(&item.title) {
                let index = *positions.entry(title).or_insert_with(|| {
                    groups.push((title, Vec::new()));
                    groups.len() - 1
                });
                groups[index].1.push(item);
            } else {
                groups.push(("", vec![item]));
            }
        }
        for (title, mut items) in groups {
            if items.len() == 1 {
                row.items.append(&mut items);
            } else {
                row.items.push(Item {
                    title: title.to_owned(),
                    eyebrow: Some(format!("{}  \u{203a}", items.len())),
                    leads: Leads::Group(Row {
                        title: title.to_owned(),
                        note: Some(row.title.clone()),
                        shape: Shape::Line,
                        items,
                    }),
                    ..Item::default()
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn private_shelves_fill_only_read_only_library_tiles() {
        let mut row = Row {
            title: "Libraries".into(),
            note: None,
            shape: Shape::Poster,
            items: ["Films", "Shows"]
                .into_iter()
                .map(|title| Item {
                    title: title.into(),
                    ..Item::default()
                })
                .collect(),
        };
        row.items[1].leads = Leads::Media(crate::media::Target::Catalog);
        attach_libraries(
            r#"{"Films":[{"title":"Example","year":"2026"}],"Shows":[{"title":"Series"}]}"#,
            &mut row,
        );
        let Leads::Group(group) = &row.items[0].leads else {
            panic!("missing shelf")
        };
        assert_eq!(group.items[0].lines, ["2026"]);
        assert_eq!(
            row.items[1].leads,
            Leads::Media(crate::media::Target::Catalog)
        );
    }

    #[test]
    fn cover_files_are_local_and_exact_matches_win() {
        let art = Artwork::read(
            r#"{"Show":"show.jpg","Show \u00b7 A":"a.png","Path":"../a.png","Url":"https://example.org/a.jpg","Bad":"a.svg"}"#,
        );
        assert_eq!(
            art.lookup("Show \u{b7} A"),
            Some(("Show \u{b7} A", "a.png"))
        );
        assert_eq!(art.lookup("Show \u{b7} B"), Some(("Show", "show.jpg")));
        assert_eq!(art.0.len(), 2);
        assert!(Artwork::read("{").0.is_empty());
    }

    #[test]
    fn grouping_preserves_unknown_entries_and_original_episode_actions() {
        let art = Artwork::read(r#"{"Show":"show.webp"}"#);
        let mut row = Row {
            title: "Queue".into(),
            note: None,
            shape: Shape::Line,
            items: ["Show \u{b7} A", "Unknown", "Show \u{b7} B", "Unknown"]
                .into_iter()
                .map(|title| Item {
                    title: title.into(),
                    ..Item::default()
                })
                .collect(),
        };
        row.items[2].leads = Leads::Address("https://example.org/".into());
        let before = row.items.clone();
        art.group(&mut row);
        assert_eq!(row.items.len(), 3);
        assert_eq!(row.items[1..], [before[1].clone(), before[3].clone()]);
        let Leads::Group(group) = &row.items[0].leads else {
            panic!("missing group")
        };
        assert_eq!(group.items, [before[0].clone(), before[2].clone()]);
    }
}
