use super::*;
use crate::sections::SectionDeclaration;

const HTTP: &str = include_str!("fixtures/http.toml");
const LINK: &str = include_str!("fixtures/link.toml");
const NATIVE: &str = include_str!("fixtures/native.toml");

fn refused(text: &str) -> ManifestError {
    Manifest::from_toml(text).expect_err("the manifest must be refused")
}

/// The manifest with `from` replaced by `to` once; panics when `from` is
/// not in it, so a test cannot pass by editing nothing. Line ends are made
/// `\n` first: a checkout on Windows may give the fixtures `\r\n`.
fn edit(text: &str, from: &str, to: &str) -> String {
    let text = text.replace("\r\n", "\n");
    assert!(text.contains(from), "{from:?} is not in the fixture");
    text.replacen(from, to, 1)
}

fn assert_refused(text: &str, field: &str, rule: &ManifestRule) {
    let error = refused(text);
    assert_eq!(
        (error.field.as_str(), &error.rule),
        (field, rule),
        "{error}"
    );
    assert!(error
        .to_string()
        .starts_with(&format!("manifest field {field} ")));
}

#[test]
fn the_fixtures_are_valid() {
    let http = Manifest::from_toml(HTTP).unwrap();
    assert_eq!(http.app.id.as_str(), "personal-finance");
    assert_eq!(http.widgets.len(), 3);
    assert!(!http.action("archive").unwrap().params[1].required);
    assert!(http.offers(Level::Search));
    assert_eq!(
        http.app.names.pick(&http.app.name, "pt-BR"),
        "Finanças pessoais"
    );
    assert_eq!(
        http.app.names.pick(&http.app.name, "de"),
        "Personal finance"
    );
    Manifest::from_toml(LINK).unwrap();
    Manifest::from_toml(NATIVE).unwrap();
}

#[test]
fn the_wire_form_is_the_same_structure_in_json() {
    let manifest = Manifest::from_toml(HTTP).unwrap();
    let json = serde_json::to_vec(&manifest).unwrap();
    assert_eq!(Manifest::from_json(&json).unwrap(), manifest);
}

#[test]
fn the_repository_examples_are_valid() {
    for text in [
        include_str!("../../../../../examples/widgets/personal-finance/paapeos-app.toml"),
        include_str!("../../../../../examples/widgets/router-admin/paapeos-app.toml"),
        include_str!("../../../../../examples/widgets/rss-reader/paapeos-app.toml"),
    ] {
        Manifest::from_toml(text).unwrap();
    }
}

#[test]
fn only_known_manifest_versions_are_read() {
    let text = edit(HTTP, "manifest_version = 1", "manifest_version = 2");
    assert_refused(
        &text,
        "manifest_version",
        &ManifestRule::UnsupportedVersion { found: 2 },
    );
}

#[test]
fn unknown_and_missing_keys_are_syntax_errors_that_name_the_key() {
    let unknown = edit(HTTP, "[permissions]", "[permissions]\nadmin = true");
    assert_refused(&unknown, "permissions.admin", &ManifestRule::UnknownKey);
    let deep = edit(HTTP, "max_length = 64", "max_length = 64\nsecret = true");
    assert_refused(
        &deep,
        "actions.0.params.0.secret",
        &ManifestRule::UnknownKey,
    );
    let json = br#"{"manifest_version": 1, "app": {}, "entry": {}, "extra": 1}"#;
    assert!(Manifest::from_json(json).is_err());
    let missing = edit(LINK, "section = \"apps\"\n", "");
    assert!(matches!(refused(&missing).rule, ManifestRule::Syntax(m) if m.contains("section")));
    let unknown_capability = edit(HTTP, "reads = [\"machines\"]", "reads = [\"root\"]");
    assert_eq!(refused(&unknown_capability).field, "permissions.reads[0]");
    let unknown_level = edit(LINK, "\"health\"]", "\"health\", \"root\"]");
    assert_refused(
        &unknown_level,
        "app.levels[2]",
        &ManifestRule::OneOf("a value this paapeOS knows"),
    );
}

