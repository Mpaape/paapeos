//! `paaped approve`: lets a device in from the server itself, for whoever
//! may run a command as the server's account (ADR 86). It is how the first
//! administrator of a new server gets in, and how one comes back when no
//! device is signed in.
//!
//! The server makes a key at every start and writes it where only its own
//! account reads it; the command reads the same configuration, finds the key
//! there and calls the server on this machine. This file also works out how
//! the server is installed, so that its pages show the whole line to run.

use anyhow::Context;
use paapeos_core::model::Role;
use paapeos_core::presentation::i18n::{I18n, Lang};
use paapeos_core::settings::Version;
use paapeos_store::StateSettings;
use paapeos_web::auth::{CommandLine, Installation, ServerCommand};
use paapeos_web::local::{
    AnswerBody, ApproveBody, Asks, PasswordBody, SecondFactorOff, SecondFactorOffBody, Standing,
    User, PREFIX, SCHEME,
};
use paapeos_web::ServerSettings;
use std::fmt::Write as _;
use std::io::{BufRead, IsTerminal, Write as _};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Where the configuration is unless it is said.
pub(crate) const DEFAULT_CONFIG: &str = "/etc/paapeos/config.toml";
/// The environment variable that says where it is.
const CONFIG_VARIABLE: &str = "PAAPEOS_CONFIG";
/// How long the command waits for a request to come.
const PATIENCE: Duration = Duration::from_secs(300);
/// How often it looks.
const LOOK_EVERY: Duration = Duration::from_secs(2);

// ------------------------------------------------------- the server's side

/// The key's file: written at start, removed when the server stops cleanly.
pub(crate) struct KeyFile {
    path: PathBuf,
}

impl Drop for KeyFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

/// Where the key is: beside the state file or, without one, among the
/// system's temporary files, named after the port.
fn key_path(state: &StateSettings, listen: &str) -> PathBuf {
    match &state.path {
        Some(path) => path.with_file_name("local.key"),
        None => {
            let port = listen.rsplit(':').next().unwrap_or("8080");
            std::env::temp_dir().join(format!("paapeos-{port}.key"))
        }
    }
}

/// Writes `key` in a new file that only this account reads. What was there,
/// a stopped server's key or somebody else's link, is not followed.
fn write_key(path: &Path, key: &str) -> std::io::Result<()> {
    match std::fs::remove_file(path) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path)?.write_all(key.as_bytes())
}

/// Makes the key of this run and writes it, and works out the lines to show.
/// A key that cannot be written leaves the command unanswered, and the server
/// says so once.
pub(crate) fn prepare(
    state: &StateSettings,
    server: &ServerSettings,
    config: &Path,
) -> (ServerCommand, Option<KeyFile>) {
    let path = key_path(state, &server.listen);
    let key = paapeos_web::auth::local_key();
    let written = match &key {
        Some(key) => write_key(&path, key).map_err(|error| error.to_string()),
        None => Err("no randomness available".to_string()),
    };
    let own_address = address_of(&server.listen)
        .map(|address| address.ip())
        .filter(|address| !address.is_unspecified() && !address.is_loopback());
    let command = |key| ServerCommand {
        key,
        own_address,
        lines: lines(&Surroundings::here(), config),
    };
    match written {
        Ok(()) => (command(key), Some(KeyFile { path })),
        Err(error) => {
            tracing::warn!(path = %path.display(), %error, "the key of `paaped approve` could not be written: nobody can be let in from the server itself");
            (command(None), None)
        }
    }
}

/// What tells how this server is installed.
#[derive(Debug, Default)]
struct Surroundings {
    /// The namespace, in a cluster.
    namespace: Option<String>,
    /// The name of this container or pod.
    host: Option<String>,
    /// The program that runs containers here, when one does.
    container: Option<&'static str>,
    /// Whether the environment says where the configuration is, for a command
    /// run in the same container too.
    config_in_environment: bool,
    /// Where this program is, on a system whose terminals do not find it by
    /// its name.
    program: Option<PathBuf>,
}

