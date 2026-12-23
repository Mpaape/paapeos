//! A single HTTP/1.1 exchange with the server's API. No redirects, proxies,
//! retries or connection reuse ([`crate::film`] has its own). Only the formats
//! used by the TV's API client are accepted.

use std::io::{self, BufRead, BufReader, Read, Write};

const MAX_BODY: usize = 4 * 1024 * 1024;
pub(super) const MAX_HEAD: usize = 32 * 1024;

pub(super) fn bad(msg: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg)
}

/// Whether the worker sends this: reading and writing under the API and, to
/// sign the television out, the end of one session. Nothing else is deleted.
fn allowed(method: &str, path: &str) -> bool {
    match method {
        "GET" | "POST" => true,
        "DELETE" => path.strip_prefix("/api/v1/sessions/").is_some_and(|id| {
            !id.is_empty()
                && id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        }),
        _ => false,
    }
}

/// The origin, the host and the port `url` names, for a package made for no
/// server: `https`, a name or an address, and nothing that could hide another.
pub(super) fn server_of(url: &str) -> io::Result<(String, String, u16)> {
    let refused = || bad("not the address of a server");
    let rest = url.strip_prefix("https://").ok_or_else(refused)?;
    let authority = rest.split('/').next().unwrap_or_default();
    let (host, port) = match authority.strip_prefix('[') {
        Some(rest) => {
            let (host, after) = rest.split_once(']').ok_or_else(refused)?;
            let port = match after {
                "" => None,
                after => Some(after.strip_prefix(':').ok_or_else(refused)?),
            };
            (host, port)
        }
        None => match authority.split_once(':') {
            Some((host, port)) => (host, Some(port)),
            None => (authority, None),
        },
    };
    let six = authority.starts_with('[');
    let plain = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_');
    if host.is_empty() || !host.bytes().all(|b| plain(b) || (six && b == b':')) {
        return Err(refused());
    }
    let port = match port {
        None => 443,
        Some(port) => port
            .parse()
            .ok()
            .filter(|port| *port > 0)
            .ok_or_else(refused)?,
    };
    Ok((format!("https://{authority}"), host.to_owned(), port))
}

pub(super) fn request(
    origin: &str,
    url: &str,
    method: &str,
    token: Option<&str>,
    body: Option<&str>,
    content_type: Option<&str>,
    language: Option<&str>,
) -> io::Result<Vec<u8>> {
    let host = origin
        .strip_prefix("https://")
        .ok_or_else(|| bad("HTTPS required"))?;
    let path = url
        .strip_prefix(origin)
        .ok_or_else(|| bad("wrong origin"))?;
    // Whether a server is there, before anything is known of it.
    let alive = method == "GET" && path == "/healthz";
    if !(alive || path.starts_with("/api/"))
        || !path.bytes().all(|b| b.is_ascii_graphic())
        || path.contains(['#', '\\'])
        || !allowed(method, path)
    {
        return Err(bad("invalid API request"));
    }
    let mut bytes = Vec::new();
    write!(bytes,"{method} {path} HTTP/1.1\r\nHost: {host}\r\nAccept: application/json\r\nConnection: close\r\n")?;
    if let Some(language) = language {
        // The three the television speaks, and nothing else.
        if !matches!(language, "en" | "es" | "pt") {
            return Err(bad("unexpected language"));
        }
        write!(bytes, "Accept-Language: {language}\r\n")?;
    }
    if let Some(token) = token {
        if !token.bytes().all(|b| b.is_ascii_graphic()) {
            return Err(bad("invalid device credential"));
        }
        write!(bytes, "Authorization: Bearer {token}\r\n")?;
    }
    if let Some(body) = body {
        let kind = content_type.unwrap_or("application/json");
        if !matches!(
            kind,
            "application/json" | "application/x-www-form-urlencoded"
        ) {
            return Err(bad("unexpected content type"));
        }
        write!(
            bytes,
            "Content-Type: {kind}\r\nContent-Length: {}\r\n",
            body.len()
        )?;
    }
    write!(bytes, "\r\n{}", body.unwrap_or_default())?;
    Ok(bytes)
}

fn line(reader: &mut impl BufRead, buf: &mut Vec<u8>, limit: usize) -> io::Result<()> {
    let n = reader
        .take((limit - buf.len()) as u64)
        .read_until(b'\n', buf)?;
    if n < 2 || !buf.ends_with(b"\r\n") {
        return Err(bad("invalid or oversized HTTP line"));
    }
    Ok(())
}

