use super::*;
use crate::apps::Grants;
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
fn actions_have_a_role_are_audited_and_their_placeholders_exist() {
    assert_refused(
        &edit(HTTP, "role = \"operator\"", "role = \"viewer\""),
        "actions[0].role",
        &ManifestRule::OneOf("\"member\" or \"operator\""),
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
    // A section the server only adds by itself is listed and takes no app:
    // the refusal says what makes it take one.
    let added = installation_check(
        &edit(HTTP, "section = \"finance\"", "section = \"updates\""),
        "0.10.0",
    );
    let said = added.unwrap_err().to_string();
    assert!(
        said.contains("declared in [[sections]]") && said.contains("\"updates\""),
        "{said}"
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
    // An action whose terms changed needs to be granted again.
    let hidden = Manifest::from_toml(&edit(
        HTTP,
        "max_length = 64",
        "max_length = 64\naudited = false",
    ))
    .unwrap();
    let kept = all.kept_for(&manifest, &hidden);
    assert!(!kept.may_run("mark_paid") && kept.may_run("archive"));
    let dangerous = Manifest::from_toml(&edit(
        HTTP,
        "audit = { verb = \"bill.mark_paid\"",
        "danger = true\naudit = { verb = \"bill.mark_paid\"",
    ))
    .unwrap();
    assert!(!all.kept_for(&manifest, &dangerous).may_run("mark_paid"));
}

/// An action of the household beside the fixture's own two: one a person
/// does for themselves, and the one that takes it back.
const HOUSEHOLD: &str = r#"
[[actions]]
id = "tick"
label = "Done"
labels = { es = "Hecho" }
role = "member"
undo = "untick"
personal = true
audit = { verb = "quest.tick", target = "{quest}" }

[[actions.params]]
name = "quest"
type = "string"

[[actions]]
id = "untick"
label = "Undo"
role = "member"
undo = "tick"
personal = true
audit = { verb = "quest.untick" }
"#;

/// The fixture for the household, with [`HOUSEHOLD`]'s actions.
fn household() -> String {
    let text = edit(
        HTTP,
        "section = \"finance\"",
        "section = \"finance\"\naudience = \"member\"",
    );
    format!("{text}{HOUSEHOLD}")
}

#[test]
fn an_action_of_the_household_is_for_members_unless_it_says_less() {
    let manifest = Manifest::from_toml(&household()).unwrap();
    let tick = manifest.action("tick").unwrap();
    assert!(tick.for_members() && tick.personal && tick.confirm.is_empty());
    assert_eq!(tick.audience, Audience::Member);
    assert_eq!(tick.undo.as_ref().map(LocalId::as_str), Some("untick"));
    // One for operators is shown to operators, as before.
    let archive = manifest.action("archive").unwrap();
    assert!(!archive.for_members() && !archive.personal);
    assert_eq!(archive.audience, Audience::Operator);
    // What the server sends reads back the same.
    let json = serde_json::to_vec(&manifest).unwrap();
    assert_eq!(Manifest::from_json(&json).unwrap(), manifest);

    for narrower in ["viewer", "operator"] {
        let text = edit(
            &household(),
            "undo = \"untick\"",
            &format!("undo = \"untick\"\naudience = \"{narrower}\""),
        );
        assert_eq!(refused(&text).field, "actions[2].audience", "{narrower}");
    }
    let operators = edit(&household(), "danger = true", "personal = true");
    assert_refused(
        &operators,
        "actions[1].personal",
        &ManifestRule::LevelNeeds("role = \"member\""),
    );
}

#[test]
fn an_action_asks_a_question_or_names_what_takes_it_back() {
    let missing = |text: &str, field: &str| {
        let error = refused(text);
        assert_eq!(error.field, field, "{error}");
        assert!(matches!(error.rule, ManifestRule::Missing(_)), "{error}");
    };
    // Neither.
    missing(
        &edit(&household(), "undo = \"untick\"\n", ""),
        "actions[2].confirm",
    );
    missing(
        &edit(HTTP, "confirm = \"Archive {month}?\"\n", ""),
        "actions[1].confirm",
    );
    // A dangerous one always asks, undo or not.
    missing(
        &edit(
            &household(),
            "undo = \"untick\"",
            "undo = \"untick\"\ndanger = true",
        ),
        "actions[2].confirm",
    );
    // A translated question is of a question.
    missing(
        &edit(
            &household(),
            "undo = \"untick\"",
            "undo = \"untick\"\nconfirms = { es = \"¿Seguro?\" }",
        ),
        "actions[2].confirm",
    );
    // An operator's action may leave the question out too.
    let archive = edit(
        &edit(
            &household(),
            "confirm = \"Archive {month}?\"",
            "undo = \"mark_paid\"",
        ),
        "danger = true\n",
        "",
    );
    Manifest::from_toml(&archive).unwrap();
    // The undo is another action of the manifest, and one a member may run
    // when the action is theirs.
    for (undo, says) in [
        ("tick", "other"),
        ("gone", "other"),
        ("archive", "role = \"member\""),
    ] {
        let text = edit(
            &household(),
            "undo = \"untick\"",
            &format!("undo = \"{undo}\""),
        );
        let error = refused(&text);
        assert_eq!(error.field, "actions[2].undo", "{undo}");
        assert!(error.to_string().contains(says), "{error}");
    }
}

#[test]
fn a_parameter_has_no_name_the_forms_use() {
    for name in ["command", "csrf", "dry_run"] {
        assert_refused(
            &edit(HTTP, "name = \"note\"", &format!("name = \"{name}\"")),
            "actions[1].params[1].name",
            &ManifestRule::FormName,
        );
    }
}

/// An update cannot change what a grant means: each term, changed alone,
/// takes the grant of that action and of no other.
#[test]
fn a_grant_falls_with_any_term_of_its_action() {
    use crate::apps::Grants;
    let text = household();
    let manifest = Manifest::from_toml(&text).unwrap();
    let all = Grants::all(&manifest);
    let same = Manifest::from_toml(&edit(&text, "version = \"1.2.0\"", "version = \"1.3.0\""));
    assert_eq!(all.kept_for(&manifest, &same.unwrap()), all);
    for (term, action, from, to) in [
        (
            "confirm",
            "archive",
            "confirm = \"Archive {month}?\"",
            "confirm = \"Details of {month}?\"",
        ),
        (
            "confirms",
            "mark_paid",
            "es = \"¿Marcar {bill} como pagada?\"",
            "es = \"¿Ver {bill}?\"",
        ),
        (
            "undo",
            "archive",
            "confirm = \"Archive {month}?\"",
            "confirm = \"Archive {month}?\"\nundo = \"mark_paid\"",
        ),
        (
            "personal",
            "untick",
            "undo = \"tick\"\npersonal = true",
            "undo = \"tick\"",
        ),
        (
            "audience",
            "archive",
            "danger = true",
            "danger = true\naudience = \"viewer\"",
        ),
        (
            "label",
            "archive",
            "label = \"Archive the month\"",
            "label = \"Details\"",
        ),
        (
            "labels",
            "tick",
            "labels = { es = \"Hecho\" }",
            "labels = { es = \"Detalles\" }",
        ),
    ] {
        let after = Manifest::from_toml(&edit(&text, from, to)).unwrap();
        let kept = all.kept_for(&manifest, &after);
        for granted in &all.actions {
            assert_eq!(
                kept.may_run(granted.as_str()),
                granted.as_str() != action,
                "{term}: {granted}"
            );
        }
        assert!(kept.notify && kept.may_read(Capability::Machines), "{term}");
    }
    // The app's own audience is a term of every action.
    for wider in [("member", "viewer"), ("member", "operator")] {
        let after = edit(
            &text,
            &format!("audience = \"{}\"", wider.0),
            &format!("audience = \"{}\"", wider.1),
        );
        let kept = all.kept_for(&manifest, &Manifest::from_toml(&after).unwrap());
        assert!(kept.actions.is_empty(), "{}", wider.1);
        assert!(kept.notify && kept.may_read(Capability::Machines));
    }
}

/// The schema for editors knows the same keys of an action as the core.
#[test]
fn the_schema_has_every_key_of_an_action() {
    let schema: serde_json::Value = serde_json::from_str(include_str!(
        "../../../../../schema/app-manifest.schema.json"
    ))
    .unwrap();
    let action = &schema["properties"]["actions"]["items"];
    let known = action["properties"].as_object().unwrap();
    let text = edit(
        &household(),
        "undo = \"untick\"",
        "undo = \"untick\"\nconfirm = \"Done?\"\nconfirms = { es = \"¿Hecho?\" }",
    );
    let written = serde_json::to_value(Manifest::from_toml(&text).unwrap()).unwrap();
    let written = written["actions"][2].as_object().unwrap();
    let of = |map: &serde_json::Map<String, serde_json::Value>| {
        map.keys()
            .cloned()
            .collect::<std::collections::BTreeSet<_>>()
    };
    assert_eq!(of(known), of(written));
    assert_eq!(
        known["role"]["enum"],
        serde_json::json!(["member", "operator"])
    );
    let blocks = &schema["properties"]["widgets"]["items"]["properties"]["blocks"];
    for kind in blocks["items"]["enum"].as_array().unwrap() {
        let read: BlockKind = serde_json::from_value(kind.clone()).unwrap();
        assert_ne!(read, BlockKind::Unknown, "{kind}");
    }
    assert!(blocks.to_string().contains("\"form\""));
    let name = &known["params"]["items"]["properties"]["name"];
    assert_eq!(name["not"]["enum"], serde_json::json!(FORM_NAMES));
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
fn a_form_is_for_a_section_or_a_screen_and_never_for_the_overview() {
    for (from, to) in [
        ("[\"hero\", \"table\", \"notice\"]", "[\"table\", \"form\"]"),
        ("[\"cards\", \"notice\"]", "[\"form\"]"),
    ] {
        assert!(Manifest::from_toml(&edit(HTTP, from, to)).is_ok(), "{to}");
    }
    let overview = edit(HTTP, "blocks = [\"cards\"]", "blocks = [\"form\"]");
    let error = Manifest::from_toml(&overview).unwrap_err();
    assert_eq!(error.field, "widgets[2].blocks");
}

#[test]
fn a_board_of_days_is_for_a_section_or_a_screen_and_never_for_the_overview() {
    let section = edit(HTTP, "[\"cards\", \"notice\"]", "[\"days\"]");
    assert!(Manifest::from_toml(&section).is_ok());
    let overview = edit(HTTP, "blocks = [\"cards\"]", "blocks = [\"days\"]");
    assert_eq!(refused(&overview).field, "widgets[2].blocks");
}

#[test]
fn a_countdown_is_for_a_section_or_a_screen_and_never_for_the_overview() {
    let section = edit(HTTP, "[\"cards\", \"notice\"]", "[\"countdown\"]");
    assert!(Manifest::from_toml(&section).is_ok());
    let overview = edit(HTTP, "blocks = [\"cards\"]", "blocks = [\"countdown\"]");
    assert_eq!(refused(&overview).field, "widgets[2].blocks");
}

#[test]
fn a_reading_is_for_a_section_or_a_screen_and_never_for_the_overview() {
    let section = edit(HTTP, "[\"cards\", \"notice\"]", "[\"reading\"]");
    assert!(Manifest::from_toml(&section).is_ok());
    let overview = edit(HTTP, "blocks = [\"cards\"]", "blocks = [\"reading\"]");
    assert_eq!(refused(&overview).field, "widgets[2].blocks");
}

#[test]
fn an_app_cannot_declare_a_structured_parameter() {
    // `object` is for the native actions of the catalog only (ADR 23): an
    // app's parameter is one of the kinds a form can draw.
    let text = edit(
        HTTP,
        "type = \"string\"\nlabel = \"Bill\"",
        "type = \"object\"\nlabel = \"Bill\"",
    );
    assert_eq!(refused(&text).field, "actions[0].params[0].type");
}

/// The fixture with one more action, whose parameter `it` has `keys`.
fn with_param(action: &str, keys: &str) -> String {
    format!(
        "{HTTP}\n[[actions]]\nid = \"plan\"\nlabel = \"Plan\"\nrole = \"member\"\n{action}\naudit = {{ verb = \"plan\" }}\n\n[[actions.params]]\nname = \"it\"\n{keys}\n"
    )
}

#[test]
fn a_day_a_number_an_amount_and_a_file_are_declared_with_their_own_keys() {
    let asks = "confirm = \"Sure?\"";
    for keys in [
        "type = \"choice\"\noptions = \"app\"",
        "type = \"date\"",
        "type = \"date\"\nfrom = \"2027-01-01\"\nto = \"2027-01-01\"",
        "type = \"decimal\"",
        "type = \"decimal\"\nfrom = \"30.0\"\nto = \"250.0\"\nplaces = 1\nstep = \"0.1\"\nunit = \"kg\"",
        "type = \"decimal\"\nfrom = \"-5\"\nto = \"5.00\"\nplaces = 6",
        "type = \"amount\"\ncurrency = \"EUR\"\nfrom = \"0\"",
        "type = \"photo\"",
        "type = \"photo\"\nmax_megabytes = 16",
        "type = \"file\"\nkinds = [\"pdf\", \"text\", \"image\"]\nmax_megabytes = 1",
    ] {
        let read = Manifest::from_toml(&with_param(asks, keys));
        assert!(read.is_ok(), "{keys}: {read:?}");
        // It reads the same from the app's own JSON.
        let read = read.unwrap();
        let json = serde_json::to_vec(&read).unwrap();
        assert_eq!(Manifest::from_json(&json).unwrap(), read, "{keys}");
    }
    let param = |keys: &str| {
        let read = Manifest::from_toml(&with_param(asks, keys)).unwrap();
        read.action("plan").unwrap().params[0].clone()
    };
    assert_eq!(param("type = \"decimal\"").places(), 2);
    let photo = param("type = \"photo\"");
    assert_eq!(photo.max_bytes(), 8 * 1024 * 1024);
    assert_eq!(photo.takes(), [FileKind::Image]);
    assert!(photo.audited && !photo.is_audited());

    for (keys, field) in [
        // A key on a type it is not for.
        ("type = \"string\"\noptions = \"app\"", "options"),
        ("type = \"integer\"\nfrom = \"1\"", "from"),
        ("type = \"integer\"\nto = \"1\"", "to"),
        ("type = \"photo\"\nto = \"1\"", "to"),
        ("type = \"date\"\nplaces = 1", "places"),
        (
            "type = \"amount\"\ncurrency = \"EUR\"\nstep = \"1\"",
            "step",
        ),
        (
            "type = \"amount\"\ncurrency = \"EUR\"\nunit = \"kg\"",
            "unit",
        ),
        ("type = \"decimal\"\ncurrency = \"EUR\"", "currency"),
        ("type = \"photo\"\nkinds = [\"image\"]", "kinds"),
        ("type = \"string\"\nmax_megabytes = 1", "max_megabytes"),
        ("type = \"date\"\nchoices = [\"a\"]", "choices"),
        ("type = \"decimal\"\nminimum = 1", "minimum"),
        ("type = \"decimal\"\nmaximum = 1", "maximum"),
        // A value the key does not take.
        (
            "type = \"choice\"\noptions = \"app\"\nchoices = [\"a\"]",
            "choices",
        ),
        ("type = \"choice\"\noptions = \"user\"", "options"),
        ("type = \"choice\"", "choices"),
        ("type = \"date\"\nfrom = \"2027-02-30\"", "from"),
        ("type = \"date\"\nto = \"12\"", "to"),
        (
            "type = \"date\"\nfrom = \"2027-02-02\"\nto = \"2027-02-01\"",
            "to",
        ),
        ("type = \"decimal\"\nfrom = \"1,5\"", "from"),
        ("type = \"decimal\"\nfrom = \"10\"\nto = \"9.5\"", "to"),
        ("type = \"decimal\"\nto = \"0.125\"", "to"),
        ("type = \"decimal\"\nplaces = 7", "places"),
        ("type = \"decimal\"\nplaces = 0\nstep = \"0.5\"", "step"),
        ("type = \"decimal\"\nstep = \"0\"", "step"),
        ("type = \"decimal\"\nstep = \"-1\"", "step"),
        ("type = \"decimal\"\nunit = \"\"", "unit"),
        ("type = \"decimal\"\nunit = \"12345678901234567\"", "unit"),
        ("type = \"amount\"", "currency"),
        ("type = \"amount\"\ncurrency = \"eur\"", "currency"),
        ("type = \"file\"", "kinds"),
        ("type = \"file\"\nkinds = [\"pdf\", \"pdf\"]", "kinds[1]"),
        ("type = \"file\"\nkinds = [\"zip\"]", "kinds[0]"),
        ("type = \"photo\"\nmax_megabytes = 0", "max_megabytes"),
        ("type = \"photo\"\nmax_megabytes = 17", "max_megabytes"),
    ] {
        let error = refused(&with_param(asks, keys));
        assert_eq!(
            error.field,
            format!("actions[2].params[0].{field}"),
            "{keys}"
        );
    }
    let wrong = refused(&with_param(asks, "type = \"integer\"\nfrom = \"1\""));
    assert_eq!(wrong.rule, ManifestRule::NotForType);
}

/// The fixture with one more action: a `repeat` to choose, then `more`.
fn with_repeat(more: &str) -> String {
    format!(
        "{HTTP}\n[[actions]]\nid = \"plan\"\nlabel = \"Plan\"\nrole = \"member\"\nconfirm = \"Sure?\"\naudit = {{ verb = \"plan\" }}\n\n[[actions.params]]\nname = \"repeat\"\ntype = \"choice\"\nchoices = [\"never\", \"weekly\", \"monthly\"]\n\n{more}\n"
    )
}

/// A parameter of [`with_repeat`] called `name`, with `keys`.
fn one(name: &str, keys: &str) -> String {
    format!("[[actions.params]]\nname = \"{name}\"\n{keys}\n\n")
}

#[test]
fn a_parameter_takes_several_of_a_few_choices() {
    for keys in [
        "type = \"many\"\nchoices = [\"mon\"]",
        "type = \"many\"\nchoices = [\"mon\", \"wed\", \"fri\"]\nrequired = false",
    ] {
        let read = Manifest::from_toml(&with_repeat(&one("days", keys)));
        assert!(read.is_ok(), "{keys}: {read:?}");
        let read = read.unwrap();
        assert_eq!(read.action("plan").unwrap().params[1].kind, ParamKind::Many);
        let json = serde_json::to_vec(&read).unwrap();
        assert_eq!(Manifest::from_json(&json).unwrap(), read, "{keys}");
    }
    let most: Vec<String> = (0..=CHOICES_MAX).map(|n| format!("\"c{n}\"")).collect();
    let too_many = format!("type = \"many\"\nchoices = [{}]", most.join(", "));
    for (keys, field) in [
        ("type = \"many\"", "choices"),
        ("type = \"many\"\nchoices = []", "choices"),
        ("type = \"many\"\nchoices = [\"a\", \"a\"]", "choices[1]"),
        ("type = \"many\"\noptions = \"app\"", "options"),
        (
            "type = \"many\"\nchoices = [\"a\"]\nmax_length = 9",
            "max_length",
        ),
        (too_many.as_str(), "choices"),
    ] {
        let error = refused(&with_repeat(&one("days", keys)));
        assert_eq!(
            error.field,
            format!("actions[2].params[1].{field}"),
            "{keys}"
        );
    }
    // Editors know the type.
    let schema: serde_json::Value = serde_json::from_str(include_str!(
        "../../../../../schema/app-manifest.schema.json"
    ))
    .unwrap();
    let known = &schema["properties"]["actions"]["items"]["properties"]["params"]["items"];
    let types = known["properties"]["type"]["enum"].as_array().unwrap();
    assert!(types.contains(&serde_json::json!("many")));
    assert!(known["properties"]["when"]["properties"]["is"].is_object());
}

#[test]
fn a_parameter_is_asked_for_only_with_some_choices_of_one_before_it() {
    let days = "type = \"many\"\nchoices = [\"mon\", \"wed\"]";
    let when = |value: &str| one("days", &format!("{days}\nwhen = {value}"));
    for value in [
        "{ param = \"repeat\", is = [\"weekly\"] }",
        "{ param = \"repeat\", is = [\"monthly\", \"weekly\"] }",
    ] {
        let read = Manifest::from_toml(&with_repeat(&when(value)));
        assert!(read.is_ok(), "{value}: {read:?}");
        let read = read.unwrap();
        let json = serde_json::to_vec(&read).unwrap();
        assert_eq!(Manifest::from_json(&json).unwrap(), read, "{value}");
    }
    // Without the key there is none, and nothing says so.
    let plain = Manifest::from_toml(&with_repeat(&one("days", days))).unwrap();
    let written = serde_json::to_value(&plain).unwrap();
    assert!(written["actions"][2]["params"][1].get("when").is_none());

    let weekly = "when = { param = \"repeat\", is = [\"weekly\"] }";
    let text = "type = \"string\"";
    let named = |keys: &str| format!("{keys}\nwhen = {{ param = \"other\", is = [\"a\"] }}");
    let choice = "type = \"choice\"\nchoices = [\"a\", \"b\"]";
    for (more, field, rule) in [
        // It names nothing, itself, or one declared after it.
        (
            when("{ param = \"nothing\", is = [\"weekly\"] }"),
            "params[1].when.param",
            "one of",
        ),
        (
            when("{ param = \"days\", is = [\"mon\"] }"),
            "params[1].when.param",
            "one of",
        ),
        (
            one("first", &named(text)) + &one("other", choice),
            "params[1].when.param",
            "one of",
        ),
        // It names what is no choice with choices of its own.
        (
            one("other", text) + &one("last", &named(text)),
            "params[2].when.param",
            "one of",
        ),
        (
            one("other", "type = \"choice\"\noptions = \"app\"") + &one("last", &named(text)),
            "params[2].when.param",
            "one of",
        ),
        // It names one that is asked for only sometimes itself.
        (
            one("other", &format!("{choice}\n{weekly}")) + &one("last", &named(text)),
            "params[2].when.param",
            "has a when of its own",
        ),
        // Its values are some of the choices, each once.
        (
            when("{ param = \"repeat\", is = [] }"),
            "params[1].when.is",
            "must not be empty",
        ),
        (
            when("{ param = \"repeat\", is = [\"daily\"] }"),
            "params[1].when.is[0]",
            "one of",
        ),
        (
            when("{ param = \"repeat\", is = [\"weekly\", \"weekly\"] }"),
            "params[1].when.is[1]",
            "is repeated",
        ),
    ] {
        let error = refused(&with_repeat(&more));
        assert_eq!(error.field, format!("actions[2].{field}"), "{more}");
        assert!(error.to_string().contains(rule), "{more}: {error}");
    }
    let unknown = when("{ param = \"repeat\", is = [\"weekly\"], unless = [\"never\"] }");
    assert_eq!(
        refused(&with_repeat(&unknown)).rule,
        ManifestRule::UnknownKey
    );
    // It is a term of the action: changing it asks for the grant again.
    let before = Manifest::from_toml(&with_repeat(&when(
        "{ param = \"repeat\", is = [\"weekly\"] }",
    )))
    .unwrap();
    let all = Grants::all(&before);
    assert!(all.kept_for(&before, &plain).actions.len() < all.actions.len());
}

#[test]
fn an_action_receives_one_file_and_no_sentence_names_it() {
    let asks = "confirm = \"Sure?\"";
    let photo = "type = \"photo\"";
    let two = format!(
        "{photo}\n\n[[actions.params]]\nname = \"other\"\ntype = \"file\"\nkinds = [\"pdf\"]"
    );
    let error = refused(&with_param(asks, &two));
    assert_eq!(error.field, "actions[2].params[1].type");
    let dangerous = format!("{asks}\ndanger = true");
    let error = refused(&with_param(&dangerous, photo));
    assert_eq!(error.field, "actions[2].params[0].type");

    for keys in [photo, "type = \"choice\"\noptions = \"app\""] {
        let error = refused(&with_param("confirm = \"Send {it}?\"", keys));
        assert_eq!(error.field, "actions[2].confirm", "{keys}");
        let other = "confirm = \"Send?\"\nconfirms = { pt = \"Enviar {it}?\" }";
        let error = refused(&with_param(other, keys));
        assert_eq!(error.field, "actions[2].confirms.pt", "{keys}");
        let target = with_param(asks, keys).replace(
            "audit = { verb = \"plan\" }",
            "audit = { verb = \"plan\", target = \"{it}\" }",
        );
        assert_eq!(refused(&target).field, "actions[2].audit.target", "{keys}");
    }
    // A day is words.
    let day = with_param("confirm = \"Plan it for {it}?\"", "type = \"date\"");
    assert!(Manifest::from_toml(&day).is_ok());
}

#[test]
fn an_update_that_changes_what_a_file_may_be_asks_for_the_grant_again() {
    let read = |keys: &str| Manifest::from_toml(&with_param("confirm = \"Sure?\"", keys)).unwrap();
    let before = read("type = \"file\"\nkinds = [\"pdf\"]");
    let mut grants = Grants::default();
    grants.actions.push(LocalId::new("plan").unwrap());
    let same = read("type = \"file\"\nkinds = [\"pdf\"]");
    assert!(grants.kept_for(&before, &same).may_run("plan"));
    for changed in [
        "type = \"file\"\nkinds = [\"pdf\", \"image\"]",
        "type = \"file\"\nkinds = [\"pdf\"]\nmax_megabytes = 16",
    ] {
        assert!(!grants.kept_for(&before, &read(changed)).may_run("plan"));
    }
}

/// The places of an app (ADR 87) are from one to four screens of its own.
#[test]
fn places_are_screens_of_the_app_each_once_and_four_at_most() {
    let with = |places: &str, more: usize| {
        let mut text = edit(
            HTTP,
            "icon = \"wallet\"",
            &format!("icon = \"wallet\"\nplaces = {places}"),
        );
        for n in 1..=more {
            text.push_str(&format!(
                "\n[[widgets]]\nid = \"s{n}\"\nplacement = \"screen\"\ntitle = \"S\"\nscreen = \"s{n}\"\nblocks = [\"cards\"]\n"
            ));
        }
        Manifest::from_toml(&text)
    };
    let read = with("[\"s1\", \"bills\"]", 1).unwrap();
    assert_eq!(read.app.places[0].as_str(), "s1");
    let kept = serde_json::to_vec(&read).unwrap();
    assert_eq!(Manifest::from_json(&kept).unwrap(), read);
    let refused = |places: &str| {
        let error = with(places, 4).unwrap_err();
        (error.field, error.rule)
    };
    assert_eq!(
        refused("[\"bills\", \"s1\", \"s2\", \"s3\", \"s4\"]"),
        ("app.places".into(), ManifestRule::TooMany { max: 4 })
    );
    assert_eq!(
        refused("[\"bills\", \"bills\"]"),
        ("app.places[1]".into(), ManifestRule::Duplicate)
    );
    // A widget of a section, and one that is not declared.
    for other in ["budget", "nowhere"] {
        let (field, rule) = refused(&format!("[\"bills\", \"{other}\"]"));
        assert_eq!(field, "app.places[1]", "{other}");
        assert!(matches!(rule, ManifestRule::OneOf(_)), "{other}");
    }
    // Without the key there is none, and nothing says so.
    let before = Manifest::from_toml(HTTP).unwrap();
    assert!(before.app.places.is_empty());
    let written = serde_json::to_value(&before).unwrap();
    assert!(written["app"].get("places").is_none());
    // Editors know the key, and changing it takes no grant away.
    let schema: serde_json::Value = serde_json::from_str(include_str!(
        "../../../../../schema/app-manifest.schema.json"
    ))
    .unwrap();
    let known = &schema["properties"]["app"]["properties"]["places"];
    assert_eq!(known["maxItems"], crate::apps::PLACES_MAX);
    let all = Grants {
        actions: before.actions.iter().map(|a| a.id.clone()).collect(),
        notify: true,
        ..Grants::default()
    };
    assert_eq!(all.kept_for(&before, &with("[\"bills\"]", 0).unwrap()), all);
}
