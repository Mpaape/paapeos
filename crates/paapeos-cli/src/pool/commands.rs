//! What `paapeos pool` and `paapeos tasks` do. Every rule is the server's:
//! these commands send what was typed, after checking it the way the server
//! will, and print the answer.

use super::pack::Packed;
use super::parse::{shell_word, task_name, LabelChange};
use super::{load_task, read_output, view};
use crate::args::{
    BundleCommand, PoolCommand, PriorityArg, RetryArg, RunArgs, RunnerArg, TasksCommand,
};
use crate::commands::{confirm, Ctx};
use crate::config::Settings;
use crate::render::{self, health_mark, Line, Role, Span};
use crate::text::clean;
use crate::CliError;
use paapeos_client::{Client, TaskQuery};
use paapeos_core::api::pool::{BundlePiece, CreateEnrolment, MachineView, TaskLogChunk, TaskLogs};
use paapeos_core::model::time::now_unix;
use paapeos_core::pool::{
    BundleInfo, ContainerSpec, Digest, EnvVar, GpuRequest, Input, Isolation, MachineId,
    NetworkAccess, Priority, ProcessSpec, RetryPolicy, RunnerKind, Task, TaskId, TaskRequest,
    TaskSpec, TaskState, VmSpec, BUNDLE_PIECE_MAX_BYTES,
};
use paapeos_core::presentation::format;
use serde_json::{json, Value};
use sha2::{Digest as _, Sha256};
use std::fs::File;
use std::io::{IsTerminal, Read, Seek};
use std::path::Path;
use std::time::Duration;

/// How often `--follow` asks for more output.
const FOLLOW_EVERY: Duration = Duration::from_secs(2);

/// Runs `paapeos pool ...`.
pub(crate) async fn pool(
    client: &Client,
    command: Option<&PoolCommand>,
    settings: &Settings,
    ctx: &mut Ctx<'_>,
) -> Result<(), CliError> {
    let Some(command) = command else {
        return summary(client, ctx).await;
    };
    match command {
        PoolCommand::Machines => machines(client, ctx).await,
        PoolCommand::Show { id } => show_machine(client, *id, ctx).await,
        PoolCommand::Enroll {
            ttl,
            note,
            server,
            machine,
            phone,
        } => {
            let request = CreateEnrolment {
                ttl_seconds: *ttl,
                note: note.clone(),
                machine: *machine,
            };
            enroll(client, &request, server.as_deref(), *phone, settings, ctx).await
        }
        PoolCommand::Drain { id } => drain(client, *id, true, ctx).await,
        PoolCommand::Resume { id } => drain(client, *id, false, ctx).await,
        PoolCommand::Label { id, changes } => label(client, *id, changes, ctx).await,
        PoolCommand::Remove { id, yes } => remove(client, *id, *yes, ctx).await,
        PoolCommand::Bundles { command } => match command {
            None => bundles(client, ctx).await,
            Some(BundleCommand::Add { file }) => add_bundle(client, file, ctx).await,
            Some(BundleCommand::Remove { digest, yes }) => {
                remove_bundle(client, digest, *yes, ctx).await
            }
        },
    }
}

// ------------------------------------------------------------------ bundles

/// `paapeos pool bundles`: what the server keeps.
async fn bundles(client: &Client, ctx: &mut Ctx<'_>) -> Result<(), CliError> {
    let list = client.pool_bundles().await?;
    if ctx.json {
        return ctx.json_value(&to_json(&list));
    }
    let nothing = match (list.enabled, list.bundles.is_empty()) {
        (false, _) => Some("cli.pool.off"),
        (true, true) => Some("cli.pool.no_bundles"),
        (true, false) => None,
    };
    if let Some(key) = nothing {
        return ctx.lines(&[Line::of(ctx.t(key), Role::Muted)]);
    }
    let lines: Vec<Line> = list
        .bundles
        .iter()
        .map(|bundle| {
            let size = format::bytes(ctx.texts.lang, bundle.bytes);
            let mut text = format!("{}  {size}", bundle.digest);
            if !bundle.complete {
                text = format!("{text}  {}", ctx.t("cli.pool.bundle_half"));
            }
            Line::of(text, Role::Plain)
        })
        .collect();
    ctx.lines(&lines)
}

/// `paapeos pool bundles add`: hashes the file, then sends it.
async fn add_bundle(client: &Client, file: &Path, ctx: &mut Ctx<'_>) -> Result<(), CliError> {
    let unreadable =
        |error: std::io::Error| CliError::Usage(format!("cannot read {}: {error}", file.display()));
    let mut source = File::open(file).map_err(unreadable)?;
    let digest = digest_of(&mut source).map_err(unreadable)?;
    let bundle = send_bundle(client, &mut source, &digest, &unreadable).await?;
    if ctx.json {
        return ctx.json_value(&to_json(&bundle));
    }
    bundle_kept(&bundle, ctx)
}