fn chunked(reader: &mut impl BufRead) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    let mut buf = Vec::new();
    loop {
        buf.clear();
        line(reader, &mut buf, 1024)?;
        let Ok(httparse::Status::Complete((_, len))) = httparse::parse_chunk_size(&buf) else {
            return Err(bad("invalid chunk size"));
        };
        if len > (MAX_BODY - bytes.len()) as u64 {
            return Err(bad("response too large"));
        }
        let offset = bytes.len();
        bytes.resize(offset + len as usize, 0);
        reader.read_exact(&mut bytes[offset..])?;
        let mut end = [0; 2];
        reader.read_exact(&mut end)?;
        if end != *b"\r\n" {
            return Err(bad("missing chunk delimiter or unexpected trailers"));
        }
        if len == 0 {
            return Ok(bytes);
        }
    }
}

pub(super) fn read_head(mut reader: impl BufRead, limit: usize) -> io::Result<Vec<u8>> {
    let mut head = Vec::new();
    while !head.ends_with(b"\r\n\r\n") {
        line(&mut reader, &mut head, limit)?;
    }
    Ok(head)
}

pub(super) fn response(stream: impl Read) -> io::Result<(u16, String)> {
    let mut reader = BufReader::new(stream);
    let head = read_head(&mut reader, MAX_HEAD)?;
    let mut headers = [httparse::EMPTY_HEADER; 64];
    let mut response = httparse::Response::new(&mut headers);
    if !matches!(response.parse(&head), Ok(httparse::Status::Complete(_))) {
        return Err(bad("invalid HTTP response"));
    }
    let status = response.code.ok_or_else(|| bad("missing HTTP status"))?;
    let mut size = None;
    let mut chunks = false;
    for h in response.headers {
        if h.name.eq_ignore_ascii_case("content-length") {
            if size.is_some() || chunks {
                return Err(bad("ambiguous response length"));
            }
            size = Some(
                std::str::from_utf8(h.value)
                    .ok()
                    .and_then(|s| s.parse::<usize>().ok())
                    .filter(|&n| n <= MAX_BODY)
                    .ok_or_else(|| bad("invalid response length"))?,
            );
        } else if h.name.eq_ignore_ascii_case("transfer-encoding") {
            if size.is_some() || chunks || !h.value.eq_ignore_ascii_case(b"chunked") {
                return Err(bad("unsupported transfer encoding"));
            }
            chunks = true;
        }
    }
    let bytes = if chunks {
        chunked(&mut reader)?
    } else if let Some(size) = size {
        let mut bytes = vec![0; size];
        reader.read_exact(&mut bytes)?;
        bytes
    } else {
        // Without a length, require an authenticated TLS end of stream.
        let mut bytes = Vec::new();
        reader.take(MAX_BODY as u64 + 1).read_to_end(&mut bytes)?;
        if bytes.len() > MAX_BODY {
            return Err(bad("response too large"));
        }
        bytes
    };
    Ok((
        status,
        String::from_utf8(bytes).map_err(|_| bad("invalid UTF-8"))?,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    const ORIGIN: &str = "https://example.org";

    #[test]
    fn only_the_signed_origin_receives_the_device_credential() {
        for url in [
            "https://example.org.attacker.example/api/v1",
            "https://example.org@other.example/api/",
            "https://example.org/api/\r\nInjected: yes",
            "http://example.org/api/",
        ] {
            assert!(request(ORIGIN, url, "GET", Some("token"), None, None, None).is_err());
        }
        let url = "https://example.org/api/v1/device/code";
        assert!(request(ORIGIN, url, "POST", Some("bad\nvalue"), None, None, None).is_err());
        let req = request(
            ORIGIN,
            url,
            "POST",
            Some("token"),
            Some("q=é"),
            Some("application/x-www-form-urlencoded"),
            None,
        )
        .unwrap();
        let req = String::from_utf8(req).unwrap();
        assert!(req.contains("Authorization: Bearer token\r\n"));
        assert!(req.ends_with(
            "Content-Type: application/x-www-form-urlencoded\r\nContent-Length: 4\r\n\r\nq=é"
        ));
    }

    #[test]
    fn a_package_for_no_server_connects_to_the_one_the_page_names() {
        for (url, origin, host, port) in [
            (
                "https://tv.example.org/api/v1/whoami",
                "https://tv.example.org",
                "tv.example.org",
                443,
            ),
            (
                "https://tv.example.org:8443/healthz",
                "https://tv.example.org:8443",
                "tv.example.org",
                8443,
            ),
            (
                "https://[2001:db8::1]:8443/healthz",
                "https://[2001:db8::1]:8443",
                "2001:db8::1",
                8443,
            ),
        ] {
            let named = (origin.to_owned(), host.to_owned(), port);
            assert_eq!(server_of(url).unwrap(), named);
            let sent = request(origin, url, "GET", None, None, None, None);
            assert!(sent.is_ok(), "{url}");
        }
        for url in [
            "http://tv.example.org/healthz",
            "https:///healthz",
            "https://ana@tv.example.org/healthz",
            "https://tv.example.org:0/healthz",
            "https://tv.example.org:https/healthz",
            "https://tv.example.org:1:2/healthz",
            "https://[2001:db8::1/healthz",
            "https://[2001:db8::1]x/healthz",
            "https://tv.example.org\\other/healthz",
            "https://tv.example.org?x",
        ] {
            assert!(server_of(url).is_err(), "{url}");
        }
    }

    #[test]
    fn outside_the_api_only_whether_the_server_is_there_is_asked() {
        let ask = |method, path: &str| {
            let url = format!("{ORIGIN}{path}");
            request(ORIGIN, &url, method, None, None, None, None)
        };
        assert!(ask("GET", "/healthz").is_ok());
        for (method, path) in [
            ("POST", "/healthz"),
            ("GET", "/healthz/more"),
            ("GET", "/healthz?x"),
            ("GET", "/"),
            ("GET", "/login"),
        ] {
            assert!(ask(method, path).is_err(), "{method} {path}");
        }
    }

    #[test]
    fn the_television_says_its_language_and_no_other_header() {
        let url = "https://example.org/api/v1/ui/home";
        let ask = |language| request(ORIGIN, url, "GET", None, None, None, language);
        for language in ["en", "es", "pt"] {
            let sent = String::from_utf8(ask(Some(language)).unwrap()).unwrap();
            assert!(sent.contains(&format!("\r\nAccept-Language: {language}\r\n")));
        }
        let silent = String::from_utf8(ask(None).unwrap()).unwrap();
        assert!(!silent.contains("Accept-Language"));
        for language in ["", "fr", "pt-BR", "pt\r\nInjected: yes"] {
            assert!(ask(Some(language)).is_err(), "{language:?}");
        }
    }

    #[test]
    fn one_session_is_all_that_can_be_deleted() {
        let ask = |method, path: &str| {
            let url = format!("{ORIGIN}{path}");
            request(ORIGIN, &url, method, Some("token"), None, None, None)
        };
        let sent = String::from_utf8(ask("DELETE", "/api/v1/sessions/4f1c").unwrap()).unwrap();
        assert!(sent.starts_with("DELETE /api/v1/sessions/4f1c HTTP/1.1\r\n"));
        for path in [
            "/api/v1/sessions",
            "/api/v1/sessions/",
            "/api/v1/sessions/4f1c/more",
            "/api/v1/sessions/..",
            "/api/v1/sessions/4f1c?all=1",
            "/api/v1/sessions/%2e%2e",
            "/api/v1/credentials/4f1c",
        ] {
            assert!(ask("DELETE", path).is_err(), "{path}");
        }
        assert!(ask("PUT", "/api/v1/sessions/4f1c").is_err());
    }

    #[test]
    fn fixed_and_chunked_answers_keep_status_and_refuse_truncation() {
        let fixed = b"HTTP/1.1 401 Unauthorized\r\nContent-Length: 2\r\n\r\n{}";
        assert_eq!(response(&fixed[..]).unwrap(), (401, "{}".into()));
        let chunks =
            b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n1\r\n{\r\n1\r\n}\r\n0\r\n\r\n";
        assert_eq!(response(&chunks[..]).unwrap(), (200, "{}".into()));
        assert!(response(&fixed[..fixed.len() - 1]).is_err());
        assert!(response(&chunks[..chunks.len() - 1]).is_err());
        for headers in [
            "Content-Length: 5000000",
            "Content-Length: 20\r\nTransfer-Encoding: chunked",
            "Transfer-Encoding: gzip",
            "Content-Length: 1\r\nContent-Length: 2",
        ] {
            assert!(response(format!("HTTP/1.1 200 OK\r\n{headers}\r\n\r\nx").as_bytes()).is_err());
        }
    }
}
