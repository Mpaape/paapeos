//! In which order a folder is read, and what of it: decided over the whole
//! folder before a page is cut, so that the first page of the largest files
//! holds the largest of all, not the largest of the first hundred names.

use super::{Entry, Listing, MediaKind, LIST_MAX};
use crate::plain::plain;
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;

/// What the entries of a folder are put in order by. Folders always come
/// first, and those of equal value by name.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SortBy {
    /// The name, whatever its case and its accents, its numbers as numbers:
    /// `photo 2` before `photo 10`.
    #[default]
    Name,
    /// When it last changed.
    Modified,
    /// How large a file is; folders keep the order of their names.
    Size,
    /// What it is, then the end of its name.
    Kind,
}

/// What a folder shows when not everything in it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Only {
    /// The folders.
    Folders,
    /// The pictures.
    Pictures,
    /// The videos.
    Videos,
    /// The sound.
    Sound,
    /// PDF, text, and what an office program writes.
    Documents,
}

/// The ends of the names that office programs write; a PDF and a text are
/// documents by their [`MediaKind`].
const OFFICE: [&str; 13] = [
    "doc", "docx", "odt", "rtf", "xls", "xlsx", "ods", "ppt", "pptx", "odp", "epub", "pages",
    "numbers",
];

fn ending(name: &str) -> String {
    std::path::Path::new(name)
        .extension()
        .and_then(|end| end.to_str())
        .unwrap_or_default()
        .to_lowercase()
}

impl Only {
    /// Whether `entry` is one of them.
    #[must_use]
    pub fn admits(self, entry: &Entry) -> bool {
        match self {
            Only::Folders => entry.is_folder(),
            Only::Pictures => entry.media == MediaKind::Image,
            Only::Videos => entry.media == MediaKind::Video,
            Only::Sound => entry.media == MediaKind::Audio,
            Only::Documents => {
                matches!(entry.media, MediaKind::Pdf | MediaKind::Text)
                    || (!entry.is_folder() && OFFICE.contains(&ending(&entry.name).as_str()))
            }
        }
    }
}

/// Which page of a folder is asked for, in which order, and of what.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct View {
    /// The first entry of the page, counted from 0.
    pub offset: usize,
    /// The most entries of the page.
    pub limit: usize,
    /// What they are put in order by.
    pub sort: SortBy,
    /// From the last to the first; folders come first all the same.
    pub descending: bool,
    /// What is shown; everything when `None`.
    pub only: Option<Only>,
}

impl View {
    /// The page from `offset` of at most `limit` entries, by name.
    #[must_use]
    pub fn page(offset: usize, limit: usize) -> View {
        View {
            offset,
            limit,
            ..View::default()
        }
    }

    /// The whole of a folder, as far as an adapter reads it: for what walks
    /// it, since every page is cut from a new reading of the folder.
    #[must_use]
    pub fn whole() -> View {
        View::page(0, LIST_MAX)
    }

    /// Which of two entries is first, each with its name made [`plain`].
    fn compare(&self, (plain_a, a): &(String, Entry), (plain_b, b): &(String, Entry)) -> Ordering {
        let by = match self.sort {
            SortBy::Name => Ordering::Equal,
            // RFC 3339 in UTC, which is in order as text.
            SortBy::Modified => a.modified.cmp(&b.modified),
            SortBy::Size => a.size.cmp(&b.size),
            SortBy::Kind => a
                .media
                .slug()
                .cmp(b.media.slug())
                .then_with(|| ending(&a.name).cmp(&ending(&b.name))),
        };
        let named =
            || alphanumeric_sort::compare_str(plain_a, plain_b).then_with(|| a.name.cmp(&b.name));
        let turned = |order: Ordering| {
            if self.descending {
                order.reverse()
            } else {
                order
            }
        };
        let own = if self.sort == SortBy::Name {
            turned(named())
        } else {
            turned(by).then_with(named)
        };
        b.is_folder().cmp(&a.is_folder()).then(own)
    }
}

