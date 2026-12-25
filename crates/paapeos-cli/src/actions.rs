//! What `paapeos actions` does: the action catalog of the server (ADR 23).
//! Every rule is the server's: the command reads the catalog, sends what
//! was typed, and prints the operation or the error envelope.

use crate::apps::table;
use crate::args::ActionsCommand;
use crate::commands::{confirm, Ctx};
use crate::text::clean;
use crate::CliError;
use paapeos_client::{Called, Client};
use paapeos_core::api::actions::{ActionSpec, CallRequest, Operation, OperationState};
use paapeos_core::apps::exact::written;
use paapeos_core::apps::{ParamKind, FILE_MEGABYTES_MAX};
use paapeos_core::presentation::ui::Cell;
use serde_json::{Map, Value};
use std::io::IsTerminal;
use std::time::{Duration, Instant};

/// How often `--wait` asks again.
const WAIT_EVERY: Duration = Duration::from_secs(2);

/// Runs `paapeos actions`.
///
/// # Errors
///
/// Any [`CliError`]; [`CliError::NotDone`] when the operation failed, was
/// refused or ended uncertain.
pub(crate) async fn run(
    client: &Client,
    command: Option<&ActionsCommand>,
    ctx: &mut Ctx<'_>,
) -> Result<(), CliError> {
    match command {
        None | Some(ActionsCommand::List) => list(client, ctx).await,
        Some(ActionsCommand::Run {
            id,
            values,
            file,
            arguments,
            dry_run,
            idempotency_key,
            yes,
            wait,
        }) => {
            let options = RunOptions {
                files: file,
                dry_run: *dry_run,
                key: idempotency_key.as_deref(),
                yes: *yes,
                wait: *wait,
            };
            call(client, id, values, arguments.as_deref(), &options, ctx).await
        }
        Some(ActionsCommand::Operation { id, wait }) => {
            let operation = client.operation(id).await?;
            let operation = if *wait {
                settle(client, operation).await?
            } else {
                operation
            };
            show(ctx, &operation)
        }
    }
}

async fn list(client: &Client, ctx: &mut Ctx<'_>) -> Result<(), CliError> {
    let list = client.actions().await?;
    if ctx.json {
        return ctx.json_value(&crate::apps::json_of(&list));
    }
    let rows = list
        .actions
        .iter()
        .map(|spec| {
            let params = spec
                .params
                .iter()
                .map(|param| {
                    if param.required {
                        param.name.clone()
                    } else {
                        format!("[{}]", param.name)
                    }
                })
                .collect::<Vec<_>>()
                .join(" ");
            let mut description = clean(&spec.title);
            if spec.destructive {
                description = format!("{description} ({})", ctx.t("cli.destructive"));
            }
            if spec.dry_run {
                description = format!("{description} · --dry-run");
            }
            vec![
                if spec.destructive {
                    Cell::Warning {
                        text: spec.id.clone(),
                    }
                } else {
                    Cell::code(&spec.id)
                },
                Cell::text(crate::apps::json_of(&spec.role).as_str().unwrap_or("?")),
                Cell::code(params),
                Cell::text(description),
            ]
        })
        .collect();
    let headings = [
        "cli.col.action",
        "cli.col.role",
        "cli.col.params",
        "cli.col.description",
    ];
    ctx.blocks(&[table(ctx, "cli.actions", &headings, rows)])
}

pub(crate) struct RunOptions<'a> {
    /// `NAME=PATH` of each file to send first.
    pub(crate) files: &'a [String],
    pub(crate) dry_run: bool,
    pub(crate) key: Option<&'a str>,
    pub(crate) yes: bool,
    pub(crate) wait: bool,
}

/// `NAME=VALUE` read by the type the catalog gives the parameter: a whole
/// number, `true` or `false`, JSON for a structured value, text otherwise
/// (and for a name the action does not have: the server says so).
fn value_of(spec: Option<&ActionSpec>, name: &str, text: &str) -> Result<Value, String> {
    let kind = spec
        .and_then(|spec| spec.params.iter().find(|param| param.name == name))
        .map(|param| param.kind);
    match kind {
        Some(ParamKind::Integer) => text
            .parse::<i64>()
            .map(Value::from)
            .map_err(|_| format!("{name} takes a whole number")),
        Some(kind) if kind.is_exact() => exact(name, text),
        Some(ParamKind::Date) => Ok(Value::from(text.trim())),
        Some(ParamKind::Boolean) => match text {
            "true" | "yes" => Ok(Value::Bool(true)),
            "false" | "no" => Ok(Value::Bool(false)),
            _ => Err(format!("{name} takes true or false")),
        },
        Some(ParamKind::Object) => {
            serde_json::from_str(text).map_err(|error| format!("{name} takes JSON: {error}"))
        }
        _ => Ok(Value::from(text)),
    }
}