impl Surroundings {
    fn here() -> Surroundings {
        const NAMESPACE: &str = "/var/run/secrets/kubernetes.io/serviceaccount/namespace";
        let in_cluster = std::env::var_os("KUBERNETES_SERVICE_HOST").is_some();
        let cgroup = std::fs::read_to_string("/proc/1/cgroup").unwrap_or_default();
        Surroundings {
            namespace: std::fs::read_to_string(NAMESPACE)
                .ok()
                .map(|name| name.trim().to_string())
                .filter(|name| !name.is_empty())
                // The account's files are not mounted: the reader fills it in.
                .or_else(|| in_cluster.then(|| "<namespace>".to_string())),
            host: std::env::var("HOSTNAME")
                .ok()
                .or_else(|| std::fs::read_to_string("/etc/hostname").ok())
                .map(|name| name.trim().to_string())
                .filter(|name| !name.is_empty()),
            container: if Path::new("/run/.containerenv").exists() {
                Some("podman")
            } else if Path::new("/.dockerenv").exists() || cgroup.contains("docker") {
                Some("docker")
            } else {
                None
            },
            config_in_environment: std::env::var_os(CONFIG_VARIABLE).is_some(),
            // The installer puts it in Program Files, which no terminal
            // searches; elsewhere it is in a directory that all do.
            program: std::env::current_exe().ok().filter(|_| cfg!(windows)),
        }
    }
}

/// The workload a pod belongs to, from the pod's own name: a deployment adds
/// two suffixes of its own, a stateful set a number.
fn workload(pod: &str) -> String {
    /// The letters a cluster makes names from.
    const LETTERS: &str = "bcdfghjklmnpqrstvwxz2456789";
    let made = |part: &str, lengths: std::ops::RangeInclusive<usize>| {
        lengths.contains(&part.len()) && part.chars().all(|c| LETTERS.contains(c))
    };
    if let Some((rest, last)) = pod.rsplit_once('-') {
        if let Some((name, set)) = rest.rsplit_once('-') {
            if made(last, 5..=5) && made(set, 6..=10) {
                return format!("deploy/{name}");
            }
        }
        if !last.is_empty() && last.chars().all(|c| c.is_ascii_digit()) {
            return format!("statefulset/{rest}");
        }
    }
    format!("pod/{pod}")
}

/// `path` as a terminal takes it: whole, whatever directory it is in, and in
/// quotes when it holds a space.
fn typed(path: &Path) -> String {
    let whole = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    let text = whole.display().to_string();
    let text = text.strip_prefix(r"\\?\").unwrap_or(&text);
    if text.contains(char::is_whitespace) {
        format!("\"{text}\"")
    } else {
        text.to_string()
    }
}

/// The line for each kind of installation, this server's first and exact.
fn lines(here: &Surroundings, config: &Path) -> Vec<CommandLine> {
    let elsewhere = config != Path::new(DEFAULT_CONFIG);
    let approve = |inside_same: bool| {
        let program = match here.program.as_deref().filter(|_| !inside_same).map(typed) {
            // PowerShell runs a quoted text only when told to.
            Some(program) if program.starts_with('"') => format!("& {program}"),
            Some(program) => program,
            None => "paaped".to_string(),
        };
        if elsewhere && !(inside_same && here.config_in_environment) {
            format!("{program} --config {} approve", typed(config))
        } else {
            format!("{program} approve")
        }
    };
    let host = here.host.as_deref();
    let own = match (&here.namespace, here.container, host) {
        (Some(namespace), _, Some(pod)) => CommandLine {
            on: Installation::Cluster,
            line: format!(
                "kubectl exec -it -n {namespace} {} -- {}",
                workload(pod),
                approve(true)
            ),
        },
        (None, Some(engine), Some(name)) => CommandLine {
            on: Installation::Container,
            line: format!("{engine} exec -it {name} {}", approve(true)),
        },
        _ => CommandLine {
            on: Installation::Service,
            line: if cfg!(windows) {
                approve(false)
            } else {
                format!("sudo {}", approve(false))
            },
        },
    };
    let usual = [
        (
            Installation::Cluster,
            "kubectl exec -it -n paapeos deploy/paapeos -- paaped approve",
        ),
        (
            Installation::Container,
            "docker exec -it paapeos paaped approve",
        ),
        (Installation::Service, "sudo paaped approve"),
    ];
    let others = usual
        .into_iter()
        .filter(|(on, _)| *on != own.on)
        .map(|(on, line)| CommandLine {
            on,
            line: line.to_string(),
        });
    std::iter::once(own.clone()).chain(others).collect()
}

// ------------------------------------------------------ the command's side

/// `listen` as an address; a name such as `localhost` is this machine.
fn address_of(listen: &str) -> Option<SocketAddr> {
    listen.parse().ok().or_else(|| {
        let port = listen.rsplit(':').next()?.parse().ok()?;
        Some(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), port))
    })
}

