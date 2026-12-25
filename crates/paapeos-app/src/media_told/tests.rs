//! Who is told what of a request, and that each is told once.

use super::*;
use crate::comms::{CentreChannel, Comms};
use crate::events::Bus;
use paapeos_core::access::Subject;
use paapeos_core::async_trait;
use paapeos_core::comms::{
    AddressKind, ChannelEntry, CommsSettings, Envelope, Outcome, Route, UserAddresses,
};
use paapeos_core::credentials::ActorKind;
use paapeos_core::events::{Event, Topic};
use paapeos_core::media_requests::{Asked, Availability, Fetching, Reason, Tracked, Withdrawn};
use paapeos_core::model::{Downloads, Library, Playback, Requests};
use paapeos_core::ports::{
    Channel, DownloadProvider, MediaProvider, PreparedDelivery, Providers, Sourced, SystemClock,
};
use paapeos_core::presentation::i18n::Lang;
use paapeos_core::roster::Roster;
use paapeos_store::MemoryStore;
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;

fn followed(id: &str, state: Progress, reason: Option<Reason>) -> Followed {
    Followed {
        id: format!("asks/{id}"),
        source: "asks".into(),
        kind: Kind::Tv,
        title: "Echo Valley".into(),
        year: "2026".into(),
        state,
        percent: None,
        eta_secs: None,
        reason,
        detail: None,
        asked_by: None,
        asked_at: None,
        tmdb: None,
        tvdb: None,
        open: None,
        picture: None,
        seasons: Vec::new(),
        date: None,
        subtitle: None,
        can_cancel: false,
    }
}

fn remembered(told: &[&str]) -> Remembered {
    Remembered {
        person: "kid".into(),
        kind: Kind::Tv,
        title: None,
        at: 100,
        told: told.iter().map(|step| (*step).to_owned()).collect(),
    }
}

#[test]
fn each_step_is_told_once_and_the_way_there_is_not() {
    let step = |told: &[&str], state, reason| {
        let kept = [("asks/42".to_owned(), remembered(told))];
        let now = [
            followed("41", Progress::Available, None),
            followed("42", state, reason),
        ];
        to_tell(&kept, &now).pop().map(|telling| telling.step)
    };
    for quiet in [
        Progress::Asked,
        Progress::Approved,
        Progress::Searching,
        Progress::Downloading,
    ] {
        assert_eq!(step(&[], quiet, None), None, "{quiet:?}");
    }
    let unread = Some(Reason::ManagerUnreachable);
    assert_eq!(step(&[], Progress::Approved, unread), None);
    for (state, word) in [
        (Progress::Available, "available"),
        (Progress::Partial, "partial"),
        (Progress::Declined, "declined"),
        (Progress::Failed, "failed"),
    ] {
        assert_eq!(step(&[], state, None).as_deref(), Some(word));
        assert_eq!(step(&[word], state, None), None);
    }
    // Once for each reason, also when it stopped, went on and stopped again.
    let stalled = Some(Reason::Stalled);
    assert_eq!(
        step(&[], Progress::Stuck, stalled).as_deref(),
        Some("stuck.stalled")
    );
    let told = ["stuck.stalled", "stuck.client_error"];
    assert_eq!(step(&told, Progress::Stuck, stalled), None);
    assert_eq!(
        step(&told, Progress::Stuck, Some(Reason::ImportBlocked)).as_deref(),
        Some("stuck.import_blocked")
    );
    assert_eq!(
        step(&told, Progress::Available, None).as_deref(),
        Some("available")
    );
    // A film has no first episodes, and nobody asked for the other one here.
    let film = Followed {
        kind: Kind::Movie,
        ..followed("42", Progress::Partial, None)
    };
    assert!(to_tell(&[("asks/42".to_owned(), remembered(&[]))], &[film]).is_empty());
    assert!(to_tell(&[], &[followed("42", Progress::Available, None)]).is_empty());
}

#[test]
fn every_step_has_its_sentences_in_every_language() {
    let texts = I18n::load().unwrap();
    let steps = [
        "available",
        "partial",
        "declined",
        "failed",
        "stuck.stalled",
        "stuck.no_release",
        "stuck.import_blocked",
        "stuck.client_error",
    ];
    for lang in Lang::ALL {
        for step in steps {
            let key = format!("media.told.{step}");
            assert!(texts.has(lang, &key), "{key} in {lang:?}");
            assert!(texts.t(lang, &key).contains("{title}"), "{key} in {lang:?}");
        }
    }
}

