//! A film fetched in parts, over one connection that stays open.
//!
//! While the television's player moves in a film it holds the browser, and
//! with it all that a new connection needs: a name, a socket. A request that
//! opened one then waited 30 seconds, and by then the player had given up.
//! So the server is asked for one part after another over the connection
//! there is, whatever the player asked for. When it wants another place, what
//! is left of the part on its way is read and dropped, and the next one is
//! asked for on the same connection.
use crate::http::{bad, read_head, MAX_HEAD};
use crate::relay::{RelayRequest, Span};
use std::io::{self, BufReader, Read, Write};

/// The size of a part: a fraction of a second to drop, and few requests for
/// a whole film.
const PART: u64 = 4 * 1024 * 1024;

/// How much is passed on at a time: many TLS records, because each call to
/// the player's side costs a television more than the copy it makes.
const PIECE: usize = 256 * 1024;

/// How many times a connection that ends early is opened again for one
/// request of the player.
const TRIES: u32 = 3;

/// Opens connections to the server.
pub(crate) trait Dial {
    /// What it gives.
    type Link: Read + Write;

    /// Opens one.
    fn dial(&mut self) -> io::Result<Self::Link>;
}

/// What the server said of a part.
struct Answer {
    status: u16,
    kind: Option<Vec<u8>>,
    /// The first byte of the part and the size of the film; `None` when the
    /// server sent the film whole.
    place: Option<(u64, u64)>,
    length: u64,
}

/// The film of one ticket.
pub(crate) struct Film<D: Dial> {
    dial: D,
    /// What every request begins with ([`crate::relay::upstream`]).
    request: Vec<u8>,
    link: Option<BufReader<D::Link>>,
    /// What has not been read of the part on its way.
    left: u64,
    /// The server closes the connection after this part.
    last: bool,
}

/// The value of a header as a number.
fn number(value: &[u8]) -> io::Result<u64> {
    std::str::from_utf8(value)
        .ok()
        .filter(|text| !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit()))
        .and_then(|text| text.parse().ok())
        .ok_or_else(|| bad("bad media length"))
}

/// `bytes 5-9/200` as the first byte and the size of the film.
fn place(value: &[u8]) -> io::Result<(u64, u64)> {
    let wrong = || bad("bad media range");
    let text = std::str::from_utf8(value).map_err(|_| wrong())?;
    let (range, total) = text
        .strip_prefix("bytes ")
        .and_then(|text| text.split_once('/'))
        .ok_or_else(wrong)?;
    // `bytes */200` comes with "not satisfiable": there is no such place.
    let first = match range.split_once('-') {
        Some((first, _)) => number(first.as_bytes())?,
        None if range == "*" => 0,
        None => return Err(wrong()),
    };
    Ok((first, number(total.as_bytes())?))
}

impl<D: Dial> Film<D> {
    pub(crate) fn new(dial: D, request: Vec<u8>) -> Film<D> {
        Film {
            dial,
            request,
            link: None,
            left: 0,
            last: false,
        }
    }

    fn hang_up(&mut self) {
        self.link = None;
        self.left = 0;
        self.last = false;
    }

    /// Reads and drops what is left of the part on its way, so that the
    /// connection can be asked for another.
    pub(crate) fn drop_rest(&mut self) {
        // A server that sends the film whole has more than is worth reading.
        if self.last || self.left > PART {
            self.hang_up();
        }
        let Some(link) = self.link.as_mut().filter(|_| self.left > 0) else {
            return;
        };
        if io::copy(&mut link.take(self.left), &mut io::sink()).ok() == Some(self.left) {
            self.left = 0;
        } else {
            self.hang_up();
        }
    }

    /// Keeps the connection from being closed for being quiet, and opens it
    /// again when it was.
    pub(crate) fn keep(&mut self) {
        if self.link.is_some() && self.part("bytes=0-0").is_ok() {
            self.drop_rest();
        }
    }

    /// Asks for a part. A connection that was kept may have been closed
    /// meanwhile: then it is opened again, once.
    fn part(&mut self, range: &str) -> io::Result<Answer> {
        self.drop_rest();
        let kept = self.link.is_some();
        let answer = self.ask(range);
        if answer.is_ok() || !kept {
            return answer;
        }
        self.hang_up();
        self.ask(range)
    }

