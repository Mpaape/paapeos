//! The native actions of the catalog, and the apps' granted ones.

use paapeos_core::access::Level;
use paapeos_core::api::actions::{ActionParam, ActionSource, ActionSpec};
use paapeos_core::apps::{app_action_id, ActionDeclaration, InstalledApp, Param, ParamKind};
use paapeos_core::model::Role;
use serde_json::json;

/// Restart a workload.
pub const RESTART: &str = "restart_workload";
/// Create a token for a machine to join the pool.
pub const POOL_ENROL: &str = "pool_enrol";
/// Submit a task to the pool.
pub const POOL_SUBMIT: &str = "pool_submit";
/// Cancel a task.
pub const POOL_CANCEL: &str = "pool_cancel";
/// Run again a task whose last attempt is uncertain.
pub const POOL_RETRY: &str = "pool_retry";
/// Drain a machine, or let it take work again.
pub const POOL_DRAIN: &str = "pool_drain";
/// Install an app.
pub const APP_INSTALL: &str = "app_install";
/// Update an app.
pub const APP_UPDATE: &str = "app_update";
/// Remove an app.
pub const APP_REMOVE: &str = "app_remove";
/// Enable an app.
pub const APP_ENABLE: &str = "app_enable";
/// Disable an app.
pub const APP_DISABLE: &str = "app_disable";
/// Send a message.
pub const COMMS_SEND: &str = "comms_send";
/// Send a test message.
pub const COMMS_TEST: &str = "comms_test";
/// Send a delivery again.
pub const COMMS_RETRY: &str = "comms_retry";
/// Act on a network service.
pub const NETWORK_ACT: &str = "network_act";
/// Declare how far a service may be reached (ADR 33).
pub const EXPOSURE_DECLARE: &str = "exposure_declare";
/// Apply a reach to what runs a service (ADR 33).
pub const EXPOSURE_APPLY: &str = "exposure_apply";
/// Ask for a new certificate now (ADR 55).
pub const CERTIFICATES_RENEW: &str = "certificates_renew";
/// Queue a run of the built-in speed test.
pub const NETWORKING_SPEEDTEST: &str = "networking_speedtest";
/// Run a workflow of an image generator.
pub const STUDIO_IMAGE: &str = "studio_image_generate";
/// Apply a video preset to a source.
pub const STUDIO_VIDEO: &str = "studio_video_submit";
/// Build a game project.
pub const STUDIO_BUILD: &str = "studio_build";
/// Act on a device of the smart home.
pub const HOME_ACT: &str = "home_act";
/// Play a title on a player of a media source (ADR 62).
pub const MEDIA_WATCH: &str = "media_watch";
/// Ask the request manager for a film or a series (ADR 62).
pub const MEDIA_REQUEST: &str = "media_request";
/// Take a request for a film or a series back (ADR 62).
pub const MEDIA_REQUEST_CANCEL: &str = "media_request_cancel";
/// Ask the subtitle manager for a subtitle (ADR 62).
pub const MEDIA_SUBTITLE: &str = "media_subtitle";
/// Wakes a gaming computer and waits for its streaming service (ADR 50).
pub const GAMING_WAKE: &str = "gaming_wake";
/// Stops waiting for a gaming computer (ADR 50).
pub const GAMING_WAKE_CANCEL: &str = "gaming_wake_cancel";
/// Sends a game to a television of the house (ADR 50).
pub const GAMES_SEND: &str = "games_send";
/// Playing a game on the best gaming computer (ADR 50).
pub const GAMING_PLAY: &str = "gaming_play";
/// Ending what a gaming computer streams (ADR 50).
pub const GAMING_RELEASE: &str = "gaming_release";
/// Chooses a console on its video converter (ADR 61).
pub const CONSOLES_SELECT: &str = "consoles_select";
/// Changes a setting of a video converter (ADR 61).
pub const CONSOLES_SET: &str = "consoles_set";
/// Takes a video converter back to what its slot was saved with (ADR 61).
pub const CONSOLES_RESTORE: &str = "consoles_restore";
/// Mark a conversation of the caller's inbox read.
pub const MESSAGES_READ: &str = "messages_read";
/// Reply in a conversation of the caller's inbox.
pub const MESSAGES_REPLY: &str = "messages_reply";
/// Make a study deck.
pub const STUDY_NEW_DECK: &str = "study_new_deck";
/// Add a study card.
pub const STUDY_ADD: &str = "study_add";
/// Change a study card's sides.
pub const STUDY_UPDATE_CARD: &str = "study_update_card";
/// Answer a study card.
pub const STUDY_REVIEW: &str = "study_review";
/// Remove a study deck.
pub const STUDY_DELETE_DECK: &str = "study_delete_deck";
/// Remove a study card.
pub const STUDY_DELETE_CARD: &str = "study_delete_card";
/// Make a folder in one of the caller's sources of files (ADR 93).
pub const FILES_NEW_FOLDER: &str = "files_new_folder";
/// Give a file or a folder another name.
pub const FILES_RENAME: &str = "files_rename";
/// Move a file or a folder, to another source too.
pub const FILES_MOVE: &str = "files_move";
/// Copy a file or a folder, to another source too.
pub const FILES_COPY: &str = "files_copy";
/// Stop a copy, or a move to another source.
pub const FILES_COPY_STOP: &str = "files_copy_stop";
/// Send a file or a folder to the trash of its source.
pub const FILES_TRASH: &str = "files_trash";
/// Take something back from the trash.
pub const FILES_RESTORE: &str = "files_restore";
/// Erase what is in the trash for good.
pub const FILES_ERASE: &str = "files_erase";
/// Begin an upload.
pub const FILES_UPLOAD_OPEN: &str = "files_upload_open";
/// Send a part of an upload.
pub const FILES_UPLOAD_PART: &str = "files_upload_part";
/// Give a whole upload its name.
pub const FILES_UPLOAD_FINISH: &str = "files_upload_finish";
/// Drop an upload.
pub const FILES_UPLOAD_CANCEL: &str = "files_upload_cancel";
/// Mark the caller's notifications read.
pub const NOTIFICATIONS_READ: &str = "notifications_read";
/// What the caller chooses to be told of.
pub const NOTIFICATIONS_CHOOSE: &str = "notifications_choose";
/// What the caller chooses to be told of one installed app.
pub const NOTIFICATIONS_CHOOSE_APP: &str = "notifications_choose_app";
/// Remove the caller's notifications of one group, or all of them.
pub const NOTIFICATIONS_CLEAR: &str = "notifications_clear";
/// Refuse a device asking to sign in.
pub const DEVICE_REQUEST_DENY: &str = "device_request_deny";
/// End the access an approval let in, from its notice.
pub const DEVICE_ACCESS_UNDO: &str = "device_access_undo";
/// Say that something was stopped on purpose (ADR 63).
pub const ATTENTION_STOP: &str = "attention_stop";
/// Let something stopped on purpose alarm again.
pub const ATTENTION_RESUME: &str = "attention_resume";
/// Keep a program of an index for the house's devices (ADR 59).
pub const UPDATES_KEEP: &str = "updates_keep";
/// Stop keeping a program.
pub const UPDATES_FORGET: &str = "updates_forget";
/// Read the repositories of packages now (ADR 91).
pub const PACKAGES_READ: &str = "packages_read";
/// Look for updates and vulnerabilities now (ADR 34).
pub const UPDATES_SCAN: &str = "updates_scan";
/// Update one item now.
pub const UPDATES_APPLY: &str = "updates_apply";
/// Hold one item for some days.
pub const UPDATES_POSTPONE: &str = "updates_postpone";
/// Never offer the version an item is offered now again.
pub const UPDATES_SKIP: &str = "updates_skip";
/// Keep one item at what it runs, or let it move again.
pub const UPDATES_PIN: &str = "updates_pin";
/// Put back the version an item ran before its last update.
pub const UPDATES_RESTORE: &str = "updates_restore";
/// Automatic updates of one item on, off, or as the rules say.
pub const UPDATES_AUTO: &str = "updates_auto";
/// Choose the monthly window and the quiet nights.
pub const UPDATES_SCHEDULE: &str = "updates_schedule";
/// Let updates be applied again after a failure stopped them.
pub const UPDATES_RESUME: &str = "updates_resume";
/// Add somebody else's index of apps and programs (ADR 59).
pub const UPDATES_INDEX_ADD: &str = "updates_index_add";
/// Remove an index a person added.
pub const UPDATES_INDEX_REMOVE: &str = "updates_index_remove";
/// Install an app an index lists.
pub const UPDATES_INSTALL: &str = "updates_install";
/// Mark the reports of one failure solved (ADR 60).
pub const REPORTS_SOLVE: &str = "reports_solve";
/// Add a service, or change one (ADR 30).
pub const SETTINGS_SERVICE: &str = "settings_service_set";
/// Leave a service out, or take it back.
pub const SETTINGS_DISABLE: &str = "settings_service_disable";
/// Remove a service added from paapeOS.
pub const SETTINGS_REMOVE: &str = "settings_service_remove";
/// Change the DNS servers and the names compared.
pub const SETTINGS_NETWORK: &str = "settings_network_set";
/// Add a communications route, or replace one.
pub const SETTINGS_ROUTE: &str = "settings_comms_route_set";
/// Remove a communications route.
pub const SETTINGS_ROUTE_REMOVE: &str = "settings_comms_route_remove";
/// Choose the channels one kind of message goes to.
pub const SETTINGS_ROUTE_SWITCH: &str = "settings_comms_switch";
/// Change what every interface starts from.
pub const SETTINGS_INTERFACE: &str = "settings_interface_set";
/// Back to the file's value.
pub const SETTINGS_RESET: &str = "settings_reset";
/// Go back to an earlier version of the settings.
pub const SETTINGS_RESTORE: &str = "settings_restore";
/// End a signed-in session.
pub const PEOPLE_END_SESSION: &str = "people_end_session";
/// Revoke a program's credential.
pub const PEOPLE_REVOKE: &str = "people_revoke_credential";
/// Unlink a person's account at the identity provider (ADR 84).
pub const PEOPLE_UNLINK_ACCOUNT: &str = "people_account_unlink";
/// Add a person (ADR 44).
pub const PEOPLE_ADD: &str = "people_add";
/// Change a person: display name, role, sections.
pub const PEOPLE_SET: &str = "people_set";
/// Take a person out, with their sections and accounts.
pub const PEOPLE_REMOVE: &str = "people_remove";
/// Link a person to an account of a service, or unlink them.
pub const PEOPLE_LINK: &str = "people_link";
/// Say who may use a service, an installed app or a link (ADR 49).
pub const ACCESS_SET: &str = "access_set";
/// Give a user made in Settings what the file gives their name (ADR 44).
pub const PEOPLE_FROM_FILE: &str = "people_from_file";
/// The people actions that are changes of settings: checked, dry-run,
/// audited and undone as every other (ADR 44).
pub const PEOPLE_SETTINGS: [&str; 6] = [
    PEOPLE_ADD,
    PEOPLE_SET,
    PEOPLE_REMOVE,
    PEOPLE_LINK,
    ACCESS_SET,
    PEOPLE_FROM_FILE,
];

