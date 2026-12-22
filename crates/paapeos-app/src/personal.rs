//! Personal sections (ADR 25): the data of a declared section that shows a
//! personal capability, for a reader its audience admits.
//!
//! The use case decides who reads, never a front end: every route, the MCP
//! tool and the command line ask here, with who is asking and whether they
//! are a person or an agent. Nothing here logs or audits what is read: the
//! data of a sensitive section never reaches a log line or the audit's
//! text.

use crate::screens::{self, Texts};
use crate::{section, Service};
use futures::future::join_all;
use paapeos_core::model::{Module, Principal};
use paapeos_core::personal::readers::Reader;
use paapeos_core::personal::{SectionData, Source};
use paapeos_core::presentation::ui::Screen;
use paapeos_core::sections::SectionDeclaration;
use paapeos_core::service::Capability;

/// Why a section's data was not given.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PersonalRefusal {
    /// The section shows no personal capability.
    NothingShown,
    /// The reader is not in the section's audience. A front end says the
    /// section is private, and nothing about what it holds.
    Private,
}

impl std::fmt::Display for PersonalRefusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            PersonalRefusal::NothingShown => "this section shows no personal data",
            PersonalRefusal::Private => {
                "this section is private: its owner has not named you among who may see it"
            }
        })
    }
}

impl std::error::Error for PersonalRefusal {}

impl Service {
    /// The data `section` shows, for `who` reading as `reader`.
    ///
    /// # Errors
    ///
    /// [`PersonalRefusal::NothingShown`] when it shows no personal
    /// capability, [`PersonalRefusal::Private`] when its audience does not
    /// admit the reader; nothing is asked of any service then.
    pub async fn section_data(
        &self,
        section: &SectionDeclaration,
        who: Option<&Principal>,
        reader: Reader,
    ) -> Result<SectionData, PersonalRefusal> {
        let shows = section.shows.ok_or(PersonalRefusal::NothingShown)?;
        if !section.admits(who, reader) {
            return Err(PersonalRefusal::Private);
        }
        Ok(self.load_personal(shows).await)
    }

    /// The screen of `section`, its data first, for the reader of `tx`
    /// reading as a person. A private section's screen says only that it is
    /// private.
    ///
    /// # Errors
    ///
    /// [`PersonalRefusal`], as [`Service::section_data`], with the screen
    /// to show in its place.
    pub async fn section_data_screen(
        &self,
        section: &SectionDeclaration,
        tx: &Texts<'_>,
    ) -> Result<Screen, (PersonalRefusal, Screen)> {
        let title = section.names.get(tx.lang.code()).to_string();
        let screen = |blocks| Screen {
            module: Module::Apps,
            title: title.clone(),
            blocks,
        };
        match self.section_data(section, tx.caller, Reader::Person).await {
            Ok(data) => Ok(screen(screens::personal::blocks(tx, &data))),
            Err(refusal) => Err((
                refusal,
                screen(vec![screens::personal::refused(tx, refusal)]),
            )),
        }
    }

    async fn load_personal(&self, capability: Capability) -> SectionData {
        let p = &self.providers;
        let limit = self.limit * 2;
        match capability {
            Capability::Finance => SectionData::Finance {
                sources: join_all(p.finance.iter().map(|provider| async move {
                    Source {
                        name: provider.name(),
                        data: section(Some(provider.finance()), limit).await,
                    }
                }))
                .await,
            },
            Capability::Fitness => SectionData::Fitness {
                sources: join_all(p.fitness.iter().map(|provider| async move {
                    Source {
                        name: provider.name(),
                        data: section(Some(provider.fitness()), limit).await,
                    }
                }))
                .await,
            },
            Capability::Reading => SectionData::Reading {
                sources: join_all(p.reading.iter().map(|provider| async move {
                    Source {
                        name: provider.name(),
                        data: section(Some(provider.library()), limit).await,
                    }
                }))
                .await,
            },
            Capability::News => SectionData::News {
                sources: join_all(p.news.iter().map(|provider| async move {
                    Source {
                        name: provider.name(),
                        data: section(Some(provider.news()), limit).await,
                    }
                }))
                .await,
            },
            _ => SectionData::Unknown,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Providers;
    use paapeos_core::model::Role;
    use paapeos_core::personal::finance::Finance;
    use paapeos_core::ports::{FinanceProvider, ProviderResult, Sourced};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;
    use std::time::Duration;

    struct Counted(AtomicUsize);

    #[async_trait::async_trait]
    impl FinanceProvider for Counted {
        fn name(&self) -> String {
            "Money".into()
        }
        async fn finance(&self) -> ProviderResult<Finance> {
            self.0.fetch_add(1, Ordering::SeqCst);
            Ok(Finance::new(Vec::new()).unwrap())
        }
    }

    fn section(extra: &str) -> SectionDeclaration {
        toml::from_str(&format!(
            "id = \"money\"\nicon = \"wallet\"\norder = 35\nnames = {{ en = \"Money\", es = \"Dinero\", pt = \"Dinheiro\" }}\nshows = \"finance\"\n{extra}"
        ))
        .unwrap()
    }

    fn service() -> (Service, Arc<Counted>) {
        let counted = Arc::new(Counted(AtomicUsize::new(0)));
        let providers = Providers {
            finance: vec![Sourced::new("money", counted.clone())],
            ..Providers::default()
        };
        (
            Service::new(providers, Vec::new(), Duration::from_secs(1)),
            counted,
        )
    }

    #[tokio::test]
    async fn a_reader_outside_the_audience_is_refused_before_anything_is_asked() {
        let (service, counted) = service();
        let alice = Principal {
            name: "alice".into(),
            role: Role::Operator,
        };
        let by_default = section("");
        for (who, reader) in [
            (None, Reader::Person),
            (Some(&alice), Reader::Person),
            (Some(&alice), Reader::Agent),
        ] {
            assert_eq!(
                service.section_data(&by_default, who, reader).await,
                Err(PersonalRefusal::Private)
            );
        }
        assert_eq!(counted.0.load(Ordering::SeqCst), 0);
        let named = section("[readers]\npeople = [\"alice\"]\n");
        assert!(matches!(
            service
                .section_data(&named, Some(&alice), Reader::Person)
                .await,
            Ok(SectionData::Finance { .. })
        ));
        assert_eq!(counted.0.load(Ordering::SeqCst), 1);
        assert_eq!(
            service
                .section_data(&named, Some(&alice), Reader::Agent)
                .await,
            Err(PersonalRefusal::Private)
        );
        let plain: SectionDeclaration = toml::from_str(
            "id = \"misc\"\nicon = \"apps\"\norder = 36\nnames = { en = \"M\", es = \"M\", pt = \"M\" }\n",
        )
        .unwrap();
        assert_eq!(
            service
                .section_data(&plain, Some(&alice), Reader::Person)
                .await,
            Err(PersonalRefusal::NothingShown)
        );
    }

    #[tokio::test]
    async fn no_app_ever_reads_personal_data() {
        let (service, counted) = service();
        let refused = service
            .read_for_app("any-secret", Capability::Finance)
            .await
            .unwrap_err();
        assert!(refused.to_string().contains("personal"), "{refused}");
        assert_eq!(counted.0.load(Ordering::SeqCst), 0);
    }
}
