//! The ways into the lab from outside against the real products, started by
//! the scripts of `.github/live/access` in the workflow `live.yml`. A device
//! that is really there uses what enrolling gave back. Without the products
//! each test says it was skipped and passes, and proves nothing.

mod live;

use paapeos_core::model::time;
use paapeos_core::network::access::{ConfigFormat, Peer};
use paapeos_core::network::{AccessKind, AccessPath};
use paapeos_core::ports::ProviderError;
use std::io::Write;
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::Duration;

/// Long enough for a server to notice that a device came or went.
const NOTICED: Duration = Duration::from_secs(90);

/// The way in the configuration file describes.
fn way_in(adapter: &str, url: &str, token_file: &str, options: &str) -> Arc<dyn AccessPath> {
    let providers = live::providers(&format!(
        "[[services]]\nid = \"way-in\"\nadapter = \"{adapter}\"\nurl = '{url}'\ntoken_file = '{token_file}'\n[services.options]\n{options}"
    ));
    providers.access.first().expect("a way in").port.clone()
}

/// Runs `script` on the device, with `input`, and says whether it worked.
/// The script and the input may hold a secret, so neither is ever printed.
fn on_the_phone(script: &str, input: &str) -> bool {
    let mut child = Command::new("docker")
        .args(["exec", "-i", "phone", "sh", "-c", script])
        .stdin(Stdio::piped())
        .spawn()
        .expect("docker");
    child
        .stdin
        .take()
        .expect("its input")
        .write_all(input.as_bytes())
        .expect("it reads");
    child.wait().expect("it ends").success()
}

/// The peer `id`, once `is` says it is as expected.
async fn peer(way_in: &Arc<dyn AccessPath>, what: &str, is: impl Fn(&Peer) -> bool) -> Peer {
    let is = &is;
    live::eventually(what, NOTICED, move || async move {
        let peers = way_in.peers().await.expect("the peers");
        peers.into_iter().find(|peer| is(peer))
    })
    .await
}

/// A credential the product does not know is said to be that.
async fn refuses_a_wrong_credential(adapter: &str, url: &str, options: &str) {
    let wrong = std::env::temp_dir().join(format!("paapeos-live-access-{}", std::process::id()));
    std::fs::write(&wrong, "not-a-credential").expect("a file");
    let stranger = way_in(adapter, url, wrong.to_str().expect("a UTF-8 path"), options);
    let refused = stranger.peers().await;
    std::fs::remove_file(wrong).ok();
    let refused = refused.expect_err("a wrong credential");
    assert!(
        matches!(refused, ProviderError::Unauthorized(_)),
        "{refused:?}"
    );
}