/// Whether `id` is an action of settings (ADR 30, 43).
#[must_use]
pub fn is_settings(id: &str) -> bool {
    id.starts_with("settings_") || PEOPLE_SETTINGS.contains(&id)
}

fn text(name: &str, max: u32, description: &str) -> ActionParam {
    let mut param = ActionParam::new(name, ParamKind::String, description);
    param.max_length = Some(max);
    param
}

fn number(name: &str, description: &str) -> ActionParam {
    let mut param = ActionParam::new(name, ParamKind::Integer, description);
    param.minimum = Some(1);
    param
}

/// A whole number from `least`, for a size, a seed or a time.
fn from(least: i64, name: &str, description: &str) -> ActionParam {
    let mut param = number(name, description);
    param.minimum = Some(least);
    param
}

fn choice(name: &str, choices: &[&str], description: &str) -> ActionParam {
    let mut param = ActionParam::new(name, ParamKind::Choice, description);
    param.choices = choices.iter().map(|c| (*c).to_string()).collect();
    param
}

fn object(name: &str, schema: serde_json::Value, description: &str) -> ActionParam {
    let mut param = ActionParam::new(name, ParamKind::Object, description);
    param.schema = Some(schema);
    param
}

fn grants() -> ActionParam {
    object(
        "grants",
        json!({
            "type": "object",
            "properties": {
                "reads": { "type": "array", "items": { "type": "string" } },
                "actions": { "type": "array", "items": { "type": "string" } },
                "notify": { "type": "boolean" },
            },
            "additionalProperties": false,
        }),
        "What the operator grants: nothing when absent",
    )
    .optional()
}

fn recipient() -> ActionParam {
    object(
        "recipient",
        json!({
            "type": "object",
            "properties": { "user": { "type": "string" }, "address": { "type": "string" } },
            "additionalProperties": false,
        }),
        "{\"user\": name} or {\"address\": e-mail address}",
    )
}

struct Native {
    id: &'static str,
    title: &'static str,
    description: &'static str,
    role: Role,
    confirm: Option<&'static str>,
    destructive: bool,
    dry_run: bool,
    follows: bool,
    params: Vec<ActionParam>,
}

impl Native {
    fn operator(id: &'static str, title: &'static str, description: &'static str) -> Native {
        Native {
            id,
            title,
            description,
            role: Role::Operator,
            confirm: None,
            destructive: false,
            dry_run: false,
            follows: false,
            params: Vec::new(),
        }
    }

    /// An action on the caller's own things: any person's.
    /// An action on the caller's own things: a member's too (ADR 31); the
    /// use case decides whose things they are.
    fn own(id: &'static str, title: &'static str, description: &'static str) -> Native {
        Native {
            role: Role::Member,
            ..Native::operator(id, title, description)
        }
    }

    fn spec(self) -> ActionSpec {
        ActionSpec {
            id: self.id.to_string(),
            title: self.title.to_string(),
            description: self.description.to_string(),
            params: self.params,
            role: self.role,
            confirm: self.confirm.map(str::to_string),
            destructive: self.destructive,
            dry_run: self.dry_run,
            follows: self.follows,
            source: ActionSource::Native,
        }
    }
}

/// The version of the settings the caller read, for compare-and-swap.
fn version() -> ActionParam {
    from(
        0,
        "version",
        "The version of the settings the change is based on (GET /api/v1/settings answers it); a newer one refuses the change with conflict",
    )
}

/// The person an action of people is about.
fn person() -> ActionParam {
    text(
        "name",
        64,
        "The person's name: what they are known by everywhere; it never changes",
    )
}

/// A person's accounts at the identity provider, in the actions that set
/// them.
fn accounts(description: &str) -> ActionParam {
    object(
        "accounts",
        json!({ "type": ["array", "string"], "items": { "type": "string" } }),
        description,
    )
    .optional()
}

fn optional_text(name: &str, max: u32, description: &str) -> ActionParam {
    text(name, max, description).optional()
}

/// The actions on the caller's files (ADR 93). Which source, and what in it,
/// the use case allows is the operator's configuration.
fn files() -> Vec<ActionSpec> {
    use paapeos_core::files::{IfExists, ACTION_PART_MAX, PATH_MAX};
    let source = || text("source", 64, "The id of the source, as files_list gives it");
    let path = |description: &str| text("path", PATH_MAX as u32, description);
    let what = || path("What it is, from the top of the source, such as Photos/2026/beach.jpg");
    let taken = || {
        choice(
            "if_exists",
            &IfExists::WORDS,
            "What to do when the name is taken: refuse (when left out), keep_both under the next free name, or replace, which sends what is there to the trash",
        )
        .optional()
    };
    let folder = || {
        text(
            "folder",
            PATH_MAX as u32,
            "The folder it goes into, from the top of the source; the top one when empty",
        )
        .optional()
    };
    let to_source = || {
        text(
            "to_source",
            64,
            "The id of the source it goes to; the same one when left out",
        )
        .optional()
    };
    let upload = || text("upload", 64, "The id files_upload_open answered");
    vec![
        Native {
            params: vec![source(), path("The new folder, whose parent is there already")],
            ..Native::own(FILES_NEW_FOLDER, "New folder", "Make a folder in one of the caller's sources of files. Refused when the name is taken, and in a source that is read only for the caller.")
        }
        .spec(),
        Native {
            params: vec![source(), what(), text("name", 255, "Its new name"), taken()],
            ..Native::own(FILES_RENAME, "Rename", "Give a file or a folder of the caller another name in the same folder. Never replaces another in silence.")
        }
        .spec(),
        Native {
            follows: true,
            params: vec![source(), what(), to_source(), folder(), taken()],
            ..Native::own(FILES_MOVE, "Move", "Move a file or a folder of the caller into another folder. To another source it is copied, and the original goes to the trash of its source once the copy is whole: follow the operation, whose result says how far it got.")
        }
        .spec(),
        Native {
            follows: true,
            params: vec![source(), what(), to_source(), folder(), taken()],
            ..Native::own(FILES_COPY, "Copy", "Copy a file, or a folder with all it holds, into another folder of the same source or of another. Nothing is under the final name until the copy is whole. It goes on after the answer: follow the operation, whose result says how far it got; files_copy_stop stops it.")
        }
        .spec(),
        Native {
            params: vec![text("operation", 64, "The operation files_copy or files_move answered")],
            ..Native::own(FILES_COPY_STOP, "Stop a copy", "Stop a copy, or a move to another source, the caller started: what was written is dropped and the original stays.")
        }
        .spec(),
        Native {
            confirm: Some("Move {path} to the trash? It stays there for 30 days."),
            params: vec![source(), what()],
            ..Native::own(FILES_TRASH, "Move to the trash", "Send a file or a folder of the caller to the trash of its source, where it stays for 30 days and files_restore takes it back. Use it only when the person asked.")
        }
        .spec(),
        Native {
            params: vec![source(), text("id", 64, "Its id in the trash, as files_trash_list gives it"), taken()],
            ..Native::own(FILES_RESTORE, "Restore from the trash", "Take a file or a folder back from the trash to where it was, making its folder again when that is gone.")
        }
        .spec(),
        Native {
            destructive: true,
            follows: true,
            confirm: Some("Erase it from the trash for good? It cannot be brought back."),
            params: vec![source(), text("id", 64, "Its id in the trash; everything in it when left out").optional()],
            ..Native::own(FILES_ERASE, "Erase for good", "Erase one thing from the trash of a source, or all it holds when id is left out. It cannot be brought back. Use it only when the person asked for exactly that.")
        }
        .spec(),
        Native {
            params: vec![
                source(),
                path("Where the file will be; its folder is there already"),
                from(0, "size", "How many bytes the file has"),
                optional_text("modified", 40, "When the file last changed, such as 2027-01-01T00:00:00Z; kept as its date"),
                taken(),
            ],
            ..Native::own(FILES_UPLOAD_OPEN, "Begin an upload", "Say that a file is coming: how large it is and where it will be. Then send its parts in order with files_upload_part, and end with files_upload_finish. Nothing is under that name before the end.")
        }
        .spec(),
        Native {
            params: vec![
                source(),
                upload(),
                from(0, "offset", "Where the part starts: how many bytes the upload received so far"),
                text("data", (ACTION_PART_MAX / 3 * 4 + 4) as u32, "The bytes of the part, in base64, at most 512 KiB of them"),
            ],
            ..Native::own(FILES_UPLOAD_PART, "Send a part of an upload", "Send the next part of an upload, in base64. A larger part goes as it is to PUT /api/v1/files/{source}/uploads/{id}. Refused at another offset than where the upload got: files_uploads says where to go on.")
        }
        .spec(),
        Native {
            params: vec![source(), upload(), taken()],
            ..Native::own(FILES_UPLOAD_FINISH, "End an upload", "Give an upload its name once every byte came. When the name was taken meanwhile it is refused and the upload is kept: end it again with another if_exists.")
        }
        .spec(),
        Native {
            params: vec![source(), upload()],
            ..Native::own(FILES_UPLOAD_CANCEL, "Cancel an upload", "Drop an upload that did not end, and what came of it.")
        }
        .spec(),
    ]
}

