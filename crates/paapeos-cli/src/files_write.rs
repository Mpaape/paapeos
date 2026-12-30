//! `paapeos files` where it changes something (ADR 93): sending a file in
//! parts, folders, names, copies, and the trash. Each change is an action of
//! the server's catalog, which decides who may.

use crate::args::{FilesCommand as Cli, Taken};
use crate::commands::Ctx;
use crate::files::place;
use crate::render::{Line, Role};
use crate::text::clean;
use crate::CliError;
use paapeos_client::{Client, ClientError};
use paapeos_core::api::actions::{CallRequest, Operation, OperationState};
use paapeos_core::files::{CopyProgress, Placed, Trashed, Upload};
use paapeos_core::model::time::rfc3339;
use serde::de::DeserializeOwned;
use serde_json::{json, Value};
use std::io::{IsTerminal, Read, Seek, SeekFrom, Write};
use std::path::Path;
use std::time::{Duration, UNIX_EPOCH};

/// How often an operation that goes on is asked about.
const ASK_EVERY: Duration = Duration::from_secs(1);
/// The most bytes of a file sent at a time.
const PART: usize = 8 * 1024 * 1024;
/// How many times in a row a part may fail before the upload stops.
const TRIES: u32 = 8;
/// The longest wait before a part is sent again.
const REST_MAX: Duration = Duration::from_secs(15);

impl Taken {
    fn word(self) -> &'static str {
        match self {
            Taken::Refuse => "refuse",
            Taken::KeepBoth => "keep_both",
            Taken::Replace => "replace",
        }
    }
}

/// Says how far something got on the error output, when a person looks.
fn progress(text: &str, last: bool) {
    let mut out = std::io::stderr();
    if out.is_terminal() {
        let end = if last { "\n" } else { "" };
        let _ = write!(out, "\r\u{1b}[K{text}{end}").and_then(|()| out.flush());
    }
}

/// Runs an action on files and waits until it ends, saying how far a copy
/// got.
async fn act(
    client: &Client,
    id: &str,
    arguments: Value,
    ctx: &Ctx<'_>,
) -> Result<Operation, CliError> {
    let request = CallRequest {
        arguments: arguments.as_object().cloned().unwrap_or_default(),
        dry_run: false,
    };
    let paapeos_client::Called::Ran(answer) = client.call_action(id, &request, None).await? else {
        return Err(CliError::NotDone(id.to_string()));
    };
    let mut operation = answer.operation;
    let mut shown = false;
    while !operation.state.is_final() {
        if let Some(at) = operation
            .result
            .clone()
            .and_then(|result| serde_json::from_value::<CopyProgress>(result).ok())
        {
            shown = true;
            let text = ctx.texts.fill(
                "cli.files.copying",
                &[
                    ("done", &at.bytes_done.to_string()),
                    ("all", &at.bytes.to_string()),
                    ("operation", &operation.id.0),
                ],
            );
            progress(&text, false);
        }
        tokio::time::sleep(ASK_EVERY).await;
        operation = match client.operation(&operation.id.0).await {
            Ok(operation) => operation,
            Err(error) => {
                progress("", true);
                let on = ctx
                    .texts
                    .fill("cli.files.still_going", &[("operation", &operation.id.0)]);
                eprintln!("{}", clean(&on));
                return Err(error.into());
            }
        };
    }
    if shown {
        progress("", true);
    }
    match operation.state {
        OperationState::Succeeded => Ok(operation),
        _ => Err(CliError::NotDone(clean(
            operation.detail.as_deref().unwrap_or(id),
        ))),
    }
}

/// What an operation answered, as `T`.
fn answer<T: DeserializeOwned>(operation: &Operation) -> Result<T, CliError> {
    serde_json::from_value(operation.result.clone().unwrap_or_default())
        .map_err(|error| CliError::NotDone(error.to_string()))
}

/// Says where something is after a change.
fn said(ctx: &mut Ctx<'_>, operation: &Operation) -> Result<(), CliError> {
    if ctx.json {
        return ctx.json_value(&operation.result.clone().unwrap_or_default());
    }
    let placed: Placed = answer(operation)?;
    let at = clean(&format!("{}:{}", placed.service, placed.entry.path));
    let mut lines = vec![Line::of(
        ctx.texts.fill("cli.files.at", &[("place", &at)]),
        Role::Good,
    )];
    if let Some(id) = &placed.replaced {
        let text = ctx.texts.fill("cli.files.replaced", &[("id", id)]);
        lines.push(Line::of(text, Role::Muted));
    }
    if placed.left_out > 0 {
        let text = ctx
            .texts
            .fill("cli.files.left_out", &[("n", &placed.left_out.to_string())]);
        lines.push(Line::of(text, Role::Warn));
    }
    ctx.lines(&lines)
}

