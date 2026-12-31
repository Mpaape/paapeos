//! `paapeos packages`: the repositories of images and packages (ADR 91).

use crate::args::PackagesCommand as Cli;
use crate::commands::Ctx;
use crate::render;
use crate::CliError;
use paapeos_client::Client;
use paapeos_core::presentation::ui::Target;

/// Runs `paapeos packages ...`.
pub(crate) async fn run(
    client: &Client,
    command: Option<&Cli>,
    ctx: &mut Ctx<'_>,
) -> Result<(), CliError> {
    let target = match command {
        None | Some(Cli::List) => {
            if ctx.json {
                let view = client.packages().await?;
                return ctx.json_value(&serde_json::to_value(view).unwrap_or_default());
            }
            let screen = client.packages_screen().await?;
            return ctx.lines(&render::screen(&screen));
        }
        Some(Cli::Show {
            repository,
            package,
        }) => {
            if ctx.json {
                let held = client.package_repository(repository).await?;
                return ctx.json_value(&serde_json::to_value(held).unwrap_or_default());
            }
            Target::Packages {
                repository: Some(repository.clone()),
                package: package.clone(),
            }
        }
        Some(Cli::Use {
            repository,
            package,
        }) => Target::PackageWays {
            repository: repository.clone(),
            package: package.clone(),
        },
    };
    let opened = client.open(&target).await?;
    if ctx.json {
        return ctx.json_value(&serde_json::to_value(opened.screen).unwrap_or_default());
    }
    ctx.lines(&render::screen(&opened.screen))
}
