#![doc = include_str!("../README.md")]

mod compose;
mod local;
mod openid;
mod saved;
mod service;
mod settings;

use anyhow::Context;
use clap::{CommandFactory, Parser, Subcommand};
use compose::{Applier, Runtime};
use paapeos_app::apps::{Apps, AppsSettings, PersonalNotices};
use paapeos_app::comms::{CentreChannel, Comms, EventRelay};
use paapeos_app::detect::{Detector, Pace, Rules};
use paapeos_app::events::{publishing_pool, Bus, Notifier, NOTIFICATIONS_KEPT};
use paapeos_app::kept_sessions::KeptSessions;
use paapeos_app::pool::{Pool, RunnerOptions};
use paapeos_app::sso::Sso;
use paapeos_app::ActionLimit;
use paapeos_core::comms::CommsSettings;
use paapeos_core::config::Config;
use paapeos_core::events::Topic;
use paapeos_core::model::{time, Role};
use paapeos_core::ports::{Channel, SystemClock};
use paapeos_core::sections::SectionCatalog;
use paapeos_providers::app_protocol::HttpAppClient;
use paapeos_providers::kubernetes_jobs::KubernetesJobs;
use paapeos_providers::oidc::OidcHttp;
use paapeos_providers::{legacy, registry};
use paapeos_web::auth::{self, Auth, AuthMode};
use settings::Settings;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

#[derive(Parser)]
#[command(name = "paaped", version, about = "paapeOS server")]
struct Cli {
    /// Path of the configuration file. With `--check`, `-` reads it from the
    /// standard input.
    #[arg(
        long,
        short,
        env = "PAAPEOS_CONFIG",
        default_value = local::DEFAULT_CONFIG
    )]
    config: PathBuf,
    /// Validate the configuration file and exit. Where the server runs, and
    /// as its account, together with the settings saved in it. In a
    /// container: `docker exec -i NAME paaped --check --config - < FILE`.
    #[arg(long)]
    check: bool,
    /// List the kinds of service this build can talk to and exit.
    #[arg(long)]
    adapters: bool,
    /// Start on the configuration file with roster changes only. Other
    /// settings changed from paapeOS are kept and shown as ignored.
    #[arg(long)]
    ignore_settings: bool,
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// Manage API tokens.
    Token {
        #[command(subcommand)]
        action: TokenAction,
    },
    /// Let a device in from the server itself. On a server whose
    /// administrator never signed in, the device becomes one; otherwise it
    /// is for a user who exists, with their own role. The device shows a
    /// verification code. Run it on the server, as its account or as root.
    Approve {
        /// The verification code shown on the device; asked for when absent
        /// and there is a terminal. A wrong one ends the requests that wait.
        #[arg(value_name = "CODE")]
        code: Option<String>,
        /// The user the device is for.
        #[arg(long, value_name = "NAME")]
        user: Option<String>,
    },
    /// Choose the password of a user from the server itself, for who has
    /// none yet or forgot it. It is asked twice at a terminal; otherwise it
    /// is the first line of the input. Run it on the server, as its account
    /// or as root.
    Password {
        /// The user.
        #[arg(long, value_name = "NAME")]
        user: String,
    },
    /// Turn off the two-step verification of a user from the server itself,
    /// for who lost both the telephone and the recovery codes. The user then
    /// signs in with the password alone. Run it on the server, as its
    /// account or as root.
    SecondFactor {
        /// The user.
        #[arg(long, value_name = "NAME")]
        user: String,
        /// Turn it off. Only the user turns it on, in a browser.
        #[arg(long, required = true)]
        off: bool,
    },
    /// Install paapeOS as a service of this system (systemd or `OpenRC` on
    /// Linux, launchd on macOS, a Windows service) and start it. A new
    /// configuration listens only on this machine; an existing one is
    /// kept. Running it again upgrades it. As root or administrator.
    Install {
        /// Where the service reads its configuration [default: the
        /// system's, such as /etc/paapeos/config.toml].
        #[arg(long, value_name = "PATH")]
        config: Option<PathBuf>,
        /// Print the plan and change nothing.
        #[arg(long)]
        dry_run: bool,
    },
    /// Remove the service and its binary; the configuration, the state and
    /// the account stay unless `--purge` is given. As root or
    /// administrator.
    Uninstall {
        /// Also delete the configuration, the state (the audit log, the
        /// history) and the account.
        #[arg(long)]
        purge: bool,
        /// Print the plan and change nothing.
        #[arg(long)]
        dry_run: bool,
    },
    /// The settings changed from paapeOS, kept in the state store (ADR 30).
    Settings {
        #[command(subcommand)]
        action: SettingsAction,
    },
    /// Run as a Windows service (the service control manager starts this).
    #[command(hide = true)]
    Service,
    /// Write the manual pages, one per command, into a directory.
    Man {
        /// The directory; made when it does not exist.
        #[arg(value_name = "DIR")]
        dir: PathBuf,
    },
}

#[derive(Subcommand)]
enum SettingsAction {
    /// Forget every setting changed from paapeOS: saves an empty version,
    /// keeping the history. Run it with the server stopped.
    Reset,
}

#[derive(Subcommand)]
enum TokenAction {
    /// Create a token: prints it once, with the entry for the configuration file.
    New {
        /// Who will hold it; the audit log records this name.
        #[arg(long)]
        name: String,
        /// member (sees what is shown to members), viewer (reads) or
        /// operator (reads and acts).
        #[arg(long, value_parser = parse_role, default_value = "viewer")]
        role: Role,
    },
    /// Print the hash of a token read from standard input.
    Hash,
}

fn parse_role(text: &str) -> Result<Role, String> {
    match text {
        "member" => Ok(Role::Member),
        "viewer" => Ok(Role::Viewer),
        "operator" => Ok(Role::Operator),
        _ => Err("expected member, viewer or operator".to_string()),
    }
}

/// `paaped token ...`: needs no configuration file.
fn token_command(action: TokenAction) -> anyhow::Result<()> {
    match action {
        TokenAction::New { name, role } => {
            let valid = !name.is_empty()
                && name.len() <= 64
                && name
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'));
            anyhow::ensure!(
                valid,
                "--name takes letters, digits, - _ and . (at most 64)"
            );
            let token = auth::new_token().map_err(|error| anyhow::anyhow!("{error}"))?;
            println!("Token for {name} (shown once; keep it secret):\n\n  {token}\n");
            println!("Add this to the configuration file:\n");
            println!("[[auth.tokens]]");
            println!("name = \"{name}\"");
            println!("role = \"{}\"", role.slug());
            println!("sha256 = \"{}\"", auth::hash_token(&token));
        }
        TokenAction::Hash => {
            let mut token = String::new();
            std::io::stdin().read_line(&mut token)?;
            anyhow::ensure!(!token.trim().is_empty(), "no token on standard input");
            println!("{}", auth::hash_token(&token));
        }
    }
    Ok(())
}

fn main() -> anyhow::Result<()> {
    // The same stack on every system: Windows gives the first thread one
    // mebibyte, Linux and macOS eight (issue 61).
    paapeos_core::stack::on_program_stack(program)?
}

/// What the program does, on a thread with the program's stack.
fn program() -> anyhow::Result<()> {
    let cli = Cli::parse();
    match cli.command {
        Some(Command::Install { config, dry_run }) => {
            std::process::exit(service::install(config.as_deref(), dry_run))
        }
        Some(Command::Uninstall { purge, dry_run }) => {
            std::process::exit(service::uninstall(purge, dry_run))
        }
        Some(Command::Service) => std::process::exit(service::run(cli)),
        _ => {}
    }
    tracing_subscriber::fmt::init();
    tokio::runtime::Runtime::new()?.block_on(serve(cli, shutdown()))
}

