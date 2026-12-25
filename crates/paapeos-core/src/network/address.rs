//! Checks on the names and addresses the network actions take, pure
//! functions so every front end and every adapter agree.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

/// The longest name accepted.
const NAME_MAX: usize = 253;

/// Whether `name` is a plain DNS name: letters, digits, `-` and `_` in
/// labels of 1 to 63 characters, separated by dots, at most 253 characters,
/// with no wildcard, no rule syntax and no trailing dot.
///
/// A name goes into a product's filter rule or a URL path, so anything else
/// (`||`, `^`, `/`, `*`, spaces) is refused here.
///
/// # Examples
///
/// ```
/// use paapeos_core::network::address::valid_name;
///
/// assert!(valid_name("ads.example.org"));
/// assert!(valid_name("nas"));
/// assert!(!valid_name("*.example.org"));
/// assert!(!valid_name("||example.org^"));
/// assert!(!valid_name("a..b"));
/// ```
#[must_use]
pub fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= NAME_MAX
        && name.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        })
}

/// `name` in the form actions use: trimmed, lowercase, without a trailing
/// dot. Check it with [`valid_name`] afterwards.
#[must_use]
pub fn normal_name(name: &str) -> String {
    name.trim().trim_end_matches('.').to_ascii_lowercase()
}

/// Where an address can be reached from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reach {
    /// From anywhere on the internet.
    Public,
    /// Only from a private network (RFC 1918, unique local, link local).
    Private,
    /// Behind carrier-grade NAT (100.64.0.0/10): not reachable from outside.
    SharedNat,
    /// Only from the machine itself.
    Loopback,
    /// A documentation or reserved range: not a real address.
    Reserved,
}

/// Where `address` can be reached from.
///
/// # Examples
///
/// ```
/// use paapeos_core::network::address::{reach, Reach};
///
/// assert_eq!(reach("192.168.77.2".parse().unwrap()), Reach::Private);
/// assert_eq!(reach("100.70.0.1".parse().unwrap()), Reach::SharedNat);
/// assert_eq!(reach("192.0.2.7".parse().unwrap()), Reach::Reserved);
/// assert_eq!(reach("9.9.9.9".parse().unwrap()), Reach::Public);
/// ```
#[must_use]
pub fn reach(address: IpAddr) -> Reach {
    match address {
        IpAddr::V4(v4) => reach_v4(v4),
        IpAddr::V6(v6) => match v6.to_ipv4_mapped() {
            Some(v4) => reach_v4(v4),
            None => reach_v6(v6),
        },
    }
}

fn reach_v4(v4: Ipv4Addr) -> Reach {
    let [a, b, c, _] = v4.octets();
    if v4.is_loopback() {
        Reach::Loopback
    } else if v4.is_private() || v4.is_link_local() {
        Reach::Private
    } else if a == 100 && (64..128).contains(&b) {
        Reach::SharedNat
    } else if v4.is_unspecified()
        || v4.is_broadcast()
        || v4.is_multicast()
        || a == 0
        || a >= 240
        || (a == 192 && b == 0 && c == 2)
        || (a == 198 && b == 51 && c == 100)
        || (a == 203 && b == 0 && c == 113)
        || (a == 198 && (18..20).contains(&b))
    {
        Reach::Reserved
    } else {
        Reach::Public
    }
}

fn reach_v6(v6: Ipv6Addr) -> Reach {
    let first = v6.segments()[0];
    if v6.is_loopback() {
        Reach::Loopback
    } else if v6.is_unspecified()
        || v6.is_multicast()
        || first == 0x2001 && v6.segments()[1] == 0x0db8
    {
        Reach::Reserved
    } else if first & 0xfe00 == 0xfc00 || first & 0xffc0 == 0xfe80 {
        Reach::Private
    } else {
        Reach::Public
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rule_syntax_and_paths_are_not_names() {
        for bad in [
            "",
            "@@||a.example^",
            "a/b",
            "a b",
            "-a.example",
            "a.example.",
            "a%20b",
            &"a".repeat(64),
        ] {
            assert!(!valid_name(bad), "{bad:?}");
        }
        assert_eq!(normal_name(" Ads.Example.ORG. "), "ads.example.org");
    }

    #[test]
    fn addresses_are_placed() {
        let at = |text: &str| reach(text.parse().unwrap());
        assert_eq!(at("10.1.2.3"), Reach::Private);
        assert_eq!(at("127.0.0.1"), Reach::Loopback);
        assert_eq!(at("fd00::1"), Reach::Private);
        assert_eq!(at("2001:db8::1"), Reach::Reserved);
        assert_eq!(at("2a01:4f8::1"), Reach::Public);
        assert_eq!(at("::ffff:192.168.0.1"), Reach::Private);
        assert_eq!(at("203.0.113.9"), Reach::Reserved);
    }
}
