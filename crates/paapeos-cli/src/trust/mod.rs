//! `paapeos trust`: the house's certificate authority in this machine's
//! store (ADR 33).
//!
//! The authority comes from `GET /api/v1/trust`, which is public. A machine
//! that does not know the authority yet cannot check who answers, so it asks
//! all the same, with no credential, and takes the answer for what it is:
//! unproven. Before anything is installed its fingerprint is shown to the
//! person, who compares it with what a device already in the house shows, or
//! gives it with `--fingerprint`. The signed-in session vouches for it only
//! over a connection checked without that authority: one it checked itself
//! would agree with whoever made it up.

pub mod store;

#[cfg(test)]
mod tests;

use crate::apps::{ask, json_of};
use crate::args::TrustCommand;
use crate::commands::Ctx;
use crate::render::{Line, Role};
use crate::{config, CliError};
use paapeos_client::{Client, ClientConfig, ClientError, HouseAuthority};
use paapeos_core::exposure::certs::same_fingerprint;
use serde_json::json;
use std::io::IsTerminal;
use store::{execute, Authority, Plan, Records, Runner, Store};

/// The house, before its authority is known.
pub(crate) struct House {
    /// How to reach it, with no credential and no authority given: what
    /// this checks is checked with the public ones.
    pub(crate) plain: ClientConfig,
    /// The credential to ask with whether the session agrees.
    pub(crate) token: Option<String>,
    /// The configuration file, when it names this house: it learns the
    /// authority too.
    pub(crate) config: Option<std::path::PathBuf>,
}

/// Runs `paapeos trust ...` against this machine's store.
pub(crate) async fn run(
    house: &House,
    command: &TrustCommand,
    ctx: &mut Ctx<'_>,
) -> Result<(), CliError> {
    let store = store::this_system().map_err(CliError::Usage);
    let records =
        Records::of_this_user().ok_or_else(|| CliError::Usage(ctx.t("cli.trust.no_records")))?;
    run_with(house, command, ctx, store, &records, &store::System).await
}

/// The authority the server at `plain` gives, over a connection checked if
/// it can be.
pub(crate) async fn asked(plain: &ClientConfig) -> Result<HouseAuthority, ClientError> {
    match Client::new(plain.clone())?.trust().await {
        Err(error) if error.untrusted_authority() => Client::unverified_authority(plain).await,
        answer => answer,
    }
}

/// What the signed-in session says the house's fingerprint is: `None` when
/// the caller is not signed in, reaches the server over plain `http`, or
/// over a certificate the public authorities do not know. There the answer
/// proves nothing, and the credential is not sent.
async fn session_fingerprint(house: &House) -> Result<Option<String>, CliError> {
    let Some(token) = house
        .token
        .clone()
        .filter(|_| house.plain.base().scheme() == "https")
    else {
        return Ok(None);
    };
    let client = Client::new(house.plain.clone().with_token(token))?;
    match client.security().await {
        Ok(view) => Ok(view.certificates.authority.map(|a| a.fingerprint)),
        Err(ClientError::Unauthorized(_) | ClientError::Forbidden(_)) => Ok(None),
        Err(error) if error.untrusted_authority() => Ok(None),
        Err(error) => Err(error.into()),
    }
}

/// The house's authority, checked: the certificate matches the
/// fingerprint the server gives, and the one the signed-in session gives
/// over a verified connection.
async fn authority(house: &House, ctx: &Ctx<'_>) -> Result<(Authority, bool), CliError> {
    let authority = read(&asked(&house.plain).await?, ctx)?;
    let confirmed = match session_fingerprint(house).await? {
        Some(session) if !same_fingerprint(&session, &authority.fingerprint) => {
            return Err(CliError::NotDone(ctx.t("cli.trust.mismatch")));
        }
        Some(_) => true,
        None => false,
    };
    Ok((authority, confirmed))
}

/// The certificate the server gave, when it is one and has the fingerprint
/// the server says.
fn read(given: &HouseAuthority, ctx: &Ctx<'_>) -> Result<Authority, CliError> {
    let authority = Authority::of(&given.pem)
        .ok_or_else(|| CliError::NotDone(ctx.t("cli.trust.not_a_certificate")))?;
    if !same_fingerprint(&authority.fingerprint, &given.fingerprint) {
        return Err(CliError::NotDone(ctx.t("cli.trust.mismatch")));
    }
    Ok(authority)
}

/// For a sign-in at a house this machine does not know: shows its
/// authority's fingerprint and asks the person to compare it. One they
/// compared already, with `paapeos trust install`, is not asked again.
pub(crate) async fn compare(
    plain: &ClientConfig,
    ctx: &mut Ctx<'_>,
) -> Result<Authority, CliError> {
    let authority = read(&asked(plain).await?, ctx)?;
    let known = Records::of_this_user()
        .and_then(|records| records.load().ok())
        .is_some_and(|pems| {
            pems.iter()
                .filter_map(|pem| Authority::of(pem))
                .any(|known| known.fingerprint == authority.fingerprint)
        });
    if !known {
        let lines = [
            Line::of(ctx.t("cli.trust.fingerprint"), Role::Muted),
            Line::of(authority.fingerprint.clone(), Role::Code),
            Line::of(ctx.t("cli.trust.no_session"), Role::Warn),
        ];
        // Standard output may be a program's: this is for the person.
        eprintln!("{}", ctx.paint.lines(&lines));
        if !std::io::stdin().is_terminal() {
            return Err(CliError::Usage(ctx.t("cli.login.nobody_compares")));
        }
        ask(ctx, false, ctx.t("cli.login.ask_authority"))?;
    }
    Ok(authority)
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
    house: &House,
    command: &TrustCommand,
    ctx: &mut Ctx<'_>,
    store: Result<Box<dyn Store>, CliError>,
    records: &Records,
    runner: &dyn Runner,
) -> Result<(), CliError> {
    match command {
        TrustCommand::Status => {
            let (authority, confirmed) = authority(house, ctx).await?;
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
            let (authority, confirmed) = authority(house, ctx).await?;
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
            // This program trusts the public authorities and the one its
            // file names, not the system's store: it learns it there.
            let remembered = match &house.config {
                Some(path) => {
                    let kept =
                        config::keep_authority(path, &authority.file_name(), &authority.pem)?;
                    config::update_file(path, |table| {
                        table.insert("ca_cert".into(), kept.display().to_string().into());
                    })?;
                    true
                }
                None => false,
            };
            if ctx.json {
                return ctx.json_value(&json_of(
                    &json!({ "installed": true, "fingerprint": authority.fingerprint }),
                ));
            }
            let mut lines = vec![Line::of(ctx.t("cli.trust.done_install"), Role::Good)];
            if remembered {
                lines.push(Line::of(ctx.t("cli.trust.remembered"), Role::Good));
            }
            ctx.lines(&lines)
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