/// Runs the part of `paapeos files` that changes something, or reads what
/// comes with that.
pub(crate) async fn run(client: &Client, command: &Cli, ctx: &mut Ctx<'_>) -> Result<(), CliError> {
    match command {
        Cli::Put {
            file,
            to,
            if_exists,
            resume,
        } => put(client, file, to, *if_exists, *resume, ctx).await,
        Cli::Uploads { source, cancel } => uploads(client, source, cancel.as_deref(), ctx).await,
        Cli::Mkdir { place: text } => {
            let (source, path) = place(text)?;
            let arguments = json!({ "source": source, "path": path });
            let done = act(client, "files_new_folder", arguments, ctx).await?;
            said(ctx, &done)
        }
        Cli::Rename {
            place: text,
            name,
            if_exists,
        } => {
            let (source, path) = place(text)?;
            let arguments = json!({
                "source": source, "path": path, "name": name, "if_exists": if_exists.word(),
            });
            let done = act(client, "files_rename", arguments, ctx).await?;
            said(ctx, &done)
        }
        Cli::Mv {
            place: from,
            to,
            if_exists,
        }
        | Cli::Cp {
            place: from,
            to,
            if_exists,
        } => {
            let (source, path) = place(from)?;
            let (to_source, folder) = place(to)?;
            let arguments = json!({
                "source": source, "path": path, "to_source": to_source, "folder": folder,
                "if_exists": if_exists.word(),
            });
            let id = match command {
                Cli::Mv { .. } => "files_move",
                _ => "files_copy",
            };
            let done = act(client, id, arguments, ctx).await?;
            said(ctx, &done)
        }
        Cli::Stop { operation } => {
            let arguments = json!({ "operation": operation });
            act(client, "files_copy_stop", arguments, ctx).await?;
            ctx.lines(&[Line::of(ctx.t("cli.files.stopping"), Role::Good)])
        }
        Cli::Rm { place: text, yes } => {
            let (source, path) = place(text)?;
            let question = ctx
                .texts
                .fill("cli.files.confirm_trash", &[("place", &clean(text))]);
            crate::apps::ask(ctx, *yes, question)?;
            let arguments = json!({ "source": source, "path": path });
            let done = act(client, "files_trash", arguments, ctx).await?;
            if ctx.json {
                return ctx.json_value(&done.result.unwrap_or_default());
            }
            let thrown: Trashed = answer(&done)?;
            let text = ctx.texts.fill(
                "cli.files.trashed",
                &[
                    ("until", &thrown.until),
                    ("source", &clean(&thrown.service)),
                    ("id", &thrown.id),
                ],
            );
            ctx.lines(&[Line::of(text, Role::Good)])
        }
        Cli::Trash { source, offset } => trash(client, source, *offset, ctx).await,
        Cli::Restore {
            source,
            id,
            if_exists,
        } => {
            let arguments = json!({ "source": source, "id": id, "if_exists": if_exists.word() });
            let done = act(client, "files_restore", arguments, ctx).await?;
            said(ctx, &done)
        }
        Cli::Erase { source, id, yes } => {
            let question = match id {
                Some(id) => ctx.texts.fill(
                    "cli.files.confirm_erase",
                    &[("id", &clean(id)), ("source", &clean(source))],
                ),
                None => ctx
                    .texts
                    .fill("cli.files.confirm_empty", &[("source", &clean(source))]),
            };
            crate::apps::ask(ctx, *yes, question)?;
            let arguments = json!({ "source": source, "id": id });
            let done = act(client, "files_erase", arguments, ctx).await?;
            let result = done.result.unwrap_or_default();
            if ctx.json {
                return ctx.json_value(&result);
            }
            let erased = result["erased"].to_string();
            let text = ctx.texts.fill("cli.files.erased", &[("n", &erased)]);
            ctx.lines(&[Line::of(text, Role::Good)])
        }
        Cli::Recent { limit } => recent(client, *limit, ctx).await,
        Cli::Thumb {
            place: text,
            output,
            size,
        } => {
            let (source, path) = place(text)?;
            let (_, bytes) = client.files_thumb(&source, &path, *size).await?;
            let written = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(output)
                .and_then(|mut file| file.write_all(&bytes));
            let file = clean(&output.display().to_string());
            if let Err(why) = written {
                return Err(CliError::Usage(ctx.texts.fill(
                    "cli.files.cannot_write",
                    &[("file", &file), ("why", &why.to_string())],
                )));
            }
            if ctx.json {
                return ctx.json_value(&json!({ "file": file, "bytes": bytes.len() }));
            }
            let text = ctx.texts.fill(
                "cli.files.saved",
                &[("bytes", &bytes.len().to_string()), ("file", &file)],
            );
            ctx.lines(&[Line::of(text, Role::Good)])
        }
        // The reads of `files.rs`.
        Cli::Ls { .. } | Cli::Find { .. } | Cli::Get { .. } => Ok(()),
    }
}

