//! `paapeos studio`: the Studio (ADR 29), drawn from the screens the server
//! builds, or its data with `--json`.

use crate::apps::json_of;
use crate::args::StudioCommand;
use crate::commands::Ctx;
use crate::render::{self, Line, Role};
use crate::CliError;
use paapeos_client::Client;
use paapeos_core::studio::games::BuildRequest;
use paapeos_core::studio::images::GenerateRequest;
use paapeos_core::studio::videos::{Source, VideoRequest};

/// Seconds as typed, in milliseconds.
fn milliseconds(seconds: f64) -> Result<u64, CliError> {
    if !(0.0..=1.0e9).contains(&seconds) {
        return Err(CliError::Usage(format!(
            "{seconds} is not a time in seconds"
        )));
    }
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    Ok((seconds * 1000.0).round() as u64)
}

fn write(out: &std::path::Path, bytes: &[u8]) -> Result<(), CliError> {
    std::fs::write(out, bytes)
        .map_err(|error| CliError::Usage(format!("cannot write {}: {error}", out.display())))
}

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
            ctx.lines(&render::screen(&screen))?;
            ctx.lines(&[Line::of(
                "paapeos studio photos · images · videos · games".to_string(),
                Role::Muted,
            )])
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
        Some(StudioCommand::Images) => {
            if ctx.json {
                return ctx.json_value(&json_of(&client.studio_images().await?));
            }
            ctx.lines(&render::screen(&client.studio_images_screen().await?))
        }
        Some(StudioCommand::Generate {
            workflow,
            prompt,
            negative,
            seed,
            width,
            height,
            steps,
            model,
        }) => {
            let request = GenerateRequest {
                workflow: workflow.clone(),
                prompt: prompt.clone(),
                negative: negative.clone(),
                seed: *seed,
                width: *width,
                height: *height,
                steps: *steps,
                model: model.clone(),
            };
            let generated = client.studio_generate(&request).await?;
            if ctx.json {
                return ctx.json_value(&json_of(&generated));
            }
            ctx.lines(&[Line::of(
                format!(
                    "{} {} — paapeos studio image {} {}",
                    generated.service, generated.job, generated.service, generated.job
                ),
                Role::Muted,
            )])
        }
        Some(StudioCommand::Image {
            service,
            job,
            index,
            out,
        }) => {
            let Some(out) = out else {
                let job = client.studio_image_job(service, job).await?;
                if ctx.json {
                    return ctx.json_value(&json_of(&job));
                }
                let mut line = format!("{} {}", job.id, job.state.slug());
                if let Some(position) = job.position {
                    line.push_str(&format!(" #{position}"));
                }
                line.push_str(&format!(" · {} image(s)", job.images));
                if let Some(error) = &job.error {
                    line.push_str(&format!(" · {}", crate::text::clean(error)));
                }
                return ctx.lines(&[Line::of(line, Role::Muted)]);
            };
            let (content_type, bytes) = client.studio_image(service, job, *index).await?;
            write(out, &bytes)?;
            ctx.lines(&[Line::of(
                format!("{} ({content_type}, {} bytes)", out.display(), bytes.len()),
                Role::Muted,
            )])
        }
        Some(StudioCommand::Videos) => {
            if ctx.json {
                return ctx.json_value(&json_of(&client.studio_videos().await?));
            }
            ctx.lines(&render::screen(&client.studio_videos_screen().await?))
        }
        Some(StudioCommand::Video {
            preset,
            bundle,
            file,
            start,
            end,
            at,
        }) => {
            let request = VideoRequest {
                preset: preset.clone(),
                source: Source {
                    bundle: bundle.clone(),
                    file: file.clone(),
                },
                start_ms: start.map(milliseconds).transpose()?,
                end_ms: end.map(milliseconds).transpose()?,
                at_ms: at.map(milliseconds).transpose()?,
            };
            let submitted = client.studio_video(&request).await?;
            if ctx.json {
                return ctx.json_value(&json_of(&submitted));
            }
            let id = submitted.task.id;
            ctx.lines(&[Line::of(
                format!(
                    "#{id} {} — paapeos tasks logs {id} --follow · paapeos tasks artifacts {id}",
                    submitted.task.state.slug()
                ),
                Role::Muted,
            )])
        }
        Some(StudioCommand::Games) => {
            if ctx.json {
                return ctx.json_value(&json_of(&client.studio_games().await?));
            }
            ctx.lines(&render::screen(&client.studio_games_screen().await?))
        }
        Some(StudioCommand::Build {
            project,
            export,
            commit,
        }) => {
            let request = BuildRequest {
                export: export.clone(),
                commit: commit.clone(),
            };
            let submitted = client.studio_build(project, &request).await?;
            if ctx.json {
                return ctx.json_value(&json_of(&submitted));
            }
            let id = submitted.task.id;
            ctx.lines(&[Line::of(
                format!(
                    "#{id} {} — paapeos tasks logs {id} --follow · paapeos tasks artifacts {id}",
                    submitted.task.state.slug()
                ),
                Role::Muted,
            )])
        }
        Some(StudioCommand::Thumbnail { service, id, out }) => {
            let (content_type, bytes) = client.studio_photo_thumbnail(service, id).await?;
            write(out, &bytes)?;
            ctx.lines(&[Line::of(
                format!("{} ({content_type}, {} bytes)", out.display(), bytes.len()),
                Role::Muted,
            )])
        }
    }
}
