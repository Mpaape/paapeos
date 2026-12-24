//! Translations. English, Spanish and Portuguese ship in the binary.
//!
//! The texts live in `locales/{en,es,pt}.toml`, flat tables of
//! `key = "text"`, embedded at build time. A test makes sure the three files
//! have exactly the same keys.

use crate::model::{Health, Module};
use crate::pool::{AttemptState, Connectivity, TaskState};
use serde::{Deserialize, Deserializer, Serialize};
use std::collections::HashMap;

/// A domain value that has a name people read, kept in `locales/`.
///
/// The domain enums carry no translation keys themselves: naming things for
/// people is presentation, so the keys are attached here.
///
/// # Examples
///
/// ```
/// use paapeos_core::model::Health;
/// use paapeos_core::presentation::i18n::{I18n, Lang, TextKey};
///
/// let i18n = I18n::load().unwrap();
/// assert_eq!(Health::Up.text_key(), "health.up");
/// assert!(i18n.has(Lang::Pt, Health::Up.text_key()));
/// ```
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
            Module::Security => "nav.security",
            Module::Networking => "nav.networking",
            Module::Infra => "nav.infra",
            Module::Pool => "nav.pool",
            Module::Storage => "nav.storage",
            Module::Monitoring => "nav.monitoring",
            Module::Ml => "nav.ml",
            Module::Vault => "nav.vault",
            Module::Services => "nav.services",
        }
    }
}

impl TextKey for TaskState {
    fn text_key(&self) -> &'static str {
        match self {
            TaskState::Queued => "pool.task.queued",
            TaskState::Reserved => "pool.task.reserved",
            TaskState::Dispatched => "pool.task.dispatched",
            TaskState::Running => "pool.task.running",
            TaskState::Uncertain => "pool.task.uncertain",
            TaskState::Cancelling => "pool.task.cancelling",
            TaskState::AttemptUncertain => "pool.task.attempt_uncertain",
            TaskState::Succeeded => "pool.task.succeeded",
            TaskState::Failed => "pool.task.failed",
            TaskState::AttemptsExhausted => "pool.task.attempts_exhausted",
            TaskState::Cancelled => "pool.task.cancelled",
            TaskState::CancelUncertain => "pool.task.cancel_uncertain",
            _ => "health.unknown",
        }
    }
}

impl TextKey for AttemptState {
    fn text_key(&self) -> &'static str {
        match self {
            AttemptState::Reserved => "pool.attempt.reserved",
            AttemptState::Dispatched => "pool.attempt.dispatched",
            AttemptState::Running => "pool.attempt.running",
            AttemptState::Uncertain => "pool.attempt.uncertain",
            AttemptState::Succeeded => "pool.attempt.succeeded",
            AttemptState::Failed => "pool.attempt.failed",
            AttemptState::Refused => "pool.attempt.refused",
            AttemptState::Fenced => "pool.attempt.fenced",
            AttemptState::Expired => "pool.attempt.expired",
            AttemptState::Cancelled => "pool.attempt.cancelled",
            AttemptState::Abandoned => "pool.attempt.abandoned",
            _ => "health.unknown",
        }
    }
}

impl TextKey for Connectivity {
    fn text_key(&self) -> &'static str {
        match self {
            Connectivity::Online => "pool.machine.online",
            Connectivity::Stale => "pool.machine.stale",
            Connectivity::Offline => "pool.machine.offline",
            _ => "health.unknown",
        }
    }
}

/// A language paapeOS speaks.
///
/// Serialized as its code (`"en"`); read from any tag whose primary subtag
/// is supported (`"pt-BR"` is [`Lang::Pt`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Lang {
    /// English, the fallback for any missing text.
    En,
    /// Spanish.
    Es,
    /// Portuguese.
    Pt,
}

impl Lang {
    /// Every supported language, English first.
    pub const ALL: [Lang; 3] = [Lang::En, Lang::Es, Lang::Pt];

