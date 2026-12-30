//! What devices announce of themselves, asked once over the DNS of the local
//! network (`mDNS`): their names and the kinds of their services. What else
//! they say (serial numbers, keys, states) is not read.

use paapeos_core::detect::report::{Announced, Kind, Seat};
use simple_dns::rdata::RData;
use simple_dns::{Name, Packet, Question, CLASS, TYPE};
use socket2::{Domain, Protocol, SockAddr, Socket, Type};
use std::collections::{BTreeMap, BTreeSet};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, SocketAddrV4, UdpSocket};
use std::time::{Duration, Instant};

/// Where every device of the network listens.
const EVERYONE: SocketAddrV4 = SocketAddrV4::new(Ipv4Addr::new(224, 0, 0, 251), 5353);
/// The question for the kinds of services there are.
const SERVICES: &str = "_services._dns-sd._udp.local";
/// The most kinds of services that are asked about.
const ASKED_MAX: usize = 40;
/// How long answers are awaited.
const WAIT: Duration = Duration::from_secs(5);
/// The longest name kept, in bytes.
const NAME_MAX: usize = 64;

/// What each kind of service says of the device that offers it, the most
/// telling first, and whether its name is the one a person gave the device.
const TELLS: [(&str, Kind, bool); 24] = [
    ("_ipp", Kind::Printer, true),
    ("_ipps", Kind::Printer, true),
    ("_printer", Kind::Printer, true),
    ("_pdl-datastream", Kind::Printer, true),
    ("_scanner", Kind::Printer, true),
    ("_uscan", Kind::Printer, true),
    ("_uscans", Kind::Printer, true),
    ("_androidtvremote2", Kind::Media, true),
    ("_airplay", Kind::Media, true),
    ("_googlecast", Kind::Media, false),
    ("_raop", Kind::Media, false),
    ("_amzn-wplay", Kind::Media, false),
    ("_spotify-connect", Kind::Media, false),
    ("_roku-rcp", Kind::Media, false),
    ("_nintendo-switch", Kind::Console, false),
    ("_companion-link", Kind::Phone, false),
    ("_apple-mobdev2", Kind::Phone, false),
    ("_adisk", Kind::Storage, false),
    ("_smb", Kind::Storage, true),
    ("_nfs", Kind::Storage, true),
    ("_afpovertcp", Kind::Storage, true),
    ("_sftp-ssh", Kind::Storage, true),
    ("_workstation", Kind::Computer, false),
    ("_rfb", Kind::Computer, true),
];

/// What the first letters of a host name say of the device.
const HOSTS: [(&str, Kind); 5] = [
    ("android", Kind::Phone),
    ("iphone", Kind::Phone),
    ("ipad", Kind::Phone),
    ("galaxy", Kind::Phone),
    ("playstation", Kind::Console),
];

/// What one device said, as it comes.
#[derive(Default)]
struct Heard {
    services: BTreeSet<String>,
    /// The name under a service that people name, and the place of that
    /// service in the list.
    named: Option<(usize, String)>,
    host: Option<String>,
}

impl Heard {
    fn read(self) -> Announced {
        let host = self.host.as_deref().unwrap_or_default().to_lowercase();
        let by_host = HOSTS.iter().find(|(start, _)| host.starts_with(start));
        let mut kinds: Vec<Kind> = by_host.map(|(_, kind)| *kind).into_iter().collect();
        for (service, kind, _) in TELLS {
            if self.services.contains(service) && !kinds.contains(&kind) {
                kinds.push(kind);
            }
        }
        Announced {
            name: self.named.map(|(_, name)| name).or(self.host),
            kinds,
        }
    }
}

/// `text` as a name to show: short and without control characters.
fn name(text: &str) -> Option<String> {
    let clean: String = text.chars().filter(|one| !one.is_control()).collect();
    let clean = clean.trim();
    (!clean.is_empty() && clean.len() <= NAME_MAX).then(|| clean.to_string())
}

/// The labels of a name, the first one first.
fn labels(name: &Name<'_>) -> Vec<String> {
    let bytes = name.as_bytes();
    bytes
        .map(|label| String::from_utf8_lossy(label).into_owned())
        .collect()
}

/// Reads one answer of `from` into `heard`; answers the kinds of services it
/// names, to ask about next.
fn read(packet: &[u8], heard: &mut Heard) -> Vec<String> {
    let Ok(packet) = Packet::parse(packet) else {
        return Vec::new();
    };
    let mut more = Vec::new();
    for record in packet.answers.iter().chain(&packet.additional_records) {
        let of = labels(&record.name);
        match &record.rdata {
            RData::PTR(to) if of.first().is_some_and(|one| one == "_services") => {
                let to = labels(&to.0);
                // Only of this network, as `_ipp._tcp.local`.
                if to.len() == 3 && to[2].eq_ignore_ascii_case("local") {
                    heard.services.insert(to[0].to_lowercase());
                    more.push(to.join("."));
                }
            }
            RData::PTR(to) => {
                let Some(service) = of.first().map(|one| one.to_lowercase()) else {
                    continue;
                };
                let place = TELLS
                    .iter()
                    .position(|(one, _, own)| *own && *one == service);
                heard.services.insert(service);
                let called = labels(&to.0);
                let called = called.first().and_then(|one| name(one));
                if let (Some(place), Some(called)) = (place, called) {
                    if heard.named.as_ref().is_none_or(|(known, _)| place < *known) {
                        heard.named = Some((place, called));
                    }
                }
            }
            RData::A(_) => heard.host = of.first().and_then(|one| name(one)).or(heard.host.take()),
            _ => {}
        }
    }
    more
}