/// Where the server of this configuration answers on this machine.
fn base(listen: &str) -> Option<String> {
    let mut address = address_of(listen)?;
    if address.ip().is_unspecified() {
        address.set_ip(match address.ip() {
            IpAddr::V4(_) => IpAddr::V4(Ipv4Addr::LOCALHOST),
            IpAddr::V6(_) => IpAddr::V6(Ipv6Addr::LOCALHOST),
        });
    }
    Some(format!("http://{address}"))
}

/// How the command ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum End {
    Approved = 0,
    Refused = 1,
    /// Something has to be said on the command line.
    Incomplete = 2,
}

/// The command's sentences.
struct Say {
    i18n: I18n,
    lang: Lang,
}

impl Say {
    fn t(&self, key: &'static str) -> &str {
        self.i18n.t(self.lang, key)
    }

    fn with(&self, key: &'static str, values: &[(&str, &str)]) -> String {
        let mut text = self.t(key).to_string();
        for (name, value) in values {
            text = text.replace(&format!("{{{name}}}"), value);
        }
        text
    }

    fn role(&self, role: Role) -> String {
        let word = self.t(match role {
            Role::Operator => "role.operator",
            Role::Viewer => "role.viewer",
            _ => "role.member",
        });
        let mut letters = word.chars();
        letters
            .next()
            .map(|first| first.to_uppercase().chain(letters).collect())
            .unwrap_or_default()
    }
}

/// The language of the terminal, else the server's.
fn language(server: &ServerSettings) -> Lang {
    ["LC_ALL", "LC_MESSAGES", "LANG"]
        .iter()
        .find_map(|name| std::env::var(name).ok().filter(|value| !value.is_empty()))
        .and_then(|value| Lang::parse(value.split(['.', '@']).next().unwrap_or_default()))
        .unwrap_or(server.default_lang)
}

/// What a line of a terminal may show of what a device says of itself.
fn plain(text: &str) -> String {
    text.chars().filter(|c| !c.is_control()).take(80).collect()
}

struct Server {
    client: reqwest::Client,
    base: String,
    key: String,
}

/// Why a call of the command was not carried out.
enum Failure {
    NoServer,
    /// The key is of a server that stopped.
    WrongKey,
    Gone,
    Mismatch,
    Other(String),
}

