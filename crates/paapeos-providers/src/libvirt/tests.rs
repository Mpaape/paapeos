//! The adapter against a daemon that speaks the protocol from a socket of
//! this process: whole messages byte for byte, then what it makes of good
//! and bad answers over TCP, TLS and, on Unix, the local socket.

use super::rpc::{self, OpenArgs};
use super::*;
use libvirt_xdr::opaque::FixedOpaque16;
use libvirt_xdr::{from_bytes, to_bytes};
use std::net::SocketAddr;
use std::path::Path;
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio_rustls::rustls;

fn hex(text: &str) -> Vec<u8> {
    let digits: Vec<u8> = text.bytes().filter(u8::is_ascii_hexdigit).collect();
    digits
        .chunks(2)
        .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap())
        .collect()
}

fn adapter(endpoint: Endpoint) -> Libvirt {
    Libvirt::new(endpoint, URI, &HttpSettings::default()).unwrap()
}

/// A daemon that expects exactly these bytes, and answers with these.
async fn transcript(lines: Vec<(Vec<u8>, Vec<u8>)>) -> (SocketAddr, tokio::task::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let task = tokio::spawn(async move {
        let (mut io, _) = listener.accept().await.unwrap();
        for (number, (request, answer)) in lines.into_iter().enumerate() {
            let mut got = vec![0; request.len()];
            io.read_exact(&mut got).await.unwrap();
            assert_eq!(got, request, "request {number}");
            io.write_all(&answer).await.unwrap();
        }
        assert_eq!(io.read(&mut [0]).await.unwrap(), 0, "nothing more is asked");
    });
    (address, task)
}

/// The first two exchanges of every reading: who may come in, and the
/// connection, opened with the read-only flag.
fn opening() -> Vec<(Vec<u8>, Vec<u8>)> {
    vec![
        (
            hex("0000001c 20008086 00000001 00000042 00000000 00000001 00000000"),
            hex(
                "00000024 20008086 00000001 00000042 00000001 00000001 00000000
                 00000001 00000000",
            ),
        ),
        (
            hex(
                "00000038 20008086 00000001 00000001 00000000 00000002 00000000
                 00000001 0000000e 71656d75 3a2f2f2f 73797374 656d0000 00000001",
            ),
            hex("0000001c 20008086 00000001 00000001 00000001 00000002 00000000"),
        ),
    ]
}

#[tokio::test]
async fn the_virtual_machines_are_read_byte_for_byte() {
    let mut lines = opening();
    // `web`, running with id 3, and `db`, off.
    let web = "00000003 77656200 11111111 22223333 44445555 55555555 00000003";
    let db = "00000002 64620000 aaaaaaaa bbbbcccc ddddeeee eeeeeeee ffffffff";
    lines.push((
        hex(
            "00000024 20008086 00000001 00000111 00000000 00000003 00000000
             00000001 00000000",
        ),
        hex(&format!(
            "0000005c 20008086 00000001 00000111 00000001 00000003 00000000
             00000002 {web} {db} 00000002"
        )),
    ));
    for (serial, domain, state) in [("4", web, "1"), ("5", db, "5")] {
        lines.push((
            hex(&format!(
                "0000003c 20008086 00000001 000000d4 00000000 0000000{serial} 00000000
                 {domain} 00000000"
            )),
            hex(&format!(
                "00000024 20008086 00000001 000000d4 00000001 0000000{serial} 00000000
                 0000000{state} 00000001"
            )),
        ));
    }
    lines.push((
        hex("0000001c 20008086 00000001 00000002 00000000 00000006 00000000"),
        hex("0000001c 20008086 00000001 00000002 00000001 00000006 00000000"),
    ));
    let (address, daemon) = transcript(lines).await;
    let seen = adapter(Endpoint::Plain(address)).workloads().await.unwrap();
    daemon.await.unwrap();
    let seen: Vec<_> = seen
        .iter()
        .map(|w| {
            (
                w.scope.as_str(),
                w.name.as_str(),
                w.kind,
                w.ready,
                w.desired,
            )
        })
        .collect();
    let kind = WorkloadKind::VirtualMachine;
    assert_eq!(seen, [("_", "db", kind, 0, 0), ("_", "web", kind, 1, 1)]);
}