fn bundle_kept(bundle: &BundleInfo, ctx: &mut Ctx<'_>) -> Result<(), CliError> {
    let text = ctx.texts.fill(
        "cli.pool.bundle_kept",
        &[
            ("size", &format::bytes(ctx.texts.lang, bundle.bytes)),
            ("digest", &bundle.digest.to_string()),
        ],
    );
    ctx.lines(&[marked(paapeos_core::model::Health::Up, &text)])
}

/// The SHA-256 of what `source` holds, which is then at its start again.
fn digest_of(source: &mut File) -> std::io::Result<Digest> {
    source.rewind()?;
    let mut hasher = Sha256::new();
    let mut piece = vec![0u8; BUNDLE_PIECE_MAX_BYTES];
    loop {
        let read = source.read(&mut piece)?;
        if read == 0 {
            break;
        }
        hasher.update(&piece[..read]);
    }
    let hex: String = hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    source.rewind()?;
    format!("sha256:{hex}")
        .parse()
        .map_err(std::io::Error::other)
}

/// Sends the bundle `digest` in pieces. Pieces the server already has are
/// harmless, and a bundle it already keeps is answered at the first.
async fn send_bundle(
    client: &Client,
    source: &mut File,
    digest: &Digest,
    unreadable: &impl Fn(std::io::Error) -> CliError,
) -> Result<BundleInfo, CliError> {
    let size = source.metadata().map_err(unreadable)?.len();
    let mut piece = Vec::new();
    let mut offset = 0;
    loop {
        piece.clear();
        source
            .by_ref()
            .take(BUNDLE_PIECE_MAX_BYTES as u64)
            .read_to_end(&mut piece)
            .map_err(unreadable)?;
        let end = offset + piece.len() as u64;
        // A file that changed size meanwhile ends here too, and the server
        // then finds that it does not match the digest.
        let last = end >= size || piece.len() < BUNDLE_PIECE_MAX_BYTES;
        let query = BundlePiece { offset, last };
        let answer = client
            .pool_put_bundle(digest, &query, piece.clone())
            .await?;
        if let Some(bundle) = answer.bundle {
            return Ok(bundle);
        }
        if last {
            return Err(CliError::Usage(
                "the server did not say that the bundle is complete".into(),
            ));
        }
        offset = end;
    }
}

/// `paapeos pool bundles remove`.
async fn remove_bundle(
    client: &Client,
    digest: &Digest,
    yes: bool,
    ctx: &mut Ctx<'_>,
) -> Result<(), CliError> {
    if !yes {
        let question = ctx.texts.fill(
            "cli.pool.confirm_bundle_remove",
            &[("digest", &digest.to_string())],
        );
        ask(ctx, yes, &question)?;
    }
    let removed = client.pool_delete_bundle(digest).await?;
    if ctx.json {
        return ctx.json_value(&to_json(&removed));
    }
    let text = ctx.texts.fill(
        "cli.pool.bundle_removed",
        &[("digest", &digest.to_string())],
    );
    ctx.lines(&[marked(paapeos_core::model::Health::Up, &text)])
}

/// Runs `paapeos tasks ...`.
pub(crate) async fn tasks(
    client: &Client,
    command: &TasksCommand,
    ctx: &mut Ctx<'_>,
) -> Result<(), CliError> {
    match command {
        TasksCommand::List {
            active,
            limit,
            before,
        } => {
            let query = TaskQuery {
                active: *active,
                before: *before,
                limit: Some(*limit),
            };
            list(client, query, ctx).await
        }
        TasksCommand::Run(args) => {
            let mut request =
                request(args, |name| std::env::var(name).ok()).map_err(CliError::Usage)?;
            send_directories(client, &args.input_dirs, &mut request, ctx).await?;
            run(client, &request, args.follow, ctx).await
        }
        TasksCommand::Show { id } => show_task(client, *id, ctx).await,
        TasksCommand::Logs { id, follow } => logs(client, *id, *follow, ctx).await,
        TasksCommand::Artifacts { id, file, out } => {
            artifacts(client, *id, file.as_deref(), out.as_deref(), ctx).await
        }
        TasksCommand::Cancel { id, yes } => cancel(client, *id, *yes, false, ctx).await,
        TasksCommand::Retry { id, yes } => cancel(client, *id, *yes, true, ctx).await,
    }
}

/// `--input-dir`: packs each directory, names it as a bundle in `request`
/// and sends what the server does not have. Nothing is sent before every
/// directory is packed and the whole request is valid.
async fn send_directories(
    client: &Client,
    directories: &[(String, Option<String>)],
    request: &mut TaskRequest,
    ctx: &mut Ctx<'_>,
) -> Result<(), CliError> {
    if directories.is_empty() {
        return Ok(());
    }
    let mut packed = Vec::new();
    for (directory, path) in directories {
        let failed =
            |error: std::io::Error| CliError::Usage(format!("cannot pack {directory}: {error}"));
        let mut bundle = Packed::new(Path::new(directory)).map_err(failed)?;
        let digest = digest_of(&mut bundle.file).map_err(failed)?;
        request.inputs.push(Input::Bundle {
            digest: digest.clone(),
            path: path.clone(),
        });
        packed.push((bundle, digest));
    }
    request
        .validate()
        .map_err(|error| CliError::Usage(error.to_string()))?;
    let kept = client.pool_bundles().await?.bundles;
    for (mut bundle, digest) in packed {
        if kept
            .iter()
            .any(|info| info.complete && info.digest == digest)
        {
            continue;
        }
        let unreadable = |error: std::io::Error| {
            CliError::Usage(format!("cannot read the packed directory: {error}"))
        };
        let sent = send_bundle(client, &mut bundle.file, &digest, &unreadable).await?;
        if !ctx.json {
            bundle_kept(&sent, ctx)?;
        }
    }
    Ok(())
}

