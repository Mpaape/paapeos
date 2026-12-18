//! `paapeos projects`: how the work on the owner's repositories is going
//! (ADR 37). Read only.

use crate::args::ProjectsCommand as Cli;
use crate::commands::Ctx;
use crate::render;
use crate::CliError;
use paapeos_client::Client;
use paapeos_core::presentation::ui::Target;

/// Runs `paapeos projects ...`.
pub(crate) async fn run(
    client: &Client,
    command: Option<&Cli>,
    ctx: &mut Ctx<'_>,
) -> Result<(), CliError> {
    match command {
        None | Some(Cli::List) => {
            if ctx.json {
                let view = client.projects().await?;
                return ctx.json_value(&serde_json::to_value(view).unwrap_or_default());
            }
            let screen = client.projects_screen().await?;
            ctx.lines(&render::screen(&screen))
        }
        Some(Cli::Show { project }) => {
            if ctx.json {
                let entry = client.project(project).await?;
                return ctx.json_value(&serde_json::to_value(entry).unwrap_or_default());
            }
            let opened = client
                .open(&Target::Project {
                    project: project.clone(),
                })
                .await?;
            ctx.lines(&render::screen(&opened.screen))
        }
    }
}