#[test]
fn ids_are_slugs() {
    for bad in ["Personal", "../../etc", "a", "x y", "-x", "finance\u{0}"] {
        let text = edit(HTTP, "id = \"personal-finance\"", &format!("id = {bad:?}"));
        assert!(
            matches!(refused(&text).rule, ManifestRule::Syntax(_)),
            "{bad}"
        );
    }
    let widget = edit(HTTP, "id = \"bills\"", "id = \"Bills!\"");
    assert!(matches!(refused(&widget).rule, ManifestRule::Syntax(_)));
}

#[test]
fn texts_are_bounded_and_without_control_characters() {
    let long = "x".repeat(121);
    assert_refused(
        &edit(
            HTTP,
            "name = \"Personal finance\"",
            &format!("name = \"{long}\""),
        ),
        "app.name",
        &ManifestRule::Length { min: 1, max: 120 },
    );
    assert_refused(
        &edit(HTTP, "name = \"Personal finance\"", "name = \"   \""),
        "app.name",
        &ManifestRule::Length { min: 1, max: 120 },
    );
    assert_refused(
        &edit(
            HTTP,
            "pt = \"Finanças pessoais\"",
            "pt = \"Finanças\\u001b[31m\"",
        ),
        "app.names.pt",
        &ManifestRule::Control,
    );
    assert_refused(
        &edit(
            HTTP,
            "name = \"Personal finance\"",
            "name = \"\\u202Efdp.ecnanif\"",
        ),
        "app.name",
        &ManifestRule::Control,
    );
    assert_refused(
        &edit(HTTP, "title = \"Budget\"", "title = \"\""),
        "widgets[1].title",
        &ManifestRule::Length { min: 1, max: 120 },
    );
    assert_refused(
        &edit(HTTP, "label = \"Bill\"", "label = \"Bill\\u0000\""),
        "actions[0].params[0].label",
        &ManifestRule::Control,
    );
}

#[test]
fn addresses_are_http_or_https_without_credentials() {
    for bad in [
        "javascript:alert(1)",
        "file:///etc/passwd",
        "https://user:pass@example.com",
        "https://",
        "http://exa mple.com",
        "ftp://example.com",
    ] {
        assert_refused(
            &edit(
                HTTP,
                "homepage = \"https://finance.example.com\"",
                &format!("homepage = {bad:?}"),
            ),
            "app.homepage",
            &ManifestRule::Url,
        );
        assert_refused(
            &edit(
                LINK,
                "url = \"https://wiki.example.com\"",
                &format!("url = {bad:?}"),
            ),
            "entry.url",
            &ManifestRule::Url,
        );
    }
}

#[test]
fn health_paths_cannot_leave_the_app() {
    for bad in [
        "healthz",
        "/../admin",
        "//evil.example.com/x",
        "/a?b=c",
        "/a#b",
        "/a\\b",
        "/a b",
    ] {
        assert_refused(
            &edit(LINK, "path = \"/healthz\"", &format!("path = {bad:?}")),
            "health.path",
            &ManifestRule::Path,
        );
    }
    assert_refused(
        &edit(LINK, "[200, 204]", "[200, 99]"),
        "health.expect_status[1]",
        &ManifestRule::Range { min: 100, max: 599 },
    );
    assert_refused(
        &edit(LINK, "[200, 204]", "[200, 200]"),
        "health.expect_status[1]",
        &ManifestRule::Duplicate,
    );
    assert_refused(
        &edit(HTTP, "interval_seconds = 60", "interval_seconds = 1"),
        "health.interval_seconds",
        &ManifestRule::Range { min: 15, max: 3600 },
    );
    assert_refused(
        &edit(HTTP, "timeout_seconds = 3", "timeout_seconds = 300"),
        "health.timeout_seconds",
        &ManifestRule::Range { min: 1, max: 30 },
    );
}