#[tokio::test]
async fn the_host_is_read_byte_for_byte() {
    let mut lines = opening();
    lines.push((
        hex("0000001c 20008086 00000001 0000003b 00000000 00000003 00000000"),
        hex(
            "00000028 20008086 00000001 0000003b 00000001 00000003 00000000
             00000006 766d686f 73740000",
        ),
    ));
    // The model `x86_64`: thirty-two characters of four bytes each. Then
    // 16 GiB in KiB, 8 processors, 2400 MHz, 1 node, 1 socket, 4 cores of 2.
    let model = format!(
        "00000078 00000038 00000036 0000005f 00000036 00000034 {}",
        "00000000 ".repeat(26)
    );
    lines.push((
        hex("0000001c 20008086 00000001 00000006 00000000 00000004 00000000"),
        hex(&format!(
            "000000bc 20008086 00000001 00000006 00000001 00000004 00000000
             {model} 00000000 01000000 00000008 00000960 00000001 00000001 00000004 00000002"
        )),
    ));
    lines.push((
        hex("0000001c 20008086 00000001 00000002 00000000 00000005 00000000"),
        hex("0000001c 20008086 00000001 00000002 00000001 00000005 00000000"),
    ));
    let (address, daemon) = transcript(lines).await;
    let machines = adapter(Endpoint::Plain(address)).machines().await.unwrap();
    daemon.await.unwrap();
    assert_eq!(machines.len(), 1);
    let host = &machines[0];
    assert_eq!((host.name.as_str(), host.up), ("vmhost", true));
    assert_eq!(host.instance, address.to_string());
    assert_eq!(host.memory_total_bytes, Some(16 << 30));
    assert_eq!((host.cpu_percent, host.memory_percent), (None, None));
}

/// What the daemon does wrong, at one procedure.
#[derive(Clone, Copy)]
enum Fault {
    /// Answers with an error of this number.
    Error(i32),
    /// Announces an answer of this many bytes.
    Length(u32),
    /// Answers another request.
    Serial,
    /// Answers with a body that is cut short.
    Short,
    /// Says nothing more.
    Stall,
    /// Closes the connection.
    Close,
}

/// A daemon with these virtual machines and their states.
#[derive(Clone, Default)]
struct Daemon {
    auth: Vec<i32>,
    domains: Vec<(Domain, i32)>,
    fault: Option<(Procedure, Fault)>,
    /// The procedures called, on every connection.
    calls: Arc<Mutex<Vec<u32>>>,
}

fn domain(name: &str, last: u8) -> Domain {
    let mut uuid = [0; 16];
    uuid[15] = last;
    Domain {
        name: name.to_string(),
        uuid: FixedOpaque16(uuid),
        id: i32::from(last),
    }
}

impl Daemon {
    fn failing(procedure: Procedure, fault: Fault) -> Daemon {
        Daemon {
            domains: vec![(domain("web", 1), 1), (domain("db", 2), 5)],
            fault: Some((procedure, fault)),
            ..Daemon::default()
        }
    }