/// `paapeos tasks artifacts`: the list, or one file saved.
async fn artifacts(
    client: &Client,
    id: TaskId,
    file: Option<&str>,
    out: Option<&std::path::Path>,
    ctx: &mut Ctx<'_>,
) -> Result<(), CliError> {
    let Some(file) = file else {
        let list = client.task_artifacts(id).await?;
        if ctx.json {
            return ctx.json_value(&to_json(&list));
        }
        if list.artifacts.is_empty() {
            return ctx.lines(&[Line::of(ctx.t("cli.tasks.no_artifacts"), Role::Muted)]);
        }
        let lines: Vec<Line> = list
            .artifacts
            .iter()
            .map(|artifact| {
                Line::of(
                    format!(
                        "{}/{}  {} B  {}",
                        artifact.generation,
                        crate::text::clean(&artifact.name),
                        artifact.bytes,
                        artifact.sha256.as_deref().unwrap_or("…")
                    ),
                    Role::Plain,
                )
            })
            .collect();
        return ctx.lines(&lines);
    };
    let Some((generation, name)) = file
        .split_once('/')
        .and_then(|(generation, name)| Some((generation.parse::<u32>().ok()?, name)))
    else {
        return Err(CliError::Usage(
            "name the file as GENERATION/NAME, such as 1/game.x86_64".into(),
        ));
    };
    let bytes = client.task_artifact(id, generation, name).await?;
    let target = out.map_or_else(
        || std::path::PathBuf::from(name.rsplit('/').next().unwrap_or("artifact")),
        std::path::Path::to_path_buf,
    );
    std::fs::write(&target, &bytes)
        .map_err(|error| CliError::Usage(format!("cannot write {}: {error}", target.display())))?;
    ctx.lines(&[Line::of(
        format!("{} ({} bytes)", target.display(), bytes.len()),
        Role::Muted,
    )])
}

fn to_json<T: serde::Serialize>(value: &T) -> Value {
    serde_json::to_value(value).unwrap_or(Value::Null)
}

/// One line that starts with a state's symbol.
fn marked(health: paapeos_core::model::Health, text: &str) -> Line {
    let (symbol, role) = health_mark(health);
    Line {
        spans: vec![
            Span::new(format!("{symbol} "), role),
            Span::new(clean(text), Role::Plain),
        ],
        action: None,
    }
}

/// Asks a yes-or-no question, unless `yes`; without a terminal to ask on,
/// `--yes` is needed.
fn ask(ctx: &Ctx<'_>, yes: bool, question: &str) -> Result<(), CliError> {
    if yes {
        return Ok(());
    }
    if !std::io::stdin().is_terminal() {
        return Err(CliError::Usage(ctx.t("cli.pool.needs_yes")));
    }
    if confirm(question)? {
        Ok(())
    } else {
        Err(CliError::Cancelled(ctx.t("cli.cancelled")))
    }
}

// ----------------------------------------------------------------- machines

/// `paapeos pool`: what the pool does now, as the Pool tab shows it.
async fn summary(client: &Client, ctx: &mut Ctx<'_>) -> Result<(), CliError> {
    let tasks = tasks_path(TaskQuery {
        limit: Some(crate::tui::app::POOL_TASKS),
        ..TaskQuery::default()
    });
    if ctx.json {
        let (machines, tasks) = tokio::join!(
            client.get_json("api/v1/pool/machines"),
            client.get_json(&tasks)
        );
        return ctx.json_value(&json!({ "machines": machines?, "tasks": tasks? }));
    }
    let data = super::load_pool(client, crate::tui::app::POOL_TASKS).await?;
    let lines = view::overview_lines(ctx.texts, &data);
    ctx.lines(&lines)
}

async fn machines(client: &Client, ctx: &mut Ctx<'_>) -> Result<(), CliError> {
    if ctx.json {
        let value = client.get_json("api/v1/pool/machines").await?;
        return ctx.json_value(&value);
    }
    let list = client.pool_machines().await?;
    let lines = view::machines_lines(ctx.texts, &list, now_unix());
    ctx.lines(&lines)
}