#[tokio::test]
async fn headscale() {
    let Some(product) = live::product("headscale") else {
        return;
    };
    let options = "user = \"family\"\npublic_url = \"http://headscale:8080\"\n";
    let mesh = way_in("headscale", &product.url, &product.token_file(), options);
    assert_eq!(mesh.kind(), AccessKind::Mesh);
    assert_eq!(mesh.peers().await.expect("the peers"), []);
    let endpoint = mesh.endpoint().await.expect("asked").expect("an address");
    assert_eq!(endpoint.host, "headscale");

    // The command a person is shown is the command the device runs.
    let enrolment = mesh.enrol("ana-phone").await.expect("a key");
    assert_eq!(enrolment.format, ConfigFormat::Command);
    assert!(enrolment.expires.is_some_and(|at| at > time::now_unix()));
    let join = format!("timeout 60 {}", enrolment.config);
    assert!(on_the_phone(&join, ""), "the device did not join");

    let online = peer(&mesh, "the device online", |peer| peer.online == Some(true)).await;
    assert_eq!(online.name, "ana-phone");
    assert_eq!(online.owner.as_deref(), Some("family"));
    assert_eq!(online.addresses.len(), 2, "{online:?}");
    assert!(online.addresses[0].starts_with("100.64."), "{online:?}");
    assert!(online.enabled);

    // It leaves, and it is said.
    assert!(on_the_phone("tailscale down", ""));
    let offline = peer(&mesh, "the device offline", |peer| {
        peer.online == Some(false)
    })
    .await;
    assert_eq!(offline.id, online.id);
    assert!(
        offline
            .last_seen
            .is_some_and(|at| time::now_unix().abs_diff(at) < 300),
        "{offline:?}"
    );

    // Taken out, it is gone, and the key it used lets nobody in again.
    mesh.revoke(&online.id).await.expect("revoked");
    assert_eq!(mesh.peers().await.expect("the peers"), []);
    let again = format!("timeout 20 {} --force-reauth", enrolment.config);
    assert!(!on_the_phone(&again, ""), "a used key let a device in");
    assert_eq!(mesh.peers().await.expect("the peers"), []);
    let gone = mesh.revoke(&online.id).await.expect_err("no such device");
    assert!(matches!(gone, ProviderError::NotFound(_)), "{gone:?}");

    // A user that is not there, and a key that is not one.
    let nobody = way_in(
        "headscale",
        &product.url,
        &product.token_file(),
        "user = \"nobody\"\n",
    );
    let refused = nobody.enrol("tablet").await.expect_err("no such user");
    assert!(matches!(refused, ProviderError::NotFound(_)), "{refused:?}");
    refuses_a_wrong_credential("headscale", &product.url, options).await;
}

#[tokio::test]
async fn wg_easy() {
    let Some(product) = live::product("wg-easy") else {
        return;
    };
    let options = "username = \"admin\"\nendpoint = \"192.0.2.80:51820\"\n";
    let tunnel = way_in("wg-easy", &product.url, &product.token_file(), options);
    assert_eq!(tunnel.kind(), AccessKind::Tunnel);
    assert_eq!(tunnel.peers().await.expect("the peers"), []);
    let endpoint = tunnel.endpoint().await.expect("asked").expect("an address");
    assert_eq!(endpoint.host, "192.0.2.80");

    let enrolment = tunnel.enrol("ana-phone").await.expect("a configuration");
    assert_eq!(enrolment.format, ConfigFormat::WireguardFile);
    let id = enrolment.peer.clone().expect("its id");
    for part in ["PrivateKey = ", "[Peer]", "Endpoint = wg-easy:51820"] {
        assert!(enrolment.config.contains(part), "no {part}");
    }
    let new = peer(&tunnel, "the new device", |peer| peer.id == id).await;
    assert_eq!(new.name, "ana-phone");
    assert_eq!((new.online, new.last_seen), (Some(false), None));
    assert!(new.enabled);
    assert!(new.addresses[0].starts_with("10.8.0."), "{new:?}");

    // The file as it was given, but for the DNS server: a container has
    // nothing that sets one.
    let up = "umask 077; grep -v '^DNS' > /etc/wireguard/wg0.conf && wg-quick up wg0";
    assert!(on_the_phone(up, &enrolment.config), "the tunnel is not up");
    assert!(
        on_the_phone("ping -c 5 -W 5 10.8.0.1", ""),
        "nothing answers through the tunnel"
    );
    let online = peer(&tunnel, "the device online", |peer| {
        peer.online == Some(true)
    })
    .await;
    assert_eq!(online.id, id);
    assert!(
        online
            .last_seen
            .is_some_and(|at| time::now_unix().abs_diff(at) < 300),
        "{online:?}"
    );

    // Taken out, it is gone and its tunnel answers no more.
    tunnel.revoke(&id).await.expect("revoked");
    assert_eq!(tunnel.peers().await.expect("the peers"), []);
    assert!(
        !on_the_phone("ping -c 3 -W 2 10.8.0.1", ""),
        "a revoked device still comes in"
    );
    let gone = tunnel.revoke(&id).await.expect_err("no such device");
    assert!(matches!(gone, ProviderError::NotFound(_)), "{gone:?}");

    refuses_a_wrong_credential("wg-easy", &product.url, options).await;
}