fn ask(socket: &UdpSocket, service: &str) -> Option<()> {
    let mut query = Packet::new_query(0);
    query.questions.push(Question::new(
        Name::new(service).ok()?,
        TYPE::PTR.into(),
        CLASS::IN.into(),
        true,
    ));
    let bytes = query.build_bytes_vec().ok()?;
    socket.send_to(&bytes, EVERYONE).ok()?;
    Some(())
}

fn open(seat: &Seat) -> std::io::Result<UdpSocket> {
    let socket = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP))?;
    socket.bind(&SockAddr::from(SocketAddrV4::new(seat.address, 0)))?;
    socket.set_multicast_if_v4(&seat.address)?;
    socket.set_multicast_ttl_v4(1)?;
    Ok(socket.into())
}

/// What the devices on the network of `seat` announce, by address. Waits a
/// few seconds for them.
pub(crate) fn announced(seat: &Seat) -> Vec<(Ipv4Addr, Announced)> {
    let Ok(socket) = open(seat) else {
        return Vec::new();
    };
    let mut heard: BTreeMap<Ipv4Addr, Heard> = BTreeMap::new();
    let mut asked = BTreeSet::from([SERVICES.to_string()]);
    let until = Instant::now() + WAIT;
    if ask(&socket, SERVICES).is_none() {
        return Vec::new();
    }
    let mut room = vec![0; 9000];
    loop {
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() || socket.set_read_timeout(Some(left)).is_err() {
            break;
        }
        // Windows tells of a port nobody listens on here: not an end.
        let Ok((length, from)) = socket.recv_from(&mut room) else {
            continue;
        };
        let SocketAddr::V4(from) = from else {
            continue;
        };
        if !seat.reaches(*from.ip()) || IpAddr::V4(*from.ip()) == IpAddr::V4(seat.address) {
            continue;
        }
        let more = read(&room[..length], heard.entry(*from.ip()).or_default());
        for service in more {
            if asked.len() < ASKED_MAX && asked.insert(service.clone()) {
                let _ = ask(&socket, &service);
            }
        }
    }
    let read = heard.into_iter().map(|(from, heard)| (from, heard.read()));
    read.filter(|(_, one)| *one != Announced::default())
        .take(128)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use simple_dns::rdata::{A, PTR, SRV};
    use simple_dns::ResourceRecord;

    fn answer(records: Vec<(&str, RData<'_>)>) -> Heard {
        let mut packet = Packet::new_reply(0);
        for (of, rdata) in records {
            let of = Name::new_unchecked(of);
            packet
                .answers
                .push(ResourceRecord::new(of, CLASS::IN, 120, rdata));
        }
        let mut heard = Heard::default();
        read(&packet.build_bytes_vec().unwrap(), &mut heard);
        heard
    }

    fn to(name: &str) -> RData<'_> {
        RData::PTR(PTR(Name::new_unchecked(name)))
    }

    #[test]
    fn a_printer_says_what_it_is_and_what_people_call_it() {
        let heard = answer(vec![
            (SERVICES, to("_http._tcp.local")),
            (SERVICES, to("_ipp._tcp.local")),
            ("_ipp._tcp.local", to("Upstairs._ipp._tcp.local")),
            ("prn01.local", RData::A(A { address: 0 })),
            (
                "Upstairs._ipp._tcp.local",
                RData::SRV(SRV {
                    priority: 0,
                    weight: 0,
                    port: 631,
                    target: Name::new_unchecked("prn01.local"),
                }),
            ),
        ]);
        let read = heard.read();
        assert_eq!(read.name.as_deref(), Some("Upstairs"));
        assert_eq!(read.kinds, [Kind::Printer]);
    }

    #[test]
    fn a_name_no_person_gave_is_not_the_name() {
        let heard = answer(vec![
            (
                "_googlecast._tcp.local",
                to("cast-0011223344._googlecast._tcp.local"),
            ),
            ("television.local", RData::A(A { address: 0 })),
        ]);
        let read = heard.read();
        assert_eq!(read.name.as_deref(), Some("television"));
        assert_eq!(read.kinds, [Kind::Media]);
        let phone = answer(vec![("Android_7.local", RData::A(A { address: 0 }))]);
        assert_eq!(phone.read().kinds, [Kind::Phone]);
    }

    #[test]
    fn what_is_no_answer_says_nothing() {
        let mut heard = Heard::default();
        assert!(read(b"not a packet", &mut heard).is_empty());
        assert_eq!(heard.read(), Announced::default());
        assert_eq!(name("\u{7}"), None);
        assert_eq!(name(&"x".repeat(NAME_MAX + 1)), None);
    }
}