    async fn converse(self, mut io: impl rpc::Io) {
        while let Ok(length) = io.read_u32().await {
            let mut rest = vec![0; length as usize - 4];
            io.read_exact(&mut rest).await.unwrap();
            let word = |at: usize| u32::from_be_bytes(rest[at..at + 4].try_into().unwrap());
            assert_eq!((word(0), word(4)), (0x2000_8086, 1), "program and version");
            assert_eq!((word(12), word(20)), (0, 0), "a call");
            let (number, serial, body) = (word(8), word(16), &rest[24..]);
            self.calls.lock().unwrap().push(number);
            let fault = self
                .fault
                .filter(|(procedure, _)| *procedure as u32 == number)
                .map(|(_, fault)| fault);
            let mut answer = self.answer(number, body);
            let mut said = serial;
            match fault {
                Some(Fault::Error(code)) => {
                    // The whole `remote_error`: the sentence names a path.
                    let error = (
                        code,
                        10,
                        Some("cannot open /etc/secret".to_string()),
                        2,
                        None::<u32>,
                        (None::<String>, None::<String>, None::<String>),
                        (0, 0, None::<u32>),
                    );
                    let body = to_bytes(&error).unwrap();
                    let bytes = rpc::message(number, 1, serial, 1, &body).unwrap();
                    io.write_all(&bytes).await.unwrap();
                    continue;
                }
                Some(Fault::Length(length)) => {
                    io.write_u32(length).await.unwrap();
                    std::future::pending::<()>().await;
                }
                Some(Fault::Serial) => said += 1,
                Some(Fault::Short) => answer.truncate(4),
                Some(Fault::Stall) => std::future::pending::<()>().await,
                Some(Fault::Close) => return,
                None => {}
            }
            let bytes = rpc::message(number, 1, said, 0, &answer).unwrap();
            io.write_all(&bytes).await.unwrap();
            io.flush().await.unwrap();
        }
    }

    fn answer(&self, number: u32, body: &[u8]) -> Vec<u8> {
        match number {
            1 => {
                let args: OpenArgs = from_bytes(body).unwrap();
                assert_eq!((args.name.as_deref(), args.flags), (Some(URI), 1));
                Vec::new()
            }
            2 => Vec::new(),
            6 => to_bytes(&NodeInfo {
                model: [0; 32],
                memory: 1024,
                cpus: 2,
                mhz: 0,
                nodes: 1,
                sockets: 1,
                cores: 2,
                threads: 1,
            })
            .unwrap(),
            59 => to_bytes(&"vmhost").unwrap(),
            66 => to_bytes(&self.auth).unwrap(),
            70 => to_bytes(&0_i32).unwrap(),
            157 => to_bytes(&12_003_004_u64).unwrap(),
            212 => {
                let asked: StateArgs = from_bytes(body).unwrap();
                let (_, state) = self
                    .domains
                    .iter()
                    .find(|(domain, _)| *domain == asked.domain)
                    .expect("a virtual machine that was listed");
                to_bytes(&StateAnswer {
                    state: *state,
                    reason: 0,
                })
                .unwrap()
            }
            273 => to_bytes(&ListAnswer {
                domains: self.domains.iter().map(|(d, _)| d.clone()).collect(),
                count: u32::try_from(self.domains.len()).unwrap(),
            })
            .unwrap(),
            other => panic!("procedure {other} was not expected"),
        }
    }

    /// Serves every connection to a port of this machine.
    async fn serve(&self) -> Libvirt {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let daemon = self.clone();
        tokio::spawn(async move {
            while let Ok((io, _)) = listener.accept().await {
                tokio::spawn(daemon.clone().converse(io));
            }
        });
        adapter(Endpoint::Plain(address))
    }
}