/// A number typed, as it is sent: a comma or a dot is the decimal mark.
pub(crate) fn exact(name: &str, text: &str) -> Result<Value, String> {
    written(text)
        .map(Value::from)
        .map_err(|_| format!("{name} takes a number without a thousands mark"))
}

/// The files of `--file`, each with the parameter it is for, read before
/// anything is sent.
fn files_of(files: &[String]) -> Result<Vec<(&str, Vec<u8>)>, String> {
    let most = u64::from(FILE_MEGABYTES_MAX) * 1024 * 1024;
    let read = |pair: &'_ String| {
        let (name, path) = pair
            .split_once('=')
            .ok_or_else(|| format!("{pair}: write NAME=PATH"))?;
        let size = std::fs::metadata(path).map(|file| file.len());
        match size.map_err(|error| format!("{path}: {error}"))? {
            size if size > most => Err(format!("{path} is larger than {FILE_MEGABYTES_MAX} MB")),
            _ => std::fs::read(path).map_err(|error| format!("{path}: {error}")),
        }
        .map(|bytes| (name.len(), bytes))
    };
    files
        .iter()
        .map(|pair| read(pair).map(|(end, bytes)| (&pair[..end], bytes)))
        .collect()
}

/// The arguments typed: `--arguments` first, then each `NAME=VALUE`.
fn arguments_of(
    spec: Option<&ActionSpec>,
    values: &[String],
    json: Option<&str>,
) -> Result<Map<String, Value>, String> {
    let mut arguments = match json {
        Some(text) => match serde_json::from_str::<Value>(text) {
            Ok(Value::Object(fields)) => fields,
            _ => return Err("--arguments takes a JSON object".to_string()),
        },
        None => Map::new(),
    };
    for pair in values {
        let Some((name, text)) = pair.split_once('=') else {
            return Err(format!("{pair}: write NAME=VALUE"));
        };
        arguments.insert(name.to_string(), value_of(spec, name, text)?);
    }
    Ok(arguments)
}

/// The confirmation question with each `{param}` filled.
fn question(confirm: &str, arguments: &Map<String, Value>) -> String {
    let mut text = clean(confirm);
    for (name, value) in arguments {
        let shown = match value {
            Value::String(text) => clean(text),
            other => clean(&other.to_string()),
        };
        text = text.replace(&format!("{{{name}}}"), &shown);
    }
    format!("{text} [y/N] ")
}

pub(crate) async fn call(
    client: &Client,
    id: &str,
    values: &[String],
    json: Option<&str>,
    options: &RunOptions<'_>,
    ctx: &mut Ctx<'_>,
) -> Result<(), CliError> {
    let catalog = client.actions().await?;
    let spec = catalog.actions.iter().find(|spec| spec.id == id);
    let mut arguments = arguments_of(spec, values, json).map_err(CliError::Usage)?;
    let files = files_of(options.files).map_err(CliError::Usage)?;
    if let Some(confirm_text) = spec.and_then(|spec| spec.confirm.as_deref()) {
        if !options.yes && !options.dry_run {
            if !std::io::stdin().is_terminal() {
                return Err(CliError::Usage(ctx.t("cli.actions.needs_tty")));
            }
            if !confirm(&question(confirm_text, &arguments))? {
                return Err(CliError::Cancelled(ctx.t("cli.cancelled")));
            }
        }
    }
    for (name, bytes) in files {
        let handle = client.send_file(id, name, bytes).await?;
        arguments.insert(name.to_string(), Value::from(handle));
    }
    let request = CallRequest {
        arguments,
        dry_run: options.dry_run,
    };
    match client.call_action(id, &request, options.key).await? {
        Called::DryRun(dry) => {
            if ctx.json {
                return ctx.json_value(&crate::apps::json_of(&dry));
            }
            ctx.write(&clean(&dry.reason))?;
            if let Some(plan) = &dry.plan {
                let text = serde_json::to_string_pretty(plan).unwrap_or_default();
                ctx.write(&clean(&text))?;
            }
            Ok(())
        }
        Called::Ran(answer) => {
            let operation = if options.wait {
                settle(client, answer.operation).await?
            } else {
                answer.operation
            };
            show(ctx, &operation)
        }
        _ => Ok(()),
    }
}

