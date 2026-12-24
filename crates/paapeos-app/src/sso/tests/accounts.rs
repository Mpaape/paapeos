//! The accounts of people (ADR 84), against a provider that answers as
//! Google documents it (December 2026): it names itself in every answer,
//! lists its claims without `auth_time`, has no sign-out address, and its
//! token has an address and no groups and no `preferred_username`.

use super::*;

const ANA: &str = "110169484474386276334";
const OTHER: &str = "104527681150022000001";

const PEOPLE: &str = r#"
[people.ana]
role = "operator"
accounts = ["ana@example.com", "ana.work@example.com"]

[people.bo]
role = "member"
accounts = ["bo@example.com"]
"#;

fn roster(raw: &str) -> Roster {
    Roster::from_table(&toml::from_str(raw).unwrap()).unwrap()
}

/// `[auth.oidc]` as the guide for that provider writes it: no group.
fn no_groups() -> SsoConfig {
    let mut config = config();
    config.scopes = vec!["profile".into(), "email".into()];
    config.roles.operator.clear();
    config.roles.viewer.clear();
    config
}

fn lab_of(config: SsoConfig, raw: &str, key: &Signer) -> Lab {
    let mut lab = lab_with(config, &[key]);
    {
        let mut metadata = lock(&lab.provider.metadata);
        metadata.authorization_response_iss_parameter_supported = Some(true);
        metadata.end_session_endpoint = None;
        metadata.backchannel_logout_supported = None;
        metadata.claims_supported = Some(
            "aud email email_verified exp family_name given_name iat iss name picture sub"
                .split(' ')
                .map(str::to_string)
                .collect(),
        );
    }
    lab.sso = lab.sso.with_roster(Arc::new(RwLock::new(roster(raw))));
    lab
}

fn people(lab: &Lab, raw: &str) {
    *lab.sso.roster.write().unwrap() = roster(raw);
}

/// The token such a provider sends for `sub` with `email`, with `verified`
/// as its `email_verified` (left out when null).
fn token_of(
    key: &Signer,
    sub: &'static str,
    email: &'static str,
    verified: Value,
) -> impl Fn(&str) -> String {
    let key = key.clone();
    move |nonce: &str| {
        let mut claims = json!({
            "iss": ISSUER, "azp": CLIENT, "aud": CLIENT, "sub": sub,
            "email": email, "nonce": nonce, "name": "Ana Souza",
            "picture": "https://id.example.com/picture", "given_name": "Ana",
            "iat": NOW, "exp": NOW + 3600,
        });
        if !verified.is_null() {
            claims["email_verified"] = verified.clone();
        }
        key.sign(&claims)
    }
}

async fn audited(lab: &Lab, action: &str) -> Vec<(String, String)> {
    let events = lab.audit.recent(500).await.unwrap();
    events
        .into_iter()
        .filter(|event| event.action == action)
        .map(|event| (event.actor, event.target))
        .collect()
}

#[tokio::test]
async fn a_verified_address_of_the_roster_signs_in_as_that_person() {
    let key = Signer::rsa("k1");
    let lab = lab_of(no_groups(), PEOPLE, &key);
    let ana = round_trip(&lab, 1, token_of(&key, ANA, "Ana@Example.COM", json!(true)))
        .await
        .unwrap();
    assert_eq!(
        (ana.principal.name.as_str(), ana.principal.role),
        ("ana", Role::Operator)
    );
    assert!(ana.of_roster);
    assert_eq!(lab.sso.person_of(&ana.origin).as_deref(), Some("ana"));
    assert!(
        !ana.origin.contains("ana") && !ana.origin.contains(ANA),
        "fingerprints only: {}",
        ana.origin
    );
    assert_eq!(
        identity(&ana.origin),
        Some(format!("{}:{}", lab.sso.provider_id, fingerprint(ANA)))
    );
    assert_eq!(
        audited(&lab, BOUND_ACTION).await,
        [("ana".into(), format!("ana@example.com from {PLACE}"))]
    );
    // Some write the claim as a text.
    let bo = round_trip(
        &lab,
        2,
        token_of(&key, OTHER, "bo@example.com", json!("true")),
    )
    .await
    .unwrap();
    assert_eq!(
        (bo.principal.name.as_str(), bo.principal.role),
        ("bo", Role::Member)
    );
    assert_eq!(
        lab.sso.links(),
        [("ana", "ana@example.com"), ("bo", "bo@example.com")].map(|(person, address)| Link {
            person: person.into(),
            address: address.into(),
            at: NOW + 5,
        })
    );
}

