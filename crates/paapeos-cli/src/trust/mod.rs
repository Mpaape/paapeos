//! `paapeos trust`: the house's certificate authority in this machine's
//! store (ADR 33).
//!
//! The authority comes from `GET /api/v1/trust`, which is public, so
//! whoever answered it is not yet proven to be the house. Before anything
//! is installed its fingerprint is compared with the one the signed-in
//! session gives (`GET /api/v1/security`), and shown to the person, who
//! compares it with what a device they already trust shows, or gives it
//! with `--fingerprint`.

pub mod store;

#[cfg(test)]
mod tests;

use crate::apps::{ask, json_of};
use crate::args::TrustCommand;
use crate::commands::Ctx;
use crate::render::{Line, Role};
use crate::CliError;
use paapeos_client::{Client, ClientError};
use paapeos_core::exposure::certs::same_fingerprint;
use serde_json::json;
use store::{execute, Authority, Plan, Records, Runner, Store};

/// Runs `paapeos trust ...` against this machine's store.
pub(crate) async fn run(
    client: &Client,
    command: &TrustCommand,
    ctx: &mut Ctx<'_>,
) -> Result<(), CliError> {
    let store = store::this_system().map_err(CliError::Usage);
    let records =
        Records::of_this_user().ok_or_else(|| CliError::Usage(ctx.t("cli.trust.no_records")))?;
    run_with(client, command, ctx, store, &records, &store::System).await
}

/// What the signed-in session says the house's fingerprint is: `None` when
/// the caller is not signed in, or reaches the server over plain `http`,
/// where the answer proves nothing.
async fn session_fingerprint(client: &Client) -> Result<Option<String>, CliError> {
    if client.base().scheme() != "https" {
        return Ok(None);
    }
    match client.security().await {
        Ok(view) => Ok(view.certificates.authority.map(|a| a.fingerprint)),
        Err(ClientError::Unauthorized(_) | ClientError::Forbidden(_)) => Ok(None),
        Err(error) => Err(error.into()),
    }
}

/// The house's authority, checked: the certificate matches the
/// fingerprint the server gives, and the one the signed-in session gives
/// over a verified connection.
async fn authority(client: &Client, ctx: &Ctx<'_>) -> Result<(Authority, bool), CliError> {
    let given = client.trust().await?;
    let authority = Authority::of(&given.pem)
        .ok_or_else(|| CliError::NotDone(ctx.t("cli.trust.not_a_certificate")))?;
    if !same_fingerprint(&authority.fingerprint, &given.fingerprint) {
        return Err(CliError::NotDone(ctx.t("cli.trust.mismatch")));
    }
    let confirmed = match session_fingerprint(client).await? {
        Some(session) if !same_fingerprint(&session, &authority.fingerprint) => {
            return Err(CliError::NotDone(ctx.t("cli.trust.mismatch")));
        }
        Some(_) => true,
        None => false,
    };
    Ok((authority, confirmed))
}

fn steps(plan: &Plan) -> Vec<Line> {
    plan.steps
        .iter()
        .map(|step| Line::of(format!("  {step}"), Role::Code))
        .collect()
}

fn failed(ctx: &Ctx<'_>, error: &str) -> CliError {
    CliError::NotDone(ctx.texts.fill("cli.trust.failed", &[("error", error)]))
}