/// Asks for the operation until it ends, for at most 15 minutes.
async fn settle(client: &Client, operation: Operation) -> Result<Operation, CliError> {
    let started = Instant::now();
    let mut operation = operation;
    while !operation.state.is_final() && started.elapsed() < Duration::from_secs(900) {
        tokio::time::sleep(WAIT_EVERY).await;
        operation = client.operation(&operation.id.0).await?;
    }
    Ok(operation)
}

fn state_word(state: OperationState) -> String {
    crate::apps::json_of(&state)
        .as_str()
        .unwrap_or("unknown")
        .to_string()
}

fn show(ctx: &mut Ctx<'_>, operation: &Operation) -> Result<(), CliError> {
    if ctx.json {
        ctx.json_value(&crate::apps::json_of(operation))?;
    } else {
        let mut line = format!(
            "{} {}: {}",
            operation.id,
            clean(&operation.action),
            state_word(operation.state)
        );
        if let Some(detail) = &operation.detail {
            line = format!("{line} · {}", clean(detail));
        }
        ctx.write(&line)?;
    }
    match operation.state {
        OperationState::Failed | OperationState::Refused | OperationState::Uncertain => Err(
            CliError::NotDone(format!("{} {}", operation.id, state_word(operation.state))),
        ),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use paapeos_core::api::actions::{ActionParam, ActionSource};
    use paapeos_core::model::Role;

    fn spec() -> ActionSpec {
        ActionSpec {
            id: "pool_drain".into(),
            title: "Drain".into(),
            description: "d".into(),
            params: vec![
                ActionParam::new("machine", ParamKind::Integer, ""),
                ActionParam::new("drain", ParamKind::Boolean, ""),
                ActionParam::new("spec", ParamKind::Object, ""),
                ActionParam::new("weight", ParamKind::Decimal, ""),
                ActionParam::new("day", ParamKind::Date, ""),
            ],
            role: Role::Operator,
            confirm: Some("Drain {machine}?".into()),
            destructive: false,
            dry_run: false,
            follows: false,
            source: ActionSource::Native,
        }
    }

    #[test]
    fn a_file_is_read_before_anything_is_sent() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("a=b.png");
        std::fs::write(&path, b"png").unwrap();
        let pair = format!("cover={}", path.display());
        let files = [pair];
        assert_eq!(files_of(&files).unwrap(), [("cover", b"png".to_vec())]);
        assert!(files_of(&["cover".into()]).is_err());
        let gone = format!("cover={}", folder.path().join("none").display());
        assert!(files_of(&[gone]).is_err());
        let large = std::fs::File::create(folder.path().join("large")).unwrap();
        large.set_len(16 * 1024 * 1024 + 1).unwrap();
        let large = format!("cover={}", folder.path().join("large").display());
        assert!(files_of(&[large]).unwrap_err().contains("16 MB"));
    }

    #[test]
    fn typed_values_follow_the_catalog() {
        let spec = spec();
        let values = [
            "machine=3".to_string(),
            "drain=true".to_string(),
            "spec={\"a\":1}".to_string(),
            "note=x=y".to_string(),
        ];
        let arguments = arguments_of(Some(&spec), &values, None).unwrap();
        assert_eq!(arguments["machine"], 3);
        assert_eq!(arguments["drain"], true);
        assert_eq!(arguments["spec"]["a"], 1);
        assert_eq!(arguments["note"], "x=y");
        assert!(arguments_of(Some(&spec), &["machine=three".into()], None).is_err());
        let typed = |text: &str| arguments_of(Some(&spec), &[text.to_string()], None);
        for weight in ["weight=70,5", "weight=70.5", "weight= 70.5 "] {
            assert_eq!(typed(weight).unwrap()["weight"], "70.5", "{weight}");
        }
        assert!(typed("weight=1.070,5").is_err());
        assert_eq!(typed("day=2027-01-31").unwrap()["day"], "2027-01-31");
        assert!(arguments_of(Some(&spec), &["machine".into()], None).is_err());
        let merged =
            arguments_of(Some(&spec), &["machine=4".into()], Some("{\"machine\":1}")).unwrap();
        assert_eq!(merged["machine"], 4);
        assert_eq!(question("Drain {machine}?", &merged), "Drain 4? [y/N] ");
    }
}