    /// The two-letter ISO 639-1 code, as used in `locales/` and in the JSON API.
    #[must_use]
    pub fn code(self) -> &'static str {
        match self {
            Lang::En => "en",
            Lang::Es => "es",
            Lang::Pt => "pt",
        }
    }

    /// Reads a language tag such as `pt`, `pt-BR` or `ES_es`.
    ///
    /// Only the primary subtag counts, in any case; `None` when it is not a
    /// supported language.
    ///
    /// # Examples
    ///
    /// ```
    /// use paapeos_core::presentation::i18n::Lang;
    ///
    /// assert_eq!(Lang::parse("pt-BR"), Some(Lang::Pt));
    /// assert_eq!(Lang::parse("EN"), Some(Lang::En));
    /// assert_eq!(Lang::parse("de"), None);
    /// ```
    #[must_use]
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

/// The embedded translations could not be loaded.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum I18nError {
    /// A translation file embedded in the binary is not a flat TOML table of strings.
    #[error("locales/{}.toml: {reason}", lang.code())]
    Parse {
        /// The language whose file is wrong.
        lang: Lang,
        /// What the TOML parser said.
        reason: String,
    },
}

/// The translations of every [`Lang`], loaded once and shared.
///
/// # Examples
///
/// ```
/// use paapeos_core::presentation::i18n::{I18n, Lang};
///
/// let i18n = I18n::load().unwrap();
/// assert_eq!(i18n.t(Lang::Pt, "no.such.key"), "no.such.key");
/// assert!(!i18n.keys(Lang::En).is_empty());
/// ```
#[derive(Debug, Clone)]
pub struct I18n {
    tables: HashMap<Lang, HashMap<String, String>>,
}

impl I18n {
    /// Loads the translations embedded in the binary.
    ///
    /// # Errors
    ///
    /// [`I18nError::Parse`] when a file of `locales/` is not a flat table of
    /// strings. The files are checked by the tests, so this only happens to
    /// a build made from a broken tree.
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
    #[must_use]
    pub fn t<'a>(&'a self, lang: Lang, key: &'a str) -> &'a str {
        self.lookup(lang, key)
            .or_else(|| self.lookup(Lang::En, key))
            .unwrap_or(key)
    }

    /// The text for `count` things: `key.one` when `count` is 1, else
    /// `key.other`, with `{count}` replaced by the number.
    ///
    /// English, Spanish and Portuguese all use the singular for exactly one,
    /// so two forms are enough for every supported language.
    ///
    /// # Examples
    ///
    /// ```
    /// use paapeos_core::presentation::i18n::{I18n, Lang};
    ///
    /// let i18n = I18n::load().unwrap();
    /// assert_eq!(i18n.count(Lang::Pt, "media.items", 1), "1 título");
    /// assert_eq!(i18n.count(Lang::Pt, "media.items", 3), "3 títulos");
    /// ```
    #[must_use]
    pub fn count(&self, lang: Lang, key: &str, count: u64) -> String {
        let form = if count == 1 { "one" } else { "other" };
        let key = format!("{key}.{form}");
        self.t(lang, &key).replace("{count}", &count.to_string())
    }

    /// The name of a value a provider reports as a code (`movie`,
    /// `critical`...), translated from `prefix.value` when that key exists,
    /// otherwise the value as it came.
    ///
    /// # Examples
    ///
    /// ```
    /// use paapeos_core::presentation::i18n::{I18n, Lang};
    ///
    /// let i18n = I18n::load().unwrap();
    /// assert_eq!(i18n.known(Lang::Es, "media.library", "movie"), "Películas");
    /// assert_eq!(i18n.known(Lang::Es, "media.library", "podcasts"), "podcasts");
    /// ```
    #[must_use]
    pub fn known<'a>(&'a self, lang: Lang, prefix: &str, value: &'a str) -> &'a str {
        let key = format!("{prefix}.{}", value.trim().to_ascii_lowercase());
        match self
            .lookup(lang, &key)
            .or_else(|| self.lookup(Lang::En, &key))
        {
            Some(text) => text,
            None => value,
        }
    }

    /// Whether `lang` has its own text for `key` (no fallback).
    #[must_use]
    pub fn has(&self, lang: Lang, key: &str) -> bool {
        self.lookup(lang, key).is_some()
    }

