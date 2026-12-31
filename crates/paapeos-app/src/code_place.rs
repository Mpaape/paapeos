//! The code in one place: the owner's active projects and every repository,
//! each a tab of it, and the projects and services whose name a repository
//! shares, so that its card opens them.

use crate::screens;
use crate::screens::Texts;
use crate::sites::AppSite;
use crate::Service;
use paapeos_core::apps::{Entry, InstalledApp};
use paapeos_core::model::{time, Module};
use paapeos_core::presentation::figure::Figure;
use paapeos_core::presentation::i18n::TextKey;
use paapeos_core::presentation::ui::{Block, PlaceLink, Screen, Target};
use paapeos_core::sections::SectionCatalog;
use paapeos_core::shell::launcher::CodeTab;
use std::collections::BTreeMap;

/// What the bar of the tabs says it is of, where the bar of an app has the
/// app's id.
pub const PLACE: &str = "code";

/// The bar of the tabs, `tab` the one that is read.
#[must_use]
pub fn bar(tx: &Texts<'_>, tab: CodeTab) -> Block {
    Block::Places {
        app: PLACE.to_string(),
        name: tx.t(Module::Code.text_key()),
        icon: Module::Code.slug().to_string(),
        section: Module::Code.slug().to_string(),
        places: CodeTab::ALL
            .into_iter()
            .map(|one| PlaceLink {
                title: tx.t(&format!("code.tab.{}", one.slug())),
                target: Target::Code { tab: one, q: None },
                current: one == tab,
            })
            .collect(),
    }
}

/// What a card of a project or a repository opens instead of its page.
#[derive(Debug, Clone, Default)]
struct Open {
    target: Option<Target>,
    url: Option<String>,
}

/// A name as it is compared: letters and digits only, in lower case.
fn key(text: &str) -> String {
    text.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

/// The short name of `owner/name`.
fn short(name: &str) -> &str {
    name.rsplit('/').next().unwrap_or(name)
}

/// The open place for the repository `name`, short or whole.
fn open_for<'a>(links: &'a BTreeMap<String, Open>, name: &str) -> Option<&'a Open> {
    let whole = key(name);
    links.get(&whole).or_else(|| links.get(&key(short(name))))
}

/// What opening the installed app `app` does: its own site, its first
/// screen, the address of its link, or its section's module.
fn open_app(app: &InstalledApp, sites: &[AppSite], sections: &SectionCatalog) -> Option<Open> {
    let id = app.manifest.app.id.as_str();
    if let Some(site) = sites.iter().find(|site| site.app == id) {
        return Some(Open {
            target: None,
            url: Some(site.url.clone()),
        });
    }
    if let Some(screen) = app.manifest.app.places.first() {
        return Some(Open {
            target: Some(Target::AppScreen {
                app: id.to_string(),
                screen: screen.to_string(),
                item: None,
            }),
            url: None,
        });
    }
    if let Entry::Link { url } = &app.manifest.entry {
        return Some(Open {
            target: None,
            url: Some(url.clone()),
        });
    }
    let module = sections
        .get(app.manifest.app.section.as_str())
        .and_then(|section| section.module)
        .filter(|module| *module != Module::Code)?;
    Some(Open {
        target: Some(Target::Module { module }),
        url: None,
    })
}

/// The actions for every matching name of a card.
fn remember(map: &mut BTreeMap<String, Open>, names: impl IntoIterator<Item = String>, open: Open) {
    for name in names {
        let key = key(&name);
        if !key.is_empty() {
            map.entry(key).or_insert_with(|| open.clone());
        }
    }
}