async fn show_machine(client: &Client, id: MachineId, ctx: &mut Ctx<'_>) -> Result<(), CliError> {
    if ctx.json {
        let value = client
            .get_json(&format!("api/v1/pool/machines/{id}"))
            .await?;
        return ctx.json_value(&value);
    }
    let machine = client.pool_machine(id).await?;
    let blocks = view::machine_blocks(ctx.texts, &machine, now_unix());
    ctx.blocks(&blocks)
}

/// The one line that joins a machine and starts its agent, to paste on it.
/// The token goes in the environment, never in an argument (ADR 43).
#[must_use]
pub(crate) fn join_command(server: &str, token: &str) -> String {
    format!(
        "PAAPEOS_ENROLMENT_TOKEN={} paapeos-agent join --url {} && paapeos-agent run",
        shell_word(token),
        shell_word(server.trim_end_matches('/'))
    )
}

async fn enroll(
    client: &Client,
    request: &CreateEnrolment,
    server: Option<&str>,
    phone: bool,
    settings: &Settings,
    ctx: &mut Ctx<'_>,
) -> Result<(), CliError> {
    request
        .validate()
        .map_err(|error| CliError::Usage(error.to_string()))?;
    let server = match server {
        Some(server) => paapeos_client::Url::parse(server)
            .map_err(|error| CliError::Usage(format!("--server {server:?}: {error}")))?
            .to_string(),
        None => client.base().to_string(),
    };
    let created = client.create_enrolment(request).await?;
    let command = join_command(&server, &created.token);
    if ctx.json {
        return ctx.json_value(&json!({
            "token": created.token,
            "expires_at": created.expires_at,
            "join": command,
            "phone": created.phone_link(&server),
        }));
    }
    let expires = paapeos_core::presentation::format::timestamp(&created.expires_at);
    let mut lines = vec![
        marked(
            paapeos_core::model::Health::Up,
            &ctx.texts
                .fill("cli.pool.enrolled", &[("expires", &expires)]),
        ),
        Line::blank(),
    ];
    if phone {
        let link = created.phone_link(&server);
        lines.push(Line::of(ctx.t("cli.pool.scan"), Role::Plain));
        lines.push(Line::of(format!("    {}", clean(&link)), Role::Code));
    } else {
        lines.push(Line::of(ctx.t("cli.pool.paste"), Role::Plain));
        lines.push(Line::blank());
        lines.push(Line::of(format!("    {}", clean(&command)), Role::Code));
    }
    lines.push(Line::blank());
    if server.starts_with("http://") {
        lines.push(Line::of(
            format!("▲ {}", ctx.t("cli.pool.plain_http")),
            Role::Warn,
        ));
    }
    if settings.ca_cert.is_some() {
        lines.push(Line::of(
            format!("▲ {}", ctx.t("cli.pool.needs_ca")),
            Role::Warn,
        ));
    }
    if phone {
        ctx.lines(&lines)?;
        let qr = crate::qr::terminal(&created.phone_link(&server), ctx.paint.color)?;
        return ctx.write(&qr);
    }
    lines.push(Line::of(ctx.t("cli.pool.as_service"), Role::Muted));
    ctx.lines(&lines)
}

fn machine_line(ctx: &Ctx<'_>, key: &str, view: &MachineView) -> Line {
    let text = ctx.texts.fill(
        key,
        &[
            ("name", &view.machine.name),
            ("id", &view.machine.id.to_string()),
        ],
    );
    marked(view::machine_state(ctx.texts, view).health, &text)
}

async fn drain(
    client: &Client,
    id: MachineId,
    drain: bool,
    ctx: &mut Ctx<'_>,
) -> Result<(), CliError> {
    let machine = client.drain_machine(id, drain).await?;
    if ctx.json {
        return ctx.json_value(&to_json(&machine));
    }
    let key = if drain {
        "cli.pool.drained"
    } else {
        "cli.pool.resumed"
    };
    let line = machine_line(ctx, key, &machine);
    ctx.lines(&[line])
}

async fn label(
    client: &Client,
    id: MachineId,
    changes: &[LabelChange],
    ctx: &mut Ctx<'_>,
) -> Result<(), CliError> {
    let mut labels = client.pool_machine(id).await?.machine.operator_labels();
    for change in changes {
        match change {
            LabelChange::Set(key, value) => {
                labels.insert(key.clone(), value.clone());
            }
            LabelChange::Remove(key) => {
                labels.remove(key);
            }
        }
    }
    let machine = client.set_machine_labels(id, labels).await?;
    if ctx.json {
        return ctx.json_value(&to_json(&machine));
    }
    let given: Vec<String> = machine
        .machine
        .operator_labels()
        .iter()
        .map(|(key, value)| format!("{key}={value}"))
        .collect();
    let given = if given.is_empty() {
        ctx.t("cli.pool.none")
    } else {
        given.join(", ")
    };
    let text = ctx.texts.fill(
        "cli.pool.labelled",
        &[
            ("name", &machine.machine.name),
            ("id", &id.to_string()),
            ("labels", &given),
        ],
    );
    ctx.lines(&[marked(paapeos_core::model::Health::Up, &text)])
}

