//! The actions of updates (ADR 34), run through the catalog.

use super::{json_of, off, read, Ran, Refused};
use crate::actions::catalog::{
    UPDATES_APPLY, UPDATES_AUTO, UPDATES_FORGET, UPDATES_INDEX_ADD, UPDATES_INDEX_REMOVE,
    UPDATES_INSTALL, UPDATES_KEEP, UPDATES_PIN, UPDATES_POSTPONE, UPDATES_RESTORE, UPDATES_RESUME,
    UPDATES_SCAN, UPDATES_SCHEDULE, UPDATES_SKIP,
};
use crate::updates::{told_address, By, IndexInstall};
use crate::Service;
use paapeos_core::api::actions::{ErrorBody, ErrorKind};
use paapeos_core::model::Principal;
use paapeos_core::updates::products::products;
use paapeos_core::updates::settings::{Nights, Weekday, Window};
use paapeos_core::updates::view::{Refusal, RefusalKind};
use paapeos_core::updates::ItemRef;
use serde::Deserialize;
use serde_json::{Map, Value};

/// A refusal of updates in the catalog's words.
pub(super) fn updates_error(refusal: Refusal) -> ErrorBody {
    let body = |kind| ErrorBody::new(kind, refusal.message.clone());
    match refusal.kind {
        RefusalKind::Disabled => body(ErrorKind::Disabled).needs("[updates] enabled"),
        RefusalKind::ReadOnly => body(ErrorKind::Disabled).needs("[updates] apply"),
        RefusalKind::Forbidden => body(ErrorKind::Forbidden).needs("role operator"),
        RefusalKind::TooMany => body(ErrorKind::TooMany),
        RefusalKind::NotFound => body(ErrorKind::NotFound),
        RefusalKind::Invalid => body(ErrorKind::Invalid),
        RefusalKind::Conflict => body(ErrorKind::Conflict),
        RefusalKind::Unavailable | RefusalKind::Unknown => body(ErrorKind::Unavailable),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ItemArgument {
    item: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PostponeArguments {
    item: String,
    days: u64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PinArguments {
    item: String,
    pinned: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AutoArguments {
    item: String,
    auto: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ScheduleArguments {
    week: Option<u8>,
    weekday: Option<Weekday>,
    start: Option<String>,
    hours: Option<u8>,
    night_start: Option<String>,
    night_end: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AddressArgument {
    address: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct IndexArgument {
    index: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct InstallArguments {
    index: String,
    key: String,
    endpoint: Option<String>,
    service: Option<String>,
}

/// What a form left empty is not given.
fn given(value: Option<String>) -> Option<String> {
    value.filter(|text| !text.trim().is_empty())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct KeepArguments {
    index: String,
    key: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ForgetArguments {
    key: String,
}

impl Service {
    /// The item `text` names, and who changes it, when no rule keeps
    /// `actor` from doing `id` to it.
    async fn updated_item<'a>(
        &self,
        actor: &'a Principal,
        id: &str,
        text: &str,
    ) -> Result<(ItemRef, By<'a>), ErrorBody> {
        let item = text
            .parse()
            .map_err(|error: paapeos_core::updates::ItemRefError| {
                ErrorBody::new(ErrorKind::Invalid, error.to_string())
            })?;
        // The audit log writes `updates.pin` for the action `updates_pin`.
        match self.may_update(actor, &id.replace('_', "."), &item).await {
            Ok(by) => Ok((item, by)),
            // An operator, whom a rule grants less than their role.
            Err(refusal) if refusal.kind == RefusalKind::Forbidden && actor.role.may_act() => {
                Err(ErrorBody::new(ErrorKind::Forbidden, refusal.message).needs("[access]"))
            }
            Err(refusal) => Err(updates_error(refusal)),
        }
    }

    pub(super) async fn run_updates(
        &self,
        actor: &Principal,
        id: &str,
        arguments: Map<String, Value>,
    ) -> Result<Ran, Refused> {
        let Some(updates) = self.updates() else {
            return Err(off("[updates] enabled", "updates").into());
        };
        let result: Value = match id {
            UPDATES_KEEP => {
                let args: KeepArguments = read(&arguments)?;
                json_of(
                    &updates
                        .keep(actor, &args.index, &args.key)
                        .await
                        .map_err(updates_error)?,
                )
            }
            UPDATES_FORGET => {
                let args: ForgetArguments = read(&arguments)?;
                updates
                    .forget(actor, &args.key)
                    .await
                    .map_err(updates_error)?;
                serde_json::json!({"key": args.key})
            }
            UPDATES_SCAN => {
                // On the heap: a scan asks every source, and whoever calls an
                // action would carry the room for it on the stack.
                let scan = Box::pin(updates.scan_now(actor)).await;
                let scan = self.cut_scan(scan.map_err(updates_error)?);
                let count = products(scan.items.iter()).len();
                serde_json::json!({"at": scan.at, "items": count, "sources": scan.sources})
            }
            UPDATES_APPLY | UPDATES_RESTORE => {
                let which: ItemArgument = read(&arguments)?;
                let (which, by) = self.updated_item(actor, id, &which.item).await?;
                let run = if id == UPDATES_APPLY {
                    updates.apply_now(by, &which).await
                } else {
                    updates.restore_now(by, &which).await
                };
                json_of(&run.map_err(updates_error)?)
            }
            UPDATES_POSTPONE => {
                let args: PostponeArguments = read(&arguments)?;
                let (which, by) = self.updated_item(actor, id, &args.item).await?;
                json_of(
                    &updates
                        .postpone(by, &which, args.days)
                        .await
                        .map_err(updates_error)?,
                )
            }
            UPDATES_SKIP => {
                let which: ItemArgument = read(&arguments)?;
                let (which, by) = self.updated_item(actor, id, &which.item).await?;
                json_of(&updates.skip(by, &which).await.map_err(updates_error)?)
            }
            UPDATES_PIN => {
                let args: PinArguments = read(&arguments)?;
                let (which, by) = self.updated_item(actor, id, &args.item).await?;
                json_of(
                    &updates
                        .pin(by, &which, args.pinned)
                        .await
                        .map_err(updates_error)?,
                )
            }
            UPDATES_AUTO => {
                let args: AutoArguments = read(&arguments)?;
                let (which, by) = self.updated_item(actor, id, &args.item).await?;
                let auto = match args.auto.as_str() {
                    "on" => Some(true),
                    "off" => Some(false),
                    "rules" => None,
                    _ => {
                        return Err(
                            ErrorBody::new(ErrorKind::Invalid, "auto is on, off or rules").into(),
                        )
                    }
                };
                json_of(
                    &updates
                        .auto(by, &which, auto)
                        .await
                        .map_err(updates_error)?,
                )
            }
            UPDATES_SCHEDULE => {
                let args: ScheduleArguments = read(&arguments)?;
                let settings = updates.settings();
                let window = (args.week.is_some()
                    || args.weekday.is_some()
                    || args.start.is_some()
                    || args.hours.is_some())
                .then(|| Window {
                    week: args.week.unwrap_or(settings.window.week),
                    weekday: args.weekday.unwrap_or(settings.window.weekday),
                    start: args
                        .start
                        .clone()
                        .unwrap_or_else(|| settings.window.start.clone()),
                    hours: args.hours.unwrap_or(settings.window.hours),
                });
                let nights =
                    (args.night_start.is_some() || args.night_end.is_some()).then(|| Nights {
                        start: args
                            .night_start
                            .clone()
                            .unwrap_or_else(|| settings.nights.start.clone()),
                        end: args
                            .night_end
                            .clone()
                            .unwrap_or_else(|| settings.nights.end.clone()),
                    });
                let overview = updates
                    .set_schedule(actor, window, nights)
                    .await
                    .map_err(updates_error)?;
                json_of(&self.cut_overview(overview))
            }
            UPDATES_RESUME => {
                let overview = updates.resume(actor).await.map_err(updates_error)?;
                json_of(&self.cut_overview(overview))
            }
            UPDATES_INDEX_ADD => {
                let args: AddressArgument = read(&arguments)?;
                let read = updates
                    .index_add(actor, &args.address)
                    .await
                    .map_err(updates_error)?;
                serde_json::json!({
                    "index": read.index.id,
                    "name": read.index.name,
                    "address": told_address(&read.index.id, &read.address, true),
                    "trust": read.trust,
                    "entries": read.index.entries.len(),
                })
            }
            UPDATES_INDEX_REMOVE => {
                let args: IndexArgument = read(&arguments)?;
                updates
                    .index_remove(actor, &args.index)
                    .await
                    .map_err(updates_error)?;
                serde_json::json!({"index": args.index})
            }
            UPDATES_INSTALL => {
                let args: InstallArguments = read(&arguments)?;
                let Some(apps) = self.installed_apps().filter(|apps| apps.enabled()) else {
                    return Err(off("[app_platform] enabled", "installing apps").into());
                };
                let request = IndexInstall {
                    index: args.index,
                    key: args.key,
                    endpoint: given(args.endpoint),
                    service: given(args.service),
                };
                json_of(
                    &updates
                        .install(actor, apps, request)
                        .await
                        .map_err(updates_error)?,
                )
            }
            _ => {
                return Err(
                    ErrorBody::new(ErrorKind::UnknownAction, format!("no action {id}")).into(),
                )
            }
        };
        Ok(super::done(result))
    }
}
