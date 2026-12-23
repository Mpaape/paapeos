//! A request followed to its end: what the request managers say was asked,
//! joined with what the media managers' queues are fetching, and what opens a
//! title once it is in the library.

use crate::Service;
use futures::future::join_all;
use futures::stream::{self, StreamExt};
use paapeos_core::media_requests::{
    Fetching, Followed, Following, Kind, Open, Progress, Reason, Tracked, Unanswered, Wanted,
};
use paapeos_core::model::Principal;
use paapeos_core::ports::{MediaProvider, ProviderError, ProviderResult};
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// Requests answered, the newest.
const NEWEST: usize = 50;
/// What `errors` says of a request manager that did not answer.
pub(crate) const UNREAD_REQUESTS: &str = "requests unavailable";
/// The longest sentence of a manager that is passed on, in characters.
const DETAIL: usize = 200;
/// How long what opens a title is remembered, and for how many titles.
const OPEN_TTL: Duration = Duration::from_secs(600);
const OPEN_KEPT: usize = 100;
/// Titles looked up in the catalogues at once.
const OPEN_AT_ONCE: usize = 8;

/// A catalogue source and a title's TMDB and TVDB ids.
type Key = (String, Option<u64>, Option<u64>);

/// What the catalogues answered of late. Shared by every view of the service:
/// a view asks only about the sources it holds.
#[derive(Default)]
pub(crate) struct Opens(Mutex<HashMap<Key, (Instant, Option<String>)>>);

impl Opens {
    fn get(&self, key: &Key) -> Option<Option<String>> {
        let kept = self.0.lock().ok()?;
        let (at, item) = kept.get(key)?;
        (at.elapsed() < OPEN_TTL).then(|| item.clone())
    }

    fn keep(&self, key: Key, item: Option<String>) {
        let Ok(mut kept) = self.0.lock() else { return };
        kept.retain(|_, (at, _)| at.elapsed() < OPEN_TTL);
        if kept.len() >= OPEN_KEPT && !kept.contains_key(&key) {
            let oldest = kept
                .iter()
                .min_by_key(|(_, (at, _))| *at)
                .map(|(key, _)| key.clone());
            if let Some(oldest) = oldest {
                kept.remove(&oldest);
            }
        }
        kept.insert(key, (Instant::now(), item));
    }
}

/// The kind of problem a manager's sentence speaks of. A queue says little
/// else than the sentence, and most of what is not the download client's
/// fault is the import's.
fn reason_of(sentence: &str) -> Reason {
    let sentence = sentence.to_lowercase();
    let says = |words: &[&str]| words.iter().any(|word| sentence.contains(word));
    if says(&["stalled"]) {
        Reason::Stalled
    } else if says(&["no release", "no results"]) {
        Reason::NoRelease
    } else if matches!(sentence.as_str(), "warning" | "error" | "failed")
        || says(&[
            "download client",
            "downloadclient",
            "is reporting",
            "unable to connect",
            "unable to communicate",
            "download failed",
            "failed to download",
            "unpack",
            "repair",
        ])
    {
        Reason::ClientError
    } else {
        Reason::ImportBlocked
    }
}

/// Whether a word of a sentence is an address or a path.
fn is_private(word: &str) -> bool {
    let word = word.trim_matches(|c: char| "\"'()[]{}<>,;.!?:".contains(c));
    let drive =
        matches!(word.as_bytes(), [letter, b':', b'\\' | b'/', ..] if letter.is_ascii_alphabetic());
    let host_and_port = word.rsplit_once(':').is_some_and(|(host, port)| {
        (host.contains('.') || host == "localhost")
            && !port.is_empty()
            && port.split('/').next().is_some_and(|port| {
                !port.is_empty() && port.bytes().all(|byte| byte.is_ascii_digit())
            })
    });
    let ipv4 = word
        .split(['/', ':', '='])
        .any(|part| part.parse::<std::net::Ipv4Addr>().is_ok());
    drive
        || host_and_port
        || ipv4
        || word.contains("://")
        || word.contains("::")
        || word.contains('\\')
        || word.starts_with('/')
        || word.starts_with("~/")
        || word.matches('/').count() > 1
}

