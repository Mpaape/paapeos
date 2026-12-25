//! `paapeos home`: the smart home, and an action on one device (ADR 26).

use crate::args::HomeCommand as Cli;
use crate::commands::Ctx;
use crate::render::{self, Line, Role};
use crate::text::clean;
use crate::CliError;
use paapeos_client::Client;
use paapeos_core::home::{ActionKind, HomeActionRequest};
use paapeos_core::model::AuditOutcome;

/// Runs `paapeos home ...`.
pub(crate) async fn run(
    client: &Client,
    command: Option<&Cli>,
    ctx: &mut Ctx<'_>,
) -> Result<(), CliError> {
    let Some(Cli::Act {
        device,
        action,
        value,
        yes,
    }) = command
    else {
        if ctx.json {
            let home = client.home().await?;
            return ctx.json_value(&serde_json::to_value(home).unwrap_or_default());
        }
        let screen = client.home_screen().await?;
        return ctx.lines(&render::screen_said(&screen, ctx.texts));
    };
    let action: ActionKind = serde_json::from_value(serde_json::json!(action))
        .ok()
        .filter(|action| *action != ActionKind::Unknown)
        .ok_or_else(|| CliError::Usage(ctx.t("cli.home.actions")))?;
    let mut request = HomeActionRequest {
        device: device.clone(),
        action,
        value: *value,
        confirm: false,
    };
    let mut acted = client.home_act(&request).await?;
    if acted.answer.needs_confirmation {
        let question = ctx.texts.fill(
            "cli.confirm.home",
            &[("action", action.slug()), ("device", &clean(device))],
        );
        crate::apps::ask(ctx, *yes, question)?;
        request.confirm = true;
        acted = client.home_act(&request).await?;
    }
    let event = &acted.answer.event;
    if ctx.json {
        ctx.json_value(&serde_json::to_value(&acted.answer).unwrap_or_default())?;
    } else {
        let (key, role) = match &event.outcome {
            AuditOutcome::Succeeded => ("cli.home.done", Role::Good),
            AuditOutcome::Refused(_) => ("cli.home.refused", Role::Bad),
            AuditOutcome::Failed(_) => ("cli.home.failed", Role::Bad),
            _ => ("cli.home.done", Role::Good),
        };
        ctx.lines(&[Line::of(
            format!("{}  {}", ctx.t(key), clean(&event.target)),
            role,
        )])?;
    }
    match &event.outcome {
        AuditOutcome::Refused(reason) | AuditOutcome::Failed(reason) => Err(CliError::NotDone(
            format!("{}: {}", clean(&event.target), clean(reason)),
        )),
        _ => Ok(()),
    }
}
