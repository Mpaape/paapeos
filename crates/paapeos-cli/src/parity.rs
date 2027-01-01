//! How every route of the server is reached from the command line and the
//! terminal interface. `docs/reference/cli-tui-parity.md` is the same table for
//! people; tests fail when a route of the catalog is missing here, when a
//! command named here does not exist, or when the document leaves a route out.

/// How the terminal interface reaches a route.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tui {
    /// A tab, by its slug: a module's, or `pool`; `*` for
    /// every module.
    Module(&'static str),
    /// The confirmation dialog of a restart (Enter on a row with ↻).
    RestartDialog,
    /// The help of `?` (who is signed in, the server).
    Help,
    /// A tab per declared section, after the modules' tabs: what the
    /// section shows first, then its apps.
    Section,
    /// A tab of an installed app, which opens its first screen.
    App,
    /// A conversation, a deck or a review, opened with Enter over its tab,
    /// and what its screen's buttons do.
    Opened,
    /// Not in the terminal interface; the reason.
    Gap(&'static str),
}

/// One route and how it is reached.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Entry {
    /// The HTTP method.
    pub method: &'static str,
    /// The path, as in the catalog.
    pub path: &'static str,
    /// The command that reaches it, as typed after `paapeos` (its first word
    /// is a subcommand); or a global option, starting with `--`.
    pub cli: &'static str,
    /// How the terminal interface reaches it.
    pub tui: Tui,
}

/// Why the install scripts have no command: the machine being installed
/// fetches them, before it has any paapeOS program (ADR 43).
const INSTALL_SCRIPT: &str =
    "fetched by the machine being installed, before it has any paapeOS program; `paapeos pool enroll` prints the join command";

const fn entry(method: &'static str, path: &'static str, cli: &'static str, tui: Tui) -> Entry {
    Entry {
        method,
        path,
        cli,
        tui,
    }
}

/// Why the terminal interface does not change the pool: it shows what the
/// server draws or sends, and adds no action of its own.
const ACTS_ON_THE_POOL: &str =
    "the interface only reads the pool; the command acts, and asks first where it is destructive";

/// Why a route has no command: only a machine's agent calls it.
const AGENT: &str = "called by paapeos-agent, with the machine's own credential";

/// Why managing apps is a command only.
const APPS: &str = "the interface lists installed apps and draws their screens; installing and managing them is the command, which asks first where it is destructive";
/// Why what a person sends an app, and its pictures, are not in the interface.
const APP_BYTES: &str = "a terminal draws no images and says their words; paapeos actions run --file sends an app a file";
/// Why events are a command only.
const EVENTS: &str = "a feed to follow, for a terminal of its own: paapeos events --follow";
/// Why notifications are a command only.
const NOTIFICATIONS: &str = "a person's own list, with the command";
/// Why a route has no command: only an installed app calls it.
const APP_SECRET: &str = "called by an installed app, with its own secret";

/// Why the visual shell's routes have no command (ADR 27).
const SHELL: &str =
    "the visual shell's own: its files, and the preferences of the person signed in to it";
/// Why the action catalog is a command only.
const ACTIONS: &str = "the interface runs the restart with its own dialog; any action of the catalog runs with paapeos actions run";
/// Why one workload's diagnosis is a command only.
const WORKLOAD: &str = "no screen of its own yet; paapeos workload, with --logs for an operator";

/// Why the communications layer is a command only.
const COMMS: &str = "the outbox is a screen of the web and the shell; in the terminal, paapeos comms, which asks first before it sends";

/// Why writing a reply is a command only.
const REPLY: &str =
    "the interface opens a conversation and marks it read, but has no text box; paapeos messages reply answers";

/// Why changing files, and what comes with it, are commands only.
const FILES_CHANGED: &str = "the interface only shows your roots; paapeos files changes them, and lists the trash, the uploads and what is recent";

/// Why a folder, a search and a download are commands only.
const FILES: &str = "the files tab shows your roots; paapeos files ls opens a folder, find searches and get downloads";

/// Why writing decks and cards is a command only.
const STUDY: &str = "the interface opens, reviews and deletes a deck, but has no text box; paapeos study new, add, update-card and delete-card";
/// Why the home's answers about other devices have no place in the terminal.
const HOME: &str = "a person answers on the home of a browser they signed in with, never a program";

/// Why the programs kept for devices are a command only.
const PROGRAMS: &str =
    "the Updates tab lists the programs kept; paapeos updates programs gives each file's address, for a device to download";
/// Why the steps that install an application are not in the interface.
const INSTALLS: &str =
    "the steps a person follows on the device itself; paapeos updates programs lists what is kept";
/// Why acting on updates is a command only.
const UPDATES: &str =
    "the Updates tab shows what is available and when; paapeos updates acts, and any action runs with paapeos actions run";
/// Why one item's page is a command only.
const UPDATES_ITEM: &str = "the tab lists the items; paapeos updates show opens one";
/// Why one repository is a command only.
const PACKAGES: &str =
    "the tab lists the repositories; paapeos packages show opens one, and paapeos packages use gives its lines";
const PROJECT: &str = "the tab lists the projects; paapeos projects show opens one";

/// Why a search is a command only.
const STUDIO_SEARCH: &str = "the tab shows the Studio; paapeos studio photos --search";
/// Why the Studio's actions are commands only.
const STUDIO_ACTS: &str = "the tab only reads the Studio; the command acts";
/// Why an image is a command only.
const STUDIO_IMAGE: &str =
    "a terminal draws no images; paapeos studio thumbnail writes it to a file";
/// Why the network services act from the command only.
const NETWORK: &str =
    "the Network tab shows every filter, way in and firewall; details and actions with paapeos net, which asks first";

/// Why the trust downloads are a command.
const TRUST: &str = "a file for a browser or a phone; paapeos trust install puts it in this machine's store, after comparing its fingerprint";

