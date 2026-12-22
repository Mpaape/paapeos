//! Only a native player holding the local relay's private cookie may request
//! the one configured stream. Untrusted request headers are never forwarded.
use std::io::{self, Write};

pub(crate) const MAX_REQUEST: usize = 16 * 1024;

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "invalid playback relay request")
}

fn denied() -> io::Error {
    io::Error::new(
        io::ErrorKind::PermissionDenied,
        "playback relay authorization required",
    )
}

fn local_valid(local: &str) -> bool {
    local.len() == 64
        && local
            .bytes()
            .all(|byte| byte.is_ascii_digit() || matches!(byte, b'a'..=b'f'))
}

fn same_secret(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len()
        && a.iter()
            .zip(b)
            .fold(0, |difference, (a, b)| difference | (a ^ b))
            == 0
}

fn number(value: &str) -> io::Result<u64> {
    if value.is_empty() || !value.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(invalid());
    }
    value.parse().map_err(|_| invalid())
}

/// Which bytes the player asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Span {
    /// From one byte to another, or to the end.
    From(u64, Option<u64>),
    /// So many at the end.
    Last(u64),
}

fn range(value: &str) -> io::Result<Span> {
    let (first, last) = value
        .strip_prefix("bytes=")
        .and_then(|v| v.split_once('-'))
        .ok_or_else(invalid)?;
    match (first.is_empty(), last.is_empty()) {
        (true, true) => Err(invalid()),
        (true, false) => {
            let suffix = number(last)?;
            if suffix == 0 {
                return Err(invalid());
            }
            Ok(Span::Last(suffix))
        }
        (false, true) => Ok(Span::From(number(first)?, None)),
        (false, false) => {
            let (first, last) = (number(first)?, number(last)?);
            if first > last {
                return Err(invalid());
            }
            Ok(Span::From(first, Some(last)))
        }
    }
}

/// The only data from the native player's request that may leave the relay.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct RelayRequest {
    pub(crate) method: String,
    pub(crate) range: Option<Span>,
}

pub(crate) fn parse_request(bytes: &[u8], local: &str, port: u16) -> io::Result<RelayRequest> {
    if !local_valid(local) || port == 0 || bytes.len() > MAX_REQUEST {
        return Err(invalid());
    }
    let mut headers = [httparse::EMPTY_HEADER; 48];
    let mut request = httparse::Request::new(&mut headers);
    let parsed = request.parse(bytes).map_err(|_| invalid())?;
    if !matches!(parsed, httparse::Status::Complete(length) if length == bytes.len())
        || request.path != Some("/stream")
    {
        return Err(invalid());
    }
    let method = request
        .method
        .filter(|method| matches!(*method, "GET" | "HEAD"))
        .ok_or_else(invalid)?;
    let mut host = None;
    let mut authorization = None;
    let mut selected_range = None;
    let mut length = None;
    for header in request.headers {
        if header.name.eq_ignore_ascii_case("host") {
            if host.replace(header.value).is_some() {
                return Err(invalid());
            }
        } else if header.name.eq_ignore_ascii_case("cookie") {
            if authorization.replace(header.value).is_some() {
                return Err(denied());
            }
        } else if header.name.eq_ignore_ascii_case("range") {
            let value = std::str::from_utf8(header.value).map_err(|_| invalid())?;
            if selected_range.replace(range(value)?).is_some() {
                return Err(invalid());
            }
        } else if header.name.eq_ignore_ascii_case("content-length") {
            if length.replace(header.value).is_some() || header.value != b"0" {
                return Err(invalid());
            }
        } else if header.name.eq_ignore_ascii_case("transfer-encoding")
            || header.name.eq_ignore_ascii_case("expect")
        {
            return Err(invalid());
        }
    }
    let expected_host = format!("127.0.0.1:{port}");
    if host != Some(expected_host.as_bytes()) {
        return Err(invalid());
    }
    let expected_cookie = format!("relay={local}");
    if !authorization.is_some_and(|received| same_secret(received, expected_cookie.as_bytes())) {
        return Err(denied());
    }
    Ok(RelayRequest {
        method: method.to_owned(),
        range: selected_range,
    })
}

fn opaque(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 256
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
}