/// The right each action on files needs of the source; `None` for one that
/// needs only what its other half did.
pub(crate) fn file_right(id: &str) -> Option<paapeos_core::files::FileRight> {
    use paapeos_core::files::FileRight;
    Some(match id {
        FILES_NEW_FOLDER => FileRight::NewFolder,
        FILES_RENAME => FileRight::Rename,
        FILES_MOVE => FileRight::Move,
        FILES_COPY => FileRight::Copy,
        FILES_TRASH => FileRight::Trash,
        FILES_RESTORE => FileRight::Restore,
        FILES_ERASE => FileRight::Erase,
        id if id.starts_with("files_upload_") => FileRight::Upload,
        _ => return None,
    })
}

/// The actions of settings (ADR 30) and of people.
fn settings() -> Vec<ActionSpec> {
    let id = || {
        text(
            "id",
            64,
            "The service's id: lowercase letters, digits and -",
        )
    };
    vec![
        Native {
            dry_run: true,
            params: vec![
                id(),
                optional_text("adapter", 32, "Its adapter (paaped --adapters lists them); required for a new service"),
                optional_text("name", 120, "The name people read; empty clears it"),
                optional_text("url", 2048, "Where it answers, http:// or https://; empty clears it"),
                optional_text("token_file", 4096, "The file that holds its credential, never the credential itself. Required again whenever url or adapter changes on a service that has one; empty sends none"),
                optional_text("runs_on", 120, "Where it runs, in the owner's words"),
                optional_text("category", 64, "When set, it is also an app, in this group"),
                optional_text("place", 8, "Where it stands in the launcher: everyday, system, tools or hidden; empty leaves it to its kind"),
                optional_text("health_path", 512, "The path asked to learn whether it answers"),
                object("options", json!({ "type": "object" }), "The adapter's own options, whole").optional(),
                optional_text("private_to", 64, "For a new service, the person who alone may use it until access_set lets others; left out, whoever adds it. A program must give it"),
                version(),
            ],
            ..Native::operator(
                SETTINGS_SERVICE,
                "Add or change a service",
                "Add a service of the registry, or change one field by field; the whole configuration is checked first. A dry run tries the service and changes nothing. Settings changed here win over the configuration file.",
            )
        }
        .spec(),
        Native {
            dry_run: true,
            params: vec![
                id(),
                ActionParam::new("disabled", ParamKind::Boolean, "true leaves it out; false takes it back"),
                version(),
            ],
            ..Native::operator(SETTINGS_DISABLE, "Disable or enable a service", "Leave a service out of the registry, or take it back, without forgetting it.")
        }
        .spec(),
        Native {
            destructive: true,
            dry_run: true,
            confirm: Some("Remove service {id}? It was added here; the configuration file is not changed."),
            params: vec![id(), version()],
            ..Native::operator(SETTINGS_REMOVE, "Remove a service", "Remove a service that was added from paapeOS. One declared in the configuration file can only be disabled.")
        }
        .spec(),
        Native {
            dry_run: true,
            params: vec![
                object(
                    "resolvers",
                    json!({ "type": ["array", "string"], "items": { "type": "object", "properties": { "name": { "type": "string" }, "address": { "type": "string" } }, "required": ["name", "address"], "additionalProperties": false } }),
                    "The DNS servers, whole: a list of {name, address}, or lines of \"name address\"",
                )
                .optional(),
                object(
                    "names",
                    json!({ "type": ["array", "string"], "items": { "type": "string" } }),
                    "The names to resolve, whole: a list, or one per line",
                )
                .optional(),
                ActionParam::new("measure", ParamKind::Boolean, "Whether the network measures itself, for the map; false forgets what was measured").optional(),
                version(),
            ],
            ..Native::operator(SETTINGS_NETWORK, "Change the network settings", "Replace the DNS servers compared and the names resolved on each, or say whether the network measures itself.")
        }
        .spec(),
        Native {
            dry_run: true,
            params: vec![
                number("index", "The route to replace, counted from 1; left out, a route is added at the end").optional(),
                object(
                    "kinds",
                    json!({ "type": ["array", "string"], "items": { "type": "string", "enum": ["alert", "notice", "transactional", "digest"] } }),
                    "The kinds of message it takes: a list, or one per line; left out, every kind",
                )
                .optional(),
                choice("min_priority", &["low", "normal", "high", "urgent"], "The lowest priority it takes; left out, low").optional(),
                object(
                    "channels",
                    json!({ "type": ["array", "string"], "items": { "type": "string" } }),
                    "The channels of [comms.channels] it sends to: a list, or one per line",
                ),
                ActionParam::new("digest", ParamKind::Boolean, "Collect into the next digest instead of sending at once").optional(),
                version(),
            ],
            ..Native::operator(SETTINGS_ROUTE, "Add or change a route", "Add a communications route, or replace one whole. The channels, their secrets, the users and the quiet hours stay in the configuration file.")
        }
        .spec(),
        Native {
            destructive: true,
            dry_run: true,
            confirm: Some("Remove route {index}? Settings, History brings it back."),
            params: vec![number("index", "The route, counted from 1"), version()],
            ..Native::operator(SETTINGS_ROUTE_REMOVE, "Remove a route", "Remove one communications route; the others keep their order.")
        }
        .spec(),
        Native {
            dry_run: true,
            params: vec![
                choice("kind", &["alert", "notice", "transactional", "digest"], "The kind of message"),
                object(
                    "channels",
                    json!({ "type": ["array", "string"], "items": { "type": "string" } }),
                    "The channels of [comms.channels] that kind goes to: a list, or names separated by commas; every other channel is turned off for it, and left out, all are",
                )
                .optional(),
                version(),
            ],
            ..Native::operator(SETTINGS_ROUTE_SWITCH, "Choose the channels of a kind of message", "Say which channels messages of one kind go to. Every other kind goes where it went, at the priority and with the digest it had: the routes are rewritten to say so.")
        }
        .spec(),
        Native {
            dry_run: true,
            params: vec![
                choice("default_lang", &["en", "es", "pt"], "The language for whoever asks for none").optional(),
                optional_text("theme", 32, "auto, or a built-in theme: light, dark, cyberpunk..."),
                ActionParam::new("shell", ParamKind::Boolean, "The visual shell at /shell, on or off").optional(),
                object(
                    "sections",
                    json!({ "type": "object", "additionalProperties": { "type": "object", "properties": { "order": { "type": "integer", "minimum": 0 }, "hidden": { "type": "boolean" } }, "additionalProperties": false } }),
                    "By section id: {order, hidden}",
                )
                .optional(),
                version(),
            ],
            ..Native::operator(SETTINGS_INTERFACE, "Change the interface", "What every interface starts from: language, theme, the shell, the sections' order and visibility. A person's own choice still wins for them.")
        }
        .spec(),
        Native {
            dry_run: true,
            params: vec![
                text("key", 128, "The key changed here, such as services.films or server.default_lang"),
                version(),
            ],
            ..Native::operator(SETTINGS_RESET, "Back to the file's value", "Forget what was changed here for one key: the configuration file's value, or the default, applies again.")
        }
        .spec(),
        Native {
            dry_run: true,
            confirm: Some("Go back to the settings of version {to}?"),
            params: vec![from(0, "to", "The version to go back to"), version()],
            ..Native::operator(SETTINGS_RESTORE, "Go back to an earlier version", "Save the settings as they were at an earlier version, as a new version.")
        }
        .spec(),
        Native {
            dry_run: true,
            params: vec![
                person(),
                choice("role", &["operator", "viewer", "member"], "What they may do: operator acts, viewer reads every module, member sees what is shown to all users"),
                optional_text("display", 64, "The name people read"),
                accounts("The addresses of their accounts at the identity provider, at most 8: a list, or one per line. Signing in there with one the provider verified is signing in as them"),
                version(),
            ],
            ..Native::operator(PEOPLE_ADD, "Add a person", "Add a user to the server. They hold no token: they sign in with an account at the identity provider, or a device is let in for them from /device?for=<name>, with the approver's own proof.")
        }
        .spec(),
        Native {
            dry_run: true,
            params: vec![
                person(),
                optional_text("display", 64, "The name people read; empty forgets the one given here"),
                choice("role", &["operator", "viewer", "member"], "Their role; their devices sign in again").optional(),
                object(
                    "sees",
                    json!({ "type": ["array", "string"], "items": { "type": "string" } }),
                    "Exactly the sections, among those that name their readers, they read: a list of section ids, or one per line",
                )
                .optional(),
                accounts("Exactly the addresses of their accounts at the identity provider, at most 8: a list, or one per line. Taking one out ends the sessions opened with it"),
                version(),
            ],
            ..Native::operator(PEOPLE_SET, "Change a person", "Rename a person (their display name), change their role, choose the sections they read, or set their accounts at the identity provider. Their name never changes.")
        }
        .spec(),
        Native {
            destructive: true,
            dry_run: true,
            confirm: Some("Remove {name}? Their devices are signed out and their accounts unlinked; Settings → History brings them back."),
            params: vec![person(), version()],
            ..Native::operator(PEOPLE_REMOVE, "Remove a person", "Take a person out: their token of the file is refused, their devices, program credentials and grants end, and they leave every section and account. The last operator is never removed.")
        }
        .spec(),
        Native {
            dry_run: true,
            params: vec![
                person(),
                text("service", 64, "The service: an inbox, a photo library, a folder"),
                choice("as", &["owner", "reader"], "owner: the account is theirs alone (options.person); reader: it is shared with them (options.readers)"),
                ActionParam::new("linked", ParamKind::Boolean, "true links them; false unlinks them").optional(),
                version(),
            ],
            ..Native::operator(PEOPLE_LINK, "Link a person to an account", "Link a person to their own folders, photos or inbox, or to one shared with them, or unlink them.")
        }
        .spec(),
        Native {
            dry_run: true,
            params: vec![
                choice("kind", &["service", "app", "link"], "What it is about: a service, an installed app, or a link of the configuration"),
                text("id", 120, "The service's or the app's id, or the link's name"),
                optional_text("person", 120, "The person's name; or give household for all users"),
                ActionParam::new("household", ParamKind::Boolean, "true: everyone who signs in as a person, instead of one person").optional(),
                choice("may", &Level::ALL.map(Level::slug), "How far they get, each including the ones before it: discover (know it is there), open (its address), read (what it holds), operate (its actions); none takes it away").optional(),
                object(
                    "only",
                    json!({ "type": ["array", "string"], "items": { "type": "string" } }),
                    "For a service, the only capabilities they get: a list, or one per line; \"all\" for every one. Left out, those they have stay",
                )
                .optional(),
                ActionParam::new("agents", ParamKind::Boolean, "Whether agents and apps get what the person behind them is granted").optional(),
                version(),
            ],
            ..Native::operator(ACCESS_SET, "Say who may use something", "Grant one person, or all users, a service, an installed app or a link, or take it away. The first change of something without a rule starts from what each person's role gives them now. paapeOS shows or hides the entry; the service itself decides who gets in at its own address.")
        }
        .spec(),
        Native {
            dry_run: true,
            params: vec![
                person(),
                optional_text("key", 128, "Where the file names them, such as services.photos, access.services.films or sections.money, as the People part lists it; left out, all of it"),
                version(),
            ],
            ..Native::operator(PEOPLE_FROM_FILE, "Give what the file gives by name", "The configuration file may name a user who was made in Settings: by itself that gives them nothing. This writes in the settings exactly what the file says of them.")
        }
        .spec(),
        Native {
            destructive: true,
            confirm: Some("End this session? Its device must sign in again."),
            params: vec![text("id", 128, "The session's id, as GET /api/v1/sessions lists it")],
            ..Native::operator(PEOPLE_END_SESSION, "End a session", "Sign a session out, and the devices it approved.")
        }
        .spec(),
        Native {
            destructive: true,
            confirm: Some("Revoke this credential? The program holding it is refused from now on."),
            params: vec![text("id", 64, "The credential's id, as GET /api/v1/credentials lists it")],
            ..Native::operator(PEOPLE_REVOKE, "Revoke a credential", "Revoke a program's credential. The last way an operator has in is never revoked.")
        }
        .spec(),
        Native {
            destructive: true,
            confirm: Some("Unlink {account} from {name}? The sessions opened with it end; the next sign-in with this verified address links it again."),
            params: vec![
                person(),
                text("account", 254, "The address of the account, one of theirs"),
            ],
            ..Native::operator(PEOPLE_UNLINK_ACCOUNT, "Unlink an account", "Forget which account at the identity provider an address of a person is, for when it was replaced there. The address stays theirs: the next sign-in with it, verified by the provider, links it anew.")
        }
        .spec(),
    ]
}

