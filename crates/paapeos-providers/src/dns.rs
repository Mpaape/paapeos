//! A minimal DNS client: one question for the IPv4 addresses of a name, sent
//! over UDP to a specific server. paapeOS compares what each configured server
//! answers, so it must not go through the system resolver.

use async_trait::async_trait;
use paapeos_core::config::resolver_address;
use paapeos_core::model::DnsOutcome;
use paapeos_core::ports::DnsClient;
use std::net::Ipv4Addr;
use std::sync::atomic::{AtomicU16, Ordering};
use std::time::Duration;
use tokio::net::UdpSocket;

const TYPE_A: u16 = 1;
const CLASS_IN: u16 = 1;
const HEADER_LEN: usize = 12;

static NEXT_ID: AtomicU16 = AtomicU16::new(0x5041);

pub struct UdpDns {
    timeout: Duration,
}

impl UdpDns {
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
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let query = match encode_query(id, name) {
            Ok(query) => query,
            Err(reason) => return DnsOutcome::Failed(reason.to_string()),
        };
        let local = if address.is_ipv4() {
            "0.0.0.0:0"
        } else {
            "[::]:0"
        };
        let exchange = async {
            let socket = UdpSocket::bind(local).await?;
            socket.connect(address).await?;
            socket.send(&query).await?;
            let mut buffer = [0u8; 1500];
            let length = socket.recv(&mut buffer).await?;
            Ok::<Vec<u8>, std::io::Error>(buffer[..length].to_vec())
        };
        match tokio::time::timeout(self.timeout, exchange).await {
            Err(_) => DnsOutcome::Failed("timed out".to_string()),
            Ok(Err(_)) => DnsOutcome::Failed("no answer".to_string()),
            Ok(Ok(bytes)) => decode_response(id, &bytes),
        }
    }
}

/// Builds a recursive query for the A records of `name`.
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
pub fn decode_response(id: u16, bytes: &[u8]) -> DnsOutcome {
    let malformed = || DnsOutcome::Failed("malformed answer".to_string());
    if bytes.len() < HEADER_LEN || u16_at(bytes, 0) != Some(id) {
        return malformed();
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
}
