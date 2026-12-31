//! Whether the lab is ready for an update, from the providers that exist:
//! no critical alert firing, and every other workload of the item's scope
//! rolled out. paapeOS's own parts, the machines' packages and the installed
//! apps, as items.

use super::{refused, By, LabHealth};
use crate::actions::resource::service_of;
use crate::apps::Apps;
use paapeos_core::access::Level;
use paapeos_core::apps::InstalledApp;
use paapeos_core::exposure::reach::host_of;
use paapeos_core::model::{AuditEvent, AuditOutcome, Principal};
use paapeos_core::ports::{ProviderResult, Providers};
use paapeos_core::service::Capability;
use paapeos_core::updates::index::{BY_HAND, PROJECT};
use paapeos_core::updates::products::products;
use paapeos_core::updates::run::Run;
use paapeos_core::updates::view::{ItemStatus, Overview, Refusal, RefusalKind, Scan};
use paapeos_core::updates::{Installed, InstalledItem, Inventory, ItemKind, ItemRef};
use std::collections::BTreeSet;
use std::time::Duration;

/// The lab's health as the providers tell it.
pub struct ProvidersLab {
    providers: Providers,
    limit: Duration,
}

impl ProvidersLab {
    /// Over `providers`, each asked within `limit`.
    #[must_use]
    pub fn new(providers: Providers, limit: Duration) -> ProvidersLab {
        ProvidersLab { providers, limit }
    }
}

#[paapeos_core::async_trait]
impl LabHealth for ProvidersLab {
    async fn trouble(&self, item: &ItemRef) -> Option<String> {
        for source in &self.providers.alerts {
            match tokio::time::timeout(self.limit, source.alerts()).await {
                Ok(Ok(alerts)) => {
                    if let Some(alert) = alerts
                        .iter()
                        .find(|a| a.severity.eq_ignore_ascii_case("critical"))
                    {
                        return Some(format!("the critical alert {} is firing", alert.name));
                    }
                }
                _ => return Some(format!("the alerts of {} cannot be read", source.source)),
            }
        }
        if item.kind == ItemKind::Image {
            for source in self
                .providers
                .cluster
                .iter()
                .filter(|s| s.source == item.source)
            {
                match tokio::time::timeout(self.limit, source.workloads()).await {
                    Ok(Ok(workloads)) => {
                        if let Some(sick) = workloads.iter().find(|w| {
                            w.scope == item.scope && w.name != item.name && !w.rolled_out()
                        }) {
                            return Some(format!(
                                "{}/{} is not healthy ({} of {} ready)",
                                sick.scope, sick.name, sick.ready, sick.desired
                            ));
                        }
                    }
                    _ => return Some(format!("the workloads of {} cannot be read", item.source)),
                }
            }
        }
        None
    }
}

/// paapeOS itself: this server's version.
pub struct ServerInventory {
    version: String,
}

impl ServerInventory {
    /// The server running `version`.
    #[must_use]
    pub fn new(version: &str) -> ServerInventory {
        ServerInventory {
            version: version.to_string(),
        }
    }
}

#[paapeos_core::async_trait]
impl Inventory for ServerInventory {
    async fn installed(&self) -> ProviderResult<Vec<InstalledItem>> {
        Ok(vec![InstalledItem {
            item: ItemRef::new(ItemKind::Paapeos, "paapeos", "server", "paaped", None),
            installed: Installed::Paapeos {
                version: self.version.clone(),
            },
            traits: paapeos_core::updates::Traits::default(),
            health: None,
            product: None,
        }])
    }
}

/// The ids of the apps a role reaches; all of them when `None`.
struct Audiences(Option<BTreeSet<String>>);

impl Audiences {
    fn admit(&self, item: &ItemRef) -> bool {
        item.kind != ItemKind::App || self.0.as_ref().is_none_or(|apps| apps.contains(&item.name))
    }
}

/// What is told of `address`, which the index `index` was read from or
/// names: never its query, where a key may be, and nothing at all to who may
/// not act (`acts`), unless the index is the project's own. It is a place
/// inside the network, as a rule. What is stored and compared stays whole.
pub(crate) fn told_address(index: &str, address: &str, acts: bool) -> String {
    if !acts && index != PROJECT {
        return String::new();
    }
    let told = address.split(['?', '#']).next();
    told.unwrap_or_default().to_string()
}

