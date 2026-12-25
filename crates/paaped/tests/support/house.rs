//! The people of a house in the end-to-end tests: changing its settings
//! through the action catalog, letting devices in, and asking the server as
//! each of them.

use super::{Lab, OPERATOR_TOKEN};
use serde_json::{json, Value};

const DEVICE_GRANT: &str = "urn:ietf:params:oauth:grant-type:device_code";

/// Asks the server as the holder of `token`: its status and body.
pub async fn call(
    lab: &Lab,
    method: reqwest::Method,
    path: &str,
    token: &str,
    body: Option<Value>,
) -> (u16, String) {
    let mut request = reqwest::Client::new()
        .request(method, format!("{}/{path}", lab.url()))
        .bearer_auth(token);
    if let Some(body) = body {
        request = request.json(&body);
    }
    let response = request.send().await.unwrap();
    let status = response.status().as_u16();
    (status, response.text().await.unwrap())
}

/// Reads `path` as the holder of `token`: its status and body.
pub async fn get_as(lab: &Lab, path: &str, token: &str) -> (u16, String) {
    call(lab, reqwest::Method::GET, path, token, None).await
}

/// Runs the action `id` as the lab's operator; its status and body.
pub async fn act(lab: &Lab, id: &str, arguments: Value) -> (u16, Value) {
    act_as(lab, id, OPERATOR_TOKEN, arguments, false).await
}

/// Runs, or with `dry` only tries, the action `id` as the holder of `token`.
pub async fn act_as(lab: &Lab, id: &str, token: &str, arguments: Value, dry: bool) -> (u16, Value) {
    let (status, text) = call(
        lab,
        reqwest::Method::POST,
        &format!("api/v1/actions/{id}"),
        token,
        Some(json!({ "arguments": arguments, "dry_run": dry })),
    )
    .await;
    (
        status,
        serde_json::from_str(&text).unwrap_or(Value::String(text)),
    )
}

/// The version of the settings, which every change of them names.
pub async fn version(lab: &Lab) -> u64 {
    let (status, text) = get_as(lab, "api/v1/settings", OPERATOR_TOKEN).await;
    assert_eq!(status, 200, "{text}");
    serde_json::from_str::<Value>(&text).unwrap()["version"]
        .as_u64()
        .unwrap()
}

/// A program asks to sign in: its device code and the short code it shows.
pub async fn ask_to_sign_in(lab: &Lab) -> (String, String) {
    ask_to_sign_in_as(lab, "Phone").await
}

/// The same, for a program that calls its device `device`.
pub async fn ask_to_sign_in_as(lab: &Lab, device: &str) -> (String, String) {
    let response = reqwest::Client::new()
        .post(format!("{}/api/v1/device/code", lab.url()))
        .form(&[("device_name", device)])
        .send()
        .await
        .unwrap();
    assert_eq!(response.status().as_u16(), 200);
    let body: Value = response.json().await.unwrap();
    (
        body["device_code"].as_str().unwrap().to_string(),
        body["user_code"].as_str().unwrap().to_string(),
    )
}

/// What the device collects with `device_code`.
pub async fn collect(lab: &Lab, device_code: &str) -> (u16, Value) {
    let response = reqwest::Client::new()
        .post(format!("{}/api/v1/device/token", lab.url()))
        .form(&[("grant_type", DEVICE_GRANT), ("device_code", device_code)])
        .send()
        .await
        .unwrap();
    let status = response.status().as_u16();
    (status, response.json().await.unwrap())
}

/// Lets the device waiting with `code` in for `name`, with the personal
/// token `token` as the approver's proof: its status and body.
pub async fn admit(lab: &Lab, token: &str, name: &str, code: &str) -> (u16, String) {
    call(
        lab,
        reqwest::Method::POST,
        "api/v1/device/approve",
        token,
        Some(json!({ "code": code, "person": name })),
    )
    .await
}

/// Lets a device in for `name` and returns the credential it collects.
pub async fn device_of(lab: &Lab, name: &str) -> String {
    named_device_of(lab, name, "Phone").await
}

/// The same, for a device called `device`.
pub async fn named_device_of(lab: &Lab, name: &str, device: &str) -> String {
    let (device_code, user_code) = ask_to_sign_in_as(lab, device).await;
    let (status, invited) = admit(lab, OPERATOR_TOKEN, name, &user_code).await;
    assert_eq!(status, 200, "{invited}");
    let (status, credential) = collect(lab, &device_code).await;
    assert_eq!(status, 200, "{credential}");
    credential["access_token"].as_str().unwrap().to_string()
}