/// Every native action, in a stable order.
#[must_use]
pub fn native() -> Vec<ActionSpec> {
    let id = || text("id", 32, "The app's id");
    vec![
        Native {
            confirm: Some("Restart {kind} {source}/{scope}/{name}? Every instance is replaced, one at a time."),
            destructive: true,
            dry_run: true,
            follows: true,
            params: vec![
                // The use case checks the names and audits a bad one: no limit here.
                ActionParam::new(
                    "source",
                    ParamKind::String,
                    "The [[services]] id that reports it, as in infra's workloads; may be left out when one service can restart",
                )
                .optional(),
                ActionParam::new("scope", ParamKind::String, "Its scope in that source, such as a namespace (namespace is still read)"),
                choice(
                    "kind",
                    &["service", "replicated", "per_machine", "unit", "virtual_machine"],
                    "The workload's kind (Deployment, StatefulSet and DaemonSet are still read)",
                ),
                ActionParam::new("name", ParamKind::String, "The workload's name"),
            ],
            ..Native::operator(
                RESTART,
                "Restart a workload",
                "Rolling restart of a workload: every instance is replaced, one at a time. Only the scopes the owner allowed for that source; audited. The operation succeeds once every instance is ready again.",
            )
        }
        .spec(),
        Native {
            params: vec![text(
                "key",
                64,
                "The failure's code and place, as GET /api/v1/reports names it: W-SVC-502@media",
            )],
            ..Native::operator(
                REPORTS_SOLVE,
                "Mark a report solved",
                "Mark the reports of one failure solved; a later report of the same code and place opens it again. Audited.",
            )
        }
        .spec(),
        Native {
            params: vec![
                number("ttl_seconds", "How long the token can be used").optional(),
                text("note", 128, "What the token is for").optional(),
                number("machine", "Join again as this machine").optional(),
            ],
            ..Native::operator(
                POOL_ENROL,
                "Create an enrolment token",
                "A single-use token for a machine to join the pool; answered once. Audited.",
            )
        }
        .spec(),
        Native {
            dry_run: true,
            params: vec![
                text("name", 64, "The task's name"),
                text("kind", 64, "What kind of work it is"),
                text("profile", 64, "The [pool.profiles] entry it runs under"),
                object("spec", json!({ "type": "object" }), "What it runs: a command or an image, as POST /api/v1/tasks takes it"),
                object("inputs", json!({ "type": "array" }), "What it needs before it runs").optional(),
                object("requirements", json!({ "type": "object" }), "What it needs from the machine").optional(),
                choice("retry", &["never", "idempotent"], "Whether it may run again on its own").optional(),
                number("max_attempts", "How many attempts may start").optional(),
                choice("priority", &["interactive", "normal", "batch"], "How soon it should run").optional(),
            ],
            ..Native::operator(
                POOL_SUBMIT,
                "Submit a task",
                "Submit a task to the machine pool; the scheduler chooses the machine. dry_run answers the machine it would choose now and why, storing nothing. Audited.",
            )
        }
        .spec(),
        Native {
            destructive: true,
            confirm: Some("Cancel task {task}?"),
            params: vec![number("task", "The task")],
            ..Native::operator(
                POOL_CANCEL,
                "Cancel a task",
                "Cancel a task. One that runs stops when its machine confirms. Audited.",
            )
        }
        .spec(),
        Native {
            destructive: true,
            confirm: Some("Run task {task} again? Its last attempt may have run, so it may run twice."),
            params: vec![number("task", "The task")],
            ..Native::operator(
                POOL_RETRY,
                "Retry a task",
                "Run again a task whose last attempt's outcome is not known; it may then have run twice. Audited.",
            )
        }
        .spec(),
        Native {
            params: vec![
                number("machine", "The machine"),
                ActionParam::new("drain", ParamKind::Boolean, "true to drain it, false to let it take work again"),
            ],
            ..Native::operator(
                POOL_DRAIN,
                "Drain a machine",
                "Drain a machine of the pool (it finishes what it runs and takes nothing new), or let it take work again. Audited.",
            )
        }
        .spec(),
        Native {
            params: vec![
                text("endpoint", 512, "The address of an http app").optional(),
                text("manifest", 65_536, "The manifest of a link or native app, as TOML").optional(),
                grants(),
                text("service", 64, "For a native app: the [[services]] id it talks to").optional(),
                ActionParam::new("disabled", ParamKind::Boolean, "Install it disabled").optional(),
            ],
            ..Native::operator(
                APP_INSTALL,
                "Install an app",
                "Install an app: an http app from its address (endpoint), a link or native app from its manifest (TOML). Grants nothing that is not in grants. Audited. Answers the app's secret once.",
            )
        }
        .spec(),
        Native {
            params: vec![
                id(),
                text("manifest", 65_536, "The newer manifest, as TOML").optional(),
                grants(),
            ],
            ..Native::operator(
                APP_UPDATE,
                "Update an app",
                "Update an app to a newer manifest (read again from an http app; given as TOML for the others), or change its grants. Audited.",
            )
        }
        .spec(),
        Native {
            destructive: true,
            confirm: Some("Remove the app {id} and its manifests?"),
            params: vec![id()],
            ..Native::operator(APP_REMOVE, "Remove an app", "Remove an installed app and its manifests. Audited.")
        }
        .spec(),
        Native {
            params: vec![id()],
            ..Native::operator(APP_ENABLE, "Enable an app", "Enable an installed app. Audited.")
        }
        .spec(),
        Native {
            params: vec![id()],
            ..Native::operator(
                APP_DISABLE,
                "Disable an app",
                "Disable an installed app: kept, but never contacted nor shown. Audited.",
            )
        }
        .spec(),
        Native {
            params: vec![
                choice("kind", &["alert", "notice", "transactional", "digest"], "The kind of message"),
                choice("priority", &["low", "normal", "high", "urgent"], "How urgent").optional(),
                recipient(),
                text("subject", 200, "The subject"),
                text("text", 65_536, "The text"),
                text("html", 262_144, "The same as HTML").optional(),
                text("dedup_key", 128, "Sends once per key").optional(),
            ],
            ..Native::operator(
                COMMS_SEND,
                "Send a message",
                "Send a message through the communications layer; the owner's routes choose the channels by kind and priority. Use it only when the owner asked. Audited.",
            )
        }
        .spec(),
        Native {
            params: vec![
                text("channel", 64, "The channel"),
                ActionParam {
                    required: false,
                    ..recipient()
                },
            ],
            ..Native::operator(
                COMMS_TEST,
                "Send a test message",
                "Send a test message through one channel, to a recipient or to the caller. Audited.",
            )
        }
        .spec(),
        Native {
            confirm: Some("Send delivery {id} again? An uncertain one may then arrive twice."),
            params: vec![number("id", "The delivery")],
            ..Native::operator(
                COMMS_RETRY,
                "Send a delivery again",
                "Send again a delivery that is dead or uncertain; an uncertain one may then arrive twice. Audited.",
            )
        }
        .spec(),
        Native {
            confirm: Some("Declare {service} reachable from {reach}? Opening beyond the local network is recorded with your name."),
            params: vec![
                text("service", 64, "The service's id"),
                choice("reach", &["house", "vpn", "internet"], "house (the local network only), vpn, or internet (behind sign-in)"),
                optional_text("reason", 200, "Why; required to open beyond the local network"),
                from(1, "days", "Ends after this many days, then counts as local network only again").optional(),
                ActionParam::new("confirm", ParamKind::Boolean, "true once the owner agreed; required to open beyond the local network").optional(),
            ],
            ..Native::operator(
                EXPOSURE_DECLARE,
                "Declare how far a service may be reached",
                "Declare a service house (local network only, the default), vpn or internet. Opening beyond the local network needs a reason, confirm, and sign-in seen in front of the service; it can end after some days. Changes no network by itself: it changes what is compared, and what applying writes. Audited.",
            )
        }
        .spec(),
        Native {
            dry_run: true,
            confirm: Some("Write this change to {service}? It is checked afterwards and undone by itself if the service or paapeOS stops answering."),
            params: vec![
                text("service", 64, "The service's id"),
                choice("reach", &["house", "vpn", "internet"], "The reach to apply; the declared one when absent").optional(),
                ActionParam::new("confirm", ParamKind::Boolean, "true once the owner saw the change and agreed; without it the answer is the change, and nothing is written").optional(),
            ],
            destructive: true,
            ..Native::operator(
                EXPOSURE_APPLY,
                "Apply a reach",
                "Write a service's reach to the cluster: a network policy and the proxy's allow-list. Off unless [exposure] apply. Without confirm, answers the exact change; with it, writes, checks that the service and paapeOS still answer, and undoes by itself when one does not. Refused when the proxy does not see the client's own address.",
            )
        }
        .spec(),
        Native {
            confirm: Some("Ask the authority for a new certificate for {service} now? Public authorities limit how many they issue."),
            params: vec![text("service", 64, "The id of the service of adapter acme")],
            ..Native::operator(
                CERTIFICATES_RENEW,
                "Renew a certificate now",
                "Queue one renewal of a certificate paapeOS obtains itself, due or not. It runs in the background for up to some minutes; Settings, Certificates and the audit log say how it went. paapeOS renews by itself in time, so use it only when the owner asked. The key never leaves the server's files. A proxy may have to be reloaded by its owner afterwards. Audited and limited.",
            )
        }
        .spec(),
        Native {
            params: vec![
                object(
                    "action",
                    json!({
                        "type": "object",
                        "properties": {
                            "action": { "type": "string", "enum": ["pause_filtering", "resume_filtering", "add_record", "remove_record", "list_name", "unlist_name", "revoke_peer"] },
                            "source": { "type": "string" },
                            "minutes": { "type": "integer", "minimum": 1, "maximum": 1440 },
                            "name": { "type": "string" },
                            "answer": { "type": "string" },
                            "list": { "type": "string", "enum": ["allow", "block"] },
                            "peer": { "type": "string" },
                        },
                        "required": ["action", "source"],
                        "additionalProperties": false,
                    }),
                    "{\"action\": \"pause_filtering\", \"source\", \"minutes\"} | resume_filtering {source} | add_record / remove_record {source, name, answer} | list_name {source, name, list: allow|block} | unlist_name {source, name} | revoke_peer {source, peer}",
                ),
                ActionParam::new("confirm", ParamKind::Boolean, "true once the owner agreed to this exact action"),
            ],
            destructive: true,
            ..Native::operator(
                NETWORK_ACT,
                "Act on a network service",
                "Pause or resume filtering, add or remove a local record, allow, block or unlist a name, take a device out of a way in (revoke_peer). Never enrols a device: its key is shown once to a person, never kept nor given to an agent. Use it only when the owner asked, and set confirm only once they agreed. Audited and limited.",
            )
        }
        .spec(),
        Native {
            confirm: Some("Run a speed test now? It uses the configured internet connection for a few seconds."),
            ..Native::operator(
                NETWORKING_SPEEDTEST,
                "Run a speed test now",
                "Queues one run of the built-in speed test configured in [networking.speedtest]; it runs in the background, never overlapping another run, and its result is kept in the history. Operator only; audited.",
            )
        }
        .spec(),
        Native {
            params: vec![
                text("workflow", 64, "The workflow's id, as the image generators list it"),
                text("prompt", 2000, "What to make"),
                text("negative", 2000, "What to avoid").optional(),
                from(0, "seed", "The same seed makes the same image again").optional(),
                from(64, "width", "In pixels, a multiple of 8").optional(),
                from(64, "height", "In pixels, a multiple of 8").optional(),
                number("steps", "How many steps").optional(),
                text("model", 256, "A model the generator lists").optional(),
            ],
            ..Native::operator(
                STUDIO_IMAGE,
                "Generate an image",
                "Run one of the operator's workflows with typed parameters only; each workflow says which it takes. Answers the generator's service and the job's id: the operation succeeds once the generator took the job. Audited as studio.images.generate, without the prompt. paapeOS adds no content filter.",
            )
        }
        .spec(),
        Native {
            params: vec![
                text("preset", 64, "The preset's id, as the video jobs list it"),
                object(
                    "source",
                    json!({
                        "type": "object",
                        "properties": {
                            "bundle": { "type": "string", "pattern": "^[0-9a-f]{64}$" },
                            "file": { "type": "string" },
                        },
                        "required": ["bundle", "file"],
                        "additionalProperties": false,
                    }),
                    "{\"bundle\": the SHA-256 of a bundle of the pool, \"file\": a file in it}",
                ),
                from(0, "start_ms", "For a cut: where it starts, in milliseconds").optional(),
                from(0, "end_ms", "For a cut: where it ends, in milliseconds").optional(),
                from(0, "at_ms", "For a thumbnail: the moment, in milliseconds").optional(),
            ],
            ..Native::operator(
                STUDIO_VIDEO,
                "Start a video job",
                "Apply one of the operator's presets to a file of a bundle of the pool, never a command line. A task of the machine pool, under the Studio's profile: the scheduler chooses the machine. The operation succeeds once the task is accepted; follow it with tasks. Audited.",
            )
        }
        .spec(),
        Native {
            params: vec![
                text("project", 64, "The project's id, as the game projects list it"),
                text("export", 128, "One of the project's exports"),
                text("commit", 64, "The commit, by its full id"),
            ],
            ..Native::operator(
                STUDIO_BUILD,
                "Build a game project",
                "Build a project at a commit with one of the exports it lists, never a command line. A task of the machine pool, under the Studio's profile: the scheduler chooses the machine. The operation succeeds once the task is accepted; follow it with tasks. Audited.",
            )
        }
        .spec(),
        Native {
            destructive: true,
            params: vec![
                text("device", 255, "The device's id, such as light.kitchen"),
                choice("action", &["on", "off", "dim", "set_temperature", "run_scene"], "What to do"),
                object("value", json!({ "type": "number" }), "The brightness from 1 to 100, or the temperature").optional(),
                ActionParam::new("confirm", ParamKind::Boolean, "true once the owner agreed to this exact action: what opens the home needs it").optional(),
            ],
            ..Native::operator(
                HOME_ACT,
                "Act on a smart-home device",
                "Turn a device on or off, dim a light, set a thermostat or run a scene. Only devices the owner allowed in [home] allow; what opens the home (locks, alarms, doors, garage doors, windows) only by its exact id there, and with confirm: true, only when the owner asked for exactly that. Use it only when the owner asked. Audited and limited.",
            )
        }
        .spec(),
        Native {
            dry_run: true,
            follows: true,
            params: vec![
                text("source", 64, "The media source's id, as the media catalogue lists it"),
                text("item", 200, "The title's id in that source"),
                text("player", 200, "The player's id, as GET /api/v1/media/players lists it"),
                ActionParam::new("resume", ParamKind::Boolean, "Go on from where the title was left, the default; false starts it over").optional(),
            ],
            ..Native::operator(
                MEDIA_WATCH,
                "Watch on a player",
                "Tell the media server's own application on a television or another device to play a title. If the player is not there yet, the server looks for it for a short while, and the operation ends when the title was seen playing there or the time is over; its detail says which, and a player that took the command without playing leaves its application open for the person to choose the title in. It interrupts what that device shows: use it only when the person asked. A rule of access may grant it on one source to who is not an operator. Audited without the title's name, and limited.",
            )
        }
        .spec(),
        Native {
            params: vec![
                text("source", 64, "The request manager's id, as media_find lists it under ask.sources"),
                choice("kind", &["movie", "tv"], "The kind media_find gives with the id"),
                number("id", "The id media_find gives for this title"),
                ActionParam::new("all_seasons", ParamKind::Boolean, "true to ask for every season of a series; left out for a film, and with seasons").optional(),
                object(
                    "seasons",
                    json!({
                        "type": "array",
                        "items": { "type": "integer", "minimum": 1 },
                        "minItems": 1,
                        "maxItems": 100,
                        "uniqueItems": true,
                    }),
                    "Only these seasons of a series, in place of all_seasons: those media_wanted gives as missing",
                )
                .optional(),
                text("subtitle", 3, "The code of a language media_wanted offers: a subtitle in it is searched for once the title arrives, if it comes without one").optional(),
                ActionParam::new("confirm", ParamKind::Boolean, "true once the person agreed to this exact title: nothing is asked without it").optional(),
            ],
            ..Native::own(
                MEDIA_REQUEST,
                "Ask for a film or a series",
                "Ask the request manager to get a film or a series the library lacks. Search first with `media_find`; ask only for what the person named; one title per call. Read how far it got with `media_requests`. Audited and limited.",
            )
        }
        .spec(),
        Native {
            destructive: true,
            params: vec![
                text("request", 96, "The request's id, as media_requests gives it: <source>/<number>"),
                ActionParam::new("confirm", ParamKind::Boolean, "true once the person agreed to take back this exact request: nothing is done without it").optional(),
            ],
            ..Native::own(
                MEDIA_REQUEST_CANCEL,
                "Take a request back",
                "Take back a request for a film or a series, only one that media_requests gives with can_cancel. Only who asked for it, or an operator, and only while nothing of it arrived. Nothing already downloaded is deleted, and the title may still arrive if a media manager was already told of it. Audited and limited.",
            )
        }
        .spec(),
        Native {
            follows: true,
            params: vec![
                text("source", 64, "The subtitle manager's id, as media_subtitles lists it"),
                choice("kind", &["film", "episode"], "A film, or one episode of a series"),
                number("tmdb", "TMDB id of the film, or of the episode's series").optional(),
                number("tvdb", "TVDB id of the film, or of the episode's series").optional(),
                text("imdb", 20, "IMDb id (tt0133093) of the film, or of the episode's series; give it for a film whenever it is known").optional(),
                from(0, "season", "The episode's season; 0 holds the specials").optional(),
                number("episode", "The episode's number in its season").optional(),
                text("language", 3, "The language's code, such as es or pt"),
                ActionParam::new("confirm", ParamKind::Boolean, "true once the person agreed: nothing is asked without it").optional(),
            ],
            ..Native::own(
                MEDIA_SUBTITLE,
                "Ask for a subtitle",
                "Ask the subtitle manager for a subtitle of a film or an episode the library has. Search first with `media_find`; ask only for what the person named; one title per call. Give every id you have. The operation runs until the search ends: found or not_found. Audited and limited.",
            )
        }
        .spec(),
        Native {
            follows: true,
            params: vec![text("computer", 64, "The computer's [[services]] id, as GET /api/v1/games/computers lists it")],
            ..Native::operator(
                GAMING_WAKE,
                "Wake a gaming computer",
                "Send the wake-up packet to a gaming computer and wait for its streaming service. The operation succeeds when it answers and fails when the computer's wait ends. It starts no game and no stream. One wait per computer. A rule of access may grant it on one computer to a person who is not an operator. Audited and limited.",
            )
        }
        .spec(),
        Native {
            params: vec![text("computer", 64, "The computer's [[services]] id, as GET /api/v1/games/computers lists it")],
            ..Native::operator(
                GAMING_WAKE_CANCEL,
                "Stop waiting for a computer",
                "End the wait of a wake-up: its operation fails as cancelled. A wake-up packet already sent cannot be withdrawn, so the computer may still start. A rule of access may grant it, as waking. Audited.",
            )
        }
        .spec(),
        Native {
            follows: true,
            params: vec![
                text("game", 200, "The game's id or its name, as GET /api/v1/games/play lists it"),
                text("computer", 64, "The computer's [[services]] id, to play it on that one; the best one when left out").optional(),
            ],
            ..Native::own(
                GAMING_PLAY,
                "Play a game on a gaming computer",
                "Choose the computer to play a game on and make it ready: the one that is free, else one that is off, which is woken when the caller may wake it. A computer in use is never taken, and the refusal says why none can be. The operation succeeds when the computer answers; its result names the computer, the application and the reason in the caller's language. It opens no player: the device does. It costs electricity: use it only when the person asked to play. Audited without the game's name, and limited.",
            )
        }
        .spec(),
        Native {
            params: vec![
                text("computer", 64, "The computer's [[services]] id, as GET /api/v1/games/computers lists it"),
                ActionParam::new("confirm", ParamKind::Boolean, "true once the person knows that progress that was not saved is lost: needed unless nobody but the caller started it").optional(),
            ],
            destructive: true,
            ..Native::own(
                GAMING_RELEASE,
                "Give a gaming computer back",
                "End what a gaming computer streams, so that it is free for the next and may sleep by its own settings. Progress that was not saved is lost. For who started it through paapeOS, and for an operator. Audited and limited.",
            )
        }
        .spec(),
        Native {
            follows: true,
            params: vec![
                text("source", 64, "The [[services]] id of the game library or the gaming computer; with play, the computer to play it on, the best one when left out").optional(),
                from(0, "game", "For a library: the game's id, as GET /api/v1/games/library lists it").optional(),
                from(0, "app", "For a computer: the place in its apps, from 0, as GET /api/v1/games/computers lists them").optional(),
                text("play", 200, "In place of game and app: the id or the name of a game of the gaming computers, as GET /api/v1/games/play lists it").optional(),
                text("television", 64, "The television's id, as GET /api/v1/games/televisions lists it"),
            ],
            ..Native::own(
                GAMES_SEND,
                "Send a game to a television",
                "Ask on a television whether to play a game there. The application on the television shows the question while nothing plays in it, and opens nothing by itself. The operation runs until somebody there answers: it succeeds when the game was opened, and its detail says when it was not now, when nobody answered in 60 seconds and when another game was sent after it. For who is signed in on that television, an operator, or a person a rule of access lets operate it. Use it only when the person asked. Audited without the game's name, and limited.",
            )
        }
        .spec(),
        Native {
            params: vec![
                text("converter", 64, "The converter's [[services]] id, as GET /api/v1/games/consoles lists it"),
                text("console", 32, "The console's id there, such as console-1"),
            ],
            ..Native::operator(
                CONSOLES_SELECT,
                "Choose a console",
                "Load the profile of a console on its video converter, and answer which input to choose on the television: the television itself is not switched. It changes the picture for whoever is watching. When it fails half-way the converter is put back as it was, and the failure says so. One change per converter at a time. Audited and limited.",
            )
        }
        .spec(),
        Native {
            params: vec![
                text("converter", 64, "The converter's [[services]] id, as GET /api/v1/games/consoles lists it"),
                text("setting", 32, "resolution, scanlines, or the id of one of its filters"),
                text("value", 32, "For resolution, one of the converter's resolutions; on or off for the others"),
            ],
            confirm: Some("Change {setting} of {converter} to {value}? The picture changes for whoever is watching."),
            ..Native::operator(
                CONSOLES_SET,
                "Change a video converter",
                "Change the output resolution, the scan lines or a filter of a video converter. Nothing is saved in its slot: consoles_restore brings back the slot's own filters. When it fails half-way the converter is put back as it was, and the failure says so. Audited and limited.",
            )
        }
        .spec(),
        Native {
            params: vec![text("converter", 64, "The converter's [[services]] id, as GET /api/v1/games/consoles lists it")],
            confirm: Some("Put {converter} back to what the slot chosen was saved with? The picture changes for whoever is watching."),
            ..Native::operator(
                CONSOLES_RESTORE,
                "Restore a video converter",
                "Take the video converter back to the picture, the scan lines and the filters its slot was saved with. When it fails half-way the converter is put back as it was, and the failure says so. Audited and limited.",
            )
        }
        .spec(),
        Native {
            params: vec![
                text("inbox", 64, "The inbox's id, as the caller's messages list it"),
                text("conversation", 255, "The conversation's id"),
                text("message", 255, "The newest message read; the conversation's newest when absent").optional(),
            ],
            ..Native::own(
                MESSAGES_READ,
                "Mark a conversation read",
                "Mark a conversation of the caller's own inbox read, up to a message or its newest. Use it only when the person asked. Audited without content.",
            )
        }
        .spec(),
        Native {
            confirm: Some("Send this reply as you?"),
            params: vec![
                text("inbox", 64, "The inbox's id, as the caller's messages list it"),
                text("conversation", 255, "The conversation's id"),
                text("text", 4000, "What to send"),
            ],
            ..Native::own(
                MESSAGES_REPLY,
                "Reply in a conversation",
                "Send text as the caller, in a conversation of their own inbox. Refused in an encrypted conversation. Send only what the person asked to send. Audited without the text.",
            )
        }
        .spec(),
        Native {
            params: vec![text("name", 100, "The deck's name")],
            ..Native::own(STUDY_NEW_DECK, "Make a study deck", "Make a study deck for the caller.")
        }
        .spec(),
        Native {
            params: vec![
                number("deck", "The deck, one of the caller's"),
                text("front", 2000, "What is asked"),
                text("back", 2000, "The answer"),
            ],
            ..Native::own(STUDY_ADD, "Add a card", "Add a card to one of the caller's study decks.")
        }
        .spec(),
        Native {
            params: vec![
                number("card", "The card, one of the caller's"),
                text("front", 2000, "What is asked"),
                text("back", 2000, "The answer"),
            ],
            ..Native::own(
                STUDY_UPDATE_CARD,
                "Change a card",
                "Change what a card of the caller asks and answers, keeping its review schedule and history.",
            )
        }
        .spec(),
        Native {
            params: vec![
                number("card", "The card, one of the caller's"),
                choice("grade", &["again", "hard", "good", "easy"], "How well the person remembered it"),
            ],
            ..Native::own(
                STUDY_REVIEW,
                "Answer a card",
                "Record how well the person remembered a card; SM-2 sets when it comes back. Only the person's own answer, never a guess.",
            )
        }
        .spec(),
        Native {
            destructive: true,
            confirm: Some("Remove deck {deck} and every card in it?"),
            params: vec![number("deck", "The deck, one of the caller's")],
            ..Native::own(STUDY_DELETE_DECK, "Remove a study deck", "Remove one of the caller's study decks and its cards; they cannot be brought back. Use it only when the person asked.")
        }
        .spec(),
        Native {
            destructive: true,
            confirm: Some("Remove card {card}?"),
            params: vec![number("card", "The card, one of the caller's")],
            ..Native::own(STUDY_DELETE_CARD, "Remove a card", "Remove one of the caller's study cards; it cannot be brought back. Use it only when the person asked.")
        }
        .spec(),
        Native {
            role: Role::Viewer,
            params: vec![number("id", "One notification; every one when absent").optional()],
            ..Native::operator(
                NOTIFICATIONS_READ,
                "Mark notifications read",
                "Mark one of the caller's notifications read, or every one. Acts only on the caller's own list.",
            )
        }
        .spec(),
        Native {
            params: [
                ("media", "Requests for films and series: made, arrived, stopped"),
                ("attention", "What needs somebody's attention, and that it is over"),
                ("health", "A service that stops, and that comes back"),
                ("tasks", "A task of the pool that ended"),
                ("apps", "An app that came, was updated or left"),
                ("actions", "An action a user ran"),
            ]
            .map(|(topic, brings)| choice(topic, &["yes", "no"], brings).optional())
            .into(),
            ..Native::own(
                NOTIFICATIONS_CHOOSE,
                "Choose what to be told of",
                "Turn on or off what the caller is told of, topic by topic; one left out stays as it is, and so do the topics of apps. Refused for a topic whose events the caller may not read. Use it only when the person asked.",
            )
        }
        .spec(),
        Native {
            params: vec![choice(
                "group",
                &paapeos_core::events::NOTICE_GROUPS,
                "The group of notices to remove; every one when absent",
            )
            .optional()],
            ..Native::own(
                NOTIFICATIONS_CLEAR,
                "Clear notifications",
                "Remove the caller's notifications of one group, or every one. Acts only on the caller's own list; what happened stays in the event log. Use it only when the person asked.",
            )
        }
        .spec(),
        Native {
            params: vec![
                text("app", 64, "The installed app's id"),
                choice("news", &["yes", "no"], "What the app tells everybody who may see it").optional(),
                choice("mine", &["yes", "no"], "What the app tells the caller alone; it needs the app's notify grant").optional(),
            ],
            ..Native::own(
                NOTIFICATIONS_CHOOSE_APP,
                "Choose what an app may tell you",
                "Turn on or off what the caller is told of one installed app: its news, and its notices for the caller alone, which nobody else can read. One left out stays as it is. Refused for what the app does not offer the caller. Use it only when the person asked.",
            )
        }
        .spec(),
        Native {
            params: vec![text("id", 64, "The request's id, as its notice gives it")],
            ..Native::own(
                DEVICE_REQUEST_DENY,
                "Refuse a device request",
                "Refuse a device asking to sign in, by its request id. Only a browser session answers.",
            )
        }
        .spec(),
        Native {
            params: vec![text("id", 64, "The approval's id, as its notice gives it")],
            ..Native::own(
                DEVICE_ACCESS_UNDO,
                "Not me: end a device access",
                "End the access a device approval let in, and what came from it. Only a browser session may undo it.",
            )
        }
        .spec(),
        Native {
            params: vec![
                text("id", 400, "What was stopped: the id of an item of the overview's attention or of an alert, or service:<id>"),
                ActionParam {
                    maximum: Some(366 * 24),
                    ..number("hours", "For how many hours it does not alarm; left out, until it is back").optional()
                },
            ],
            ..Native::operator(
                ATTENTION_STOP,
                "Say that something was stopped on purpose",
                "Something that needs attention was stopped on purpose, such as a service under maintenance: it leaves the headline and the alerts, and nobody is told of it, for the hours given or until it is back. Audited.",
            )
        }
        .spec(),
        Native {
            params: vec![text("id", 400, "The id, as on_purpose of the overview lists it")],
            ..Native::operator(
                ATTENTION_RESUME,
                "Alarm again",
                "Take back that something was stopped on purpose: it alarms again while it does not answer. Audited.",
            )
        }
        .spec(),
        Native {
            confirm: Some("Keep {key} of the index {index} for the network's devices? An index that is not signed is trusted only for its address and the sums it gives."),
            params: vec![
                text("index", 64, "The index's id, as GET /api/v1/updates lists it"),
                text("key", 64, "The program's key in that index, such as android"),
            ],
            ..Native::operator(
                UPDATES_KEEP,
                "Keep a program for the network's devices",
                "Download a program an index lists, check the size and the SHA-256 of each file, and offer it from this server to every signed-in device. From then on it is an item of updates with its own version. Needs [state] path. It may take minutes. Audited.",
            )
        }
        .spec(),
        Native {
            destructive: true,
            confirm: Some("Stop keeping {key}? Its files are removed from the server; devices that installed it keep it, and are offered nothing newer."),
            params: vec![text("key", 64, "The program's key, as GET /api/v1/updates/programs lists it")],
            ..Native::operator(
                UPDATES_FORGET,
                "Stop keeping a program",
                "Stop offering a program to the network's devices and remove its files from the server. Devices that installed it keep it. Audited.",
            )
        }
        .spec(),
        Native {
            params: vec![optional_text(
                "repository",
                64,
                "The id of one repository, as GET /api/v1/packages lists it; every one without it",
            )],
            ..Native::operator(
                PACKAGES_READ,
                "Read the packages again",
                "Ask the repositories of packages and images what they hold now, and not at their next time. Changes nothing in them. Audited.",
            )
        }
        .spec(),
        Native::operator(
            UPDATES_SCAN,
            "Look for updates",
            "Ask the inventories, registries and advisory sources now, and decide each item again. Calls only the sources [updates.sources] turns on. Audited.",
        )
        .spec(),
        Native {
            confirm: Some("Update {item} now? It is checked after, and put back if it gets worse."),
            follows: true,
            params: vec![text("item", 600, "The item, kind:source/scope/name[/part], as GET /api/v1/updates lists it")],
            ..Native::operator(
                UPDATES_APPLY,
                "Update one item now",
                "Change one item to its offered version, pinned to a digest, now: the lab and the item must be healthy, and it is put back if its health gets worse. Needs [updates] apply. Audited, step by step.",
            )
        }
        .spec(),
        Native {
            params: vec![
                text("item", 600, "The item, kind:source/scope/name[/part], as GET /api/v1/updates lists it"),
                ActionParam {
                    maximum: Some(366),
                    ..from(0, "days", "Days to hold it; 0 lifts the hold")
                },
            ],
            ..Native::operator(
                UPDATES_POSTPONE,
                "Postpone an update",
                "Hold one item: nothing is applied to it for these days. Audited.",
            )
        }
        .spec(),
        Native {
            params: vec![text("item", 600, "The item, kind:source/scope/name[/part], as GET /api/v1/updates lists it")],
            ..Native::operator(
                UPDATES_SKIP,
                "Skip a version",
                "Never offer again the version this item is offered now. Audited.",
            )
        }
        .spec(),
        Native {
            params: vec![
                text("item", 600, "The item, kind:source/scope/name[/part], as GET /api/v1/updates lists it"),
                ActionParam::new("pinned", ParamKind::Boolean, "true keeps it at what it runs; false lets it move"),
            ],
            ..Native::operator(
                UPDATES_PIN,
                "Pin an item",
                "Keep one item at what it runs, or let it move again. Audited.",
            )
        }
        .spec(),
        Native {
            confirm: Some("Return {item} to the version it ran before its last update?"),
            follows: true,
            params: vec![text("item", 600, "The item, kind:source/scope/name[/part], as GET /api/v1/updates lists it")],
            ..Native::operator(
                UPDATES_RESTORE,
                "Return to the previous version",
                "Put back the version an item ran before its last successful update, checked the same way. Needs [updates] apply. Audited.",
            )
        }
        .spec(),
        Native {
            params: vec![
                text("item", 600, "The item, kind:source/scope/name[/part], as GET /api/v1/updates lists it"),
                choice("auto", &["on", "off", "rules"], "on, off, or as the rules say"),
            ],
            ..Native::operator(
                UPDATES_AUTO,
                "Automatic updates of an item",
                "Turn automatic updates of one item on or off, or back to what the rules say. Audited.",
            )
        }
        .spec(),
        Native {
            params: vec![
                ActionParam {
                    maximum: Some(5),
                    ..number("week", "Which week of the month, 1 to 4, or 5 for the last")
                }
                .optional(),
                choice("weekday", &["mon", "tue", "wed", "thu", "fri", "sat", "sun"], "The day of the window").optional(),
                text("start", 5, "When the window starts, HH:MM in UTC").optional(),
                ActionParam {
                    maximum: Some(24),
                    ..number("hours", "How long the window lasts")
                }
                .optional(),
                text("night_start", 5, "When the quiet nights start, HH:MM in UTC").optional(),
                text("night_end", 5, "When the quiet nights end, HH:MM in UTC").optional(),
            ],
            ..Native::operator(
                UPDATES_SCHEDULE,
                "Choose when updates happen",
                "Set the monthly window and the quiet nights for urgent fixes; what is not given is kept. Audited.",
            )
        }
        .spec(),
        Native::operator(
            UPDATES_RESUME,
            "Resume updates",
            "Let updates be applied again after a failure stopped them. Audited.",
        )
        .spec(),
        Native {
            params: vec![text("address", 2048, "Where its index.json is: https, or http to the server's own machine")],
            ..Native::operator(
                UPDATES_INDEX_ADD,
                "Add an index of apps",
                "Read somebody else's index of apps and programs now, and keep looking at it. It is not signed: it is trusted only for its address and the sums it gives, so add one only when you trust who serves it. Installs nothing. Audited.",
            )
        }
        .spec(),
        Native {
            destructive: true,
            confirm: Some("Remove the index {index}? What was installed from it stays, and is offered nothing newer."),
            params: vec![text("index", 64, "The index's id, as GET /api/v1/updates lists it")],
            ..Native::operator(
                UPDATES_INDEX_REMOVE,
                "Remove an index of apps",
                "Stop looking at an index a person added. What was installed from it stays, and is offered nothing newer. One named in the configuration file is taken out there. Audited.",
            )
        }
        .spec(),
        Native {
            confirm: Some("Install {key} from the index {index}? An index that is not signed is trusted only for its address and the sums it gives."),
            params: vec![
                text("index", 64, "The index's id, as GET /api/v1/updates lists it"),
                text("key", 64, "The entry's key, which is the app's id"),
                text("endpoint", 2048, "For an app served over HTTP: the address it runs at, whose host is in [app_platform] allowed_hosts").optional(),
                text("service", 64, "For a native app: the [[services]] id it talks to").optional(),
            ],
            ..Native::operator(
                UPDATES_INSTALL,
                "Install an app from an index",
                "Install an app an index lists, once its manifest has the size and the SHA-256 the index gives. An index that is not signed is trusted only for its address and those sums. The app is granted nothing, and only this index offers it newer versions. Answers the app's secret once. Needs [app_platform] enabled. Audited.",
            )
        }
        .spec(),
    ]
    .into_iter()
    .chain(files())
    .chain(settings())
    .collect()
}