impl Server {
    fn new(base: String, key: String) -> reqwest::Result<Server> {
        let client = reqwest::Client::builder()
            // Straight to this machine, whatever proxy the environment names.
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(15))
            .user_agent("paaped")
            .build()?;
        Ok(Server { client, base, key })
    }

    async fn call<T: serde::de::DeserializeOwned>(
        &self,
        request: reqwest::RequestBuilder,
    ) -> Result<Option<T>, Failure> {
        let answer = request
            .header("authorization", format!("{SCHEME}{}", self.key))
            .send()
            .await
            .map_err(|_| Failure::NoServer)?;
        match answer.status().as_u16() {
            200 => answer
                .json()
                .await
                .map(Some)
                .map_err(|error| Failure::Other(error.to_string())),
            204 => Ok(None),
            401 | 404 => Err(Failure::WrongKey),
            409 => Err(Failure::Mismatch),
            410 => Err(Failure::Gone),
            _ => {
                let body = answer.text().await.unwrap_or_default();
                Err(Failure::Other(plain(&body)))
            }
        }
    }

    async fn standing(&self) -> Result<Standing, Failure> {
        let url = format!("{}{PREFIX}requests", self.base);
        self.call(self.client.get(url))
            .await?
            .ok_or_else(|| Failure::Other("no answer".into()))
    }

    async fn settings(&self) -> Result<Version, Failure> {
        let url = format!("{}{PREFIX}settings", self.base);
        self.call(self.client.get(url))
            .await?
            .ok_or_else(|| Failure::Other("no answer".into()))
    }

    async fn answer(&self, code: &str, listed: Option<Vec<String>>) -> Result<Asks, Failure> {
        let url = format!("{}{PREFIX}answer", self.base);
        let body = AnswerBody {
            code: code.to_string(),
            listed,
        };
        self.call(self.client.post(url).json(&body))
            .await?
            .ok_or_else(|| Failure::Other("no answer".into()))
    }

    async fn password(&self, user: &str, password: String) -> Result<(), Failure> {
        let url = format!("{}{PREFIX}password", self.base);
        let body = PasswordBody {
            user: user.to_string(),
            password,
        };
        self.call::<serde_json::Value>(self.client.post(url).json(&body))
            .await
            .map(|_| ())
    }

    /// Whether it was on.
    async fn second_factor_off(&self, user: &str) -> Result<bool, Failure> {
        let url = format!("{}{PREFIX}second-factor", self.base);
        let body = SecondFactorOffBody {
            user: user.to_string(),
        };
        self.call::<SecondFactorOff>(self.client.post(url).json(&body))
            .await?
            .map(|off| off.was_on)
            .ok_or_else(|| Failure::Other("no answer".into()))
    }

    async fn approve(&self, id: &str, user: Option<&str>) -> Result<(), Failure> {
        let url = format!("{}{PREFIX}approve", self.base);
        let body = ApproveBody {
            id: id.to_string(),
            user: user.map(str::to_string),
        };
        self.call::<serde_json::Value>(self.client.post(url).json(&body))
            .await
            .map(|_| ())
    }
}

/// Whether a browser of another device would lose its access at `address`,
/// `[server] public_url`: it is neither https nor this machine itself.
fn lost_elsewhere(address: Option<&str>) -> bool {
    let Some(address) = address else { return true };
    let Some(host) = address.strip_prefix("http://") else {
        return false;
    };
    let host = host.split('/').next().unwrap_or_default();
    let name = match host.rsplit_once(':') {
        Some((name, port)) if port.bytes().all(|b| b.is_ascii_digit()) => name,
        _ => host,
    };
    let local = name
        .trim_matches(['[', ']'])
        .parse::<std::net::IpAddr>()
        .is_ok_and(|ip| ip.is_loopback());
    !local && name != "localhost"
}

/// The command's language, and the server that runs on this machine; said
/// on the standard error when there is none to talk to.
fn connect(
    state: &StateSettings,
    server: &ServerSettings,
) -> anyhow::Result<(Say, Option<Server>)> {
    let say = Say {
        i18n: I18n::load().map_err(|error| anyhow::anyhow!("{error}"))?,
        lang: language(server),
    };
    let base = base(&server.listen).context("[server] listen is no address and port")?;
    let path = key_path(state, &server.listen);
    let key = match std::fs::read_to_string(&path) {
        Ok(key) => key.trim().to_string(),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            eprintln!(
                "{}",
                say.with("cli.approve.no_server", &[("address", &base)])
            );
            return Ok((say, None));
        }
        Err(_) => {
            let path = path.display().to_string();
            eprintln!("{}", say.with("cli.approve.no_key", &[("path", &path)]));
            return Ok((say, None));
        }
    };
    Ok((say, Some(Server::new(base, key)?)))
}

/// The settings saved in the server of this configuration, when it runs on
/// this machine and this account may ask it: nothing is said otherwise.
pub(crate) async fn saved_settings(
    state: &StateSettings,
    server: &ServerSettings,
) -> Option<Version> {
    let base = base(&server.listen)?;
    let key = std::fs::read_to_string(key_path(state, &server.listen)).ok()?;
    let server = Server::new(base, key.trim().to_string()).ok()?;
    server.settings().await.ok()
}

