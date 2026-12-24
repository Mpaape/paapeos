//! Signing in against a real paapeOS router on a loopback port: the
//! program asks for a code, a person approves it from a browser, the
//! credential lands in the vault, and a revoked credential is forgotten.

use paapeos_app::Service;
use paapeos_client::{Client, ClientConfig};
use paapeos_core::config::Config;
use paapeos_core::presentation::i18n::I18n;
use paapeos_desktop::signin::{self, Credential, Standing, Start};
use paapeos_desktop::vault::{Keeper, Kept, MemoryVault, Vault};
use paapeos_store::MemoryStore;
use paapeos_web::auth::{hash_token, Auth, AuthSettings};
use paapeos_web::{router, AppState, ServerSettings};
use std::sync::Arc;
use std::time::Duration;

const OPERATOR: &str = "paapeos_operator-token-0123456789abcdef";

/// Serves a lab on a loopback port, in token mode or open, and returns its
/// address.
async fn serve(open: bool) -> String {
    let settings: AuthSettings = if open {
        AuthSettings::default()
    } else {
        toml::from_str(&format!(
            "mode = \"token\"\n[[tokens]]\nname = \"owner\"\nrole = \"operator\"\nsha256 = \"{}\"\n",
            hash_token(OPERATOR)
        ))
        .unwrap()
    };
    let store = Arc::new(MemoryStore::default());
    let service = Service::new(Default::default(), Vec::new(), Duration::from_millis(500))
        .with_audit(store.clone());
    let app = router(AppState {
        service: Arc::new(service),
        adapters: Vec::new(),
        config: Config::default(),
        server: ServerSettings::default(),
        auth: Auth::from_settings(&settings)
            .unwrap()
            .with_sessions(store.clone(), store, true),
        i18n: I18n::load().unwrap(),
        sections: paapeos_core::sections::SectionCatalog::default(),
        version: "test",
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    format!("http://{address}")
}

fn config(url: &str) -> ClientConfig {
    ClientConfig::new(url)
        .unwrap()
        .system_proxy(false)
        .with_timeout(Duration::from_secs(5))
}

/// Approves `pending` from a browser signed in with the owner's token, as the
/// approval page's form does: with the verification code the program shows,
/// naming it `name`.
async fn approve(url: &str, pending: &signin::Pending, name: &str) {
    let user_code = pending.user_code.as_str();
    let shown = pending
        .verification
        .as_deref()
        .expect("the code to compare");
    let http = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .no_proxy()
        .build()
        .unwrap();
    let signed_in = http
        .post(format!("{url}/login"))
        .form(&[("token", OPERATOR), ("next", "/")])
        .send()
        .await
        .unwrap();
    let cookie = signed_in.headers()["set-cookie"]
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_string();
    let page = http
        .get(format!("{url}/device?code={user_code}"))
        .header("cookie", &cookie)
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    let marker = "name=\"csrf\" value=\"";
    let start = page.find(marker).expect("the approval form") + marker.len();
    let csrf = &page[start..start + 64];
    let status = http
        .post(format!("{url}/device"))
        .header("cookie", &cookie)
        .form(&[
            ("code", user_code),
            ("role", "viewer"),
            ("name", name),
            ("typed", shown),
            ("decision", "approve"),
            ("csrf", csrf),
        ])
        .send()
        .await
        .unwrap()
        .status();
    assert!(
        status.is_success() || status.is_redirection(),
        "approval: {status}"
    );
}

#[tokio::test]
async fn a_new_desktop_signs_in_by_approval_and_stays_signed_in() {
    let url = serve(false).await;
    let config = config(&url);
    let vault = Arc::new(MemoryVault::default());
    let keeper = Keeper::new(Box::new(SharedVault(vault.clone())));

    assert_eq!(
        signin::start(&config, &keeper).await.unwrap(),
        Start::SignIn
    );

    let client = Client::new(config.clone()).unwrap();
    let pending = signin::ask(&client, &signin::device_name()).await.unwrap();
    assert_eq!(pending.user_code.len(), 9, "{}", pending.user_code);
    assert!(pending
        .verification_uri_complete
        .contains(&pending.user_code));
    assert!(pending
        .qr_svg
        .as_deref()
        .is_some_and(|svg| svg.contains("<svg")));

    approve(&url, &pending, "desktop").await;
    let credential = signin::wait(&client, &pending).await.unwrap();
    assert!(credential.expose().starts_with("paapeos_device_"));
    assert_eq!(
        signin::finish(&config, &keeper, &credential),
        Kept::InTheVault
    );
    let server = config.base().as_str();
    assert_eq!(
        vault.load(server).unwrap().as_deref(),
        Some(credential.expose())
    );

    // The next start finds it, and the server knows who it is.
    match signin::start(&config, &keeper).await.unwrap() {
        Start::SignedIn {
            credential: kept,
            name,
        } => {
            assert_eq!(kept, credential);
            assert_eq!(name, "owner/desktop");
        }
        other => panic!("expected to be signed in, got {other:?}"),
    }

    // Revoked from another device: the next start forgets it and asks again.
    let owner = Client::new(config.clone().with_token(OPERATOR)).unwrap();
    let sessions = owner.sessions().await.unwrap();
    let paapeos_core::Section::Ready(sessions) = sessions.sessions else {
        panic!("the sessions are listed");
    };
    let device = sessions
        .iter()
        .find(|session| session.name == "owner/desktop")
        .expect("the desktop is listed under Devices");
    owner.revoke_session(&device.id).await.unwrap();
    assert_eq!(
        signin::start(&config, &keeper).await.unwrap(),
        Start::SignIn
    );
    assert_eq!(vault.load(server).unwrap(), None);
}

#[tokio::test]
async fn a_server_with_no_sign_in_is_opened_as_it_is() {
    let url = serve(true).await;
    let keeper = Keeper::new(Box::new(MemoryVault::default()));
    assert_eq!(
        signin::start(&config(&url), &keeper).await.unwrap(),
        Start::Open
    );
}

#[tokio::test]
async fn an_unreachable_server_keeps_the_credential() {
    let vault = Arc::new(MemoryVault::default());
    let keeper = Keeper::new(Box::new(SharedVault(vault.clone())));
    // A port nothing listens on.
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    drop(listener);
    let config = config(&url);
    let server = config.base().as_str().to_string();
    vault.store(&server, "paapeos_device_kept").unwrap();
    assert!(signin::start(&config, &keeper).await.is_err());
    assert_eq!(
        vault.load(&server).unwrap().as_deref(),
        Some("paapeos_device_kept")
    );
}

/// A vault the test keeps a handle on.
struct SharedVault(Arc<MemoryVault>);

impl Vault for SharedVault {
    fn load(&self, server: &str) -> Result<Option<String>, paapeos_desktop::vault::VaultError> {
        self.0.load(server)
    }
    fn store(
        &self,
        server: &str,
        credential: &str,
    ) -> Result<(), paapeos_desktop::vault::VaultError> {
        self.0.store(server, credential)
    }
    fn forget(&self, server: &str) -> Result<(), paapeos_desktop::vault::VaultError> {
        self.0.forget(server)
    }
}

#[tokio::test]
async fn a_refusal_forgets_the_credential_only_once_the_server_confirms_it() {
    let url = serve(false).await;
    let config = config(&url);
    let vault = Arc::new(MemoryVault::default());
    let keeper = Keeper::new(Box::new(SharedVault(vault.clone())));
    let client = Client::new(config.clone()).unwrap();
    let pending = signin::ask(&client, &signin::device_name()).await.unwrap();
    approve(&url, &pending, "desktop").await;
    let credential = signin::wait(&client, &pending).await.unwrap();
    let _ = signin::finish(&config, &keeper, &credential);
    let server = config.base().as_str().to_string();

    // One refused request (a route it may not call, a moment of trouble)
    // does not cost the device its credential.
    let asked = Some(&credential);
    assert_eq!(
        signin::confirm_revoked(&config, asked, &keeper)
            .await
            .unwrap(),
        Standing::Same
    );
    assert_eq!(
        vault.load(&server).unwrap().as_deref(),
        Some(credential.expose())
    );

    // Revoked for real: the server says so, and the credential is forgotten.
    let owner = Client::new(config.clone().with_token(OPERATOR)).unwrap();
    let paapeos_core::Section::Ready(sessions) = owner.sessions().await.unwrap().sessions else {
        panic!("the sessions are listed");
    };
    let device = sessions.iter().find(|s| s.name == "owner/desktop").unwrap();
    owner.revoke_session(&device.id).await.unwrap();
    assert_eq!(
        signin::confirm_revoked(&config, asked, &keeper)
            .await
            .unwrap(),
        Standing::Revoked
    );
    assert_eq!(vault.load(&server).unwrap(), None);
}

#[tokio::test]
async fn a_newer_sign_in_is_not_forgotten_for_the_one_that_was_asked_about() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let config = config(&format!("http://{}", listener.local_addr().unwrap()));
    let server = config.base().as_str().to_string();
    let vault = Arc::new(MemoryVault::default());
    vault.store(&server, "paapeos_device_old").unwrap();
    // The person signs in again while the server is being asked.
    let again = (vault.clone(), server.clone());
    let app = axum::Router::new().fallback(move || async move {
        again.0.store(&again.1, "paapeos_device_new").unwrap();
        axum::http::StatusCode::UNAUTHORIZED
    });
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let keeper = Keeper::new(Box::new(SharedVault(vault.clone())));
    let old = Credential::new("paapeos_device_old");
    assert_eq!(
        signin::confirm_revoked(&config, Some(&old), &keeper)
            .await
            .unwrap(),
        Standing::Same
    );
    assert_eq!(
        vault.load(&server).unwrap().as_deref(),
        Some("paapeos_device_new")
    );
}

#[tokio::test]
async fn a_server_that_let_everybody_in_is_left_only_when_it_asks_for_a_sign_in() {
    let keeper = Keeper::new(Box::new(MemoryVault::default()));
    // It answers 401 to actions while it is open, and that says nothing.
    for (open, standing) in [(true, Standing::Same), (false, Standing::AsksNow)] {
        let config = config(&serve(open).await);
        assert_eq!(
            signin::confirm_revoked(&config, None, &keeper)
                .await
                .unwrap(),
            standing
        );
    }
}
