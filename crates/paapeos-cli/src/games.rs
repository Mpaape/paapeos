//! `paapeos games`: the game libraries and the gaming computers (ADR 26,
//! ADR 50).

use crate::commands::Ctx;
use crate::render;
use crate::CliError;
use paapeos_client::Client;
use paapeos_core::games::GameQuery;

/// Runs `paapeos games`: the libraries, or what `query` finds in them.
pub(crate) async fn run(
    client: &Client,
    query: &GameQuery,
    ctx: &mut Ctx<'_>,
) -> Result<(), CliError> {
    if *query != GameQuery::default() {
        if ctx.json {
            let found = client.games_library(query).await?;
            return ctx.json_value(&serde_json::to_value(found).unwrap_or_default());
        }
        let screen = client.games_library_screen(query).await?;
        return ctx.lines(&render::screen(&screen));
    }
    if ctx.json {
        let view = client.games().await?;
        return ctx.json_value(&serde_json::to_value(view).unwrap_or_default());
    }
    let screen = client.games_screen().await?;
    ctx.lines(&render::screen(&screen))
}

/// Runs `paapeos games computers`.
pub(crate) async fn computers(client: &Client, ctx: &mut Ctx<'_>) -> Result<(), CliError> {
    if ctx.json {
        let view = client.gaming_computers().await?;
        return ctx.json_value(&serde_json::to_value(view).unwrap_or_default());
    }
    let screen = client.gaming_computers_screen().await?;
    ctx.lines(&render::screen(&screen))
}
