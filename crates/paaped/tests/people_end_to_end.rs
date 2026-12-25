//! People set from Settings, end to end (ADR 44): the real `paaped`
//! binary, changed only through the action catalog and the device sign-in
//! over HTTP; the configuration file is never edited.
//!
//! Starting from a server with one operator, a person is added, a device
//! is let in for them by its short code, they see only the sections and the
//! folder given to them, and they are removed, which ends their device. The
//! last operator can never be removed, by themselves or by going back in
//! the history.
//!
//! The same is walked once more as a browser does it, with nothing but
//! pages and their forms, the device invited by QR code.

#[path = "support/provider.rs"]
mod provider;
mod support;

use serde_json::{json, Value};
use support::house::{
    act, act_as, admit, ask_to_sign_in, browser, call, collect, device_of, get_as, hidden, mcp,
    page, settled_device_of, version,
};
use support::{toml_string, Lab, LabOptions, TempDir};

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_person_is_added_let_in_given_their_things_and_removed_from_settings_alone() {
    let folders = TempDir::new("people-folders");
    let ana_folder = folders.path().join("ana");
    std::fs::create_dir_all(&ana_folder).unwrap();
    std::fs::write(ana_folder.join("notes.txt"), "ana's notes").unwrap();
    let section = |id: &str, order: u32, extra: &str| {
        format!(
            "[[sections]]\nid = \"{id}\"\nicon = \"apps\"\norder = {order}\naudience = \"member\"\nnames = {{ en = \"{id}\", es = \"{id}\", pt = \"{id}\" }}\n{extra}\n"
        )
    };
    let extra = format!(
        "[comms]\nenabled = true\n[comms.channels.inbox]\nadapter = \"centre\"\n[[comms.routes]]\nkinds = [\"transactional\"]\nchannels = [\"inbox\"]\n\n[[services]]\nid = \"ana-files\"\nadapter = \"folder\"\n[services.options]\npath = {path}\nreaders = [\"viewer\"]\n\n{files}{games}",
        path = toml_string(&ana_folder.display().to_string()),
        files = section("files", 17, ""),
        games = section("games", 15, "[sections.readers]\npeople = []"),
    );
    let config_before = {
        let lab = Lab::start_with(
            "people",
            LabOptions {
                extra,
                ..LabOptions::default()
            },
        )
        .await;
        let config = std::fs::read_to_string(lab.dir.path().join("config.toml")).unwrap();

        // ---- Added: tried first, then made.
        let v = version(&lab).await;
        let (status, tried) = act_as(
            &lab,
            "people_add",
            support::OPERATOR_TOKEN,
            json!({ "name": "ana", "role": "member", "display": "Ana", "version": v }),
            true,
        )
        .await;
        assert_eq!(status, 200, "{tried}");
        assert_eq!(version(&lab).await, v, "a dry run writes nothing");
        let (status, added) = act(
            &lab,
            "people_add",
            json!({ "name": "ana", "role": "member", "display": "Ana", "version": v }),
        )
        .await;
        assert_eq!(status, 200, "{added}\n{}", lab.server_log());
        // A viewer may not add anyone.
        let (status, _) = act_as(
            &lab,
            "people_add",
            support::VIEWER_TOKEN,
            json!({ "name": "zoe", "role": "member", "version": v + 1 }),
            false,
        )
        .await;
        assert_eq!(status, 403);

        // ---- Let in: her phone shows a code, the operator enters it for her.
        let (device_code, user_code) = ask_to_sign_in(&lab).await;
        let (status, waiting) = collect(&lab, &device_code).await;
        assert_eq!(status, 400, "{waiting}");
        let (status, invited) = admit(&lab, support::OPERATOR_TOKEN, "ana", &user_code).await;
        assert_eq!(status, 200, "{invited}");
        let (status, credential) = collect(&lab, &device_code).await;
        assert_eq!(status, 200, "{credential}");
        assert_eq!(credential["name"], "ana");
        assert_eq!(credential["role"], "member");
        let ana = credential["access_token"].as_str().unwrap().to_string();
        // She is told, in her own notification centre.
        let told = support::eventually("ana is told", std::time::Duration::from_secs(10), || {
            let lab = &lab;
            let ana = ana.clone();
            async move {
                let (_, notes) = get_as(lab, "api/v1/notifications", &ana).await;
                notes.contains("approved a device as you").then_some(notes)
            }
        })
        .await;
        assert!(told.contains("operator"), "{told}");
        // Letting a device in for someone is no action of the catalog: it
        // needs the approver's own proof, which an action cannot ask for.
        let (_, code) = ask_to_sign_in(&lab).await;
        let (status, refused) = act(
            &lab,
            "people_invite_device",
            json!({ "name": "ana", "code": code }),
        )
        .await;
        assert_eq!(status, 404, "{refused}");

        // ---- She sees only what she was given.
        let (status, sections) = get_as(&lab, "api/v1/sections", &ana).await;
        assert_eq!(status, 200, "{sections}");
        assert!(!sections.contains("\"games\""), "{sections}");
        let (status, files) = get_as(&lab, "api/v1/files", &ana).await;
        assert_eq!(status, 200, "{files}");
        assert!(!files.contains("ana-files"), "not linked yet: {files}");
        let v = version(&lab).await;
        let (status, linked) = act(
            &lab,
            "people_link",
            json!({ "name": "ana", "service": "ana-files", "as": "reader", "version": v }),
        )
        .await;
        assert_eq!(status, 200, "{linked}");
        let (status, set) = act(
            &lab,
            "people_set",
            json!({ "name": "ana", "sees": ["games"], "version": v + 1 }),
        )
        .await;
        assert_eq!(status, 200, "{set}");
        let (_, sections) = get_as(&lab, "api/v1/sections", &ana).await;
        assert!(sections.contains("\"games\""), "{sections}");
        let (_, files) = get_as(&lab, "api/v1/files", &ana).await;
        assert!(files.contains("ana-files"), "{files}");
        // Her folder's page searches it, and what it opens finds the file.
        let (_, folder) = get_as(&lab, "api/v1/files/ana-files?view=ui", &ana).await;
        assert!(folder.contains("\"kind\":\"file_search\""), "{folder}");
        let place = json!({ "kind": "file_search", "q": "NOTES", "source": "ana-files" });
        let (status, found) = call(
            &lab,
            reqwest::Method::POST,
            "api/v1/ui/open",
            &ana,
            Some(place),
        )
        .await;
        assert_eq!(status, 200, "{found}");
        assert!(found.contains("notes.txt"), "{found}");
        let (status, page) = get_as(&lab, "files/search?q=notes&source=ana-files", &ana).await;
        assert_eq!(status, 200, "{page}");
        assert!(page.contains("notes.txt"), "{page}");
        let (status, _) = get_as(&lab, "files/search?q=notes&source=other", &ana).await;
        assert_eq!(status, 404);
        // The operator's own token does not list her folder. Whoever lets a
        // device in for her holds it, and for that moment acts as her: the
        // defence is their proof, telling her and the audit log (ADR 44),
        // not that it cannot be done.
        let (_, theirs) = get_as(&lab, "api/v1/files", support::OPERATOR_TOKEN).await;
        assert!(!theirs.contains("ana-files"), "{theirs}");

        // ---- The last operator stays.
        let v = version(&lab).await;
        let (status, refused) = act(
            &lab,
            "people_remove",
            json!({ "name": "operator", "version": v }),
        )
        .await;
        assert_eq!(status, 400, "{refused}");
        assert!(refused.to_string().contains("only operator"), "{refused}");
        let (status, refused) = act(
            &lab,
            "people_set",
            json!({ "name": "operator", "role": "viewer", "version": v }),
        )
        .await;
        assert_eq!(status, 400, "{refused}");

        // ---- Removed: her device is refused at once.
        let (status, removed) = act(
            &lab,
            "people_remove",
            json!({ "name": "ana", "version": v }),
        )
        .await;
        assert_eq!(status, 200, "{removed}");
        let (status, _) = get_as(&lab, "api/v1/sections", &ana).await;
        assert_eq!(status, 401);
        let (_, settings) = get_as(&lab, "api/v1/settings", support::OPERATOR_TOKEN).await;
        assert!(settings.contains("people.ana"), "{settings}");
        // Every step is in the audit log.
        let audit = lab.audit().await;
        assert!(audit
            .iter()
            .any(|e| e.action == "device.admit" && e.target.contains("for ana as member")));
        assert!(audit
            .iter()
            .any(|e| e.action == "settings.change" && e.target.starts_with("people.ana:")));
        // The file was never edited.
        let after = std::fs::read_to_string(lab.dir.path().join("config.toml")).unwrap();
        assert_eq!(after, config);
        config
    };
    assert!(!config_before.contains("[people"));
}

