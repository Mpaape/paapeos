//! Files as screens (ADR 36): the reader's roots, one folder a page at a
//! time, and one file with opening and downloading it. Little per line: a
//! name, an icon and a date; size and type when a file is opened. There is
//! no button that writes.
//!
//! Built only for whoever the use case gave the data to. Every name is
//! drawn through [`display_name`], so a name with a line break cannot break
//! a line of a table or a terminal.

use super::Texts;
use paapeos_core::files::{
    display_name, Entry, FileSearch, FilesView, Folder, Item, MediaKind, RelPath,
};
use paapeos_core::model::Module;
use paapeos_core::presentation::ui::{
    Block, Card, CardStyle, Cell, Column, Command, Field, FieldKind, Screen, Status, Target, Tone,
};
use paapeos_core::Section;

/// What to add to the configuration for a folder; `person` is the name of
/// whoever reads it.
#[must_use]
pub fn files_hint(person: &str) -> String {
    format!(
        "[[services]]\nid = \"files-{slug}\"\nadapter = \"folder\"\n[services.options]\npath = \"/srv/files/{slug}\"\nperson = \"{person}\"",
        slug = person
            .chars()
            .filter(|c| c.is_ascii_alphanumeric())
            .collect::<String>()
            .to_ascii_lowercase(),
        person = person.escape_default(),
    )
}

/// The address the server serves a file's content at, inline or as a
/// download: the one route of the public API a screen names, since a
/// browser opens content by its address (ADR 36).
#[must_use]
pub fn content_url(service: &str, path: &RelPath, download: bool) -> String {
    let mut url = format!(
        "/api/v1/files/{service}/content?path={}",
        query_value(path.as_str())
    );
    if download {
        url.push_str("&download=1");
    }
    url
}

/// `text` percent-encoded for a value of a query or one part of a path.
pub(super) fn query_value(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(char::from(byte));
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// A small picture of what an entry is.
fn icon(media: MediaKind) -> &'static str {
    match media {
        MediaKind::Folder => "📁",
        MediaKind::Image => "🖼",
        MediaKind::Video => "🎬",
        MediaKind::Audio => "🎵",
        MediaKind::Pdf => "📕",
        MediaKind::Text => "📝",
        _ => "📄",
    }
}

/// When an entry changed, as a date and a time (UTC).
fn when(modified: Option<&str>) -> Cell {
    match modified {
        Some(at) if at.len() >= 16 => Cell::text(format!("{} {}", &at[..10], &at[11..16])),
        Some(at) => Cell::text(at),
        None => Cell::Empty,
    }
}

