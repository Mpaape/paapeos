//! The command line, as `clap` reads it.

use clap::{Args, Parser, Subcommand};
use clap_complete::Shell;
use paapeos_core::model::{Module, WorkloadKind, WorkloadRef};
use paapeos_core::presentation::i18n::Lang;
use std::path::PathBuf;

/// paapeos: the state of a home lab, from a paapeOS server, in a terminal.
///
/// Every command reads the server's JSON API. `--json` prints exactly what
/// the server sent, for scripts and agents; without it, the same screens as
/// the web interface are drawn as text.
#[derive(Debug, Parser)]
#[command(
    name = "paapeos",
    version,
    propagate_version = true,
    max_term_width = 100
)]
pub struct Cli {
    /// Options every command takes.
    #[command(flatten)]
    pub global: Global,
    /// What to do.
    #[command(subcommand)]
    pub command: Command,
}

/// Options every command takes. Each also has an environment variable, and
/// most a key in the configuration file; the command line wins.
#[derive(Debug, Clone, Args)]
pub struct Global {
    /// The server's address, such as `https://paapeos.homelab.example`.
    #[arg(long, global = true, env = "PAAPEOS_URL", value_name = "URL")]
    pub url: Option<String>,
    /// An API token. Prefer `--token-file`, `--token-cmd` or `paapeos login`:
    /// a token on the command line shows in the process list.
    #[arg(
        long,
        global = true,
        env = "PAAPEOS_TOKEN",
        hide_env_values = true,
        value_name = "TOKEN"
    )]
    pub token: Option<String>,
    /// A file whose first line is the API token.
    #[arg(long, global = true, env = "PAAPEOS_TOKEN_FILE", value_name = "PATH")]
    pub token_file: Option<PathBuf>,
    /// A command that prints the API token, such as a password manager's
    /// command line. Run by the system shell.
    #[arg(long, global = true, env = "PAAPEOS_TOKEN_CMD", value_name = "COMMAND")]
    pub token_cmd: Option<String>,
    /// The configuration file [default: config.toml in the user's
    /// configuration directory, under paapeos/].
    #[arg(long, global = true, env = "PAAPEOS_CONFIG", value_name = "PATH")]
    pub config: Option<PathBuf>,
    /// An extra certificate authority (PEM) to trust, such as an internal CA.
    #[arg(long, global = true, env = "PAAPEOS_CA_CERT", value_name = "PATH")]
    pub ca_cert: Option<PathBuf>,
    /// Time limit for each request, in seconds [default: 10].
    #[arg(long, global = true, env = "PAAPEOS_TIMEOUT", value_name = "SECONDS")]
    pub timeout: Option<u64>,
    /// Print the server's JSON instead of text.
    #[arg(long, global = true)]
    pub json: bool,
    /// The language of text and screens: en, es or pt [default: from the
    /// configuration, then LANG, then en].
    #[arg(long, global = true, env = "PAAPEOS_LANG", value_parser = parse_lang, value_name = "LANG")]
    pub lang: Option<Lang>,
    /// No colours. Also when `NO_COLOR` is set, `TERM` is `dumb` or the
    /// output is not a terminal.
    #[arg(long, global = true)]
    pub no_color: bool,
}

fn parse_lang(text: &str) -> Result<Lang, String> {
    Lang::parse(text).ok_or_else(|| format!("{text:?} is not one of en, es, pt"))
}

