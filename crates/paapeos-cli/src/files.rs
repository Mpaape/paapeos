//! `paapeos files`: your folders and the ones shared with you (ADR 36):
//! list, find by name, download. The server shows each person only theirs
//! and those shared with them. What changes them is in `files_write.rs`.

use crate::args::FilesCommand as Cli;
use crate::commands::Ctx;
use crate::render::{self, Line, Role};
use crate::text::clean;
use crate::CliError;
use paapeos_client::Client;
use paapeos_core::files::RelPath;
use std::io::Write;

/// `source` or `source:path` split in two; the path is checked as the
/// server will.
pub(crate) fn place(text: &str) -> Result<(String, String), CliError> {
    let (source, path) = text.split_once(':').unwrap_or((text, ""));
    if source.is_empty() {
        return Err(CliError::Usage(
            "say which source, as paapeos files lists them: source:path".into(),
        ));
    }
    let path = path.trim_matches('/');
    RelPath::parse(path).map_err(|why| CliError::Usage(format!("{path:?}: {why}")))?;
    Ok((source.to_string(), path.to_string()))
}

/// Runs `paapeos files ...`.
pub(crate) async fn run(
    client: &Client,
    command: Option<&Cli>,
    ctx: &mut Ctx<'_>,
) -> Result<(), CliError> {
    match command {
        None | Some(Cli::Ls { place: None, .. }) => {
            if ctx.json {
                let view = client.files().await?;
                return ctx.json_value(&serde_json::to_value(view).unwrap_or_default());
            }
            let screen = client.files_screen().await?;
            ctx.lines(&render::screen(&screen))
        }
        Some(Cli::Ls {
            place: Some(text),
            offset,
        }) => {
            let (source, path) = place(text)?;
            if ctx.json {
                let folder = client.files_folder(&source, &path, *offset).await?;
                return ctx.json_value(&serde_json::to_value(folder).unwrap_or_default());
            }
            let screen = client.files_folder_screen(&source, &path, *offset).await?;
            ctx.lines(&render::screen(&screen))
        }
        Some(Cli::Find { query }) => {
            if ctx.json {
                let found = client.files_search(query).await?;
                return ctx.json_value(&serde_json::to_value(found).unwrap_or_default());
            }
            let screen = client.files_search_screen(query).await?;
            ctx.lines(&render::screen(&screen))
        }
        Some(Cli::Get {
            places,
            output,
            force,
            offset,
            length,
            zip,
        }) => {
            if *zip {
                if offset.is_some() || length.is_some() {
                    return Err(CliError::Usage(ctx.t("cli.files.zip_parts")));
                }
                let chosen: Vec<(String, String)> = places
                    .iter()
                    .map(|text| place(text.as_str()))
                    .collect::<Result<_, _>>()?;
                if output.as_deref() == Some(std::path::Path::new("-")) {
                    let mut buffered = std::io::BufWriter::new(std::io::stdout());
                    client.files_archive(&chosen, &mut buffered).await?;
                    return buffered
                        .flush()
                        .map_err(|error| CliError::Usage(error.to_string()));
                }
                let target = output
                    .clone()
                    .unwrap_or_else(|| std::path::PathBuf::from("files.zip"));
                let written = save(
                    client,
                    ctx,
                    Download::Archive(&chosen),
                    &target,
                    *force,
                    false,
                )
                .await?;
                if ctx.json {
                    return ctx.json_value(&serde_json::json!({
                        "file": target.display().to_string(),
                        "bytes": written,
                    }));
                }
                return ctx.lines(&[Line::of(
                    ctx.texts.fill(
                        "cli.files.saved",
                        &[
                            ("bytes", &written.to_string()),
                            ("file", &clean(&target.display().to_string())),
                        ],
                    ),
                    Role::Good,
                )]);
            }
            let bytes =
                (offset.is_some() || length.is_some()).then(|| (offset.unwrap_or(0), *length));
            let mut asked = Vec::with_capacity(places.len());
            for text in places {
                let (source, path) = place(text)?;
                let item = client.files_item(&source, &path).await?;
                asked.push((source, path, item.entry));
            }
            if asked.len() == 1 && !asked[0].2.is_folder() {
                let (source, path, entry) = &asked[0];
                if output.as_deref() == Some(std::path::Path::new("-")) {
                    let mut buffered = std::io::BufWriter::new(std::io::stdout());
                    download(client, source, path, bytes, &mut buffered).await?;
                    return buffered
                        .flush()
                        .map_err(|error| CliError::Usage(error.to_string()));
                }
                let name = entry.name.clone();
                let target = output.clone().unwrap_or_else(|| name.clone().into());
                // A name from a server never chooses where it is written: only
                // a plain name of this folder, unless the person said where.
                if output.is_none() && name.starts_with('.') {
                    return Err(CliError::Usage(ctx.t("cli.files.hidden_name")));
                }
                let written = save(
                    client,
                    ctx,
                    Download::File {
                        source,
                        path,
                        part: bytes,
                    },
                    &target,
                    *force,
                    false,
                )
                .await?;
                if ctx.json {
                    return ctx.json_value(&serde_json::json!({
                        "file": target.display().to_string(),
                        "bytes": written,
                    }));
                }
                return ctx.lines(&[Line::of(
                    ctx.texts.fill(
                        "cli.files.saved",
                        &[
                            ("bytes", &written.to_string()),
                            ("file", &clean(&target.display().to_string())),
                        ],
                    ),
                    Role::Good,
                )]);
            }
            if bytes.is_some() {
                return Err(CliError::Usage(ctx.t("cli.files.parts_one")));
            }
            if output.as_deref() == Some(std::path::Path::new("-")) {
                return Err(CliError::Usage(ctx.t("cli.files.many_folder")));
            }
            let base = output
                .clone()
                .unwrap_or_else(|| std::path::PathBuf::from("."));
            let mut files = Vec::new();
            let mut queue = std::collections::VecDeque::new();
            let mut seen = std::collections::BTreeSet::new();
            let mut seen_folders = std::collections::BTreeSet::new();
            for (source, path, entry) in asked {
                if entry.is_folder() {
                    queue.push_back((source, path));
                } else if seen.insert((source.clone(), entry.path.as_str().to_string())) {
                    files.push((source, entry.path.as_str().to_string()));
                }
            }
            while let Some((source, folder)) = queue.pop_front() {
                if !seen_folders.insert((source.clone(), folder.clone())) {
                    continue;
                }
                let mut from = 0;
                loop {
                    let page = client.files_folder(&source, &folder, from).await?;
                    let total = page.listing.total;
                    let got = page.listing.entries.len();
                    if got == 0 {
                        break;
                    }
                    for entry in page.listing.entries {
                        if entry.is_folder() {
                            queue.push_back((source.clone(), entry.path.as_str().to_string()));
                        } else if seen.insert((source.clone(), entry.path.as_str().to_string())) {
                            files.push((source.clone(), entry.path.as_str().to_string()));
                        }
                    }
                    from += got;
                    if from >= total {
                        break;
                    }
                }
            }
            let mut saved = Vec::new();
            for (source, path) in files {
                let relative = RelPath::parse(&path)
                    .map_err(|why| CliError::Usage(format!("{path:?}: {why}")))?;
                if output.is_none() && relative.components().any(|name| name.starts_with('.')) {
                    return Err(CliError::Usage(ctx.t("cli.files.hidden_name")));
                }
                let mut target = base.clone();
                for name in relative.components() {
                    target.push(name);
                }
                let written = save(
                    client,
                    ctx,
                    Download::File {
                        source: &source,
                        path: &path,
                        part: None,
                    },
                    &target,
                    *force,
                    true,
                )
                .await?;
                saved.push((target, written));
            }
            if ctx.json {
                let list: Vec<_> = saved
                    .iter()
                    .map(|(target, bytes)| {
                        serde_json::json!({
                            "file": target.display().to_string(),
                            "bytes": bytes,
                        })
                    })
                    .collect();
                let total: u64 = saved.iter().map(|(_, bytes)| *bytes).sum();
                return ctx.json_value(&serde_json::json!({"files": list, "bytes": total}));
            }
            let lines: Vec<Line> = saved
                .iter()
                .map(|(target, written)| {
                    Line::of(
                        ctx.texts.fill(
                            "cli.files.saved",
                            &[
                                ("bytes", &written.to_string()),
                                ("file", &clean(&target.display().to_string())),
                            ],
                        ),
                        Role::Good,
                    )
                })
                .collect();
            ctx.lines(&lines)
        }
        Some(other) => crate::files_write::run(client, other, ctx).await,
    }
}