#[tokio::test]
async fn every_state_and_name_is_told_as_it_is() {
    let states = [
        ("none", 0, (0, 1)),
        ("running", 1, (1, 1)),
        ("blocked", 2, (1, 1)),
        ("paused", 3, (0, 1)),
        ("stopping", 4, (0, 0)),
        ("off", 5, (0, 0)),
        ("crashed", 6, (0, 1)),
        ("suspended", 7, (0, 0)),
    ];
    let mut daemon = Daemon::default();
    for (at, (name, state, _)) in (1..).zip(states) {
        daemon.domains.push((domain(name, at), state));
    }
    let host = daemon.serve().await;
    let seen = host.workloads().await.unwrap();
    assert_eq!(seen.len(), states.len());
    for (name, _, (ready, desired)) in states {
        let one = seen.iter().find(|w| w.name == name).expect(name);
        assert_eq!((one.ready, one.desired), (ready, desired), "{name}");
        assert!(one.verbs.is_empty(), "it only reads");
    }

    let nodes = host.nodes().await.unwrap();
    assert_eq!(nodes.len(), 1);
    assert_eq!((nodes[0].name.as_str(), nodes[0].ready), ("vmhost", true));
    assert_eq!(nodes[0].version, "12.3.4");
    assert!(host.exposed_apps().await.unwrap().is_empty());
    assert!(host.filesystems().await.unwrap().is_empty());

    // A name with a space, one that would leave its place, and one held
    // twice.
    let mut daemon = Daemon::default();
    for (at, name) in (1..).zip(["my box", "../x", "twin", "twin", "web"]) {
        daemon.domains.push((domain(name, at), 1));
    }
    let seen = daemon.serve().await.workloads().await.unwrap();
    let seen: Vec<&str> = seen.iter().map(|w| w.name.as_str()).collect();
    let uuid = |last: u8| format!("00000000-0000-0000-0000-0000000000{last:02x}");
    assert_eq!(seen, [&uuid(1), &uuid(2), &uuid(3), &uuid(4), "web"]);
}

#[tokio::test]
async fn it_signs_in_with_polkit_and_says_that_sasl_is_not_supported() {
    let daemon = Daemon {
        auth: vec![2],
        ..Daemon::default()
    };
    daemon.serve().await.nodes().await.unwrap();
    assert_eq!(*daemon.calls.lock().unwrap(), [66, 70, 1, 59, 157, 2]);

    let daemon = Daemon {
        auth: vec![1],
        ..Daemon::default()
    };
    let error = daemon.serve().await.nodes().await.unwrap_err();
    assert_eq!(error.kind(), "unsupported");
    assert!(error.message().contains("SASL"), "{error}");
    assert_eq!(*daemon.calls.lock().unwrap(), [66], "nothing else is asked");
}

#[tokio::test]
async fn a_bad_answer_is_an_error_and_never_an_empty_list() {
    use Fault::{Close, Error, Length, Serial, Short};
    use Procedure::{AuthPolkit, ConnectListAllDomains, ConnectOpen, DomainGetState};
    for (procedure, fault, kind) in [
        (ConnectOpen, Error(38), "unreachable"),
        (ConnectOpen, Error(45), "unauthorized"),
        (AuthPolkit, Error(94), "unauthorized"),
        (ConnectListAllDomains, Error(1), "unreachable"),
        (
            ConnectListAllDomains,
            Length(4 * 1024 * 1024 + 1),
            "invalid",
        ),
        (ConnectListAllDomains, Length(u32::MAX), "invalid"),
        (ConnectListAllDomains, Length(27), "invalid"),
        (ConnectListAllDomains, Serial, "invalid"),
        (ConnectListAllDomains, Short, "invalid"),
        (DomainGetState, Close, "unreachable"),
    ] {
        let mut daemon = Daemon::failing(procedure, fault);
        daemon.auth = vec![2];
        let error = daemon.serve().await.workloads().await.unwrap_err();
        assert_eq!(error.kind(), kind, "{procedure:?}: {error}");
        assert!(!error.message().contains("secret"), "{error}");
    }
    // One that was removed after it was listed is only left out.
    let daemon = Daemon::failing(DomainGetState, Error(42));
    assert!(daemon.serve().await.workloads().await.unwrap().is_empty());
}

#[tokio::test]
async fn a_stall_ends_with_the_time_limit() {
    let daemon = Daemon::failing(Procedure::ConnectListAllDomains, Fault::Stall);
    let mut host = daemon.serve().await;
    host.timeout = Duration::from_millis(300);
    let error = host.workloads().await.unwrap_err();
    assert_eq!(error.kind(), "timeout");

    // One that never says goodbye does not take the answer away.
    let daemon = Daemon::failing(Procedure::ConnectClose, Fault::Stall);
    assert_eq!(daemon.serve().await.workloads().await.unwrap().len(), 2);
}

