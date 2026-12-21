//! A single HTTP/1.1 exchange. No redirects, proxies, retries or connection
//! reuse. Only the formats used by the TV's API client are accepted.

use std::io::{self, BufRead, BufReader, Read, Write};

const MAX_BODY: usize = 4 * 1024 * 1024;
const MAX_HEAD: usize = 32 * 1024;

fn bad(msg: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg)
}

pub(super) fn request(
    origin: &str,
    url: &str,
    method: &str,
    token: Option<&str>,
    body: Option<&str>,
    content_type: Option<&str>,
) -> io::Result<Vec<u8>> {
    let host = origin
        .strip_prefix("https://")
        .ok_or_else(|| bad("HTTPS required"))?;
    let path = url
        .strip_prefix(origin)
        .ok_or_else(|| bad("wrong origin"))?;
    if !path.starts_with("/api/")
        || !path.bytes().all(|b| b.is_ascii_graphic())
        || path.contains(['#', '\\'])
        || !matches!(method, "GET" | "POST")
    {
        return Err(bad("invalid API request"));
    }
    let mut bytes = Vec::new();
    write!(bytes,"{method} {path} HTTP/1.1\r\nHost: {host}\r\nAccept: application/json\r\nConnection: close\r\n")?;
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

// Forward only media headers. Never pass through a redirect or a Set-Cookie
// from the remote server to the native player on the loopback origin.
pub(super) fn stream(input: impl Read, mut output: impl Write, head_only: bool) -> io::Result<()> {
    let mut reader = BufReader::new(input);
    let head = read_head(&mut reader, MAX_HEAD)?;
    let mut headers = [httparse::EMPTY_HEADER; 64];
    let mut answer = httparse::Response::new(&mut headers);
    if !matches!(answer.parse(&head), Ok(httparse::Status::Complete(_))) {
        return Err(bad("invalid media response"));
    }
    let status = match answer.code {
        Some(200) => "200 OK",
        Some(206) => "206 Partial Content",
        Some(416) => "416 Range Not Satisfiable",
        Some(401 | 403) => "403 Forbidden",
        _ => return Err(bad("unexpected media status")),
    };
    let mut length = None;
    let mut reply = Vec::new();
    write!(
        reply,
        "HTTP/1.1 {status}\r\nConnection: close\r\nCache-Control: no-store\r\n"
    )?;
    for field in answer.headers {
        match field.name.to_ascii_lowercase().as_str() {
            "content-type" | "content-range" | "accept-ranges" => {
                write!(reply, "{}: ", field.name)?;
                reply.extend_from_slice(field.value);
                reply.extend_from_slice(b"\r\n");
            }
            "content-length" if length.is_none() => {
                length = Some(
                    std::str::from_utf8(field.value)
                        .ok()
                        .and_then(|s| s.parse::<u64>().ok())
                        .ok_or_else(|| bad("bad media length"))?,
                );
            }
            "content-length" | "transfer-encoding" | "content-encoding" => {
                return Err(bad("ambiguous media framing"));
            }
            _ => {}
        }
    }
    let length = length.ok_or_else(|| bad("missing media length"))?;
    write!(reply, "Content-Length: {length}\r\n\r\n")?;
    output.write_all(&reply)?;
    if !head_only && io::copy(&mut reader.take(length), &mut output)? != length {
        return Err(bad("truncated media"));
    }
    Ok(())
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
            assert!(request(ORIGIN, url, "GET", Some("token"), None, None).is_err());
        }
        let url = "https://example.org/api/v1/device/code";
        assert!(request(ORIGIN, url, "POST", Some("bad\nvalue"), None, None).is_err());
        let req = request(
            ORIGIN,
            url,
            "POST",
            Some("token"),
            Some("q=é"),
            Some("application/x-www-form-urlencoded"),
        )
        .unwrap();
        let req = String::from_utf8(req).unwrap();
        assert!(req.contains("Authorization: Bearer token\r\n"));
        assert!(req.ends_with(
            "Content-Type: application/x-www-form-urlencoded\r\nContent-Length: 4\r\n\r\nq=é"
        ));
    }

    #[test]
    fn relay_limits_the_body_and_keeps_upstream_credentials_private() {
        let reply = b"HTTP/1.1 206 Partial Content\r\nSet-Cookie: private=1\r\nContent-Length: 3\r\nContent-Range: bytes 1-3/4\r\n\r\nabc";
        let mut out = Vec::new();
        stream(&reply[..], &mut out, false).unwrap();
        let text = String::from_utf8(out).unwrap();
        assert!(text.contains("Content-Range: bytes 1-3/4"));
        assert!(!text.contains("private=1"));
        assert!(text.ends_with("\r\n\r\nabc"));
        let mut headers = Vec::new();
        stream(&reply[..], &mut headers, true).unwrap();
        assert!(headers.ends_with(b"\r\n\r\n"));
        assert!(stream(&reply[..reply.len() - 1], Vec::new(), false).is_err());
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