async fn trash(
    client: &Client,
    source: &str,
    offset: usize,
    ctx: &mut Ctx<'_>,
) -> Result<(), CliError> {
    let trash = client.files_trash(source, offset).await?;
    if ctx.json {
        return ctx.json_value(&crate::apps::json_of(&trash));
    }
    if trash.total == 0 {
        return ctx.lines(&[Line::of(ctx.t("cli.files.trash_empty"), Role::Muted)]);
    }
    let mut lines: Vec<Line> = trash
        .trashed
        .iter()
        .map(|one| {
            let by = one.program.as_deref().unwrap_or(&one.by);
            let text = format!("{}  {}  {}  {}", one.id, one.at, by, one.entry.path);
            Line::of(clean(&text), Role::Plain)
        })
        .collect();
    if trash.unreadable > 0 {
        let text = ctx.texts.fill(
            "cli.files.unreadable",
            &[("n", &trash.unreadable.to_string())],
        );
        lines.push(Line::of(text, Role::Muted));
    }
    ctx.lines(&lines)
}

async fn recent(client: &Client, limit: usize, ctx: &mut Ctx<'_>) -> Result<(), CliError> {
    let recent = client.files_recent(limit).await?;
    if ctx.json {
        return ctx.json_value(&crate::apps::json_of(&recent));
    }
    let mut lines: Vec<Line> = recent
        .recent
        .iter()
        .map(|one| {
            let act = crate::apps::json_of(&one.act);
            let text = format!(
                "{}  {:<9} {}:{}",
                one.at,
                act.as_str().unwrap_or_default(),
                one.service,
                one.entry.path
            );
            Line::of(clean(&text), Role::Plain)
        })
        .collect();
    if lines.is_empty() {
        lines.push(Line::of(ctx.t("cli.files.no_recent"), Role::Muted));
    }
    for source in &recent.failed {
        let text = ctx
            .texts
            .fill("cli.files.no_answer", &[("source", &clean(source))]);
        lines.push(Line::of(text, Role::Warn));
    }
    ctx.lines(&lines)
}

async fn uploads(
    client: &Client,
    source: &str,
    cancel: Option<&str>,
    ctx: &mut Ctx<'_>,
) -> Result<(), CliError> {
    if let Some(id) = cancel {
        let arguments = json!({ "source": source, "upload": id });
        act(client, "files_upload_cancel", arguments, ctx).await?;
        return ctx.lines(&[Line::of(ctx.t("cli.files.upload_cancelled"), Role::Good)]);
    }
    let waiting = client.files_uploads(source).await?;
    if ctx.json {
        return ctx.json_value(&crate::apps::json_of(&waiting));
    }
    if waiting.uploads.is_empty() {
        return ctx.lines(&[Line::of(ctx.t("cli.files.no_uploads"), Role::Muted)]);
    }
    let lines: Vec<Line> = waiting
        .uploads
        .iter()
        .map(|one| {
            let text = ctx.texts.fill(
                "cli.files.upload_line",
                &[
                    ("id", &one.id),
                    ("received", &one.received.to_string()),
                    ("size", &one.size.to_string()),
                    ("path", &clean(one.path.as_str())),
                ],
            );
            Line::of(text, Role::Plain)
        })
        .collect();
    ctx.lines(&lines)
}