/// A device of the person `name` that the server's own command let in: it has
/// no first day (ADR 86), so it issues credentials at once.
pub async fn settled_device_of(lab: &Lab, name: &str) -> String {
    let asked: Value = reqwest::Client::new()
        .post(format!("{}/api/v1/device/code", lab.url()))
        .form(&[("device_name", "Phone")])
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_paaped"));
    command
        .arg("--config")
        .arg(lab.dir.path().join("config.toml"))
        .args(["approve", asked["verification_code"].as_str().unwrap()])
        .args(["--user", name])
        .stdin(std::process::Stdio::null());
    let done = tokio::task::spawn_blocking(move || command.output().unwrap())
        .await
        .unwrap();
    assert!(done.status.success(), "{done:?}");
    let (status, credential) = collect(lab, asked["device_code"].as_str().unwrap()).await;
    assert_eq!(status, 200, "{credential}");
    credential["access_token"].as_str().unwrap().to_string()
}

/// The value of the hidden field `name` in the form `form`, as sent.
pub fn hidden(form: &str, name: &str) -> Option<String> {
    let after = form.split(&format!("name=\"{name}\" value=\"")).nth(1)?;
    let value = after.split('"').next()?;
    Some(
        value
            .replace("&quot;", "\"")
            .replace("&#39;", "'")
            .replace("&lt;", "<")
            .replace("&gt;", ">")
            .replace("&amp;", "&"),
    )
}

/// Signs in to the web pages with `token`: the session cookie.
pub async fn browser(lab: &Lab, token: &str) -> String {
    let response = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap()
        .post(format!("{}/login", lab.url()))
        .form(&[("token", token), ("next", "/")])
        .send()
        .await
        .unwrap();
    assert_eq!(response.status().as_u16(), 303);
    response
        .headers()
        .get_all(reqwest::header::SET_COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .find(|value| !value.contains("Max-Age=0"))
        .and_then(|value| value.split(';').next())
        .expect("a session cookie")
        .to_string()
}

/// The page at `path` for the browser holding `cookie`.
pub async fn page(lab: &Lab, path: &str, cookie: &str) -> (u16, String) {
    let response = reqwest::Client::new()
        .get(format!("{}/{path}", lab.url()))
        .header(reqwest::header::COOKIE, cookie)
        .send()
        .await
        .unwrap();
    let status = response.status().as_u16();
    (status, response.text().await.unwrap())
}

/// An MCP call with `token`: its status and body.
pub async fn mcp(lab: &Lab, token: &str, method: &str, params: Value) -> (u16, String) {
    call(
        lab,
        reqwest::Method::POST,
        "mcp",
        token,
        Some(json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params })),
    )
    .await
}

/// A browser of `name`, let in by the link an operator makes for them: its
/// session cookie.
pub async fn browser_of(lab: &Lab, name: &str) -> String {
    let (status, invited) = call(
        lab,
        reqwest::Method::POST,
        "api/v1/device/invite",
        OPERATOR_TOKEN,
        Some(json!({ "person": name })),
    )
    .await;
    assert_eq!(status, 200, "{invited}");
    let invited: Value = serde_json::from_str(&invited).unwrap();
    let (_, ticket) = invited["url"].as_str().unwrap().split_once('#').unwrap();
    let response = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap()
        .post(format!("{}/device/enrol", lab.url()))
        .header(reqwest::header::ORIGIN, lab.url())
        .form(&[("ticket", ticket)])
        .send()
        .await
        .unwrap();
    assert_eq!(response.status().as_u16(), 303);
    response
        .headers()
        .get_all(reqwest::header::SET_COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .filter_map(|value| value.split(';').next())
        .collect::<Vec<_>>()
        .join("; ")
}

/// Lets a program in as `<person>/tv`, the way the person does it: from
/// their own browser, on the page that shows the code.
pub async fn television(lab: &Lab, person: &str) -> String {
    let cookie = browser_of(lab, person).await;
    let (device_code, code) = ask_to_sign_in(lab).await;
    let (status, asking) = page(lab, &format!("device?code={code}"), &cookie).await;
    assert_eq!(status, 200, "{asking}");
    let csrf = hidden(&asking, "csrf").expect("the form that approves");
    let approved = reqwest::Client::new()
        .post(format!("{}/device", lab.url()))
        .header(reqwest::header::COOKIE, &cookie)
        .header(reqwest::header::ORIGIN, lab.url())
        .form(&[
            ("code", code.as_str()),
            ("role", "member"),
            ("name", "tv"),
            ("typed", code.as_str()),
            ("csrf", &csrf),
        ])
        .send()
        .await
        .unwrap();
    assert_eq!(approved.status().as_u16(), 200);
    let (status, credential) = collect(lab, &device_code).await;
    assert_eq!(status, 200, "{credential}");
    assert_eq!(credential["name"], format!("{person}/tv"));
    credential["access_token"].as_str().unwrap().to_string()
}