/// The house: what its request manager, its queue and its catalogue say.
#[derive(Default)]
struct House {
    asked: AtomicUsize,
    looked: AtomicUsize,
    tracked: Mutex<Vec<Tracked>>,
    stuck: Mutex<Option<String>>,
}

#[async_trait]
impl RequestProvider for House {
    fn name(&self) -> String {
        "Requests".into()
    }
    fn request_id(&self) -> Option<&str> {
        Some("asks")
    }
    async fn requests(&self) -> ProviderResult<Requests> {
        unreachable!()
    }
    async fn request_title_as(
        &self,
        kind: Kind,
        id: u64,
        _: Option<&[u32]>,
    ) -> ProviderResult<Asked> {
        if id == 7 {
            return Ok(Asked {
                state: Availability::Requested,
                request: None,
            });
        }
        let request = (self.asked.fetch_add(1, Ordering::SeqCst) + 1).to_string();
        self.tracked.lock().unwrap().push(Tracked {
            id: request.clone(),
            kind,
            title: "A Film".into(),
            year: "2024".into(),
            tmdb: Some(id),
            tvdb: None,
            state: Progress::Approved,
            asked_by: None,
            asked_at: None,
            poster: false,
            seasons: Vec::new(),
            date: None,
        });
        Ok(Asked {
            state: Availability::Requested,
            request: Some(request),
        })
    }
    async fn title_name(&self, _: Kind, _: u64) -> ProviderResult<String> {
        Ok("A Film".into())
    }
    async fn tracked(&self) -> ProviderResult<Vec<Tracked>> {
        self.looked.fetch_add(1, Ordering::SeqCst);
        Ok(self.tracked.lock().unwrap().clone())
    }
    fn withdraws(&self) -> bool {
        true
    }
    async fn withdraw(&self, request: &str) -> ProviderResult<Withdrawn> {
        self.tracked.lock().unwrap().retain(|one| one.id != request);
        Ok(Withdrawn::Done)
    }
}

#[async_trait]
impl DownloadProvider for House {
    fn name(&self) -> String {
        "Queue".into()
    }
    async fn downloads(&self) -> ProviderResult<Downloads> {
        unreachable!()
    }
    async fn fetching(&self) -> ProviderResult<Vec<Fetching>> {
        let stuck = self.stuck.lock().unwrap().clone();
        Ok(vec![Fetching {
            tmdb: Some(603),
            stuck,
            ..Fetching::default()
        }])
    }
}

#[async_trait]
impl MediaProvider for House {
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
        _: &str,
        _: Option<u64>,
        _: Option<u64>,
    ) -> ProviderResult<Option<String>> {
        Ok(Some("77".into()))
    }
}

impl House {
    fn is(&self, state: Progress) {
        for one in self.tracked.lock().unwrap().iter_mut() {
            one.state = state;
        }
    }
}

pub(crate) struct Lab {
    house: Arc<House>,
    store: Arc<MemoryStore>,
    pub(crate) roster: Arc<RwLock<Roster>>,
    pub(crate) notifier: Arc<Notifier>,
    pub(crate) service: Arc<Service>,
}

/// What the people are granted: the request manager is for `kid`, `sis`, `ana`
/// and `ops`; the films only for `kid` and `ana`.
const RULES: &str = "[services.asks.people]\nkid = \"operate\"\nsis = \"read\"\nana = \"read\"\nops = \"operate\"\n\
                     [services.films.people]\nkid = \"read\"\nana = \"read\"\n";

pub(crate) fn roster(raw: &str) -> Roster {
    Roster::from_table(&toml::from_str(raw).unwrap()).unwrap()
}

pub(crate) const PEOPLE: &str = "[people.ana]\nrole = \"viewer\"\n[people.bo]\nrole = \"viewer\"\n\
                      [people.kid]\nrole = \"member\"\n[people.sis]\nrole = \"member\"\n\
                      [people.ops]\nrole = \"operator\"\n";

pub(crate) async fn lab(comms: Option<Arc<Comms>>, store: Arc<MemoryStore>) -> Lab {
    let bus = Bus::new(store.clone(), Arc::new(SystemClock), 1000, 4)
        .await
        .unwrap();
    let roster = Arc::new(RwLock::new(roster(PEOPLE)));
    let notifier = Arc::new(
        Notifier::new(Arc::new(bus), store.clone(), Some(store.clone()))
            .with_roster(roster.clone()),
    );
    let rules: paapeos_core::access::AccessPolicy = toml::from_str(RULES).unwrap();
    notifier.set_access(rules.clone());
    let house = Arc::new(House::default());
    let providers = Providers {
        requests: vec![Sourced::new("asks", house.clone())],
        downloads: vec![Sourced::new("queue", house.clone())],
        media: vec![Sourced::new("films", house.clone())],
        ..Providers::default()
    };
    let mut service = Service::new(providers, Vec::new(), Duration::from_secs(1))
        .with_access(rules)
        .with_state(store.clone())
        .with_audit(store.clone())
        .with_notifier(notifier.clone());
    if let Some(comms) = comms {
        service = service.with_comms(comms);
    }
    Lab {
        house,
        store,
        roster,
        notifier,
        service: Arc::new(service),
    }
}