#[test]
fn every_level_needs_its_declaration_and_back() {
    assert_refused(
        &edit(
            LINK,
            "[health]\npath = \"/healthz\"\nexpect_status = [200, 204]\n",
            "",
        ),
        "app.levels[1]",
        &ManifestRule::LevelNeeds("a [health] table"),
    );
    assert_refused(
        &edit(
            LINK,
            "levels = [\"shortcut\", \"health\"]",
            "levels = [\"shortcut\"]",
        ),
        "health",
        &ManifestRule::LevelMissing(Level::Health),
    );
    assert_refused(
        &edit(HTTP, "\"overview\", ", ""),
        "widgets[2].placement",
        &ManifestRule::LevelMissing(Level::Overview),
    );
    assert_refused(
        &edit(HTTP, "\"search\"]", "]"),
        "search",
        &ManifestRule::LevelMissing(Level::Search),
    );
    assert_refused(
        &edit(HTTP, "\"actions\", ", ""),
        "actions",
        &ManifestRule::LevelMissing(Level::Actions),
    );
    assert_refused(
        &edit(HTTP, "\"notifications\", ", ""),
        "events",
        &ManifestRule::LevelMissing(Level::Notifications),
    );
    assert_refused(
        &edit(LINK, "\"health\"]", "\"health\", \"shortcut\"]"),
        "app.levels[2]",
        &ManifestRule::Duplicate,
    );
    assert_refused(
        &edit(LINK, "levels = [\"shortcut\", \"health\"]", "levels = []"),
        "app.levels",
        &ManifestRule::Empty,
    );
}

#[test]
fn a_link_is_a_shortcut_with_a_health_check_and_nothing_else() {
    assert_refused(
        &edit(LINK, "\"health\"]", "\"health\", \"search\"]\n"),
        "app.levels[2]",
        &ManifestRule::NotForEntry("link"),
    );
    let with_reads = format!("{LINK}\n[permissions]\nreads = [\"machines\"]\n");
    assert_refused(
        &with_reads,
        "permissions.reads",
        &ManifestRule::NotForEntry("link"),
    );
    let with_widget = format!(
        "{LINK}\n[[widgets]]\nid = \"w\"\nplacement = \"section\"\ntitle = \"W\"\nscreen = \"w\"\nblocks = [\"table\"]\n"
    );
    assert_refused(&with_widget, "widgets", &ManifestRule::NotForEntry("link"));
}

#[test]
fn a_native_app_only_places_its_adapter() {
    assert_refused(
        &edit(
            NATIVE,
            "levels = [\"shortcut\"]",
            "levels = [\"shortcut\", \"health\"]\n[health]\n",
        ),
        "health",
        &ManifestRule::NotForEntry("native"),
    );
    let with_notify = format!("{NATIVE}notify = true\n");
    assert_refused(
        &with_notify,
        "permissions.notify",
        &ManifestRule::NotForEntry("native"),
    );
    let http_provides = edit(HTTP, "reads = [\"machines\"]", "provides = [\"machines\"]");
    assert_refused(
        &http_provides,
        "permissions.provides",
        &ManifestRule::NotForEntry("http"),
    );
}

#[test]
fn the_protocol_is_named_exactly() {
    assert_refused(
        &edit(HTTP, "paapeos-app/1", "paapeos-app/2"),
        "entry.protocol",
        &ManifestRule::OneOf("\"paapeos-app/1\""),
    );
}

#[test]
fn widgets_are_bounded_and_unique() {
    assert_refused(
        &edit(HTTP, "id = \"budget\"", "id = \"bills\""),
        "widgets.id[1]",
        &ManifestRule::Duplicate,
    );
    assert_refused(
        &edit(HTTP, "blocks = [\"cards\"]", "blocks = [\"table\"]"),
        "widgets[2].blocks",
        &ManifestRule::OneOf("[\"cards\"] or [\"notice\"] for the overview"),
    );
    assert_refused(
        &edit(HTTP, "blocks = [\"cards\", \"notice\"]", "blocks = []"),
        "widgets[1].blocks",
        &ManifestRule::Empty,
    );
    assert_refused(
        &edit(
            HTTP,
            "blocks = [\"cards\", \"notice\"]",
            "blocks = [\"cards\", \"cards\"]",
        ),
        "widgets[1].blocks[1]",
        &ManifestRule::Duplicate,
    );
    assert_refused(
        &edit(HTTP, "refresh_seconds = 60", "refresh_seconds = 1"),
        "widgets[0].refresh_seconds",
        &ManifestRule::Range {
            min: 10,
            max: 86_400,
        },
    );
    let script = edit(
        HTTP,
        "blocks = [\"hero\", \"table\", \"notice\"]",
        "blocks = [\"script\"]",
    );
    assert_refused(
        &script,
        "widgets[0].blocks[0]",
        &ManifestRule::OneOf("a value this paapeOS knows"),
    );
    let mut many = HTTP.to_string();
    for index in 0..WIDGETS_MAX {
        many.push_str(&format!(
            "\n[[widgets]]\nid = \"w{index}\"\nplacement = \"section\"\ntitle = \"W\"\nscreen = \"w\"\nblocks = [\"table\"]\n"
        ));
    }
    assert_refused(
        &many,
        "widgets",
        &ManifestRule::TooMany { max: WIDGETS_MAX },
    );
}