pub(crate) async fn run_with(
    client: &Client,
    command: &TrustCommand,
    ctx: &mut Ctx<'_>,
    store: Result<Box<dyn Store>, CliError>,
    records: &Records,
    runner: &dyn Runner,
) -> Result<(), CliError> {
    match command {
        TrustCommand::Status => {
            let (authority, confirmed) = authority(client, ctx).await?;
            let store = store?;
            let holds = store.holds(&authority, runner).map_err(CliError::Io)?;
            if ctx.json {
                return ctx.json_value(&json!({
                    "fingerprint": authority.fingerprint,
                    "store": store.name(),
                    "installed": holds,
                    "confirmed_by_session": confirmed,
                }));
            }
            ctx.lines(&[
                Line::of(ctx.t("cli.trust.fingerprint"), Role::Muted),
                Line::of(authority.fingerprint.clone(), Role::Code),
                Line::of(store.name(), Role::Muted),
                if holds {
                    Line::of(ctx.t("cli.trust.installed"), Role::Good)
                } else {
                    Line::of(ctx.t("cli.trust.not_installed"), Role::Warn)
                },
            ])
        }
        TrustCommand::Install {
            dry_run,
            fingerprint,
            yes,
        } => {
            let (authority, confirmed) = authority(client, ctx).await?;
            let store = store?;
            let plan = store.install(&authority);
            match fingerprint {
                Some(given) if !same_fingerprint(given, &authority.fingerprint) => {
                    return Err(CliError::NotDone(ctx.t("cli.trust.mismatch")));
                }
                Some(_) => {}
                None if *yes => {
                    return Err(CliError::Usage(ctx.t("cli.trust.yes_needs_fingerprint")))
                }
                None => {}
            }
            if !ctx.json {
                let mut lines = vec![
                    Line::of(ctx.t("cli.trust.fingerprint"), Role::Muted),
                    Line::of(authority.fingerprint.clone(), Role::Code),
                    Line::of(
                        ctx.t(if confirmed {
                            "cli.trust.session_agrees"
                        } else {
                            "cli.trust.no_session"
                        }),
                        if confirmed { Role::Good } else { Role::Warn },
                    ),
                    Line::blank(),
                    Line::of(store.name(), Role::Heading),
                ];
                lines.extend(steps(&plan));
                ctx.lines(&lines)?;
            }
            if *dry_run {
                return if ctx.json {
                    ctx.json_value(&json!({
                        "dry_run": true,
                        "steps": plan.steps.iter().map(ToString::to_string).collect::<Vec<_>>(),
                    }))
                } else {
                    Ok(())
                };
            }
            if fingerprint.is_none() {
                ask(ctx, false, ctx.t("cli.trust.ask_install"))?;
            }
            execute(&plan, runner).map_err(|error| failed(ctx, &error))?;
            records
                .add(&authority)
                .map_err(|error| failed(ctx, &error))?;
            if ctx.json {
                return ctx.json_value(&json_of(
                    &json!({ "installed": true, "fingerprint": authority.fingerprint }),
                ));
            }
            ctx.lines(&[Line::of(ctx.t("cli.trust.done_install"), Role::Good)])
        }
        TrustCommand::Remove { dry_run, yes } => {
            // Only what this command installed, and all of it: never
            // whatever the server answers today.
            let installed: Vec<Authority> = records
                .load()
                .map_err(|error| failed(ctx, &error))?
                .iter()
                .filter_map(|pem| Authority::of(pem))
                .collect();
            if installed.is_empty() {
                return ctx.lines(&[Line::of(ctx.t("cli.trust.none_recorded"), Role::Muted)]);
            }
            let store = store?;
            let mut lines = vec![Line::of(store.name(), Role::Heading)];
            for authority in &installed {
                lines.push(Line::of(authority.fingerprint.clone(), Role::Code));
                lines.extend(steps(&store.remove(authority)));
            }
            if !ctx.json {
                ctx.lines(&lines)?;
            }
            if *dry_run {
                return Ok(());
            }
            ask(ctx, *yes, ctx.t("cli.trust.ask_remove"))?;
            for authority in &installed {
                execute(&store.remove(authority), runner).map_err(|error| failed(ctx, &error))?;
                records
                    .forget(authority)
                    .map_err(|error| failed(ctx, &error))?;
            }
            if ctx.json {
                return ctx.json_value(&json!({
                    "removed": installed.iter().map(|a| a.fingerprint.clone()).collect::<Vec<_>>(),
                }));
            }
            ctx.lines(&[Line::of(ctx.t("cli.trust.done_remove"), Role::Good)])
        }
    }
}