pub(crate) fn who(name: &str, role: Role) -> Principal {
    Principal {
        name: name.into(),
        role,
    }
}

impl Lab {
    pub(crate) async fn ask(&self, name: &str, role: Role, id: u64) {
        let who = who(name, role);
        // `<person>/<name>` is a program that person approved.
        let subject = match name.split_once('/') {
            Some((person, _)) => Subject::program(&who, ActorKind::Client, Some(person)),
            None => Subject::person(&who),
        };
        let view = self.service.viewed(&self.service.visible_to(&subject));
        let selection = Selection {
            id,
            kind: Kind::Movie,
            confirm: true,
            all_seasons: false,
            seasons: None,
            subtitle: None,
        };
        view.request_media(&who, None, "asks", &selection)
            .await
            .unwrap_or_else(|why| panic!("{name}: {why:?}"));
    }

    /// The subjects and places of what is in a centre, the newest first.
    pub(crate) async fn told(&self, centre: &str) -> Vec<(String, Option<Target>)> {
        self.notifier.catch_up().await.unwrap();
        let (listed, _) = self.notifier.list(centre, false, 50).await.unwrap();
        listed
            .into_iter()
            .map(|one| match one.event.kind {
                EventKind::Message { subject, place, .. } => (subject, place),
                EventKind::RequestChanged { title, state, .. } => {
                    (format!("house: {title} {state}"), None)
                }
                other => panic!("{other:?}"),
            })
            .collect()
    }

    /// Everything asked for is in the library, and that was looked at.
    pub(crate) async fn arrived(&self) {
        self.house.is(Progress::Available);
        self.service.media_requests_told().await.unwrap();
    }

    async fn log(&self) -> Vec<Event> {
        let events = self.notifier.bus().read(0, 200).await.unwrap().events;
        let requests = events.into_iter().filter(|event| {
            matches!(
                event.kind,
                EventKind::RequestChanged { .. } | EventKind::Message { .. }
            )
        });
        requests.collect()
    }

    async fn kept(&self) -> usize {
        self.store.keys(ASKED).await.unwrap().len()
    }
}

fn title() -> Option<Target> {
    Some(Target::MediaTitle {
        source: "films".into(),
        item: "77".into(),
    })
}

#[tokio::test]
async fn only_who_asked_is_told_and_the_house_by_an_event_that_names_nobody() {
    let lab = lab(None, Arc::default()).await;
    for name in ["ana", "bo", "kid", "sis", "ops"] {
        lab.notifier
            .subscribe(name, vec![Topic::Media])
            .await
            .unwrap();
    }
    assert_eq!(lab.service.media_requests_told().await.unwrap(), 0);
    assert_eq!(lab.house.looked.load(Ordering::SeqCst), 0, "nothing waits");

    lab.ask("kid", Role::Member, 603).await;
    assert!(lab.told("kid").await.is_empty(), "they know what they did");
    assert_eq!(lab.told("ana").await[0].0, "house: A Film asked");

    *lab.house.stuck.lock().unwrap() = Some("The download is stalled".into());
    assert_eq!(lab.service.media_requests_told().await.unwrap(), 1);
    assert_eq!(lab.service.media_requests_told().await.unwrap(), 0);
    assert_eq!(
        lab.told("kid").await,
        [(
            "A Film: the download stopped.".to_owned(),
            Some(Target::MediaRequests)
        )]
    );

    lab.house.is(Progress::Available);
    assert_eq!(lab.service.media_requests_told().await.unwrap(), 1);
    assert_eq!(
        lab.told("kid").await[0],
        ("A Film is available.".to_owned(), title())
    );
    assert_eq!(lab.told("kid").await.len(), 2, "and not by the house too");
    // Who may read the request manager is told by the house; `bo`, for whom
    // no rule names it, is not.
    for name in ["ana", "sis"] {
        let told: Vec<String> = lab.told(name).await.into_iter().map(|one| one.0).collect();
        let steps = ["available", "stuck", "asked"].map(|state| format!("house: A Film {state}"));
        assert_eq!(told, steps, "{name}");
    }
    assert!(lab.told("bo").await.is_empty());
    let log = lab.log().await;
    assert_eq!(log.len(), 3);
    for event in log {
        let written = serde_json::to_string(&event).unwrap();
        assert!(!written.contains("kid"), "{written}");
        assert_eq!(event.kind.slug(), "request_changed");
    }

    // It ended, so the manager is left alone.
    let looked = lab.house.looked.load(Ordering::SeqCst);
    assert_eq!(lab.service.media_requests_told().await.unwrap(), 0);
    assert_eq!(lab.house.looked.load(Ordering::SeqCst), looked);
    assert_eq!(lab.kept().await, 0);
}