async fn remove(
    client: &Client,
    id: MachineId,
    yes: bool,
    ctx: &mut Ctx<'_>,
) -> Result<(), CliError> {
    if !yes {
        let machine = client.pool_machine(id).await?;
        let question = ctx.texts.fill(
            "cli.pool.confirm_remove",
            &[
                ("name", &clean(&machine.machine.name)),
                ("id", &id.to_string()),
            ],
        );
        ask(ctx, yes, &question)?;
    }
    let removed = client.remove_machine(id).await?;
    if ctx.json {
        return ctx.json_value(&to_json(&removed));
    }
    let attempts: Vec<String> = removed.attempts.iter().map(ToString::to_string).collect();
    let mut text = ctx
        .texts
        .fill("cli.pool.removed", &[("id", &id.to_string())]);
    if !attempts.is_empty() {
        text = format!(
            "{text} {}",
            ctx.texts
                .fill("cli.pool.settled", &[("attempts", &attempts.join(", "))])
        );
    }
    ctx.lines(&[marked(paapeos_core::model::Health::Up, &text)])
}

// -------------------------------------------------------------------- tasks

fn tasks_path(query: TaskQuery) -> String {
    match query.query_string() {
        query if query.is_empty() => "api/v1/tasks".into(),
        query => format!("api/v1/tasks?{query}"),
    }
}

async fn list(client: &Client, query: TaskQuery, ctx: &mut Ctx<'_>) -> Result<(), CliError> {
    if ctx.json {
        let value = client.get_json(&tasks_path(query)).await?;
        return ctx.json_value(&value);
    }
    let (tasks, machines) = tokio::join!(client.tasks(query), client.pool_machines());
    let tasks = tasks?;
    if !tasks.enabled {
        return ctx.blocks(&[view::pool_off(ctx.texts)]);
    }
    if query.active && tasks.tasks.is_empty() && query.before.is_none() {
        let none = format!("○ {}", ctx.t("cli.tasks.none_active"));
        return ctx.lines(&[Line::of(none, Role::Muted)]);
    }
    let names = machines.map(|list| view::names(&list)).unwrap_or_default();
    let mut lines = view::tasks_lines(ctx.texts, &tasks.tasks, &names);
    if let Some(next) = tasks.next {
        lines.push(Line::of(
            ctx.texts
                .fill("cli.tasks.more", &[("before", &next.to_string())]),
            Role::Muted,
        ));
    }
    ctx.lines(&lines)
}

fn runner_kind(runner: RunnerArg) -> RunnerKind {
    match runner {
        RunnerArg::Process => RunnerKind::Process,
        RunnerArg::Container => RunnerKind::Container,
        RunnerArg::Cluster => RunnerKind::Cluster,
        RunnerArg::Vm => RunnerKind::VirtualMachine,
    }
}

/// The task `args` describe. Values for `--sensitive-env` come from `env`
/// (this command's environment). The request is checked as the server will
/// check it, except for the profile's policy, which only the server knows.
///
/// # Errors
///
/// A sentence for people: nothing to run, a variable that is not set, or
/// the first rule the request breaks.
pub(crate) fn request(
    args: &RunArgs,
    env: impl Fn(&str) -> Option<String>,
) -> Result<TaskRequest, String> {
    let mut vars: Vec<EnvVar> = args
        .env
        .iter()
        .map(|(name, value)| EnvVar::plain(name, value))
        .collect();
    for name in &args.sensitive_env {
        let value = env(name).ok_or_else(|| {
            format!("--sensitive-env {name}: {name} is not set in this command's environment")
        })?;
        vars.push(EnvVar::sensitive(name, &value));
    }
    for (name, secret) in &args.secrets {
        vars.push(EnvVar::secret(name, secret));
    }
    let nothing = "nothing to run: the program and its arguments come after --, such as \
                   paapeos tasks run --profile builds -- make all";
    let (spec, program) = match (&args.image, &args.vm_image) {
        (_, Some(image)) => {
            if args.workdir.is_some() {
                return Err(
                    "--workdir is for a process; in a virtual machine a program starts in /work"
                        .into(),
                );
            }
            let (program, rest) = args.command.split_first().ok_or(nothing)?;
            let mut vm = VmSpec::new(image.clone(), program);
            vm.args = rest.to_vec();
            vm.env = vars;
            (TaskSpec::VirtualMachine(vm), program.clone())
        }
        (Some(image), None) => {
            if args.workdir.is_some() {
                return Err(
                    "--workdir is for a process; a container starts where its image says".into(),
                );
            }
            let mut container = ContainerSpec::new(image);
            let mut words = args.command.iter();
            container.command = words.next().cloned();
            container.args = words.cloned().collect();
            container.env = vars;
            (TaskSpec::Container(container), image.clone())
        }
        (None, None) => {
            let (program, rest) = args.command.split_first().ok_or(nothing)?;
            let mut process = ProcessSpec::new(program);
            process.args = rest.to_vec();
            process.env = vars;
            process.workdir.clone_from(&args.workdir);
            (TaskSpec::Process(process), program.clone())
        }
    };
    let name = args.name.clone().unwrap_or_else(|| task_name(&program));
    let mut request = TaskRequest::new(&name, &args.kind, &args.profile, spec);
    let needs = &mut request.requirements;
    if let Some(cpu) = args.cpu {
        needs.cpu_millis = cpu;
    }
    if let Some(memory) = args.memory {
        needs.memory_bytes = memory;
    }
    if let Some(disk) = args.disk {
        needs.disk_bytes = disk;
    }
    if let Some(timeout) = args.timeout {
        needs.timeout_seconds = timeout;
    }
    needs.arch = args.arch;
    needs.os = args.os;
    needs.gpu = args.gpu.map(|count| GpuRequest {
        count,
        vendor: args.gpu_vendor.clone(),
        min_memory_bytes: args.gpu_memory,
    });
    needs.labels = args.labels.iter().cloned().collect();
    needs.preferred_labels = args.preferred.iter().cloned().collect();
    needs.runners = args.runners.iter().copied().map(runner_kind).collect();
    needs.runners.dedup();
    if args.isolated {
        needs.isolation = Isolation::Required;
    }
    if args.no_network {
        needs.network = NetworkAccess::None;
    }
    request.inputs = args.bundles.iter().chain(&args.git).cloned().collect();
    request.retry = match args.retry {
        RetryArg::Never => RetryPolicy::Never,
        RetryArg::Idempotent => RetryPolicy::Idempotent,
    };
    if let Some(max) = args.max_attempts {
        request.max_attempts = max;
    }
    request.priority = match args.priority {
        PriorityArg::Interactive => Priority::Interactive,
        PriorityArg::Normal => Priority::Normal,
        PriorityArg::Batch => Priority::Batch,
    };
    request.idempotency_key.clone_from(&args.idempotency_key);
    request.validate().map_err(|error| error.to_string())?;
    Ok(request)
}

