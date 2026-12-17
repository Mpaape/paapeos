//! `paapeos games`: the game libraries (ADR 26).

use crate::commands::Ctx;
use crate::render;
use crate::CliError;
use paapeos_client::Client;

/// Runs `paapeos games`.
pub(crate) async fn run(client: &Client, ctx: &mut Ctx<'_>) -> Result<(), CliError> {
    if ctx.json {
        let view = client.games().await?;
        return ctx.json_value(&serde_json::to_value(view).unwrap_or_default());
    }
    let screen = client.games_screen().await?;
    ctx.lines(&render::screen(&screen))
}