/// Serves until `stop` completes (or runs a command that needs no server).
async fn serve(
    cli: Cli,
    stop: impl std::future::Future<Output = ()> + Send + 'static,
) -> anyhow::Result<()> {
    match cli.command {
        Some(Command::Token { action }) => return token_command(action),
        Some(Command::Man { dir }) => {
            std::fs::create_dir_all(&dir)?;
            return Ok(clap_mangen::generate_to(Cli::command(), &dir)?);
        }
        _ => {}
    }
    if cli.adapters {
        for adapter in registry::adapters() {
            println!("{:<14} {}", adapter.name, adapter.summary);
        }
        return Ok(());
    }
    // A container is given the new file this way: its own is mounted, and a
    // user other than root cannot open /dev/stdin there.
    let raw = if cli.check && cli.config == std::path::Path::new("-") {
        std::io::read_to_string(std::io::stdin())
    } else {
        std::fs::read_to_string(&cli.config)
    }
    .with_context(|| format!("cannot read {}", cli.config.display()))?;
    let file: toml::Table = toml::from_str(&raw)
        .map_err(|error| paapeos_core::config::ConfigError::Parse(error.to_string()))?;
    let file_settings = Settings::from_table(file.clone())?;
    if let Some(Command::Approve { code, user }) = &cli.command {
        let end = local::approve(
            &file_settings.state,
            &file_settings.server,
            code.as_deref(),
            user.as_deref(),
        )
        .await?;
        std::process::exit(end);
    }
    if let Some(Command::Password { user }) = &cli.command {
        let end = local::password(&file_settings.state, &file_settings.server, user).await?;
        std::process::exit(end);
    }
    // Without `--off` the arguments are refused before this.
    if let Some(Command::SecondFactor { user, off: true }) = &cli.command {
        let end =
            local::second_factor_off(&file_settings.state, &file_settings.server, user).await?;
        std::process::exit(end);
    }
    if let Some(Command::Settings { action }) = &cli.command {
        return settings_command(action, &file_settings).await;
    }
    let Settings {
        config,
        server,
        http,
        auth: auth_settings,
        state: state_settings,
        pool_kubernetes,
        uses_legacy_providers,
        policy,
        people,
    } = file_settings.clone();
    if uses_legacy_providers {
        tracing::warn!("{}: {}", cli.config.display(), legacy::DEPRECATION);
    }
    let (_, services) = registry::build(&config.services, &http).map_err(anyhow::Error::msg)?;
    let auth = Auth::from_settings(&auth_settings).map_err(anyhow::Error::msg)?;
    // Without a token the first administrator is let in by `paaped approve`
    // and kept in the state (ADR 86).
    anyhow::ensure!(
        auth.mode() != AuthMode::Token
            || auth.token_count() > 0
            || state_settings.path.is_some(),
        "auth.mode is \"token\" with no [[auth.tokens]] and no [state] path: nobody could sign in. Set [state] path"
    );
    let public_base = server.public_base().map_err(anyhow::Error::msg)?;
    // Single sign-on: checked here, secret file included, so `--check`
    // catches a mistake; the provider itself is only reached when someone
    // signs in.
    let sso = match &auth_settings.oidc {
        Some(oidc) => Some((
            oidc.config(public_base.as_deref())
                .map_err(anyhow::Error::msg)?,
            OidcHttp::new(&http).map_err(|error| anyhow::anyhow!("[auth.oidc]: {error}"))?,
        )),
        None => None,
    };
    let cluster_runner = if pool_kubernetes.enabled {
        let runner = KubernetesJobs::new(&pool_kubernetes, &http, config.pool.timing.lease_seconds)
            .map_err(|error| anyhow::anyhow!("[pool.kubernetes]: {error}"))?;
        Some(Arc::new(runner))
    } else {
        None
    };
    // Every channel but the notification centre is built now, so a missing
    // secret file or a refused target stops `--check` and the start.
    let comms_channels = if config.comms.enabled {
        Some(comms_channels(&config.comms, &http).map_err(anyhow::Error::msg)?)
    } else {
        None
    };
    // Updates' adapters are built now, so a cluster or forge that is not a
    // service of the right adapter stops `--check` and the start.
    let updates_built = paapeos_providers::updates::build(&config.updates, &config.services, &http)
        .map_err(anyhow::Error::msg)?;
    // The project's index is proven by the release that carries it, whether
    // or not the installers are on (ADR 59). Nothing is called until asked.
    let install = &config.pool.install;
    let index_releases = paapeos_providers::releases::SignedReleases::trusting(
        install.releases.as_deref(),
        install.repository.as_deref(),
        &http.extra_ca_files,
    )
    .map_err(|error| anyhow::anyhow!("[pool.install]: {error}"))?;
    let updates_indexes = paapeos_providers::updates::index::build(
        &config.updates,
        install.releases.as_deref(),
        install.repository.as_deref(),
        Arc::new(index_releases),
        &http,
    )
    .map_err(|error| anyhow::anyhow!("[updates]: {error}"))?;
    let mut warnings = config_warnings(&config, &services, state_settings.path.is_some());
    let mut said = Vec::new();
    if cli.check {
        // With what was changed in Settings, where it can be read: the file
        // alone does not say what the server would start with.
        let mut people = people;
        match saved::find(&state_settings, &server).await {
            saved::Found::None => {}
            saved::Found::Unread(why) => said.push(format!(
                "the settings saved in the server were not read ({why}): this checks the file alone. Run it where the server runs, as its account; in a container: docker exec -i NAME paaped --check --config - < FILE"
            )),
            saved::Found::Version(saved) => {
                let paapeos_core::settings::Version {
                    version, overlay, ..
                } = *saved;
                let wanted = if cli.ignore_settings || !policy.enabled {
                    overlay.people_only()
                } else {
                    overlay
                };
                let running = saved::in_force(&file, &file_settings, &wanted)
                    .map_err(|error| does_not_fit(version, &error))?;
                people = running.settings.people;
                let unfit = running.settled.left_out;
                warnings.extend(unfit.iter().map(left_out_of_it));
                warnings.extend(running.warnings);
                said.push(format!(
                    "checked with the settings saved in the server (version {version})"
                ));
            }
        }
        // Only a warning: accounts may be given in Settings, which this may
        // not have read. The server itself refuses to start.
        warnings.extend(
            auth_settings
                .oidc
                .as_ref()
                .and_then(|oidc| oidc.lets_somebody_in(&people).err()),
        );
    }
    for warning in &warnings {
        tracing::warn!("{}: {warning}", cli.config.display());
    }
    if cli.check {
        let written = file
            .get("updates")
            .is_some_and(|updates| updates.get("keep_clients").is_some());
        let keeps = config.updates.keep_clients && state_settings.path.is_some();
        for note in notes(public_base.as_deref(), keeps && !written) {
            eprintln!("note: {}: {note}", cli.config.display());
        }
        for note in &said {
            eprintln!("note: {}: {note}", cli.config.display());
        }
    }
    let openid = config
        .openid_provider
        .as_ref()
        .map(|apps| Ok::<_, String>((apps.clone(), openid::secrets(apps)?)))
        .transpose()
        .map_err(anyhow::Error::msg)?;
    // The Studio's workflow files are read and checked now, so a typo in a
    // pointer stops `--check` and the start, not someone's first job.
    studio_settings(&config, &services).map_err(anyhow::Error::msg)?;
    if cli.check {
        for warning in &warnings {
            eprintln!("warning: {}: {warning}", cli.config.display());
        }
        println!("{}: configuration is valid", cli.config.display());
        return Ok(());
    }

    let listen = server.listen.clone();
    let limit = Duration::from_secs(http.timeout_seconds.max(1) + 1);
    let mut stores = paapeos_store::open(&state_settings)
        .map_err(|error| anyhow::anyhow!("[state]: {error}"))?;
    // Every event says which front end it came through, and the caller's
    // reason (ADR 22).
    stores.audit = paapeos_app::audit::stamped(stores.audit);
    if !stores.persistent {
        tracing::warn!(
            "[state] has no path: the audit log, the health history, the browser sessions, the event log, notifications and their subscriptions are kept in memory and lost on restart, and no device can be remembered"
        );
    }
    // Settings are laid over the file and checked. What does not fit the
    // file is left out, closed, and the server runs with the rest. An
    // unreadable roster cannot safely be served.
    let (loaded, ignored) = overlay(&cli, &policy, stores.state.as_ref()).await?;
    let wanted = match &ignored {
        Some(_) => loaded.overlay.people_only(),
        None => loaded.overlay.clone(),
    };
    let saved::InForce {
        settings: effective,
        settled,
        warnings,
    } = saved::in_force(&file, &file_settings, &wanted)
        .map_err(|error| does_not_fit(loaded.version, &error))?;
    for one in &settled.left_out {
        tracing::error!("{}: {}", cli.config.display(), left_out_of_it(one));
    }
    for warning in &warnings {
        tracing::warn!("{}: {warning}", cli.config.display());
    }
    let (command, key_file) = local::prepare(&state_settings, &server, &cli.config);
    let line = command.lines.first().map(|line| line.line.clone());
    if let Some(oidc) = &auth_settings.oidc {
        let empty = oidc.lets_somebody_in(&effective.people);
        // Accounts may have been given, and taken out again, in Settings:
        // what was changed there never keeps the server from starting.
        match (empty, loaded.overlay.people.is_empty()) {
            (Err(error), true) => anyhow::bail!("{error}"),
            (Err(error), false) => tracing::warn!("{error}"),
            (Ok(()), _) => {}
        }
    }
    let mut auth = auth
        .with_command(command)
        .with_sessions(
            // Answered from memory: a reverse proxy asks for the session at
            // every request to an application (ADR 85).
            Arc::new(KeptSessions::new(stores.sessions.clone())),
            stores.audit.clone(),
            stores.persistent,
        )
        .with_credentials(stores.state.clone(), stores.audit.clone())
        .with_passes(stores.state.clone(), stores.audit.clone())
        .with_passwords(stores.state.clone(), stores.audit.clone());
    // The people of the house: the file's, with the settings changed here
    // over them (ADR 44). Replaced at every save that applies.
    auth.set_roster(effective.people.clone());
    if let Some((config, provider)) = sso {
        tracing::info!(issuer = %config.issuer, "[auth.oidc] single sign-on is on");
        let sso = Sso::new(
            config,
            Arc::new(provider),
            stores.audit.clone(),
            stores.state.clone(),
        );
        sso.recall_accounts().await.map_err(|error| {
            anyhow::anyhow!("[auth.oidc]: the accounts people signed in with: {error}")
        })?;
        auth = auth.with_sso(sso);
    }
    if let (Some((apps, secrets)), Some(issuer)) = (openid, &public_base) {
        tracing::info!(%issuer, applications = apps.clients.len(), "[openid_provider] is on");
        let (state, audit) = (stores.state.clone(), stores.audit.clone());
        let openid = paapeos_app::openid::OpenId::new(issuer, apps, &secrets, state, audit)
            .map_err(anyhow::Error::msg)?;
        auth = auth.with_openid(openid);
    }
    // What a person removed or changed while the server was down held is
    // ended now, not only refused. After single sign-on is known, so that an
    // account taken out of the file is forgotten too, and does not sign in
    // again if its address is ever listed for somebody else (ADR 84).
    auth.reconcile_roster_access("settings").await;
    auth.remember_setup().await;
    auth.remember_passwords().await;
    match auth.mode() {
        AuthMode::Open => tracing::warn!(
            tokens = auth.token_count(),
            "[auth] mode is open: anyone who reaches this server reads every page, the inventory and the context for agents; actions still need an operator token"
        ),
        AuthMode::Token => tracing::info!(tokens = auth.token_count(), "[auth] mode is token"),
        AuthMode::Oidc => tracing::info!(tokens = auth.token_count(), "[auth] mode is oidc"),
    }
    if config.actions.restarts_on() {
        tracing::info!(
            scopes = ?config.actions.allowed_scopes,
            namespaces = ?config.actions.restart_namespaces,
            "operators may restart workloads"
        );
    }
    // The events the pool, the apps and the communications layer write
    // while an action of the catalog runs carry its operation's id (ADR 23).
    let tagged_audit = paapeos_app::actions::tagged(stores.audit.clone());
    // The event bus and the notification centre are always there; nobody is
    // subscribed to anything until they choose to be, so a server from
    // before 0.10 notifies nobody (ADR 15).
    let sections = SectionCatalog::new(config.sections.clone())
        .map_err(|error| anyhow::anyhow!("[[sections]]: {error}"))?;
    let bus = Arc::new(
        Bus::new(
            stores.events.clone(),
            Arc::new(SystemClock),
            config.events.retention,
            BUS_PLACES,
        )
        .await
        .map_err(|error| anyhow::anyhow!("[events]: {error}"))?,
    );
    let notifier = Arc::new(
        Notifier::new(
            bus.clone(),
            stores.notifications.clone(),
            Some(stores.apps.clone()),
        )
        .with_memory(stores.state.clone())
        .with_roster(auth.roster_handle()),
    );
    // Before anything is delivered (ADR 49).
    notifier.set_access(effective.config.access.clone());
    tokio::spawn(notifier.clone().run(Duration::from_secs(5)));
    let app_client = HttpAppClient::new(&http, env!("CARGO_PKG_VERSION"))
        .map_err(|error| anyhow::anyhow!("[http]: {error}"))?;
    let apps = Apps::new(
        stores.apps.clone(),
        tagged_audit.clone(),
        Arc::new(SystemClock),
        AppsSettings {
            platform: config.app_platform.clone(),
            sections: sections.clone(),
            adapters: registry::adapters(),
            services: effective
                .config
                .services
                .iter()
                .map(|s| s.id.clone())
                .collect(),
            core: env!("CARGO_PKG_VERSION")
                .parse()
                .map_err(|error| anyhow::anyhow!("the build's version: {error}"))?,
            limit,
            action_limit: ActionLimit::default(),
        },
    )
    .with_client(Arc::new(app_client))
    .with_events(bus.clone())
    .with_state(stores.state.clone());
    if config.app_platform.enabled {
        if !stores.persistent {
            tracing::warn!(
                "[app_platform] is on but [state] has no path: installed apps, their secrets, grants and manifest revisions are lost on restart, and every app must be installed again"
            );
        }
        tracing::info!(
            hosts = ?config.app_platform.allowed_hosts,
            "operators may install apps"
        );
    }
    let mut comms_built = None;
    if let Some(mut channels) = comms_channels {
        if !stores.persistent {
            tracing::warn!(
                "[comms] is on but [state] has no path: messages waiting in the outbox are lost on restart"
            );
        }
        for (name, entry) in &config.comms.channels {
            if entry.adapter == "centre" {
                let centre: Arc<dyn Channel> = Arc::new(
                    CentreChannel::new(stores.outbox.clone(), NOTIFICATIONS_KEPT)
                        .with_roster(auth.roster_handle()),
                );
                channels.insert(name.clone(), centre);
            }
        }
        let comms = Arc::new(
            Comms::new(
                stores.outbox.clone(),
                tagged_audit.clone(),
                Arc::new(SystemClock),
                // With the routes changed from paapeOS (ADR 30).
                effective.config.comms.clone(),
                channels,
            )
            .map_err(anyhow::Error::msg)?,
        );
        comms.set_language(effective.server.default_lang);
        comms.set_addresses(compose::addresses(effective.server.public_url.as_deref()));
        let found = comms
            .recover()
            .await
            .map_err(|error| anyhow::anyhow!("[comms]: {error}"))?;
        if found > 0 {
            tracing::warn!(
                found,
                "[comms]: deliveries were being handed over when the server stopped; those that may have gone are uncertain and wait for an operator"
            );
        }
        tracing::info!(
            channels = config.comms.channels.len(),
            routes = comms.settings().routes.len(),
            "the communications layer is on"
        );
        tokio::spawn(deliver_messages(comms.clone()));
        let relay = Arc::new(
            EventRelay::new(
                comms.clone(),
                bus.clone(),
                stores.state.clone(),
                Some(stores.apps.clone()),
            )
            .with_readers(notifier.readers().clone()),
        );
        tokio::spawn(relay.run(Duration::from_secs(5)));
        comms_built = Some(comms);
    }
    let private = PersonalNotices::new(
        notifier.clone(),
        stores.state.clone(),
        effective.server.default_lang,
    )
    .map_err(anyhow::Error::msg)?
    .with_comms(comms_built.clone());
    let apps = Arc::new(apps.with_personal_notices(private));
    if config.app_platform.enabled {
        tokio::spawn(apps_tick(apps.clone()));
    }
    let detector = measure(&stores.state, &bus, &effective.config).await;
    let mut pool_built = None;
    if config.pool.enabled {
        if !stores.persistent {
            tracing::warn!(
                "[pool] is on but [state] has no path: machines, credentials and tasks are lost on restart, and every machine must join again"
            );
        }
        let (pool_store, pool_audit) =
            publishing_pool(stores.pool.clone(), tagged_audit.clone(), bus.clone());
        let mut pool = Pool::new(
            pool_store,
            pool_audit,
            Arc::new(SystemClock),
            config.pool.clone(),
        )
        .with_artifacts(stores.artifacts.clone())
        .with_bundles(stores.bundles.clone())
        .with_detector(detector.clone());
        // Machines' package reports are kept only for updates (ADR 34),
        // under their own keys, never in the machines' records.
        if config.updates.enabled {
            pool = pool.with_package_reports(stores.state.clone());
        }
        // The one-line installers (ADR 43): the release is read and its
        // signature checked the first time a script is asked for.
        if config.pool.install.enabled {
            let install = &config.pool.install;
            let releases = paapeos_providers::releases::SignedReleases::trusting(
                install.releases.as_deref(),
                install.repository.as_deref(),
                &http.extra_ca_files,
            )
            .map_err(|error| anyhow::anyhow!("[pool.install]: {error}"))?;
            let version = install
                .version
                .clone()
                .unwrap_or_else(|| env!("CARGO_PKG_VERSION").to_string());
            tracing::info!(source = %releases.source(), %version, "the pool serves install scripts at /install and /install.ps1");
            pool = pool.with_installers(Arc::new(paapeos_app::pool::install::Installers::new(
                Arc::new(releases),
                version,
            )));
        }
        if let Some(runner) = cluster_runner {
            let options = RunnerOptions {
                pending_seconds: runner.settings().pending_seconds,
            };
            tracing::info!(
                namespace = %runner.settings().namespace,
                "the pool runs attempts as Kubernetes Jobs, and the cluster's nodes are machines of it"
            );
            pool = pool.with_runner(runner, options);
        }
        let pool = Arc::new(pool);
        let moved = pool
            .recover()
            .await
            .map_err(|error| anyhow::anyhow!("[pool]: {error}"))?;
        tracing::info!(
            profiles = config.pool.profiles.len(),
            recovered = moved,
            "the machine pool is on"
        );
        if pool.has_runner() {
            // What the cluster runs is reconciled before the scheduler's
            // first pass places anything.
            if let Err(error) = pool.sync_runner().await {
                tracing::warn!(%error, "the cluster runner's first pass failed");
            }
            tokio::spawn(run_on_the_cluster(pool.clone()));
        }
        tokio::spawn(schedule(pool.clone()));
        pool_built = Some(pool);
    }
    // What the server keeps for its devices is beside the state file; what a
    // stopped server left there is removed before a run it left is finished
    // or undone (ADR 59).
    let keeps_clients = config.updates.keep_clients && state_settings.path.is_some();
    let mut programs_built = None;
    if config.updates.enabled || keeps_clients {
        let programs = Arc::new(paapeos_app::updates::Programs::new(
            stores.state.clone(),
            paapeos_app::updates::Looks::new(stores.state.clone(), env!("CARGO_PKG_VERSION")),
            updates_indexes.clone(),
            state_settings.path.as_ref().map(|path| {
                let mut directory = path.clone().into_os_string();
                directory.push(".programs");
                directory.into()
            }),
        ));
        if let Err(error) = programs.sweep().await {
            tracing::warn!(%error, "[updates]: what was left of the programs kept was not removed");
        }
        if keeps_clients {
            tokio::spawn(keep_the_client(
                programs.clone(),
                Duration::from_secs(config.updates.index_hours.max(1) * 3600),
            ));
        }
        programs_built = Some(programs);
    }
    let mut updates_running = None;
    if let (true, Some(programs)) = (config.updates.enabled, &programs_built) {
        if !stores.persistent {
            tracing::warn!(
                "[updates] is on but [state] has no path: the journal of runs is lost on restart, so a run the server stopped in the middle cannot be finished or undone"
            );
        }
        let mut built = updates_built;
        let mut inventories = built.inventories;
        inventories.push((
            "paapeos".to_string(),
            Arc::new(paapeos_app::updates::ServerInventory::new(env!(
                "CARGO_PKG_VERSION"
            ))),
        ));
        if let Some(pool) = &pool_built {
            inventories.push((
                "pool".to_string(),
                Arc::new(paapeos_app::updates::PoolPackages::new(pool.clone())),
            ));
            // Only machines whose administrator allows it there (ADR 56).
            if config.updates.apply {
                built
                    .updaters
                    .push(Arc::new(paapeos_app::updates::MachineUpdater::new(
                        pool.clone(),
                    )));
            }
        }
        if apps.enabled() {
            inventories.push((
                "apps".to_string(),
                Arc::new(paapeos_app::updates::AppsInventory::new(apps.clone())),
            ));
        }
        inventories.push((
            "programs".to_string(),
            Arc::new(paapeos_app::updates::KeptPrograms(programs.clone())),
        ));
        let mut updaters = built.updaters;
        updaters.push(Arc::new(paapeos_app::updates::ProgramUpdater(
            programs.clone(),
        )));
        if let (true, Some(indexes)) = (apps.enabled(), &updates_indexes) {
            let looks =
                paapeos_app::updates::Looks::new(stores.state.clone(), env!("CARGO_PKG_VERSION"));
            updaters.push(Arc::new(paapeos_app::updates::AppUpdater::new(
                apps.clone(),
                looks,
                indexes.clone(),
            )));
        }
        let adapters = paapeos_app::updates::Adapters {
            inventories,
            registry: built.registry,
            indexes: updates_indexes,
            contents: built.contents,
            advisories: built.advisories,
            signals: built.signals,
            updaters,
            snapshots: built.snapshots,
            proposers: built.proposers,
            // The lab's health from the services as they are at start.
            lab: Some(Arc::new(paapeos_app::updates::ProvidersLab::new(
                registry::build(&effective.config.services, &http)
                    .map_err(anyhow::Error::msg)?
                    .0,
                limit,
            ))),
        };
        let mut updates = paapeos_app::updates::Updates::new(
            config.updates.clone(),
            adapters,
            stores.state.clone(),
            tagged_audit.clone(),
            Arc::new(SystemClock),
        )
        .with_version(env!("CARGO_PKG_VERSION"))
        .with_programs(programs.clone());
        if let Some(comms) = &comms_built {
            updates = updates.with_comms(comms.clone());
        }
        let updates = Arc::new(updates);
        let found = updates
            .recover()
            .await
            .map_err(|error| anyhow::anyhow!("[updates]: {error}"))?;
        if found > 0 {
            tracing::warn!(
                found,
                "[updates]: runs were going on when the server stopped; each is finished or undone now"
            );
        }
        tracing::info!(
            apply = config.updates.apply,
            sources = config.updates.sources.any(),
            "updates are on"
        );
        tokio::spawn(look_for_updates(updates.clone()));
        updates_running = Some(updates);
    }
    let runtime = Arc::new(Runtime {
        http: http.clone(),
        state_settings: state_settings.clone(),
        limit,
        state: stores.state.clone(),
        audit: stores.audit.clone(),
        history: stores.history.clone(),
        measures: stores.measures.clone(),
        study: stores.study.clone(),
        speedtest: Arc::new(paapeos_app::speedtest::SpeedTestHandle::new()),
        renewals: Arc::default(),
        auth,
        notifier,
        apps,
        comms: comms_built,
        pool: pool_built,
        detector: detector.clone(),
        programs: programs_built,
        updates: updates_running,
        app_platform: config.app_platform.enabled,
        settings: std::sync::OnceLock::new(),
        live: std::sync::OnceLock::new(),
        current: std::sync::RwLock::new(None),
    });
    let use_cases = paapeos_app::settings::Settings::new(
        stores.state.clone(),
        stores.audit.clone(),
        file,
        policy,
        Arc::new(Applier(runtime.clone())),
        loaded,
        ignored,
    );
    let _ = runtime
        .settings
        .set(Arc::new(use_cases.with_settled(settled)));
    let state = runtime.assemble(&effective).map_err(anyhow::Error::msg)?;
    // A reach written and not yet checked when the server stopped is put
    // back (ADR 33).
    tokio::spawn({
        let service = state.service.clone();
        async move { service.recover_reach().await }
    });
    // Health is sampled for the history and to tell what changed, only when
    // somebody could be told: otherwise the server asks the services nothing
    // between pages, as in 0.9.
    if samples_health(state_settings.retention().is_some(), &config) {
        tokio::spawn(sample_health(
            runtime.clone(),
            state_settings.sample_every(),
        ));
    }
    tokio::spawn(tell_who_asked(
        runtime.clone(),
        (state_settings.sample_every() * 2).min(REQUESTS_PERIOD),
    ));
    if config.networking.speedtest.enabled {
        tracing::info!(
            interval_minutes = config.networking.speedtest.interval_minutes,
            "the built-in speed test is on"
        );
        tokio::spawn(run_speedtests(runtime.clone(), runtime.speedtest.clone()));
    }
    let listener = tokio::net::TcpListener::bind(&listen)
        .await
        .with_context(|| format!("cannot listen on {listen}"))?;
    tracing::info!(%listen, version = env!("CARGO_PKG_VERSION"), "paapeOS is serving");
    if let Some(line) = line.filter(|_| runtime.auth.in_setup()) {
        let address = public_base.unwrap_or_else(|| format!("http://{listen}"));
        tracing::info!(%address, %line, "no administrator has signed in yet: open the address, then run the line on the server");
    }
    if let Ok(mut current) = runtime.current.write() {
        *current = Some(state.service.clone());
    }
    compose::read_ahead(&state.service);
    tokio::spawn(detector.run(Arc::new(paapeos_probe::Here::default())));
    tokio::spawn(renew_certificates(runtime.clone()));
    tokio::spawn(follow_arrivals(runtime.clone()));
    tokio::spawn(sweep_files(runtime.clone()));
    tokio::spawn(read_packages(runtime.clone()));
    let (router, live) = paapeos_web::live_router(state);
    let _ = runtime.live.set(live);
    // The peer's address tells a person approving a new device where the
    // request came from.
    let app = router.into_make_service_with_connect_info::<std::net::SocketAddr>();
    axum::serve(listener, app)
        .with_graceful_shutdown(stop)
        .await?;
    drop(key_file);
    Ok(())
}