/// The sentence as far as its first address or path, at most [`DETAIL`]
/// characters. Cutting there, not only the word, leaves nothing of a path with
/// spaces in it.
fn without_private(sentence: &str) -> Option<String> {
    let mut words: Vec<&str> = Vec::new();
    let mut cut = false;
    for word in sentence.split_whitespace() {
        if is_private(word) {
            cut = true;
            break;
        }
        words.push(word);
    }
    // What led to the address says nothing without it.
    while cut
        && words
            .last()
            .is_some_and(|word| matches!(*word, "in" | "at" | "to" | "from" | "on" | "of" | ":"))
    {
        words.pop();
    }
    let text = words.join(" ");
    let text = text.trim_end_matches([':', ',', '(', '[', '-']).trim();
    (!text.is_empty()).then(|| text.chars().take(DETAIL).collect())
}

/// A title to look for in the catalogues.
pub(crate) struct Looked<'a> {
    /// Film or series.
    pub(crate) kind: Kind,
    /// Its name, which only narrows the search.
    pub(crate) title: &'a str,
    /// Identifier on TMDB.
    pub(crate) tmdb: Option<u64>,
    /// Identifier on TVDB.
    pub(crate) tvdb: Option<u64>,
}

/// Each request with where it is now. An approved film takes the queue entry
/// with its TMDB id, a series the one with its TVDB id: it is downloading or
/// stuck with one, and being searched for without, which
/// [`only_what_was_read`] then holds against the queues that answered.
fn join(tracked: Vec<(String, Tracked)>, fetching: &[Fetching]) -> Vec<Followed> {
    tracked
        .into_iter()
        .map(|(source, one)| {
            let picture = one.tmdb.filter(|_| one.poster).map(|id| {
                let kind = one.kind;
                Wanted { kind, id }.address(&source)
            });
            let mut followed = Followed {
                id: format!("{source}/{}", one.id),
                source,
                kind: one.kind,
                title: one.title,
                year: one.year,
                state: one.state,
                percent: None,
                eta_secs: None,
                reason: (one.state == Progress::Declined).then_some(Reason::Declined),
                detail: None,
                asked_by: one.asked_by,
                asked_at: one.asked_at,
                tmdb: one.tmdb,
                tvdb: one.tvdb,
                open: None,
                picture,
                seasons: one.seasons,
                date: one.date,
                subtitle: None,
                can_cancel: false,
            };
            // Without the id a queue goes by, nothing says how far it is.
            let known = match one.kind {
                Kind::Movie => one.tmdb.is_some(),
                Kind::Tv => one.tvdb.is_some(),
            };
            if one.state != Progress::Approved || !known {
                return followed;
            }
            let same = |entry: &&Fetching| match one.kind {
                Kind::Movie => entry.tmdb == one.tmdb && entry.tvdb.is_none(),
                Kind::Tv => entry.tvdb == one.tvdb,
            };
            // With two managers of one kind, the one that moves speaks.
            let entry = fetching
                .iter()
                .filter(same)
                .min_by_key(|entry| entry.stuck.is_some());
            match entry {
                None => followed.state = Progress::Searching,
                Some(entry) => {
                    followed.percent = entry.percent;
                    if let Some(sentence) = &entry.stuck {
                        followed.state = Progress::Stuck;
                        followed.reason = Some(reason_of(sentence));
                        followed.detail = without_private(sentence);
                    } else {
                        followed.state = Progress::Downloading;
                        followed.eta_secs = entry.eta_secs;
                    }
                }
            }
            followed
        })
        .collect()
}

/// The kinds the queues that answered follow, and those of the ones that did
/// not.
#[derive(Default)]
struct Read {
    answered: Vec<Kind>,
    silent: Vec<Kind>,
}

/// "Searching" is only true of a title when every queue that follows its kind
/// was read, and there is one. Otherwise it is approved, and no more is known.
fn only_what_was_read(items: &mut [Followed], read: &Read) {
    for item in items {
        if item.state != Progress::Searching {
            continue;
        }
        if read.silent.contains(&item.kind) {
            item.state = Progress::Approved;
            item.reason = Some(Reason::ManagerUnreachable);
        } else if !read.answered.contains(&item.kind) {
            item.state = Progress::Approved;
        }
    }
}

