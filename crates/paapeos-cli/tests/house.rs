//! The command line against a house whose certificate an authority of its
//! own signed, which this machine does not know: what it is told, what it is
//! asked to compare, and what it never sends.

use paapeos_cli::args::Cli;
use paapeos_cli::commands::execute;
use paapeos_cli::config::{Environment, Settings, UserConfig};
use paapeos_cli::explain::explained;
use paapeos_cli::{CliError, Texts};
use paapeos_client::{Client, ClientConfig, ClientError};
use paapeos_core::exposure::certs::fingerprint;
use paapeos_core::presentation::i18n::Lang;
use rcgen::{BasicConstraints, CertificateParams, CertifiedIssuer, IsCa, KeyPair};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio_rustls::rustls::pki_types::PrivateKeyDer;
use tokio_rustls::rustls::{crypto::ring, ServerConfig};

struct House {
    url: String,
    /// Its authority, in PEM, and its fingerprint.
    pem: String,
    fingerprint: String,
    /// The head of every request it was sent.
    asked: Arc<Mutex<Vec<String>>>,
}

impl House {
    /// A server that says of itself whatever its authority says, as somebody
    /// between this machine and the house would too.
    async fn open() -> House {
        House::saying(true).await
    }

    /// The same, which gives its authority only when it `knows` it.
    async fn saying(knows: bool) -> House {
        let mut params = CertificateParams::default();
        params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
        let authority = CertifiedIssuer::self_signed(params, KeyPair::generate().unwrap()).unwrap();
        let key = KeyPair::generate().unwrap();
        let certificate = CertificateParams::new(vec!["127.0.0.1".to_owned()])
            .unwrap()
            .signed_by(&key, &authority)
            .unwrap();
        #[allow(deprecated)]
        let config = ServerConfig::builder_with_provider(Arc::new(ring::default_provider()))
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(
                vec![certificate.der().clone()],
                PrivateKeyDer::try_from(key.serialize_der()).unwrap(),
            )
            .unwrap();
        let acceptor = tokio_rustls::TlsAcceptor::from(Arc::new(config));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let house = House {
            url: format!("https://{}/", listener.local_addr().unwrap()),
            pem: authority.pem(),
            fingerprint: fingerprint(authority.der()),
            asked: Arc::default(),
        };
        let (asked, trust) = (house.asked.clone(), house.trust());
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let (acceptor, asked, trust) = (acceptor.clone(), asked.clone(), trust.clone());
                tokio::spawn(async move {
                    let Ok(mut stream) = acceptor.accept(stream).await else {
                        return;
                    };
                    let mut head = Vec::new();
                    while !head.windows(4).any(|end| end == b"\r\n\r\n") {
                        if stream.read_buf(&mut head).await.unwrap_or(0) == 0 {
                            return;
                        }
                    }
                    let head = String::from_utf8_lossy(&head).to_lowercase();
                    let body = match head.split(' ').nth(1).unwrap_or_default() {
                        "/api/v1/trust" => trust,
                        "/api/v1/whoami" => {
                            r#"{"mode":"token","signed_in":true,"name":"ana","role":"viewer"}"#
                                .to_owned()
                        }
                        _ => "{}".to_owned(),
                    };
                    let status = if knows || !head.contains("/api/v1/trust ") {
                        "200 OK"
                    } else {
                        "404 Not Found"
                    };
                    asked.lock().unwrap().push(head);
                    let answer = format!(
                        "HTTP/1.1 {status}\r\ncontent-type: application/json\r\n\
                         content-length: {}\r\nconnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    let _ = stream.write_all(answer.as_bytes()).await;
                    let _ = stream.shutdown().await;
                });
            }
        });
        house
    }

    fn trust(&self) -> String {
        serde_json::json!({
            "subject": "CN=Example House",
            "fingerprint": self.fingerprint,
            "pem": self.pem,
        })
        .to_string()
    }

    /// Whether any request carried a credential.
    fn was_given_a_credential(&self) -> bool {
        let asked = self.asked.lock().unwrap();
        asked.iter().any(|head| head.contains("authorization:"))
    }
}

