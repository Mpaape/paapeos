//! Projects (ADR 37): read only, each under the time limit. paapeOS keeps
//! no tasks: every answer is what the code hosts say now, or said last,
//! judged by the core's rules.

use crate::screens::Texts;
use crate::{section, Service};
use futures::future::join_all;
use paapeos_core::people::Asker;
use paapeos_core::ports::Sourced;
use paapeos_core::presentation::ui::Screen;
use paapeos_core::projects::{Project, ProjectEntry, ProjectRef, ProjectSource, ProjectsView};

/// One project of `source`, read now or as kept, under `limit`.
async fn entry(
    source: &Sourced<dyn ProjectSource>,
    repository: String,
    limit: std::time::Duration,
) -> ProjectEntry {
    let decision_label = source.provider.decision_label();
    let read = section(Some(source.provider.project(&repository)), limit).await;
    ProjectEntry {
        id: ProjectRef {
            source: source.source.clone(),
            repository: repository.clone(),
        }
        .to_string(),
        host: source.provider.name(),
        repository,
        project: match read {
            paapeos_core::Section::Ready(read) => {
                paapeos_core::Section::Ready(Project::from_read(read, &decision_label))
            }
            paapeos_core::Section::Failed(failure) => paapeos_core::Section::Failed(failure),
            paapeos_core::Section::NotConfigured => paapeos_core::Section::NotConfigured,
        },
        decision_label,
    }
}

impl Service {
    /// The projects, for `asker`; `None` when they are not shown to them
    /// (ADR 31, 37), and nothing is read then.
    pub async fn projects_for(&self, asker: &Asker) -> Option<ProjectsView> {
        if !self.household_shows(asker, crate::household::PROJECTS) {
            return None;
        }
        Some(self.projects().await)
    }

    /// Every configured project, all asked at once.
    pub async fn projects(&self) -> ProjectsView {
        let reads = self.providers.projects.iter().flat_map(|source| {
            source
                .provider
                .repositories()
                .into_iter()
                .map(move |repository| entry(source, repository, self.limit))
        });
        let view = ProjectsView {
            projects: join_all(reads).await,
        };
        self.explained(view).await
    }

    /// The project `id` (`service/owner/name`), for `asker`; `None` when
    /// projects are not shown to them or no service reads that repository.
    /// Only that repository is asked.
    pub async fn project_for(&self, asker: &Asker, id: &str) -> Option<ProjectEntry> {
        if !self.household_shows(asker, crate::household::PROJECTS) {
            return None;
        }
        let wanted: ProjectRef = id.parse().ok()?;
        let source = self
            .providers
            .projects
            .iter()
            .find(|source| source.source == wanted.source)?;
        let repository = source
            .provider
            .repositories()
            .into_iter()
            .find(|own| *own == wanted.repository)?;
        let entry = entry(source, repository, self.limit).await;
        let mut view = self
            .explained(ProjectsView {
                projects: vec![entry],
            })
            .await;
        view.projects.pop()
    }

