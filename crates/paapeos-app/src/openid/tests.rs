use super::keys::{SHOWN_FOR, SIGNS_FOR};
use super::*;
use openidconnect::core::{
    CoreClient, CoreIdToken, CoreIdTokenVerifier, CoreJsonWebKeySet, CoreProviderMetadata,
};
use openidconnect::{ClientId, ClientSecret, IssuerUrl, Nonce};
use paapeos_core::model::Role;
use paapeos_store::MemoryStore;
use serde_json::Value;

const ISSUER: &str = "https://paapeos.home.example.org";
const BACK: &str = "https://models.home.example.org/callback";
const VERIFIER: &str = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
const NOW: u64 = 1_800_000_000;

fn secret(id: &str) -> String {
    format!("{id}-0123456789abcdef0123456789abcdef")
}

fn provider(store: &Arc<MemoryStore>) -> OpenId {
    let clients: OpenIdProvider = toml::from_str(&format!(
        "[clients.models]\nname = \"Models\"\nsecret_file = \"/x\"\nredirect_uris = [\"{BACK}\"]\nlink = \"models\"\n\
         [clients.code]\nsecret_file = \"/x\"\nredirect_uris = [\"{BACK}\"]\nlink = \"code\"\n"
    ))
    .unwrap();
    let secrets = ["models", "code"].map(|id| (id.to_string(), secret(id)));
    OpenId::new(
        &format!("{ISSUER}/"),
        clients,
        &secrets.into(),
        store.clone(),
        store.clone(),
    )
    .unwrap()
}

fn grant(session: &str) -> Grant {
    Grant {
        session: session.into(),
        client: "models".into(),
        redirect_uri: BACK.into(),
        challenge: challenge_of(VERIFIER),
        nonce: Some("the nonce".into()),
        scopes: Scopes {
            profile: true,
            email: true,
            groups: true,
        },
        proved_at: NOW - 60,
        with_code: true,
        place: "192.0.2.7".into(),
    }
}

const ANA: Person<'static> = Person {
    name: "ana",
    generation: 7,
    shown: "Ana Souza",
    role: Role::Member,
    email: Some("ana@example.org"),
};

fn redeem(provider: &OpenId, code: &str, now: u64) -> Result<Redeemed, TokenError> {
    let who = ("models", secret("models"));
    provider.redeem((who.0, &who.1), code, BACK, VERIFIER, now)
}

fn why(result: Result<Redeemed, TokenError>) -> TokenError {
    result.err().expect("it was refused")
}

#[test]
fn a_secret_is_long_and_reads_the_same_however_it_is_sent() {
    let clients: OpenIdProvider = toml::from_str(&format!(
        "[clients.a]\nsecret_file = \"/x\"\nredirect_uris = [\"{BACK}\"]\nlink = \"a\"\n"
    ))
    .unwrap();
    let with = |secret: Option<&str>| {
        let store = Arc::new(MemoryStore::default());
        let secrets = secret.map(|secret| ("a".to_string(), secret.to_string()));
        OpenId::new(
            ISSUER,
            clients.clone(),
            &secrets.into_iter().collect(),
            store.clone(),
            store,
        )
        .map(drop)
    };
    with(Some("0123456789abcdef0123456789abcdef\n")).unwrap();
    for bad in [
        None,
        Some("short"),
        Some("0123456789abcdef 123456789abcdef"),
        Some("0123456789abcdef%123456789abcdef"),
        Some("0123456789abcdef+123456789abcdef"),
    ] {
        let error = with(bad).unwrap_err();
        assert!(error.contains("clients.a.secret_file"), "{error}");
        assert!(!error.contains("0123456789abcdef"), "{error}");
    }
}

#[test]
fn a_code_is_spent_once_and_within_a_minute() {
    let provider = provider(&Arc::default());
    let code = provider.code(grant("s"), NOW).unwrap();
    let unknown = why(redeem(&provider, "another", NOW));
    assert_eq!(unknown.slug(), "invalid_grant");
    let good = redeem(&provider, &code, NOW + CODE_FOR).unwrap_or_else(|e| panic!("{e:?}"));
    assert_eq!(good.grant, grant("s"));
    assert_eq!(
        why(redeem(&provider, &code, NOW)),
        TokenError::Grant("a code that was used before")
    );
    let late = provider.code(grant("s"), NOW).unwrap();
    assert_eq!(
        why(redeem(&provider, &late, NOW + CODE_FOR + 1)),
        TokenError::Grant("a code older than a minute")
    );
}

#[test]
fn a_code_is_of_one_application_one_address_and_one_browser() {
    let provider = provider(&Arc::default());
    let (models, code) = (secret("models"), secret("code"));
    for (who, back, verifier, slug) in [
        (("models", code.as_str()), BACK, VERIFIER, "invalid_client"),
        (("other", models.as_str()), BACK, VERIFIER, "invalid_client"),
        (("code", code.as_str()), BACK, VERIFIER, "invalid_grant"),
        (
            ("models", models.as_str()),
            "https://models.home.example.org/",
            VERIFIER,
            "invalid_grant",
        ),
        (("models", models.as_str()), BACK, "", "invalid_grant"),
        (
            ("models", models.as_str()),
            BACK,
            "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXX",
            "invalid_grant",
        ),
    ] {
        let given = provider.code(grant("s"), NOW).unwrap();
        let error = why(provider.redeem(who, &given, back, verifier, NOW));
        assert_eq!(error.slug(), slug, "{who:?} {back} {verifier}");
        // Whoever knows a secret and gets the rest wrong has spent it; whoever
        // knows none has not.
        let after = redeem(&provider, &given, NOW);
        assert_eq!(after.is_ok(), slug == "invalid_client");
    }
}