/// Replaces the project or repository targets of `blocks` with the app or
/// service whose name they share, when one exists.
fn apply(blocks: &mut [Block], links: &BTreeMap<String, Open>) {
    let replace = |target: &mut Option<Target>, url: &mut Option<String>, name: &str| {
        let Some(open) = open_for(links, name) else {
            return;
        };
        if let Some(to) = &open.target {
            *target = Some(to.clone());
            *url = None;
        } else if let Some(href) = &open.url {
            *url = Some(href.clone());
            *target = None;
        }
    };
    for block in blocks {
        match block {
            Block::Figure {
                figure: Figure::Board { things, .. },
                ..
            } => {
                for lane in things {
                    if let Some(Target::Project { project }) = &lane.target {
                        let Some(open) = open_for(links, project) else {
                            continue;
                        };
                        if let Some(to) = &open.target {
                            lane.target = Some(to.clone());
                        }
                    }
                }
            }
            Block::Cards { cards, .. } => {
                for card in cards {
                    let project = matches!(&card.target, Some(Target::Project { .. }));
                    let repository = card
                        .action
                        .as_ref()
                        .is_some_and(|action| card.url.as_deref() == Some(action.url.as_str()));
                    if project || repository {
                        replace(&mut card.target, &mut card.url, &card.title);
                    }
                }
            }
            _ => {}
        }
    }
}

impl Service {
    /// The apps and services that share a name with a repository, by that
    /// name as [`key`] writes it.
    async fn open_links(&self, tx: &Texts<'_>) -> BTreeMap<String, Open> {
        let mut links = BTreeMap::new();
        let apps = match self.installed_apps() {
            Some(apps) if apps.enabled() => apps.list(tx.caller).await.unwrap_or_default(),
            _ => Vec::new(),
        };
        let sites = self.app_sites();
        for app in &apps {
            let Some(open) = open_app(app, &sites, &self.sections) else {
                continue;
            };
            let info = &app.manifest.app;
            let names = [
                info.id.as_str().to_string(),
                info.name.clone(),
                info.names.pick(&info.name, tx.lang.code()).to_string(),
                info.names.es.clone().unwrap_or_default(),
                info.names.pt.clone().unwrap_or_default(),
            ];
            remember(&mut links, names, open);
        }
        for status in self.services().await {
            let info = &status.service;
            let url = status
                .found
                .address(info.url.as_deref())
                .map(str::to_string)
                .or_else(|| info.url.clone());
            let open = match url {
                Some(url) => Open {
                    target: None,
                    url: Some(url),
                },
                None => Open {
                    target: Some(Target::Module {
                        module: Module::Services,
                    }),
                    url: None,
                },
            };
            remember(&mut links, [info.id.clone(), info.name.clone()], open);
        }
        links
    }

    /// One tab of the code, without the bar of all of them.
    pub async fn code_tab(&self, tab: CodeTab, q: Option<&str>, tx: &Texts<'_>) -> Option<Screen> {
        match tab {
            CodeTab::Projects => {
                let view = self.projects_for(tx.asker).await?;
                let links = self.open_links(tx).await;
                let mut blocks = screens::projects::projects_blocks(tx, &view);
                apply(&mut blocks, &links);
                Some(Screen {
                    module: Module::Code,
                    title: tx.t("code.tab.projects"),
                    blocks,
                })
            }
            CodeTab::Repositories => {
                if !self.shows(Module::Code, tx.caller) {
                    return None;
                }
                let data = self.code().await;
                let links = self.open_links(tx).await;
                let mut screen =
                    screens::code::repositories(tx, &data, time::now_unix(), q.unwrap_or_default());
                apply(&mut screen.blocks, &links);
                screen.title = tx.t("code.tab.repositories");
                Some(screen)
            }
            CodeTab::Unknown => None,
        }
    }

    /// One tab of the code, with the bar of all of them.
    pub async fn code_place(
        &self,
        tab: CodeTab,
        q: Option<&str>,
        tx: &Texts<'_>,
    ) -> Option<Screen> {
        let mut screen = self.code_tab(tab, q, tx).await?;
        screen.blocks.insert(0, bar(tx, tab));
        Some(screen)
    }
}