fn task_line(ctx: &Ctx<'_>, key: &str, task: &Task) -> Line {
    let state = ctx.t(&format!("cli.task_state.{}", task.state.slug()));
    let text = ctx.texts.fill(
        key,
        &[
            ("id", &task.id.to_string()),
            ("name", &task.name),
            ("state", &state),
        ],
    );
    marked(view::task_health(task.state), &text)
}

async fn run(
    client: &Client,
    request: &TaskRequest,
    follow: bool,
    ctx: &mut Ctx<'_>,
) -> Result<(), CliError> {
    let submitted = client.submit_task(request).await?;
    let task = &submitted.task;
    if ctx.json {
        if !follow {
            return ctx.json_value(&to_json(&submitted));
        }
        ctx.write(&to_json(&submitted).to_string())?;
    } else {
        let key = if submitted.replayed {
            "cli.tasks.replayed"
        } else {
            "cli.tasks.submitted"
        };
        let mut lines = vec![task_line(ctx, key, task)];
        if !follow {
            lines.push(Line::of(
                ctx.texts
                    .fill("cli.tasks.follow_hint", &[("id", &task.id.to_string())]),
                Role::Muted,
            ));
        }
        ctx.lines(&lines)?;
    }
    if follow {
        let ended = follow_output(client, task.id, None, ctx).await?;
        return ended_as(&ended, ctx);
    }
    Ok(())
}

/// Prints how a followed task ended; anything but success is an error.
fn ended_as(task: &Task, ctx: &mut Ctx<'_>) -> Result<(), CliError> {
    if ctx.json {
        ctx.write(&json!({ "task": task }).to_string())?;
    } else {
        let mut lines = vec![task_line(ctx, "cli.tasks.ended", task)];
        if let Some(reason) = &task.reason {
            lines.push(Line::of(format!("  {}", clean(reason)), Role::Muted));
        }
        ctx.lines(&lines)?;
    }
    if task.state == TaskState::Succeeded {
        Ok(())
    } else {
        Err(CliError::NotDone(format!(
            "task {}: {}",
            task.id, task.state
        )))
    }
}

async fn show_task(client: &Client, id: TaskId, ctx: &mut Ctx<'_>) -> Result<(), CliError> {
    if ctx.json {
        let value = client.get_json(&format!("api/v1/tasks/{id}")).await?;
        return ctx.json_value(&value);
    }
    let data = load_task(client, id, 0).await?;
    let mut lines = render::blocks(&view::task_blocks(ctx.texts, &data));
    lines.push(Line::blank());
    lines.push(Line::of(
        ctx.texts
            .fill("cli.tasks.logs_hint", &[("id", &id.to_string())]),
        Role::Muted,
    ));
    ctx.lines(&lines)
}

/// Writes output as it arrives: the text as the task wrote it (made safe
/// for a terminal), a line where each attempt starts, the agent's own
/// lines marked.
#[derive(Debug)]
struct Printer {
    generation: Option<u32>,
    line_start: bool,
}