/// What measures the network the server is on (ADR 94), with what was known of
/// it before. What cannot be read is measured again.
async fn measure(
    state: &Arc<dyn paapeos_core::ports::StateStore>,
    bus: &Arc<Bus>,
    config: &Config,
) -> Arc<Detector> {
    let mut detector = Detector::new(state.clone(), Arc::new(SystemClock)).with_events(bus.clone());
    // For a lab, which has no ten minutes between two rounds.
    let pause = std::env::var("PAAPEOS_MEASURE_PAUSE_SECONDS");
    if let Some(first) = pause.ok().and_then(|pause| pause.parse().ok()) {
        detector = detector.with_pace(Pace {
            first,
            ..Pace::default()
        });
    }
    if let Err(error) = detector.load().await {
        tracing::warn!(%error, "what was measured of the network is not read: it is measured again");
    }
    if let Err(error) = detector.set_rules(Rules::from(&config.network)).await {
        tracing::warn!(%error, "what was measured of the network is not forgotten yet");
    }
    Arc::new(detector)
}

/// Whether health and what needs attention are sampled in the background:
/// for the history (`[state] history_days` above 0), for the health events of
/// installed apps (`[app_platform] enabled`), or for a rule of
/// `[[comms.events]]` that sends one of the two (ADR 63).
fn samples_health(keeps_history: bool, config: &Config) -> bool {
    let sampled = |topic: &Topic| matches!(topic, Topic::Health | Topic::Attention);
    let sent = config.comms.enabled
        && config
            .comms
            .events
            .iter()
            .any(|rule| rule.topics.iter().any(sampled));
    keeps_history || config.app_platform.enabled || sent
}

