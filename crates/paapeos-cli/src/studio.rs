//! `paapeos studio`: the Studio (ADR 29), drawn from the screens the server
//! builds, or its data with `--json`.

use crate::apps::json_of;
use crate::args::StudioCommand;
use crate::commands::Ctx;
use crate::render::{self, Line, Role};
use crate::CliError;
use paapeos_client::Client;

/// Runs `paapeos studio ...`.
pub(crate) async fn run(
    client: &Client,
    command: Option<&StudioCommand>,
    ctx: &mut Ctx<'_>,
) -> Result<(), CliError> {
    match command {
        None => {
            let screen = client.studio_screen().await?;
            if ctx.json {
                return ctx.json_value(&json_of(&screen));
            }
            ctx.lines(&render::screen(&screen))
        }
        Some(StudioCommand::Photos { search: None }) => {
            if ctx.json {
                return ctx.json_value(&json_of(&client.studio_photos().await?));
            }
            ctx.lines(&render::screen(&client.studio_photos_screen().await?))
        }
        Some(StudioCommand::Photos {
            search: Some(query),
        }) => {
            if ctx.json {
                return ctx.json_value(&json_of(&client.studio_photo_search(query).await?));
            }
            ctx.lines(&render::screen(
                &client.studio_photo_search_screen(query).await?,
            ))
        }
        Some(StudioCommand::Thumbnail { service, id, out }) => {
            let (content_type, bytes) = client.studio_photo_thumbnail(service, id).await?;
            std::fs::write(out, &bytes).map_err(|error| {
                CliError::Usage(format!("cannot write {}: {error}", out.display()))
            })?;
            ctx.lines(&[Line::of(
                format!("{} ({content_type}, {} bytes)", out.display(), bytes.len()),
                Role::Muted,
            )])
        }
    }
}