impl Printer {
    fn new() -> Printer {
        Printer {
            generation: None,
            line_start: true,
        }
    }

    fn write(&mut self, ctx: &mut Ctx<'_>, chunk: &TaskLogChunk) -> Result<(), CliError> {
        if ctx.json {
            return ctx.write(&to_json(chunk).to_string());
        }
        let generation = chunk.attempt.generation;
        if self.generation != Some(generation) {
            self.finish(ctx)?;
            self.generation = Some(generation);
            let heading = view::attempt_heading(ctx.texts, generation);
            ctx.lines(&[heading])?;
        }
        let (_, prefix) = view::stream_style(chunk.chunk.stream);
        let mut out = String::new();
        for piece in view::clean_output(&chunk.chunk.text).split_inclusive('\n') {
            if self.line_start {
                out.push_str(prefix);
            }
            out.push_str(piece);
            self.line_start = piece.ends_with('\n');
        }
        ctx.out.write_all(out.as_bytes())?;
        ctx.out.flush()?;
        Ok(())
    }

    /// Ends a line the output left open.
    fn finish(&mut self, ctx: &mut Ctx<'_>) -> Result<(), CliError> {
        if !self.line_start && !ctx.json {
            ctx.out.write_all(b"\n")?;
            self.line_start = true;
        }
        Ok(())
    }
}

/// Prints a task's output after `cursor` until the task ends, or waits for
/// an operator; returns the task as it ended.
async fn follow_output(
    client: &Client,
    id: TaskId,
    mut cursor: Option<paapeos_core::pool::LogCursor>,
    ctx: &mut Ctx<'_>,
) -> Result<Task, CliError> {
    let mut printer = Printer::new();
    loop {
        // The state first: output read after a final state is all of it.
        let task = client.task(id).await?.task;
        let (chunks, next) = read_output(client, id, cursor).await?;
        cursor = next;
        for chunk in &chunks {
            printer.write(ctx, chunk)?;
        }
        if task.state.is_final() || task.state == TaskState::AttemptUncertain {
            printer.finish(ctx)?;
            return Ok(task);
        }
        tokio::time::sleep(FOLLOW_EVERY).await;
    }
}

async fn logs(
    client: &Client,
    id: TaskId,
    follow: bool,
    ctx: &mut Ctx<'_>,
) -> Result<(), CliError> {
    if follow {
        let task = follow_output(client, id, None, ctx).await?;
        return ended_as(&task, ctx);
    }
    let (chunks, next) = read_output(client, id, None).await?;
    if ctx.json {
        return ctx.json_value(&to_json(&TaskLogs { chunks, next }));
    }
    if chunks.is_empty() {
        return ctx.lines(&[Line::of(
            format!("○ {}", ctx.t("cli.pool.no_output")),
            Role::Muted,
        )]);
    }
    let mut printer = Printer::new();
    for chunk in &chunks {
        printer.write(ctx, chunk)?;
    }
    printer.finish(ctx)
}

