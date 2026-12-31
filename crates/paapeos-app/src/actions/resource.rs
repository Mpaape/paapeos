//! The one service each native action is about (ADR 49).
//!
//! A rule of access may let somebody act on one service whose role lets
//! them act nowhere, and may keep an operator from it. So each action says
//! here which service it acts on, by its arguments, or that it acts on none
//! in particular ([`About::Nothing`]) and is its role's alone. An action
//! that is not here is not decided, and a test fails.

use super::catalog::*;
use crate::Service;
use paapeos_core::network::NetworkAction;
use paapeos_core::service::Capability;
use paapeos_core::updates::ItemRef;
use serde_json::{Map, Value};

/// What an action is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum About {
    /// No single service: the role decides.
    Nothing,
    /// The service whose id is this argument, for the actions of this
    /// capability; of the service itself, and no capability's, when `None`.
    Service(&'static str, Option<Capability>),
    /// The service that runs the workload; the only one that can restart
    /// when the argument is left out.
    Workload,
    /// The DNS filter or the way in that the `action` names.
    Network,
    /// The smart home.
    Home,
    /// The generator the workflow runs on.
    Workflow,
    /// The service that runs the item, when the item is an image. Another
    /// kind of item has no service behind it, and updating an installed app
    /// is changing it, as `app_update` does.
    Item,
}

/// What the native action `id` is about; `None` when nobody decided it.
pub(crate) fn about(id: &str) -> Option<About> {
    Some(match id {
        RESTART => About::Workload,
        NETWORK_ACT => About::Network,
        HOME_ACT => About::Home,
        EXPOSURE_DECLARE | EXPOSURE_APPLY => About::Service("service", None),
        STUDIO_IMAGE => About::Workflow,
        UPDATES_APPLY | UPDATES_POSTPONE | UPDATES_SKIP | UPDATES_PIN | UPDATES_RESTORE
        | UPDATES_AUTO => About::Item,
        MEDIA_WATCH => About::Service("source", Some(Capability::Media)),
        MEDIA_REQUEST => About::Service("source", Some(Capability::Requests)),
        MEDIA_SUBTITLE => About::Service("source", Some(Capability::Subtitles)),
        GAMING_WAKE | GAMING_WAKE_CANCEL => {
            About::Service("computer", Some(Capability::GamingComputers))
        }
        // The pool, and what runs on it.
        POOL_ENROL | POOL_SUBMIT | POOL_CANCEL | POOL_RETRY | POOL_DRAIN | STUDIO_VIDEO
        | STUDIO_BUILD => About::Nothing,
        // Which apps there are and what they are granted: who administers
        // the server says it, not who uses one.
        APP_INSTALL | APP_UPDATE | APP_REMOVE | APP_ENABLE | APP_DISABLE => About::Nothing,
        COMMS_SEND | COMMS_TEST | COMMS_RETRY | NETWORKING_SPEEDTEST => About::Nothing,
        // It names a service, and stays an operator's all the same: public
        // authorities limit how many certificates they issue.
        CERTIFICATES_RENEW => About::Nothing,
        // It names a television, whose own rule the use case asks (ADR 50).
        GAMES_SEND => About::Nothing,
        // The use case reads the rule of the computer it chooses, and lets
        // who started something end it whatever their role (ADR 50).
        GAMING_PLAY | GAMING_RELEASE => About::Nothing,
        // They name a converter, and are an operator's (ADR 61); a rule may
        // still take it from one, which the use case asks.
        CONSOLES_SELECT | CONSOLES_SET | CONSOLES_RESTORE => About::Nothing,
        // The failures people reported to the server: its operators read them.
        REPORTS_SOLVE => About::Nothing,
        // A person's own things: the use case decides whose they are.
        MESSAGES_READ
        | MESSAGES_REPLY
        | STUDY_NEW_DECK
        | STUDY_ADD
        | STUDY_UPDATE_CARD
        | STUDY_REVIEW
        | STUDY_DELETE_DECK
        | STUDY_DELETE_CARD
        | FILES_NEW_FOLDER
        | FILES_RENAME
        | FILES_MOVE
        | FILES_COPY
        | FILES_COPY_STOP
        | FILES_TRASH
        | FILES_RESTORE
        | FILES_ERASE
        | FILES_UPLOAD_OPEN
        | FILES_UPLOAD_PART
        | FILES_UPLOAD_FINISH
        | FILES_UPLOAD_CANCEL
        | NOTIFICATIONS_READ
        | NOTIFICATIONS_CHOOSE
        | NOTIFICATIONS_CHOOSE_APP
        | NOTIFICATIONS_CLEAR
        | DEVICE_REQUEST_DENY
        | DEVICE_ACCESS_UNDO
        | MEDIA_REQUEST_CANCEL => About::Nothing,
        // It may name a service, whose own rule the use case asks by what
        // the caller sees.
        ATTENTION_STOP | ATTENTION_RESUME => About::Nothing,
        // Updates as a whole: the scan, the calendar, the indexes, the
        // programs kept.
        // The use case reads only the repositories the caller may read.
        PACKAGES_READ => About::Nothing,
        UPDATES_SCAN | UPDATES_SCHEDULE | UPDATES_RESUME | UPDATES_KEEP | UPDATES_FORGET
        | UPDATES_INDEX_ADD | UPDATES_INDEX_REMOVE | UPDATES_INSTALL => About::Nothing,
        SETTINGS_SERVICE
        | SETTINGS_DISABLE
        | SETTINGS_REMOVE
        | SETTINGS_NETWORK
        | SETTINGS_ROUTE
        | SETTINGS_ROUTE_REMOVE
        | SETTINGS_ROUTE_SWITCH
        | SETTINGS_INTERFACE
        | SETTINGS_RESET
        | SETTINGS_RESTORE => About::Nothing,
        PEOPLE_END_SESSION
        | PEOPLE_REVOKE
        | PEOPLE_ADD
        | PEOPLE_SET
        | PEOPLE_REMOVE
        | PEOPLE_LINK
        | PEOPLE_FROM_FILE
        | PEOPLE_UNLINK_ACCOUNT
        | ACCESS_SET => About::Nothing,
        _ => return None,
    })
}