/// [`described`], and when the parameter is asked for, for one with a `when`.
fn described_when(param: &Param) -> String {
    let said = described(param);
    let Some(when) = &param.when else {
        return said;
    };
    let is: Vec<&str> = when.is.iter().map(|one| one.as_str()).collect();
    let only = format!("only when {} is {}", when.param, is.join(" or "));
    if said.is_empty() {
        only
    } else {
        format!("{said}; {only}")
    }
}

/// What a parameter of an app's action is: its label, and for a value whose
/// form is not plain from its type, that form.
fn described(param: &Param) -> String {
    let label = param.label.clone().unwrap_or_default();
    let mut form = match param.kind {
        ParamKind::Choice if param.offers_options() => {
            "one of the values the app offers in its form".to_string()
        }
        ParamKind::Many => {
            let choices: Vec<&str> = param.choices.iter().map(|one| one.as_str()).collect();
            format!(
                "one text with any of {}, in that order with a comma between them",
                choices.join(", ")
            )
        }
        ParamKind::Date => "a day as text, YYYY-MM-DD".to_string(),
        ParamKind::Decimal | ParamKind::Amount => {
            format!(
                "a number as text with a dot, at most {} digits after it",
                param.places()
            )
        }
        ParamKind::Photo | ParamKind::File => {
            return format!(
                "{label}{}the app's handle for a file of up to {} MB that was sent before",
                if label.is_empty() { "" } else { ": " },
                param.max_megabytes()
            );
        }
        _ => return label,
    };
    for (word, value) in [
        ("of", &param.currency),
        ("in", &param.unit),
        ("from", &param.from),
        ("to", &param.to),
        ("in steps of", &param.step),
    ] {
        if let Some(value) = value {
            form.push_str(&format!(", {word} {value}"));
        }
    }
    if label.is_empty() {
        form
    } else {
        format!("{label}: {form}")
    }
}