/// Cancels a task, or (`retry`) runs it again after an uncertain attempt.
async fn cancel(
    client: &Client,
    id: TaskId,
    yes: bool,
    retry: bool,
    ctx: &mut Ctx<'_>,
) -> Result<(), CliError> {
    if !yes {
        let task = client.task(id).await?.task;
        let key = if retry {
            "cli.tasks.confirm_retry"
        } else {
            "cli.tasks.confirm_cancel"
        };
        let question = ctx.texts.fill(
            key,
            &[("id", &id.to_string()), ("name", &clean(&task.name))],
        );
        ask(ctx, yes, &question)?;
    }
    let changed = if retry {
        client.retry_task(id).await?
    } else {
        client.cancel_task(id).await?
    };
    if ctx.json {
        return ctx.json_value(&to_json(&changed));
    }
    let line = task_line(ctx, "cli.tasks.now", &changed.task);
    ctx.lines(&[line])
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;

    fn run_args(line: &[&str]) -> RunArgs {
        let cli = crate::args::Cli::try_parse_from(
            ["paapeos", "tasks", "run"]
                .iter()
                .chain(line.iter())
                .copied(),
        )
        .expect("the arguments parse");
        let crate::args::Command::Tasks {
            command: TasksCommand::Run(args),
        } = cli.command
        else {
            panic!("not tasks run");
        };
        *args
    }

    #[test]
    fn a_process_task_from_the_command_line() {
        let args = run_args(&[
            "--profile",
            "builds",
            "--cpu",
            "2",
            "--memory",
            "4G",
            "--disk",
            "10G",
            "--timeout",
            "30m",
            "--arch",
            "arm64",
            "--os",
            "linux",
            "--label",
            "trust=builds",
            "--prefer",
            "zone=attic",
            "--env",
            "MODE=release",
            "--sensitive-env",
            "API_TOKEN",
            "--secret",
            "KEY=deploy-key",
            "--retry",
            "idempotent",
            "--max-attempts",
            "2",
            "--priority",
            "batch",
            "--isolated",
            "--no-network",
            "--idempotency-key",
            "nightly-1",
            "--",
            "/usr/bin/make",
            "all",
            "-j4",
        ]);
        let request = request(&args, |name| {
            (name == "API_TOKEN").then(|| "hunter22-value".to_string())
        })
        .unwrap();
        assert_eq!(request.name, "make");
        assert_eq!(request.profile, "builds");
        let TaskSpec::Process(process) = &request.spec else {
            panic!("a process");
        };
        assert_eq!(process.command, "/usr/bin/make");
        assert_eq!(process.args, ["all", "-j4"]);
        assert_eq!(process.env.len(), 3);
        assert!(process.env[1].sensitive);
        assert_eq!(process.env[2].secret.as_deref(), Some("deploy-key"));
        let needs = &request.requirements;
        assert_eq!(needs.cpu_millis, 2000);
        assert_eq!(needs.memory_bytes, 4 << 30);
        assert_eq!(needs.disk_bytes, 10 << 30);
        assert_eq!(needs.timeout_seconds, 1800);
        assert_eq!(needs.arch, Some(paapeos_core::pool::Arch::Arm64));
        assert_eq!(needs.labels["trust"], "builds");
        assert_eq!(needs.preferred_labels["zone"], "attic");
        assert_eq!(needs.isolation, Isolation::Required);
        assert_eq!(needs.network, NetworkAccess::None);
        assert_eq!(request.retry, RetryPolicy::Idempotent);
        assert_eq!(request.max_attempts, 2);
        assert_eq!(request.priority, Priority::Batch);
        assert_eq!(request.idempotency_key.as_deref(), Some("nightly-1"));
    }

    #[test]
    fn a_container_task_and_what_is_refused_before_sending() {
        let args = run_args(&[
            "--profile",
            "web",
            "--image",
            "registry.example.org/team/tool:1",
            "--gpu",
            "1",
            "--gpu-vendor",
            "nvidia",
            "--",
            "serve",
            "--port",
            "8080",
        ]);
        let request = request(&args, |_| None).unwrap();
        assert_eq!(request.name, "tool");
        let TaskSpec::Container(container) = &request.spec else {
            panic!("a container");
        };
        assert_eq!(container.command.as_deref(), Some("serve"));
        assert_eq!(container.args, ["--port", "8080"]);
        assert_eq!(request.requirements.gpu_count(), 1);

        let digest = format!("sha256:{}", "a".repeat(64));
        let args = run_args(&[
            "--profile",
            "builds",
            "--vm-image",
            &digest,
            "--runner",
            "vm",
            "--",
            "/bin/make",
            "all",
        ]);
        let request = super::request(&args, |_| None).unwrap();
        assert_eq!(request.name, "make");
        assert_eq!(request.requirements.runners, [RunnerKind::VirtualMachine]);
        let TaskSpec::VirtualMachine(vm) = &request.spec else {
            panic!("a virtual machine");
        };
        assert_eq!(vm.image.to_string(), digest);
        assert_eq!(
            (vm.command.as_str(), &vm.args[..]),
            ("/bin/make", &["all".to_string()][..])
        );
        let empty = run_args(&["--profile", "builds", "--vm-image", &digest]);
        assert!(super::request(&empty, |_| None).is_err());

        let nothing = run_args(&["--profile", "builds"]);
        assert!(super::request(&nothing, |_| None)
            .unwrap_err()
            .contains("after --"));
        let unset = run_args(&["--profile", "b", "--sensitive-env", "NOPE", "--", "make"]);
        assert!(super::request(&unset, |_| None)
            .unwrap_err()
            .contains("NOPE"));
        let bad = run_args(&["--profile", "not a name", "--", "make"]);
        assert!(super::request(&bad, |_| None)
            .unwrap_err()
            .contains("profile"));
        let workdir = run_args(&["--profile", "w", "--image", "x:1", "--workdir", "src"]);
        assert!(super::request(&workdir, |_| None).is_err());
        assert!(
            crate::args::Cli::try_parse_from(["paapeos", "tasks", "run", "--", "make"]).is_err()
                || std::env::var("PAAPEOS_PROFILE").is_ok(),
            "a profile is required"
        );
    }

    #[test]
    fn the_join_command_is_one_line_to_paste() {
        assert_eq!(
            join_command("https://paapeos.example.org/", "paapeos_enrol_abc-123"),
            "PAAPEOS_ENROLMENT_TOKEN=paapeos_enrol_abc-123 paapeos-agent join \
             --url https://paapeos.example.org && paapeos-agent run"
        );
        assert!(join_command("http://192.0.2.10:8080", "a b").contains("TOKEN='a b' "));
    }

    #[test]
    fn the_tasks_query_becomes_the_path() {
        assert_eq!(tasks_path(TaskQuery::default()), "api/v1/tasks");
        let query = TaskQuery {
            active: true,
            before: Some(TaskId(9)),
            limit: Some(20),
        };
        assert_eq!(
            tasks_path(query),
            "api/v1/tasks?active=true&before=9&limit=20"
        );
    }
}