fn scratch(files: &tempfile::TempDir, name: &str) -> PathBuf {
    let dir = files
        .path()
        .join(format!("paapeos-cli-house-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

async fn run(args: &[&str], config: &Path) -> Result<String, CliError> {
    let cli = Cli::read(std::iter::once("paapeos").chain(args.iter().copied())).unwrap();
    let file = UserConfig::load(config).unwrap();
    let env = Environment::default();
    let settings = Settings::combine(&cli.global, file, config.to_path_buf(), &env);
    let mut out = Vec::new();
    execute(&cli, &settings, &mut out).await?;
    Ok(String::from_utf8(out).unwrap())
}

#[tokio::test]
async fn trust_shows_an_unknown_houses_fingerprint_and_sends_it_no_credential() {
    let files = tempfile::TempDir::with_prefix("paapeos-cli-house-").unwrap();
    let house = House::open().await;
    let dir = scratch(&files, "trust");
    let config = dir.join("config.toml");
    let file = format!(
        "url = \"{}\"\ntoken = \"paapeos_kept-0123456789\"\n",
        house.url
    );
    std::fs::write(&config, file).unwrap();
    let authority = dir.join("given.pem");
    std::fs::write(&authority, &house.pem).unwrap();
    let given = authority.to_str().unwrap();
    // The second is a connection this same authority vouches for: that its
    // own answers agree with it says nothing.
    for more in [&[][..], &["--ca-cert", given][..]] {
        let args = [&["trust", "install", "--dry-run"][..], more].concat();
        let shown = run(&args, &config).await.unwrap();
        assert!(shown.contains(&house.fingerprint), "{shown}");
        assert!(shown.contains("Nothing but you can check it"), "{shown}");
        assert!(!shown.contains("gives the same fingerprint"), "{shown}");
    }
    assert!(!house.was_given_a_credential());
    let other = ["trust", "install", "--yes", "--fingerprint", "AB:CD"];
    let refused = run(&other, &config).await.unwrap_err().to_string();
    assert!(refused.contains("do not match"), "{refused}");
}

#[tokio::test]
async fn login_at_an_unknown_house_needs_somebody_to_compare_or_its_authority() {
    let files = tempfile::TempDir::with_prefix("paapeos-cli-house-").unwrap();
    let house = House::open().await;
    let dir = scratch(&files, "login");
    let config = dir.join("config.toml");
    let token = "paapeos_given-0123456789";
    let login = ["--url", &house.url, "--token", token, "login"];
    // No terminal: nobody compared anything, so nothing is sent or kept.
    let refused = run(&login, &config).await.unwrap_err();
    assert_eq!(refused.exit_code(), 2);
    assert!(refused.to_string().contains("--ca-cert"), "{refused}");
    assert!(!house.was_given_a_credential());
    assert!(!config.exists());
    let authority = dir.join("house.pem");
    std::fs::write(&authority, &house.pem).unwrap();
    let with_it = [&login[..], &["--ca-cert", authority.to_str().unwrap()]].concat();
    let saved = run(&with_it, &config).await.unwrap();
    assert!(saved.contains("ana (viewer)"), "{saved}");
    let kept = UserConfig::load(&config).unwrap();
    assert_eq!(kept.ca_cert, Some(authority));
}

#[tokio::test]
async fn a_house_that_does_not_say_who_signs_for_it_is_told_apart() {
    let files = tempfile::TempDir::with_prefix("paapeos-cli-house-").unwrap();
    let house = House::saying(false).await;
    let dir = scratch(&files, "silent");
    let login = ["--url", &house.url, "--token", "paapeos_given-1", "login"];
    let refused = run(&login, &dir.join("config.toml")).await.unwrap_err();
    assert!(refused.to_string().contains("does not say"), "{refused}");
    assert!(!house.was_given_a_credential());
}

#[tokio::test]
async fn a_person_is_told_what_to_run_in_their_language() {
    let house = House::open().await;
    let client = Client::new(ClientConfig::new(&house.url).unwrap()).unwrap();
    let unknown = client.whoami().await.unwrap_err();
    for lang in Lang::ALL {
        let texts = Texts::new(lang);
        let said = |signed, error: &ClientError| {
            let url = "https://paapeos.homelab.example";
            let said = explained(&texts, url, signed, error).unwrap();
            format!("{} {}", said.line, said.todo.unwrap_or_default())
        };
        let login = "paapeos login --url https://paapeos.homelab.example";
        assert!(said(true, &unknown).contains(login), "{lang:?}");
        let refused = ClientError::Unauthorized("the bearer token is not valid".into());
        let (never, no_longer) = (said(false, &refused), said(true, &refused));
        assert_ne!(never, no_longer);
        for said in [never, no_longer] {
            assert!(said.contains("paapeos login"), "{lang:?}: {said}");
            assert!(!said.contains("bearer"), "{lang:?}: {said}");
        }
        let old = ClientError::Incompatible {
            server: "9.0.0".into(),
            reason: "the server serves clients from 9.0.0".into(),
        };
        assert!(said(true, &old).contains("9.0.0"));
    }
}
