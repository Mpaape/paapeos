//! The settings screens, gathered: what each part shows, read from the
//! settings, the registry, authentication and the certificate watch.

use super::service_in;
use crate::screens::settings::{
    self as screens, Basis, CertificateRow, NetworkService, SectionRow, ServiceRow,
};
use crate::screens::Texts;
use crate::Service;
use futures::future::join_all;
use paapeos_core::config::ServiceEntry;
use paapeos_core::model::Health;
use paapeos_core::presentation::i18n::Lang;
use paapeos_core::presentation::ui::Screen;
use paapeos_core::service::Capability;
use paapeos_core::settings::SettingsPart;

/// The status a settings place is answered with: found, refused, or not
/// there.
pub type Status = u16;

impl Service {
    /// The settings place `part` (all parts when `None`), or its `item`.
    /// Viewers and operators read general settings, without the services
    /// hidden from them (ADR 49); an operator, who administers them, reads
    /// all. Only an operator person
    /// reads the roster and account links in Settings → People.
    pub async fn settings_screen(
        &self,
        tx: &Texts<'_>,
        part: Option<SettingsPart>,
        item: Option<&str>,
    ) -> (Status, Screen) {
        self.administered_by(tx.asker)
            .settings_place(tx, part, item)
            .await
    }

    async fn settings_place(
        &self,
        tx: &Texts<'_>,
        part: Option<SettingsPart>,
        item: Option<&str>,
    ) -> (Status, Screen) {
        let readable = tx.caller.is_some_and(|caller| {
            caller.role.may_read() && caller.role >= paapeos_core::model::Role::Viewer
        });
        if !readable {
            return (403, screens::refused(tx, "settings.forbidden"));
        }
        let Some(settings) = self.settings() else {
            return (404, screens::refused(tx, "settings.not_here"));
        };
        // Nothing below names what is hidden from the reader (ADR 49).
        let current = self.cut_version(settings.current());
        let merged = self.cut_settings(settings.merged());
        let file = self.cut_settings(settings.file().clone());
        let ignored = self.cut_reason(settings.ignored());
        let basis = Basis {
            file: &file,
            merged: &merged,
            current: &current,
            ignored: ignored.as_deref(),
            enabled: settings.policy().enabled,
        };
        let Some(part) = part else {
            return (200, screens::index(tx, &basis));
        };
        if part == SettingsPart::People
            && !(tx.asker.is_person() && tx.caller.is_some_and(|caller| caller.role.may_act()))
        {
            return (403, screens::refused(tx, "settings.forbidden"));
        }
        match part {
            SettingsPart::Services => self.services_place(tx, &basis, item).await,
            SettingsPart::Network => (
                200,
                screens::network(tx, &basis, &self.network, &self.network_services()),
            ),
            SettingsPart::Certificates => (200, self.certificates_place(tx, &basis).await),
            SettingsPart::People => self.people_place(tx, &basis, item).await,
            SettingsPart::Comms => self.comms_place(tx, &basis, item),
            SettingsPart::Interface => {
                let server = merged.get("server").and_then(toml::Value::as_table);
                let lang = server
                    .and_then(|s| s.get("default_lang"))
                    .and_then(toml::Value::as_str)
                    .and_then(Lang::parse)
                    .unwrap_or(Lang::En);
                let shell = server
                    .and_then(|s| s.get("shell"))
                    .and_then(toml::Value::as_bool)
                    .unwrap_or(false);
                let theme = self
                    .interface
                    .theme
                    .clone()
                    .unwrap_or_else(|| "auto".into());
                (
                    200,
                    screens::interface(tx, &basis, lang, &theme, shell, &self.section_rows(tx)),
                )
            }
            SettingsPart::History => match settings.history().await {
                Ok(versions) => {
                    let versions: Vec<_> =
                        versions.into_iter().map(|v| self.cut_version(v)).collect();
                    (200, screens::history(tx, &basis, &versions))
                }
                Err(error) => (503, screens::refused(tx, &error.to_string())),
            },
            _ => (404, screens::refused(tx, "settings.not_here")),
        }
    }