/// `paaped password --user NAME`; returns the exit code. The password is
/// typed twice at a terminal, or is the first line of what is piped in: it
/// never stands in the list of processes.
pub(crate) async fn password(
    state: &StateSettings,
    server: &ServerSettings,
    user: &str,
) -> anyhow::Result<i32> {
    let (say, server) = connect(state, server)?;
    let Some(server) = server else {
        return Ok(End::Refused as i32);
    };
    let password = if std::io::stdin().is_terminal() {
        let first = rpassword::prompt_password(say.t("cli.password.new"))?;
        if first != rpassword::prompt_password(say.t("cli.password.again"))? {
            eprintln!("{}", say.t("cli.password.differ"));
            return Ok(End::Refused as i32);
        }
        first
    } else {
        let mut line = String::new();
        std::io::stdin().read_line(&mut line)?;
        line.trim_end_matches(['\r', '\n']).to_string()
    };
    let name = [("name", user)];
    let text = match server.password(user, password).await {
        Ok(()) => {
            println!("{}", say.with("cli.password.set", &name));
            return Ok(End::Approved as i32);
        }
        Err(Failure::NoServer | Failure::WrongKey) => {
            say.with("cli.approve.no_server", &[("address", &server.base)])
        }
        Err(Failure::Gone | Failure::Mismatch) => say.with("cli.password.no_user", &name),
        Err(Failure::Other(why)) => why,
    };
    eprintln!("{text}");
    Ok(End::Refused as i32)
}

/// `paaped second-factor --user NAME --off` (ADR 90); returns the exit code.
/// The user that it is off for already is no failure.
pub(crate) async fn second_factor_off(
    state: &StateSettings,
    server: &ServerSettings,
    user: &str,
) -> anyhow::Result<i32> {
    let (say, server) = connect(state, server)?;
    let Some(server) = server else {
        return Ok(End::Refused as i32);
    };
    let name = [("name", user)];
    let text = match server.second_factor_off(user).await {
        Ok(was_on) => {
            let said = match was_on {
                true => "cli.second.off",
                false => "cli.second.none",
            };
            println!("{}", say.with(said, &name));
            return Ok(End::Approved as i32);
        }
        Err(Failure::NoServer | Failure::WrongKey) => {
            say.with("cli.approve.no_server", &[("address", &server.base)])
        }
        Err(Failure::Gone | Failure::Mismatch) => say.with("cli.password.no_user", &name),
        Err(Failure::Other(why)) => why,
    };
    eprintln!("{text}");
    Ok(End::Refused as i32)
}

/// `paaped approve [CODE] [--user NAME]`; returns the exit code.
pub(crate) async fn approve(
    state: &StateSettings,
    server: &ServerSettings,
    code: Option<&str>,
    user: Option<&str>,
) -> anyhow::Result<i32> {
    let (say, server) = connect(state, server)?;
    let Some(server) = server else {
        return Ok(End::Refused as i32);
    };
    let terminal = std::io::stdin().is_terminal() && std::io::stdout().is_terminal();
    let end = match run(&server, &say, code, user, terminal).await {
        Ok(end) => end,
        Err(failure) => {
            let text = match failure {
                Failure::NoServer | Failure::WrongKey => {
                    say.with("cli.approve.no_server", &[("address", &server.base)])
                }
                Failure::Gone => say.t("cli.approve.ended").to_string(),
                Failure::Mismatch => format!(
                    "{}\n{}",
                    say.t("cli.approve.wrong"),
                    say.t("cli.approve.ended")
                ),
                Failure::Other(why) => why,
            };
            eprintln!("{text}");
            End::Refused
        }
    };
    Ok(end as i32)
}