/// `app` with what is told of the address of its index to a reader who
/// `acts`, or does not.
#[must_use]
pub fn told_app(mut app: InstalledApp, acts: bool) -> InstalledApp {
    if let Some(origin) = &mut app.origin {
        origin.address = told_address(&origin.index, &origin.address, acts);
    }
    app
}

/// Whether the page `page` of something in the index `index`, read from
/// `address`, is kept from who may not act (`acts` false): it is on the host
/// of an index that is not the project's, a place inside the network as a
/// rule.
pub(crate) fn keeps_page(index: &str, address: &str, page: &str, acts: bool) -> bool {
    !acts && index != PROJECT && host_of(page) == host_of(address)
}

/// Cuts every address of an index in `overview` to what is told of it.
fn cut_addresses(overview: &mut Overview, acts: bool) {
    let items = overview.scan.iter_mut().flat_map(|scan| &mut scan.items);
    for status in items {
        match &mut status.installed.installed {
            Installed::App {
                index: Some(index),
                address: Some(address),
                ..
            }
            | Installed::Program { index, address, .. } => {
                *address = told_address(index, address, acts);
            }
            _ => {}
        }
    }
    for index in &mut overview.indexes {
        for view in &mut index.entries {
            for file in &mut view.entry.files {
                file.url = told_address(&index.id, &file.url, acts);
            }
            // A page about a version may be on the same host.
            view.entry
                .page
                .take_if(|page| keeps_page(&index.id, &index.address, page, acts));
        }
        index.address = told_address(&index.id, &index.address, acts);
    }
}

/// Cuts the addresses out of `why` something of an index failed, for who
/// may not act: a file that could not be read is named by its own.
fn cut_why(why: &mut String) {
    let words = why.split(' ').map(|word| match word.strip_suffix(':') {
        Some(address) if address.contains("://") => "an address told to operators:",
        None if word.contains("://") => "an address told to operators",
        _ => word,
    });
    *why = words.collect::<Vec<_>>().join(" ");
}

/// Cuts the addresses out of what an event of updates holds, for who may not
/// act: its target, why it ended as it did and the reason whoever asked gave.
/// What the log names as the project's own index's is told as it is, but for
/// that reason, which is a person's own words.
pub(crate) fn cut_event(event: &mut AuditEvent) {
    event.reason.iter_mut().for_each(cut_why);
    if of_project(event) {
        return;
    }
    if let AuditOutcome::Failed(why) | AuditOutcome::Refused(why) = &mut event.outcome {
        cut_why(why);
    }
    cut_why(&mut event.target);
}

/// Whether `event` is a run of one of the project's programs, or says that
/// files of the project's index could not be taken.
fn of_project(event: &AuditEvent) -> bool {
    let program = format!(
        "{}:{}/{PROJECT}/",
        ItemKind::Program.as_str(),
        super::programs::SOURCE
    );
    let run = event.action.starts_with(super::actions::RUN);
    // A refusal may name the other index a program is kept from.
    let taken = matches!(event.outcome, AuditOutcome::Failed(_));
    (run && event.target.starts_with(&program))
        || (taken
            && event
                .target
                .ends_with(&format!(" from the index {PROJECT}")))
}

/// Takes the items `shown` refuses off the entries they came from.
fn cut_entries(overview: &mut Overview, shown: impl Fn(&ItemRef) -> bool) {
    for entry in overview.indexes.iter_mut().flat_map(|i| &mut i.entries) {
        if entry.item.as_ref().is_some_and(|item| !shown(item)) {
            entry.item = None;
            entry.installed = None;
        }
    }
}

/// Why updates are stopped, which names the item that failed, unless
/// `shown` refuses it.
fn cut_reason(reason: String, shown: impl Fn(&ItemRef) -> bool) -> String {
    let hidden = reason
        .split_whitespace()
        .filter_map(|word| word.trim_end_matches(':').parse::<ItemRef>().ok())
        .any(|item| !shown(&item));
    if hidden {
        "an update of something you are not shown failed".to_string()
    } else {
        reason
    }
}

