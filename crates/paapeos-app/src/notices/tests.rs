//! What each person may choose to be told of, and what their place shows.

use super::*;
use crate::media_told::tests::{lab, roster, who, Lab, PEOPLE};
use paapeos_core::api::actions::CallRequest;
use paapeos_core::credentials::ActorKind;
use paapeos_core::events::EventKind;
use paapeos_core::model::Role;
use paapeos_core::ports::EventSink;
use paapeos_core::presentation::i18n::{I18n, Lang};
use paapeos_core::presentation::ui::{Block, CardStyle, Command, FieldKind, Target};
use std::sync::Arc;

struct Person {
    asker: Asker,
    view: Service,
}

fn person(lab: &Lab, name: &str, role: Role) -> Person {
    let asker = Asker::person(who(name, role));
    let subject = Subject::person(asker.principal().unwrap());
    let view = lab.service.viewed(&lab.service.visible_to(&subject));
    Person { asker, view }
}

impl Person {
    async fn subscribe(&self, topics: &[&str]) -> Result<Vec<Topic>, SubscriptionError> {
        let topics = topics.iter().map(|topic| topic.parse().unwrap()).collect();
        let subject = Subject::person(self.asker.principal().unwrap());
        self.view.subscribe(&self.asker, &subject, topics).await
    }

    async fn choose(&self, chosen: &[(&str, bool)]) -> Result<Vec<Topic>, SubscriptionError> {
        let chosen = chosen.iter().map(|(t, on)| ((*t).to_owned(), *on));
        self.view
            .choose_notices(&self.asker, &chosen.collect())
            .await
    }

    async fn screen(&self) -> Screen {
        let i18n = I18n::load().unwrap();
        let tx = Texts {
            i18n: &i18n,
            lang: Lang::En,
            adapters: &[],
            caller: self.asker.principal(),
            asker: &self.asker,
            site: "paapeOS",
        };
        let subject = Subject::person(self.asker.principal().unwrap());
        let screen = self.view.notifications_screen(&tx, &subject, &[]).await;
        screen.unwrap()
    }
}

/// The topics the form of `screen` offers, with what each says now.
fn offered(screen: &Screen) -> Vec<(String, String)> {
    let fields = screen.blocks.iter().find_map(|block| match block {
        Block::Form {
            fields,
            command: Command::Call { action, .. },
            ..
        } if action == "notifications_choose" => Some(fields),
        _ => None,
    });
    let fields = fields.into_iter().flatten().map(|field| {
        assert!(matches!(&field.kind, FieldKind::Choice { options } if options.len() == 2));
        assert!(field.hint.is_some());
        (field.name.clone(), field.value.clone())
    });
    fields.collect()
}

fn refused(topic: &str) -> Result<Vec<Topic>, SubscriptionError> {
    Err(SubscriptionError::NotTheirs(topic.parse().unwrap()))
}

#[tokio::test]
async fn only_a_topic_whose_events_they_could_read_may_be_chosen() {
    let lab = lab(None, Arc::default()).await;
    let kid = person(&lab, "kid", Role::Member);
    let lab_topics = ["health", "actions", "apps", "tasks", "attention"];
    for topic in lab_topics.into_iter().chain(["app:wiki"]) {
        assert_eq!(kid.subscribe(&["media", topic]).await, refused(topic));
    }
    assert_eq!(kid.choose(&[("health", true)]).await, refused("health"));
    assert!(
        lab.notifier.subscriptions("kid").await.unwrap().is_empty(),
        "a refusal changes nothing"
    );
    assert_eq!(kid.subscribe(&["media"]).await.unwrap(), [Topic::Media]);
    assert_eq!(
        offered(&kid.screen().await),
        [("media".to_owned(), "yes".to_owned())]
    );

    // A viewer the request manager is hidden from.
    let bo = person(&lab, "bo", Role::Viewer);
    assert_eq!(bo.subscribe(&["media"]).await, refused("media"));
    assert_eq!(bo.subscribe(&lab_topics).await.unwrap().len(), 5);
    let names: Vec<String> = offered(&bo.screen().await)
        .into_iter()
        .map(|one| one.0)
        .collect();
    assert_eq!(names, ["attention", "health", "tasks", "apps", "actions"]);
    for topic in TOPICS {
        assert!(ASKED.contains(&topic), "{topic} is never asked about");
    }

    // What nobody knows is refused with the topics there are.
    let subject = Subject::person(bo.asker.principal().unwrap());
    let unknown = vec![Topic::Unknown("weather".into())];
    let answer = bo.view.subscribe(&bo.asker, &subject, unknown).await;
    assert!(matches!(answer, Err(SubscriptionError::Invalid(why)) if why.contains("attention")));
}

#[tokio::test]
async fn a_choice_leaves_the_topics_it_does_not_name_as_they_are() {
    let lab = lab(None, Arc::default()).await;
    let ana = person(&lab, "ana", Role::Viewer);
    ana.subscribe(&["health", "tasks", "app:wiki"])
        .await
        .unwrap();
    let told = ana
        .choose(&[("media", true), ("health", false), ("attention", false)])
        .await
        .unwrap();
    let told: Vec<String> = told.iter().map(ToString::to_string).collect();
    assert_eq!(told, ["tasks", "app:wiki", "media"]);
}