#[test]
fn actions_are_operator_only_audited_and_their_placeholders_exist() {
    assert_refused(
        &edit(HTTP, "role = \"operator\"", "role = \"viewer\""),
        "actions[0].role",
        &ManifestRule::OneOf("\"operator\""),
    );
    assert_refused(
        &edit(
            HTTP,
            "confirm = \"Mark {bill} as paid?\"",
            "confirm = \"Mark {amount} as paid?\"",
        ),
        "actions[0].confirm",
        &ManifestRule::Placeholder,
    );
    assert_refused(
        &edit(
            HTTP,
            "confirm = \"Mark {bill} as paid?\"",
            "confirm = \"Mark {bill as paid?\"",
        ),
        "actions[0].confirm",
        &ManifestRule::Placeholder,
    );
    assert_refused(
        &edit(
            HTTP,
            "pt = \"Marcar {bill} como paga?\"",
            "pt = \"Marcar {conta} como paga?\"",
        ),
        "actions[0].confirms.pt",
        &ManifestRule::Placeholder,
    );
    assert_refused(
        &edit(
            HTTP,
            "target = \"bill {bill}\"",
            "target = \"bill }{bill}\"",
        ),
        "actions[0].audit.target",
        &ManifestRule::Placeholder,
    );
    assert_refused(
        &edit(HTTP, "verb = \"bill.mark_paid\"", "verb = \"Bill..paid\""),
        "actions[0].audit.verb",
        &ManifestRule::OneOf("dotted lowercase words, such as bill.mark_paid"),
    );
    assert_refused(
        &edit(HTTP, "id = \"archive\"", "id = \"mark_paid\""),
        "actions.id[1]",
        &ManifestRule::Duplicate,
    );
}

#[test]
fn parameters_follow_their_type() {
    assert_refused(
        &edit(HTTP, "max_length = 64", "max_length = 4096"),
        "actions[0].params[0].max_length",
        &ManifestRule::Range { min: 1, max: 1024 },
    );
    assert_refused(
        &edit(HTTP, "max_length = 64", "minimum = 1"),
        "actions[0].params[0].minimum",
        &ManifestRule::NotForType,
    );
    assert_refused(
        &edit(
            HTTP,
            "choices = [\"current\", \"previous\"]",
            "choices = []",
        ),
        "actions[1].params[0].choices",
        &ManifestRule::Empty,
    );
    assert_refused(
        &edit(
            HTTP,
            "choices = [\"current\", \"previous\"]",
            "choices = [\"current\", \"current\"]",
        ),
        "actions[1].params[0].choices[1]",
        &ManifestRule::Duplicate,
    );
    assert_refused(
        &edit(
            HTTP,
            "type = \"choice\"",
            "type = \"integer\"\nminimum = 5\nmaximum = 1",
        ),
        "actions[1].params[0].choices",
        &ManifestRule::NotForType,
    );
    assert_refused(
        &edit(HTTP, "name = \"note\"", "name = \"month\""),
        "actions[1].params.name[1]",
        &ManifestRule::Duplicate,
    );
}