fn cannot_write(
    ctx: &Ctx<'_>,
    target: &std::path::Path,
    error: &dyn std::fmt::Display,
) -> CliError {
    CliError::Usage(ctx.texts.fill(
        "cli.files.cannot_write",
        &[
            ("file", &target.display().to_string()),
            ("why", &error.to_string()),
        ],
    ))
}

/// What a download asks for: one file, part of it, or a zip of places.
enum Download<'a> {
    File {
        source: &'a str,
        path: &'a str,
        part: Option<(u64, Option<u64>)>,
    },
    Archive(&'a [(String, String)]),
}

/// Writes one file beside its target under a name of its own, and puts it in
/// its place only once whole: a download that fails leaves the file that was
/// there as it was, with or without `force`.
async fn save(
    client: &Client,
    ctx: &Ctx<'_>,
    what: Download<'_>,
    target: &std::path::Path,
    force: bool,
    parents: bool,
) -> Result<u64, CliError> {
    if parents {
        if let Some(parent) = target
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
        {
            std::fs::create_dir_all(parent).map_err(|error| cannot_write(ctx, target, &error))?;
        }
    }
    if !force && target.exists() {
        return Err(cannot_write(ctx, target, &"it is there already"));
    }
    let partial = partial_of(target);
    let file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&partial)
        .map_err(|error| cannot_write(ctx, target, &error))?;
    let mut writer = std::io::BufWriter::new(file);
    let downloaded = match &what {
        Download::File { source, path, part } => {
            download(client, *source, *path, *part, &mut writer).await
        }
        Download::Archive(places) => client.files_archive(places, &mut writer).await,
    };
    let flushed = std::io::Write::flush(&mut writer);
    drop(writer);
    let written = match (downloaded, flushed) {
        (Ok(written), Ok(())) => written,
        (Err(error), _) => {
            let _ = std::fs::remove_file(&partial);
            return Err(error.into());
        }
        (Ok(_), Err(error)) => {
            let _ = std::fs::remove_file(&partial);
            return Err(cannot_write(ctx, target, &error));
        }
    };
    if !force && target.exists() {
        let _ = std::fs::remove_file(&partial);
        return Err(cannot_write(ctx, target, &"it appeared while downloading"));
    }
    if let Err(error) = std::fs::rename(&partial, target) {
        let _ = std::fs::remove_file(&partial);
        return Err(cannot_write(ctx, target, &error));
    }
    Ok(written)
}

/// Downloads a file, or the `part` of it that starts at a byte and has so
/// many.
async fn download(
    client: &Client,
    source: &str,
    path: &str,
    part: Option<(u64, Option<u64>)>,
    out: &mut (dyn Write + Send),
) -> Result<u64, paapeos_client::ClientError> {
    match part {
        None => client.files_download(source, path, out).await,
        Some((offset, length)) => {
            client
                .files_download_range(source, path, offset, length, out)
                .await
        }
    }
}

/// Where a download is written before it is whole: beside `target`, so
/// that putting it in place is a rename on the same disk.
fn partial_of(target: &std::path::Path) -> std::path::PathBuf {
    let name = target
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    target.with_file_name(format!(".{name}.{}.part", std::process::id()))
}

#[cfg(test)]
mod tests {
    use super::place;

    #[test]
    fn places_are_a_source_and_a_checked_path() {
        assert_eq!(place("ana").unwrap(), ("ana".into(), String::new()));
        assert_eq!(
            place("ana:/docs/a b.txt").unwrap(),
            ("ana".into(), "docs/a b.txt".into())
        );
        assert!(place(":docs").is_err());
        assert!(place("ana:../x").is_err());
        assert!(place("ana:docs\\x").is_err());
    }
}
