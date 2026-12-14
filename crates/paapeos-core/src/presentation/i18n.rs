//! Translations. English, Spanish and Portuguese ship in the binary.

use crate::model::{Health, Module};
use serde::{Deserialize, Deserializer, Serialize};
use std::collections::HashMap;

/// A domain value that has a name people read, kept in `locales/`.
///
/// The domain enums carry no translation keys themselves: naming things for
/// people is presentation, so the keys are attached here.
pub trait TextKey {
    /// The translation key of the value's name, such as `health.up`.
    fn text_key(&self) -> &'static str;
}

impl TextKey for Health {
    fn text_key(&self) -> &'static str {
        match self {
            Health::Up => "health.up",
            Health::Degraded => "health.degraded",
            Health::Down => "health.down",
            Health::Unknown => "health.unknown",
        }
    }
}

impl TextKey for Module {
    fn text_key(&self) -> &'static str {
        match self {
            Module::Overview => "nav.overview",
            Module::Apps => "nav.apps",
            Module::Media => "nav.media",
            Module::Code => "nav.code",
            Module::Agents => "nav.agents",
            Module::Network => "nav.network",
            Module::Infra => "nav.infra",
            Module::Storage => "nav.storage",
            Module::Monitoring => "nav.monitoring",
            Module::Ml => "nav.ml",
            Module::Vault => "nav.vault",
            Module::Services => "nav.services",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Lang {
    En,
    Es,
    Pt,
}

impl Lang {
    pub const ALL: [Lang; 3] = [Lang::En, Lang::Es, Lang::Pt];

    pub fn code(self) -> &'static str {
        match self {
            Lang::En => "en",
            Lang::Es => "es",
            Lang::Pt => "pt",
        }
    }

    /// Accepts a language tag such as `pt`, `pt-BR` or `ES_es`.
    pub fn parse(tag: &str) -> Option<Lang> {
        let primary = tag
            .trim()
            .split(['-', '_'])
            .next()
            .unwrap_or("")
            .to_ascii_lowercase();
        match primary.as_str() {
            "en" => Some(Lang::En),
            "es" => Some(Lang::Es),
            "pt" => Some(Lang::Pt),
            _ => None,
        }
    }

    fn source(self) -> &'static str {
        match self {
            Lang::En => include_str!("../../../../locales/en.toml"),
            Lang::Es => include_str!("../../../../locales/es.toml"),
            Lang::Pt => include_str!("../../../../locales/pt.toml"),
        }
    }
}

/// Reads a language tag such as `pt` or `pt-BR`, as [`Lang::parse`] does.
impl<'de> Deserialize<'de> for Lang {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let tag = String::deserialize(deserializer)?;
        Lang::parse(&tag)
            .ok_or_else(|| serde::de::Error::custom(format!("\"{tag}\" is not one of en, es, pt")))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum I18nError {
    /// A translation file embedded in the binary is not a flat TOML table of strings.
    #[error("locales/{}.toml: {reason}", lang.code())]
    Parse { lang: Lang, reason: String },
}

#[derive(Debug, Clone)]
pub struct I18n {
    tables: HashMap<Lang, HashMap<String, String>>,
}

impl I18n {
    /// Loads the translations embedded in the binary.
    pub fn load() -> Result<I18n, I18nError> {
        let mut tables = HashMap::new();
        for lang in Lang::ALL {
            let table: HashMap<String, String> =
                toml::from_str(lang.source()).map_err(|error| I18nError::Parse {
                    lang,
                    reason: error.to_string(),
                })?;
            tables.insert(lang, table);
        }
        Ok(I18n { tables })
    }

    /// The text for `key`, falling back to English and then to the key itself.
    pub fn t<'a>(&'a self, lang: Lang, key: &'a str) -> &'a str {
        self.lookup(lang, key)
            .or_else(|| self.lookup(Lang::En, key))
            .unwrap_or(key)
    }

    pub fn has(&self, lang: Lang, key: &str) -> bool {
        self.lookup(lang, key).is_some()
    }

    pub fn keys(&self, lang: Lang) -> Vec<&str> {
        let mut keys: Vec<&str> = self
            .tables
            .get(&lang)
            .map(|table| table.keys().map(String::as_str).collect())
            .unwrap_or_default();
        keys.sort_unstable();
        keys
    }

    fn lookup(&self, lang: Lang, key: &str) -> Option<&str> {
        self.tables
            .get(&lang)
            .and_then(|table| table.get(key))
            .map(String::as_str)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_language_has_exactly_the_same_keys() {
        let i18n = I18n::load().expect("locales parse");
        let english = i18n.keys(Lang::En);
        assert!(!english.is_empty());
        for lang in [Lang::Es, Lang::Pt] {
            assert_eq!(english, i18n.keys(lang), "keys differ in {}", lang.code());
        }
    }

    #[test]
    fn no_translation_is_empty() {
        let i18n = I18n::load().unwrap();
        for lang in Lang::ALL {
            for key in i18n.keys(lang) {
                assert!(
                    !i18n.t(lang, key).trim().is_empty(),
                    "{key} in {}",
                    lang.code()
                );
            }
        }
    }

    #[test]
    fn parses_regional_tags() {
        assert_eq!(Lang::parse("pt-BR"), Some(Lang::Pt));
        assert_eq!(Lang::parse("es_ES"), Some(Lang::Es));
        assert_eq!(Lang::parse("EN"), Some(Lang::En));
        assert_eq!(Lang::parse("de"), None);
    }

    #[test]
    fn unknown_key_falls_back_to_itself() {
        let i18n = I18n::load().unwrap();
        assert_eq!(i18n.t(Lang::Pt, "does.not.exist"), "does.not.exist");
    }
}