#[test]
fn an_event_may_notify_only_with_the_permission() {
    assert_refused(
        &edit(HTTP, "notify = true", "notify = false"),
        "events[0].notify",
        &ManifestRule::LevelNeeds("permissions.notify = true"),
    );
    assert_refused(
        &edit(HTTP, "notify = \"opt_in\"", "notify = \"on\""),
        "events[0].notify",
        &ManifestRule::OneOf("a value this paapeOS knows"),
    );
}

#[test]
fn search_is_bounded() {
    assert_refused(
        &edit(HTTP, "max_results = 10", "max_results = 5000"),
        "search.max_results",
        &ManifestRule::Range { min: 1, max: 50 },
    );
    assert_refused(
        &edit(HTTP, "kinds = [\"bill\", \"account\"]", "kinds = []"),
        "search.kinds",
        &ManifestRule::Empty,
    );
}

#[test]
fn hostile_payloads_are_refused_before_parsing() {
    let huge = format!("{HTTP}\n# {}\n", "x".repeat(MANIFEST_MAX_BYTES));
    assert_refused(&huge, "manifest", &ManifestRule::TooLarge);
    let error = Manifest::from_json(&vec![b' '; MANIFEST_MAX_BYTES + 1]).unwrap_err();
    assert_eq!(error.rule, ManifestRule::TooLarge);
    let deep = format!("{}{}", "[".repeat(10_000), "]".repeat(10_000));
    assert!(matches!(
        Manifest::from_json(deep.as_bytes()).unwrap_err().rule,
        ManifestRule::Syntax(_)
    ));
    for junk in [
        &b"null"[..],
        b"{}",
        b"\xff\xfe",
        b"[1,2,3]",
        b"{\"manifest_version\": 1}",
    ] {
        assert!(Manifest::from_json(junk).is_err());
    }
    let wrong_type = edit(HTTP, "manifest_version = 1", "manifest_version = \"1\"");
    assert!(matches!(refused(&wrong_type).rule, ManifestRule::Syntax(_)));
    let negative = edit(HTTP, "manifest_version = 1", "manifest_version = -1");
    assert!(matches!(refused(&negative).rule, ManifestRule::Syntax(_)));
}

fn installation_check(text: &str, core: &str) -> Result<(), ManifestError> {
    let manifest = Manifest::from_toml(text).unwrap();
    let finance: SectionDeclaration = toml::from_str(
        "id = \"finance\"\nicon = \"wallet\"\norder = 35\nnames = { en = \"Finance\", es = \"Finanzas\", pt = \"Finanças\" }\n",
    )
    .unwrap();
    let sections = SectionCatalog::new(vec![finance]).unwrap();
    let adapters = vec![AdapterInfo {
        name: "prometheus".to_string(),
        summary: "Metrics".to_string(),
        capabilities: vec![Capability::Machines],
        needs_url: true,
        options: Vec::new(),
        token: Default::default(),
        accounts: Default::default(),
    }];
    let core: Version = core.parse().unwrap();
    manifest.check_against(Installation {
        core: &core,
        sections: &sections,
        adapters: &adapters,
    })
}

#[test]
fn the_installation_decides_section_core_and_adapter() {
    installation_check(HTTP, "0.10.0").unwrap();
    installation_check(NATIVE, "0.10.0").unwrap();
    let error = installation_check(HTTP, "0.11.0").unwrap_err();
    assert_eq!(error.field, "app.paapeos");
    assert_eq!(
        installation_check(
            &edit(HTTP, "section = \"finance\"", "section = \"games\""),
            "0.10.0"
        )
        .unwrap_err()
        .field,
        "app.section"
    );
    assert_eq!(
        installation_check(&edit(NATIVE, "prometheus", "plex"), "0.10.0").unwrap_err(),
        ManifestError::new("entry.adapter", ManifestRule::UnknownAdapter)
    );
    assert_eq!(
        installation_check(
            &edit(NATIVE, "[\"machines\"]", "[\"machines\", \"alerts\"]"),
            "0.10.0"
        )
        .unwrap_err(),
        ManifestError::new("permissions.provides", ManifestRule::ProvidesMismatch)
    );
}