#[tokio::test]
async fn an_address_the_provider_does_not_vouch_for_binds_nothing() {
    let key = Signer::rsa("k1");
    let lab = lab_of(config(), PEOPLE, &key);
    for (n, verified) in [
        json!(false),
        json!(null),
        json!("false"),
        json!("yes"),
        json!(1),
    ]
    .into_iter()
    .enumerate()
    {
        let sent = token_of(&key, ANA, "ana@example.com", verified.clone());
        let refused = round_trip(&lab, n as u8, sent).await;
        assert!(
            matches!(&refused, Err(SsoError::NotVerified(why)) if !why.contains('@')),
            "{verified}: {refused:?}"
        );
    }
    // Nor do groups let in who claims a person's address unproven.
    let with_group = |nonce: &str| {
        let mut claims = good_claims(nonce);
        claims["email"] = json!("ana@example.com");
        key.sign(&claims)
    };
    let refused = round_trip(&lab, 9, with_group).await;
    assert!(matches!(refused, Err(SsoError::NotVerified(_))));
    assert!(lab.sso.links().is_empty());
    assert!(audited(&lab, BOUND_ACTION).await.is_empty());
    let who = audited(&lab, SIGN_IN_ACTION).await;
    assert_eq!(who.len(), 6);
    assert!(who.iter().all(|(actor, _)| actor == "ana@example.com"));
}