/// An authority, and the files it signs, in a directory of their own.
struct Authority {
    dir: PathBuf,
    issuer: rcgen::Issuer<'static, rcgen::KeyPair>,
}

impl Authority {
    fn new(name: &str) -> Authority {
        let dir =
            std::env::temp_dir().join(format!("paapeos-libvirt-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut params = rcgen::CertificateParams::new(Vec::new()).unwrap();
        params.is_ca = rcgen::IsCa::Ca(rcgen::BasicConstraints::Unconstrained);
        let key = rcgen::KeyPair::generate().unwrap();
        let certificate = params.self_signed(&key).unwrap();
        std::fs::write(dir.join("ca.pem"), certificate.pem()).unwrap();
        Authority {
            dir,
            issuer: rcgen::Issuer::new(params, key),
        }
    }

    /// Writes `<name>.pem` and `<name>.key`.
    fn sign(&self, name: &str) {
        let params = rcgen::CertificateParams::new(vec!["127.0.0.1".to_string()]).unwrap();
        let key = rcgen::KeyPair::generate().unwrap();
        let certificate = params.signed_by(&key, &self.issuer).unwrap();
        std::fs::write(self.file(&format!("{name}.pem")), certificate.pem()).unwrap();
        std::fs::write(self.file(&format!("{name}.key")), key.serialize_pem()).unwrap();
    }

    fn file(&self, name: &str) -> PathBuf {
        self.dir.join(name)
    }

    /// A TLS server that asks for a certificate this authority signed.
    fn acceptor(&self) -> tokio_rustls::TlsAcceptor {
        use rustls_pki_types::pem::PemObject;
        use rustls_pki_types::{CertificateDer, PrivateKeyDer};
        self.sign("server");
        let read = |path: &Path| CertificateDer::from_pem_file(path).unwrap();
        let mut roots = rustls::RootCertStore::empty();
        roots.add(read(&self.file("ca.pem"))).unwrap();
        #[allow(deprecated)]
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let clients = rustls::server::WebPkiClientVerifier::builder_with_provider(
            Arc::new(roots),
            provider.clone(),
        )
        .build()
        .unwrap();
        let config = rustls::ServerConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_client_cert_verifier(clients)
            .with_single_cert(
                vec![read(&self.file("server.pem"))],
                PrivateKeyDer::from_pem_file(self.file("server.key")).unwrap(),
            )
            .unwrap();
        tokio_rustls::TlsAcceptor::from(Arc::new(config))
    }
}

impl Drop for Authority {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

#[tokio::test]
async fn over_tls_nothing_is_asked_before_the_server_accepts_the_certificate() {
    let (ours, other) = (Authority::new("ours"), Authority::new("other"));
    ours.sign("client");
    other.sign("client");
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let acceptor = ours.acceptor();
    let daemon = Daemon::default();
    let served = daemon.clone();
    // The byte the server greets with, once the certificate is accepted.
    let greeting = Arc::new(Mutex::new(1_u8));
    let greets = greeting.clone();
    tokio::spawn(async move {
        while let Ok((tcp, _)) = listener.accept().await {
            let Ok(mut tls) = acceptor.accept(tcp).await else {
                continue;
            };
            let greeting = *greets.lock().unwrap();
            let _ = tls.write_u8(greeting).await;
            let _ = tls.flush().await;
            tokio::spawn(served.clone().converse(tls));
        }
    });
    let host = |ca: &Authority, client: PathBuf, key: PathBuf| {
        Libvirt::over_tls(
            &format!("tls://127.0.0.1:{port}"),
            URI,
            Some(ca.file("ca.pem")),
            client,
            key,
            &HttpSettings::default(),
        )
        .unwrap()
    };
    let good = host(&ours, ours.file("client.pem"), ours.file("client.key"));
    let machines = good.machines().await.unwrap();
    assert_eq!(machines[0].instance, format!("127.0.0.1:{port}"));
    assert_eq!(*daemon.calls.lock().unwrap(), [66, 1, 59, 6, 2]);
    daemon.calls.lock().unwrap().clear();

    // Signed by an authority the server does not know.
    let stranger = host(&ours, other.file("client.pem"), other.file("client.key"));
    let error = stranger.machines().await.unwrap_err();
    assert_eq!(error.kind(), "unauthorized", "{error}");
    // A server whose authority paapeOS does not know.
    let impostor = host(&other, ours.file("client.pem"), ours.file("client.key"));
    let error = impostor.machines().await.unwrap_err();
    assert_eq!(error.kind(), "unreachable", "{error}");
    // Files that are missing, empty or of two pairs: never named.
    std::fs::write(ours.file("empty.pem"), "").unwrap();
    for (certificate, key) in [
        (ours.file("none.pem"), ours.file("client.key")),
        (ours.file("empty.pem"), ours.file("client.key")),
        (ours.file("client.pem"), ours.file("none.key")),
        (ours.file("client.pem"), other.file("client.key")),
    ] {
        let error = host(&ours, certificate, key).machines().await.unwrap_err();
        assert_eq!(error.kind(), "invalid", "{error}");
        assert!(!error.message().contains("paapeos-libvirt"), "{error}");
    }
    *greeting.lock().unwrap() = 0;
    assert_eq!(good.machines().await.unwrap_err().kind(), "invalid");
    assert!(daemon.calls.lock().unwrap().is_empty(), "nothing was asked");
}

#[cfg(unix)]
#[tokio::test]
async fn it_reads_the_local_socket() {
    let path = std::env::temp_dir().join(format!("paapeos-libvirt-{}.sock", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let listener = tokio::net::UnixListener::bind(&path).unwrap();
    let daemon = Daemon {
        auth: vec![0],
        domains: vec![(domain("web", 1), 1)],
        ..Daemon::default()
    };
    tokio::spawn(async move {
        while let Ok((io, _)) = listener.accept().await {
            tokio::spawn(daemon.clone().converse(io));
        }
    });
    let host = Libvirt::on_socket(path.clone(), URI, &HttpSettings::default()).unwrap();
    let machines = host.machines().await.unwrap();
    assert_eq!(machines[0].instance, path.display().to_string());
    assert_eq!(host.workloads().await.unwrap()[0].name, "web");
    std::fs::remove_file(&path).unwrap();
    assert_eq!(host.nodes().await.unwrap_err().kind(), "unreachable");
}

#[test]
fn addresses_and_connections_are_checked_before_any_is_used() {
    let tls = |url: &str, uri: &str| {
        let http = HttpSettings::default();
        Libvirt::over_tls(url, uri, None, "/c".into(), "/k".into(), &http)
            .map(|host| host.endpoint.address())
    };
    assert_eq!(tls("tls://192.0.2.30", URI).unwrap(), "192.0.2.30:16514");
    assert_eq!(
        tls("tls://vmhost.example.org:17000/", URI).unwrap(),
        "vmhost.example.org:17000"
    );
    assert_eq!(
        tls("tls://[2001:db8::1]", URI).unwrap(),
        "[2001:db8::1]:16514"
    );
    for wrong in [
        "tcp://192.0.2.30",
        "tls://",
        "tls:///system",
        "tls://user@192.0.2.30",
        "tls://192.0.2.30/system",
        "tls://192.0.2.30?no_verify=1",
        "tls://a_host b",
    ] {
        assert!(tls(wrong, URI).is_err(), "{wrong}");
    }
    for uri in ["test:///default", "qemu:///session", "xen:///system"] {
        assert!(tls("tls://192.0.2.30", uri).is_ok(), "{uri}");
    }
    for uri in [
        "",
        "qemu",
        "qemu://192.0.2.31/system",
        "qemu+tcp:///system",
        "qemu:///x?a=b",
    ] {
        assert!(tls("tls://192.0.2.30", uri).is_err(), "{uri}");
    }
}