#[test]
fn grants_never_exceed_the_manifest() {
    use crate::apps::Grants;
    let manifest = Manifest::from_toml(HTTP).unwrap();
    let all = Grants::all(&manifest);
    all.check(&manifest).unwrap();
    assert!(all.may_run("mark_paid") && all.may_read(Capability::Machines) && all.notify);
    let more = Grants {
        reads: vec![Capability::Vault],
        ..Grants::default()
    };
    assert_eq!(more.check(&manifest).unwrap_err().field, "grants.reads[0]");
    let unknown = Grants {
        actions: vec![LocalId::new("delete_everything").unwrap()],
        ..Grants::default()
    };
    assert_eq!(
        unknown.check(&manifest).unwrap_err().field,
        "grants.actions[0]"
    );
    let link = Manifest::from_toml(LINK).unwrap();
    let notify = Grants {
        notify: true,
        ..Grants::default()
    };
    assert_eq!(notify.check(&link).unwrap_err().field, "grants.notify");
    // An update keeps only what the new manifest still asks for.
    let fewer = Manifest::from_toml(&edit(HTTP, "reads = [\"machines\"]", "reads = []")).unwrap();
    let kept = all.kept_for(&manifest, &fewer);
    assert!(kept.reads.is_empty() && kept.may_run("archive") && kept.notify);
    // A new opt-in event, or a louder one, needs `notify` granted again.
    let louder = Manifest::from_toml(&edit(
        HTTP,
        "severity = \"warning\"",
        "severity = \"critical\"",
    ))
    .unwrap();
    assert!(!all.kept_for(&manifest, &louder).notify);
    let more = Manifest::from_toml(&format!(
        "{HTTP}\n[[events]]\nid = \"new_event\"\ntitle = \"New\"\nseverity = \"critical\"\nnotify = \"opt_in\"\n"
    ))
    .unwrap();
    assert!(!all.kept_for(&manifest, &more).notify);
    // An action whose terms changed needs to be granted again; one whose
    // labels changed does not.
    let hidden = Manifest::from_toml(&edit(
        HTTP,
        "max_length = 64",
        "max_length = 64\naudited = false",
    ))
    .unwrap();
    let kept = all.kept_for(&manifest, &hidden);
    assert!(!kept.may_run("mark_paid") && kept.may_run("archive"));
    let relabelled =
        Manifest::from_toml(&edit(HTTP, "label = \"Mark as paid\"", "label = \"Paid\"")).unwrap();
    assert!(all.kept_for(&manifest, &relabelled).may_run("mark_paid"));
    let dangerous = Manifest::from_toml(&edit(
        HTTP,
        "audit = { verb = \"bill.mark_paid\"",
        "danger = true\naudit = { verb = \"bill.mark_paid\"",
    ))
    .unwrap();
    assert!(!all.kept_for(&manifest, &dangerous).may_run("mark_paid"));
}

#[test]
fn a_newer_server_s_manifest_still_reads_in_a_client() {
    // What an older client reads from the API: optional keys and values it
    // does not know are kept out of its way, not fatal.
    let mut value = serde_json::to_value(Manifest::from_toml(HTTP).unwrap()).unwrap();
    value["app"]["colour"] = serde_json::json!("teal");
    value["app"]["levels"] = serde_json::json!(["shortcut", "voice"]);
    value["entry"] = serde_json::json!({"kind": "socket", "path": "/run/app.sock"});
    let read: Manifest = serde_json::from_value(value.clone()).unwrap();
    assert_eq!(read.app.levels[1], Level::Unknown);
    assert_eq!(read.entry, Entry::Unknown);
    // The core itself refuses it, naming where.
    let error = Manifest::from_json(&serde_json::to_vec(&value).unwrap()).unwrap_err();
    assert_eq!(error.rule, ManifestRule::UnknownKey);
}

#[test]
fn an_app_cannot_declare_a_structured_parameter() {
    // `object` is for the native actions of the catalog only (ADR 23): an
    // app's parameter is one of the four kinds a form can draw.
    let text = edit(
        HTTP,
        "type = \"string\"\nlabel = \"Bill\"",
        "type = \"object\"\nlabel = \"Bill\"",
    );
    assert_eq!(refused(&text).field, "actions[0].params[0].type");
}