async fn run(
    server: &Server,
    say: &Say,
    code: Option<&str>,
    user: Option<&str>,
    terminal: bool,
) -> Result<End, Failure> {
    let mut now = server.standing().await?;
    let address = now.address.clone().unwrap_or_else(|| server.base.clone());
    println!("paapeOS {} · {address}", now.version);
    if now.setup {
        let registered = now.users.iter().any(|user| user.role == Role::Operator);
        println!(
            "{}",
            say.t(if registered {
                "setup.never"
            } else {
                "setup.none"
            })
        );
    }
    if !now.setup && !now.users.is_empty() {
        println!("{}", inhabited(say, now.users.len(), now.connected));
    }
    if !now.keeps_users && now.users.is_empty() {
        eprintln!("{}", say.t("cli.approve.no_state"));
        return Ok(End::Refused);
    }
    if let Some(name) = user.filter(|name| !now.users.iter().any(|user| user.name == *name)) {
        eprintln!(
            "{}",
            say.with("cli.approve.no_user", &[("name", &plain(name))])
        );
        return Ok(End::Incomplete);
    }
    if now.requests.is_empty() {
        println!("{}", say.with("cli.approve.none_yet", &[("url", &address)]));
        // Why none may ever come from another device.
        if lost_elsewhere(now.address.as_deref()) {
            println!("{}", say.t("connect.no_https"));
        }
        if !terminal {
            return Ok(End::Incomplete);
        }
        let started = std::time::Instant::now();
        while now.requests.is_empty() {
            if started.elapsed() >= PATIENCE {
                eprintln!("{}", say.t("cli.approve.expired"));
                return Ok(End::Incomplete);
            }
            tokio::time::sleep(LOOK_EVERY).await;
            now = server.standing().await?;
        }
    }
    for asks in &now.requests {
        // As what, before it is said whose it is: only where it can be one.
        let first = now.setup && now.users.is_empty();
        println!("\n{}", describe(say, asks, first));
    }
    // One try: a wrong code ends every request that was listed.
    let answered = match code {
        Some(code) => server.answer(code, None).await?,
        None if terminal => {
            println!("{}", say.t("cli.approve.once"));
            let Some(typed) = ask(say.t("cli.approve.ask")) else {
                return Ok(End::Refused);
            };
            let listed = now.requests.iter().map(|asks| asks.id.clone()).collect();
            server.answer(&typed, Some(listed)).await?
        }
        None => {
            println!("{}", say.t("cli.approve.give_code"));
            return Ok(End::Incomplete);
        }
    };
    let Some(whose) = whose(say, &now, user, terminal) else {
        let users: Vec<&str> = now.users.iter().map(|user| user.name.as_str()).collect();
        eprintln!(
            "{}",
            say.with("cli.approve.which_user", &[("users", &users.join(", "))])
        );
        return Ok(End::Incomplete);
    };
    if whose.is_none() && answered.program {
        eprintln!("{}", say.with("cli.approve.program", &[("url", &address)]));
        return Ok(End::Refused);
    }
    let name = whose.as_ref().map(|user| user.name.as_str());
    server.approve(&answered.id, name).await?;
    println!("\n{}", say.t("cli.approve.done"));
    let device = [plain(&answered.device), plain(&answered.from)];
    let device: Vec<&str> = device
        .iter()
        .map(String::as_str)
        .filter(|part| !part.is_empty())
        .collect();
    match &whose {
        Some(user) => row(
            say,
            "cli.approve.user",
            &format!("{} · {}", plain(&user.shown), say.role(user.role)),
        ),
        None => row(say, "cli.approve.role", &say.role(Role::Operator)),
    }
    row(say, "cli.approve.device", &device.join(" · "));
    if whose.is_none() {
        println!("{}", say.t("cli.approve.next"));
    }
    println!("{}", told(say, whose.is_none()));
    println!("{}", say.t("cli.approve.undo"));
    Ok(End::Approved)
}

/// What was done with the approval: recorded and told to the administrators,
/// of whom there is none before the first.
fn told(say: &Say, first: bool) -> &str {
    let text = say.t("cli.approve.told");
    let mut sentences = text.split_inclusive(". ");
    match sentences.next().filter(|_| first) {
        Some(recorded) => recorded.trim_end(),
        None => text,
    }
}

/// How many users this server has, and whether a device of theirs could answer.
fn inhabited(say: &Say, users: usize, connected: usize) -> String {
    let count = |key, count: usize| {
        let count = u64::try_from(count).unwrap_or(u64::MAX);
        say.i18n.count(say.lang, key, count)
    };
    let devices = match connected {
        0 => say.t("cli.approve.nobody_connected").to_string(),
        some => count("cli.approve.connected", some),
    };
    format!("{} · {devices}", count("cli.approve.users", users))
}

