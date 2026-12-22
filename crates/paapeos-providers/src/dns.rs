//! A minimal DNS client: one question for the IPv4 addresses of a name, sent
//! over UDP to a specific server, and again over TCP when the UDP answer comes
//! back truncated. paapeOS compares what each configured server answers, so
//! it must not go through the system resolver.
//!
//! Each query has a random id, and only a response (QR bit set) with that id
//! is read.

use async_trait::async_trait;
use paapeos_core::config::resolver_address;
use paapeos_core::model::DnsOutcome;
use paapeos_core::ports::DnsClient;
use std::collections::hash_map::RandomState;
use std::hash::{BuildHasher, Hasher};
use std::net::{Ipv4Addr, SocketAddr};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpStream, ToSocketAddrs, UdpSocket};

const TYPE_A: u16 = 1;
const CLASS_IN: u16 = 1;
const HEADER_LEN: usize = 12;
/// The QR bit of the third header byte: set in a response.
const FLAG_RESPONSE: u8 = 0x80;
/// The TC bit of the third header byte: the answer did not fit.
const FLAG_TRUNCATED: u8 = 0x02;

/// An unpredictable query id. `RandomState` is seeded from the operating
/// system's random source, so no extra dependency is needed for 16 bits.
fn random_id() -> u16 {
    let mut hasher = RandomState::new().build_hasher();
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_nanos());
    hasher.write_u128(nanos);
    let [a, b, ..] = hasher.finish().to_le_bytes();
    u16::from_le_bytes([a, b])
}

/// Whether a response says it was cut short (TC bit).
#[must_use]
pub fn is_truncated(bytes: &[u8]) -> bool {
    bytes
        .get(2)
        .is_some_and(|flags| flags & FLAG_TRUNCATED != 0)
}

async fn over_udp(address: SocketAddr, query: &[u8]) -> std::io::Result<Vec<u8>> {
    let local = if address.is_ipv4() {
        "0.0.0.0:0"
    } else {
        "[::]:0"
    };
    let socket = UdpSocket::bind(local).await?;
    socket.connect(address).await?;
    socket.send(query).await?;
    let mut buffer = [0u8; 1500];
    let length = socket.recv(&mut buffer).await?;
    Ok(buffer[..length].to_vec())
}

/// One message and its answer over TCP, where each is preceded by its length.
pub(crate) async fn over_tcp<A: ToSocketAddrs>(
    address: A,
    query: &[u8],
) -> std::io::Result<Vec<u8>> {
    let length = u16::try_from(query.len())
        .map_err(|_| std::io::Error::new(std::io::ErrorKind::InvalidInput, "query too long"))?;
    let mut stream = TcpStream::connect(address).await?;
    let mut framed = Vec::with_capacity(query.len() + 2);
    framed.extend_from_slice(&length.to_be_bytes());
    framed.extend_from_slice(query);
    stream.write_all(&framed).await?;
    let mut prefix = [0u8; 2];
    stream.read_exact(&mut prefix).await?;
    let mut buffer = vec![0u8; usize::from(u16::from_be_bytes(prefix))];
    stream.read_exact(&mut buffer).await?;
    Ok(buffer)
}

/// A [`DnsClient`] that asks over UDP and retries over TCP when the answer
/// is truncated.
///
/// Every query uses a random id, and answers that are not responses to it
/// are rejected.
pub struct UdpDns {
    timeout: Duration,
}

impl UdpDns {
    /// A client that gives up on a lookup after `timeout`.
    pub fn new(timeout: Duration) -> UdpDns {
        UdpDns { timeout }
    }
}

#[async_trait]
impl DnsClient for UdpDns {
    async fn lookup(&self, server: &str, name: &str) -> DnsOutcome {
        let Some(address) = resolver_address(server) else {
            return DnsOutcome::Failed("invalid server address".to_string());
        };
        let id = random_id();
        let query = match encode_query(id, name) {
            Ok(query) => query,
            Err(reason) => return DnsOutcome::Failed(reason.to_string()),
        };
        let exchange = async {
            let bytes = over_udp(address, &query).await?;
            if is_truncated(&bytes) && u16_at(&bytes, 0) == Some(id) {
                return over_tcp(address, &query).await;
            }
            Ok::<Vec<u8>, std::io::Error>(bytes)
        };
        match tokio::time::timeout(self.timeout, exchange).await {
            Err(_) => DnsOutcome::Failed("timed out".to_string()),
            Ok(Err(_)) => DnsOutcome::Failed("no answer".to_string()),
            Ok(Ok(bytes)) => decode_response(id, &bytes),
        }
    }
}