/// Where a file goes: the place as typed, or a folder and the file's name.
fn target(file: &Path, to: &str) -> Result<(String, String), CliError> {
    let (source, path) = place(to)?;
    if !path.is_empty() && !to.ends_with('/') {
        return Ok((source, path));
    }
    let name = file
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    place(&format!("{source}:{path}/{name}"))
}

/// Whether sending the part again may go better: not when the server says
/// it is not theirs to do.
fn worth_another_try(error: &ClientError) -> bool {
    !matches!(
        error,
        ClientError::Unauthorized(_) | ClientError::Forbidden(_) | ClientError::NotFound(_)
    )
}

async fn put(
    client: &Client,
    file: &Path,
    to: &str,
    taken: Taken,
    resume: bool,
    ctx: &mut Ctx<'_>,
) -> Result<(), CliError> {
    let (source, path) = target(file, to)?;
    let shown = clean(&file.display().to_string());
    let cannot = |why: &dyn std::fmt::Display| CliError::Usage(format!("{shown}: {why}"));
    let mut from = std::fs::File::open(file).map_err(|error| cannot(&error))?;
    let about = from.metadata().map_err(|error| cannot(&error))?;
    if !about.is_file() {
        return Err(CliError::Usage(
            ctx.texts.fill("cli.files.not_a_file", &[("file", &shown)]),
        ));
    }
    let size = about.len();
    let mut upload: Upload = if resume {
        let waiting = client.files_uploads(&source).await?;
        let same = |one: &Upload| one.path.as_str() == path && one.size == size;
        waiting.uploads.into_iter().rfind(same).ok_or_else(|| {
            let place = clean(&format!("{source}:{path}"));
            CliError::Usage(
                ctx.texts
                    .fill("cli.files.nothing_to_resume", &[("place", &place)]),
            )
        })?
    } else {
        let modified = about
            .modified()
            .ok()
            .and_then(|at| at.duration_since(UNIX_EPOCH).ok())
            .map(|at| rfc3339(at.as_secs()));
        let arguments = json!({
            "source": source, "path": path, "size": size, "modified": modified,
            "if_exists": taken.word(),
        });
        answer(&act(client, "files_upload_open", arguments, ctx).await?)?
    };
    let mut failed = 0;
    while upload.received < size {
        let at = [
            ("done", upload.received.to_string()),
            ("all", size.to_string()),
        ];
        let at = [("done", at[0].1.as_str()), ("all", at[1].1.as_str())];
        progress(&ctx.texts.fill("cli.files.sending", &at), false);
        let length = PART.min(upload.part_max.max(1)) as u64;
        let mut part = Vec::new();
        from.seek(SeekFrom::Start(upload.received))
            .and_then(|_| (&mut from).take(length).read_to_end(&mut part))
            .map_err(|error| cannot(&error))?;
        if part.is_empty() {
            return Err(cannot(&"it is shorter than when the upload began"));
        }
        let sent = client
            .files_upload_part(&source, &upload.id, upload.received, part)
            .await;
        let error = match sent {
            Ok(further) => {
                upload = further;
                failed = 0;
                continue;
            }
            Err(error) => error,
        };
        failed += 1;
        if failed > TRIES || !worth_another_try(&error) {
            progress("", true);
            eprintln!("{}", ctx.texts.fill("cli.files.stopped_at", &at));
            return Err(error.into());
        }
        tokio::time::sleep(Duration::from_secs(1 << failed.min(4)).min(REST_MAX)).await;
        // How far it got after all; an answer that does not come either is
        // asked for again at the next turn.
        if let Ok(now) = client.files_upload(&source, &upload.id).await {
            upload = now;
        }
    }
    progress("", true);
    let mut arguments = json!({ "source": source, "upload": upload.id });
    if taken != Taken::Refuse {
        arguments["if_exists"] = json!(taken.word());
    }
    let done = act(client, "files_upload_finish", arguments, ctx).await?;
    said(ctx, &done)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_keeps_its_name_in_a_folder() {
        let file = Path::new("some/where/photo.jpg");
        for (to, path) in [
            ("home", "photo.jpg"),
            ("home:docs/", "docs/photo.jpg"),
            ("home:docs/new.jpg", "docs/new.jpg"),
        ] {
            assert_eq!(target(file, to).unwrap(), ("home".into(), path.into()));
        }
        assert!(target(file, "home:../x").is_err());
    }
}