    fn ask(&mut self, range: &str) -> io::Result<Answer> {
        let asked = self.exchange(range);
        if asked.is_err() {
            self.hang_up();
        }
        asked
    }

    fn exchange(&mut self, range: &str) -> io::Result<Answer> {
        if self.link.is_none() {
            self.link = Some(BufReader::with_capacity(PIECE, self.dial.dial()?));
        }
        let link = self.link.as_mut().ok_or(io::ErrorKind::NotConnected)?;
        let mut request = self.request.clone();
        write!(request, "Range: {range}\r\nConnection: keep-alive\r\n\r\n")?;
        link.get_mut().write_all(&request)?;
        link.get_mut().flush()?;
        let head = read_head(&mut *link, MAX_HEAD)?;
        let mut headers = [httparse::EMPTY_HEADER; 64];
        let mut answer = httparse::Response::new(&mut headers);
        if !matches!(answer.parse(&head), Ok(httparse::Status::Complete(_))) {
            return Err(bad("invalid media response"));
        }
        let status = answer
            .code
            .ok_or_else(|| bad("a media answer with no status"))?;
        let (mut length, mut kind, mut found) = (None, None, None);
        self.last = false;
        for field in answer.headers {
            match field.name.to_ascii_lowercase().as_str() {
                "content-type" => kind = Some(field.value.to_vec()),
                "content-range" => found = Some(place(field.value)?),
                "content-length" if length.is_none() => length = Some(number(field.value)?),
                "content-length" | "transfer-encoding" | "content-encoding" => {
                    return Err(bad("ambiguous media framing"));
                }
                "connection" => self.last = field.value.eq_ignore_ascii_case(b"close"),
                _ => {}
            }
        }
        let length = length.ok_or_else(|| bad("missing media length"))?;
        self.left = length;
        Ok(Answer {
            status,
            kind,
            place: found,
            length,
        })
    }

    /// Reads a piece of the part on its way: a whole one, unless the part or
    /// the connection ends before.
    fn read(&mut self, piece: &mut [u8]) -> io::Result<usize> {
        let link = self.link.as_mut().ok_or(io::ErrorKind::NotConnected)?;
        let most = usize::try_from(self.left).map_or(piece.len(), |left| left.min(piece.len()));
        let mut read = 0;
        while read < most {
            match link.read(&mut piece[read..most]) {
                Ok(0) => break,
                Ok(more) => read += more,
                Err(error) if read == 0 => return Err(error),
                // What came before it is passed on; it comes again.
                Err(_) => break,
            }
        }
        if read == 0 {
            return Err(bad("truncated media"));
        }
        self.left -= read as u64;
        Ok(read)
    }