#[tokio::test]
async fn a_program_asks_for_its_person_and_another_s_request_is_nobody_s_here() {
    let lab = lab(None, Arc::default()).await;
    lab.ask("ops/television", Role::Operator, 603).await;
    // Somebody had asked for this one before: no request was made.
    lab.ask("ops", Role::Operator, 7).await;
    assert_eq!(lab.kept().await, 1);
    lab.house.is(Progress::Available);
    lab.service.media_requests_told().await.unwrap();
    assert_eq!(lab.told("ops").await.len(), 1);
    assert!(lab.told("ops/television").await.is_empty());
}

#[tokio::test]
async fn who_may_cancel_outlives_the_telling_and_cancelling_ends_it() {
    let lab = lab(None, Arc::default()).await;
    let ours = async || lab.store.keys("media/requests/").await.unwrap().len();
    lab.ask("kid", Role::Member, 603).await;
    assert_eq!((lab.kept().await, ours().await), (1, 1));
    // Its end is told and forgotten; what else was wanted with it is not.
    lab.house.is(Progress::Available);
    assert_eq!(lab.service.media_requests_told().await.unwrap(), 1);
    assert_eq!((lab.kept().await, ours().await), (0, 1));

    lab.ask("kid", Role::Member, 604).await;
    assert_eq!((lab.kept().await, ours().await), (1, 2));
    let kid = who("kid", Role::Member);
    let view = lab
        .service
        .viewed(&lab.service.visible_to(&Subject::person(&kid)));
    view.cancel_media_request(&kid, "asks", "2", true)
        .await
        .unwrap();
    assert_eq!((lab.kept().await, ours().await), (0, 1));
    // Nothing waits any more, so the manager is left alone.
    let looked = lab.house.looked.load(Ordering::SeqCst);
    assert_eq!(lab.service.media_requests_told().await.unwrap(), 0);
    assert_eq!(lab.house.looked.load(Ordering::SeqCst), looked);
}

#[tokio::test]
async fn who_left_or_may_no_longer_read_it_is_not_told() {
    let lab = lab(None, Arc::default()).await;
    lab.ask("kid", Role::Member, 603).await;
    lab.ask("ops", Role::Operator, 604).await;
    assert_eq!(lab.kept().await, 2);
    let left = PEOPLE.replace(
        "[people.kid]\nrole = \"member\"",
        "[people.kid]\nremoved = true",
    );
    *lab.roster.write().unwrap() = roster(&left);
    lab.service.forget_who_left().await.unwrap();
    assert_eq!(lab.kept().await, 1, "what `ops` asked for stays");
    // The next one of that name is somebody else.
    lab.ask("ops", Role::Operator, 603).await;
    let other = PEOPLE.replace("role = \"operator\"", "role = \"operator\"\ngeneration = 4");
    *lab.roster.write().unwrap() = roster(&other);
    lab.house.is(Progress::Available);
    assert_eq!(lab.service.media_requests_told().await.unwrap(), 0);
    assert_eq!(lab.kept().await, 0);
    assert!(lab.told("ops").await.is_empty() && lab.told("ops#4").await.is_empty());

    // The films are hidden from who asked: it leads to the requests. Then
    // the request manager is too: it is not told, and the house still is.
    *lab.roster.write().unwrap() = roster(PEOPLE);
    lab.house.is(Progress::Approved);
    lab.ask("kid", Role::Member, 603).await;
    lab.ask("kid", Role::Member, 605).await;
    let no_films = RULES.split("[services.films.people]").next().unwrap();
    lab.notifier.set_access(toml::from_str(no_films).unwrap());
    lab.house.tracked.lock().unwrap()[3].state = Progress::Available;
    lab.service.media_requests_told().await.unwrap();
    assert_eq!(lab.told("kid").await[0].1, Some(Target::MediaRequests));
    lab.notifier
        .set_access(toml::from_str("[services.asks]\n[services.films]\n").unwrap());
    lab.house.is(Progress::Available);
    assert_eq!(lab.service.media_requests_told().await.unwrap(), 1);
    assert_eq!(lab.told("kid").await.len(), 1);
}

