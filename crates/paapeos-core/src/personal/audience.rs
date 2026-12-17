//! Who may see a section that shows personal data.
//!
//! The rule of ADR 25: a section that shows a **sensitive** capability
//! (finance, fitness) is seen only by the people and roles its owner names,
//! nobody by default; it is never seen without signing in, and an agent
//! reads it only when the owner said so (`agents = true`) and the agent
//! acts for someone the section admits. The other personal capabilities
//! (reading, feeds) default to every signed-in reader, people and agents,
//! as the built-in modules are.

use crate::model::{Principal, Role};
use crate::sections::{check_text, SectionError, SectionRule};
use serde::{Deserialize, Serialize};

/// The most people an audience names.
pub const PEOPLE_MAX: usize = 64;

/// Who reads: a person through a page, the API or the command line, or an
/// agent through MCP or the context document.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reader {
    /// A person, or a program of theirs that is not an agent.
    Person,
    /// An AI agent, through MCP or `/api/v1/context`.
    Agent,
}

/// Who may see a section. Written in the configuration as
/// `[sections.audience]`; when the table is there it replaces the default
/// whole, so what it leaves out is not granted.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Audience {
    /// The names of the people who may see it: an API token's name, or the
    /// name a person signs in with.
    #[serde(default)]
    pub people: Vec<String>,
    /// Roles whose holders may see it: `viewer` (every signed-in reader) or
    /// `operator` (operators only).
    #[serde(default)]
    pub roles: Vec<Role>,
    /// Whether an agent acting for someone it admits may read it too.
    #[serde(default)]
    pub agents: bool,
}

impl Audience {
    /// Nobody: the default of a sensitive section.
    #[must_use]
    pub fn nobody() -> Audience {
        Audience::default()
    }

    /// Every reader, people and agents: the default of the other sections.
    #[must_use]
    pub fn everyone() -> Audience {
        Audience {
            people: Vec::new(),
            roles: vec![Role::Viewer],
            agents: true,
        }
    }

    /// Whether `who`, reading as `reader`, may see a section with this
    /// audience. `sensitive` sections are never seen by nobody in
    /// particular (an open server, no sign-in), whatever the audience says.
    ///
    /// # Examples
    ///
    /// ```
    /// use paapeos_core::model::{Principal, Role};
    /// use paapeos_core::personal::audience::{Audience, Reader};
    ///
    /// let alice = Principal { name: "alice".into(), role: Role::Viewer };
    /// let only_alice = Audience { people: vec!["alice".into()], ..Audience::nobody() };
    /// assert!(only_alice.admits(Some(&alice), Reader::Person, true));
    /// assert!(!only_alice.admits(Some(&alice), Reader::Agent, true));
    /// assert!(!Audience::nobody().admits(Some(&alice), Reader::Person, true));
    /// assert!(!Audience::everyone().admits(None, Reader::Person, true));
    /// ```
    #[must_use]
    pub fn admits(&self, who: Option<&Principal>, reader: Reader, sensitive: bool) -> bool {
        if reader == Reader::Agent && !self.agents {
            return false;
        }
        let Some(who) = who else {
            // Nobody signed in: only an open server lets anyone read, and
            // then only what every reader may see.
            return !sensitive && self.roles.contains(&Role::Viewer);
        };
        if who.role < Role::Viewer {
            return false;
        }
        self.people.iter().any(|name| *name == who.name)
            || self
                .roles
                .iter()
                .any(|role| *role >= Role::Viewer && who.role >= *role)
    }

    /// Checks what serde cannot: the names' lengths and characters, how
    /// many, and that each role is one a person holds.
    ///
    /// # Errors
    ///
    /// The first [`SectionError`], its field under `audience`.
    pub fn validate(&self) -> Result<(), SectionError> {
        if self.people.len() > PEOPLE_MAX {
            return Err(SectionError {
                field: "audience.people".into(),
                rule: SectionRule::Length {
                    min: 0,
                    max: PEOPLE_MAX,
                },
            });
        }
        for (index, name) in self.people.iter().enumerate() {
            check_text(name, 1, 120).map_err(|rule| SectionError {
                field: format!("audience.people[{index}]"),
                rule,
            })?;
        }
        for (index, role) in self.roles.iter().enumerate() {
            if !matches!(role, Role::Viewer | Role::Operator) {
                return Err(SectionError {
                    field: format!("audience.roles[{index}]"),
                    rule: SectionRule::NotAllowed,
                });
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn person(name: &str, role: Role) -> Principal {
        Principal {
            name: name.into(),
            role,
        }
    }

    #[test]
    fn the_default_of_a_sensitive_section_admits_nobody() {
        let nobody = Audience::nobody();
        for role in [Role::Viewer, Role::Operator] {
            for reader in [Reader::Person, Reader::Agent] {
                assert!(!nobody.admits(Some(&person("alice", role)), reader, true));
                assert!(!nobody.admits(Some(&person("alice", role)), reader, false));
            }
        }
        assert!(!nobody.admits(None, Reader::Person, false));
    }

    #[test]
    fn a_sensitive_section_is_never_seen_without_signing_in() {
        let open = Audience::everyone();
        assert!(!open.admits(None, Reader::Person, true));
        assert!(!open.admits(None, Reader::Agent, true));
        // A section that is not sensitive reads as every module does.
        assert!(open.admits(None, Reader::Person, false));
        assert!(open.admits(None, Reader::Agent, false));
    }

    #[test]
    fn people_and_roles_are_admitted_as_named() {
        let audience = Audience {
            people: vec!["alice".into()],
            roles: vec![Role::Operator],
            agents: false,
        };
        assert!(audience.admits(Some(&person("alice", Role::Viewer)), Reader::Person, true));
        assert!(audience.admits(Some(&person("ops", Role::Operator)), Reader::Person, true));
        assert!(!audience.admits(Some(&person("bob", Role::Viewer)), Reader::Person, true));
        // A machine of the pool, or a role this build does not know, is
        // never admitted, even by name.
        assert!(!audience.admits(Some(&person("alice", Role::Machine)), Reader::Person, true));
        assert!(!audience.admits(Some(&person("alice", Role::Unknown)), Reader::Person, true));
        // Agents only when the owner said so.
        assert!(!audience.admits(Some(&person("alice", Role::Viewer)), Reader::Agent, true));
        let with_agents = Audience {
            agents: true,
            ..audience
        };
        assert!(with_agents.admits(Some(&person("alice", Role::Viewer)), Reader::Agent, true));
        assert!(!with_agents.admits(Some(&person("bob", Role::Viewer)), Reader::Agent, true));
    }

    #[test]
    fn an_audience_is_checked() {
        let bad_role = Audience {
            roles: vec![Role::Machine],
            ..Audience::nobody()
        };
        assert_eq!(bad_role.validate().unwrap_err().field, "audience.roles[0]");
        let blank = Audience {
            people: vec!["  ".into()],
            ..Audience::nobody()
        };
        assert_eq!(blank.validate().unwrap_err().field, "audience.people[0]");
        let many = Audience {
            people: vec!["a".into(); PEOPLE_MAX + 1],
            ..Audience::nobody()
        };
        assert_eq!(many.validate().unwrap_err().field, "audience.people");
        assert!(Audience::everyone().validate().is_ok());
    }
}