    /// Answers one request of the player.
    ///
    /// Only what describes the film is passed on; never a redirect or a
    /// cookie of the server. `ready` is asked before each write: it waits
    /// until the player takes more, and fails when the player has asked for
    /// another place, for it then reads no more of this one.
    pub(crate) fn serve(
        &mut self,
        wanted: &RelayRequest,
        mut output: impl Write,
        mut ready: impl FnMut() -> io::Result<()>,
    ) -> io::Result<()> {
        let head_only = wanted.method == "HEAD";
        let first_part = match wanted.range {
            Some(Span::Last(bytes)) => format!("bytes=-{bytes}"),
            Some(Span::From(first, _)) if head_only => format!("bytes={first}-{first}"),
            None if head_only => "bytes=0-0".to_owned(),
            Some(Span::From(first, last)) => part_from(first, last),
            None => part_from(0, None),
        };
        let answer = self.part(&first_part)?;
        let nothing = |status: &str, more: &str| {
            format!("HTTP/1.1 {status}\r\nConnection: close\r\nCache-Control: no-store\r\n{more}Content-Length: 0\r\n\r\n")
        };
        let (mut at, total) = match (answer.status, answer.place) {
            (206, Some(place)) => place,
            (200, None) => (0, answer.length),
            (416, place) => {
                let total = place.map_or("*".to_owned(), |(_, total)| total.to_string());
                let more = format!("Content-Range: bytes */{total}\r\n");
                return output.write_all(nothing("416 Range Not Satisfiable", &more).as_bytes());
            }
            (401 | 403, _) => return output.write_all(nothing("403 Forbidden", "").as_bytes()),
            _ => return Err(bad("unexpected media status")),
        };
        let asked = match wanted.range {
            Some(Span::From(first, _)) => first,
            Some(Span::Last(_)) => at,
            None => 0,
        };
        let last_byte = total.checked_sub(1).ok_or_else(|| bad("an empty film"))?;
        if at != asked || at > last_byte {
            return Err(bad("the server sent another place"));
        }
        let end = match wanted.range {
            Some(Span::From(_, Some(last))) => last.min(last_byte),
            _ => last_byte,
        };
        let mut head = Vec::new();
        match wanted.range {
            Some(_) => write!(
                head,
                "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {at}-{end}/{total}\r\n"
            )?,
            None => write!(head, "HTTP/1.1 200 OK\r\n")?,
        }
        if let Some(kind) = &answer.kind {
            head.extend_from_slice(b"Content-Type: ");
            head.extend_from_slice(kind);
            head.extend_from_slice(b"\r\n");
        }
        write!(
            head,
            "Accept-Ranges: bytes\r\nConnection: close\r\nCache-Control: no-store\r\nContent-Length: {}\r\n\r\n",
            end - at + 1
        )?;
        output.write_all(&head)?;
        if head_only {
            return Ok(());
        }
        let mut piece = vec![0; PIECE];
        let mut tries = 0;
        while at <= end {
            let read = if self.left > 0 {
                self.read(&mut piece)
            } else {
                Ok(0)
            };
            match read {
                Ok(0) => {}
                Ok(read) => {
                    let mut sent = 0;
                    while sent < read {
                        ready()?;
                        sent += match output.write(&piece[sent..read])? {
                            0 => return Err(io::ErrorKind::WriteZero.into()),
                            taken => taken,
                        };
                    }
                    at += read as u64;
                    continue;
                }
                // The connection ended in the middle: go on from there.
                Err(_) if tries < TRIES => {
                    tries += 1;
                    self.hang_up();
                }
                Err(error) => return Err(error),
            }
            let next = self.part(&part_from(at, Some(end)))?;
            if next.status != 206 || next.place != Some((at, total)) || next.length == 0 {
                self.hang_up();
                return Err(bad("the film changed"));
            }
        }
        Ok(())
    }
}