impl crate::Service {
    /// Whether this caller gets as far as `level` with `item` (ADR 49): an
    /// image is what the service that reports it holds, an app has its own
    /// rule. Who has none sees an app by its [audience](Self::audiences).
    fn grants_item(&self, item: &ItemRef, level: Level) -> bool {
        match item.kind {
            ItemKind::Image => self.grants(&item.source, Some(Capability::Cluster), level),
            ItemKind::App => self.grants_app(&item.name, level),
            ItemKind::Packages | ItemKind::Paapeos | ItemKind::Program => true,
        }
    }

    /// The installed apps whose audience, and whose section's, `caller` is
    /// in (ADR 22), or that a rule grants them. Whoever may act is in all.
    async fn audiences(&self, caller: Option<&Principal>) -> Audiences {
        if caller.is_some_and(|caller| caller.role.may_act()) {
            return Audiences(None);
        }
        let apps = match &self.apps {
            Some(apps) => apps.list(caller).await.unwrap_or_default(),
            None => Vec::new(),
        };
        Audiences(Some(apps.iter().map(|app| app.id().to_string()).collect()))
    }

    /// `overview` without what the audiences of apps keep from its reader.
    fn cut_audiences(&self, mut overview: Overview, audiences: &Audiences) -> Overview {
        if let Some(scan) = &mut overview.scan {
            scan.items
                .retain(|status| audiences.admit(&status.installed.item));
        }
        overview.running = overview.running.filter(|run| audiences.admit(&run.item));
        cut_entries(&mut overview, |item| audiences.admit(item));
        overview.stopped = overview
            .stopped
            .map(|reason| cut_reason(reason, |item| audiences.admit(item)));
        overview
    }

    /// `scan` without the items and the sources hidden from this caller, and
    /// with nothing to apply where they are not granted to.
    pub(crate) fn cut_scan(&self, mut scan: Scan) -> Scan {
        scan.items
            .retain(|status| self.grants_item(&status.installed.item, Level::Read));
        for status in &mut scan.items {
            status.appliable &= self.grants_item(&status.installed.item, Level::Operate);
        }
        scan.sources.retain(|source| {
            source
                .name
                .strip_prefix("inventory:")
                .is_none_or(|id| self.grants(id, Some(Capability::Cluster), Level::Read))
        });
        scan
    }

    /// `overview`, cut the same way, and without the query of any index's
    /// address.
    pub(crate) fn cut_overview(&self, mut overview: Overview) -> Overview {
        overview.scan = overview.scan.map(|scan| self.cut_scan(scan));
        overview.running = overview
            .running
            .filter(|run| self.grants_item(&run.item, Level::Read));
        cut_entries(&mut overview, |item| self.grants_item(item, Level::Read));
        overview.stopped = overview
            .stopped
            .map(|reason| cut_reason(reason, |item| self.grants_item(item, Level::Read)));
        cut_addresses(&mut overview, true);
        overview
    }

    /// Where updates stand; off when `[updates]` is. The address of an index
    /// that is not the project's, and why one could not be read, may name a
    /// place inside the network: only a `caller` who may act is told.
    ///
    /// # Errors
    ///
    /// When the state store cannot be read.
    pub async fn updates_overview(&self, caller: Option<&Principal>) -> Result<Overview, Refusal> {
        let Some(updates) = self.updates() else {
            return Ok(Overview::default());
        };
        let overview = self.cut_overview(updates.overview().await?);
        let mut overview = self.cut_audiences(overview, &self.audiences(caller).await);
        if !caller.is_some_and(|caller| caller.role.may_act()) {
            cut_addresses(&mut overview, false);
            let run = overview.running.as_mut();
            let detail = run.and_then(|run| run.detail.as_mut());
            detail
                .into_iter()
                .chain(&mut overview.stopped)
                .for_each(cut_why);
            let sources = overview.scan.iter_mut().flat_map(|scan| &mut scan.sources);
            let reasons = sources
                .filter(|source| source.name.starts_with("index:"))
                .map(|source| &mut source.detail)
                .chain(overview.indexes.iter_mut().map(|index| &mut index.error));
            for reason in reasons.flatten() {
                *reason = "it could not be read: an operator sees why".to_string();
            }
        }
        Ok(overview)
    }