#[test]
fn the_oldest_gives_way() {
    let provider = provider(&Arc::default());
    let another = provider.code(grant("another"), NOW).unwrap();
    let first = provider.code(grant("s"), NOW).unwrap();
    for _ in 0..KEPT_PER_SESSION {
        provider.code(grant("s"), NOW).unwrap();
    }
    assert_eq!(
        why(redeem(&provider, &first, NOW)),
        TokenError::Grant("a code that is not known")
    );
    // One session does not push out another's.
    assert!(redeem(&provider, &another, NOW).is_ok());
}

#[tokio::test]
async fn the_answer_is_read_by_a_client_of_the_protocol() {
    let store = Arc::new(MemoryStore::default());
    let provider = provider(&store);
    let now = time::now_unix();
    let metadata: CoreProviderMetadata =
        serde_json::from_value(provider.discovery().unwrap()).unwrap();
    assert_eq!(metadata.issuer().as_str(), ISSUER);
    let keys: CoreJsonWebKeySet =
        serde_json::from_value(provider.keys(now).await.unwrap()).unwrap();
    assert_eq!(keys.keys().len(), 1);

    let code = provider.code(grant("s"), now).unwrap();
    let redeemed = redeem(&provider, &code, now).unwrap_or_else(|e| panic!("{e:?}"));
    let answer = provider.enter(redeemed, &ANA, now).await.unwrap();
    assert_eq!(answer["token_type"].as_str().unwrap(), "bearer");
    assert_eq!(answer["scope"], "openid profile email groups");
    let id: CoreIdToken = answer["id_token"].as_str().unwrap().parse().unwrap();
    let verifier = CoreIdTokenVerifier::new_confidential_client(
        ClientId::new("models".into()),
        ClientSecret::new(secret("models")),
        IssuerUrl::new(ISSUER.into()).unwrap(),
        keys,
    );
    let claims = id.claims(&verifier, &Nonce::new("the nonce".into()));
    let claims = claims.unwrap();
    assert_eq!(claims.subject().as_str(), "ana#7");
    assert_eq!(claims.email().unwrap().as_str(), "ana@example.org");
    assert_eq!(claims.email_verified(), Some(true));
    assert_eq!(claims.preferred_username().unwrap().as_str(), "ana");
    assert_eq!(claims.auth_method_refs().unwrap()[0].as_str(), METHOD_CODE);
    assert!(claims.access_token_hash().is_some());
    assert!(id.claims(&verifier, &Nonce::new("another".into())).is_err());
    // `CoreClient` takes the document of discovery whole.
    let client = CoreClient::from_provider_metadata(metadata, ClientId::new("models".into()), None);
    assert!(client.user_info_url().is_some());

    let access = answer["access_token"].as_str().unwrap();
    let read = provider.reads(access, now + TOKEN_FOR).unwrap();
    let who = provider.who(&read, &ANA).unwrap();
    assert_eq!(who["sub"], "ana#7");
    assert_eq!(who["name"], "Ana Souza");
    assert_eq!(who["groups"], serde_json::json!(["member"]));
    assert_eq!(provider.reads(access, now + TOKEN_FOR + 1), None);
    assert_eq!(provider.reads(&code, now), None);

    let events = AuditLog::recent(store.as_ref(), 10).await.unwrap();
    assert_eq!(events.len(), 1);
    assert_eq!(
        (events[0].actor.as_str(), events[0].action.as_str()),
        ("ana", ENTER_ACTION)
    );
    assert_eq!(events[0].target, "Models (models) from 192.0.2.7");
}

#[tokio::test]
async fn an_application_is_told_what_it_asked_and_no_more() {
    let provider = provider(&Arc::default());
    let mut asked = grant("s");
    asked.scopes = Scopes::default();
    let who = provider.who(&asked, &ANA).unwrap();
    assert_eq!(who, serde_json::json!({ "sub": "ana#7" }));
    asked.scopes.email = true;
    let nameless = Person { email: None, ..ANA };
    let who = provider.who(&asked, &nameless).unwrap();
    assert_eq!(who, serde_json::json!({ "sub": "ana#7" }));
}