impl Service {
    /// The newest requests of every request manager, each followed to where
    /// it is now. A source that does not answer is named in `errors` and the
    /// rest still answers. Only a verified, live device session may be passed
    /// as device.
    ///
    /// # Errors
    ///
    /// Only who signed in may read them, a member in their view.
    pub async fn media_requests_followed(
        &self,
        who: &Principal,
        device: Option<&str>,
    ) -> ProviderResult<Following> {
        if !self.browses_media(who.role) {
            return Err(ProviderError::Unauthorized("sign in first".into()));
        }
        let (mut items, errors) = self.follow().await;
        // Newest first: the managers write their times alike, in UTC.
        items.sort_by(|a, b| b.asked_at.cmp(&a.asked_at));
        items.truncate(NEWEST);
        self.find_opens(&mut items).await;
        self.add_what_is_ours(who, &mut items).await;

        Ok(Following {
            can_request: self.can_request(who, device),
            items,
            errors,
        })
    }

    /// Every request the managers list, each with where it is now and nothing
    /// that opens it yet, and the sources that did not answer.
    pub(crate) async fn follow(&self) -> (Vec<Followed>, Vec<Unanswered>) {
        let asked = join_all(self.providers.requests.iter().filter_map(|source| {
            let id = source.request_id()?.to_owned();
            Some(async move {
                let answer = tokio::time::timeout(self.limit, source.tracked()).await;
                (id, answer)
            })
        }));
        let queues = join_all(self.providers.downloads.iter().map(|source| async move {
            let answer = tokio::time::timeout(self.limit, source.fetching()).await;
            (source.source.clone(), source.follows(), answer)
        }));
        let (asked, queues) = futures::join!(asked, queues);

        let mut errors = Vec::new();
        let mut tracked = Vec::new();
        for (source, answer) in asked {
            match answer {
                Ok(Ok(found)) => {
                    self.wanted.asked(&source, &found);
                    tracked.extend(found.into_iter().map(|one| (source.clone(), one)));
                }
                _ => errors.push(Unanswered {
                    source,
                    error: UNREAD_REQUESTS.into(),
                }),
            }
        }
        let mut fetching = Vec::new();
        let mut read = Read::default();
        for (source, follows, answer) in queues {
            match answer {
                Ok(Ok(found)) => {
                    read.answered.extend(follows);
                    fetching.extend(found);
                }
                _ => {
                    read.silent.extend(follows);
                    errors.push(Unanswered {
                        source,
                        error: "queue unavailable".into(),
                    });
                }
            }
        }

        let mut items = join(tracked, &fetching);
        only_what_was_read(&mut items, &read);
        (items, errors)
    }