#[tokio::test]
async fn an_address_nobody_listed_is_refused_and_not_written_to_the_log() {
    let key = Signer::rsa("k1");
    let mut by_address = no_groups();
    by_address.name_claim = "email".into();
    let lab = lab_of(by_address, PEOPLE, &key);
    let sent = token_of(&key, OTHER, "eve@example.net", json!(true));
    match round_trip(&lab, 1, sent).await {
        Err(error @ SsoError::NotAllowed(_)) => {
            assert!(!error.brief().contains("eve"), "{}", error.brief());
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(
        audited(&lab, SIGN_IN_ACTION).await[0].0,
        "eve@example.net",
        "the audit log says who"
    );
}

#[tokio::test]
async fn the_groups_decide_for_whoever_has_no_account_here() {
    let key = Signer::rsa("k1");
    let lab = lab_of(config(), PEOPLE, &key);
    let alex = round_trip(&lab, 1, |nonce| {
        let mut claims = good_claims(nonce);
        claims["email"] = json!("alex@example.com");
        claims["email_verified"] = json!(false);
        key.sign(&claims)
    })
    .await
    .unwrap();
    assert_eq!(
        (alex.principal.name.as_str(), alex.principal.role),
        ("alex", Role::Operator)
    );
    assert!(!alex.of_roster);
    assert!(lab.sso.person_of(&alex.origin).is_none());
    assert!(lab.sso.still_trusted(&alex.origin, NOW + 5).is_ok());
    let late = NOW + 5 + 7 * 24 * 3600;
    assert!(lab.sso.still_trusted(&alex.origin, late).is_err());
}

#[tokio::test]
async fn the_subject_counts_once_bound_and_unlinking_lets_another_bind() {
    let key = Signer::rsa("k1");
    let lab = lab_of(no_groups(), PEOPLE, &key);
    let first = round_trip(&lab, 1, token_of(&key, ANA, "ana@example.com", json!(true)))
        .await
        .unwrap();
    // The same address on another account of the provider: a mailbox given
    // to somebody else, a domain that changed hands.
    let second = || token_of(&key, OTHER, "ana@example.com", json!(true));
    let refused = round_trip(&lab, 2, second()).await;
    assert!(
        matches!(&refused, Err(SsoError::AccountTaken(why)) if !why.contains('@')),
        "{refused:?}"
    );
    assert_eq!(audited(&lab, SIGN_IN_ACTION).await[0].0, "ana@example.com");
    // The first keeps signing in, whatever address it shows now.
    for (n, email, verified) in [
        (3, "ana@example.com", json!(true)),
        (4, "ana.souza@example.net", json!(true)),
        (5, "ana.souza@example.net", json!(false)),
        (6, "bo@example.com", json!(true)),
    ] {
        let again = round_trip(&lab, n, token_of(&key, ANA, email, verified))
            .await
            .unwrap();
        assert_eq!(again.principal.name, "ana", "{email}");
    }
    // Neither another person's nor another address is unlinked.
    let ops = Principal {
        name: "ops".into(),
        role: Role::Operator,
    };
    for (person, address) in [("bo", "ana@example.com"), ("ana", "ana.work@example.com")] {
        let none = lab.sso.unlink(&ops, person, address, NOW).await;
        assert_eq!(none, Ok(None), "{person} {address}");
    }
    let event = lab.sso.unlink(&ops, "ana", "Ana@example.com", NOW).await;
    assert_eq!(event.unwrap().unwrap().outcome, AuditOutcome::Succeeded);
    assert_eq!(
        audited(&lab, UNLINK_ACTION).await,
        vec![("ops".to_string(), "ana@example.com of ana".to_string()); 2],
        "asked and done"
    );
    assert!(lab.sso.person_of(&first.origin).is_none());
    let new = round_trip(&lab, 7, second()).await.unwrap();
    assert_eq!(new.principal.name, "ana");
    assert!(lab.sso.person_of(&first.origin).is_none());
    let old = round_trip(&lab, 8, token_of(&key, ANA, "ana@example.com", json!(true))).await;
    assert!(matches!(old, Err(SsoError::AccountTaken(_))));
}

#[tokio::test]
async fn a_binding_holds_while_the_roster_has_that_person_with_that_address() {
    let key = Signer::rsa("k1");
    let lab = lab_of(no_groups(), PEOPLE, &key);
    let sent = || token_of(&key, ANA, "ana@example.com", json!(true));
    let ana = round_trip(&lab, 1, sent()).await.unwrap();
    let holds = |raw: &str| {
        people(&lab, raw);
        lab.sso.person_of(&ana.origin).is_some()
    };
    // Another person, another address or another name to read change nothing.
    assert!(holds(&format!(
        "{PEOPLE}[people.cy]\nrole = \"member\"\naccounts = [\"cy@example.com\"]\n"
    )));
    assert!(holds(
        "[people.ana]\nrole = \"operator\"\ndisplay = \"A\"\naccounts = [\"ana@example.com\"]\n"
    ));
    // Their access changed, they were added again, the address was taken
    // out or given to somebody else, they left.
    let ana_with = |more: &str| {
        format!("[people.ana]\nrole = \"operator\"\naccounts = [\"ana@example.com\"]\n{more}")
    };
    assert!(!holds(&ana_with("access_generation = 3\n")));
    assert!(!holds(&ana_with("generation = 3\n")));
    assert!(!holds("[people.ana]\nrole = \"operator\"\n"));
    assert!(!holds(
        "[people.ana]\nrole = \"operator\"\n[people.bo]\nrole = \"member\"\naccounts = [\"ana@example.com\"]\n"
    ));
    assert!(!holds("[people.bo]\nrole = \"member\"\n"));
    assert!(lab.sso.links().is_empty());
    // A binding that does not hold stands in nobody's way.
    people(
        &lab,
        "[people.bo]\nrole = \"member\"\naccounts = [\"ana@example.com\"]\n",
    );
    let bo = round_trip(
        &lab,
        2,
        token_of(&key, OTHER, "ana@example.com", json!(true)),
    )
    .await
    .unwrap();
    assert_eq!(bo.principal.name, "bo");
    // It is forgotten when the settings are applied, and does not come back
    // with the address.
    assert_eq!(lab.sso.forget_unlisted().await, Ok(true));
    assert_eq!(lab.sso.forget_unlisted().await, Ok(false));
    let kept = lab.audit.keys("sso/accounts/").await.unwrap();
    assert_eq!(kept.len(), 1, "{kept:?}");
    assert!(kept[0].ends_with(&fingerprint(OTHER)));
    assert!(!holds(PEOPLE));
}

#[tokio::test]
async fn a_binding_outlives_a_restart_and_not_another_provider() {
    let key = Signer::rsa("k1");
    let lab = lab_of(no_groups(), PEOPLE, &key);
    let ana = round_trip(&lab, 1, token_of(&key, ANA, "ana@example.com", json!(true)))
        .await
        .unwrap();
    let restarted = |config: SsoConfig| {
        Sso::new(
            config,
            lab.provider.clone(),
            lab.audit.clone(),
            lab.audit.clone(),
        )
        .with_roster(Arc::new(RwLock::new(roster(PEOPLE))))
    };
    let same = restarted(no_groups());
    same.recall_accounts().await.unwrap();
    assert_eq!(same.person_of(&ana.origin).as_deref(), Some("ana"));
    // Groups listed since then are nothing to a person of the roster.
    let with_groups = restarted(config());
    with_groups.recall_accounts().await.unwrap();
    assert!(with_groups.person_of(&ana.origin).is_some());
    let mut elsewhere = no_groups();
    elsewhere.client_id = "another-client".into();
    let elsewhere = restarted(elsewhere);
    elsewhere.recall_accounts().await.unwrap();
    assert!(elsewhere.person_of(&ana.origin).is_none());
    assert!(elsewhere.links().is_empty());
}

#[tokio::test]
async fn the_userinfo_answer_vouches_only_for_the_address_it_names() {
    let key = Signer::rsa("k1");
    let mut config = no_groups();
    config.userinfo = true;
    let lab = lab_of(config, PEOPLE, &key);
    let says = |userinfo: Value| {
        *lock(&lab.provider.userinfo) = Some(serde_json::from_value(userinfo).unwrap());
    };
    // The token names one address without a word on it; userinfo vouches for
    // another.
    says(json!({"sub": ANA, "email": "eve@example.net", "email_verified": true}));
    let sent = || token_of(&key, ANA, "ana@example.com", json!(null));
    let refused = round_trip(&lab, 1, sent()).await;
    assert!(matches!(refused, Err(SsoError::NotVerified(_))));
    // What the signed token says wins.
    says(json!({"sub": ANA, "email": "ana@example.com", "email_verified": true}));
    let denied = token_of(&key, ANA, "ana@example.com", json!(false));
    let refused = round_trip(&lab, 2, denied).await;
    assert!(matches!(refused, Err(SsoError::NotVerified(_))));
    assert_eq!(
        round_trip(&lab, 3, sent()).await.unwrap().principal.name,
        "ana"
    );
}

#[tokio::test]
async fn a_back_channel_logout_ends_a_persons_session_too() {
    let key = Signer::rsa("k1");
    let lab = lab_of(no_groups(), PEOPLE, &key);
    let ana = round_trip(&lab, 1, token_of(&key, ANA, "ana@example.com", json!(true)))
        .await
        .unwrap();
    let mut claims = logout_claims();
    claims["sub"] = json!(ANA);
    claims.as_object_mut().unwrap().remove("sid");
    let header = json!({"alg": "RS256", "kid": "k1", "typ": "logout+jwt"});
    let token = key.sign_with_header(&header, &claims);
    let target = lab.sso.logout_target(&token, PLACE, NOW).await.unwrap();
    assert!(target.matches(&ana.origin));
    assert!(!target.matches(&ana.origin.replace(&fingerprint(ANA), &fingerprint(OTHER))));
}

#[tokio::test]
async fn a_provider_that_never_says_when_is_not_asked_to_authenticate_again() {
    let key = Signer::rsa("k1");
    let lab = lab_of(no_groups(), PEOPLE, &key);
    assert_eq!(lab.sso.says_when(NOW).await, Ok(false));
    let refused = lab
        .sso
        .begin_fresh(&secrets(1), "/device".into(), false, PLACE, NOW)
        .await;
    assert!(matches!(refused, Err(SsoError::NoProof)), "{refused:?}");
    // One that lists the claim, or lists none, is.
    for claims in [Some(vec!["sub".to_string(), "auth_time".to_string()]), None] {
        let lab = lab_with(config(), &[&key]);
        lock(&lab.provider.metadata).claims_supported = claims;
        assert_eq!(lab.sso.says_when(NOW).await, Ok(true));
    }
}

/// Asks the holder of `origin` to confirm at `NOW`, and comes back with
/// `token` at `then`.
async fn confirmed(
    lab: &Lab,
    n: u8,
    origin: &str,
    token: impl FnOnce(&str) -> String,
    then: u64,
) -> (String, Result<SignedIn, SsoError>) {
    let s = secrets(n);
    let started = lab
        .sso
        .begin_confirm(&s, "/device?code=X".into(), false, PLACE, origin, NOW)
        .await
        .unwrap();
    let code = format!("confirm-{n}");
    lab.provider.answer(&code, token(&s.nonce));
    let callback = Callback {
        state: Some(s.state.clone()),
        code: Some(code),
        error: None,
        iss: Some(ISSUER.to_string()),
    };
    let result = lab.sso.finish(&callback, Some(&s.state), PLACE, then).await;
    (started.authorization_url, result)
}

#[tokio::test]
async fn choosing_the_same_account_again_is_a_proof_only_where_the_owner_said_so() {
    let key = Signer::rsa("k1");
    let mut config = no_groups();
    config.confirm = Confirm::Session;
    let lab = lab_of(config, PEOPLE, &key);
    let sent = || token_of(&key, ANA, "ana@example.com", json!(true));
    let ana = round_trip(&lab, 1, sent()).await.unwrap();
    assert!(
        !lab.sso.fresh(&ana.origin, NOW + 5),
        "a sign-in is no proof"
    );

    let (url, back) = confirmed(&lab, 2, &ana.origin, sent(), NOW + 20).await;
    assert_eq!(query_param(&url, "prompt"), "select_account");
    assert!(!url.contains("max_age="), "{url}");
    let back = back.unwrap();
    assert_eq!(back.next, "/device?code=X");
    assert!(lab.sso.person_of(&back.origin).is_some());
    assert!(lab.sso.fresh(&back.origin, NOW + 20 + FRESH_FOR - 1));
    assert!(!lab.sso.fresh(&back.origin, NOW + 20 + FRESH_FOR));

    // Somebody else at that browser, though they are a person here too.
    let bo = token_of(&key, OTHER, "bo@example.com", json!(true));
    let (_, other) = confirmed(&lab, 3, &ana.origin, bo, NOW + 20).await;
    assert_eq!(
        other,
        Err(SsoError::OtherAccount {
            next: "/device?code=X".into()
        })
    );
    assert_eq!(lab.sso.links().len(), 1, "and nothing was bound");
    // Five minutes to come back, and not a second longer.
    let in_time = NOW + FRESH_FOR - 1;
    assert!(confirmed(&lab, 4, &ana.origin, sent(), in_time)
        .await
        .1
        .is_ok());
    let late = confirmed(&lab, 5, &ana.origin, sent(), NOW + FRESH_FOR).await;
    assert!(matches!(late.1, Err(SsoError::State(_))), "{:?}", late.1);

    // The default takes no such proof, also one given before.
    let strict = Sso::new(
        no_groups(),
        lab.provider.clone(),
        lab.audit.clone(),
        lab.audit.clone(),
    );
    assert!(!strict.fresh(&back.origin, NOW + 21));
}

#[tokio::test]
async fn another_account_can_be_chosen_after_a_refusal() {
    let key = Signer::rsa("k1");
    let lab = lab_of(no_groups(), PEOPLE, &key);
    let started = lab
        .sso
        .begin_choosing(&secrets(1), "/".into(), false, PLACE, NOW)
        .await
        .unwrap();
    let url = started.authorization_url;
    assert_eq!(query_param(&url, "prompt"), "select_account");
    assert!(!url.contains("max_age="), "{url}");
}