/// The part that begins at `first`, and ends at `last` when that is near.
fn part_from(first: u64, last: Option<u64>) -> String {
    let end = first.saturating_add(PART - 1);
    format!("bytes={first}-{}", last.map_or(end, |last| last.min(end)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::rc::Rc;

    /// A server with one film, which counts what it was asked and how many
    /// connections it took.
    #[derive(Clone, Default)]
    struct Server(Rc<RefCell<Seen>>);

    #[derive(Default)]
    struct Seen {
        film: Vec<u8>,
        dials: usize,
        asked: Vec<String>,
        /// The connection breaks after so many bytes, once.
        breaks_after: Option<usize>,
        /// It answers this instead of the film.
        refuses: Option<&'static str>,
    }

    struct Link {
        server: Server,
        inbox: Vec<u8>,
        outbox: io::Cursor<Vec<u8>>,
        broken: bool,
    }

    impl Dial for Server {
        type Link = Link;

        fn dial(&mut self) -> io::Result<Link> {
            self.0.borrow_mut().dials += 1;
            Ok(Link {
                server: self.clone(),
                inbox: Vec::new(),
                outbox: io::Cursor::default(),
                broken: false,
            })
        }
    }

    impl Read for Link {
        fn read(&mut self, bytes: &mut [u8]) -> io::Result<usize> {
            let mut seen = self.server.0.borrow_mut();
            let mut most = bytes.len();
            if let Some(left) = seen.breaks_after {
                if left == 0 {
                    seen.breaks_after = None;
                    self.broken = true;
                } else {
                    most = most.min(left);
                }
            }
            if self.broken {
                return Ok(0);
            }
            let read = self.outbox.read(&mut bytes[..most])?;
            if let Some(left) = &mut seen.breaks_after {
                *left -= read;
            }
            Ok(read)
        }
    }

    impl Write for Link {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.inbox.extend_from_slice(bytes);
            if self.inbox.ends_with(b"\r\n\r\n") {
                let request = String::from_utf8(std::mem::take(&mut self.inbox)).unwrap();
                assert!(request.starts_with("GET /film HTTP/1.1\r\nCookie: ticket\r\n"));
                assert!(request.contains("\r\nConnection: keep-alive\r\n"));
                let range = request
                    .lines()
                    .find_map(|line| line.strip_prefix("Range: bytes="))
                    .unwrap()
                    .to_owned();
                let mut seen = self.server.0.borrow_mut();
                seen.asked.push(range.clone());
                let total = seen.film.len();
                let (first, last) = range.split_once('-').unwrap();
                let (first, last) = if first.is_empty() {
                    (total - last.parse::<usize>().unwrap(), total - 1)
                } else {
                    let first: usize = first.parse().unwrap();
                    (first, last.parse::<usize>().unwrap().min(total - 1))
                };
                let reply = if let Some(refusal) = seen.refuses {
                    refusal.as_bytes().to_vec()
                } else if first >= total {
                    format!("HTTP/1.1 416 Range Not Satisfiable\r\nContent-Range: bytes */{total}\r\nContent-Length: 0\r\n\r\n").into_bytes()
                } else {
                    let body = &seen.film[first..=last];
                    let head = format!("HTTP/1.1 206 Partial Content\r\nSet-Cookie: private=1\r\nContent-Type: video/x-matroska\r\nContent-Range: bytes {first}-{last}/{total}\r\nContent-Length: {}\r\n\r\n", body.len());
                    [head.as_bytes(), body].concat()
                };
                self.outbox = io::Cursor::new(reply);
            }
            Ok(bytes.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    /// A film of `parts` parts and a bit, and its server.
    fn film(parts: u64) -> (Film<Server>, Server) {
        let server = Server::default();
        server.0.borrow_mut().film = (0..PART * parts + 123).map(|at| (at % 251) as u8).collect();
        let film = Film::new(
            server.clone(),
            b"GET /film HTTP/1.1\r\nCookie: ticket\r\n".to_vec(),
        );
        (film, server)
    }

    fn wanted(method: &str, range: Option<Span>) -> RelayRequest {
        RelayRequest {
            method: method.to_owned(),
            range,
        }
    }

    fn split(answer: &[u8]) -> (String, &[u8]) {
        let at = answer
            .windows(4)
            .position(|four| four == b"\r\n\r\n")
            .unwrap()
            + 4;
        (
            String::from_utf8(answer[..at].to_vec()).unwrap(),
            &answer[at..],
        )
    }

    fn served(film: &mut Film<Server>, request: &RelayRequest) -> (String, Vec<u8>) {
        let mut answer = Vec::new();
        film.serve(request, &mut answer, || Ok(())).unwrap();
        let (head, body) = split(&answer);
        (head, body.to_vec())
    }

    #[test]
    fn a_film_passes_whole_in_parts_over_one_connection() {
        let (mut film, server) = film(2);
        let whole = server.0.borrow().film.clone();
        let (head, body) = served(&mut film, &wanted("GET", None));
        assert!(head.starts_with("HTTP/1.1 200 OK\r\n"), "{head}");
        assert!(head.contains(&format!("\r\nContent-Length: {}\r\n", whole.len())));
        assert!(head.contains("\r\nContent-Type: video/x-matroska\r\n"));
        assert!(!head.contains("private"), "{head}");
        assert!(body == whole);
        let seen = server.0.borrow();
        assert_eq!(seen.dials, 1);
        assert_eq!(seen.asked.len(), 3);
        assert_eq!(seen.asked[0], format!("0-{}", PART - 1));
    }

    #[test]
    fn another_place_is_asked_for_on_the_same_connection() {
        let (mut film, server) = film(3);
        let whole = server.0.borrow().film.clone();
        // The player takes two pieces and then asks for another place.
        let mut taken = 0;
        let error = film
            .serve(
                &wanted("GET", Some(Span::From(0, None))),
                Vec::new(),
                || {
                    taken += 1;
                    if taken < 3 {
                        Ok(())
                    } else {
                        Err(io::ErrorKind::ConnectionReset.into())
                    }
                },
            )
            .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::ConnectionReset);
        let there = PART * 2 + 7;
        let (head, body) = served(&mut film, &wanted("GET", Some(Span::From(there, None))));
        assert!(head.starts_with("HTTP/1.1 206 Partial Content\r\n"));
        let end = whole.len() - 1;
        assert!(head.contains(&format!("bytes {there}-{end}/{}\r\n", whole.len())));
        assert!(body == whole[there as usize..]);
        assert_eq!(server.0.borrow().dials, 1, "no second connection");
    }

    #[test]
    fn a_player_gets_the_ranges_it_asks_for() {
        let (mut film, server) = film(1);
        let whole = server.0.borrow().film.clone();
        let total = whole.len();
        let (head, body) = served(&mut film, &wanted("GET", Some(Span::Last(5))));
        assert!(head.contains(&format!("bytes {}-{}/{total}\r\n", total - 5, total - 1)));
        assert_eq!(body, whole[total - 5..]);
        let (head, body) = served(&mut film, &wanted("GET", Some(Span::From(10, Some(19)))));
        assert!(head.contains(&format!("bytes 10-19/{total}\r\nContent-Type")));
        assert_eq!(body, whole[10..20]);
        let (head, body) = served(&mut film, &wanted("HEAD", None));
        assert!(head.contains(&format!("\r\nContent-Length: {total}\r\n")));
        assert!(body.is_empty());
        let far = total as u64 + 1;
        let (head, _) = served(&mut film, &wanted("GET", Some(Span::From(far, None))));
        assert!(head.starts_with("HTTP/1.1 416 "), "{head}");
        assert!(head.contains(&format!("Content-Range: bytes */{total}\r\n")));
        assert_eq!(server.0.borrow().dials, 1);
    }

    #[test]
    fn a_connection_that_ends_is_opened_again_from_there() {
        let (mut film, server) = film(1);
        let whole = server.0.borrow().film.clone();
        server.0.borrow_mut().breaks_after = Some(100_000);
        let (_, body) = served(&mut film, &wanted("GET", Some(Span::From(0, None))));
        assert!(body == whole);
        assert_eq!(server.0.borrow().dials, 2);
        // Closed while it was kept: the next request opens it again.
        server.0.borrow_mut().breaks_after = Some(0);
        film.keep();
        assert_eq!(server.0.borrow().dials, 3);
        let (_, body) = served(&mut film, &wanted("GET", Some(Span::Last(3))));
        assert_eq!(body, whole[whole.len() - 3..]);
        assert_eq!(server.0.borrow().dials, 3);
    }

    #[test]
    fn a_refusal_or_a_strange_answer_never_reaches_the_player() {
        let (mut film, server) = film(1);
        let get = wanted("GET", None);
        server.0.borrow_mut().refuses =
            Some("HTTP/1.1 401 Unauthorized\r\nContent-Length: 6\r\n\r\nsecret");
        let (head, body) = served(&mut film, &get);
        assert!(head.starts_with("HTTP/1.1 403 Forbidden\r\n") && body.is_empty());
        for strange in [
            "HTTP/1.1 302 Found\r\nLocation: https://elsewhere.example/\r\nContent-Length: 0\r\n\r\n",
            "HTTP/1.1 206 Partial Content\r\nTransfer-Encoding: chunked\r\n\r\n",
            "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes 5-9/10\r\nContent-Length: 5\r\n\r\nabcde",
            "HTTP/1.1 206 Partial Content\r\nContent-Length: 1\r\nContent-Length: 2\r\n\r\nab",
        ] {
            server.0.borrow_mut().refuses = Some(strange);
            let mut answer = Vec::new();
            assert!(film.serve(&get, &mut answer, || Ok(())).is_err(), "{strange}");
            assert!(answer.is_empty(), "{strange}");
        }
    }
}