    /// Gives each title that is in the library, or part of it, what opens it.
    pub(crate) async fn find_opens(&self, items: &mut [Followed]) {
        let (at, looked): (Vec<usize>, Vec<Looked<'_>>) = items
            .iter()
            .enumerate()
            .filter(|(_, item)| matches!(item.state, Progress::Available | Progress::Partial))
            .map(|(index, item)| {
                let looked = Looked {
                    kind: item.kind,
                    title: &item.title,
                    tmdb: item.tmdb,
                    tvdb: item.tvdb,
                };
                (index, looked)
            })
            .unzip();
        let opens = self.opens_of(&looked).await;
        for (index, open) in at.into_iter().zip(opens) {
            items[index].open = open;
        }
    }

    /// What opens each title looked for, in the order given: the item of the
    /// first catalogue that has it. All of them share one time limit; what is
    /// not answered by then has nothing to open this time.
    pub(crate) async fn opens_of(&self, looked: &[Looked<'_>]) -> Vec<Option<Open>> {
        let catalogues: Vec<(&str, &dyn MediaProvider)> = self
            .providers
            .media
            .iter()
            .filter_map(|source| Some((source.catalog_id()?, source.provider.as_ref())))
            .collect();
        let deadline = tokio::time::Instant::now() + self.limit;
        let wanted = looked.iter().enumerate().filter_map(|(index, one)| {
            // A series is known by TVDB, a film by TMDB: each kind has its
            // own numbers there, so only the right one is asked for.
            let (tmdb, tvdb) = match one.kind {
                Kind::Movie => (one.tmdb, None),
                Kind::Tv => (None, one.tvdb),
            };
            (tmdb.or(tvdb).is_some()).then(|| (index, one.title.to_owned(), tmdb, tvdb))
        });
        let found: Vec<(usize, Option<Open>)> = stream::iter(wanted.collect::<Vec<_>>())
            .map(|(index, title, tmdb, tvdb)| {
                let catalogues = &catalogues;
                async move {
                    for (source, catalogue) in catalogues {
                        let key = ((*source).to_owned(), tmdb, tvdb);
                        let item = if let Some(item) = self.opens.get(&key) {
                            item
                        } else {
                            let asked = catalogue.catalog_find(&title, tmdb, tvdb);
                            let Ok(Ok(item)) = tokio::time::timeout_at(deadline, asked).await
                            else {
                                continue;
                            };
                            self.opens.keep(key, item.clone());
                            item
                        };
                        if let Some(item) = item {
                            let source = (*source).to_owned();
                            return (index, Some(Open { source, item }));
                        }
                    }
                    (index, None)
                }
            })
            .buffer_unordered(OPEN_AT_ONCE)
            .collect()
            .await;
        let mut opens = vec![None; looked.len()];
        for (index, open) in found {
            opens[index] = open;
        }
        opens
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use paapeos_core::async_trait;
    use paapeos_core::model::{Downloads, Library, Playback, Requests, Role};
    use paapeos_core::ports::{DownloadProvider, Providers, RequestProvider, Sourced};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    fn asked(id: &str, kind: Kind, state: Progress, day: u8) -> Tracked {
        Tracked {
            id: id.into(),
            kind,
            title: "A Title".into(),
            year: "2025".into(),
            tmdb: Some(603),
            tvdb: (kind == Kind::Tv).then_some(377_543),
            state,
            asked_by: Some("ana".into()),
            asked_at: Some(format!("2026-12-{day:02}T18:00:00.000Z")),
            poster: false,
            seasons: Vec::new(),
            date: None,
        }
    }

    fn film(percent: Option<u8>, stuck: Option<&str>) -> Fetching {
        Fetching {
            tmdb: Some(603),
            percent,
            eta_secs: Some(1260),
            stuck: stuck.map(str::to_owned),
            ..Fetching::default()
        }
    }

    fn one(state: Progress, kind: Kind, fetching: &[Fetching]) -> Followed {
        let tracked = vec![("asks".to_owned(), asked("42", kind, state, 1))];
        join(tracked, fetching).remove(0)
    }

    #[test]
    fn an_approved_request_is_where_its_queue_entry_says() {
        let found = one(Progress::Approved, Kind::Movie, &[]);
        assert_eq!(found.state, Progress::Searching);
        assert_eq!(found.id, "asks/42");

        let found = one(Progress::Approved, Kind::Movie, &[film(Some(37), None)]);
        assert_eq!(found.state, Progress::Downloading);
        assert_eq!((found.percent, found.eta_secs), (Some(37), Some(1260)));
        assert_eq!((found.reason, found.detail), (None, None));

        let stalled = film(
            Some(20),
            Some("The download is stalled with no connections"),
        );
        let found = one(
            Progress::Approved,
            Kind::Movie,
            std::slice::from_ref(&stalled),
        );
        assert_eq!(found.state, Progress::Stuck);
        assert_eq!(found.reason, Some(Reason::Stalled));
        assert_eq!((found.percent, found.eta_secs), (Some(20), None));
        assert_eq!(
            found.detail.as_deref(),
            Some("The download is stalled with no connections")
        );

        // With two managers, the one that moves speaks.
        let both = [stalled, film(Some(80), None)];
        let found = one(Progress::Approved, Kind::Movie, &both);
        assert_eq!(
            (found.state, found.percent),
            (Progress::Downloading, Some(80))
        );
    }

    #[test]
    fn a_film_joins_by_tmdb_and_a_series_by_tvdb() {
        let series = Fetching {
            tvdb: Some(377_543),
            percent: Some(5),
            ..Fetching::default()
        };
        // The series has the film's TMDB number: each kind has its own.
        let found = one(Progress::Approved, Kind::Tv, &[film(Some(37), None)]);
        assert_eq!(found.state, Progress::Searching);
        let found = one(Progress::Approved, Kind::Tv, std::slice::from_ref(&series));
        assert_eq!(
            (found.state, found.percent),
            (Progress::Downloading, Some(5))
        );
        let found = one(
            Progress::Approved,
            Kind::Movie,
            std::slice::from_ref(&series),
        );
        assert_eq!(found.state, Progress::Searching);
        // A series without its TVDB id could be in the queue unseen.
        let unnumbered = Tracked {
            tvdb: None,
            ..asked("42", Kind::Tv, Progress::Approved, 1)
        };
        let found = join(vec![("asks".to_owned(), unnumbered)], &[series]).remove(0);
        assert_eq!((found.state, found.percent), (Progress::Approved, None));
    }

    #[test]
    fn only_an_approved_request_is_looked_for_in_the_queues() {
        for state in [
            Progress::Asked,
            Progress::Partial,
            Progress::Available,
            Progress::Failed,
        ] {
            let found = one(state, Kind::Movie, &[film(Some(37), None)]);
            assert_eq!(
                (found.state, found.percent, found.reason),
                (state, None, None)
            );
        }
        let found = one(Progress::Declined, Kind::Movie, &[]);
        assert_eq!(found.reason, Some(Reason::Declined));
    }

    #[test]
    fn a_sentence_has_a_kind_and_keeps_no_address_or_path() {
        for (sentence, reason) in [
            (
                "The download is stalled with no connections",
                Reason::Stalled,
            ),
            ("qBittorrent is reporting an error", Reason::ClientError),
            ("downloadClientUnavailable", Reason::ClientError),
            ("warning", Reason::ClientError),
            (
                "No files found are eligible for import",
                Reason::ImportBlocked,
            ),
            ("importBlocked", Reason::ImportBlocked),
            (
                "Not an upgrade for existing movie file",
                Reason::ImportBlocked,
            ),
            ("No results for this title", Reason::NoRelease),
        ] {
            assert_eq!(reason_of(sentence), reason, "{sentence}");
        }
        for (sentence, kept) in [
            (
                "No files found are eligible for import in /downloads/A Film (2025)/x.mkv",
                Some("No files found are eligible for import"),
            ),
            (
                "Unable to connect to 192.0.2.1:8080 (refused)",
                Some("Unable to connect"),
            ),
            (
                "Failed: http://client.example.org/api?apikey=x",
                Some("Failed"),
            ),
            ("Path C:\\Users\\Some Body is not valid", Some("Path")),
            ("Host client.example.org:9091 refused", Some("Host")),
            ("/downloads/x does not exist", None),
            (
                "Not a sample and/or extra",
                Some("Not a sample and/or extra"),
            ),
        ] {
            assert_eq!(without_private(sentence).as_deref(), kept, "{sentence}");
        }
        let long = "word ".repeat(100);
        assert_eq!(without_private(&long).unwrap().chars().count(), DETAIL);
    }

    /// A request manager that says what the test sets, or does not answer.
    struct Asks(Mutex<Option<Vec<Tracked>>>, &'static str);

    #[async_trait]
    impl RequestProvider for Asks {
        fn name(&self) -> String {
            "Requests".into()
        }
        fn request_id(&self) -> Option<&str> {
            Some(self.1)
        }
        async fn requests(&self) -> ProviderResult<Requests> {
            unreachable!()
        }
        async fn tracked(&self) -> ProviderResult<Vec<Tracked>> {
            self.0
                .lock()
                .unwrap()
                .clone()
                .ok_or_else(|| ProviderError::Unreachable("no route".into()))
        }
    }

    /// What a manager's queue holds, if it answers, and the kinds it follows.
    struct Queue(Mutex<Option<Vec<Fetching>>>, &'static [Kind]);

    fn films_queue(fetching: Option<Vec<Fetching>>) -> Arc<Queue> {
        Arc::new(Queue(Mutex::new(fetching), &[Kind::Movie]))
    }

    #[async_trait]
    impl DownloadProvider for Queue {
        fn name(&self) -> String {
            "Queue".into()
        }
        async fn downloads(&self) -> ProviderResult<Downloads> {
            unreachable!()
        }
        async fn fetching(&self) -> ProviderResult<Vec<Fetching>> {
            self.0
                .lock()
                .unwrap()
                .clone()
                .ok_or_else(|| ProviderError::Unreachable("no route".into()))
        }
        fn follows(&self) -> &'static [Kind] {
            self.1
        }
    }

    /// A catalogue that holds the film with TMDB id 603, and counts.
    #[derive(Default)]
    struct Films(AtomicUsize);

    #[async_trait]
    impl MediaProvider for Films {
        fn name(&self) -> String {
            "Films".into()
        }
        async fn libraries(&self) -> ProviderResult<Vec<Library>> {
            unreachable!()
        }
        async fn playing(&self) -> ProviderResult<Vec<Playback>> {
            unreachable!()
        }
        fn catalog_id(&self) -> Option<&str> {
            Some("films")
        }
        async fn catalog_find(
            &self,
            _title: &str,
            tmdb: Option<u64>,
            tvdb: Option<u64>,
        ) -> ProviderResult<Option<String>> {
            self.0.fetch_add(1, Ordering::SeqCst);
            Ok((tmdb == Some(603) && tvdb.is_none()).then(|| "123".to_owned()))
        }
    }

    fn who(role: Role) -> Principal {
        Principal {
            name: "phone".into(),
            role,
        }
    }

    fn lab(asks: &Arc<Asks>, queue: &Arc<Queue>, films: &Arc<Films>) -> Service {
        let providers = Providers {
            requests: vec![Sourced::new("asks", asks.clone())],
            downloads: vec![Sourced::new("films-manager", queue.clone())],
            media: vec![Sourced::new("films", films.clone())],
            ..Providers::default()
        };
        Service::new(providers, Vec::new(), Duration::from_millis(200))
    }

    async fn followed(service: &Service) -> Following {
        service
            .media_requests_followed(&who(Role::Viewer), None)
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn a_film_is_followed_from_asked_to_what_opens_it() {
        let asks = Arc::new(Asks(Mutex::new(None), "asks"));
        let queue = films_queue(Some(Vec::new()));
        let films = Arc::new(Films::default());
        let service = lab(&asks, &queue, &films);
        let set = |state, fetching: Vec<Fetching>| {
            *asks.0.lock().unwrap() = Some(vec![asked("42", Kind::Movie, state, 1)]);
            *queue.0.lock().unwrap() = Some(fetching);
        };

        set(Progress::Asked, Vec::new());
        assert_eq!(followed(&service).await.items[0].state, Progress::Asked);
        set(Progress::Approved, Vec::new());
        assert_eq!(followed(&service).await.items[0].state, Progress::Searching);
        set(Progress::Approved, vec![film(Some(37), None)]);
        let found = followed(&service).await.items.remove(0);
        assert_eq!(found.state, Progress::Downloading);
        assert_eq!((found.percent, found.eta_secs), (Some(37), Some(1260)));
        assert_eq!(found.open, None);
        assert_eq!(films.0.load(Ordering::SeqCst), 0, "nothing to open yet");

        set(Progress::Available, Vec::new());
        let found = followed(&service).await;
        assert!(found.errors.is_empty() && !found.can_request);
        assert_eq!(
            found.items[0].open,
            Some(Open {
                source: "films".into(),
                item: "123".into()
            })
        );
        assert!(followed(&service).await.items[0].open.is_some());
        assert_eq!(films.0.load(Ordering::SeqCst), 1, "remembered");
    }

    #[tokio::test]
    async fn a_source_that_does_not_answer_leaves_the_others_and_its_name() {
        let asks = Arc::new(Asks(
            Mutex::new(Some(vec![asked("1", Kind::Movie, Progress::Approved, 1)])),
            "asks",
        ));
        let other = Arc::new(Asks(Mutex::new(None), "other"));
        let queue = films_queue(None);
        let providers = Providers {
            requests: vec![
                Sourced::new("asks", asks.clone()),
                Sourced::new("other", other),
            ],
            downloads: vec![Sourced::new("films-manager", queue)],
            ..Providers::default()
        };
        let service = Service::new(providers, Vec::new(), Duration::from_millis(200));
        let found = followed(&service).await;
        assert_eq!(found.items.len(), 1);
        // Without the queue nothing says whether it is being searched for.
        assert_eq!(found.items[0].state, Progress::Approved);
        assert_eq!(found.items[0].reason, Some(Reason::ManagerUnreachable));
        let names: Vec<_> = found.errors.iter().map(|e| e.source.as_str()).collect();
        assert_eq!(names, ["other", "films-manager"]);
    }

    #[tokio::test]
    async fn with_no_queue_at_all_an_approved_request_stays_approved() {
        let asks = Arc::new(Asks(
            Mutex::new(Some(vec![asked("1", Kind::Movie, Progress::Approved, 1)])),
            "asks",
        ));
        let providers = Providers {
            requests: vec![Sourced::new("asks", asks)],
            ..Providers::default()
        };
        let service = Service::new(providers, Vec::new(), Duration::from_millis(200));
        let found = followed(&service).await;
        assert_eq!(
            (found.items[0].state, found.items[0].reason),
            (Progress::Approved, None)
        );
    }

    /// The state and the reason of an approved film and of an approved series,
    /// with these queues, and how many sources did not answer.
    async fn approved_with(queues: &[Arc<Queue>]) -> ([(Progress, Option<Reason>); 2], usize) {
        let asks = Arc::new(Asks(
            Mutex::new(Some(vec![
                asked("1", Kind::Movie, Progress::Approved, 2),
                asked("2", Kind::Tv, Progress::Approved, 1),
            ])),
            "asks",
        ));
        let providers = Providers {
            requests: vec![Sourced::new("asks", asks)],
            downloads: queues
                .iter()
                .map(|queue| Sourced::new("queue", queue.clone() as Arc<dyn DownloadProvider>))
                .collect(),
            ..Providers::default()
        };
        let service = Service::new(providers, Vec::new(), Duration::from_millis(200));
        let found = followed(&service).await;
        let said = |at: usize| (found.items[at].state, found.items[at].reason);
        ([said(0), said(1)], found.errors.len())
    }

    #[tokio::test]
    async fn searching_is_said_only_by_who_follows_that_kind() {
        const APPROVED: (Progress, Option<Reason>) = (Progress::Approved, None);
        const SEARCHING: (Progress, Option<Reason>) = (Progress::Searching, None);
        const UNKNOWN: (Progress, Option<Reason>) =
            (Progress::Approved, Some(Reason::ManagerUnreachable));
        let queue = |answers: bool, follows: &'static [Kind]| {
            Arc::new(Queue(Mutex::new(answers.then(Vec::new)), follows))
        };
        // A download client knows no titles, whether it answers or not.
        let client = queue(true, &[]);
        assert_eq!(approved_with(&[client]).await, ([APPROVED, APPROVED], 0));
        let silent = queue(false, &[]);
        assert_eq!(
            approved_with(std::slice::from_ref(&silent)).await,
            ([APPROVED, APPROVED], 1)
        );
        // The manager of series knows no films.
        let series = queue(true, &[Kind::Tv]);
        assert_eq!(
            approved_with(&[silent, series]).await,
            ([APPROVED, SEARCHING], 1)
        );
        let series = queue(false, &[Kind::Tv]);
        assert_eq!(approved_with(&[series]).await, ([APPROVED, UNKNOWN], 1));
        // The film may be in the queue of the one that is silent.
        let two = [queue(true, &[Kind::Movie]), queue(false, &[Kind::Movie])];
        assert_eq!(approved_with(&two).await, ([UNKNOWN, APPROVED], 1));
        // One that has it says so, whatever the other does.
        let has = films_queue(Some(vec![film(Some(37), None)]));
        let (found, _) = approved_with(&[has, queue(false, &[Kind::Movie])]).await;
        assert_eq!(found[0], (Progress::Downloading, None));
    }

    #[tokio::test]
    async fn the_newest_fifty_are_listed_newest_first_to_who_signed_in() {
        let many = (1..=28)
            .chain(1..=28)
            .enumerate()
            .map(|(n, day)| asked(&n.to_string(), Kind::Movie, Progress::Asked, day))
            .collect();
        let asks = Arc::new(Asks(Mutex::new(Some(many)), "asks"));
        let service = lab(
            &asks,
            &films_queue(Some(Vec::new())),
            &Arc::new(Films::default()),
        );
        let found = followed(&service).await;
        assert_eq!(found.items.len(), NEWEST);
        assert!(found
            .items
            .windows(2)
            .all(|pair| pair[0].asked_at >= pair[1].asked_at));
        let refused = service
            .media_requests_followed(&who(Role::Member), None)
            .await;
        assert!(matches!(refused, Err(ProviderError::Unauthorized(_))));
    }

    #[test]
    fn only_so_many_answers_are_remembered() {
        let opens = Opens::default();
        for id in 0..=OPEN_KEPT as u64 {
            opens.keep(("films".into(), Some(id), None), None);
        }
        assert_eq!(opens.0.lock().unwrap().len(), OPEN_KEPT);
        assert_eq!(opens.get(&("films".into(), Some(0), None)), None);
        assert_eq!(opens.get(&("films".into(), Some(1), None)), Some(None));
    }
}
