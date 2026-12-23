//! Which subtitles a film or an episode has, and asking for one.

use serde::{Deserialize, Serialize};

/// A film, or one episode of a series.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum WorkKind {
    /// A film.
    Film,
    /// An episode of a series.
    Episode,
}

/// What somebody wants to watch, by the ids the catalogues share.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct Work {
    /// Film or episode.
    pub kind: WorkKind,
    /// TMDB id of the film, or of the episode's series.
    #[serde(default)]
    pub tmdb: Option<u64>,
    /// TVDB id of the film, or of the episode's series.
    #[serde(default)]
    pub tvdb: Option<u64>,
    /// `IMDb` id (`tt0133093`) of the film, or of the episode's series.
    #[serde(default)]
    pub imdb: Option<String>,
    /// Season of an episode; 0 holds the specials.
    #[serde(default)]
    pub season: Option<u32>,
    /// Number of an episode in its season.
    #[serde(default)]
    pub episode: Option<u32>,
}

impl Work {
    /// Whether this names one work: at least one id, every id well formed,
    /// and for an episode its season and number.
    ///
    /// # Examples
    ///
    /// ```
    /// use paapeos_core::media_subtitles::{Work, WorkKind};
    ///
    /// let mut work = Work {
    ///     kind: WorkKind::Episode,
    ///     tmdb: None,
    ///     tvdb: Some(12345),
    ///     imdb: None,
    ///     season: Some(2),
    ///     episode: None,
    /// };
    /// assert!(!work.is_valid());
    /// work.episode = Some(3);
    /// assert!(work.is_valid());
    /// ```
    #[must_use]
    pub fn is_valid(&self) -> bool {
        let named = self.tmdb.is_some() || self.tvdb.is_some() || self.imdb.is_some();
        let formed = self.tmdb != Some(0)
            && self.tvdb != Some(0)
            && self.imdb.as_deref().is_none_or(|id| {
                id.strip_prefix("tt").is_some_and(|digits| {
                    (1..=12).contains(&digits.len()) && digits.bytes().all(|b| b.is_ascii_digit())
                })
            });
        let placed = self.kind == WorkKind::Film
            || (self.season.is_some() && self.episode.is_some_and(|number| number > 0));
        named && formed && placed
    }

    /// Whether `other` is the same work: an id in common, and for an episode
    /// the same season and number. One caller may know more ids than another.
    #[must_use]
    pub fn is_same(&self, other: &Work) -> bool {
        fn shared<T: PartialEq>(a: Option<&T>, b: Option<&T>) -> bool {
            a.is_some() && a == b
        }
        let place = |work: &Work| (work.season, work.episode);
        self.kind == other.kind
            && (self.kind == WorkKind::Film || place(self) == place(other))
            && (shared(self.tmdb.as_ref(), other.tmdb.as_ref())
                || shared(self.tvdb.as_ref(), other.tvdb.as_ref())
                || shared(self.imdb.as_ref(), other.imdb.as_ref()))
    }
}

/// The language of a subtitle.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct Language {
    /// Two letters, as the subtitle manager writes them.
    pub code: String,
    /// Name to show.
    pub name: String,
    /// Only what is spoken in another language is subtitled.
    pub forced: bool,
    /// Written for people who do not hear well.
    pub hi: bool,
}

/// The subtitles of one work, as a subtitle manager knows them.
#[derive(Clone, Debug, Default, Serialize, PartialEq, Eq)]
pub struct Subtitled {
    /// Whether the manager has the work at all.
    pub known: bool,
    /// Subtitles that are there.
    pub has: Vec<Language>,
    /// Subtitles the manager wants for this work and does not have.
    pub missing: Vec<Language>,
}

/// How far a subtitle that was asked for is.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Asked {
    /// The manager is searching.
    Searching,
    /// It is there now.
    Found,
    /// The search ended without one.
    NotFound,
    /// The search did not end as it should.
    Failed,
}

/// A subtitle somebody asked for not long ago.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct Ask {
    /// The language's code, as it was asked for.
    pub code: String,
    /// How far it is.
    pub state: Asked,
}

/// What one subtitle manager says of a work.
#[derive(Debug, Clone, Serialize)]
pub struct Source {
    /// Service identifier.
    pub id: String,
    /// Configured name.
    pub name: String,
    /// What the manager has and misses.
    #[serde(flatten)]
    pub subtitled: Subtitled,
    /// What was asked for in the last hour, newest first.
    pub asks: Vec<Ask>,
    /// Whether the caller may ask this manager for a subtitle.
    pub can_ask: bool,
    /// A failure limited to this source.
    pub error: Option<String>,
}

/// The subtitles of a work, from every subtitle manager.
#[derive(Debug, Serialize)]
pub struct Listing {
    /// Configured subtitle managers.
    pub sources: Vec<Source>,
}

/// A subtitle to ask for, confirmed by the caller.
#[derive(Clone, Debug, Deserialize)]
pub struct Selection {
    /// The film or the episode.
    #[serde(flatten)]
    pub work: Work,
    /// Two or three letters.
    pub language: String,
    /// Explicit confirmation of the request.
    #[serde(default)]
    pub confirm: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn work(json: serde_json::Value) -> Work {
        serde_json::from_value(json).unwrap()
    }

    #[test]
    fn a_work_needs_an_id_and_an_episode_its_place() {
        use serde_json::json;
        for (value, valid) in [
            (json!({"kind": "film", "tmdb": 603}), true),
            (json!({"kind": "film", "imdb": "tt0133093"}), true),
            (json!({"kind": "film"}), false),
            (json!({"kind": "film", "tmdb": 0}), false),
            (json!({"kind": "film", "imdb": "0133093"}), false),
            (json!({"kind": "film", "imdb": "tt1 x"}), false),
            (json!({"kind": "episode", "tvdb": 1}), false),
            (json!({"kind": "episode", "tvdb": 1, "season": 1}), false),
            (
                json!({"kind": "episode", "tvdb": 1, "season": 1, "episode": 0}),
                false,
            ),
            (
                json!({"kind": "episode", "tvdb": 1, "season": 0, "episode": 1}),
                true,
            ),
            (json!({"kind": "episode", "season": 0, "episode": 1}), false),
        ] {
            assert_eq!(work(value.clone()).is_valid(), valid, "{value}");
        }
    }

    #[test]
    fn a_work_is_the_same_by_any_id_it_shares() {
        use serde_json::json;
        let film = work(json!({"kind": "film", "tmdb": 603, "imdb": "tt0133093"}));
        assert!(film.is_same(&work(json!({"kind": "film", "imdb": "tt0133093"}))));
        assert!(!film.is_same(&work(json!({"kind": "film", "tvdb": 603}))));
        let third = work(json!({"kind": "episode", "tvdb": 1, "season": 2, "episode": 3}));
        let fourth = work(json!({"kind": "episode", "tvdb": 1, "season": 2, "episode": 4}));
        assert!(third.is_same(&third));
        assert!(!third.is_same(&fourth));
    }
}
