//! Translations. English, Spanish and Portuguese ship in the binary.

use serde::Serialize;
use std::collections::HashMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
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

    /// The first supported language of an `Accept-Language` header, by quality.
    pub fn from_accept_language(header: &str) -> Option<Lang> {
        let mut candidates: Vec<(f32, usize, Lang)> = header
            .split(',')
            .enumerate()
            .filter_map(|(position, part)| {
                let mut pieces = part.split(';');
                let lang = Lang::parse(pieces.next()?)?;
                let quality = pieces
                    .find_map(|p| p.trim().strip_prefix("q="))
                    .and_then(|q| q.trim().parse::<f32>().ok())
                    .unwrap_or(1.0);
                Some((quality, position, lang))
            })
            .collect();
        candidates.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
        candidates.first().map(|candidate| candidate.2)
    }

    fn source(self) -> &'static str {
        match self {
            Lang::En => include_str!("../../../locales/en.toml"),
            Lang::Es => include_str!("../../../locales/es.toml"),
            Lang::Pt => include_str!("../../../locales/pt.toml"),
        }
    }
}

#[derive(Debug, Clone)]
pub struct I18n {
    tables: HashMap<Lang, HashMap<String, String>>,
}

impl I18n {
    /// Loads the translations embedded in the binary.
    pub fn load() -> Result<I18n, String> {
        let mut tables = HashMap::new();
        for lang in Lang::ALL {
            let table: HashMap<String, String> = toml::from_str(lang.source())
                .map_err(|error| format!("locales/{}.toml: {error}", lang.code()))?;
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
    fn accept_language_honours_quality_then_order() {
        assert_eq!(
            Lang::from_accept_language("de-DE,pt-BR;q=0.8,en;q=0.9"),
            Some(Lang::En)
        );
        assert_eq!(Lang::from_accept_language("es,en"), Some(Lang::Es));
        assert_eq!(Lang::from_accept_language("de,fr"), None);
    }

    #[test]
    fn unknown_key_falls_back_to_itself() {
        let i18n = I18n::load().unwrap();
        assert_eq!(i18n.t(Lang::Pt, "does.not.exist"), "does.not.exist");
    }
}