/// The built-in speed test worker: one loop per server, woken every five
/// seconds and immediately when an operator queues a run. It asks the
/// service the router serves now for one tick; a tick runs at most one test
/// and returns at once when none is due or one is already running.
async fn run_speedtests(
    runtime: Arc<Runtime>,
    handle: Arc<paapeos_app::speedtest::SpeedTestHandle>,
) {
    loop {
        tokio::select! {
            () = handle.notified() => {}
            () = tokio::time::sleep(Duration::from_secs(5)) => {}
        }
        let Some(service) = runtime.service() else {
            continue;
        };
        if let Err(error) = service.speedtest_tick().await {
            tracing::warn!(%error, "the built-in speed test failed");
        }
    }
}

/// Renews the certificates paapeOS obtains itself (ADR 55): one loop per
/// server, once a minute and as soon as an operator asks. A tick asks nobody
/// while none is configured or due. It reads the service the router serves
/// now, so an entry added in Settings is taken up without a restart.
async fn renew_certificates(runtime: Arc<Runtime>) {
    loop {
        if let Some(service) = runtime.service() {
            if let Err(error) = service.renew_tick(time::now_unix()).await {
                tracing::warn!(%error, "certificates could not be renewed");
            }
        }
        tokio::select! {
            () = runtime.renewals.notified() => {}
            () = tokio::time::sleep(Duration::from_secs(60)) => {}
        }
    }
}