fn row(say: &Say, key: &'static str, value: &str) {
    println!("  {:<14}{value}", say.t(key));
}

/// One request, as the terminal shows it.
fn describe(say: &Say, asks: &Asks, first: bool) -> String {
    let mut text = say.t("cli.approve.request").to_string();
    let mut line = |key: &'static str, value: &str| {
        let _ = write!(text, "\n  {:<14}{value}", say.t(key));
    };
    let from = paapeos_app::device_notices::client_of(&asks.from).unwrap_or_default();
    let device = match plain(&asks.device) {
        device if device.is_empty() => say.t("approve.unknown").to_string(),
        device => device,
    };
    line("cli.approve.device", &device);
    let place = say.t(if asks.inside {
        "approve.local"
    } else {
        "approve.outside"
    });
    match plain(from) {
        from if from.is_empty() => line("cli.approve.origin", place),
        from => line("cli.approve.origin", &format!("{from} · {place}")),
    }
    let seconds = asks.seconds.to_string();
    line(
        "cli.approve.received",
        &say.with("cli.approve.ago", &[("seconds", &seconds)]),
    );
    if !asks.name.is_empty() {
        line("cli.approve.name", &plain(&asks.name));
    }
    if first {
        line("cli.approve.role", say.t("cli.approve.first"));
    }
    text
}

/// Whom the device is for: the user named or chosen, or the first
/// administrator, who names themselves (`Some(None)`). `None` when it is not
/// said and nobody can be asked.
#[allow(clippy::option_option)]
fn whose(say: &Say, now: &Standing, named: Option<&str>, terminal: bool) -> Option<Option<User>> {
    if let Some(name) = named {
        return now
            .users
            .iter()
            .find(|user| user.name == name)
            .cloned()
            .map(Some);
    }
    // A new server is for its administrators; one that has users, for any.
    let mut choices: Vec<Option<User>> = now
        .users
        .iter()
        .filter(|user| !now.setup || user.role == Role::Operator)
        .cloned()
        .map(Some)
        .collect();
    if now.setup {
        choices.push(None);
    }
    if let [only] = choices.as_slice() {
        if now.setup || !terminal {
            return Some(only.clone());
        }
    }
    if !terminal {
        return None;
    }
    println!("\n{}", say.t("cli.approve.whose"));
    for (index, choice) in choices.iter().enumerate() {
        let text = match choice {
            Some(user) => format!("{} · {}", plain(&user.shown), say.role(user.role)),
            None => say.t("cli.approve.new").to_string(),
        };
        println!("  {}  {text}", index + 1);
    }
    loop {
        let number = ask(say.t("cli.approve.number"))?;
        let chosen = number
            .parse::<usize>()
            .ok()
            .and_then(|number| choices.get(number.checked_sub(1)?));
        if let Some(choice) = chosen {
            return Some(choice.clone());
        }
    }
}