    /// Every key `lang` has, sorted.
    #[must_use]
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

    /// The words that would call the installation a house: it is the server,
    /// the system, the network or the library. A token is letters, digits and
    /// `_`, so a configuration key such as `house_networks` is not one.
    const HOUSE_WORDS: [&str; 8] = [
        "house",
        "houses",
        "household",
        "households",
        "casa",
        "casas",
        "hogar",
        "hogares",
    ];

    /// The keys that may say one of [`HOUSE_WORDS`].
    const MAY_SAY_HOUSE: [&str; 30] = [
        // The smart home's own name, in Spanish and Portuguese.
        "capability.home",
        "home.title",
        // Locks, doors and alarms: what they open is the home itself.
        "home.read_only_sensitive",
        "home.confirm",
        "cli.confirm.home",
        // `house` is the word the command takes as a reach.
        "cli.security.bad_reach",
        // The pages before the sign-in, which are being drawn again: a key
        // leaves this list with its new sentence.
        "auth.first_time",
        "connect.certificate",
        "connect.expired",
        "connect.invitation_over",
        "connect.may_not_let_in",
        "connect.no_such_name",
        "connect.wrong_name",
        "device.enrol_get_refused",
        "device.enrol_over",
        "device.enrol_signed_in",
        "device.house_fingerprint",
        "device.invite_no_person",
        "device.role_hint.member",
        "trust.android.2",
        "trust.compare",
        "trust.compare_alone",
        "trust.compare_detail",
        "trust.go_on",
        "trust.lead",
        "trust.open",
        "trust.public",
        "trust.title",
        "trust.warned_invite",
        "trust.why",
    ];

    #[test]
    fn the_texts_speak_as_a_system_does() {
        let i18n = I18n::load().unwrap();
        let mut wrong = Vec::new();
        for lang in Lang::ALL {
            for key in i18n.keys(lang) {
                let text = i18n.t(lang, key);
                if text.trim_end().ends_with('!') {
                    wrong.push(format!("{} {key} exclaims: {text}", lang.code()));
                }
                let says_house = text
                    .split(|c: char| !c.is_alphanumeric() && c != '_')
                    .any(|word| HOUSE_WORDS.contains(&word.to_lowercase().as_str()));
                if says_house && !MAY_SAY_HOUSE.contains(&key) {
                    wrong.push(format!("{} {key} says house: {text}", lang.code()));
                }
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    #[test]
    fn every_module_and_every_state_of_the_pool_has_a_name_in_every_language() {
        use crate::pool::{AttemptState as A, Connectivity as C, TaskState as T};
        let i18n = I18n::load().unwrap();
        let tasks = [
            T::Queued,
            T::Reserved,
            T::Dispatched,
            T::Running,
            T::Uncertain,
            T::Cancelling,
            T::AttemptUncertain,
            T::Succeeded,
            T::Failed,
            T::AttemptsExhausted,
            T::Cancelled,
            T::CancelUncertain,
            T::Unknown,
        ];
        let attempts = [
            A::Reserved,
            A::Dispatched,
            A::Running,
            A::Uncertain,
            A::Succeeded,
            A::Failed,
            A::Refused,
            A::Fenced,
            A::Expired,
            A::Cancelled,
            A::Abandoned,
            A::Unknown,
        ];
        let keys = Module::ALL
            .iter()
            .map(TextKey::text_key)
            .chain(tasks.iter().map(TextKey::text_key))
            .chain(attempts.iter().map(TextKey::text_key))
            .chain(
                [C::Online, C::Stale, C::Offline, C::Unknown]
                    .iter()
                    .map(TextKey::text_key),
            );
        for key in keys {
            for lang in Lang::ALL {
                assert!(i18n.has(lang, key), "{key} in {}", lang.code());
            }
        }
        // Every known state has a name of its own.
        let named: std::collections::HashSet<&str> = tasks[..12]
            .iter()
            .map(TextKey::text_key)
            .chain(attempts[..11].iter().map(TextKey::text_key))
            .collect();
        assert_eq!(named.len(), 23);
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