/// Every route of the server's catalog.
pub const ROUTES: &[Entry] = &[
    entry("GET", "/", "status", Tui::Module("overview")),
    entry("GET", "/overview", "status", Tui::Module("overview")),
    entry("GET", "/apps", "apps", Tui::Module("apps")),
    entry("GET", "/media", "media", Tui::Module("media")),
    entry("GET", "/code", "code", Tui::Module("code")),
    entry(
        "GET",
        "/code/repositories",
        "code",
        Tui::Module("code"),
    ),
    entry("GET", "/agents", "agents", Tui::Module("agents")),
    entry("GET", "/infra/topology", "topology", Tui::Gap("paapeos topology")),
    entry("GET", "/infra", "machines", Tui::Module("infra")),
    entry("GET", "/infra/machines/{name}", "open", Tui::Opened),
    entry(
        "GET",
        "/workloads/{source}/{scope}/{name}",
        "workload",
        Tui::Gap(WORKLOAD),
    ),
    entry("GET", "/storage", "storage", Tui::Module("storage")),
    entry("GET", "/network", "addresses", Tui::Module("network")),
    entry("GET", "/security", "security", Tui::Module("security")),
    entry(
        "GET",
        "/security/services/{id}",
        "security show",
        Tui::Module("security"),
    ),
    entry("GET", "/trust", "trust status", Tui::Module("security")),
    entry("GET", "/trust/house.crt", "trust install", Tui::Gap(TRUST)),
    entry(
        "GET",
        "/trust/house.mobileconfig",
        "trust install",
        Tui::Gap(TRUST),
    ),
    entry(
        "GET",
        "/networking",
        "network",
        Tui::Module("networking"),
    ),
    entry(
        "GET",
        "/network/filters/{id}",
        "net filter",
        Tui::Gap(NETWORK),
    ),
    entry(
        "GET",
        "/network/access/{id}",
        "net access",
        Tui::Gap(NETWORK),
    ),
    entry(
        "GET",
        "/network/firewalls/{id}",
        "net firewall",
        Tui::Gap(NETWORK),
    ),
    entry("GET", "/updates", "updates", Tui::Module("updates")),
    entry("GET", "/updates/items/{*item}", "updates show", Tui::Gap(UPDATES_ITEM)),
    entry("GET", "/games/library", "games", Tui::Opened),
    entry(
        "GET",
        "/games/computers/{id}/play",
        "games computers",
        Tui::Gap("the page says what to open on the device that shows it"),
    ),
    entry("GET", "/games/converters/{id}", "games", Tui::Opened),
    entry("GET", "/games/send", "actions run", Tui::Opened),
    entry("GET", "/games/play", "actions run", Tui::Opened),
    entry("GET", "/packages", "packages", Tui::Module("packages")),
    entry("GET", "/packages/{repository}", "packages show", Tui::Gap(PACKAGES)),
    entry("GET", "/packages/{repository}/use", "packages use", Tui::Gap(PACKAGES)),
    entry("GET", "/projects", "projects", Tui::Module("code")),
    entry(
        "GET",
        "/projects/{service}/{owner}/{name}",
        "projects show",
        Tui::Gap(PROJECT),
    ),
    entry("GET", "/media/titles", "open", Tui::Module("media")),
    entry("GET", "/media/titles/{source}/{library}", "open", Tui::Opened),
    entry("GET", "/media/title/{source}/{item}", "open", Tui::Opened),
    entry("GET", "/media/requests", "open", Tui::Opened),
    entry("GET", "/media/ask", "open", Tui::Opened),
    entry("GET", "/media/ask/{source}/{item}", "open", Tui::Opened),
    entry(
        "GET",
        "/monitoring",
        "monitoring",
        Tui::Module("monitoring"),
    ),
    entry("GET", "/monitoring/checks", "open", Tui::Opened),
    entry("GET", "/ml", "ml", Tui::Module("ml")),
    entry("GET", "/vault", "vault", Tui::Module("vault")),
    entry("GET", "/services", "tools", Tui::Module("services")),
    entry("GET", "/pool", "pool", Tui::Module("pool")),
    entry("GET", "/pool/enrol", "pool enroll", Tui::Gap(ACTS_ON_THE_POOL)),
    entry("GET", "/pool/phone", "--", Tui::Gap("open it on the phone")),
    entry("GET", "/pool/tasks/new", "tasks run", Tui::Gap(ACTS_ON_THE_POOL)),
    entry("GET", "/studio/{part}", "studio", Tui::Module("studio")),
    entry("GET", "/files/search", "files find", Tui::Gap(FILES)),
    entry("GET", "/files/{source}", "files ls", Tui::Gap(FILES)),
    entry("GET", "/messages/{inbox}/thread", "messages show", Tui::Opened),
    entry("GET", "/study/decks/{deck}", "study cards", Tui::Opened),
    entry("GET", "/study/decks/{deck}/manage", "study cards", Tui::Opened),
    entry("GET", "/study/decks/{deck}/cards/{card}", "study cards", Tui::Opened),
    entry("GET", "/study/decks/{deck}/review", "study review", Tui::Opened),
    entry("GET", "/notifications", "notifications list", Tui::Gap(NOTIFICATIONS)),
    entry("GET", "/outbox", "comms outbox", Tui::Gap(COMMS)),
    entry("GET", "/settings", "settings show", Tui::Module("settings")),
    entry("GET", "/settings/{part}", "settings open", Tui::Module("settings")),
    entry("GET", "/settings/{part}/{item}", "settings open", Tui::Module("settings")),
    entry("GET", "/pool/tasks/{id}", "tasks show", Tui::Module("pool")),
    entry(
        "GET",
        "/lang/{code}",
        "--lang",
        Tui::Gap("chosen once with --lang when the interface starts"),
    ),
    entry(
        "GET",
        "/theme/{mode}",
        "theme use",
        Tui::Gap("the terminal's own themes, with t"),
    ),
    entry(
        "GET",
        "/refresh/{state}",
        "tui",
        Tui::Gap("paapeos tui --interval sets how often it refreshes"),
    ),
    entry(
        "GET",
        "/login",
        "login",
        Tui::Gap("sign in with paapeos login"),
    ),
    entry(
        "POST",
        "/login",
        "login",
        Tui::Gap("sign in with paapeos login"),
    ),
    entry(
        "GET",
        "/password",
        "--",
        Tui::Gap("a user chooses their password in a browser; paaped password does on the server"),
    ),
    entry(
        "POST",
        "/password",
        "--",
        Tui::Gap("a user chooses their password in a browser; paaped password does on the server"),
    ),
    entry(
        "GET",
        "/login/code",
        "login",
        Tui::Gap("paapeos login --user asks for the code"),
    ),
    entry(
        "POST",
        "/login/code",
        "login",
        Tui::Gap("paapeos login --user asks for the code"),
    ),
    entry(
        "GET",
        "/second-factor",
        "--",
        Tui::Gap("a user turns it on and off in a browser; paaped second-factor turns it off on the server"),
    ),
    entry(
        "POST",
        "/second-factor",
        "--",
        Tui::Gap("a user turns it on and off in a browser; paaped second-factor turns it off on the server"),
    ),
    entry(
        "POST",
        "/logout",
        "logout",
        Tui::Gap("sign out with paapeos logout"),
    ),
    entry(
        "GET",
        "/sessions",
        "devices list",
        Tui::Gap("a list to act on once; paapeos devices"),
    ),
    entry("GET", "/get", "updates programs", Tui::Gap(PROGRAMS)),
    entry("GET", "/get/{device}", "updates programs", Tui::Gap(INSTALLS)),
    entry(
        "GET",
        "/get/{key}/{platform}",
        "updates programs",
        Tui::Gap(PROGRAMS),
    ),
    entry(
        "POST",
        "/sessions/revoke",
        "devices revoke",
        Tui::Gap("a list to act on once; paapeos devices"),
    ),
    entry(
        "GET",
        "/credentials",
        "agents list",
        Tui::Gap("a token is shown once; paapeos agents"),
    ),
    entry(
        "POST",
        "/credentials",
        "agents new",
        Tui::Gap("a token is shown once; paapeos agents"),
    ),
    entry(
        "POST",
        "/credentials/revoke",
        "agents revoke",
        Tui::Gap("a token is shown once; paapeos agents"),
    ),
    entry(
        "POST",
        "/login/sso",
        "login",
        Tui::Gap("a browser signs in at the identity provider; paapeos login is approved from such a session"),
    ),
    entry(
        "GET",
        "/login/provider/{file}",
        "--",
        Tui::Gap("what the browser's sign-in page draws a provider's own button with"),
    ),
    entry(
        "GET",
        "/login/sso/callback",
        "login",
        Tui::Gap("a browser signs in at the identity provider; paapeos login is approved from such a session"),
    ),
    entry(
        "POST",
        "/login/sso/logout",
        "--",
        Tui::Gap("the identity provider calls it, never a person"),
    ),
    entry(
        "GET",
        "/login/continue",
        "--",
        Tui::Gap("a browser on its way to an application behind the reverse proxy"),
    ),
    entry(
        "GET",
        "/openid/authorize",
        "--",
        Tui::Gap("a browser on its way to an application that signs people in with paapeOS"),
    ),
    entry(
        "POST",
        "/openid/authorize",
        "--",
        Tui::Gap("a browser on its way to an application that signs people in with paapeOS"),
    ),
    entry(
        "GET",
        "/openid/confirm",
        "--",
        Tui::Gap("a code typed in a browser on its way to an application"),
    ),
    entry(
        "POST",
        "/openid/confirm",
        "--",
        Tui::Gap("a code typed in a browser on its way to an application"),
    ),
    entry(
        "GET",
        "/openid/sign-out",
        "--",
        Tui::Gap("a browser that an application sends to sign out"),
    ),
    entry(
        "POST",
        "/openid/sign-out",
        "--",
        Tui::Gap("a browser that an application sends to sign out"),
    ),
    entry(
        "GET",
        "/login/device",
        "login",
        Tui::Gap("paapeos login shows the code and waits"),
    ),
    entry(
        "POST",
        "/login/device",
        "login",
        Tui::Gap("paapeos login shows the code and waits"),
    ),
    entry(
        "GET",
        "/login/device/state",
        "login",
        Tui::Gap("paapeos login shows the code and waits"),
    ),
    entry(
        "POST",
        "/login/administrator",
        "--",
        Tui::Gap("the first administrator gives a name in the browser that paaped approve let in"),
    ),
    entry(
        "POST",
        "/login/known",
        "--",
        Tui::Gap("a browser that signed out comes back; a program's credential is revoked"),
    ),
    entry(
        "POST",
        "/sessions/approves",
        "--",
        Tui::Gap("a choice of one browser, on its Devices page"),
    ),
    entry(
        "GET",
        "/device/enrol",
        "--",
        Tui::Gap("open the invitation on the new device"),
    ),
    entry(
        "POST",
        "/device/enrol",
        "--",
        Tui::Gap("open the invitation on the new device"),
    ),
    entry(
        "POST",
        "/device/enrol/name",
        "--",
        Tui::Gap("open the invitation on the new device"),
    ),
    entry(
        "POST",
        "/device/enrol/app",
        "--",
        Tui::Gap("open the invitation on the new device"),
    ),
    entry(
        "GET",
        "/device/invite",
        "people invite",
        Tui::Gap("show a single-use link and QR code on the terminal"),
    ),
    entry(
        "POST",
        "/device/invite",
        "people invite",
        Tui::Gap("show a single-use link and QR code on the terminal"),
    ),
    entry(
        "GET",
        "/device",
        "--",
        Tui::Gap("a person approves in a browser, never a program"),
    ),
    entry(
        "POST",
        "/device",
        "--",
        Tui::Gap("a person approves in a browser, never a program"),
    ),
    entry("POST", "/actions/restart", "restart", Tui::RestartDialog),
    entry(
        "POST",
        "/actions/command",
        "tasks run",
        Tui::Gap("the web interface's forms and buttons; the terminal interface restarts with its dialog and only reads the pool"),
    ),
    entry(
        "GET",
        "/api/v1/context",
        "context",
        Tui::Gap("a long Markdown document, for a pager"),
    ),
    entry(
        "GET",
        "/context.md",
        "context",
        Tui::Gap("a long Markdown document, for a pager"),
    ),
    entry(
        "GET",
        "/api/v1/routes",
        "routes",
        Tui::Gap("a reference, not a state"),
    ),
    entry("GET", "/api/v1/version", "version", Tui::Help),
    entry(
        "GET",
        "/api/v1/schema",
        "schema",
        Tui::Gap("a reference, not a state"),
    ),
    entry(
        "GET",
        "/api/v1/docs",
        "docs",
        Tui::Gap("a reference, not a state; paapeos docs reads the copy compiled in"),
    ),
    entry(
        "GET",
        "/api/v1/docs/{slug}",
        "docs",
        Tui::Gap("a reference, not a state; paapeos docs reads the copy compiled in"),
    ),
    entry(
        "GET",
        "/api/v1/failures",
        "--",
        Tui::Gap("the words a client shows for a failure; the terminal carries the same ones"),
    ),
    entry(
        "POST",
        "/api/v1/reports",
        "report",
        Tui::Gap("the interface keeps what failed; the command shows it and sends it"),
    ),
    entry("GET", "/api/v1/reports", "settings open", Tui::Module("settings")),
    entry(
        "POST",
        "/api/v1/reports/{key}/solved",
        "actions run",
        Tui::Gap("the settings tab only shows; the command runs the action"),
    ),
    entry("GET", "/api/v1/whoami", "whoami", Tui::Help),
    entry(
        "POST",
        "/api/v1/device/invite",
        "devices invite",
        Tui::Gap("show a single-use link and QR code on the terminal"),
    ),
    entry(
        "POST",
        "/api/v1/device/enrol",
        "--",
        Tui::Gap("native clients exchange the ticket directly"),
    ),
    entry(
        "POST",
        "/api/v1/device/approve",
        "devices approve",
        Tui::Gap("approve a waiting device once with paapeos devices approve"),
    ),
    entry(
        "GET",
        "/api/v1/device/requests",
        "--",
        Tui::Gap(HOME),
    ),
    entry(
        "GET",
        "/api/v1/device/requests/{id}",
        "--",
        Tui::Gap(HOME),
    ),
    entry(
        "POST",
        "/api/v1/device/requests/{id}",
        "devices approve",
        Tui::Gap(HOME),
    ),
    entry(
        "POST",
        "/api/v1/device/approvals/{id}/undo",
        "devices revoke",
        Tui::Gap(HOME),
    ),
    entry("POST", "/api/v1/device/offer", "--", Tui::Gap(HOME)),
    entry("DELETE", "/api/v1/device/offer", "--", Tui::Gap(HOME)),
    entry(
        "POST",
        "/api/v1/device/invitations",
        "people invite",
        Tui::Gap(HOME),
    ),
    entry(
        "DELETE",
        "/api/v1/device/invitations/{id}",
        "--",
        Tui::Gap(HOME),
    ),
    entry(
        "POST",
        "/api/v1/device/lookup",
        "devices approve",
        Tui::Gap("paapeos devices approve shows what asks before approving"),
    ),
    entry(
        "POST",
        "/api/v1/device/code",
        "login",
        Tui::Gap("paapeos login shows the code and waits"),
    ),
    entry(
        "POST",
        "/api/v1/device/token",
        "login",
        Tui::Gap("paapeos login shows the code and waits"),
    ),
    entry(
        "POST",
        "/api/v1/session/password",
        "login",
        Tui::Gap("sign in with paapeos login --user"),
    ),
    entry(
        "POST",
        "/api/v1/session/code",
        "login",
        Tui::Gap("paapeos login --user asks for the code"),
    ),
    entry(
        "POST",
        "/api/v1/session/application",
        "--",
        Tui::Gap("a window of the desktop or phone client on its way to an application"),
    ),
    entry("GET", "/api/v1/settings", "settings show", Tui::Module("settings")),
    entry(
        "GET",
        "/api/v1/settings/history",
        "settings history",
        Tui::Module("settings"),
    ),
    entry(
        "GET",
        "/api/v1/sessions",
        "devices list",
        Tui::Gap("a list to act on once; paapeos devices"),
    ),
    entry(
        "DELETE",
        "/api/v1/sessions/{id}",
        "devices revoke",
        Tui::Gap("a list to act on once; paapeos devices"),
    ),
    entry(
        "GET",
        "/api/v1/audit",
        "audit",
        Tui::Gap("no screen yet; paapeos audit"),
    ),
    entry(
        "GET",
        "/api/v1/credentials",
        "agents list",
        Tui::Gap("a token is shown once; paapeos agents"),
    ),
    entry(
        "POST",
        "/api/v1/credentials",
        "agents new",
        Tui::Gap("a token is shown once; paapeos agents"),
    ),
    entry(
        "DELETE",
        "/api/v1/credentials/{id}",
        "agents revoke",
        Tui::Gap("a token is shown once; paapeos agents"),
    ),
    entry(
        "GET",
        "/api/v1/history/{service}",
        "history",
        Tui::Gap("no screen yet; paapeos history"),
    ),
    entry(
        "POST",
        "/api/v1/actions/restart",
        "restart",
        Tui::RestartDialog,
    ),
    entry("GET", "/api/v1/actions", "actions list", Tui::Gap(ACTIONS)),
    entry("POST", "/api/v1/actions/{id}", "actions run", Tui::Gap(ACTIONS)),
    entry(
        "GET",
        "/api/v1/operations/{id}",
        "actions operation",
        Tui::Gap(ACTIONS),
    ),
    entry(
        "GET",
        "/api/v1/workloads/{source}/{scope}/{name}",
        "workload",
        Tui::Gap(WORKLOAD),
    ),
    entry(
        "GET",
        "/api/v1/workloads/{source}/{scope}/{name}/logs",
        "workload",
        Tui::Gap(WORKLOAD),
    ),
    entry("GET", "/api/v1/overview", "status", Tui::Module("overview")),
    entry("GET", "/api/v1/apps", "apps", Tui::Module("apps")),
    entry("GET", "/api/v1/media", "media", Tui::Module("media")),
    entry("GET", "/api/v1/code", "code", Tui::Module("code")),
    entry("GET", "/api/v1/agents", "agents", Tui::Module("agents")),
    entry("GET", "/api/v1/infra/topology", "topology", Tui::Gap("paapeos topology")),
    entry("GET", "/api/v1/ui/infra/topology", "topology", Tui::Gap("paapeos topology")),
    entry("GET", "/api/v1/infra", "machines", Tui::Module("infra")),
    entry("GET", "/api/v1/storage", "storage", Tui::Module("storage")),
    entry("GET", "/api/v1/network", "addresses", Tui::Module("network")),
    entry("GET", "/api/v1/security", "security", Tui::Module("security")),
    entry(
        "GET",
        "/api/v1/security/services/{id}",
        "security show",
        Tui::Module("security"),
    ),
    entry("GET", "/api/v1/trust", "trust status", Tui::Module("security")),
    entry(
        "GET",
        "/api/v1/networking",
        "network",
        Tui::Module("networking"),
    ),
    entry(
        "GET",
        "/api/v1/monitoring",
        "monitoring",
        Tui::Module("monitoring"),
    ),
    entry("GET", "/api/v1/ml", "ml", Tui::Module("ml")),
    entry("GET", "/api/v1/vault", "vault", Tui::Module("vault")),
    entry(
        "GET",
        "/api/v1/services",
        "tools",
        Tui::Module("services"),
    ),
    entry(
        "GET",
        "/api/v1/inventory",
        "inventory",
        Tui::Gap("no screen yet; paapeos inventory"),
    ),
    entry(
        "GET",
        "/api/v1/adapters",
        "adapters",
        Tui::Gap("a reference, not a state"),
    ),
    entry("GET", "/api/v1/ui/{module}", "ui", Tui::Module("*")),
    entry(
        "GET",
        "/sections/{id}",
        "sections",
        Tui::Section,
    ),
    entry(
        "GET",
        "/apps/{id}/screens/{widget}",
        "open",
        Tui::Opened,
    ),
    entry(
        "GET",
        "/api/v1/sections",
        "sections",
        Tui::Gap("a reference, not a state"),
    ),
    entry(
        "GET",
        "/api/v1/sections/{id}/apps",
        "sections",
        Tui::Section,
    ),
    entry(
        "GET",
        "/api/v1/sections/{id}/data",
        "sections",
        Tui::Gap("JSON for programs: paapeos sections <id> --data; the section's tab draws its screen"),
    ),
    entry("GET", "/api/v1/sections/{id}/screen", "sections", Tui::Section),
    entry("GET", "/api/v1/apps/installed", "app list", Tui::App),
    entry(
        "POST",
        "/api/v1/apps/installed",
        "app install",
        Tui::Gap(APPS),
    ),
    entry(
        "GET",
        "/api/v1/apps/installed/{id}",
        "app show",
        Tui::Gap(APPS),
    ),
    entry(
        "PUT",
        "/api/v1/apps/installed/{id}",
        "app update",
        Tui::Gap(APPS),
    ),
    entry(
        "DELETE",
        "/api/v1/apps/installed/{id}",
        "app remove",
        Tui::Gap(APPS),
    ),
    entry(
        "POST",
        "/api/v1/apps/installed/{id}/enable",
        "app enable",
        Tui::Gap(APPS),
    ),
    entry(
        "POST",
        "/api/v1/apps/installed/{id}/disable",
        "app disable",
        Tui::Gap(APPS),
    ),
    entry(
        "GET",
        "/api/v1/apps/installed/{id}/screens/{widget}",
        "app screen",
        Tui::App,
    ),
    entry(
        "GET",
        "/api/v1/apps/installed/{id}/pictures/{picture}",
        "--",
        Tui::Gap(APP_BYTES),
    ),
    entry(
        "POST",
        "/api/v1/apps/installed/{id}/actions/{action}",
        "app run",
        Tui::Gap(APPS),
    ),
    entry(
        "GET",
        "/api/v1/apps/search",
        "app search",
        Tui::Gap("the search of the interface (/) finds tabs, things and actions; the global search is the command"),
    ),
    entry(
        "GET",
        "/api/v1/apps/requests",
        "requests",
        Tui::Module("overview"),
    ),
    entry(
        "GET",
        "/api/v1/apps/self/capabilities/{capability}",
        "--",
        Tui::Gap(APP_SECRET),
    ),
    entry(
        "GET",
        "/api/v1/events",
        "events",
        Tui::Gap(EVENTS),
    ),
    entry(
        "GET",
        "/api/v1/events/stream",
        "events --follow",
        Tui::Gap(EVENTS),
    ),
    entry(
        "GET",
        "/api/v1/notifications",
        "notifications list",
        Tui::Gap(NOTIFICATIONS),
    ),
    entry(
        "POST",
        "/api/v1/notifications/read",
        "notifications read",
        Tui::Gap(NOTIFICATIONS),
    ),
    entry(
        "GET",
        "/api/v1/notifications/subscriptions",
        "notifications subscriptions",
        Tui::Gap(NOTIFICATIONS),
    ),
    entry(
        "PUT",
        "/api/v1/notifications/subscriptions",
        "notifications subscribe",
        Tui::Gap(NOTIFICATIONS),
    ),
    entry(
        "POST",
        "/api/v1/ui/open",
        "open",
        Tui::Opened,
    ),
    entry(
        "POST",
        "/api/v1/qr",
        "command",
        Tui::Gap("a terminal shows the text of a secret; it has no picture to draw"),
    ),
    entry(
        "POST",
        "/api/v1/commands",
        "command",
        Tui::Gap("the terminal interface runs the restart with its own dialog; any other command of a screen runs with paapeos command"),
    ),
    entry(
        "GET",
        "/api/v1/network/filters/{id}",
        "net filter",
        Tui::Gap(NETWORK),
    ),
    entry(
        "GET",
        "/api/v1/network/firewalls/{id}",
        "net firewall",
        Tui::Gap(NETWORK),
    ),
    entry(
        "GET",
        "/api/v1/network/access/{id}",
        "net access",
        Tui::Gap(NETWORK),
    ),
    entry(
        "GET",
        "/api/v1/network/filters/{id}/queries",
        "net queries",
        Tui::Gap(NETWORK),
    ),
    entry("POST", "/api/v1/network/actions", "net pause", Tui::Gap(NETWORK)),
    entry(
        "GET",
        "/api/v1/comms/channels",
        "comms channels",
        Tui::Gap(COMMS),
    ),
    entry("GET", "/api/v1/comms/outbox/ui", "comms outbox", Tui::Gap(COMMS)),
    entry("GET", "/api/v1/comms/outbox", "comms outbox", Tui::Gap(COMMS)),
    entry("POST", "/api/v1/comms/send", "comms send", Tui::Gap(COMMS)),
    entry("POST", "/api/v1/comms/test", "comms test", Tui::Gap(COMMS)),
    entry(
        "POST",
        "/api/v1/comms/outbox/{id}/retry",
        "comms retry",
        Tui::Gap(COMMS),
    ),
    entry("GET", "/api/v1/home", "home", Tui::Module("home")),
    entry("GET", "/api/v1/home/ui", "home", Tui::Module("home")),
    entry("POST", "/api/v1/home/actions", "home act", Tui::Module("home")),
    entry("GET", "/api/v1/games", "games", Tui::Module("games")),
    entry("GET", "/api/v1/games/ui", "games", Tui::Module("games")),
    entry("GET", "/api/v1/games/consoles", "games", Tui::Module("games")),
    entry(
        "GET",
        "/api/v1/games/televisions",
        "games televisions",
        Tui::Opened,
    ),
    entry(
        "GET",
        "/api/v1/games/sent",
        "--",
        Tui::Gap("a television asks it for itself, with its own credential"),
    ),
    entry(
        "POST",
        "/api/v1/games/sent/{id}",
        "--",
        Tui::Gap("a television answers for itself, with its own credential"),
    ),
    entry("GET", "/api/v1/games/play", "games play", Tui::Module("games")),
    entry(
        "GET",
        "/api/v1/games/computers",
        "games computers",
        Tui::Module("games"),
    ),
    entry(
        "GET",
        "/api/v1/games/computers/ui",
        "games computers",
        Tui::Module("games"),
    ),
    entry(
        "GET",
        "/api/v1/games/library",
        "games",
        Tui::Opened,
    ),
    entry(
        "GET",
        "/api/v1/games/library/ui",
        "games",
        Tui::Opened,
    ),
    entry(
        "GET",
        "/api/v1/games/{service}/{id}/cover",
        "--",
        Tui::Gap("a terminal draws no images; the games screens of a browser do"),
    ),
    entry(
        "GET",
        "/api/v1/games/{service}/covers",
        "--",
        Tui::Gap("a terminal draws no images; a television asks for them in groups"),
    ),
    entry("GET", "/api/v1/packages", "packages", Tui::Module("packages")),
    entry("GET", "/api/v1/packages/ui", "packages", Tui::Module("packages")),
    entry("GET", "/api/v1/packages/repositories/{repository}", "packages show", Tui::Gap(PACKAGES)),
    entry("GET", "/api/v1/packages/repositories/{repository}/ways", "packages use", Tui::Gap(PACKAGES)),
    entry("GET", "/api/v1/projects", "projects", Tui::Module("code")),
    entry("GET", "/api/v1/projects/ui", "projects", Tui::Module("code")),
    entry(
        "GET",
        "/api/v1/projects/{service}/{owner}/{name}",
        "projects show",
        Tui::Gap(PROJECT),
    ),
    entry("GET", "/api/v1/updates/programs", "updates programs", Tui::Gap(PROGRAMS)),
    entry("GET", "/api/v1/updates/programs/{key}", "updates programs", Tui::Gap(PROGRAMS)),
    entry("GET", "/api/v1/updates/programs/{key}/files/{platform}", "updates programs", Tui::Gap(PROGRAMS)),
    entry("GET", "/api/v1/updates", "updates list", Tui::Module("updates")),
    entry("GET", "/api/v1/updates/ui", "updates", Tui::Module("updates")),
    entry("GET", "/api/v1/updates/runs", "updates runs", Tui::Gap(UPDATES)),
    entry("GET", "/api/v1/study", "study", Tui::Module("study")),
    entry("GET", "/api/v1/study/ui", "study", Tui::Module("study")),
    entry("POST", "/api/v1/study/decks", "study new", Tui::Gap(STUDY)),
    entry("DELETE", "/api/v1/study/decks/{id}", "study delete-deck", Tui::Opened),
    entry("GET", "/api/v1/study/decks/{id}/cards", "study cards", Tui::Opened),
    entry("POST", "/api/v1/study/decks/{id}/cards", "study add", Tui::Gap(STUDY)),
    entry("GET", "/api/v1/study/decks/{id}/due", "study due", Tui::Opened),
    entry("GET", "/api/v1/study/decks/{id}/due/ui", "study due", Tui::Opened),
    entry("POST", "/api/v1/study/cards/{id}/review", "study review", Tui::Opened),
    entry("PUT", "/api/v1/study/cards/{id}", "study update-card", Tui::Gap(STUDY)),
    entry("DELETE", "/api/v1/study/cards/{id}", "study delete-card", Tui::Gap(STUDY)),
    entry("GET", "/api/v1/files", "files", Tui::Module("files")),
    entry("GET", "/api/v1/files/ui", "files", Tui::Module("files")),
    entry("GET", "/api/v1/files/search", "files find", Tui::Gap(FILES)),
    entry("GET", "/api/v1/files/archive", "files get", Tui::Gap(FILES)),
    entry("PUT", "/api/v1/files/sent", "actions run", Tui::Gap(APP_BYTES)),
    entry("GET", "/api/v1/files/recent", "files recent", Tui::Gap(FILES_CHANGED)),
    entry("GET", "/api/v1/files/{source}", "files ls", Tui::Gap(FILES)),
    entry("GET", "/api/v1/files/{source}/thumb", "files thumb", Tui::Gap(FILES_CHANGED)),
    entry("GET", "/api/v1/files/{source}/trash", "files trash", Tui::Gap(FILES_CHANGED)),
    entry("GET", "/api/v1/files/{source}/uploads", "files uploads", Tui::Gap(FILES_CHANGED)),
    entry("GET", "/api/v1/files/{source}/uploads/{upload}", "files put", Tui::Gap(FILES_CHANGED)),
    entry("PUT", "/api/v1/files/{source}/uploads/{upload}", "files put", Tui::Gap(FILES_CHANGED)),
    entry("GET", "/api/v1/files/{source}/item", "files ls", Tui::Gap(FILES)),
    entry("GET", "/api/v1/files/{source}/content", "files get", Tui::Gap(FILES)),
    entry("GET", "/api/v1/messages", "messages", Tui::Module("messages")),
    entry("GET", "/api/v1/messages/ui", "messages", Tui::Module("messages")),
    entry(
        "GET",
        "/api/v1/messages/{inbox}/thread",
        "messages show",
        Tui::Opened,
    ),
    entry(
        "GET",
        "/api/v1/messages/{inbox}/thread/ui",
        "messages show",
        Tui::Opened,
    ),
    entry(
        "POST",
        "/api/v1/messages/{inbox}/read",
        "messages read",
        Tui::Opened,
    ),
    entry(
        "POST",
        "/api/v1/messages/{inbox}/reply",
        "messages reply",
        Tui::Gap(REPLY),
    ),
    entry(
        "POST",
        "/api/v1/pool/enrolments",
        "pool enroll",
        Tui::Gap(ACTS_ON_THE_POOL),
    ),
    entry(
        "GET",
        "/api/v1/pool/machines",
        "pool machines",
        Tui::Module("pool"),
    ),
    entry(
        "GET",
        "/api/v1/pool/machines/{id}",
        "pool show",
        Tui::Module("pool"),
    ),
    entry(
        "DELETE",
        "/api/v1/pool/machines/{id}",
        "pool remove",
        Tui::Gap(ACTS_ON_THE_POOL),
    ),
    entry(
        "POST",
        "/api/v1/pool/machines/{id}/drain",
        "pool drain",
        Tui::Gap(ACTS_ON_THE_POOL),
    ),
    entry(
        "PUT",
        "/api/v1/pool/machines/{id}/labels",
        "pool label",
        Tui::Gap(ACTS_ON_THE_POOL),
    ),
    entry(
        "POST",
        "/api/v1/tasks",
        "tasks run",
        Tui::Gap(ACTS_ON_THE_POOL),
    ),
    entry("GET", "/api/v1/tasks", "tasks list", Tui::Module("pool")),
    entry(
        "GET",
        "/api/v1/tasks/{id}",
        "tasks show",
        Tui::Module("pool"),
    ),
    entry(
        "GET",
        "/api/v1/tasks/{id}/logs",
        "tasks logs",
        Tui::Module("pool"),
    ),
    entry(
        "POST",
        "/api/v1/tasks/{id}/cancel",
        "tasks cancel",
        Tui::Gap(ACTS_ON_THE_POOL),
    ),
    entry(
        "POST",
        "/api/v1/tasks/{id}/retry",
        "tasks retry",
        Tui::Gap(ACTS_ON_THE_POOL),
    ),
    entry(
        "PUT",
        "/api/v1/pool/bundles/{digest}",
        "pool bundles add",
        Tui::Gap(ACTS_ON_THE_POOL),
    ),
    entry(
        "GET",
        "/api/v1/pool/bundles",
        "pool bundles",
        Tui::Gap("a list to read while adding or removing one, with paapeos pool bundles"),
    ),
    entry(
        "DELETE",
        "/api/v1/pool/bundles/{digest}",
        "pool bundles remove",
        Tui::Gap(ACTS_ON_THE_POOL),
    ),
    entry(
        "GET",
        "/api/v1/pool/attempts/bundles/{digest}",
        "--",
        Tui::Gap(AGENT),
    ),
    entry(
        "POST",
        "/api/v1/pool/join",
        "--",
        Tui::Gap("paapeos-agent join, on the new machine, with a token from paapeos pool enroll"),
    ),
    entry("POST", "/api/v1/pool/session", "--", Tui::Gap(AGENT)),
    entry("POST", "/api/v1/pool/heartbeat", "--", Tui::Gap(AGENT)),
    entry("POST", "/api/v1/pool/work", "--", Tui::Gap(AGENT)),
    entry("POST", "/api/v1/pool/attempts/start", "--", Tui::Gap(AGENT)),
    entry("POST", "/api/v1/pool/attempts/logs", "--", Tui::Gap(AGENT)),
    entry("PUT", "/api/v1/pool/attempts/artifacts", "--", Tui::Gap(AGENT)),
    entry(
        "GET",
        "/api/v1/tasks/{id}/artifacts",
        "tasks artifacts",
        Tui::Gap("the studio tab lists the files of its jobs; any task's with paapeos tasks artifacts"),
    ),
    entry(
        "GET",
        "/api/v1/tasks/{id}/artifacts/{generation}/{*name}",
        "tasks artifacts",
        Tui::Gap("a file to save, with paapeos tasks artifacts ID GENERATION/NAME"),
    ),
    entry(
        "POST",
        "/api/v1/pool/attempts/report",
        "--",
        Tui::Gap(AGENT),
    ),
    entry("GET", "/api/v1/studio/ui", "studio", Tui::Module("studio")),
    entry("GET", "/api/v1/studio/photos", "studio photos", Tui::Module("studio")),
    entry("GET", "/api/v1/studio/photos/ui", "studio photos", Tui::Module("studio")),
    entry(
        "GET",
        "/api/v1/studio/photos/search",
        "studio photos",
        Tui::Gap(STUDIO_SEARCH),
    ),
    entry(
        "GET",
        "/api/v1/studio/photos/{service}/{id}/thumbnail",
        "studio thumbnail",
        Tui::Gap(STUDIO_IMAGE),
    ),
    entry("GET", "/api/v1/studio/images", "studio images", Tui::Module("studio")),
    entry("GET", "/api/v1/studio/images/ui", "studio images", Tui::Module("studio")),
    entry("POST", "/api/v1/studio/images", "studio generate", Tui::Gap(STUDIO_ACTS)),
    entry(
        "GET",
        "/api/v1/studio/images/{service}/{job}",
        "studio image",
        Tui::Gap(STUDIO_ACTS),
    ),
    entry(
        "GET",
        "/api/v1/studio/images/{service}/{job}/{index}",
        "studio image",
        Tui::Gap(STUDIO_IMAGE),
    ),
    entry("GET", "/api/v1/studio/videos", "studio videos", Tui::Module("studio")),
    entry("GET", "/api/v1/studio/videos/ui", "studio videos", Tui::Module("studio")),
    entry("POST", "/api/v1/studio/videos", "studio video", Tui::Gap(STUDIO_ACTS)),
    entry("GET", "/api/v1/studio/games", "studio games", Tui::Module("studio")),
    entry("GET", "/api/v1/studio/games/ui", "studio games", Tui::Module("studio")),
    entry(
        "POST",
        "/api/v1/studio/games/{project}/builds",
        "studio build",
        Tui::Gap(STUDIO_ACTS),
    ),
    entry("POST", "/mcp", "call", Tui::Gap("a bridge for agents")),
    entry(
        "GET",
        "/.well-known/openid-configuration",
        "--",
        Tui::Gap("asked by an application, never by a person"),
    ),
    entry(
        "GET",
        "/openid/keys",
        "--",
        Tui::Gap("asked by an application, never by a person"),
    ),
    entry(
        "POST",
        "/openid/token",
        "--",
        Tui::Gap("asked by an application, never by a person"),
    ),
    entry(
        "GET",
        "/openid/userinfo",
        "--",
        Tui::Gap("asked by an application, never by a person"),
    ),
    entry(
        "POST",
        "/openid/userinfo",
        "--",
        Tui::Gap("asked by an application, never by a person"),
    ),
    entry("GET", "/healthz", "ping", Tui::Help),
    entry(
        "GET",
        "/forward-auth",
        "--",
        Tui::Gap("asked by the reverse proxy, never by a person"),
    ),
    entry(
        "GET",
        "/assets/{file}",
        "--",
        Tui::Gap("the web interface's files"),
    ),
    entry(
        "GET",
        "/api/v1/media/requests/search",
        "call media_find",
        Tui::Gap("the television and the shell have their own screens; a command finds what the library has and what can be asked for"),
    ),
    entry(
        "GET",
        "/api/v1/media/requests",
        "call media_requests",
        Tui::Gap("the television and the shell have their own screens; a command follows the requests"),
    ),
    entry(
        "GET",
        "/api/v1/media/search",
        "call media_find",
        Tui::Gap("the television and the shell have their own screens; a command finds what the library has and what can be asked for"),
    ),
    entry(
        "POST",
        "/api/v1/media/requests/{source}",
        "actions run media_request",
        Tui::Gap("the television and the shell have their own screens; a command asks for a title"),
    ),
    entry(
        "GET",
        "/api/v1/media/requests/{source}/title/{item}",
        "call media_wanted",
        Tui::Gap("the television and the shell have their own screens; a command reads the seasons of a title"),
    ),
    entry(
        "DELETE",
        "/api/v1/media/requests/{source}/{request}",
        "actions run media_request_cancel",
        Tui::Gap("the television and the shell have their own screens; a command takes a request back"),
    ),
    entry("GET", "/api/v1/media/requests/{source}/picture/{item}", "--", Tui::Gap("the television request screen")),
    entry("GET", "/api/v1/media/catalog", "--", Tui::Gap("the television catalogue and native media decoder")),
    entry(
        "GET",
        "/api/v1/media/home",
        "call media_title",
        Tui::Gap("the television and the shell have their own screens; a command reads the shelves"),
    ),
    entry("GET", "/api/v1/media/catalog/{source}/titles/{library}", "--", Tui::Gap("the television catalogue and native media decoder")),
    entry(
        "GET",
        "/api/v1/media/catalog/{source}/title/{item}",
        "call media_title",
        Tui::Gap("the television and the shell have their own screens; a command reads a title"),
    ),
    entry("GET", "/api/v1/media/catalog/{source}/picture/{item}", "--", Tui::Gap("the television catalogue and native media decoder")),
    entry("GET", "/api/v1/media/catalog/{source}/pictures", "--", Tui::Gap("the television catalogue and native media decoder")),
    entry("GET", "/api/v1/media/catalog/{source}/{library}", "--", Tui::Gap("the television catalogue and native media decoder")),
    entry("POST", "/api/v1/media/catalog/{source}/play", "--", Tui::Gap("the television catalogue and native media decoder")),
    entry(
        "GET",
        "/api/v1/media/players",
        "call media_players",
        Tui::Gap("the television and the shell have their own screens; a command lists the players"),
    ),
    entry(
        "POST",
        "/api/v1/media/catalog/{source}/watch",
        "actions run media_watch",
        Tui::Gap("the television and the shell have their own screens; a command plays on another device"),
    ),
    entry(
        "GET",
        "/api/v1/media/watch/{id}",
        "actions operation",
        Tui::Gap("the television and the shell have their own screens; the operation of media_watch says how it ended"),
    ),
    entry("GET", "/api/v1/media/stream/{id}", "--", Tui::Gap("the television catalogue and native media decoder")),
    entry(
        "GET",
        "/api/v1/media/subtitles",
        "call media_subtitles",
        Tui::Gap("the television and the shell have their own screens; a command reads the subtitles of a title"),
    ),
    entry(
        "POST",
        "/api/v1/media/subtitles/{source}",
        "actions run media_subtitle",
        Tui::Gap("the television and the shell have their own screens; a command asks for a subtitle"),
    ),
    entry("GET", "/tv/", "--", Tui::Gap("the optional television client")),
    entry("GET", "/tv/{file}", "--", Tui::Gap("the optional television client assets")),
    entry("GET", "/shell", "--", Tui::Gap(SHELL)),
    entry("GET", "/shell/theme.css", "--", Tui::Gap(SHELL)),
    entry("GET", "/shell/figure", "--", Tui::Gap(SHELL)),
    entry("GET", "/theme.css", "--", Tui::Gap("the colours of the web pages; the terminal has themes of its own")),
    entry("GET", "/shell/wallpapers/{file}", "--", Tui::Gap(SHELL)),
    entry(
        "GET",
        "/shell/wallpapers/night-city.webp",
        "--",
        Tui::Gap(SHELL),
    ),
    entry("GET", "/shell/assets/{file}", "--", Tui::Gap(SHELL)),
    entry("GET", "/shell/logos/{file}", "--", Tui::Gap(SHELL)),
    entry("GET", "/api/v1/menu", "sections", Tui::Module("*")),
    entry("GET", "/api/v1/shell/prefs", "--", Tui::Gap(SHELL)),
    entry("PUT", "/api/v1/shell/prefs", "--", Tui::Gap(SHELL)),
    entry("GET", "/api/v1/shell/themes", "--", Tui::Gap(SHELL)),
    entry("POST", "/api/v1/shell/themes/check", "--", Tui::Gap(SHELL)),
    entry(
        "GET",
        "/manifest.webmanifest",
        "--",
        Tui::Gap("installs the web interface as an app"),
    ),
    entry(
        "GET",
        "/sw.js",
        "--",
        Tui::Gap("the web interface's service worker"),
    ),
    entry(
        "GET",
        "/install",
        "--",
        Tui::Gap(INSTALL_SCRIPT),
    ),
    entry(
        "GET",
        "/install.ps1",
        "--",
        Tui::Gap(INSTALL_SCRIPT),
    ),
    entry(
        "GET",
        "/offline",
        "--",
        Tui::Gap("the web interface's offline page"),
    ),
];

/// The entry of one route.
#[must_use]
pub fn find(method: &str, path: &str) -> Option<&'static Entry> {
    ROUTES
        .iter()
        .find(|entry| entry.method == method && entry.path == path)
}