/// Every command.
#[derive(Debug, Clone, Subcommand)]
pub enum Command {
    /// Overall health and what needs attention (the overview).
    #[command(visible_alias = "overview")]
    Status,
    /// Every web app, with whether it answers.
    Apps,
    /// Machines, cluster nodes, workloads and scheduled jobs.
    Infra,
    /// Filesystems, pools, disks, claims and replicated volumes.
    Storage,
    /// Firing alerts and health checks.
    Monitoring,
    /// Media libraries, playback, downloads and requests.
    Media,
    /// Repositories on the code hosts.
    Code,
    /// Models served and published.
    Ml,
    /// Whether the password vault answers. Never secrets.
    Vault,
    /// AI agents and the workloads that run them.
    Agents,
    /// Every name as each DNS server resolves it, load balancers, ingresses.
    #[command(visible_alias = "network")]
    Dns,
    /// The service map: every registered service and its health.
    Services,
    /// Machines and devices as the owner declared them.
    Inventory,
    /// Kinds of service the server can talk to, with their options.
    Adapters,
    /// The Markdown document for agents: notes, then the live state.
    Context,
    /// Only the alerts firing now.
    Alerts,
    /// The audit log, newest first.
    Audit {
        /// How many events, at most.
        #[arg(long, default_value_t = 50)]
        limit: usize,
    },
    /// One service's health samples, newest first.
    History {
        /// The service's id, as `paapeos services` lists it.
        service: String,
        /// How many samples, at most.
        #[arg(long, default_value_t = 30)]
        limit: usize,
    },
    /// Who the server thinks you are.
    Whoami,
    /// Browsers and devices signed in to the server: list them, or revoke
    /// one.
    Sessions {
        /// What to do with them.
        #[command(subcommand)]
        action: SessionsAction,
    },
    /// Every route the server answers.
    Routes,
    /// The server's name and version.
    Version,
    /// Whether the server is alive (its liveness probe, no token needed).
    Ping,
    /// Rolling restart of a workload. Asks first; operator token only; audited.
    Restart {
        /// `namespace/kind/name`, such as `web/deployment/site`.
        #[arg(value_parser = parse_target, value_name = "NS/KIND/NAME")]
        target: Target,
        /// Do not ask for confirmation.
        #[arg(long, short = 'y')]
        yes: bool,
    },
    /// Call one MCP tool, for agents that cannot speak MCP. Without a tool,
    /// list the tools and what they take.
    Call {
        /// The tool's name, such as `infra` or `restart_workload`.
        tool: Option<String>,
        /// Its arguments as a JSON object, such as
        /// '{"namespace":"web","kind":"Deployment","name":"site"}'.
        arguments: Option<String>,
    },
    /// Save the server address and a credential in the configuration file.
    ///
    /// In a terminal, with no token given, this device is approved from
    /// another one where you are signed in: it shows a code and a link, and
    /// waits (`--device` does so anywhere). A token from `--token`,
    /// `PAAPEOS_TOKEN`, `--token-file` or standard input is used as before,
    /// and `--prompt` asks for one. With `--token-cmd`, the command is saved
    /// instead of the token. It is checked against the server before
    /// anything is written.
    Login {
        /// Approve this device from another one where you are signed in,
        /// even when a token is given or nobody is at a terminal.
        #[arg(long, conflicts_with = "prompt")]
        device: bool,
        /// Ask for an API token at a hidden prompt.
        #[arg(long)]
        prompt: bool,
    },
    /// Remove the token from the configuration file.
    Logout,
    /// One module's screen, drawn as text (or its blocks with `--json`).
    Ui {
        /// overview, apps, media, code, agents, network, infra, storage,
        /// monitoring, ml, vault or services.
        #[arg(value_parser = parse_module, value_name = "MODULE")]
        module: Module,
    },
    /// The interactive terminal interface.
    Tui {
        /// Seconds between refreshes of the open module [default: 15].
        #[arg(long, value_name = "SECONDS")]
        interval: Option<u64>,
        /// Let the mouse select modules and scroll.
        #[arg(long)]
        mouse: bool,
        /// The module to open first.
        #[arg(long, value_parser = parse_module, value_name = "MODULE")]
        module: Option<Module>,
    },
    /// Print a shell completion script.
    Completions {
        /// bash, zsh, fish, powershell or elvish.
        shell: Shell,
    },
}

/// What `paapeos sessions` does.
#[derive(Debug, Clone, Subcommand)]
pub enum SessionsAction {
    /// Every signed-in browser and device the token may see: all of them
    /// for an operator token, the token's own otherwise. Never a secret.
    List,
    /// Sign one browser or device out at its next request; the others stay
    /// signed in. Audited.
    Revoke {
        /// The session's id, as `paapeos sessions list` shows it.
        id: String,
    },
}

/// A workload to restart.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    /// Its kind.
    pub kind: WorkloadKind,
    /// Its namespace and name.
    pub workload: WorkloadRef,
}

impl std::fmt::Display for Target {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{}/{}/{}",
            self.workload.namespace,
            self.kind.as_str().to_ascii_lowercase(),
            self.workload.name
        )
    }
}

/// Reads `namespace/kind/name`.
///
/// # Errors
///
/// A sentence for people when the text has not three parts or the kind is
/// not a workload that can restart.
pub fn parse_target(text: &str) -> Result<Target, String> {
    let parts: Vec<&str> = text.split('/').collect();
    let [namespace, kind, name] = parts.as_slice() else {
        return Err(format!(
            "{text:?}: expected namespace/kind/name, such as web/deployment/site"
        ));
    };
    if namespace.is_empty() || name.is_empty() {
        return Err(format!(
            "{text:?}: the namespace and the name cannot be empty"
        ));
    }
    let kind = kind.parse::<WorkloadKind>().map_err(|e| e.to_string())?;
    Ok(Target {
        kind,
        workload: WorkloadRef {
            namespace: (*namespace).to_string(),
            name: (*name).to_string(),
        },
    })
}

/// Reads a module's slug.
///
/// # Errors
///
/// A sentence listing the modules when the slug is not one.
pub fn parse_module(text: &str) -> Result<Module, String> {
    Module::from_slug(&text.to_ascii_lowercase()).ok_or_else(|| {
        let all: Vec<&str> = Module::ALL.iter().map(|m| m.slug()).collect();
        format!("{text:?} is not a module: {}", all.join(", "))
    })
}