    fn comms_place(
        &self,
        tx: &Texts<'_>,
        basis: &Basis<'_>,
        item: Option<&str>,
    ) -> (Status, Screen) {
        let settings = self.comms().map(|comms| comms.settings());
        let Some(item) = item else {
            return (200, screens::comms(tx, basis, settings.as_deref()));
        };
        // A route is named by its place, counted from 1, as the actions do.
        let route = item.parse::<usize>().ok().and_then(|number| {
            let route = settings.as_ref()?.routes.get(number.checked_sub(1)?)?;
            Some(screens::comms_route(
                tx,
                basis,
                settings.as_deref()?,
                number,
                route,
            ))
        });
        match route {
            Some(screen) => (200, screen),
            None => (404, screens::refused(tx, "settings.not_here")),
        }
    }

    async fn people_place(
        &self,
        tx: &Texts<'_>,
        basis: &Basis<'_>,
        item: Option<&str>,
    ) -> (Status, Screen) {
        let roster = paapeos_core::roster::Roster::from_table(basis.merged).unwrap_or_default();
        let (ways, sessions, credentials) = match (self.people(), tx.caller) {
            (Some(people), Some(caller)) => (
                people.ways_in(),
                people.sessions(caller).await.unwrap_or_default(),
                if caller.role.may_act() {
                    people.credentials(caller).await.unwrap_or_default()
                } else {
                    Vec::new()
                },
            ),
            _ => Default::default(),
        };
        let data = screens::People {
            roster: &roster,
            provider: ways.provider.as_deref(),
            sessions: &sessions,
            credentials: &credentials,
        };
        let Some(name) = item else {
            return (200, screens::people(tx, basis, &data));
        };
        let Some(person) = roster.get(name) else {
            return (404, screens::refused(tx, "settings.not_here"));
        };
        let services: Vec<ServiceEntry> = basis
            .merged
            .get("services")
            .and_then(toml::Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|entry| entry.clone().try_into().ok())
            .collect();
        (200, screens::person(tx, basis, &data, person, &services))
    }

    async fn services_place(
        &self,
        tx: &Texts<'_>,
        basis: &Basis<'_>,
        item: Option<&str>,
    ) -> (Status, Screen) {
        let statuses = self.services().await;
        let health = |id: &str| {
            statuses
                .iter()
                .find(|status| status.service.id == id)
                .map_or(Health::Unknown, |status| status.health)
        };
        let mut rows: Vec<ServiceRow> = Vec::new();
        let running: Vec<ServiceEntry> = basis
            .merged
            .get("services")
            .and_then(toml::Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|entry| entry.clone().try_into().ok())
            .collect();
        for entry in running {
            let id = entry.id.clone();
            rows.push(ServiceRow {
                entry,
                health: Some(health(&id)),
            });
        }
        // The services of `[providers]`, read as services, are running too.
        for info in self.registry() {
            if !rows.iter().any(|row| row.entry.id == info.id) {
                rows.push(ServiceRow {
                    entry: ServiceEntry {
                        id: info.id.clone(),
                        adapter: info.adapter.clone(),
                        name: Some(info.name.clone()),
                        url: info.url.clone(),
                        ..ServiceEntry::default()
                    },
                    health: Some(health(&info.id)),
                });
            }
        }
        for (id, change) in &basis.current.overlay.services {
            if change.disabled {
                let entry = change.entry.clone().or_else(|| service_in(basis.file, id));
                if let Some(entry) = entry {
                    rows.push(ServiceRow {
                        entry,
                        health: None,
                    });
                }
            }
        }
        rows.sort_by(|a, b| a.entry.display_name().cmp(b.entry.display_name()));
        let adapters = tx.adapters;
        match item {
            None => (200, screens::services(tx, basis, &rows, adapters)),
            Some(item) => {
                if let Some(adapter) = item.strip_prefix("new:") {
                    return match adapters.iter().find(|a| a.name == adapter) {
                        Some(adapter) if tx.caller.is_some_and(|c| c.role.may_act()) => {
                            (200, screens::new_service(tx, basis, adapter))
                        }
                        Some(_) => (403, screens::refused(tx, "settings.forbidden")),
                        None => (404, screens::refused(tx, "settings.not_here")),
                    };
                }
                match rows.iter().find(|row| row.entry.id == item) {
                    Some(row) => {
                        let adapter = adapters.iter().find(|a| a.name == row.entry.adapter);
                        let in_file = service_in(basis.file, item).is_some();
                        (200, screens::service(tx, basis, row, adapter, in_file))
                    }
                    None => (404, screens::refused(tx, "settings.not_here")),
                }
            }
        }
    }