#[tokio::test]
async fn what_never_ends_is_forgotten_and_so_are_the_oldest() {
    let lab = lab(None, Arc::default()).await;
    let store = lab.store.as_ref();
    for n in 0..=KEPT {
        let one = Remembered {
            at: 1000 + n as u64,
            ..remembered(&[])
        };
        keep(store, &format!("asks/{n}"), &one).await.unwrap();
    }
    prune(store).await.unwrap();
    assert_eq!(lab.kept().await, KEPT);
    assert!(store.get("media/asked/asks/0").await.unwrap().is_none());
    lab.service
        .media_requests_told_at(1000 + KEPT as u64 + KEPT_FOR)
        .await
        .unwrap();
    assert_eq!(lab.kept().await, 0);
}

/// A channel that keeps the texts it was given.
#[derive(Default)]
struct Hook(Arc<Mutex<Vec<String>>>);

struct Sent(Arc<Mutex<Vec<String>>>, String);

#[async_trait]
impl PreparedDelivery for Sent {
    async fn commit(self: Box<Self>) -> Outcome {
        self.0.lock().unwrap().push(self.1);
        Outcome::delivered("ok")
    }
}

#[async_trait]
impl Channel for Hook {
    fn adapter(&self) -> &'static str {
        "test"
    }
    fn address_kind(&self) -> AddressKind {
        AddressKind::Fixed
    }
    fn target(&self) -> String {
        "a hook".into()
    }
    async fn prepare(&self, envelope: &Envelope) -> Result<Box<dyn PreparedDelivery>, Outcome> {
        let said = format!("{}|{}", envelope.message.subject, envelope.message.text);
        Ok(Box::new(Sent(self.0.clone(), said)))
    }
}

/// The layer with a hook and the notification centre, and what the hook got.
pub(crate) fn layer(
    store: &Arc<MemoryStore>,
    routes: &[&str],
) -> (Arc<Comms>, Arc<Mutex<Vec<String>>>) {
    let hook = Hook::default();
    let sent = hook.0.clone();
    let entry = |adapter: &str| ChannelEntry {
        adapter: adapter.into(),
        options: toml::Table::new(),
    };
    let settings = CommsSettings {
        enabled: true,
        channels: [
            ("hook".to_owned(), entry("test")),
            ("inbox".to_owned(), entry("centre")),
        ]
        .into(),
        routes: vec![Route {
            kinds: vec![MessageKind::Notice],
            min_priority: Priority::Low,
            channels: routes.iter().map(|name| (*name).to_owned()).collect(),
            digest: false,
        }],
        users: [("kid".to_owned(), UserAddresses::default())].into(),
        ..CommsSettings::default()
    };
    let channels: BTreeMap<String, Arc<dyn Channel>> = [
        ("hook".to_owned(), Arc::new(hook) as Arc<dyn Channel>),
        (
            "inbox".to_owned(),
            Arc::new(CentreChannel::new(store.clone(), 50)),
        ),
    ]
    .into();
    let clock = Arc::new(SystemClock);
    let comms = Comms::new(store.clone(), store.clone(), clock, settings, channels).unwrap();
    comms.set_addresses(Some(Arc::new(|place: &Target| {
        matches!(place, Target::MediaTitle { .. })
            .then(|| "https://house.example.org/title".to_owned())
    })));
    (Arc::new(comms), sent)
}

#[tokio::test]
async fn it_goes_out_by_the_routes_and_is_in_the_bell_once_whatever_they_are() {
    for routes in [
        &["hook", "inbox"][..],
        &["hook"][..],
        &["inbox"][..],
        &[][..],
    ] {
        let store = Arc::new(MemoryStore::default());
        let (comms, sent) = layer(&store, routes);
        let lab = lab(Some(comms.clone()), store).await;
        lab.ask("kid", Role::Member, 603).await;
        lab.house.is(Progress::Available);
        lab.service.media_requests_told().await.unwrap();
        lab.service.media_requests_told().await.unwrap();
        comms.tick().await.unwrap();
        assert_eq!(
            lab.told("kid").await,
            [("A Film is available.".to_owned(), title())],
            "{routes:?}"
        );
        let expected: Vec<String> = routes
            .contains(&"hook")
            .then(|| {
                "A Film is available.|What you asked for is in the library.\n\nhttps://house.example.org/title".to_owned()
            })
            .into_iter()
            .collect();
        assert_eq!(*sent.lock().unwrap(), expected, "{routes:?}");
    }
}