    /// The runs `caller` may see, newest first, at most `limit`; only
    /// `item`'s when given. None while updates are off. Why one failed names
    /// addresses only to who may act.
    ///
    /// # Errors
    ///
    /// When the state store cannot be read.
    pub async fn updates_runs(
        &self,
        caller: Option<&Principal>,
        item: Option<&ItemRef>,
        limit: usize,
    ) -> Result<Vec<Run>, Refusal> {
        let Some(updates) = self.updates() else {
            return Ok(Vec::new());
        };
        let audiences = self.audiences(caller).await;
        // A view or an audience leaves some out, and then the next ones
        // count.
        let read = if self.view.is_some() || audiences.0.is_some() {
            usize::MAX
        } else {
            limit
        };
        let mut runs = updates.runs(item, read).await?;
        runs.retain(|run| self.grants_item(&run.item, Level::Read) && audiences.admit(&run.item));
        runs.truncate(limit);
        if !caller.is_some_and(|caller| caller.role.may_act()) {
            let details = runs.iter_mut().filter_map(|run| run.detail.as_mut());
            details.for_each(cut_why);
        }
        Ok(runs)
    }

    /// Whether `actor` may change `item`: an image by the rule of the
    /// service that runs it, when one names it for them, or by their role;
    /// anything else by their role alone, where no rule keeps it from them.
    pub(super) fn changes_item(&self, actor: &Principal, item: &ItemRef) -> bool {
        match service_of(item) {
            Some((id, capability)) => {
                self.may_act_on(actor, &id, capability) == crate::access::Decision::Allowed
            }
            None => actor.role.may_act() && self.grants_item(item, Level::Operate),
        }
    }

    /// Refuses the change `action` of an item this caller is not granted to
    /// operate, admitted and audited as the change itself would be; answers
    /// who changes it. One whom only their role keeps from it is refused by
    /// the change itself.
    ///
    /// # Errors
    ///
    /// The refusal: the one of an item that does not exist when it is hidden.
    pub(crate) async fn may_update<'a>(
        &self,
        actor: &'a Principal,
        action: &str,
        item: &ItemRef,
    ) -> Result<By<'a>, Refusal> {
        if self.grants_item(item, Level::Operate) {
            return Ok(By {
                who: actor,
                granted: self.changes_item(actor, item),
            });
        }
        let refusal = if self.grants_item(item, Level::Read) {
            refused(
                RefusalKind::Forbidden,
                "you are granted to see this, not to update it",
            )
        } else {
            super::no_item(item)
        };
        if let Some(updates) = self.updates() {
            let target = item.to_string();
            updates.operator(actor, action, &target, false).await?;
            let outcome = AuditOutcome::Refused(refusal.message.clone());
            updates
                .record(&actor.name, action, &target, outcome)
                .await?;
        }
        Err(refusal)
    }

    /// The updates screen, for `tx.caller`.
    pub async fn updates_screen(
        &self,
        tx: &crate::screens::Texts<'_>,
    ) -> paapeos_core::presentation::ui::Screen {
        paapeos_core::presentation::ui::Screen {
            module: paapeos_core::model::Module::Infra,
            title: tx.t("updates.title"),
            blocks: self.updates_blocks(tx).await,
        }
    }

    /// One item of updates as a screen; `None` when `item` is no item
    /// reference.
    pub async fn updates_item_screen(
        &self,
        item: &str,
        tx: &crate::screens::Texts<'_>,
    ) -> Option<paapeos_core::presentation::ui::Screen> {
        let item: ItemRef = item.parse().ok()?;
        let Some(updates) = self.updates() else {
            return Some(crate::screens::updates::item(
                tx,
                &Err(refused(RefusalKind::Disabled, "updates are off")),
                &[],
                false,
                false,
            ));
        };
        let audiences = self.audiences(tx.caller).await;
        let status = if self.grants_item(&item, Level::Read) && audiences.admit(&item) {
            updates.item(&item).await.map(|mut status| {
                status.appliable &= self.grants_item(&item, Level::Operate);
                status
            })
        } else {
            Err(super::no_item(&item))
        };
        let runs = self
            .updates_runs(tx.caller, Some(&item), 20)
            .await
            .unwrap_or_default();
        let product: Vec<ItemStatus> = updates
            .last_scan()
            .await
            .ok()
            .flatten()
            .map(|scan| {
                let visible: Vec<&ItemStatus> = scan
                    .items
                    .iter()
                    .filter(|one| {
                        self.grants_item(&one.installed.item, Level::Read)
                            && audiences.admit(&one.installed.item)
                    })
                    .collect();
                products(visible)
                    .into_iter()
                    .find(|product| product.items.iter().any(|one| one.installed.item == item))
                    .map(|product| product.items.into_iter().cloned().collect())
                    .unwrap_or_default()
            })
            .unwrap_or_default();
        Some(crate::screens::updates::item_with_product(
            tx,
            &status,
            &product,
            &runs,
            updates.settings().apply,
            tx.caller
                .is_some_and(|caller| self.changes_item(caller, &item)),
        ))
    }
}