/// Sends the form of the page at `path` whose text holds every one of
/// `wanted`, as the browser holding `cookie` does: the page's own hidden
/// fields, plus what a person `typed`. Its status and body.
async fn submit(
    lab: &Lab,
    cookie: &str,
    path: &str,
    wanted: &[&str],
    typed: &[(&str, &str)],
) -> (u16, String) {
    let (status, shown) = page(lab, path, cookie).await;
    assert_eq!(status, 200, "{path}: {shown}");
    let form = shown
        .split("<form")
        .skip(1)
        .map(|rest| rest.split("</form>").next().unwrap_or(rest))
        .find(|form| {
            let form = form.replace("&quot;", "\"");
            wanted.iter().all(|part| form.contains(part))
        })
        .unwrap_or_else(|| panic!("no form with {wanted:?} on {path}: {shown}"));
    let action = form
        .split("action=\"")
        .nth(1)
        .and_then(|rest| rest.split('"').next())
        .expect("a form's action");
    let mut fields: Vec<(&str, String)> = ["csrf", "command", "person", "ticket"]
        .into_iter()
        .filter_map(|name| Some((name, hidden(form, name)?)))
        .filter(|(name, _)| !typed.iter().any(|(other, _)| other == name))
        .collect();
    fields.extend(
        typed
            .iter()
            .map(|(name, value)| (*name, (*value).to_string())),
    );
    let response = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap()
        .post(format!("{}{action}", lab.url()))
        .header(reqwest::header::COOKIE, cookie)
        .header(reqwest::header::ORIGIN, lab.url())
        .form(&fields)
        .send()
        .await
        .unwrap();
    let status = response.status().as_u16();
    let set = response
        .headers()
        .get_all(reqwest::header::SET_COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .filter_map(|value| value.split(';').next())
        .collect::<Vec<_>>()
        .join("; ");
    // A sign-in answers with its cookie and no page.
    let body = if set.is_empty() {
        response.text().await.unwrap()
    } else {
        set
    };
    (status, body)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_person_is_invited_by_qr_code_from_the_screens_alone() {
    let folders = TempDir::new("people-qr-folders");
    let ana_folder = folders.path().join("ana");
    std::fs::create_dir_all(&ana_folder).unwrap();
    std::fs::write(ana_folder.join("notes.txt"), "ana's notes").unwrap();
    let section = |id: &str, order: u32, extra: &str| {
        format!(
            "[[sections]]\nid = \"{id}\"\nicon = \"apps\"\norder = {order}\naudience = \"member\"\nnames = {{ en = \"{id}\", es = \"{id}\", pt = \"{id}\" }}\n{extra}\n"
        )
    };
    let extra = format!(
        "[comms]\nenabled = true\n[comms.channels.inbox]\nadapter = \"centre\"\n[[comms.routes]]\nkinds = [\"transactional\"]\nchannels = [\"inbox\"]\n\n[[services]]\nid = \"ana-files\"\nadapter = \"folder\"\n[services.options]\npath = {path}\nreaders = [\"viewer\"]\n\n{files}{games}",
        path = toml_string(&ana_folder.display().to_string()),
        files = section("files", 17, ""),
        games = section("games", 15, "[sections.readers]\npeople = []"),
    );
    let lab = Lab::start_with(
        "people-qr",
        LabOptions {
            extra,
            ..LabOptions::default()
        },
    )
    .await;
    let config = std::fs::read_to_string(lab.dir.path().join("config.toml")).unwrap();
    let cookie = browser(&lab, support::OPERATOR_TOKEN).await;
    let saved = |status: u16, body: &str| {
        assert!(status == 303 || status == 200, "{status}: {body}");
    };

    // ---- Added, given a section and her folder, with the screens' forms.
    let (status, body) = submit(
        &lab,
        &cookie,
        "settings/people",
        &["people_add"],
        &[
            ("name", "ana"),
            ("display", "Ana"),
            ("role", "member"),
            ("dry_run", "false"),
        ],
    )
    .await;
    saved(status, &body);
    let person = "settings/people/ana";
    let (status, body) = submit(&lab, &cookie, person, &["people_set", "sees", "games"], &[]).await;
    saved(status, &body);
    let (status, body) = submit(
        &lab,
        &cookie,
        person,
        &["people_link", "ana-files", "reader"],
        &[],
    )
    .await;
    saved(status, &body);

    // ---- Invited: her page links to the invitation. Looking makes nothing.
    let (_, shown) = page(&lab, person, &cookie).await;
    assert!(shown.contains("href=\"/device/invite?for=ana\""), "{shown}");
    let invite = "device/invite?for=ana";
    let (status, asked) = page(&lab, invite, &cookie).await;
    assert_eq!(status, 200);
    assert!(!asked.contains("/device/enrol#"), "{asked}");
    let (status, made) = submit(&lab, &cookie, invite, &["/device/invite"], &[]).await;
    assert_eq!(status, 200, "{made}");
    assert!(made.contains("<svg"), "a QR code: {made}");
    let ticket: String = made
        .split_once("/device/enrol#")
        .expect("the link")
        .1
        .chars()
        .take(64)
        .collect();
    assert_eq!(ticket.len(), 64);

    // ---- Her phone opens the link and presses the button.
    let (status, ana) = submit(
        &lab,
        "",
        "device/enrol",
        &["action=\"/device/enrol\""],
        &[("ticket", &ticket)],
    )
    .await;
    assert_eq!(status, 303, "{ana}");
    let (status, again) = submit(
        &lab,
        "",
        "device/enrol",
        &["action=\"/device/enrol\""],
        &[("ticket", &ticket)],
    )
    .await;
    assert_eq!(status, 410, "once: {again}");

    // ---- She sees her sections and her folder, and was told.
    let (status, files) = page(&lab, "sections/files", &ana).await;
    assert_eq!(status, 200, "{files}");
    assert!(files.contains("ana-files"), "{files}");
    let (status, sections) = page(&lab, "api/v1/sections", &ana).await;
    assert_eq!(status, 200, "{sections}");
    assert!(sections.contains("\"games\""), "{sections}");
    let (status, _) = page(&lab, person, &ana).await;
    assert_eq!(status, 403);
    // The bell's own request: her cookie and the token of one of her pages.
    let (_, devices) = page(&lab, "sessions", &ana).await;
    let csrf = hidden(&devices, "csrf").expect("a form on her devices page");
    let response = reqwest::Client::new()
        .get(format!("{}/api/v1/notifications", lab.url()))
        .header(reqwest::header::COOKIE, &ana)
        .header("x-csrf-token", csrf)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status().as_u16(), 200);
    let notes = response.text().await.unwrap();
    assert!(notes.contains("approved a device as you"), "{notes}");
    assert!(!notes.contains(&ticket));

    // ---- Removed from her page: her device is signed out.
    let (status, body) = submit(&lab, &cookie, person, &["people_remove"], &[]).await;
    saved(status, &body);
    let (status, _) = page(&lab, "api/v1/sections", &ana).await;
    assert_eq!(status, 401);

    // The ticket is nowhere but in the link; the file was never edited.
    let audit = lab.audit().await;
    assert!(audit
        .iter()
        .any(|e| e.action == "device.invite" && e.target.contains("for ana")));
    assert!(audit
        .iter()
        .any(|e| e.action == "device.enrol" && e.actor == "ana"));
    assert!(!serde_json::to_string(&audit).unwrap().contains(&ticket));
    assert!(!lab.server_log().contains(&ticket));
    let after = std::fs::read_to_string(lab.dir.path().join("config.toml")).unwrap();
    assert_eq!(after, config);
}

/// What a form of a screen sends to `/actions/command`.
async fn press(lab: &Lab, cookie: &str, csrf: &str, command: &Value) -> u16 {
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap()
        .post(format!("{}/actions/command", lab.url()))
        .header(reqwest::header::COOKIE, cookie)
        .header(reqwest::header::ORIGIN, lab.url())
        .form(&[("csrf", csrf), ("command", &command.to_string())])
        .send()
        .await
        .unwrap()
        .status()
        .as_u16()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_program_never_lets_a_device_in_as_someone_else() {
    let lab = Lab::start_with(
        "people-programs",
        LabOptions {
            extra: "[settings]\nagents = [\"helper\"]\n".into(),
            ..LabOptions::default()
        },
    )
    .await;
    let v = version(&lab).await;
    let (status, added) = act(
        &lab,
        "people_add",
        json!({ "name": "ana", "role": "member", "version": v }),
    )
    .await;
    assert_eq!(status, 200, "{added}");
    // An operator agent explicitly named in the allowed settings agents.
    let (status, issued) = call(
        &lab,
        reqwest::Method::POST,
        "api/v1/credentials",
        support::OPERATOR_TOKEN,
        Some(json!({ "name": "helper", "kind": "agent", "role": "operator" })),
    )
    .await;
    assert_eq!(status, 201, "{issued}");
    let agent = serde_json::from_str::<Value>(&issued).unwrap()["token"]
        .as_str()
        .unwrap()
        .to_string();

    let (device_code, user_code) = ask_to_sign_in(&lab).await;
    // Not through the catalog, the API or MCP...
    let (status, body) = act_as(
        &lab,
        "people_invite_device",
        &agent,
        json!({ "name": "ana", "code": user_code }),
        false,
    )
    .await;
    assert_eq!(status, 404, "{body}");
    let (status, body) = admit(&lab, &agent, "ana", &user_code).await;
    assert_eq!(status, 403, "{body}");
    let (_, tools) = mcp(&lab, &agent, "tools/list", json!({})).await;
    assert!(!tools.contains("people_invite_device"), "{tools}");
    let (_, called) = mcp(
        &lab,
        &agent,
        "tools/call",
        json!({ "name": "people_invite_device", "arguments": { "name": "ana", "code": user_code } }),
    )
    .await;
    assert!(
        called.contains("error") || called.contains("isError"),
        "{called}"
    );
    // ...so the device still waits, and collects nothing.
    let (status, waiting) = collect(&lab, &device_code).await;
    assert_eq!(status, 400, "{waiting}");
    assert_eq!(waiting["error"], "authorization_pending", "{waiting}");
    // Nor does a viewer's personal token.
    let (status, body) = admit(&lab, support::VIEWER_TOKEN, "ana", &user_code).await;
    assert_eq!(status, 403, "{body}");
    // A human operator cannot bypass proof via the retired catalog action.
    assert_eq!(
        act(
            &lab,
            "people_invite_device",
            json!({"name": "ana", "code": user_code})
        )
        .await
        .0,
        404
    );
    assert_eq!(
        admit(&lab, support::OPERATOR_TOKEN, "ana", "ZZZZ-ZZZZ")
            .await
            .0,
        404
    );
    let audit = lab.audit().await;
    for actor in ["helper", "viewer", "operator"] {
        assert!(
            audit.iter().any(|event| event.actor == actor
                && event.action == "device.admit"
                && matches!(event.outcome, paapeos_core::model::AuditOutcome::Refused(_))),
            "{actor}: {audit:?}"
        );
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_member_reads_and_changes_nobody_and_a_screen_s_form_needs_its_token() {
    let lab = Lab::start("people-rules").await;
    let v = version(&lab).await;
    for (name, step) in [("ana", 0), ("bea", 1)] {
        let (status, added) = act(
            &lab,
            "people_add",
            json!({ "name": name, "role": "member", "version": v + step }),
        )
        .await;
        assert_eq!(status, 200, "{added}");
    }
    let ana = device_of(&lab, "ana").await;
    let bea = device_of(&lab, "bea").await;

    // ---- A member opens no settings, hers or anyone's.
    for path in [
        "api/v1/settings",
        "api/v1/settings/history",
        "settings/people",
        "settings/people/bea",
        "settings/people/ana",
    ] {
        let (status, body) = get_as(&lab, path, &ana).await;
        assert_eq!(status, 403, "{path}: {body}");
        assert!(!body.contains("bea"), "{path}: {body}");
    }
    // She sees her own devices only.
    let (status, sessions) = get_as(&lab, "api/v1/sessions", &ana).await;
    assert_eq!(status, 200, "{sessions}");
    assert!(sessions.contains("\"ana\""), "{sessions}");
    assert!(!sessions.contains("\"bea\""), "{sessions}");

    // ---- Nor does she change anyone, herself included, tried or not.
    let v = version(&lab).await;
    let refused = [
        (
            "people_add",
            json!({ "name": "zoe", "role": "member", "version": v }),
        ),
        (
            "people_set",
            json!({ "name": "bea", "display": "B", "version": v }),
        ),
        (
            "people_set",
            json!({ "name": "ana", "role": "operator", "version": v }),
        ),
        ("people_remove", json!({ "name": "bea", "version": v })),
        (
            "people_link",
            json!({ "name": "ana", "service": "files", "as": "owner", "version": v }),
        ),
        ("people_end_session", json!({ "id": "s" })),
        ("people_revoke_credential", json!({ "id": "c" })),
    ];
    for (id, arguments) in &refused {
        for dry in [true, false] {
            let (status, body) = act_as(&lab, id, &ana, arguments.clone(), dry).await;
            if dry
                && !matches!(
                    *id,
                    "people_add" | "people_set" | "people_remove" | "people_link"
                )
            {
                // These cannot be tried: refused before the role is asked.
                assert!(status >= 400, "{id}: {body}");
                continue;
            }
            assert_eq!(status, 403, "{id} (dry run {dry}): {body}");
        }
    }
    assert_eq!(version(&lab).await, v, "nothing was saved");
    // Nor does her device let one in as bea.
    let (_, code) = ask_to_sign_in(&lab).await;
    let (status, body) = admit(&lab, &ana, "bea", &code).await;
    assert_eq!(status, 403, "{body}");
    let (status, _) = get_as(&lab, "api/v1/sections", &bea).await;
    assert_eq!(status, 200, "bea's device still works");

    // ---- A screen's form acts only with the session's own token.
    let cookie = browser(&lab, support::OPERATOR_TOKEN).await;
    let (status, people) = page(&lab, "settings/people", &cookie).await;
    assert_eq!(status, 200, "{people}");
    let at = people.find("name=\"csrf\" value=\"").expect("a form") + 19;
    let csrf = people[at..at + 64].to_string();
    let add_zoe = serde_json::to_value(paapeos_core::presentation::ui::Command::call(
        "people_add",
        json!({ "name": "zoe", "role": "member", "version": v }),
    ))
    .unwrap();
    for wrong in ["", "forged", &"0".repeat(64)] {
        assert_eq!(press(&lab, &cookie, wrong, &add_zoe).await, 403);
    }
    assert_eq!(version(&lab).await, v, "no form without its token saved");
    // With it, the same form saves.
    let status = press(&lab, &cookie, &csrf, &add_zoe).await;
    assert!(status == 303 || status == 200, "{status}");
    assert_eq!(version(&lab).await, v + 1);

    // ---- No secret is kept or shown with the people.
    let (_, settings) = get_as(&lab, "api/v1/settings", support::OPERATOR_TOKEN).await;
    let (_, history) = get_as(&lab, "api/v1/settings/history", support::OPERATOR_TOKEN).await;
    let (_, screen) = page(&lab, "settings/people/ana", &cookie).await;
    let audit = serde_json::to_string(&lab.audit().await).unwrap();
    for (what, text) in [
        ("settings", &settings),
        ("history", &history),
        ("screen", &screen),
        ("audit", &audit),
    ] {
        for secret in [ana.as_str(), bea.as_str(), support::OPERATOR_TOKEN] {
            let tail = &secret[secret.len() - 24..];
            assert!(!text.contains(tail), "{what} shows a secret");
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn roster_details_are_for_operator_people_only() {
    let lab = Lab::start("people-roster-audience").await;
    let (status, added) = act(
        &lab,
        "people_add",
        json!({"name": "ana", "role": "member", "version": 0}),
    )
    .await;
    assert_eq!(status, 200, "{added}");

    let (status, added) = act(
        &lab,
        "settings_service_set",
        json!({"id": "diary", "adapter": "web", "url": "http://192.0.2.7", "version": 1}),
    )
    .await;
    assert_eq!(status, 200, "{added}");
    let (status, granted) = act(
        &lab,
        "access_set",
        json!({"kind": "service", "id": "diary", "person": "ana", "may": "read", "version": 2}),
    )
    .await;
    assert_eq!(status, 200, "{granted}");

    let (status, issued) = call(
        &lab,
        reqwest::Method::POST,
        "api/v1/credentials",
        support::OPERATOR_TOKEN,
        Some(json!({"name": "viewer-helper", "kind": "agent", "role": "viewer"})),
    )
    .await;
    assert_eq!(status, 201, "{issued}");
    let program = serde_json::from_str::<Value>(&issued).unwrap()["token"]
        .as_str()
        .unwrap()
        .to_string();

    for token in [support::VIEWER_TOKEN, program.as_str()] {
        let (status, settings) = get_as(&lab, "api/v1/settings", token).await;
        assert_eq!(status, 200, "{settings}");
        let settings: Value = serde_json::from_str(&settings).unwrap();
        assert!(settings["values"]
            .as_array()
            .into_iter()
            .flatten()
            .all(|value| {
                let key = value["key"].as_str().unwrap_or_default();
                !key.starts_with("people.") && !key.starts_with("access.")
            }));
        let (status, history) = get_as(&lab, "api/v1/settings/history", token).await;
        assert_eq!(status, 200, "{history}");
        assert!(!history.contains("people.ana"), "{history}");
        assert!(!history.contains("access."), "{history}");
        for path in ["settings/history", "settings/services/diary"] {
            let (_, body) = get_as(&lab, path, token).await;
            assert!(!body.contains("people.ana"), "{path}: {body}");
            assert!(!body.contains("access.services"), "{path}: {body}");
            assert!(!body.contains("Who may use it"), "{path}: {body}");
        }
        for path in ["settings/people", "settings/people/ana"] {
            let (status, body) = get_as(&lab, path, token).await;
            assert_eq!(status, 403, "{path}: {body}");
        }
    }

    let (status, settings) = get_as(&lab, "api/v1/settings", support::OPERATOR_TOKEN).await;
    assert_eq!(status, 200, "{settings}");
    assert!(settings.contains("people.ana"), "{settings}");
    assert!(settings.contains("access.services.diary"), "{settings}");
    let (_, diary) = get_as(&lab, "settings/services/diary", support::OPERATOR_TOKEN).await;
    assert!(diary.contains("Who may use it"), "{diary}");
    let (status, history) = get_as(&lab, "api/v1/settings/history", support::OPERATOR_TOKEN).await;
    assert_eq!(status, 200, "{history}");
    assert!(history.contains("people.ana"), "{history}");
    for path in ["settings/people", "settings/people/ana"] {
        let (status, body) = get_as(&lab, path, support::OPERATOR_TOKEN).await;
        assert_eq!(status, 200, "{path}: {body}");
        assert!(body.contains("ana"), "{path}: {body}");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn removing_a_person_ends_what_they_held_and_nobody_inherits_it() {
    let lab = Lab::start("people-departed").await;
    let v0 = version(&lab).await;
    let (status, added) = act(
        &lab,
        "people_add",
        json!({ "name": "ana", "role": "member", "version": v0 }),
    )
    .await;
    assert_eq!(status, 200, "{added}");
    let ana = device_of(&lab, "ana").await;
    let (status, added) = act(
        &lab,
        "people_add",
        json!({ "name": "bea", "role": "operator", "version": v0 + 1 }),
    )
    .await;
    assert_eq!(status, 200, "{added}");
    let bea = settled_device_of(&lab, "bea").await;
    // bea, an operator, issues a program from her own device; it is hers.
    let (status, issued) = call(
        &lab,
        reqwest::Method::POST,
        "api/v1/credentials",
        &bea,
        Some(json!({ "name": "bea-helper", "kind": "agent", "role": "viewer" })),
    )
    .await;
    assert_eq!(status, 201, "{issued}");
    let program = serde_json::from_str::<Value>(&issued).unwrap()["token"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(get_as(&lab, "api/v1/whoami", &program).await.0, 200);
    let ana_session = {
        let (_, sessions) = get_as(&lab, "api/v1/sessions", support::OPERATOR_TOKEN).await;
        assert!(sessions.contains("\"ana\""), "{sessions}");
        sessions
    };

    // ---- Removed: ended at once, not only refused at their next request.
    let v = version(&lab).await;
    for (name, step) in [("ana", 0), ("bea", 1)] {
        let (status, removed) = act(
            &lab,
            "people_remove",
            json!({ "name": name, "version": v + step }),
        )
        .await;
        assert_eq!(status, 200, "{removed}");
    }
    let (_, sessions) = get_as(&lab, "api/v1/sessions", support::OPERATOR_TOKEN).await;
    assert!(
        !sessions.contains("\"ana\""),
        "{sessions} (was {ana_session})"
    );
    let (_, credentials) = get_as(&lab, "api/v1/credentials", support::OPERATOR_TOKEN).await;
    assert!(!credentials.contains("bea-helper"), "{credentials}");
    assert_eq!(get_as(&lab, "api/v1/whoami", &program).await.0, 401);
    let audit = lab.audit().await;
    assert!(
        audit
            .iter()
            .any(|e| e.action == "credential.revoke" && e.target.contains("bea-helper")),
        "{audit:?}"
    );

    // ---- Added again under the same name, with nothing used between:
    // another person, who inherits nothing.
    let v = version(&lab).await;
    let (status, again) = act(
        &lab,
        "people_add",
        json!({ "name": "ana", "role": "member", "version": v }),
    )
    .await;
    assert_eq!(status, 200, "{again}");
    assert_eq!(get_as(&lab, "api/v1/whoami", &ana).await.0, 401);

    // ---- Nor does going back in the history bring a device back.
    let v = version(&lab).await;
    let (status, restored) = act(
        &lab,
        "settings_restore",
        json!({ "to": v0 + 2, "version": v }),
    )
    .await;
    assert_eq!(status, 200, "{restored}");
    assert_eq!(get_as(&lab, "api/v1/whoami", &ana).await.0, 401);
    assert_eq!(get_as(&lab, "api/v1/whoami", &bea).await.0, 401);
    assert_eq!(get_as(&lab, "api/v1/whoami", &program).await.0, 401);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_saved_demotion_invalidates_issued_access_even_if_cleanup_never_ran() {
    use paapeos_core::model::Role;
    let mut lab = Lab::start("people-crash-after-save").await;
    let v = version(&lab).await;
    assert_eq!(
        act(
            &lab,
            "people_add",
            json!({"name": "bea", "role": "operator", "version": v})
        )
        .await
        .0,
        200
    );
    let bea = settled_device_of(&lab, "bea").await;
    let (status, body) = call(
        &lab,
        reqwest::Method::POST,
        "api/v1/credentials",
        &bea,
        Some(json!({"name": "bea-helper", "kind": "agent", "role": "viewer"})),
    )
    .await;
    assert_eq!(status, 201, "{body}");
    let issued: Value = serde_json::from_str(&body).unwrap();
    let program = issued["token"].as_str().unwrap();
    assert_eq!(get_as(&lab, "api/v1/whoami", program).await.0, 200);
    for role in [Role::Viewer, Role::Operator] {
        lab.kill().await;
        // Model a crash after the overlay's write and before auth cleanup.
        {
            let stores = paapeos_store::open(&paapeos_store::StateSettings {
                path: Some(lab.dir.path().join("state.redb")),
                history_days: 0,
                sample_seconds: 60,
            })
            .unwrap();
            let mut saved = paapeos_app::settings::load(stores.state.as_ref())
                .await
                .unwrap();
            saved.version += 1;
            let person = saved.overlay.people.get_mut("bea").unwrap();
            person.role = Some(role);
            person.access_generation = Some(saved.version);
            stores
                .state
                .put(
                    paapeos_app::settings::CURRENT_KEY,
                    serde_json::to_vec(&saved).unwrap(),
                )
                .await
                .unwrap();
        }
        lab.restart().await;
        assert_eq!(get_as(&lab, "api/v1/whoami", program).await.0, 401);
        assert_eq!(get_as(&lab, "api/v1/whoami", &bea).await.0, 401);
    }
    // A tokenless operator counts as a way in only after their new device
    // has actually been admitted. They can then keep the house reachable.
    let fresh = device_of(&lab, "bea").await;
    let v = version(&lab).await;
    let (status, body) = act(
        &lab,
        "people_remove",
        json!({"name": "operator", "version": v}),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(get_as(&lab, "api/v1/settings", &fresh).await.0, 200);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn current_access_after_a_role_change_survives_restart_and_keeps_an_operator() {
    let mut lab = Lab::start("people-role-current").await;
    let v = version(&lab).await;
    assert_eq!(
        act(
            &lab,
            "people_set",
            json!({"name": "viewer", "role": "operator", "version": v})
        )
        .await
        .0,
        200
    );
    let device = settled_device_of(&lab, "viewer").await;
    let (status, body) = call(
        &lab,
        reqwest::Method::POST,
        "api/v1/credentials",
        &device,
        Some(json!({"name": "new-helper", "kind": "agent", "role": "viewer"})),
    )
    .await;
    assert_eq!(status, 201, "{body}");
    let issued: Value = serde_json::from_str(&body).unwrap();
    let program = issued["token"].as_str().unwrap();
    lab.restart().await;
    for token in [support::VIEWER_TOKEN, device.as_str(), program] {
        assert_eq!(get_as(&lab, "api/v1/whoami", token).await.0, 200);
    }
    // The file token still belongs to the original person, whose new role
    // is an operator. Their session and issued program use the new access generation.
    let v = version(&lab).await;
    let (status, body) = act(
        &lab,
        "people_remove",
        json!({"name": "operator", "version": v}),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(
        get_as(&lab, "api/v1/whoami", support::OPERATOR_TOKEN)
            .await
            .0,
        401
    );
    assert_eq!(get_as(&lab, "api/v1/settings", &device).await.0, 200);
}

/// Signs a browser in with the provider, as far as its answer: the status,
/// the page and the session's cookie, when there is one.
async fn through_the_provider(lab: &Lab) -> (u16, String, Option<String>) {
    let http = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap();
    let header = |answer: &reqwest::Response, name: &str| {
        let value = answer.headers().get(name)?.to_str().ok()?;
        Some(value.to_string())
    };
    let pressed = http
        .post(format!("{}/login/sso", lab.url()))
        .form(&[("next", "/")])
        .send()
        .await
        .unwrap();
    let kept = header(&pressed, "set-cookie").expect("the state cookie");
    let there = header(&pressed, "refresh").expect("the way to the provider");
    let there = there.trim_start_matches("0;url=");
    let answered = http.get(there).send().await.unwrap();
    let back = header(&answered, "location").expect("the way back");
    assert!(back.starts_with(&lab.url()), "{back}");
    let done = http
        .get(back)
        .header("cookie", kept.split(';').next().unwrap())
        .send()
        .await
        .unwrap();
    let session = done
        .headers()
        .get_all("set-cookie")
        .iter()
        .filter_map(|value| value.to_str().ok()?.split(';').next())
        .find(|pair| pair.starts_with("__Host-paapeos_session=") && !pair.ends_with('='))
        .map(str::to_string);
    (done.status().as_u16(), done.text().await.unwrap(), session)
}

/// The name of whoever has the cookie `session`; null for nobody.
async fn whoami(lab: &Lab, session: &str) -> Value {
    let (_, body) = page(lab, "api/v1/whoami", session).await;
    serde_json::from_str::<Value>(&body).unwrap()["name"].clone()
}

/// An account of the identity provider belongs to a person (ADR 84): added
/// through the catalog, signed in with, the same person as by any other way
/// in, through a restart, until it is unlinked or taken out.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_person_added_with_an_account_signs_in_through_the_provider() {
    let provider = provider::Provider::start();
    let mut lab = Lab::start_with(
        "people-accounts",
        LabOptions {
            // The holder of a token of the file has one from the start:
            // no group is listed, and somebody must be let in.
            extra: "[people.viewer]\naccounts = [\"viewer@example.com\"]\n".to_string(),
            oidc: Some(provider.section()),
            ..LabOptions::default()
        },
    )
    .await;
    let set = |id: &'static str, mut arguments: Value| {
        let lab = &lab;
        async move {
            arguments["version"] = json!(version(lab).await);
            let (status, answer) = act(lab, id, arguments).await;
            assert_eq!(status, 200, "{id}: {answer}\n{}", lab.server_log());
        }
    };
    set("settings_interface_set", json!({ "shell": true })).await;
    set(
        "people_add",
        json!({ "name": "ana", "role": "member", "accounts": ["Ana@Example.com"] }),
    )
    .await;

    // What each saved by the way in they had, they read by their account.
    let ana = device_of(&lab, "ana").await;
    let prefs = "api/v1/shell/prefs";
    for (token, sub, address, theme) in [
        (
            support::VIEWER_TOKEN,
            "1001",
            "viewer@example.com",
            "synthwave",
        ),
        (ana.as_str(), "1002", "ana@example.com", "cyberpunk"),
    ] {
        let theme = json!({ "theme": theme });
        let (status, saved) = call(
            &lab,
            reqwest::Method::PUT,
            prefs,
            token,
            Some(theme.clone()),
        )
        .await;
        assert_eq!(status, 200, "{saved}");
        provider.is(sub, address, true);
        let (status, body, session) = through_the_provider(&lab).await;
        assert_eq!(status, 200, "{body}\n{}", lab.server_log());
        let (status, read) = page(&lab, prefs, &session.expect("a session")).await;
        assert_eq!(status, 200, "{read}");
        let read: Value = serde_json::from_str(&read).unwrap();
        assert_eq!(read["theme"], theme["theme"], "{read}");
    }

    // The same person after a restart, the account linked still.
    let (_, _, session) = through_the_provider(&lab).await;
    let session = session.unwrap();
    lab.restart().await;
    assert_eq!(whoami(&lab, &session).await, "ana", "{}", lab.server_log());

    // Another account with her address is refused, until hers is unlinked.
    provider.is("1003", "ana@example.com", true);
    let (status, refused, none) = through_the_provider(&lab).await;
    assert_eq!(status, 403, "{refused}");
    assert!(none.is_none());
    let unlink = json!({ "name": "ana", "account": "ana@example.com" });
    let (status, _) = act_as(
        &lab,
        "people_account_unlink",
        support::VIEWER_TOKEN,
        unlink.clone(),
        false,
    )
    .await;
    assert_eq!(status, 403, "only an operator unlinks");
    let (status, unlinked) = act(&lab, "people_account_unlink", unlink).await;
    assert_eq!(status, 200, "{unlinked}");
    assert!(whoami(&lab, &session).await.is_null());
    let (status, _, session) = through_the_provider(&lab).await;
    assert_eq!(status, 200);
    let session = session.unwrap();
    assert_eq!(whoami(&lab, &session).await, "ana");

    // Taken out of her accounts, it lets nobody in.
    let v = version(&lab).await;
    let emptied = json!({ "name": "ana", "accounts": [], "version": v });
    let (status, answer) = act(&lab, "people_set", emptied).await;
    assert_eq!(status, 200, "{answer}");
    assert!(whoami(&lab, &session).await.is_null());
    assert_eq!(through_the_provider(&lab).await.0, 403);

    // One the file lists is forgotten when it is taken out there: listed
    // again, it is not still the account of before.
    provider.is("1001", "viewer@example.com", true);
    let (status, _, session) = through_the_provider(&lab).await;
    assert_eq!(status, 200);
    let session = session.unwrap();
    let listed = "accounts = [\"viewer@example.com\"]";
    lab.configure(|text| {
        assert!(text.contains(listed), "{text}");
        text.replace(listed, "accounts = []")
    });
    lab.restart().await;
    lab.configure(|text| text.replace("accounts = []", listed));
    lab.restart().await;
    assert!(whoami(&lab, &session).await.is_null());
    provider.is("1004", "viewer@example.com", true);
    let (status, body, _) = through_the_provider(&lab).await;
    assert_eq!(status, 200, "{body}");

    // An address goes to the audit log, never to the server's.
    let (_, audit) = get_as(&lab, "api/v1/audit", support::OPERATOR_TOKEN).await;
    assert!(audit.contains("sso_account_bound"), "{audit}");
    let log = lab.server_log();
    assert!(!log.contains("@example.com"), "{log}");
}

/// The action `id` as a page of the browser holding the `session` asks for it,
/// its cookie and its form token: the status and the body.
async fn with_cookie(
    lab: &Lab,
    (cookie, csrf): (&str, &str),
    id: &str,
    arguments: &Value,
    dry_run: bool,
) -> (u16, String) {
    let response = reqwest::Client::new()
        .post(format!("{}/api/v1/actions/{id}", lab.url()))
        .header(reqwest::header::COOKIE, cookie)
        .header(reqwest::header::ORIGIN, lab.url())
        .header("x-csrf-token", csrf)
        .json(&json!({ "arguments": arguments, "dry_run": dry_run }))
        .send()
        .await
        .unwrap();
    let status = response.status().as_u16();
    (status, response.text().await.unwrap())
}

/// Sets the password of the user `name` as the server's own account does.
async fn set_password(lab: &Lab, name: &str, password: &str) {
    use std::io::Write as _;
    use std::process::{Command, Stdio};
    let mut command = Command::new(env!("CARGO_BIN_EXE_paaped"));
    command
        .arg("--config")
        .arg(lab.dir.path().join("config.toml"))
        .args(["password", "--user", name])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let line = format!("{password}\n");
    let set = tokio::task::spawn_blocking(move || {
        let mut set = command.spawn().unwrap();
        let mut typed = set.stdin.take().unwrap();
        typed.write_all(line.as_bytes()).unwrap();
        drop(typed);
        set.wait_with_output().unwrap()
    });
    let set = set.await.unwrap();
    assert!(set.status.success(), "{set:?}");
}

/// Nor does it raise whoever signs in by themselves with a password (ADR 89).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_cookie_alone_raises_nobody_who_has_a_password() {
    let provider = provider::Provider::start();
    let lab = Lab::start_with(
        "people-raised",
        LabOptions {
            extra: "[people.bo]\nrole = \"operator\"\naccounts = [\"bo@example.com\"]\n\
                    [people.ana]\nrole = \"member\"\n[people.eva]\nrole = \"member\"\n"
                .to_string(),
            oidc: Some(provider.section()),
            ..LabOptions::default()
        },
    )
    .await;
    set_password(&lab, "ana", "a long walk home").await;
    provider.is("2001", "bo@example.com", true);
    let (_, _, bo) = through_the_provider(&lab).await;
    let bo = bo.expect("a session");
    let (_, shown) = page(&lab, "settings/people/ana", &bo).await;
    let csrf = hidden(&shown, "csrf").expect("a form");
    let held = (bo.as_str(), csrf.as_str());
    let v = version(&lab).await;
    let raised = |name: &str| json!({ "name": name, "role": "operator", "version": v });
    for dry_run in [true, false] {
        let (status, body) = with_cookie(&lab, held, "people_set", &raised("ana"), dry_run).await;
        assert_eq!(status, 403, "(dry run {dry_run}): {body}");
        assert!(body.contains("\"proof\""), "{body}");
    }
    assert_eq!(version(&lab).await, v, "nothing was saved");
    // Whoever has no way in of their own is let in by somebody, each time.
    let (status, body) = with_cookie(&lab, held, "people_set", &raised("eva"), false).await;
    assert_eq!(status, 200, "{body}");
}

/// A copy of an operator's cookie never becomes a way in that outlives it
/// (ADR 12, 84): it gives nobody an account, whichever way it asks, until
/// the operator proves who they are, which replaces that cookie.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_cookie_alone_gives_nobody_an_account_to_sign_in_with() {
    let provider = provider::Provider::start();
    let lab = Lab::start_with(
        "people-copied",
        LabOptions {
            extra: "[people.bo]\nrole = \"operator\"\naccounts = [\"bo@example.com\"]\n\
                    [people.ana]\nrole = \"operator\"\n"
                .to_string(),
            oidc: Some(provider.section()),
            ..LabOptions::default()
        },
    )
    .await;
    // One version of the settings has the address, and it was taken out.
    for listed in [json!(["thief@example.net"]), json!([])] {
        let v = version(&lab).await;
        let edit = json!({ "name": "ana", "accounts": listed, "version": v });
        let (status, answer) = act(&lab, "people_set", edit).await;
        assert_eq!(status, 200, "{answer}");
    }
    let v = version(&lab).await;

    provider.is("2001", "bo@example.com", true);
    let (_, _, bo) = through_the_provider(&lab).await;
    let bo = bo.expect("a session");
    let ana = "settings/people/ana";
    let typed = [("accounts", "thief@example.net")];
    let form = ["people_set", "name=\"accounts\""];
    let (status, refused) = submit(&lab, &bo, ana, &form, &typed).await;
    assert_eq!(status, 403, "{refused}");
    let prove = "/login?why=prove&amp;next=/settings/people/ana";
    assert!(refused.contains(prove), "{refused}");
    let add = json!({
        "name": "eve", "role": "member", "accounts": ["thief@example.net"], "version": v,
    });
    let back = json!({ "to": v - 1, "version": v });
    let (_, shown) = page(&lab, ana, &bo).await;
    let csrf = hidden(&shown, "csrf").expect("a form");
    let mine = json!({ "name": "ana", "accounts": ["thief@example.net"], "version": v });
    for (id, arguments) in [
        ("people_set", &mine),
        ("people_add", &add),
        ("settings_restore", &back),
    ] {
        for dry_run in [true, false] {
            let (status, body) = with_cookie(&lab, (&bo, &csrf), id, arguments, dry_run).await;
            assert_eq!(status, 403, "{id} (dry run {dry_run}): {body}");
            assert!(body.contains("\"proof\""), "{id}: {body}");
        }
    }
    assert_eq!(version(&lab).await, v, "nothing was saved");
    // The rest of what an operator does asks for nothing more.
    let renamed = [("display", "Ana Souza")];
    let (status, body) = submit(&lab, &bo, ana, &form, &renamed).await;
    assert!(status == 200 || status == 303, "{status}: {body}");

    // The provider cannot confirm it, so a token is typed; the cookie of
    // before is worth nothing from then on.
    let page_of = "login?why=prove&next=/settings/people/ana";
    let (_, asked) = page(&lab, page_of, &bo).await;
    assert!(asked.contains("does not confirm"), "{asked}");
    let token = [
        ("token", support::OPERATOR_TOKEN),
        ("next", "/settings/people/ana"),
    ];
    let (status, proved) = submit(&lab, &bo, page_of, &["action=\"/login\""], &token).await;
    assert_eq!(status, 303, "{proved}");
    assert_eq!(page(&lab, "api/v1/settings", &bo).await.0, 401);
    let listed = [("accounts", "ana@example.com")];
    let (status, body) = submit(&lab, &proved, ana, &form, &listed).await;
    assert!(status == 200 || status == 303, "{status}: {body}");
    provider.is("2002", "ana@example.com", true);
    assert_eq!(through_the_provider(&lab).await.0, 200);
}
