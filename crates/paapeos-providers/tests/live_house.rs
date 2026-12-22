//! The adapters of the house and of messages against the real products,
//! started by the scripts of `.github/live/house` in the workflow
//! `live.yml`. Without them each test says it was skipped and passes, and
//! proves nothing.

mod live;

use paapeos_app::Service;
use paapeos_core::home::{Device, DeviceKind, DeviceState, HomeCommand, HomeState};
use paapeos_core::messages::{MessageKind, MessagesRefusalKind, ReadRequest, ReplyRequest};
use paapeos_core::model::{AuditEvent, AuditOutcome, Principal, Role};
use paapeos_core::people::Asker;
use paapeos_core::ports::{AuditLog, ProviderError, ProviderResult};
use std::sync::{Arc, Mutex};
use std::time::Duration;

fn device<'a>(home: &'a HomeState, id: &str) -> &'a Device {
    home.devices
        .iter()
        .find(|device| device.id == id)
        .unwrap_or_else(|| panic!("no {id} in {home:#?}"))
}

#[tokio::test]
async fn home_assistant() {
    let Some(product) = live::product("home-assistant") else {
        return;
    };
    let house = |token_file: &str| {
        live::providers(&format!(
            "[[services]]\nid = \"house\"\nadapter = \"home-assistant\"\nurl = '{}'\ntoken_file = '{token_file}'\n",
            product.url
        ))
        .home
        .expect("a home")
    };
    let owner = house(&product.token_file());
    let home = owner.home().await.expect("the home");

    // Areas, and a device in one of them.
    for area in ["Living Room", "Kitchen", "Bedroom"] {
        assert!(home.areas.iter().any(|a| a == area), "{:?}", home.areas);
    }
    let ceiling = device(&home, "light.ceiling_lights");
    assert_eq!(ceiling.name, "Ceiling Lights");
    assert_eq!(ceiling.kind, DeviceKind::Light);
    assert_eq!(ceiling.area.as_deref(), Some("Living Room"));
    assert_eq!(ceiling.state, DeviceState::On);
    assert_eq!(ceiling.brightness, Some(71), "180 of 255");

    // What opens the house, and what does not.
    let garage = device(&home, "cover.garage_door");
    assert_eq!(garage.kind, DeviceKind::Opening);
    assert!(garage.is_sensitive());
    let blind = device(&home, "cover.living_room_window");
    assert_eq!(
        (blind.kind, blind.is_sensitive()),
        (DeviceKind::Blind, false)
    );
    assert_eq!(device(&home, "lock.front_door").state, DeviceState::Locked);

    // A thermostat, in the server's unit.
    let hvac = device(&home, "climate.hvac");
    assert_eq!(hvac.kind, DeviceKind::Climate);
    assert!(hvac.temperature.is_some() && hvac.target.is_some());
    assert_eq!(hvac.unit.as_deref(), Some("°C"), "{hvac:?}");

    // The battery of a device that shows nothing else.
    let battery = device(&home, "sensor.outside_temperature_battery");
    assert_eq!(battery.battery, Some(12));
    assert_eq!(battery.area.as_deref(), Some("Kitchen"));
    assert!(battery.low_battery());

    // A light switched, dimmed and read back.
    let becomes = |id: &'static str, state: DeviceState, brightness: Option<u8>| {
        let owner = &owner;
        live::eventually(
            "the new state",
            Duration::from_secs(20),
            move || async move {
                let home = owner.home().await.expect("the home");
                let device = device(&home, id);
                (device.state == state && (brightness.is_none() || device.brightness == brightness))
                    .then_some(())
            },
        )
    };
    let bed = device(&home, "light.bed_light");
    assert_eq!((bed.state, bed.brightness), (DeviceState::Off, None));
    owner.act(bed, &HomeCommand::On).await.expect("on");
    becomes("light.bed_light", DeviceState::On, None).await;
    let dim = HomeCommand::Dim { percent: 40 };
    owner.act(bed, &dim).await.expect("dimmed");
    becomes("light.bed_light", DeviceState::On, Some(40)).await;
    owner.act(bed, &HomeCommand::Off).await.expect("off");
    becomes("light.bed_light", DeviceState::Off, None).await;

    // The other actions there are.
    let warmer = HomeCommand::SetTemperature { temperature: 23.0 };
    owner.act(hvac, &warmer).await.expect("a target");
    let target = || async {
        let home = owner.home().await.expect("the home");
        (device(&home, "climate.hvac").target == Some(23.0)).then_some(())
    };
    live::eventually("the target", Duration::from_secs(20), target).await;
    // A scene that never ran is not a device out of reach.
    let movie = device(&home, "scene.movie_night");
    assert_eq!(movie.state, DeviceState::Idle);
    owner.act(movie, &HomeCommand::RunScene).await.expect("run");
    becomes("light.kitchen_lights", DeviceState::Off, None).await;

    // Someone who is not an administrator may not ask for the areas: the
    // devices are read without them.
    let reader = house(&product.var("READER_TOKEN_FILE"));
    for _ in 0..2 {
        let home = reader.home().await.expect("the home without areas");
        assert!(home.areas.is_empty(), "{:?}", home.areas);
        assert_eq!(device(&home, "light.ceiling_lights").area, None);
    }

    let wrong = std::env::temp_dir().join(format!("paapeos-live-home-{}", std::process::id()));
    std::fs::write(&wrong, "not-a-token").expect("a file");
    let refused = house(wrong.to_str().expect("a UTF-8 path")).home().await;
    std::fs::remove_file(wrong).ok();
    assert!(
        matches!(refused, Err(ProviderError::Unauthorized(_))),
        "{refused:?}"
    );
}