/// The packages machines of the pool reported: one item per machine whose
/// agent read its package database.
pub struct PoolPackages {
    pool: std::sync::Arc<crate::pool::Pool>,
}

impl PoolPackages {
    /// Over `pool`.
    #[must_use]
    pub fn new(pool: std::sync::Arc<crate::pool::Pool>) -> PoolPackages {
        PoolPackages { pool }
    }
}

#[paapeos_core::async_trait]
impl Inventory for PoolPackages {
    async fn installed(&self) -> ProviderResult<Vec<InstalledItem>> {
        let list = self.pool.machines().await.map_err(|error| {
            paapeos_core::ports::ProviderError::Unreachable(format!("the pool: {error}"))
        })?;
        let mut items = Vec::new();
        for view in list.machines {
            let machine = view.machine;
            let Some(report) = self.pool.package_report(machine.id).await else {
                continue;
            };
            items.push(InstalledItem {
                item: ItemRef::new(ItemKind::Packages, "pool", "machines", &machine.name, None),
                installed: Installed::Packages(report),
                // Nothing is snapshotted before: packages are never put back.
                traits: paapeos_core::updates::Traits::default(),
                health: None,
                product: None,
            });
        }
        Ok(items)
    }
}

/// The apps an operator installed: one item per app, named by the index it
/// came from, or `hand`.
pub struct AppsInventory {
    apps: std::sync::Arc<Apps>,
}

impl AppsInventory {
    /// Over `apps`.
    #[must_use]
    pub fn new(apps: std::sync::Arc<Apps>) -> AppsInventory {
        AppsInventory { apps }
    }
}

/// `app` as an item.
pub(super) fn item_of(app: &InstalledApp) -> InstalledItem {
    let id = app.id().as_str();
    let version = app.manifest.app.version.to_string();
    let from = app.origin.as_ref();
    InstalledItem {
        item: ItemRef::new(
            ItemKind::App,
            "apps",
            from.map_or(BY_HAND, |origin| origin.index.as_str()),
            id,
            None,
        ),
        installed: Installed::App {
            exact: match from {
                Some(origin) => format!("{id}:{version}@sha256:{}", origin.digest),
                None => format!("{id}:{version}"),
            },
            version,
            index: from.map(|origin| origin.index.clone()),
            address: from.map(|origin| origin.address.clone()),
        },
        traits: paapeos_core::updates::Traits::default(),
        health: None,
        product: None,
    }
}

#[paapeos_core::async_trait]
impl Inventory for AppsInventory {
    async fn installed(&self) -> ProviderResult<Vec<InstalledItem>> {
        let apps = self.apps.every().await.map_err(|error| {
            paapeos_core::ports::ProviderError::Unreachable(format!("the apps: {error}"))
        })?;
        Ok(apps.iter().map(item_of).collect())
    }
}
