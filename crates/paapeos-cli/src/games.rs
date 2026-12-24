//! `paapeos games`: the game libraries and the gaming computers (ADR 26,
//! ADR 50).

use crate::commands::Ctx;
use crate::render;
use crate::CliError;
use paapeos_client::Client;
use paapeos_core::games::GameQuery;
use paapeos_core::presentation::format;
use paapeos_core::presentation::ui::{Block, Cell, Column};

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

/// Runs `paapeos games play`.
pub(crate) async fn to_play(client: &Client, ctx: &mut Ctx<'_>) -> Result<(), CliError> {
    let view = client.games_to_play().await?;
    if ctx.json {
        return ctx.json_value(&serde_json::to_value(view).unwrap_or_default());
    }
    if view.games.is_empty() {
        let words = ctx.t("games.choice.none");
        return ctx.lines(&[render::Line::of(words, render::Role::Muted)]);
    }
    let table = Block::Table {
        title: String::new(),
        note: None,
        columns: vec![
            Column::text(ctx.t("games.col.games")),
            Column::text(String::new()),
        ],
        rows: view
            .games
            .into_iter()
            .map(|game| vec![Cell::text(game.name), Cell::text(game.text)])
            .collect(),
    };
    ctx.blocks(&[table])
}

/// Runs `paapeos games televisions`.
pub(crate) async fn televisions(client: &Client, ctx: &mut Ctx<'_>) -> Result<(), CliError> {
    let view = client.games_televisions().await?;
    if ctx.json {
        return ctx.json_value(&serde_json::to_value(view).unwrap_or_default());
    }
    if view.televisions.is_empty() {
        let words = ctx.t("games.send.no_television");
        return ctx.lines(&[render::Line::of(words, render::Role::Muted)]);
    }
    let table = Block::Table {
        title: String::new(),
        note: None,
        columns: vec![
            Column::text(ctx.t("games.col.television")),
            Column::text("television="),
            Column::text(String::new()),
        ],
        rows: view
            .televisions
            .iter()
            .map(|one| {
                let used = ctx.t("games.send.last_used");
                let at = format::timestamp(&one.last_used_at);
                vec![
                    Cell::text(one.name.clone()),
                    Cell::code(one.id.clone()),
                    Cell::text(used.replace("{when}", &at)),
                ]
            })
            .collect(),
    };
    ctx.blocks(&[table])
}