/// Builds a recursive query for the A records of `name`.
///
/// # Errors
///
/// `"invalid name"` when the name is empty, longer than 253 bytes or has a
/// label that is empty, longer than 63 bytes or not ASCII.
///
/// # Examples
///
/// ```
/// use paapeos_providers::dns::encode_query;
///
/// let packet = encode_query(0x1234, "homelab.example")?;
/// assert_eq!(&packet[..2], &[0x12, 0x34]);
/// assert!(encode_query(1, "").is_err());
/// # Ok::<(), &'static str>(())
/// ```
pub fn encode_query(id: u16, name: &str) -> Result<Vec<u8>, &'static str> {
    let name = name.trim_end_matches('.');
    if name.is_empty() || name.len() > 253 {
        return Err("invalid name");
    }
    let mut packet = Vec::with_capacity(HEADER_LEN + name.len() + 6);
    packet.extend_from_slice(&id.to_be_bytes());
    packet.extend_from_slice(&[0x01, 0x00]); // recursion desired
    packet.extend_from_slice(&1u16.to_be_bytes()); // one question
    packet.extend_from_slice(&[0; 6]);
    for label in name.split('.') {
        if label.is_empty() || label.len() > 63 || !label.is_ascii() {
            return Err("invalid name");
        }
        packet.push(label.len() as u8);
        packet.extend_from_slice(label.as_bytes());
    }
    packet.push(0);
    packet.extend_from_slice(&TYPE_A.to_be_bytes());
    packet.extend_from_slice(&CLASS_IN.to_be_bytes());
    Ok(packet)
}

fn u16_at(bytes: &[u8], position: usize) -> Option<u16> {
    let pair = bytes.get(position..position + 2)?;
    Some(u16::from_be_bytes([pair[0], pair[1]]))
}

/// Returns the position just after the name that starts at `position`.
fn skip_name(bytes: &[u8], mut position: usize) -> Option<usize> {
    loop {
        let length = *bytes.get(position)?;
        if length & 0xC0 == 0xC0 {
            return Some(position + 2); // a pointer ends the name
        }
        if length == 0 {
            return Some(position + 1);
        }
        position += 1 + usize::from(length);
    }
}

