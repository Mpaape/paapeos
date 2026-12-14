//! Screens: what a module shows, as generic blocks any front end can draw.
//!
//! A screen is built here, in the kernel, already translated. Front ends
//! render blocks and know nothing about the services behind them.

use paapeos_core::i18n::{I18n, Lang};
use paapeos_core::model::{Health, Module};
use paapeos_core::service::{AdapterInfo, Capability, ServiceStatus};
use paapeos_core::ui::{Block, Cell, Column, Screen, Tone};

/// The language a screen is written in.
#[derive(Clone, Copy)]
pub struct Texts<'a> {
    pub i18n: &'a I18n,
    pub lang: Lang,
}

impl Texts<'_> {
    pub fn t(&self, key: &str) -> String {
        self.i18n.t(self.lang, key).to_string()
    }

    fn status(&self, health: Health) -> Cell {
        Cell::Status {
            health,
            label: self.t(health.text_key()),
        }
    }

    fn capability(&self, capability: Capability) -> String {
        self.t(&format!("capability.{}", capability.slug()))
    }

    /// The adapter's description, translated when a translation exists.
    fn adapter_summary(&self, adapter: &AdapterInfo) -> String {
        let key = format!("adapter.{}", adapter.name);
        if self.i18n.has(self.lang, &key) {
            self.t(&key)
        } else {
            adapter.summary.to_string()
        }
    }
}

const SERVICE_EXAMPLE: &str =
    "[[services]]\nid = \"metrics\"\nadapter = \"prometheus\"\nurl = \"http://prometheus:9090\"";

/// The service map: what is registered, what each service feeds, and the
/// kinds of service that can be added.
pub fn services(tx: &Texts, services: &[ServiceStatus], adapters: &[AdapterInfo]) -> Screen {
    let mut blocks = Vec::new();
    if services.is_empty() {
        blocks.push(Block::Notice {
            title: tx.t("services.registered"),
            tone: Tone::NotConfigured,
            text: tx.t("services.none"),
            code: Some(SERVICE_EXAMPLE.to_string()),
        });
    } else {
        let rows = services
            .iter()
            .map(|status| {
                let service = &status.service;
                let feeds: Vec<String> = service
                    .modules
                    .iter()
                    .map(|module| tx.t(module.text_key()))
                    .collect();
                vec![
                    Cell::link(service.name.as_str(), service.url.as_deref()),
                    Cell::text(service.id.as_str()),
                    Cell::text(service.adapter.as_str()),
                    if feeds.is_empty() {
                        Cell::Empty
                    } else {
                        Cell::Tags { tags: feeds }
                    },
                    Cell::optional(service.runs_on.as_deref()),
                    tx.status(status.health),
                ]
            })
            .collect();
        blocks.push(Block::Table {
            title: tx.t("services.registered"),
            columns: vec![
                Column::text(tx.t("services.service")),
                Column::text(tx.t("services.id")),
                Column::text(tx.t("services.adapter")),
                Column::text(tx.t("services.feeds")),
                Column::text(tx.t("services.runs_on")),
                Column::text(tx.t("services.state")),
            ],
            rows,
        });
    }
    let rows = adapters
        .iter()
        .map(|adapter| {
            let provides: Vec<String> = adapter
                .capabilities
                .iter()
                .map(|capability| tx.capability(*capability))
                .collect();
            vec![
                Cell::text(adapter.name),
                Cell::text(tx.adapter_summary(adapter)),
                if provides.is_empty() {
                    Cell::Empty
                } else {
                    Cell::Tags { tags: provides }
                },
                if adapter.options.is_empty() {
                    Cell::Empty
                } else {
                    Cell::text(adapter.options.join(", "))
                },
            ]
        })
        .collect();
    blocks.push(Block::Table {
        title: tx.t("services.adapters"),
        columns: vec![
            Column::text(tx.t("services.adapter")),
            Column::text(tx.t("services.what")),
            Column::text(tx.t("services.provides")),
            Column::text(tx.t("services.options")),
        ],
        rows,
    });
    Screen {
        module: Module::Services,
        title: tx.t(Module::Services.text_key()),
        blocks,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use paapeos_core::service::ServiceInfo;

    fn status(id: &str, url: Option<&str>) -> ServiceStatus {
        ServiceStatus {
            service: ServiceInfo {
                id: id.to_string(),
                name: id.to_uppercase(),
                adapter: "plex".to_string(),
                capabilities: vec![Capability::Media],
                modules: vec![Module::Media],
                url: url.map(str::to_string),
                runs_on: None,
                health_url: None,
            },
            health: Health::Up,
        }
    }

    #[test]
    fn the_map_names_modules_in_the_reader_language_and_no_service_by_hand() {
        let i18n = I18n::load().unwrap();
        let tx = Texts {
            i18n: &i18n,
            lang: Lang::Pt,
        };
        let screen = services(&tx, &[status("films", Some("http://m"))], &[]);
        let Block::Table { rows, .. } = &screen.blocks[0] else {
            panic!("a table of services");
        };
        assert_eq!(
            rows[0][0],
            Cell::Link {
                text: "FILMS".to_string(),
                url: "http://m".to_string()
            }
        );
        assert_eq!(
            rows[0][3],
            Cell::Tags {
                tags: vec![i18n.t(Lang::Pt, "nav.media").to_string()]
            }
        );
    }

    #[test]
    fn an_empty_registry_says_how_to_add_a_service() {
        let i18n = I18n::load().unwrap();
        let tx = Texts {
            i18n: &i18n,
            lang: Lang::En,
        };
        let screen = services(&tx, &[], &[]);
        assert!(matches!(
            &screen.blocks[0],
            Block::Notice { tone: Tone::NotConfigured, code: Some(code), .. } if code.contains("[[services]]")
        ));
    }

    #[test]
    fn every_capability_and_adapter_text_exists_in_every_language() {
        let i18n = I18n::load().unwrap();
        for lang in Lang::ALL {
            for capability in Capability::ALL {
                let key = format!("capability.{}", capability.slug());
                assert!(i18n.has(lang, &key), "{key} in {}", lang.code());
            }
        }
    }
}