/// Searches for the subtitle somebody asked for with a title once the title
/// arrived (ADR 62): one loop per server, once a minute. A turn asks nobody
/// while no such title is waited for.
async fn follow_arrivals(runtime: Arc<Runtime>) {
    loop {
        if let Some(service) = runtime.service() {
            service.media_arrivals(time::now_unix()).await;
        }
        tokio::time::sleep(Duration::from_secs(60)).await;
    }
}

/// How often the trash of the sources of files is looked at.
const FILES_PERIOD: Duration = Duration::from_secs(6 * 3600);

/// Erases what has been in the trash of a source of files past its days, and
/// uploads nobody went on with (ADR 93): one loop per server. A turn asks
/// nothing of a source nobody writes.
async fn sweep_files(runtime: Arc<Runtime>) {
    loop {
        if let Some(service) = runtime.service() {
            service.sweep_files(time::now_unix()).await;
        }
        tokio::time::sleep(FILES_PERIOD).await;
    }
}

/// Samples the health of every service and what needs attention once per
/// cycle, for the history and the events, of the services served now.
async fn sample_health(runtime: Arc<Runtime>, every: Duration) {
    let mut ticker = tokio::time::interval(every);
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        ticker.tick().await;
        let Some(service) = runtime.service() else {
            continue;
        };
        if let Err(error) = service.sample_health(time::now_unix()).await {
            tracing::warn!(%error, "could not store the health history");
        }
    }
}