/// A size for people: bytes, KB, MB, GB (powers of 1000).
#[must_use]
pub fn size_text(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1000.0 && unit < UNITS.len() - 1 {
        value /= 1000.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

/// Where an entry leads.
fn target(service: &str, entry: &Entry) -> Target {
    if entry.is_folder() {
        Target::Folder {
            source: service.to_string(),
            path: entry.path.clone(),
            offset: None,
        }
    } else {
        Target::File {
            source: service.to_string(),
            path: entry.path.clone(),
        }
    }
}

/// A row of a folder or of a search: the name with its icon, and when it
/// changed.
fn row(service: &str, entry: &Entry, label: String) -> Vec<Cell> {
    vec![
        Cell::Open {
            text: format!("{} {label}", icon(entry.media)),
            target: target(service, entry),
        },
        when(entry.modified.as_deref()),
    ]
}

/// The search by name, over every source of the reader or over `source`.
fn search_form(tx: &Texts, q: &str, source: Option<&str>) -> Block {
    let mut field = Field::new("q", tx.t("files.search_label"), FieldKind::Text);
    field.value = q.to_string();
    // A search for nothing is refused.
    field.required = true;
    Block::Form {
        title: String::new(),
        note: None,
        command: Command::Open {
            target: Box::new(Target::FileSearch {
                q: String::new(),
                source: source.map(str::to_string),
            }),
        },
        fields: vec![field],
        submit: tx.t("files.search"),
        error: None,
    }
}

/// The reader's roots, without the screen around them: for the section
/// they are placed in.
#[must_use]
pub fn files_blocks(tx: &Texts, view: &FilesView) -> Vec<Block> {
    let title = tx.t("files.title");
    let Some(person) = &view.person else {
        return vec![Block::Notice {
            title,
            tone: Tone::NotConfigured,
            text: tx.t("files.sign_in"),
            detail: None,
            code: None,
        }];
    };
    if view.roots.is_empty() {
        // Whoever runs the lab sees what to add; anyone else that nothing
        // is shared with them yet: never somebody else's folder.
        if tx.caller.is_none_or(|caller| caller.role.may_act()) {
            return vec![tx.not_configured(title, files_hint(person))];
        }
        return vec![Block::Notice {
            title,
            tone: Tone::Empty,
            text: tx.t("files.none_yours"),
            detail: Some(tx.t("files.none_yours_hint")),
            code: None,
        }];
    }
    let cards = view
        .roots
        .iter()
        .map(|root| {
            let (status, footer) = match &root.top {
                Section::Ready(_) => (None, None),
                Section::Failed(failure) => (
                    Some(Status {
                        health: paapeos_core::model::Health::Down,
                        label: tx.t("files.no_answer"),
                    }),
                    Some(failure.message.clone()),
                ),
                Section::NotConfigured => (None, None),
            };
            Card {
                title: format!("{} {}", icon(MediaKind::Folder), root.name),
                eyebrow: Some(tx.t(if root.shared {
                    "files.shared"
                } else {
                    "files.yours"
                })),
                status,
                footer,
                target: Some(Target::Folder {
                    source: root.service.clone(),
                    path: RelPath::root(),
                    offset: None,
                }),
                ..Card::default()
            }
        })
        .collect();
    vec![
        search_form(tx, "", None),
        Block::Cards {
            title,
            style: CardStyle::Poster,
            cards,
        },
    ]
}

/// The reader's roots as a screen (`GET /api/v1/files/ui`).
#[must_use]
pub fn files(tx: &Texts, view: &FilesView) -> Screen {
    Screen {
        module: Module::Apps,
        title: tx.t("files.title"),
        blocks: files_blocks(tx, view),
    }
}

/// Where a folder is, for its title: the source, then each name.
fn place(source: &str, path: &RelPath) -> String {
    let mut parts = vec![source.to_string()];
    parts.extend(path.components().map(display_name));
    parts.join(" / ")
}

/// One folder as a place: its entries, a page at a time, and the way back
/// up.
#[must_use]
pub fn folder(tx: &Texts, folder: &Folder) -> Screen {
    let title = place(&folder.name, &folder.path);
    let mut rows = Vec::new();
    if let Some(parent) = folder.path.parent() {
        rows.push(vec![
            Cell::Open {
                text: format!("↑ {}", tx.t("files.up")),
                target: Target::Folder {
                    source: folder.service.clone(),
                    path: parent,
                    offset: None,
                },
            },
            Cell::Empty,
        ]);
    }
    for entry in &folder.listing.entries {
        rows.push(row(&folder.service, entry, display_name(&entry.name)));
    }
    let page = |offset: usize, key: &str| {
        vec![
            Cell::Open {
                text: tx.t(key),
                target: Target::Folder {
                    source: folder.service.clone(),
                    path: folder.path.clone(),
                    offset: (offset > 0).then_some(offset),
                },
            },
            Cell::Empty,
        ]
    };
    if folder.offset > 0 {
        let back = folder
            .offset
            .saturating_sub(paapeos_core::files::PAGE_DEFAULT);
        rows.push(page(back, "files.previous"));
    }
    if let Some(next) = folder.next() {
        rows.push(page(next, "files.next"));
    }
    let mut blocks = vec![search_form(tx, "", Some(&folder.service))];
    if folder.listing.entries.is_empty() && folder.offset == 0 {
        blocks.push(Block::Table {
            title: String::new(),
            note: None,
            columns: vec![
                Column::text(tx.t("files.col.name")),
                Column::text(tx.t("files.col.changed")),
            ],
            rows,
        });
        blocks.push(tx.empty(tx.t("files.empty")));
    } else {
        let mut note = tx
            .t("files.count")
            .replace("{count}", &folder.listing.total.to_string());
        if folder.listing.truncated {
            note.push(' ');
            note.push_str(&tx.t("files.truncated"));
        }
        blocks.push(Block::Table {
            title: String::new(),
            note: Some(note),
            columns: vec![
                Column::text(tx.t("files.col.name")),
                Column::text(tx.t("files.col.changed")),
            ],
            rows,
        });
    }
    Screen {
        module: Module::Apps,
        title,
        blocks,
    }
}

/// One file as a place: what it is, and opening or downloading it. A type
/// a browser may not show is only offered as a download.
#[must_use]
pub fn file(tx: &Texts, item: &Item) -> Screen {
    let entry = &item.entry;
    let content = item.content.as_ref();
    let kind = content.map_or(entry.media, |content| content.kind);
    let mut rows = vec![vec![
        Cell::text(tx.t("files.kind")),
        Cell::text(tx.t(&format!("files.kind.{}", kind.slug()))),
    ]];
    if let Some(size) = entry.size {
        rows.push(vec![
            Cell::text(tx.t("files.size")),
            Cell::text(size_text(size)),
        ]);
    }
    rows.push(vec![
        Cell::text(tx.t("files.col.changed")),
        when(entry.modified.as_deref()),
    ]);
    let mut open = Vec::new();
    if content.is_some_and(|content| content.inline) {
        open.push(Cell::Link {
            text: tx.t("files.open"),
            url: content_url(&item.service, &entry.path, false),
        });
    }
    open.push(Cell::Link {
        text: tx.t("files.download"),
        url: content_url(&item.service, &entry.path, true),
    });
    for link in open {
        rows.push(vec![Cell::Empty, link]);
    }
    if let Some(parent) = entry.path.parent() {
        rows.push(vec![
            Cell::Empty,
            Cell::Open {
                text: format!("↑ {}", tx.t("files.up")),
                target: Target::Folder {
                    source: item.service.clone(),
                    path: parent,
                    offset: None,
                },
            },
        ]);
    }
    let blocks = vec![Block::Table {
        title: format!("{} {}", icon(kind), display_name(&entry.name)),
        note: content
            .filter(|content| !content.inline)
            .map(|_| tx.t("files.download_only")),
        columns: vec![Column::text(String::new()), Column::text(String::new())],
        rows,
    }];
    Screen {
        module: Module::Apps,
        title: place(&item.source, &entry.path),
        blocks,
    }
}

/// What a search found, as a screen (`GET /api/v1/files/search?view=ui`).
#[must_use]
pub fn search(tx: &Texts, found: &FileSearch, source: Option<&str>) -> Screen {
    let title = tx.t("files.search_title").replace("{query}", &found.query);
    let mut blocks = vec![search_form(tx, &found.query, source)];
    if found.found.is_empty() {
        blocks.push(tx.empty(title.clone()));
    } else {
        blocks.push(Block::Table {
            title: String::new(),
            note: (!found.complete).then(|| tx.t("files.search_incomplete")),
            columns: vec![
                Column::text(tx.t("files.col.name")),
                Column::text(tx.t("files.col.changed")),
            ],
            rows: found
                .found
                .iter()
                .map(|hit| {
                    let label = format!(
                        "{}: {}",
                        hit.service,
                        place("", &hit.entry.path).trim_start_matches(" / ")
                    );
                    row(&hit.service, &hit.entry, label)
                })
                .collect(),
        });
    }
    if !found.failed.is_empty() {
        blocks.push(Block::Notice {
            title: String::new(),
            tone: Tone::Failed,
            text: tx.t("files.no_answer"),
            detail: Some(found.failed.join(", ")),
            code: None,
        });
    }
    Screen {
        module: Module::Apps,
        title,
        blocks,
    }
}

#[cfg(test)]
mod tests;
