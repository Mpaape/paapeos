//! `paapeos messages`: your own messages, one conversation, marking read
//! and replying (ADR 26). The server shows each person only their own.

use crate::args::MessagesCommand as Cli;
use crate::commands::Ctx;
use crate::render::{self, Line, Role};
use crate::text::clean;
use crate::CliError;
use paapeos_client::Client;
use paapeos_core::messages::{ReadRequest, ReplyRequest};

/// Runs `paapeos messages ...`.
pub(crate) async fn run(
    client: &Client,
    command: Option<&Cli>,
    ctx: &mut Ctx<'_>,
) -> Result<(), CliError> {
    match command {
        None => {
            if ctx.json {
                let view = client.messages().await?;
                return ctx.json_value(&serde_json::to_value(view).unwrap_or_default());
            }
            let screen = client.messages_screen().await?;
            ctx.lines(&render::screen(&screen))
        }
        Some(Cli::Show {
            inbox,
            conversation,
        }) => {
            if ctx.json {
                let thread = client.conversation(inbox, conversation).await?;
                return ctx.json_value(&serde_json::to_value(thread).unwrap_or_default());
            }
            let screen = client.conversation_screen(inbox, conversation).await?;
            ctx.lines(&render::screen(&screen))
        }
        Some(Cli::Read {
            inbox,
            conversation,
            message,
        }) => {
            client
                .mark_conversation_read(
                    inbox,
                    &ReadRequest {
                        conversation: conversation.clone(),
                        message: message.clone(),
                    },
                )
                .await?;
            if ctx.json {
                return ctx.json_value(&serde_json::json!({ "read": true }));
            }
            ctx.lines(&[Line::of(ctx.t("cli.messages.read"), Role::Good)])
        }
        Some(Cli::Reply {
            inbox,
            conversation,
            text,
            text_file,
            yes,
        }) => {
            let text = match (text, text_file) {
                (Some(text), _) => text.clone(),
                (None, Some(path)) => std::fs::read_to_string(path).map_err(|error| {
                    CliError::Usage(format!("cannot read {}: {error}", path.display()))
                })?,
                (None, None) => return Err(CliError::Usage(ctx.t("cli.messages.no_text"))),
            };
            let question = ctx.texts.fill(
                "cli.confirm.reply",
                &[("conversation", &clean(conversation))],
            );
            crate::apps::ask(ctx, *yes, question)?;
            let replied = client
                .reply_in(
                    inbox,
                    &ReplyRequest {
                        conversation: conversation.clone(),
                        text,
                    },
                )
                .await?;
            if ctx.json {
                return ctx.json_value(&serde_json::to_value(replied).unwrap_or_default());
            }
            ctx.lines(&[Line::of(ctx.t("cli.messages.sent"), Role::Good)])
        }
    }
}
