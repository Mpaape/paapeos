//! The ACME adapter against a real authority and a real DNS server, started
//! by `.github/live/reach/acme.sh` in the workflow `live.yml`. Without them
//! the test says it was skipped and passes, and proves nothing.

mod live;

use paapeos_core::config::Config;
use paapeos_core::exposure::certs::{IssuedState, Renewal};
use paapeos_core::model::time::now_unix;
use paapeos_core::ports::Providers;
use paapeos_providers::http::HttpSettings;
use paapeos_providers::registry;
use rustls::client::danger::ServerCertVerifier;
use rustls::client::WebPkiServerVerifier;
use rustls_pki_types::pem::PemObject;
use rustls_pki_types::{CertificateDer, PrivateKeyDer, ServerName, UnixTime};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// The key and the chain in place.
fn files(dir: &Path) -> (String, String) {
    let read = |file: &str| std::fs::read_to_string(dir.join("house").join(file)).expect(file);
    (read("privkey.pem"), read("fullchain.pem"))
}

/// Checks the chain against the authority's root as a browser would, for
/// each of `names`, and that `key` is the certificate's.
fn verify(key: &str, chain: &str, root: &Path, names: &[String]) {
    let mut roots = rustls::RootCertStore::empty();
    roots
        .add(CertificateDer::from_pem_file(root).expect("the root"))
        .expect("a root");
    #[allow(deprecated)]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let verifier = WebPkiServerVerifier::builder_with_provider(Arc::new(roots), provider)
        .build()
        .expect("a verifier");
    let chain: Vec<CertificateDer<'static>> = CertificateDer::pem_slice_iter(chain.as_bytes())
        .collect::<Result<_, _>>()
        .expect("a chain");
    assert!(chain.len() > 1, "the certificate and who signed it");
    for name in names {
        verifier
            .verify_server_cert(
                &chain[0],
                &chain[1..],
                &ServerName::try_from(name.clone()).expect("a name"),
                &[],
                UnixTime::now(),
            )
            .unwrap_or_else(|error| panic!("{name}: {error}"));
    }
    let key = PrivateKeyDer::from_pem_slice(key.as_bytes()).expect("a key");
    let key = rustls::crypto::ring::sign::any_supported_type(&key).expect("a key");
    rustls::sign::CertifiedKey::new(chain, key)
        .keys_match()
        .expect("the certificate is of this key");
}

#[tokio::test]
async fn acme() {
    let Some(product) = live::product("acme") else {
        return;
    };
    let zone = product.var("ZONE");
    let root = PathBuf::from(product.var("ROOT_FILE"));
    let state = root.with_file_name("state");
    std::fs::create_dir_all(&state).expect("a directory");
    let build = |token_file: &str| -> Providers {
        let config = Config::from_toml(&format!(
            "[[services]]\nid = \"house\"\nadapter = \"acme\"\ntoken_file = '{token_file}'\n\
             [services.options]\nnames = [\"{zone}\", \"*.{zone}\"]\ndirectory = \"{}\"\n\
             contact = \"ana@example.org\"\nagree_terms = true\nstate_dir = '{}'\n\
             resolver = \"{dns}\"\ndns = \"rfc2136\"\nserver = \"{dns}\"\nzone = \"{zone}\"\n\
             key_name = \"paapeos\"\n",
            product.url,
            state.display(),
            dns = product.var("DNS"),
        ))
        .expect("a valid file");
        let http = HttpSettings {
            extra_ca_files: vec![product.var("CA_FILE").into()],
            ..HttpSettings::default()
        };
        registry::build(&config.services, &http)
            .expect("it builds")
            .0
    };
    let providers = build(&product.token_file());
    let (issuer, acme) = (&providers.issuers[0].port, &providers.renewers[0].port);
    let now = now_unix();

    // The first certificate, for the domain and its wildcard.
    assert!(acme.due(now).await.expect("whether it is due"));
    let first = acme.renew(now, false).await.expect("a certificate");
    let Renewal::Renewed { issued, left } = &first else {
        panic!("{first:?}");
    };
    assert!(left.is_empty(), "its records were removed: {left:?}");
    assert_eq!(issued.state(now), IssuedState::Fine, "{issued:?}");
    let asked = [zone.clone(), format!("nas.{zone}")];
    let (key, chain) = files(&state);
    verify(&key, &chain, &root, &asked);

    // In its time, and not before.
    assert_eq!(acme.renew(now, false).await, Ok(Renewal::NotDue));
    let view = issuer.view().await.expect("the view");
    let renew_at = view.issued[0].renew_at.expect("when to renew");
    assert!(renew_at > now && Some(renew_at) < view.issued[0].not_after);
    assert!(acme.due(renew_at).await.expect("whether it is due"));

    // Asked for now: both files change, and still belong together.
    let second = acme.renew(now, true).await.expect("a renewal");
    let (new_key, new_chain) = files(&state);
    assert!(new_key != key && new_chain != chain);
    verify(&new_key, &new_chain, &root, &asked);

    // A DNS server that refuses the update: a reason, and the same files.
    let wrong = state.with_file_name("wrong");
    std::fs::write(&wrong, "d3Jvbmcgd3Jvbmcgd3Jvbmcgd3Jvbmcgd3Jvbmc=").expect("a file");
    let refusing = build(&wrong.display().to_string());
    let refused = refusing.renewers[0].port.renew(now, true).await;
    eprintln!("a wrong TSIG key: {refused:?}");
    assert!(refused.is_err());
    assert_eq!(files(&state), (new_key.clone(), new_chain));

    // No key in anything that is said.
    let account = std::fs::read_to_string(state.join(".acme").join("house.account.json"))
        .expect("the account");
    let account: serde_json::Value = serde_json::from_str(&account).expect("JSON");
    let account_key = account["credentials"]["key_pkcs8"].as_str().expect("a key");
    let said = format!("{first:?}{second:?}{refused:?}{view:?}");
    for secret in [account_key, new_key.lines().nth(1).expect("a line")] {
        assert!(secret.len() > 40 && !said.contains(secret));
    }
    #[cfg(unix)]
    for file in [
        "house/privkey.pem",
        "house/fullchain.pem",
        ".acme/house.account.json",
    ] {
        use std::os::unix::fs::PermissionsExt;
        let file = std::fs::metadata(state.join(file)).expect("a file");
        assert_eq!(file.permissions().mode() & 0o777, 0o600);
    }
}