/// The longest the requests for films and series go without being looked at,
/// while somebody waits to be told of one.
const REQUESTS_PERIOD: Duration = Duration::from_secs(120);

/// Tells whoever asked for a title how it ends (ADR 63), by the services
/// served now. A look asks nobody while no request is remembered.
async fn tell_who_asked(runtime: Arc<Runtime>, every: Duration) {
    let mut ticker = tokio::time::interval(every);
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        ticker.tick().await;
        let Some(service) = runtime.service() else {
            continue;
        };
        if let Err(error) = service.media_requests_told().await {
            tracing::warn!(%error, "who asked for a title could not be told of it");
        }
    }
}

/// The overlay kept in the store and why its non-roster settings are ignored.
/// An unreadable overlay cannot establish the current roster.
async fn overlay(
    cli: &Cli,
    policy: &paapeos_core::settings::Policy,
    store: &dyn paapeos_core::ports::StateStore,
) -> anyhow::Result<(paapeos_core::settings::Version, Option<String>)> {
    let version = paapeos_app::settings::load(store).await.map_err(|error| {
        anyhow::anyhow!(
            "{error}; cannot establish the roster (paaped settings reset forgets the overlay)"
        )
    })?;
    if cli.ignore_settings {
        tracing::warn!("--ignore-settings: changes other than the roster are left out");
        Ok((
            version,
            Some("the server was started with --ignore-settings".to_string()),
        ))
    } else if !policy.enabled {
        Ok((
            version,
            Some("[settings] enabled = false in the file".to_string()),
        ))
    } else {
        Ok((version, None))
    }
}

/// Why the server does not start over settings that nothing can be left out
/// of any more.
fn does_not_fit(version: u64, error: &str) -> anyhow::Error {
    anyhow::anyhow!(
        "the users and rules saved in the server (settings, version {version}) do not fit this file: {error}. Correct the file, or forget every change made in Settings with `paaped settings reset`"
    )
}

/// What is told of a saved setting that does not fit the file.
fn left_out_of_it(one: &paapeos_core::settings::LeftOut) -> String {
    format!("a setting changed from paapeOS does not fit the file and is left out; the others are in force, and the access it gave is closed. {one}")
}

/// `paaped settings ...`: with the server stopped, on the store the file
/// names.
async fn settings_command(action: &SettingsAction, settings: &Settings) -> anyhow::Result<()> {
    match action {
        SettingsAction::Reset => {
            let stores = paapeos_store::open(&settings.state)
                .map_err(|error| anyhow::anyhow!("[state]: {error}"))?;
            anyhow::ensure!(
                stores.persistent,
                "[state] has no path: nothing is kept, so there is nothing to reset"
            );
            match paapeos_app::settings::reset(stores.state.as_ref(), "paaped settings reset")
                .await
                .map_err(anyhow::Error::msg)?
            {
                Some(version) => println!(
                    "the settings changed from paapeOS are forgotten (version {version}); the history is kept"
                ),
                None => println!("no setting was changed from paapeOS"),
            }
        }
    }
    Ok(())
}

/// How many publishes the event bus lets wait on the log at once.
const BUS_PLACES: usize = 64;

/// How often the comms worker looks for due deliveries when nothing woke
/// it.
const COMMS_PERIOD: Duration = Duration::from_secs(5);

/// Builds every channel of `[comms.channels]` an adapter of
/// `paapeos-providers` serves; the notification centre is added once the
/// store is open.
fn comms_channels(
    comms: &CommsSettings,
    http: &paapeos_providers::http::HttpSettings,
) -> Result<BTreeMap<String, Arc<dyn Channel>>, String> {
    let mut channels = BTreeMap::new();
    for (name, entry) in &comms.channels {
        if entry.adapter == "centre" {
            if !entry.options.is_empty() {
                return Err(format!(
                    "[comms.channels.{name}]: the centre adapter takes no options"
                ));
            }
        } else {
            channels.insert(
                name.clone(),
                paapeos_providers::comms::build(name, entry, http)?,
            );
        }
    }
    Ok(channels)
}

/// How often the outbox is pruned.
const PRUNE_PERIOD: Duration = Duration::from_secs(3600);

/// The comms worker's loop: a pass whenever a message was written, and at
/// least every [`COMMS_PERIOD`] for retries and held deliveries.
async fn deliver_messages(comms: Arc<Comms>) {
    let mut pruned: Option<std::time::Instant> = None;
    loop {
        // What settled long ago leaves the outbox, at most hourly
        // ([comms] outbox_days); a full batch is followed by another.
        if pruned.is_none_or(|at| at.elapsed() >= PRUNE_PERIOD) {
            match comms.prune().await {
                Ok(removed) => {
                    if removed > 0 {
                        tracing::info!(removed, "old messages left the outbox");
                    }
                    if removed < paapeos_app::comms::PRUNE_BATCH {
                        pruned = Some(std::time::Instant::now());
                    }
                }
                Err(error) => {
                    tracing::warn!(%error, "the outbox could not be pruned");
                    pruned = Some(std::time::Instant::now());
                }
            }
        }
        match comms.tick().await {
            Ok(report) if report != paapeos_app::comms::TickReport::default() => {
                tracing::debug!(?report, "the comms worker's pass");
            }
            Ok(_) => {}
            Err(error) => tracing::warn!(%error, "the comms worker's pass failed"),
        }
        comms.idle(COMMS_PERIOD).await;
    }
}

/// How often it is looked whether a repository of packages is due.
const PACKAGES_PERIOD: Duration = Duration::from_secs(60);

/// Reads the repositories of packages of the services served now, each when
/// its time has come (ADR 91).
async fn read_packages(runtime: Arc<Runtime>) {
    let mut ticker = tokio::time::interval(PACKAGES_PERIOD);
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        ticker.tick().await;
        let Some(service) = runtime.service() else {
            continue;
        };
        if let Err(error) = service.read_packages(time::now_unix()).await {
            tracing::warn!(%error, "what the repositories of packages hold could not be kept");
        }
    }
}

/// How often updates look whether a scan or a slot is due.
const UPDATES_PERIOD: Duration = Duration::from_secs(30);

/// Updates' loop: a scan when one is due, what the night or the window
/// holds, the monthly summary.
async fn look_for_updates(updates: Arc<paapeos_app::updates::Updates>) {
    let mut ticker = tokio::time::interval(UPDATES_PERIOD);
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        ticker.tick().await;
        updates.tick().await;
    }
}

/// After how long a client that could not be kept is tried again.
const CLIENT_RETRY: Duration = Duration::from_secs(3600);