    /// The screen of the project `id`, for the asker of `tx` (the place
    /// `Target::Project`); `None` when there is no such project for them.
    pub async fn project_screen(&self, id: &str, tx: &Texts<'_>) -> Option<Screen> {
        let entry = self.project_for(tx.asker, id).await?;
        Some(crate::screens::projects::project(tx, &entry))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Providers;
    use paapeos_core::async_trait;
    use paapeos_core::model::{Principal, Role};
    use paapeos_core::ports::{ProviderError, ProviderResult};
    use paapeos_core::projects::{Issue, ItemState, Listed, ProjectRead};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;
    use std::time::Duration;

    /// A host with two repositories, one of which cannot be read. It
    /// counts what it is asked.
    struct TwoRepositories(AtomicUsize);

    #[async_trait]
    impl ProjectSource for TwoRepositories {
        fn name(&self) -> String {
            "Hub".into()
        }
        fn repositories(&self) -> Vec<String> {
            vec!["example/site".into(), "example/broken".into()]
        }
        fn decision_label(&self) -> String {
            "for-me".into()
        }
        async fn project(&self, repository: &str) -> ProviderResult<ProjectRead> {
            self.0.fetch_add(1, Ordering::SeqCst);
            if repository == "example/broken" {
                return Err(ProviderError::Unreachable("hub: HTTP 502".into()));
            }
            Ok(ProjectRead {
                repository: repository.into(),
                issues: Listed::whole(vec![Issue {
                    number: 1,
                    title: "Pick".into(),
                    url: None,
                    state: ItemState::Open,
                    labels: vec!["for-me".into()],
                    milestone: None,
                }]),
                ..ProjectRead::default()
            })
        }
    }

    fn service() -> (Service, Arc<TwoRepositories>) {
        let host = Arc::new(TwoRepositories(AtomicUsize::new(0)));
        let providers = Providers {
            projects: vec![Sourced::new("hub", host.clone() as Arc<dyn ProjectSource>)],
            ..Providers::default()
        };
        (
            Service::new(providers, Vec::new(), Duration::from_secs(1)),
            host,
        )
    }

    fn person(role: Role) -> Asker {
        Asker::person(Principal {
            name: "someone".into(),
            role,
        })
    }

    #[tokio::test]
    async fn each_project_answers_for_itself() {
        let (service, _) = service();
        let view = service.projects().await;
        assert_eq!(view.projects.len(), 2);
        assert_eq!(view.projects[0].id, "hub/example/site");
        assert_eq!(view.projects[0].host, "Hub");
        // The service's own label decides what waits.
        assert_eq!(view.waiting(), 1);
        // One repository failing leaves the other readable, and is said.
        assert_eq!(view.projects[1].project.error(), Some("hub: HTTP 502"));
    }

    #[tokio::test]
    async fn one_project_is_opened_by_its_id_and_only_it_is_asked() {
        let (service, host) = service();
        let viewer = person(Role::Viewer);
        let entry = service
            .project_for(&viewer, "hub/example/site")
            .await
            .unwrap();
        assert!(entry.project.ready().is_some());
        assert_eq!(host.0.load(Ordering::SeqCst), 1);
        // A repository no service names, another service, a text that is
        // not an id: no project, and the host is not asked.
        for id in ["hub/example/other", "git/example/site", "hub", "hub/../x"] {
            assert!(service.project_for(&viewer, id).await.is_none(), "{id}");
        }
        assert_eq!(host.0.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn code_place_opens_the_projects_tab_with_its_tabs_bar() {
        let (service, host) = service();
        let viewer = person(Role::Viewer);
        let i18n = paapeos_core::presentation::i18n::I18n::load().unwrap();
        let tx = Texts {
            i18n: &i18n,
            lang: paapeos_core::presentation::i18n::Lang::En,
            site: "lab",
            adapters: &[],
            caller: viewer.principal(),
            asker: &viewer,
        };
        let screen = service
            .code_place(paapeos_core::shell::launcher::CodeTab::Projects, None, &tx)
            .await
            .unwrap();
        assert!(matches!(
            &screen.blocks[0],
            paapeos_core::presentation::ui::Block::Places { places, .. }
                if places.len() == 2 && places[0].current && places[0].title == "Projects"
                    && !places[1].current && places[1].title == "Repositories"
        ));
        assert!(screen.blocks.iter().any(|block| matches!(
            block,
            paapeos_core::presentation::ui::Block::Cards { cards, .. }
                if cards.iter().any(|card| card.title == "example/site")
        )));
        assert_eq!(host.0.load(Ordering::SeqCst), 2, "each repository once");
    }

    #[tokio::test]
    async fn a_member_reads_projects_only_through_a_declared_section() {
        let (service, host) = service();
        let member = person(Role::Member);
        assert!(service.projects_for(&member).await.is_none());
        assert!(service
            .project_for(&member, "hub/example/site")
            .await
            .is_none());
        assert!(service.projects_for(&person(Role::Machine)).await.is_none());
        assert_eq!(host.0.load(Ordering::SeqCst), 0, "nothing was read");
        assert!(service.projects_for(&person(Role::Viewer)).await.is_some());

        let declared: paapeos_core::sections::SectionDeclaration = toml::from_str(
            "id = \"projects\"\nicon = \"code\"\norder = 40\naudience = \"member\"\nnames = { en = \"Projects\", es = \"Proyectos\", pt = \"Projetos\" }\n",
        )
        .unwrap();
        let sections = paapeos_core::sections::SectionCatalog::new(vec![declared]).unwrap();
        let (service, _) = service_with(sections);
        assert!(service.projects_for(&member).await.is_some());
    }

    fn service_with(sections: paapeos_core::sections::SectionCatalog) -> (Service, ()) {
        let (service, _) = service();
        (service.with_sections(sections), ())
    }
}