    fn network_services(&self) -> Vec<NetworkService> {
        self.registry()
            .iter()
            .filter_map(|info| {
                let capability = info.capabilities.iter().copied().find(|c| {
                    matches!(
                        c,
                        Capability::DnsFilter | Capability::Access | Capability::Firewall
                    )
                })?;
                Some(NetworkService {
                    id: info.id.clone(),
                    name: info.name.clone(),
                    capability,
                })
            })
            .collect()
    }

    fn section_rows(&self, tx: &Texts<'_>) -> Vec<SectionRow> {
        self.sections
            .all()
            .iter()
            .map(|section| SectionRow {
                id: section.id.as_str().to_string(),
                name: section.names.get(tx.lang.code()).to_string(),
                order: section.order,
                hidden: self.sections.is_hidden(section.id.as_str()),
            })
            .collect()
    }

    async fn certificates_place(&self, tx: &Texts<'_>, basis: &Basis<'_>) -> Screen {
        let mut screen = self.watched_certificates(tx, basis).await;
        // ADR 33: the state, the authority, what was issued, what each
        // address serves and "Trust this device", before what ADR 30 lists.
        let view = self.security().await;
        let added = crate::screens::security::certificate_blocks(
            tx,
            &view.certificates,
            paapeos_core::model::time::now_unix(),
        );
        let hosts = tx.t("settings.cert_hosts");
        let at = screen
            .blocks
            .iter()
            .position(|block| match block {
                paapeos_core::presentation::ui::Block::Table { title, .. }
                | paapeos_core::presentation::ui::Block::Notice { title, .. } => *title == hosts,
                _ => false,
            })
            .unwrap_or(screen.blocks.len());
        screen.blocks.splice(at..at, added);
        screen
    }

    async fn watched_certificates(&self, tx: &Texts<'_>, basis: &Basis<'_>) -> Screen {
        let Some(watch) = &self.certificates else {
            return screens::certificates(tx, basis, &[], &[]);
        };
        let mut watched: Vec<(String, String)> = Vec::new();
        for info in self.registry() {
            if let Some(url) = info.url.as_deref().filter(|u| u.starts_with("https://")) {
                watched.push((url.to_string(), info.name.clone()));
            }
        }
        for app in &self.declared_apps {
            if app.url.starts_with("https://") && !watched.iter().any(|(u, _)| *u == app.url) {
                watched.push((app.url.clone(), app.name.clone()));
            }
        }
        let read = join_all(watched.iter().map(|(url, _)| watch.presented(url))).await;
        let hosts: Vec<CertificateRow> = watched
            .into_iter()
            .zip(read)
            .map(|((url, of), certificate)| CertificateRow {
                what: url,
                of,
                not_after: certificate.not_after,
                error: certificate.error,
                trusted: certificate.trusted,
            })
            .collect();
        let authorities: Vec<CertificateRow> = watch
            .authorities()
            .into_iter()
            .map(|(file, certificate)| CertificateRow {
                what: file,
                of: "[http] extra_ca_files".into(),
                not_after: certificate.not_after,
                error: certificate.error,
                trusted: certificate.trusted,
            })
            .collect();
        screens::certificates(tx, basis, &hosts, &authorities)
    }
}