#[tokio::test]
async fn who_may_no_longer_read_it_is_told_nothing_more() {
    let lab = lab(None, Arc::default()).await;
    let ana = person(&lab, "ana", Role::Viewer);
    ana.subscribe(&["media", "tasks"]).await.unwrap();
    let ended = || EventKind::TaskFinished {
        task: 7,
        state: "succeeded".into(),
    };
    let asked = || EventKind::RequestChanged {
        source: "asks".into(),
        request: "1".into(),
        title: "A Film".into(),
        what: "movie".into(),
        state: "asked".into(),
    };
    let bus = lab.notifier.bus();
    let count = || async {
        lab.notifier.catch_up().await.unwrap();
        lab.notifier.list("ana", false, 50).await.unwrap().0.len()
    };
    bus.publish(ended()).await.unwrap();
    bus.publish(asked()).await.unwrap();
    assert_eq!(count().await, 2);
    // A member now, who keeps the request manager.
    let member = PEOPLE.replace(
        "[people.ana]\nrole = \"viewer\"",
        "[people.ana]\nrole = \"member\"",
    );
    *lab.roster.write().unwrap() = roster(&member);
    bus.publish(ended()).await.unwrap();
    bus.publish(asked()).await.unwrap();
    assert_eq!(count().await, 3, "the request, and not the task");
    // And then without it.
    lab.notifier
        .set_access(toml::from_str("[services.asks.people]\nkid = \"operate\"\n").unwrap());
    bus.publish(asked()).await.unwrap();
    assert_eq!(count().await, 3);
}

#[tokio::test]
async fn the_place_lists_the_news_each_leading_to_where_it_is_about() {
    let lab = lab(None, Arc::default()).await;
    let kid = person(&lab, "kid", Role::Member);
    let says = |screen: &Screen, text: &str| format!("{:?}", screen.blocks).contains(text);
    assert!(says(&kid.screen().await, "No notification yet."));
    kid.subscribe(&["media"]).await.unwrap();
    lab.ask("ops", Role::Operator, 603).await;
    lab.ask("kid", Role::Member, 604).await;
    lab.arrived().await;
    lab.notifier.catch_up().await.unwrap();
    let screen = kid.screen().await;
    let cards: Vec<_> = screen
        .blocks
        .iter()
        .filter_map(|block| match block {
            Block::Cards { cards, style, .. } if *style == CardStyle::News => Some(cards),
            _ => None,
        })
        .flatten()
        .collect();
    let lines: Vec<_> = cards
        .iter()
        .map(|card| (card.title.as_str(), card.target.clone()))
        .collect();
    let title = Target::MediaTitle {
        source: "films".into(),
        item: "77".into(),
    };
    assert_eq!(lines.len(), 3, "{lines:?}");
    // Their own answer leads to the title; what the house tells, to requests.
    assert!(
        lines.contains(&("A Film is available.", Some(title))),
        "{lines:?}"
    );
    for told in ["A Film is available", "A Film was asked for"] {
        assert!(
            lines.contains(&(told, Some(Target::MediaRequests))),
            "{told}: {lines:?}"
        );
    }
    assert!(cards.iter().all(|card| card
        .status
        .as_ref()
        .is_some_and(|status| status.label == "New")));
    assert!(says(&screen, "Mark all as read"));
    assert!(!says(&screen, "approved with a code"));
    // What the button sends, by a member as by anybody.
    let request = CallRequest {
        arguments: serde_json::Map::new(),
        dry_run: false,
    };
    let called = kid
        .view
        .call(&kid.asker, "notifications_read", request, None, "en")
        .await;
    assert!(called.is_ok(), "{called:?}");
    assert!(!says(&kid.screen().await, "Mark all as read"));
}

#[tokio::test]
async fn a_device_approved_with_a_code_has_notices_of_its_own_and_says_so() {
    let lab = lab(None, Arc::default()).await;
    let device = who("ops/television", Role::Operator);
    lab.ask("ops/television", Role::Operator, 603).await;
    lab.arrived().await;
    let asker = Asker::program(device, ActorKind::Client, None);
    let subject = Subject::program(asker.principal().unwrap(), ActorKind::Client, Some("ops"));
    let view = lab.service.viewed(&lab.service.visible_to(&subject));
    let place = Person { asker, view }.screen().await;
    let said = format!("{:?}", place.blocks);
    assert!(
        said.contains("This device was approved with a code"),
        "{said}"
    );
    assert!(said.contains("No notification yet."), "{said}");
    // The person who holds it is told, also on a device signed in by an
    // invitation, which acts as the person.
    let ops = person(&lab, "ops", Role::Operator).screen().await;
    let said = format!("{:?}", ops.blocks);
    assert!(said.contains("A Film is available."), "{said}");
    assert!(!said.contains("approved with a code"), "{said}");
}