/// The service a call acts on, and the capability whose action it is.
pub(crate) type Resource = (String, Option<Capability>);

/// The capability of `action`, which is a DNS filter's or a way in's.
pub(crate) fn capability_of(action: &NetworkAction) -> Capability {
    match action {
        NetworkAction::EnrolDevice { .. } | NetworkAction::RevokePeer { .. } => Capability::Access,
        _ => Capability::DnsFilter,
    }
}

/// The service `item` is updated on, when it is one's.
pub(crate) fn service_of(item: &ItemRef) -> Option<Resource> {
    (item.kind == paapeos_core::updates::ItemKind::Image)
        .then(|| (item.source.clone(), Some(Capability::Cluster)))
}

impl Service {
    /// The service the native action `id` acts on with `arguments`; `None`
    /// when it is about none, or they name none: then the role decides.
    pub(crate) fn resource_of(&self, id: &str, arguments: &Map<String, Value>) -> Option<Resource> {
        let text = |name: &str| arguments.get(name).and_then(Value::as_str);
        match about(id)? {
            About::Nothing => None,
            About::Service(name, capability) => Some((text(name)?.to_string(), capability)),
            About::Workload => {
                let source = text("source").unwrap_or_default();
                let named = paapeos_core::model::WorkloadRef::new(source, "", "");
                Some((self.with_source(named).source, Some(Capability::Cluster)))
            }
            About::Network => {
                let action: NetworkAction =
                    serde_json::from_value(arguments.get("action")?.clone()).ok()?;
                Some((action.source().to_string(), Some(capability_of(&action))))
            }
            About::Home => {
                let home = self.providers.home.as_ref()?;
                Some((home.source.clone(), Some(Capability::Home)))
            }
            About::Workflow => {
                let service = self.workflow_service(text("workflow")?)?;
                Some((service.to_string(), Some(Capability::Images)))
            }
            About::Item => service_of(&text("item")?.parse().ok()?),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An action that lands later is decided, not forgotten.
    #[test]
    fn every_native_action_says_what_it_is_about() {
        let declared: Vec<&str> = include_str!("catalog.rs")
            .lines()
            .filter_map(|line| line.strip_prefix("pub const "))
            .filter(|line| line.contains(": &str = "))
            .filter_map(|line| line.split('"').nth(1))
            .collect();
        assert!(declared.contains(&RESTART) && declared.contains(&ACCESS_SET));
        let native = native();
        for id in &declared {
            assert!(
                about(id).is_some(),
                "actions/resource.rs says nothing of {id}"
            );
            assert!(native.iter().any(|spec| spec.id == *id), "{id}");
        }
        for spec in &native {
            assert!(declared.contains(&spec.id.as_str()), "{}", spec.id);
            // The argument that names the service is one the action takes.
            let named = match about(&spec.id) {
                Some(About::Service(name, _)) => name,
                Some(About::Workload) => "source",
                Some(About::Network) => "action",
                Some(About::Workflow) => "workflow",
                Some(About::Item) => "item",
                _ => continue,
            };
            assert!(spec.params.iter().any(|p| p.name == named), "{}", spec.id);
        }
        assert_eq!(about("consoles_not_yet"), None);
    }
}