/// What is typed after `question`; `None` at the end of the input.
fn ask(question: &str) -> Option<String> {
    print!("\n{question} ");
    std::io::stdout().flush().ok()?;
    let mut line = String::new();
    match std::io::stdin().lock().read_line(&mut line) {
        Ok(read) if read > 0 => Some(line.trim().to_string()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn surroundings(
        namespace: Option<&str>,
        host: &str,
        container: Option<&'static str>,
    ) -> Surroundings {
        Surroundings {
            namespace: namespace.map(str::to_string),
            host: Some(host.to_string()),
            container,
            config_in_environment: false,
            program: None,
        }
    }

    #[test]
    fn the_first_administrator_is_not_told_that_others_were() {
        for (lang, recorded) in [
            (Lang::En, "Recorded in the audit log."),
            (Lang::Pt, "Registrado na auditoria."),
        ] {
            let i18n = I18n::load().unwrap();
            let say = Say { i18n, lang };
            assert_eq!(told(&say, true), recorded);
            assert!(told(&say, false).len() > recorded.len());
        }
    }

    #[test]
    fn the_line_is_written_for_how_the_server_runs() {
        let first = |here: Surroundings, config: &str| lines(&here, Path::new(config)).remove(0);
        for (pod, workload) in [
            ("paapeos-7d4b9c8f6d-x2x7k", "deploy/paapeos"),
            ("my-paapeos-5f6b7c8d9b-zzzzz", "deploy/my-paapeos"),
            ("paapeos-0", "statefulset/paapeos"),
            ("paapeos", "pod/paapeos"),
        ] {
            let line = first(
                surroundings(Some("lab"), pod, Some("docker")),
                DEFAULT_CONFIG,
            );
            assert_eq!(line.on, Installation::Cluster);
            assert_eq!(
                line.line,
                format!("kubectl exec -it -n lab {workload} -- paaped approve")
            );
        }
        let container = first(
            surroundings(None, "1f2e3d4c5b6a", Some("docker")),
            DEFAULT_CONFIG,
        );
        assert_eq!(
            container.line,
            "docker exec -it 1f2e3d4c5b6a paaped approve"
        );
        let config = std::path::absolute("/srv/paapeos.toml").unwrap();
        let config = config.display().to_string();
        let service = first(surroundings(None, "server", None), &config);
        assert_eq!(service.on, Installation::Service);
        assert!(
            service
                .line
                .ends_with(&format!("paaped --config {config} approve")),
            "{}",
            service.line
        );
        // Paths with a space, as macOS and Windows have them.
        let mut here = surroundings(None, "server", None);
        let directory = std::path::absolute("a place").unwrap();
        here.program = Some(directory.join("paaped"));
        let config = directory.join("config.toml");
        let line = lines(&here, &config).remove(0).line;
        let expected = format!(
            "& \"{}\" --config \"{}\" approve",
            directory.join("paaped").display(),
            config.display()
        );
        assert!(line.ends_with(&expected), "{line}");
        let all = lines(
            &surroundings(None, "server", None),
            Path::new(DEFAULT_CONFIG),
        );
        let kinds: Vec<_> = all.iter().map(|line| line.on).collect();
        assert_eq!(
            kinds,
            [
                Installation::Service,
                Installation::Cluster,
                Installation::Container
            ]
        );
    }

    #[test]
    fn a_server_without_https_is_told_to_whoever_waits_for_a_request() {
        for (address, lost) in [
            (None, true),
            (Some("http://192.0.2.10:8080"), true),
            (Some("http://paapeos.example.org/x"), true),
            (Some("https://paapeos.example.org"), false),
            (Some("http://127.0.0.1:8080"), false),
            (Some("http://[::1]:8080"), false),
            (Some("http://localhost"), false),
        ] {
            assert_eq!(lost_elsewhere(address), lost, "{address:?}");
        }
    }

    #[test]
    fn the_command_calls_this_machine() {
        for (listen, expected) in [
            ("0.0.0.0:8080", "http://127.0.0.1:8080"),
            ("[::]:8080", "http://[::1]:8080"),
            ("127.0.0.1:9000", "http://127.0.0.1:9000"),
            ("192.0.2.10:80", "http://192.0.2.10:80"),
            ("localhost:8080", "http://127.0.0.1:8080"),
        ] {
            assert_eq!(base(listen).as_deref(), Some(expected), "{listen}");
        }
        assert_eq!(base("nowhere"), None);
    }

    #[test]
    fn the_key_is_new_at_every_start_and_gone_after_it() {
        let directory = std::env::temp_dir().join(format!("paapeos-key-{}", std::process::id()));
        std::fs::create_dir_all(&directory).unwrap();
        let state: StateSettings = toml::from_str(&format!(
            "path = {}",
            toml::Value::String(directory.join("state.redb").display().to_string())
        ))
        .unwrap();
        let server = ServerSettings::default();
        let path = directory.join("local.key");
        std::fs::write(&path, "left by a server that was killed").unwrap();
        let (one, held) = prepare(&state, &server, Path::new(DEFAULT_CONFIG));
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            one.key.clone().unwrap()
        );
        assert_eq!(one.key.as_ref().unwrap().len(), 64);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        drop(held);
        assert!(!path.exists());
        let (two, _held) = prepare(&state, &server, Path::new(DEFAULT_CONFIG));
        assert_ne!(one.key, two.key);
        drop(_held);
        std::fs::remove_dir_all(&directory).unwrap();
    }
}
