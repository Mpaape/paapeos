//! Who among the household sees the household's shared sections (ADR 31):
//! the smart home and the game libraries.
//!
//! A viewer and an operator see them as before. A member sees one only
//! when the owner declared its section (`home`, `games`) with an audience
//! and readers that admit them; otherwise the section is no section to
//! them, on every route. What is a person's own (messages, photos, study)
//! is decided by [`paapeos_core::people::Asker::owner`] instead.

use crate::Service;
use paapeos_core::credentials::ActorKind;
use paapeos_core::model::Role;
use paapeos_core::people::Asker;
use paapeos_core::personal::readers::Reader;
use paapeos_core::sections::SectionCatalog;

/// The section of the smart home.
pub const HOME: &str = "home";
/// The section of the game libraries.
pub const GAMES: &str = "games";
/// The section of the projects (ADR 37).
pub const PROJECTS: &str = "projects";

/// How `asker` reads: an agent's credential as an agent, anyone else as a
/// person (ADR 25).
#[must_use]
pub fn reader_of(asker: &Asker) -> Reader {
    if asker.kind == Some(ActorKind::Agent) {
        Reader::Agent
    } else {
        Reader::Person
    }
}

impl Service {
    /// The sections, built-in and declared, as laid out (`[interface]`):
    /// who among the household sees the home and the games, and the
    /// settings' screens.
    #[must_use]
    pub fn with_sections(mut self, sections: SectionCatalog) -> Service {
        self.sections = sections;
        self
    }

    /// Whether the shared section `id` ([`HOME`], [`GAMES`]) is shown to
    /// `asker`: to nobody in particular (an open server, which its routes
    /// already admitted); to a viewer or an operator unless its declared
    /// section names its readers and leaves them out; to a member only
    /// through its declared section's audience and readers; never to a
    /// machine.
    #[must_use]
    pub fn household_shows(&self, asker: &Asker, id: &str) -> bool {
        match asker.principal() {
            None => true,
            Some(principal) if principal.role.may_read() => {
                match self
                    .sections
                    .get(id)
                    .filter(|section| section.readers.is_some())
                {
                    Some(section) => section.admits(Some(principal), reader_of(asker)),
                    None => true,
                }
            }
            Some(principal) if principal.role == Role::Member => self
                .sections
                .get(id)
                .is_some_and(|section| section.admits(Some(principal), reader_of(asker))),
            Some(_) => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Providers;
    use paapeos_core::model::Principal;
    use paapeos_core::sections::SectionDeclaration;
    use std::time::Duration;

    fn declared(extra: &str) -> SectionDeclaration {
        toml::from_str(&format!(
            "id = \"home\"\nicon = \"home\"\norder = 30\nnames = {{ en = \"Home\", es = \"Casa\", pt = \"Casa\" }}\n{extra}"
        ))
        .unwrap()
    }

    fn service(section: Option<SectionDeclaration>) -> Service {
        let sections = SectionCatalog::new(section.into_iter().collect()).unwrap();
        Service::new(Providers::default(), Vec::new(), Duration::from_secs(1))
            .with_sections(sections)
    }

    fn person(name: &str, role: Role) -> Asker {
        Asker::person(Principal {
            name: name.into(),
            role,
        })
    }

    #[test]
    fn a_member_sees_the_home_only_through_its_declared_section() {
        let ana = person("ana", Role::Member);
        // Not declared: no home for members; viewers as before.
        let none = service(None);
        assert!(!none.household_shows(&ana, HOME));
        assert!(none.household_shows(&person("vi", Role::Viewer), HOME));
        // Declared for viewers only (the default audience).
        assert!(!service(Some(declared(""))).household_shows(&ana, HOME));
        // Declared for members, every member.
        let open = service(Some(declared("audience = \"member\"")));
        assert!(open.household_shows(&ana, HOME));
        assert!(!open.household_shows(&ana, GAMES));
        // Declared for members, but only bo reads it.
        let bo_only = service(Some(declared(
            "audience = \"member\"\n[readers]\npeople = [\"bo\"]\nroles = []",
        )));
        assert!(!bo_only.household_shows(&ana, HOME));
        assert!(bo_only.household_shows(&person("bo", Role::Member), HOME));
        // Readers named narrow the viewers too.
        assert!(!bo_only.household_shows(&person("vi", Role::Viewer), HOME));
        assert!(open.household_shows(&person("vi", Role::Viewer), HOME));
        // A machine never.
        assert!(!open.household_shows(&person("m", Role::Machine), HOME));
    }
}