/// Reads the A records out of a response to the query with this `id`.
///
/// Anything that is not a response (QR bit clear) to this id is malformed;
/// a truncated response (TC bit) is a failure, since its records are
/// incomplete.
pub fn decode_response(id: u16, bytes: &[u8]) -> DnsOutcome {
    let malformed = || DnsOutcome::Failed("malformed answer".to_string());
    if bytes.len() < HEADER_LEN || u16_at(bytes, 0) != Some(id) {
        return malformed();
    }
    if bytes[2] & FLAG_RESPONSE == 0 {
        return malformed();
    }
    if is_truncated(bytes) {
        return DnsOutcome::Failed("truncated answer".to_string());
    }
    let code = bytes[3] & 0x0F;
    if code == 3 {
        return DnsOutcome::NotFound;
    }
    if code != 0 {
        return DnsOutcome::Failed(format!("server error {code}"));
    }
    let (Some(questions), Some(answers)) = (u16_at(bytes, 4), u16_at(bytes, 6)) else {
        return malformed();
    };
    let mut position = HEADER_LEN;
    for _ in 0..questions {
        match skip_name(bytes, position) {
            Some(next) => position = next + 4,
            None => return malformed(),
        }
    }
    let mut addresses: Vec<Ipv4Addr> = Vec::new();
    for _ in 0..answers {
        let Some(after_name) = skip_name(bytes, position) else {
            return malformed();
        };
        let (Some(kind), Some(length)) = (u16_at(bytes, after_name), u16_at(bytes, after_name + 8))
        else {
            return malformed();
        };
        let data_start = after_name + 10;
        let data_end = data_start + usize::from(length);
        let Some(data) = bytes.get(data_start..data_end) else {
            return malformed();
        };
        if kind == TYPE_A && data.len() == 4 {
            addresses.push(Ipv4Addr::new(data[0], data[1], data[2], data[3]));
        }
        position = data_end;
    }
    if addresses.is_empty() {
        return DnsOutcome::NotFound;
    }
    addresses.sort_unstable();
    addresses.dedup();
    DnsOutcome::Addresses(addresses.iter().map(Ipv4Addr::to_string).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A response to `encode_query(id, name)` carrying the given records,
    /// each as (type, data), with the name compressed as real servers do.
    fn response(id: u16, name: &str, code: u8, records: &[(u16, &[u8])]) -> Vec<u8> {
        let mut packet = encode_query(id, name).unwrap();
        packet[2] = 0x81;
        packet[3] = 0x80 | code;
        packet[6..8].copy_from_slice(&(records.len() as u16).to_be_bytes());
        for (kind, data) in records {
            packet.extend_from_slice(&[0xC0, 0x0C]);
            packet.extend_from_slice(&kind.to_be_bytes());
            packet.extend_from_slice(&CLASS_IN.to_be_bytes());
            packet.extend_from_slice(&60u32.to_be_bytes());
            packet.extend_from_slice(&(data.len() as u16).to_be_bytes());
            packet.extend_from_slice(data);
        }
        packet
    }

    #[test]
    fn a_query_has_the_standard_layout() {
        let query = encode_query(0x1234, "a.example.").unwrap();
        assert_eq!(
            query,
            [
                0x12, 0x34, 0x01, 0x00, 0, 1, 0, 0, 0, 0, 0, 0, 1, b'a', 7, b'e', b'x', b'a', b'm',
                b'p', b'l', b'e', 0, 0, 1, 0, 1
            ]
        );
    }

    #[test]
    fn names_that_cannot_be_asked_are_rejected() {
        assert!(encode_query(1, "").is_err());
        assert!(encode_query(1, "a..b").is_err());
        assert!(encode_query(1, &"x".repeat(64)).is_err());
    }

    #[test]
    fn addresses_are_read_sorted_and_aliases_are_skipped() {
        let alias: &[u8] = &[1, b'b', 0];
        let bytes = response(
            7,
            "git.example.test",
            0,
            &[(5, alias), (1, &[10, 0, 0, 9][..]), (1, &[10, 0, 0, 2][..])],
        );
        assert_eq!(
            decode_response(7, &bytes),
            DnsOutcome::Addresses(vec!["10.0.0.2".to_string(), "10.0.0.9".to_string()])
        );
    }

    #[test]
    fn an_unknown_name_and_an_empty_answer_are_both_not_found() {
        let unknown = response(7, "nope.example.test", 3, &[]);
        assert_eq!(decode_response(7, &unknown), DnsOutcome::NotFound);
        let empty = response(7, "nope.example.test", 0, &[]);
        assert_eq!(decode_response(7, &empty), DnsOutcome::NotFound);
    }

    #[test]
    fn a_server_error_is_a_failure() {
        let refused = response(7, "a.example.test", 5, &[]);
        assert_eq!(
            decode_response(7, &refused),
            DnsOutcome::Failed("server error 5".to_string())
        );
    }

    #[test]
    fn answers_to_another_query_and_cut_answers_are_malformed() {
        let bytes = response(7, "a.example.test", 0, &[(1, &[10, 0, 0, 1][..])]);
        let malformed = DnsOutcome::Failed("malformed answer".to_string());
        assert_eq!(decode_response(8, &bytes), malformed);
        assert_eq!(decode_response(7, &bytes[..bytes.len() - 2]), malformed);
        assert_eq!(decode_response(7, &[0, 7]), malformed);
    }

    #[test]
    fn a_query_echoed_back_is_not_an_answer() {
        let query = encode_query(7, "a.example.test").unwrap();
        assert_eq!(
            decode_response(7, &query),
            DnsOutcome::Failed("malformed answer".to_string())
        );
    }

    #[test]
    fn a_truncated_answer_is_not_read_as_complete() {
        let mut bytes = response(7, "a.example.test", 0, &[(1, &[10, 0, 0, 1][..])]);
        assert!(!is_truncated(&bytes));
        bytes[2] |= FLAG_TRUNCATED;
        assert!(is_truncated(&bytes));
        assert_eq!(
            decode_response(7, &bytes),
            DnsOutcome::Failed("truncated answer".to_string())
        );
    }

    #[test]
    fn query_ids_are_not_sequential() {
        let ids: std::collections::HashSet<u16> = (0..64).map(|_| random_id()).collect();
        assert!(ids.len() > 32, "{} distinct ids out of 64", ids.len());
    }
}