#[tokio::test]
async fn a_code_that_comes_twice_ends_what_came_of_it() {
    let store = Arc::new(MemoryStore::default());
    let provider = provider(&store);
    let enter = |now| {
        let provider = &provider;
        async move {
            let code = provider.code(grant("s"), now).unwrap();
            let redeemed = redeem(provider, &code, now).unwrap_or_else(|e| panic!("{e:?}"));
            let answer = provider.enter(redeemed, &ANA, now).await.unwrap();
            (code, answer["access_token"].as_str().unwrap().to_string())
        }
    };
    let (_, other) = enter(NOW).await;
    let (code, access) = enter(NOW).await;
    assert!(provider.reads(&access, NOW).is_some());
    assert!(redeem(&provider, &code, NOW + 600).is_err());
    assert_eq!(provider.reads(&access, NOW), None);
    assert!(provider.reads(&other, NOW).is_some());

    // The copy comes before the first answer is ready.
    let code = provider.code(grant("s"), NOW).unwrap();
    let redeemed = redeem(&provider, &code, NOW).unwrap_or_else(|e| panic!("{e:?}"));
    assert!(redeem(&provider, &code, NOW).is_err());
    let answer = provider.enter(redeemed, &ANA, NOW).await;
    assert_eq!(answer.unwrap_err().slug(), "invalid_grant");
}

#[tokio::test]
async fn keys_are_replaced_and_the_one_before_is_shown_for_a_day() {
    let store = Arc::new(MemoryStore::default());
    let ids = |keys: Value| -> Vec<String> {
        let keys = keys["keys"].as_array().unwrap().clone();
        for key in &keys {
            assert_eq!(
                (key["kty"].as_str(), key["d"].as_str()),
                (Some("RSA"), None)
            );
        }
        keys.iter()
            .map(|key| key["kid"].as_str().unwrap().to_string())
            .collect()
    };
    let one = provider(&store);
    let first = ids(one.keys(NOW).await.unwrap());
    assert_eq!(first.len(), 1);
    assert_eq!(ids(one.keys(NOW + SIGNS_FOR - 1).await.unwrap()), first);
    // They outlive a restart.
    let two = provider(&store);
    assert_eq!(ids(two.keys(NOW + 1).await.unwrap()), first);
    let next = NOW + SIGNS_FOR;
    let both = ids(two.keys(next).await.unwrap());
    assert_eq!(both.len(), 2);
    assert_eq!(both[1], first[0]);
    let after = ids(two.keys(next + SHOWN_FOR).await.unwrap());
    assert_eq!(after, both[..1]);
}

/// A machine whose clock was wrong for a while: what was made then is no
/// younger than it is old.
#[tokio::test]
async fn what_a_clock_that_was_ahead_made_does_not_last_until_then() {
    let store = Arc::new(MemoryStore::default());
    let provider = provider(&store);
    let ahead = NOW + 100 * SIGNS_FOR;
    let names = |keys: Value| -> Vec<String> {
        let keys = keys["keys"].as_array().unwrap().clone();
        keys.iter()
            .map(|key| key["kid"].as_str().unwrap().to_string())
            .collect()
    };
    let wrong = names(provider.keys(ahead).await.unwrap());
    let code = provider.code(grant("s"), ahead).unwrap();
    let spent = provider.code(grant("s"), ahead).unwrap();
    let redeemed = redeem(&provider, &spent, ahead).unwrap_or_else(|e| panic!("{e:?}"));
    let answer = provider.enter(redeemed, &ANA, ahead).await.unwrap();
    let access = answer["access_token"].as_str().unwrap();

    assert!(redeem(&provider, &code, NOW).is_err());
    assert_eq!(provider.reads(access, NOW), None);
    let now = names(provider.keys(NOW).await.unwrap());
    assert_eq!(now.len(), 2);
    assert_eq!(now[1], wrong[0]);
    let later = names(provider.keys(NOW + SHOWN_FOR).await.unwrap());
    assert_eq!(later, now[..1]);
    // A step back of a second changes nothing.
    let code = provider.code(grant("s"), NOW).unwrap();
    assert!(redeem(&provider, &code, NOW - 1).is_ok());
}

#[tokio::test]
async fn refusals_are_recorded_within_limits_and_repeat_nothing_that_was_sent() {
    let store = Arc::new(MemoryStore::default());
    let provider = provider(&store);
    for _ in 0..100 {
        let sent = "<b>made up</b>";
        provider
            .refused(
                "nobody",
                sent,
                "192.0.2.7",
                "a secret that is not right",
                NOW,
            )
            .await;
    }
    let events = AuditLog::recent(store.as_ref(), 1_000).await.unwrap();
    assert_eq!(events.len(), 11);
    let first = events.last().unwrap();
    assert_eq!(first.action, REFUSED_ACTION);
    assert!(events.iter().all(|event| !event.target.contains("made up")));
    assert!(first.target.contains("an unknown application"));
}

#[test]
fn the_last_code_of_an_app_is_known_by_its_session() {
    let provider = provider(&Arc::default());
    assert_eq!(provider.proved_at("s"), None);
    provider.proved("s", NOW);
    provider.proved("s", NOW + 5);
    assert_eq!(provider.proved_at("s"), Some(NOW + 5));
    for number in 0..PROVED {
        provider.proved(&format!("s{number}"), NOW + 10);
    }
    assert_eq!(provider.proved_at("s"), None, "the oldest gives way");
    assert_eq!(provider.proved.lock().unwrap().len(), PROVED);
}
