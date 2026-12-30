use super::*;

const CHALLENGE: &str = "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM";
const BACK: &str = "https://models.home.example.org/callback";

fn apps(more: &str) -> OpenIdProvider {
    toml::from_str(&format!(
        "[clients.models]\nsecret_file = \"/run/secrets/models\"\nredirect_uris = [\"{BACK}\"]\n\
         sign_out_uris = [\"https://models.home.example.org/\"]\nlink = \"models\"\n{more}"
    ))
    .unwrap()
}

/// A good request with `changed` over it; an empty value leaves one out.
fn sent(changed: &[(&str, &str)]) -> Vec<(String, String)> {
    let mut all = vec![
        ("client_id", "models"),
        ("redirect_uri", BACK),
        ("response_type", "code"),
        ("scope", "openid profile email groups offline_access"),
        ("state", "s"),
        ("nonce", "n"),
        ("code_challenge", CHALLENGE),
        ("code_challenge_method", "S256"),
    ];
    all.retain(|(name, _)| !changed.iter().any(|(other, _)| other == name));
    all.extend(changed.iter().filter(|(_, value)| !value.is_empty()));
    all.into_iter()
        .map(|(name, value)| (name.to_string(), value.to_string()))
        .collect()
}

#[test]
fn a_good_request_is_read_whole() {
    let apps = apps("");
    apps.validate().unwrap();
    let asked = sent(&[]);
    let request = apps.read(&asked).unwrap();
    assert_eq!((request.state, request.nonce), (Some("s"), Some("n")));
    assert_eq!(request.scopes.names(), Scopes::ALL);
    assert!(!request.silent && !request.again);
    let asked = sent(&[("prompt", "login"), ("scope", "openid")]);
    let request = apps.read(&asked).unwrap();
    assert!(request.again);
    assert_eq!(request.scopes.names(), ["openid"]);
}

#[test]
fn nobody_is_sent_to_an_address_that_is_not_the_application_s() {
    let apps = apps("");
    for (changed, unknown) in [
        (("client_id", "other"), Unknown::Client),
        (("client_id", ""), Unknown::Client),
        (("redirect_uri", ""), Unknown::Address),
        (("redirect_uri", "https://evil.example/"), Unknown::Address),
        (
            (
                "redirect_uri",
                "https://models.home.example.org/callback?x=1",
            ),
            Unknown::Address,
        ),
        (
            ("redirect_uri", "https://MODELS.home.example.org/callback"),
            Unknown::Address,
        ),
    ] {
        let asked = sent(&[changed]);
        assert_eq!(
            apps.read(&asked),
            Err(Refused::Here(unknown)),
            "{changed:?}"
        );
    }
    for name in ["client_id", "redirect_uri"] {
        let mut asked = sent(&[]);
        let again = asked.iter().find(|(known, _)| known == name).unwrap();
        asked.push(again.clone());
        assert!(matches!(apps.read(&asked), Err(Refused::Here(_))), "{name}");
    }
}

#[test]
fn what_is_wrong_is_told_to_the_application() {
    let apps = apps("");
    for (changed, expected) in [
        (("response_type", ""), "invalid_request"),
        (("response_type", "token"), "unsupported_response_type"),
        (
            ("response_type", "code id_token"),
            "unsupported_response_type",
        ),
        (("response_mode", "fragment"), "invalid_request"),
        (("scope", "email"), "invalid_scope"),
        (("scope", ""), "invalid_scope"),
        (("code_challenge", ""), "invalid_request"),
        (("code_challenge", "short"), "invalid_request"),
        (("code_challenge_method", ""), "invalid_request"),
        (("code_challenge_method", "plain"), "invalid_request"),
        (("prompt", "none login"), "invalid_request"),
        (("max_age", "-1"), "invalid_request"),
        (("request", "x"), "request_not_supported"),
        (("request_uri", "x"), "request_uri_not_supported"),
    ] {
        let asked = sent(&[changed]);
        let Err(Refused::There {
            redirect_uri,
            state,
            error,
            ..
        }) = apps.read(&asked)
        else {
            panic!("{changed:?} was taken");
        };
        assert_eq!(error, expected, "{changed:?}");
        assert_eq!((redirect_uri, state), (BACK, Some("s")));
    }
    let mut twice = sent(&[]);
    twice.push(("scope".into(), "openid".into()));
    assert!(matches!(
        apps.read(&twice),
        Err(Refused::There {
            error: "invalid_request",
            ..
        })
    ));
}

#[test]
fn the_shorter_of_two_times_counts() {
    let lasts = |more: &str, max_age: &str| {
        let apps = apps(more);
        let asked = sent(&[("max_age", max_age)]);
        let request = apps.read(&asked).unwrap();
        request.client.proof_lasts(&request)
    };
    assert_eq!(lasts("", ""), Some(12 * 3600));
    assert_eq!(lasts("", "60"), Some(60));
    assert_eq!(lasts("ask_again_hours = 0", "60"), Some(0));
    assert_eq!(lasts("second_factor = false", ""), None);
    assert_eq!(lasts("second_factor = false", "60"), Some(60));
    assert_eq!(
        lasts("second_factor = false\nask_again_hours = 2", ""),
        Some(7200)
    );
}

#[test]
fn a_browser_goes_on_only_to_an_address_that_was_written() {
    let apps = apps("");
    let home = "https://models.home.example.org/";
    assert!(apps.may_go_on_to(None, home));
    assert!(apps.may_go_on_to(Some("models"), home));
    assert!(!apps.may_go_on_to(Some("other"), home));
    assert!(!apps.may_go_on_to(None, BACK));
}

#[test]
fn mistakes_are_named() {
    let good =
        "secret_file = \"/s\"\nredirect_uris = [\"https://a.example.org/cb\"]\nlink = \"a\"\n";
    let of = |text: &str| {
        let read: Result<OpenIdProvider, _> = toml::from_str(&format!("[clients.a]\n{text}"));
        read.map_err(|error| error.to_string())
            .and_then(|apps| apps.validate())
    };
    of(good).unwrap();
    of(&good.replace("https://a.example.org", "http://localhost:8080")).unwrap();
    of(&good.replace("https://a.example.org", "http://[::1]:8080")).unwrap();
    for (from, to, named) in [
        ("link = \"a\"", "", "exactly one"),
        (
            "link = \"a\"",
            "link = \"a\"\nservice = \"b\"",
            "exactly one",
        ),
        (
            "link = \"a\"",
            "link = \"a\"\nask_again_hours = 721",
            "ask_again_hours",
        ),
        ("link = \"a\"", "link = \"a\"\nsecret = \"x\"", "secret"),
        ("secret_file = \"/s\"", "", "secret_file"),
        ("[\"https://a.example.org/cb\"]", "[]", "redirect_uris"),
    ] {
        let error = of(&good.replace(from, to)).expect_err(to);
        assert!(error.contains(named), "{to}: {error}");
    }
    for address in [
        "http://a.example.org/cb",
        "https://*.example.org/cb",
        "https://user@a.example.org/cb",
        "https://a.example.org/cb#x",
        "https://a.example.org:port/cb",
        "https:///cb",
        "a.example.org/cb",
        "app://callback",
        "https://a.example.org/c b",
    ] {
        let error = of(&good.replace("https://a.example.org/cb", address)).expect_err(address);
        assert!(error.contains("redirect_uris"), "{address}: {error}");
    }
}