impl Command {
    /// The module whose screen and JSON this command shows, if any.
    #[must_use]
    pub fn module(&self) -> Option<Module> {
        Some(match self {
            Command::Status => Module::Overview,
            Command::Apps => Module::Apps,
            Command::Infra => Module::Infra,
            Command::Storage => Module::Storage,
            Command::Monitoring => Module::Monitoring,
            Command::Media => Module::Media,
            Command::Code => Module::Code,
            Command::Ml => Module::Ml,
            Command::Vault => Module::Vault,
            Command::Agents => Module::Agents,
            Command::Dns => Module::Network,
            Command::Services => Module::Services,
            _ => return None,
        })
    }
}

/// The command that shows a module, as typed on the command line.
#[must_use]
pub fn module_command(module: Module) -> &'static str {
    match module {
        Module::Overview => "status",
        Module::Network => "dns",
        other => other.slug(),
    }
}

/// The JSON API path of a module's data.
#[must_use]
pub fn module_api_path(module: Module) -> String {
    format!("api/v1/{}", module.slug())
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;

    fn parse(args: &[&str]) -> Cli {
        Cli::try_parse_from(std::iter::once("paapeos").chain(args.iter().copied())).unwrap()
    }

    #[test]
    fn the_command_line_is_consistent() {
        Cli::command().debug_assert();
    }

    #[test]
    fn global_options_go_anywhere() {
        let cli = parse(&[
            "infra",
            "--json",
            "--lang",
            "pt-BR",
            "--url",
            "https://x.example",
        ]);
        assert!(cli.global.json);
        assert_eq!(cli.global.lang, Some(Lang::Pt));
        assert_eq!(cli.global.url.as_deref(), Some("https://x.example"));
        assert!(matches!(cli.command, Command::Infra));
        assert!(Cli::try_parse_from(["paapeos", "infra", "--lang", "de"]).is_err());
    }

    #[test]
    fn restart_reads_namespace_kind_and_name() {
        let cli = parse(&["restart", "web/Deployment/site", "--yes"]);
        let Command::Restart { target, yes } = cli.command else {
            panic!("not restart");
        };
        assert!(yes);
        assert_eq!(target.kind, WorkloadKind::Deployment);
        assert_eq!(target.to_string(), "web/deployment/site");
        assert!(parse_target("web/site").is_err());
        assert!(parse_target("web/pod/site").is_err());
        assert!(parse_target("/deployment/site").is_err());
        assert!(parse_target("a/b/c/d").is_err());
    }

    #[test]
    fn modules_and_their_commands() {
        assert_eq!(parse_module("ML"), Ok(Module::Ml));
        assert!(parse_module("nope").unwrap_err().contains("overview"));
        let cli = parse(&["network"]);
        assert_eq!(cli.command.module(), Some(Module::Network));
        assert_eq!(module_command(Module::Network), "dns");
        assert_eq!(module_command(Module::Overview), "status");
        for module in Module::ALL {
            let cli = parse(&[module_command(module)]);
            assert_eq!(cli.command.module(), Some(module));
        }
    }

    #[test]
    fn call_takes_an_optional_tool_and_arguments() {
        let cli = parse(&["call"]);
        assert!(matches!(cli.command, Command::Call { tool: None, .. }));
        let cli = parse(&["call", "restart_workload", "{\"a\":1}"]);
        let Command::Call { tool, arguments } = cli.command else {
            panic!("not call");
        };
        assert_eq!(tool.as_deref(), Some("restart_workload"));
        assert_eq!(arguments.as_deref(), Some("{\"a\":1}"));
    }

    #[test]
    fn sessions_list_and_revoke_one() {
        assert!(matches!(
            parse(&["sessions", "list"]).command,
            Command::Sessions {
                action: SessionsAction::List
            }
        ));
        match parse(&["sessions", "revoke", "0123abcd"]).command {
            Command::Sessions {
                action: SessionsAction::Revoke { id },
            } => assert_eq!(id, "0123abcd"),
            other => panic!("unexpected {other:?}"),
        }
        assert!(Cli::try_parse_from(["paapeos", "sessions", "revoke"]).is_err());
    }

    #[test]
    fn login_approves_this_device_or_asks_for_a_token() {
        assert!(matches!(
            parse(&["login"]).command,
            Command::Login {
                device: false,
                prompt: false
            }
        ));
        assert!(matches!(
            parse(&["login", "--device"]).command,
            Command::Login { device: true, .. }
        ));
        assert!(matches!(
            parse(&["login", "--prompt"]).command,
            Command::Login { prompt: true, .. }
        ));
        assert!(Cli::try_parse_from(["paapeos", "login", "--device", "--prompt"]).is_err());
    }

    #[test]
    fn completions_name_every_shell() {
        for shell in ["bash", "zsh", "fish", "powershell"] {
            assert!(Cli::try_parse_from(["paapeos", "completions", shell]).is_ok());
        }
    }
}