/// The action `action` of `app`. Its texts are the app's own: untrusted.
/// Without a `confirm`, it is one that runs without a question
/// ([`asks`](crate::apps::asks)).
#[must_use]
pub fn app_action(app: &InstalledApp, action: &ActionDeclaration) -> ActionSpec {
    let id = app.id().as_str();
    let audited = if action.personal {
        format!("About the caller's own data: audited as app.{id}.personal, without what it was.")
    } else {
        format!("Audited as app.{id}.{}.", action.audit.verb)
    };
    ActionSpec {
        id: app_action_id(id, action.id.as_str()),
        title: action.label.clone(),
        description: format!("An action of the app {id}, granted by an operator. {audited}"),
        params: action
            .params
            .iter()
            .map(|param| ActionParam {
                name: param.name.as_str().to_string(),
                kind: param.kind,
                description: described_when(param),
                // Whether one with a `when` must be given is known where the
                // action runs, with the value it depends on.
                required: param.required && param.when.is_none(),
                max_length: (param.kind == ParamKind::String).then(|| param.max_length()),
                minimum: param.minimum,
                maximum: param.maximum,
                choices: param
                    .choices
                    .iter()
                    .map(|c| c.as_str().to_string())
                    .collect(),
                schema: None,
            })
            .collect(),
        role: if action.for_members() {
            Role::Member
        } else {
            Role::Operator
        },
        confirm: crate::apps::asks(action, &app.grants).map(|question| question.english()),
        destructive: action.danger,
        dry_run: false,
        follows: false,
        source: ActionSource::App {
            app: id.to_string(),
        },
    }
}
