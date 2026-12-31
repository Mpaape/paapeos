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
            place: text,
            output,
            force,
            offset,
            length,
        }) => {
            let bytes =
                (offset.is_some() || length.is_some()).then(|| (offset.unwrap_or(0), *length));
            let (source, path) = place(text)?;
            let Some(name) = RelPath::parse(&path)
                .ok()
                .and_then(|path| path.name().map(str::to_string))
            else {
                return Err(CliError::Usage(ctx.t("cli.files.which_file")));
            };
            if output.as_deref() == Some(std::path::Path::new("-")) {
                let mut buffered = std::io::BufWriter::new(std::io::stdout());
                download(client, &source, &path, bytes, &mut buffered).await?;
                return buffered
                    .flush()
                    .map_err(|error| CliError::Usage(error.to_string()));
            }
            let target = output.clone().unwrap_or_else(|| name.clone().into());
            // A name from a server never chooses where it is written: only
            // a plain name of this folder, unless the person said where.
            if output.is_none() && name.starts_with('.') {
                return Err(CliError::Usage(ctx.t("cli.files.hidden_name")));
            }
            let cannot = |error: &dyn std::fmt::Display| {
                CliError::Usage(ctx.texts.fill(
                    "cli.files.cannot_write",
                    &[
                        ("file", &target.display().to_string()),
                        ("why", &error.to_string()),
                    ],
                ))
            };
            if !*force && target.exists() {
                return Err(cannot(&"it is there already"));
            }
            // Written beside the target under a name of its own, and put in
            // its place only once whole: a download that fails leaves the
            // file that was there as it was, with or without --force.
            let part = partial_of(&target);
            let file = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&part)
                .map_err(|error| cannot(&error))?;
            let mut writer = std::io::BufWriter::new(file);
            let downloaded = download(client, &source, &path, bytes, &mut writer).await;
            let flushed = std::io::Write::flush(&mut writer);
            drop(writer);
            let written = match (downloaded, flushed) {
                (Ok(written), Ok(())) => written,
                (Err(error), _) => {
                    let _ = std::fs::remove_file(&part);
                    return Err(error.into());
                }
                (Ok(_), Err(error)) => {
                    let _ = std::fs::remove_file(&part);
                    return Err(cannot(&error));
                }
            };
            if !*force && target.exists() {
                let _ = std::fs::remove_file(&part);
                return Err(cannot(&"it appeared while downloading"));
            }
            if let Err(error) = std::fs::rename(&part, &target) {
                let _ = std::fs::remove_file(&part);
                return Err(cannot(&error));
            }
            if ctx.json {
                return ctx.json_value(&serde_json::json!({
                    "file": target.display().to_string(),
                    "bytes": written,
                }));
            }
            ctx.lines(&[Line::of(
                ctx.texts.fill(
                    "cli.files.saved",
                    &[
                        ("bytes", &written.to_string()),
                        ("file", &clean(&target.display().to_string())),
                    ],
                ),
                Role::Good,
            )])
        }
        Some(other) => crate::files_write::run(client, other, ctx).await,
    }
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
