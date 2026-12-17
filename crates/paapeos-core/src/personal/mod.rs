//! Personal modules: data about the owner's own life (money, body,
//! reading, news), shown by a section the owner declares (ADR 25).
//!
//! A personal module is not a [`Module`](crate::model::Module): the list of
//! modules stays closed (ADR 3). It is a [`Capability`]
//! that feeds no built-in module, read through its port by an adapter, and
//! shown by a declared section whose `shows` names it. Who may see such a
//! section is decided per section, by its audience and its [`readers`]; the sensitive ones
//! ([`Capability::sensitive`](crate::service::Capability::sensitive)) admit
//! nobody until the owner names someone.

pub mod finance;
pub mod fitness;
pub mod money;
pub mod news;
pub mod readers;
pub mod reading;

use crate::service::Capability;
use crate::Section;
use serde::{Deserialize, Serialize};

/// What one source said: its name and its data, in the state it is.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Source<T> {
    /// The service's name, as the owner gave it.
    pub name: String,
    /// What it answered.
    pub data: Section<T>,
}

/// The data of a section that shows a personal capability, as
/// `GET /api/v1/sections/{id}/data` answers it: one entry per service that
/// provides the capability.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "shows", rename_all = "snake_case")]
#[non_exhaustive]
pub enum SectionData {
    /// Accounts and balances.
    Finance {
        /// One per finance manager.
        sources: Vec<Source<finance::Finance>>,
    },
    /// Body weight and workouts.
    Fitness {
        /// One per training log.
        sources: Vec<Source<fitness::Fitness>>,
    },
    /// Titles being read, and the libraries.
    Reading {
        /// One per reading server.
        sources: Vec<Source<reading::Library>>,
    },
    /// What feed readers have not read yet.
    News {
        /// One per feed reader.
        sources: Vec<Source<news::News>>,
    },
    /// Data of a kind this build does not know, sent by a newer server.
    #[serde(other)]
    Unknown,
}

impl SectionData {
    /// The capability it carries.
    #[must_use]
    pub fn capability(&self) -> Capability {
        match self {
            SectionData::Finance { .. } => Capability::Finance,
            SectionData::Fitness { .. } => Capability::Fitness,
            SectionData::Reading { .. } => Capability::Reading,
            SectionData::News { .. } => Capability::News,
            SectionData::Unknown => Capability::Unknown,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn data_of_a_kind_this_build_does_not_know_still_reads() {
        let data: SectionData =
            serde_json::from_str(r#"{"shows": "horoscope", "sources": [{"name": "x"}]}"#).unwrap();
        assert_eq!(data, SectionData::Unknown);
        let finance = SectionData::Finance {
            sources: vec![Source {
                name: "Money".into(),
                data: Section::NotConfigured,
            }],
        };
        let json = serde_json::to_value(&finance).unwrap();
        assert_eq!(json["shows"], "finance");
        assert_eq!(
            serde_json::from_value::<SectionData>(json).unwrap(),
            finance
        );
    }
}