impl Listing {
    /// The page `view` asks for of all the `entries` of a folder, so that
    /// pages are stable whatever order a source lists in. The folder paapeOS
    /// keeps for itself ([`OWN_FOLDER`](super::OWN_FOLDER)) is never among
    /// them. `total` counts what the view shows. No more than [`LIST_MAX`]
    /// come at once.
    ///
    /// ```
    /// use paapeos_core::files::{Entry, Listing, Only, RelPath, SortBy, View};
    ///
    /// let file = |n: &str, size| Entry::file(RelPath::parse(n).unwrap(), size, None);
    /// let entries = vec![file("a.jpg", 1), file("b.txt", 3), file("c.jpg", 2)];
    /// let largest = View { sort: SortBy::Size, descending: true, ..View::page(0, 10) };
    /// let page = Listing::view(entries.clone(), &largest, false);
    /// assert_eq!(page.entries[0].name, "b.txt");
    /// let pictures = View { only: Some(Only::Pictures), ..View::page(0, 10) };
    /// assert_eq!(Listing::view(entries, &pictures, false).total, 2);
    /// ```
    #[must_use]
    pub fn view(entries: Vec<Entry>, view: &View, truncated: bool) -> Listing {
        let mut entries: Vec<(String, Entry)> = entries
            .into_iter()
            .filter(|entry| {
                !super::is_own(&entry.name) && view.only.is_none_or(|only| only.admits(entry))
            })
            .map(|entry| (plain(&entry.name), entry))
            .collect();
        entries.sort_by(|a, b| view.compare(a, b));
        let total = entries.len();
        Listing {
            entries: entries
                .into_iter()
                .skip(view.offset)
                .take(view.limit.min(LIST_MAX))
                .map(|(_, entry)| entry)
                .collect(),
            total,
            truncated,
            left_out: 0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::files::RelPath;

    fn names(view: View) -> Vec<String> {
        let file = |n: &str, size, at: &str| {
            Entry::file(RelPath::parse(n).unwrap(), size, Some(at.to_string()))
        };
        let folder =
            |n: &str, at: &str| Entry::folder(RelPath::parse(n).unwrap(), Some(at.to_string()));
        let all = vec![
            file("b.mp4", 900, "2026-01-02T00:00:00Z"),
            folder("old", "2020-01-01T00:00:00Z"),
            file("A.txt", 5, "2026-03-01T00:00:00Z"),
            folder("new", "2026-01-01T00:00:00Z"),
            file("sheet.xlsx", 40, "2025-01-01T00:00:00Z"),
            file("c.jpg", 40, "2026-02-01T00:00:00Z"),
        ];
        let page = Listing::view(all, &view, false);
        page.entries.into_iter().map(|entry| entry.name).collect()
    }

    #[test]
    fn each_order_keeps_the_folders_first() {
        let by = |sort, descending| {
            names(View {
                sort,
                descending,
                ..View::page(0, 10)
            })
        };
        assert_eq!(
            by(SortBy::Name, true),
            ["old", "new", "sheet.xlsx", "c.jpg", "b.mp4", "A.txt"]
        );
        assert_eq!(
            by(SortBy::Modified, true),
            ["new", "old", "A.txt", "c.jpg", "b.mp4", "sheet.xlsx"]
        );
        // Of equal size, by name; folders have none.
        assert_eq!(
            by(SortBy::Size, true),
            ["new", "old", "b.mp4", "c.jpg", "sheet.xlsx", "A.txt"]
        );
        assert_eq!(
            by(SortBy::Kind, false),
            ["new", "old", "c.jpg", "sheet.xlsx", "A.txt", "b.mp4"]
        );
    }

    #[test]
    fn names_are_in_the_order_people_put_them_in() {
        let sorted = |names: &[&str]| -> Vec<String> {
            let entries = names
                .iter()
                .map(|name| Entry::file(RelPath::parse(name).unwrap(), 1, None))
                .collect();
            let page = Listing::view(entries, &View::whole(), false);
            page.entries.into_iter().map(|entry| entry.name).collect()
        };
        assert_eq!(
            sorted(&[
                "foto 10",
                "zebra",
                "Foto 2",
                "\u{c1}gua",
                "a\u{301}baco",
                "foto 1",
                "Ave"
            ]),
            [
                "a\u{301}baco",
                "\u{c1}gua",
                "Ave",
                "foto 1",
                "Foto 2",
                "foto 10",
                "zebra"
            ]
        );
        // One order whatever the names: sorting refuses one that is not.
        let hard = [
            "1",
            "01",
            "001",
            "1a",
            "01a",
            "1-1",
            "1\u{7ae0}",
            "1-\u{7ae0}",
            "a1",
            "a01",
            "a1b",
            "a",
            "A",
            "\u{e1}",
            "a\u{301}",
            "12",
            "\u{7ae0}1",
            "0",
            "00",
            "",
            "1.",
            "1 ",
            "-1",
            "\u{ff11}",
        ];
        let compare = |a: &str, b: &str| {
            let pair = |name: &str| {
                let entry = Entry {
                    name: name.into(),
                    ..Entry::file(RelPath::root(), 1, None)
                };
                (plain(name), entry)
            };
            View::whole().compare(&pair(a), &pair(b))
        };
        for a in hard {
            for b in hard {
                assert_eq!(compare(a, b), compare(b, a).reverse(), "{a:?} {b:?}");
                assert_eq!(compare(a, b) == Ordering::Equal, a == b, "{a:?} {b:?}");
                for c in hard {
                    if compare(a, b).is_lt() && compare(b, c).is_lt() {
                        assert!(compare(a, c).is_lt(), "{a:?} {b:?} {c:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn a_filter_is_over_the_whole_folder() {
        let only = |only| {
            names(View {
                only: Some(only),
                ..View::page(0, 10)
            })
        };
        assert_eq!(only(Only::Folders), ["new", "old"]);
        assert_eq!(only(Only::Documents), ["A.txt", "sheet.xlsx"]);
        assert_eq!(only(Only::Pictures), ["c.jpg"]);
        assert_eq!(only(Only::Videos), ["b.mp4"]);
        assert!(only(Only::Sound).is_empty());
    }
}