/// What every request for the film of a ticket begins with. The ticket goes
/// to the stream route of the signed origin, and nowhere else.
pub(crate) fn upstream(origin: &str, url: &str, cookie: &str) -> io::Result<Vec<u8>> {
    let host = origin
        .strip_prefix("https://")
        .filter(|host| {
            !host.is_empty()
                && host.bytes().all(|byte| byte.is_ascii_graphic())
                && !host.contains(['/', '?', '#', '@', '\\'])
        })
        .ok_or_else(invalid)?;
    let path = url.strip_prefix(origin).ok_or_else(invalid)?;
    if !path
        .strip_prefix("/api/v1/media/stream/")
        .is_some_and(opaque)
        || !cookie.strip_prefix("paapeos_media=").is_some_and(opaque)
    {
        return Err(invalid());
    }
    let mut bytes = Vec::new();
    write!(
        bytes,
        "GET {path} HTTP/1.1\r\nHost: {host}\r\nCookie: {cookie}\r\nAccept-Encoding: identity\r\n"
    )?;
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    const LOCAL: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    const PORT: u16 = 40477;
    fn request(method: &str, path: &str, cookie: &str, headers: &str) -> Vec<u8> {
        format!("{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{PORT}\r\nCookie: relay={cookie}\r\n{headers}\r\n").into_bytes()
    }
    #[test]
    fn forwards_only_method_range_and_the_remote_ticket() {
        let parsed = parse_request(
            &request(
                "GET",
                "/stream",
                LOCAL,
                "Range: bytes=0000-42\r\nAuthorization: Bearer fixture\r\nX-Other: ignored\r\n",
            ),
            LOCAL,
            PORT,
        )
        .unwrap();
        assert_eq!(parsed.range, Some(Span::From(0, Some(42))));
        let upstream = String::from_utf8(
            upstream(
                "https://host.example",
                "https://host.example/api/v1/media/stream/opaque123",
                "paapeos_media=opaque456",
            )
            .unwrap(),
        )
        .unwrap();
        assert_eq!(
            upstream,
            "GET /api/v1/media/stream/opaque123 HTTP/1.1\r\nHost: host.example\r\nCookie: paapeos_media=opaque456\r\nAccept-Encoding: identity\r\n"
        );
        for (text, span) in [
            ("bytes=0-", Span::From(0, None)),
            ("bytes=-512", Span::Last(512)),
            ("bytes=4-5", Span::From(4, Some(5))),
        ] {
            assert_eq!(range(text).unwrap(), span);
        }
    }
    #[test]
    fn refuses_other_authors_paths_or_request_bodies() {
        assert_eq!(
            parse_request(&request("GET", "/stream", "incorrect", ""), LOCAL, PORT)
                .unwrap_err()
                .kind(),
            io::ErrorKind::PermissionDenied
        );
        for bad_path in ["/stream?x=1", "https://host/stream", "/other"] {
            assert!(parse_request(&request("GET", bad_path, LOCAL, ""), LOCAL, PORT).is_err());
        }
        for bad_header in [
            "Host: bad\r\n",
            "Cookie: relay=bad\r\n",
            "Transfer-Encoding: chunked\r\n",
            "Content-Length: 1\r\n",
            "Range: bytes=1-0\r\n",
            "Range: bytes=0-1,2-3\r\n",
            "Range: bytes=-0\r\n",
        ] {
            assert!(
                parse_request(&request("GET", "/stream", LOCAL, bad_header), LOCAL, PORT).is_err()
            );
        }
        assert!(parse_request(&request("POST", "/stream", LOCAL, ""), LOCAL, PORT).is_err());
        assert!(parse_request(&request("GET", "/stream", LOCAL, ""), LOCAL, 1234).is_err());
    }
    #[test]
    fn never_sends_the_upstream_cookie_to_another_origin_or_route() {
        for url in [
            "https://host.example.evil/api/v1/media/stream/id",
            "https://host.example/api/v1/other",
            "https://host.example/api/v1/media/stream/../else",
            "https://host.example/api/v1/media/stream/id?token=x",
        ] {
            assert!(upstream("https://host.example", url, "paapeos_media=token").is_err());
        }
        assert!(upstream(
            "https://host.example",
            "https://host.example/api/v1/media/stream/id",
            "paapeos_media=x\r\nX-Other: y"
        )
        .is_err());
    }
}