/// Keeps the project's Android client at this server's version (ADR 86): at
/// start, then every `every`, and sooner while it could not be.
async fn keep_the_client(programs: Arc<paapeos_app::updates::Programs>, every: Duration) {
    let mut told = false;
    loop {
        let key = paapeos_app::screens::programs::ANDROID_KEY;
        let wait = match programs.keep_own(key).await {
            Ok(downloaded) => {
                if downloaded {
                    tracing::info!("the Android application of this version is kept for devices");
                }
                told = false;
                every
            }
            Err(error) => {
                // Once: a server with no way out would say it every hour.
                if !std::mem::replace(&mut told, true) {
                    tracing::warn!(%error, "[updates] keep_clients: the Android application is not kept here yet; /get leads to the project's release");
                }
                every.min(CLIENT_RETRY)
            }
        };
        tokio::time::sleep(wait).await;
    }
}

/// The apps' loop: health checks and their events, as each app declares.
async fn apps_tick(apps: Arc<Apps>) {
    let mut ticker = tokio::time::interval(Duration::from_secs(15));
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        ticker.tick().await;
        if let Err(error) = apps.tick().await {
            tracing::warn!(%error, "the apps' pass failed");
        }
    }
}

/// The scheduler's loop: a pass at every heartbeat period, or sooner when
/// something happened that may place a task (a submit, a report, a machine
/// that came back).
async fn schedule(pool: Arc<Pool>) {
    let period = Duration::from_secs(pool.settings().timing.heartbeat_seconds.max(1));
    loop {
        if let Err(error) = pool.tick().await {
            tracing::warn!(%error, "the scheduler's pass failed");
        }
        pool.idle(period).await;
    }
}

/// The cluster runner's loop: a pass at every heartbeat period, or sooner
/// when the scheduler placed work.
async fn run_on_the_cluster(pool: Arc<Pool>) {
    let period = Duration::from_secs(pool.settings().timing.heartbeat_seconds.max(1));
    loop {
        pool.runner_idle(period).await;
        match pool.sync_runner().await {
            Ok(report) if report != paapeos_app::pool::RunnerReport::default() => {
                tracing::debug!(?report, "the cluster runner's pass");
            }
            Ok(_) => {}
            Err(error) => tracing::warn!(%error, "the cluster runner's pass failed"),
        }
    }
}

/// Stops accepting connections on Ctrl-C or SIGTERM, so rolling updates are clean.
async fn shutdown() {
    let interrupt = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let terminate = async {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut signal) => {
                signal.recv().await;
            }
            Err(_) => std::future::pending::<()>().await,
        }
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();
    tokio::select! {
        _ = interrupt => {},
        _ = terminate => {},
    }
}

/// What still works in the configuration but should be rewritten, or
/// names something that is not there: `--check` prints these, the server
/// logs them at start. Never a reason to refuse to start.
fn config_warnings(
    config: &paapeos_core::config::Config,
    services: &[paapeos_core::service::ServiceInfo],
    keeps_state: bool,
) -> Vec<String> {
    let mut warnings = config.actions.deprecations();
    for source in config.actions.allowed_scopes.keys() {
        let runs_workloads = services.iter().any(|service| {
            &service.id == source
                && service
                    .capabilities
                    .contains(&paapeos_core::service::Capability::Cluster)
        });
        if !runs_workloads {
            warnings.push(format!(
                "[actions.allowed_scopes] names \"{source}\", which is not a service that runs workloads"
            ));
        }
    }
    for key in config.access.unmatched(&config.services, &config.apps) {
        warnings.push(format!(
            "[{key}] names nothing of this configuration: check how it is written"
        ));
    }
    warnings.extend(silent_rules(config, services));
    if !keeps_state && takes_requests(services) {
        warnings.push(
            "[state] has no path: who asked for a film or a series is forgotten when the server stops, and is then not told that it arrived"
                .to_owned(),
        );
    }
    warnings
}

/// What `--check` says of a configuration that is right and does more than it
/// did in an earlier version: nothing to repair here, but maybe elsewhere.
fn notes(public_base: Option<&str>, keeps_clients_unasked: bool) -> Vec<&'static str> {
    let mut notes = Vec::new();
    if public_base.is_some_and(|base| base.starts_with("https://")) {
        notes.push(
            "[server] public_url is https: programs and machine agents that call an http:// address are refused, and the reverse proxy must send X-Forwarded-Proto: https (since 0.16)",
        );
    }
    if keeps_clients_unasked {
        notes.push(
            "[updates] keep_clients is not set: the server downloads its own Android application from the project's release and keeps it (since 0.16); false turns it off",
        );
    }
    notes
}

/// Whether a service takes requests for films and series.
fn takes_requests(services: &[paapeos_core::service::ServiceInfo]) -> bool {
    services.iter().any(|service| {
        service
            .capabilities
            .contains(&paapeos_core::service::Capability::Requests)
    })
}

/// The rules of `[[comms.events]]` with a topic nothing here can publish, so
/// that nobody counts on a message that never comes.
fn silent_rules(
    config: &paapeos_core::config::Config,
    services: &[paapeos_core::service::ServiceInfo],
) -> Vec<String> {
    use paapeos_core::service::Capability;
    if !config.comms.enabled {
        return Vec::new();
    }
    let apps_on = config.app_platform.enabled;
    let sampled = services.iter().any(|service| {
        service.health_url.is_some() || service.capabilities.contains(&Capability::Files)
    });
    let watched = !services.is_empty()
        || !config.apps.is_empty()
        || !config.agents.is_empty()
        || !config.network.resolvers.is_empty();
    let why = |topic: &Topic| match topic {
        Topic::Health if !sampled && !apps_on => {
            Some("no service of [[services]] has an address to ask, and [app_platform] is off")
        }
        Topic::Attention if !watched => Some("nothing is configured to watch"),
        Topic::Tasks if !config.pool.enabled => Some("[pool] is off"),
        Topic::Media if !takes_requests(services) => {
            Some("no service of [[services]] takes requests for films and series")
        }
        Topic::Apps | Topic::App(_) if !apps_on => Some("[app_platform] is off"),
        _ => None,
    };
    let mut warnings = Vec::new();
    for (index, rule) in config.comms.events.iter().enumerate() {
        for topic in &rule.topics {
            if let Some(why) = why(topic) {
                warnings.push(format!(
                    "[[comms.events]] number {} names \"{topic}\", which nothing publishes: {why}",
                    index + 1
                ));
            }
        }
    }
    warnings
}