/// The audit log the use cases need, in memory.
#[derive(Default)]
struct Audited(Mutex<Vec<AuditEvent>>);

#[async_trait::async_trait]
impl AuditLog for Audited {
    async fn record(&self, event: AuditEvent) -> ProviderResult<()> {
        self.0.lock().unwrap().push(event);
        Ok(())
    }

    async fn recent(&self, _: usize) -> ProviderResult<Vec<AuditEvent>> {
        Ok(self.0.lock().unwrap().clone())
    }
}

#[tokio::test]
async fn matrix() {
    let Some(product) = live::product("matrix") else {
        return;
    };
    let entry = |person: &str, token_file: &str| {
        format!(
            "[[services]]\nid = \"{person}-chat\"\nadapter = \"matrix\"\nurl = '{}'\ntoken_file = '{token_file}'\noptions = {{ person = \"{person}\" }}\n",
            product.url
        )
    };
    let providers = live::providers(&format!(
        "{}{}",
        entry("ana", &product.token_file()),
        entry("bo", &product.var("BO_TOKEN_FILE"))
    ));
    let (ana, bo) = (providers.inboxes[0].clone(), providers.inboxes[1].clone());
    let plain = product.var("PLAIN");
    let encrypted = product.var("ENCRYPTED");
    let renamed = product.var("RENAMED");
    let audit = Arc::new(Audited::default());
    let service =
        Service::new(providers, Vec::new(), Duration::from_secs(20)).with_audit(audit.clone());
    let asker = Asker::person(Principal {
        name: "ana".to_string(),
        role: Role::Member,
    });

    // The conversations, the newest first, with what is unread.
    let inbox = ana.inbox().await.expect("the inbox");
    let ids: Vec<&str> = inbox.conversations.iter().map(|c| c.id.as_str()).collect();
    assert_eq!(ids, [&plain, &encrypted, &renamed], "{inbox:#?}");
    let family = &inbox.conversations[0];
    assert_eq!(family.name, "Family");
    assert_eq!((family.unread, family.mentions), (2, 1), "{family:?}");
    assert!(!family.encrypted);
    let last = family.last.as_ref().expect("a last message");
    assert_eq!(last.text.as_deref(), Some("Ana, dinner at 8?"));
    assert_eq!((last.sender.as_str(), last.own), ("@bo:example.org", false));
    let secret = &inbox.conversations[1];
    assert!(secret.encrypted);
    assert_eq!(
        (secret.name.as_str(), secret.unread),
        ("@bo:example.org", 1)
    );
    let last = secret.last.as_ref().expect("a last message");
    assert_eq!((last.kind, &last.text), (MessageKind::Encrypted, &None));
    // Renamed and encrypted after its last message.
    let changed = &inbox.conversations[2];
    assert_eq!(
        (changed.name.as_str(), changed.encrypted),
        ("New name", true)
    );

    // A thread, oldest first.
    let thread = ana.thread(&plain).await.expect("the thread");
    assert_eq!(thread.conversation.name, "Family");
    let messages: Vec<(MessageKind, Option<&str>)> = thread
        .messages
        .iter()
        .map(|message| (message.kind, message.text.as_deref()))
        .collect();
    assert_eq!(
        messages,
        [
            (MessageKind::Other, None),
            (MessageKind::Text, Some("Ana, dinner at 8?"))
        ]
    );
    // An encrypted one shows nothing, and is called as in the inbox.
    let locked = ana.thread(&encrypted).await.expect("the encrypted thread");
    assert!(locked.conversation.encrypted && locked.messages.is_empty());
    assert_eq!(locked.conversation.name, "@bo:example.org");

    // Marked read, up to its newest message.
    for conversation in [&plain, &encrypted] {
        let read = ReadRequest {
            conversation: conversation.clone(),
            message: None,
        };
        service
            .mark_read(&asker, "ana-chat", &read)
            .await
            .expect("marked read");
        live::eventually("nothing unread", Duration::from_secs(20), || async {
            let inbox = ana.inbox().await.expect("the inbox");
            let entry = inbox.conversations.iter().find(|c| c.id == *conversation);
            (entry.expect("the conversation").unread == 0).then_some(())
        })
        .await;
    }

    // A reply, which the other person receives as unread.
    let reply = |conversation: &str| ReplyRequest {
        conversation: conversation.to_string(),
        text: "Eight it is".to_string(),
    };
    let sent = service
        .reply(&asker, "ana-chat", &reply(&plain))
        .await
        .expect("sent");
    let thread = ana.thread(&plain).await.expect("the thread");
    let own = thread.messages.last().expect("the reply");
    assert_eq!((&own.id, own.own), (&sent.message, true));
    assert_eq!(own.text.as_deref(), Some("Eight it is"));
    live::eventually("the reply", Duration::from_secs(20), || async {
        let inbox = bo.inbox().await.expect("the inbox");
        let family = inbox.conversations.iter().find(|c| c.id == plain)?;
        let last = family.last.as_ref()?;
        (family.unread == 1 && last.id == sent.message && !last.own).then_some(())
    })
    .await;

    // Neither encrypted room is written to.
    for conversation in [&encrypted, &renamed] {
        let refused = service
            .reply(&asker, "ana-chat", &reply(conversation))
            .await
            .expect_err("a refusal");
        assert_eq!(refused.kind, MessagesRefusalKind::Encrypted, "{refused:?}");
        let theirs = bo.inbox().await.expect("the inbox");
        let entry = theirs.conversations.iter().find(|c| c.id == *conversation);
        assert_eq!(entry.expect("the conversation").unread, 0);
    }
    let events = audit.recent(0).await.expect("the audit");
    assert!(matches!(
        events.last().map(|event| &event.outcome),
        Some(AuditOutcome::Refused(_))
    ));
    assert!(!format!("{events:?}").contains("Eight it is"));

    // A room she is not in, and a token the server does not know.
    let elsewhere = ana.thread("!nowhere:example.org").await;
    assert!(elsewhere.is_err(), "{elsewhere:?}");
    let wrong = std::env::temp_dir().join(format!("paapeos-live-chat-{}", std::process::id()));
    std::fs::write(&wrong, "not-a-token").expect("a file");
    let stranger = live::providers(&entry("ana", wrong.to_str().expect("a UTF-8 path")));
    let refused = stranger.inboxes[0].inbox().await;
    std::fs::remove_file(wrong).ok();
    assert!(
        matches!(refused, Err(ProviderError::Unauthorized(_))),
        "{refused:?}"
    );
}