/// The Studio's configuration (ADR 29), with every workflow file read and
/// checked, and every workflow's generator a configured service.
fn studio_settings(
    config: &paapeos_core::config::Config,
    services: &[paapeos_core::service::ServiceInfo],
) -> Result<paapeos_app::studio::Studio, String> {
    use paapeos_core::service::Capability;
    use paapeos_core::studio::images::Workflow;
    let generators: Vec<&str> = services
        .iter()
        .filter(|service| service.capabilities.contains(&Capability::Images))
        .map(|service| service.id.as_str())
        .collect();
    let mut workflows = Vec::new();
    for declaration in &config.studio.images.workflows {
        let at = format!("[[studio.images.workflows]] {}", declaration.id);
        match &declaration.service {
            Some(service) if !generators.contains(&service.as_str()) => {
                return Err(format!(
                    "{at}: service \"{service}\" is not an image generator of [[services]]"
                ))
            }
            None if generators.len() > 1 => {
                return Err(format!(
                    "{at}: name its service: there are {} image generators",
                    generators.len()
                ))
            }
            _ => {}
        }
        let text = std::fs::read_to_string(&declaration.file).map_err(|error| {
            format!("{at}: cannot read {}: {error}", declaration.file.display())
        })?;
        workflows.push(
            Workflow::load(declaration.clone(), &text).map_err(|error| format!("{at}: {error}"))?,
        );
    }
    let videos = config.studio.videos.clone();
    if let Some(profile) = &videos.profile {
        if !config.pool.profiles.contains_key(profile) {
            return Err(format!(
                "[studio.videos] profile \"{profile}\" is not a [pool.profiles] profile"
            ));
        }
    }
    let games = config.studio.games.clone();
    if let Some(profile) = &games.profile {
        if !config.pool.profiles.contains_key(profile) {
            return Err(format!(
                "[studio.games] profile \"{profile}\" is not a [pool.profiles] profile"
            ));
        }
    }
    Ok(paapeos_app::studio::Studio {
        workflows,
        videos,
        games,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn unreadable_settings_do_not_fall_back_to_the_file_roster() {
        use paapeos_core::ports::StateStore;
        let cli = Cli::parse_from(["paaped"]);
        let policy = paapeos_core::settings::Policy::default();
        let store = paapeos_store::MemoryStore::default();
        let (version, ignored) = overlay(&cli, &policy, &store).await.unwrap();
        assert_eq!(version.version, 0);
        assert!(ignored.is_none());
        store
            .put(
                paapeos_app::settings::CURRENT_KEY,
                b"unreadable overlay".to_vec(),
            )
            .await
            .unwrap();
        assert!(overlay(&cli, &policy, &store).await.is_err());
        let ignore = Cli::parse_from(["paaped", "--ignore-settings"]);
        assert!(overlay(&ignore, &policy, &store).await.is_err());
    }

    #[test]
    fn check_warns_about_the_older_key_and_a_source_that_runs_nothing() {
        let raw = "[[services]]\nid = \"cluster\"\nadapter = \"kubernetes\"\nurl = \"https://192.0.2.10:6443\"\n\
                   [[services]]\nid = \"alerts\"\nadapter = \"alertmanager\"\nurl = \"http://192.0.2.11:9093\"\n\
                   [actions]\nrestart_namespaces = [\"web\"]\n\
                   [actions.allowed_scopes]\ncluster = [\"web\"]\nalerts = [\"x\"]\n";
        let config = Config::from_toml(raw).unwrap();
        let (_, services) = registry::build(
            &config.services,
            &paapeos_providers::http::HttpSettings::default(),
        )
        .unwrap();
        let warnings = config_warnings(&config, &services, true);
        assert_eq!(warnings.len(), 2, "{warnings:?}");
        assert!(warnings[0].contains("restart_namespaces is deprecated"));
        assert!(warnings[1].contains("\"alerts\""));
        let clean = Config::from_toml(
            "[[services]]\nid = \"cluster\"\nadapter = \"kubernetes\"\nurl = \"https://192.0.2.10:6443\"\n[actions.allowed_scopes]\ncluster = [\"web\"]\n",
        )
        .unwrap();
        let (_, services) = registry::build(
            &clean.services,
            &paapeos_providers::http::HttpSettings::default(),
        )
        .unwrap();
        assert!(config_warnings(&clean, &services, true).is_empty());
    }

    #[test]
    fn check_says_what_means_more_than_it_did() {
        assert!(notes(None, false).is_empty());
        assert!(notes(Some("http://192.0.2.10:8080"), false).is_empty());
        let both = notes(Some("https://paapeos.homelab.example"), true);
        assert!(both[0].contains("X-Forwarded-Proto: https"));
        assert!(both[1].contains("keep_clients"));
    }

    #[test]
    fn check_warns_about_rules_of_access() {
        let config = Config::from_toml(
            "[[apps]]\nname = \"Wiki\"\nurl = \"https://wiki.example.org\"\n\
             [access.links.wiki]\n[access.services.diray]\n",
        )
        .unwrap();
        let warnings = config_warnings(&config, &[], true);
        assert_eq!(warnings.len(), 1, "{warnings:?}");
        assert!(warnings[0].contains("[access.services.diray]"));
        // Installed apps are not in the configuration, so nothing tells a
        // rule of one that is not there.
        let config = Config::from_toml("[access.apps.garden]\n").unwrap();
        assert!(config_warnings(&config, &[], true).is_empty());
    }

    #[test]
    fn check_warns_about_a_rule_that_never_sends() {
        let rule = "[comms]\nenabled = true\n[comms.channels.inbox]\nadapter = \"centre\"\n\
                    [[comms.routes]]\nchannels = [\"inbox\"]\n\
                    [[comms.events]]\ntopics = [\"health\", \"attention\", \"tasks\", \"apps\", \"actions\"]\nto = [\"ana\"]\n";
        let warnings = config_warnings(&Config::from_toml(rule).unwrap(), &[], true);
        assert_eq!(warnings.len(), 4, "{warnings:?}");
        assert!(warnings[0].contains("number 1 names \"health\""));
        assert!(warnings[2].contains("[pool] is off"));
        let watched = format!(
            "{rule}[pool]\nenabled = true\n[app_platform]\nenabled = true\n\
             [[apps]]\nname = \"Wiki\"\nurl = \"https://wiki.example.org\"\n"
        );
        let warnings = config_warnings(&Config::from_toml(&watched).unwrap(), &[], true);
        assert!(warnings.is_empty(), "{warnings:?}");
        let off = rule.replace("enabled = true", "enabled = false");
        assert!(config_warnings(&Config::from_toml(&off).unwrap(), &[], true).is_empty());
    }

    #[test]
    fn health_is_sampled_only_when_something_could_be_told() {
        let mut config = Config::default();
        assert!(
            !samples_health(false, &config),
            "with no history and no apps the server asks nothing in the background, as in 0.9"
        );
        assert!(samples_health(true, &config));
        config.app_platform.enabled = true;
        assert!(samples_health(false, &config));
        config.app_platform.enabled = false;
        for (topic, sampled) in [("health", true), ("attention", true), ("actions", false)] {
            let rule = format!("events = [{{ topics = [\"{topic}\"], to = [\"ana\"] }}]\n");
            config.comms = toml::from_str(&format!("enabled = true\n{rule}")).unwrap();
            assert_eq!(samples_health(false, &config), sampled, "{topic}");
            config.comms.enabled = false;
            assert!(!samples_health(false, &config), "nothing is sent");
        }
    }

    #[test]
    fn comms_channels_are_built_and_checked_before_the_start() {
        let http = paapeos_providers::http::HttpSettings::default();
        let parse = |raw: &str| -> CommsSettings { toml::from_str(raw).unwrap() };
        let built = comms_channels(
            &parse(
                "enabled = true\n[channels.mail]\nadapter = \"smtp\"\nhost = \"mail.example.com\"\nfrom = \"lab@example.com\"\n[channels.inbox]\nadapter = \"centre\"\n",
            ),
            &http,
        )
        .unwrap();
        assert!(built.contains_key("mail"));
        assert!(
            !built.contains_key("inbox"),
            "the centre is added once the store is open"
        );
        let missing = comms_channels(
            &parse(
                "[channels.hook]\nadapter = \"webhook\"\nurl = \"https://hooks.example.com/x\"\nsecret_file = \"/nonexistent/paapeos/secret\"\n",
            ),
            &http,
        )
        .err()
        .unwrap();
        assert!(missing.contains("secret_file"), "{missing}");
        let private = comms_channels(
            &parse("[channels.hook]\nadapter = \"push\"\nurl = \"https://10.0.0.10/\"\n"),
            &http,
        )
        .err()
        .unwrap();
        assert!(private.contains("private"), "{private}");
        assert!(comms_channels(
            &parse("[channels.inbox]\nadapter = \"centre\"\nkeep = 5\n"),
            &http
        )
        .is_err());
    }
}
