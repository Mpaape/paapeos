//! An attempt's output on its way to the server: redacted, cut into
//! numbered pieces of at most 64 KiB, and bounded while the server cannot
//! take it.
//!
//! - Each piece has a number, one higher than the last; a piece that was
//!   sent keeps its number and its text when it is sent again, so the
//!   server ignores the resend.
//! - The values a task must keep out of its logs (sensitive values, the
//!   secrets the machine resolved, the machine's own credential) are
//!   replaced before a piece is stored. Output that ends with the beginning
//!   of such a value is held back until the rest arrives, so a value split
//!   across two reads is still caught. This is best effort: a value the
//!   task transforms (encodes, reverses, prints in parts with other output
//!   between them) or one shorter than four bytes is not.
//! - What waits to be sent is bounded. When the server does not take it
//!   fast enough (or cannot be reached), the oldest unsent output is
//!   dropped and a note from the agent says how much.

use paapeos_core::api::pool::LogPiece;
use paapeos_core::pool::{limits, redact, LogStream};
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

/// The most text in one request of logs. JSON may escape it to several
/// times its size, which must stay below what a server accepts.
pub const REQUEST_MAX_BYTES: usize = 256 * 1024;

/// The most output kept waiting for the server, unless configured.
pub const PENDING_DEFAULT_BYTES: usize = 4 * 1024 * 1024;

/// The longest text redacted at once, so that redaction (which can make a
/// text longer) never has to cut it.
const SLICE_MAX_BYTES: usize = 16 * 1024;

/// The output of one attempt that has not reached the server yet.
#[derive(Debug)]
pub struct LogBuffer {
    secrets: Vec<String>,
    next_seq: u64,
    pending: VecDeque<LogPiece>,
    pending_bytes: usize,
    cap: usize,
    /// Pieces numbered up to this one were sent and may be accepted: they
    /// never change.
    sealed: u64,
    dropped: u64,
    /// The end of a stream's output that may be the beginning of a value
    /// to hide, held back until more output (or the end) comes.
    held: Vec<(LogStream, String)>,
}

impl LogBuffer {
    /// An empty buffer that keeps at most `cap` bytes waiting (at least one
    /// piece), and replaces every one of `secrets` in what it stores.
    #[must_use]
    pub fn new(secrets: Vec<String>, cap: usize) -> LogBuffer {
        LogBuffer {
            secrets: secrets.into_iter().filter(|s| s.len() >= 4).collect(),
            next_seq: 1,
            pending: VecDeque::new(),
            pending_bytes: 0,
            cap: cap.max(limits::LOG_CHUNK_MAX_BYTES),
            sealed: 0,
            dropped: 0,
            held: Vec::new(),
        }
    }

    /// Adds output of `stream`. Output that ends with the beginning of a
    /// value to hide waits for the next output of the stream, or for
    /// [`LogBuffer::flush`].
    pub fn push(&mut self, stream: LogStream, text: &str) {
        for slice in slices(text, SLICE_MAX_BYTES) {
            let mut text = self.take_held(stream);
            text.push_str(slice);
            let kept = text.split_off(self.safe_cut(&text));
            self.emit(stream, &text);
            if !kept.is_empty() {
                self.held.push((stream, kept));
            }
        }
        self.bound();
    }

    /// Adds what is held back of `stream`: its output ended.
    pub fn flush(&mut self, stream: LogStream) {
        let text = self.take_held(stream);
        self.emit(stream, &text);
        self.bound();
    }

    /// Adds what is held back of every stream.
    pub fn flush_all(&mut self) {
        for (stream, text) in std::mem::take(&mut self.held) {
            self.emit(stream, &text);
        }
        self.bound();
    }

    /// Adds a line from the agent itself about the attempt.
    pub fn note(&mut self, text: &str) {
        self.emit(LogStream::Agent, &format!("[paapeos-agent] {text}\n"));
        self.bound();
    }

    fn take_held(&mut self, stream: LogStream) -> String {
        match self.held.iter().position(|(held, _)| *held == stream) {
            Some(index) => self.held.swap_remove(index).1,
            None => String::new(),
        }
    }

    fn emit(&mut self, stream: LogStream, text: &str) {
        let secrets: Vec<&str> = self.secrets.iter().map(String::as_str).collect();
        let clean = redact(text, &secrets);
        self.append(stream, &clean);
    }

    /// Where `text` can be cut without splitting a value to hide: before
    /// the longest end of it that begins such a value, and before any whole
    /// value that would cross the cut. Always a character boundary, since
    /// what is held back starts where a value starts.
    fn safe_cut(&self, text: &str) -> usize {
        let bytes = text.as_bytes();
        let mut cut = bytes.len();
        for secret in &self.secrets {
            let secret = secret.as_bytes();
            let longest = (1..secret.len().min(bytes.len() + 1))
                .rev()
                .find(|&k| bytes.ends_with(&secret[..k]));
            if let Some(k) = longest {
                cut = cut.min(bytes.len() - k);
            }
        }
        loop {
            let crossing = self.secrets.iter().find_map(|secret| {
                let secret = secret.as_bytes();
                (cut.saturating_sub(secret.len() - 1)..cut)
                    .find(|&start| bytes[start..].starts_with(secret))
            });
            match crossing {
                Some(start) => cut = start,
                None => return cut,
            }
        }
    }

    fn append(&mut self, stream: LogStream, text: &str) {
        if text.is_empty() {
            return;
        }
        if let Some(last) = self.pending.back_mut() {
            if last.seq > self.sealed
                && last.stream == stream
                && last.text.len() + text.len() <= limits::LOG_CHUNK_MAX_BYTES
            {
                last.text.push_str(text);
                self.pending_bytes += text.len();
                return;
            }
        }
        self.pending.push_back(LogPiece {
            seq: self.next_seq,
            stream,
            text: text.to_string(),
        });
        self.next_seq += 1;
        self.pending_bytes += text.len();
    }

    /// Drops the oldest unsent output beyond the cap.
    fn bound(&mut self) {
        let mut dropped = 0;
        while self.pending_bytes > self.cap {
            let Some(index) = self.pending.iter().position(|p| p.seq > self.sealed) else {
                break;
            };
            if index + 1 == self.pending.len() {
                // Never the piece being written: the newest output stays.
                break;
            }
            if let Some(piece) = self.pending.remove(index) {
                self.pending_bytes -= piece.text.len();
                dropped += piece.text.len() as u64;
            }
        }
        if dropped > 0 {
            self.dropped += dropped;
            let note = format!(
                "[paapeos-agent] {dropped} bytes of output were dropped: the server could not take them in time\n"
            );
            self.append(LogStream::Agent, &note);
        }
    }

    /// The oldest waiting pieces, up to [`limits::ARGS_MAX`] pieces and
    /// [`REQUEST_MAX_BYTES`] of text, to send. They stay until
    /// [`LogBuffer::ack`], and never change again.
    pub fn take(&mut self) -> Vec<LogPiece> {
        let mut pieces = Vec::new();
        let mut bytes = 0;
        for piece in &self.pending {
            if pieces.len() == limits::ARGS_MAX
                || (!pieces.is_empty() && bytes + piece.text.len() > REQUEST_MAX_BYTES)
            {
                break;
            }
            bytes += piece.text.len();
            pieces.push(piece.clone());
        }
        if let Some(last) = pieces.last() {
            self.sealed = self.sealed.max(last.seq);
        }
        pieces
    }

    /// The server has every piece numbered up to `seq`.
    pub fn ack(&mut self, seq: u64) {
        while self.pending.front().is_some_and(|piece| piece.seq <= seq) {
            if let Some(piece) = self.pending.pop_front() {
                self.pending_bytes -= piece.text.len();
            }
        }
    }

    /// Whether nothing waits.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.pending.is_empty()
    }

    /// How many bytes wait.
    #[must_use]
    pub fn pending_bytes(&self) -> usize {
        self.pending_bytes
    }

    /// How many bytes were dropped so far.
    #[must_use]
    pub fn dropped_bytes(&self) -> u64 {
        self.dropped
    }
}

/// A [`LogBuffer`] shared by the readers of an attempt's output and the
/// task that sends it.
pub type SharedLog = Arc<Mutex<LogBuffer>>;

/// Adds `text` to a shared buffer.
pub fn push(log: &SharedLog, stream: LogStream, text: &str) {
    if let Ok(mut buffer) = log.lock() {
        buffer.push(stream, text);
    }
}

/// Adds what a shared buffer holds back of `stream`.
pub fn flush(log: &SharedLog, stream: LogStream) {
    if let Ok(mut buffer) = log.lock() {
        buffer.flush(stream);
    }
}

/// Adds what a shared buffer holds back of every stream.
pub fn flush_all(log: &SharedLog) {
    if let Ok(mut buffer) = log.lock() {
        buffer.flush_all();
    }
}

/// Adds a note of the agent to a shared buffer.
pub fn note(log: &SharedLog, text: &str) {
    if let Ok(mut buffer) = log.lock() {
        buffer.note(text);
    }
}

/// `text` cut into slices of at most `max` bytes, on character boundaries.
fn slices(text: &str, max: usize) -> Vec<&str> {
    let mut out = Vec::new();
    let mut rest = text;
    while rest.len() > max {
        let mut cut = max;
        while !rest.is_char_boundary(cut) {
            cut -= 1;
        }
        out.push(&rest[..cut]);
        rest = &rest[cut..];
    }
    if !rest.is_empty() {
        out.push(rest);
    }
    out
}

/// How many bytes at the end of `bytes` start a character that is not
/// complete yet (0 to 3): they wait for the next read.
#[must_use]
pub fn incomplete_tail(bytes: &[u8]) -> usize {
    for back in 1..=bytes.len().min(3) {
        let byte = bytes[bytes.len() - back];
        if byte & 0b1100_0000 == 0b1000_0000 {
            continue; // a continuation byte: look further back
        }
        let needed = match byte {
            0xC0..=0xDF => 2,
            0xE0..=0xEF => 3,
            0xF0..=0xF7 => 4,
            _ => 1,
        };
        return if needed > back { back } else { 0 };
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn output_is_numbered_coalesced_and_redacted() {
        let mut log = LogBuffer::new(vec!["hunter22".into(), "abc".into()], 1 << 20);
        log.push(LogStream::Stdout, "token=hunter22\n");
        log.push(LogStream::Stdout, "abc is too short to hide\n");
        log.push(LogStream::Stderr, "warning\n");
        let pieces = log.take();
        assert_eq!(pieces.len(), 2);
        assert_eq!(pieces[0].seq, 1);
        assert_eq!(
            pieces[0].text,
            "token=[redacted]\nabc is too short to hide\n"
        );
        assert_eq!((pieces[1].seq, pieces[1].stream), (2, LogStream::Stderr));

        // Sent pieces never change: new output starts a new piece.
        log.push(LogStream::Stderr, "more\n");
        let again = log.take();
        assert_eq!(again[..2], pieces[..]);
        assert_eq!((again[2].seq, again[2].text.as_str()), (3, "more\n"));
        log.ack(2);
        assert_eq!(log.take().len(), 1);
        log.ack(3);
        assert!(log.is_empty());
    }

    fn drain(log: &mut LogBuffer) -> String {
        let mut all = String::new();
        while !log.is_empty() {
            let pieces = log.take();
            for piece in &pieces {
                all.push_str(&piece.text);
            }
            log.ack(pieces.last().unwrap().seq);
        }
        all
    }

    #[test]
    fn a_value_split_across_reads_is_still_hidden() {
        let mut log = LogBuffer::new(vec!["hunter22-value".into()], 1 << 20);
        log.push(LogStream::Stdout, "token=hun");
        // What may begin the value waits; the rest goes.
        assert_eq!(drain(&mut log), "token=");
        log.push(LogStream::Stderr, "unrelated\n");
        log.push(LogStream::Stdout, "ter22-value; next\n");
        assert_eq!(drain(&mut log), "unrelated\n[redacted]; next\n");

        // Output that only looked like the beginning comes out at the end.
        log.push(LogStream::Stdout, "a hunt");
        assert_eq!(drain(&mut log), "a ");
        log.flush(LogStream::Stdout);
        assert_eq!(drain(&mut log), "hunt");

        // Through the slices of a huge write too.
        let mut huge = "x".repeat(SLICE_MAX_BYTES - 3);
        huge.push_str("hunter22-value");
        log.push(LogStream::Stdout, &huge);
        log.flush_all();
        let out = drain(&mut log);
        assert!(
            out.ends_with("x[redacted]") && !out.contains("hunter"),
            "{}",
            &out[out.len() - 40..]
        );
    }

    #[test]
    fn a_whole_value_is_never_cut_for_another() {
        // "cd" may begin "cdXY": the cut must not split "abcd" before it.
        let mut log = LogBuffer::new(vec!["abcd".into(), "cdXY".into()], 1 << 20);
        log.push(LogStream::Stdout, "xxabcd");
        assert_eq!(drain(&mut log), "xx");
        log.push(LogStream::Stdout, "ZZ");
        assert_eq!(drain(&mut log), "[redacted]ZZ");
        log.push(LogStream::Stdout, "é-ab");
        log.push(LogStream::Stdout, "cdXY!");
        assert_eq!(drain(&mut log), "é-[redacted]XY!");
    }

    #[test]
    fn large_output_is_cut_and_bounded() {
        let cap = 256 * 1024;
        let mut log = LogBuffer::new(Vec::new(), cap);
        let line = "x".repeat(1000) + "\n";
        for _ in 0..4096 {
            log.push(LogStream::Stdout, &line);
        }
        assert!(log.pending_bytes() <= cap + limits::LOG_CHUNK_MAX_BYTES);
        assert!(log.dropped_bytes() > 3 << 20);
        let pieces = log.take();
        assert!(pieces
            .iter()
            .all(|piece| piece.text.len() <= limits::LOG_CHUNK_MAX_BYTES));
        assert!(pieces.iter().map(|p| p.text.len()).sum::<usize>() <= REQUEST_MAX_BYTES);
        assert!(pieces.windows(2).all(|w| w[0].seq < w[1].seq));
        let notes: Vec<_> = pieces
            .iter()
            .filter(|piece| piece.stream == LogStream::Agent)
            .collect();
        assert!(!notes.is_empty() && notes[0].text.contains("bytes of output were dropped"));
    }

    #[test]
    fn one_huge_write_becomes_pieces_of_64_kib() {
        let mut log = LogBuffer::new(Vec::new(), 1 << 30);
        log.push(LogStream::Stdout, &"é".repeat(100_000));
        let mut total = 0;
        while !log.is_empty() {
            let pieces = log.take();
            for piece in &pieces {
                assert!(piece.text.len() <= limits::LOG_CHUNK_MAX_BYTES);
                total += piece.text.len();
            }
            log.ack(pieces.last().unwrap().seq);
        }
        assert_eq!(total, 200_000);
    }

    #[test]
    fn an_incomplete_character_waits_for_the_next_read() {
        let text = "aé€😀".as_bytes();
        assert_eq!(incomplete_tail(text), 0);
        assert_eq!(incomplete_tail(&text[..text.len() - 1]), 3);
        assert_eq!(incomplete_tail(&text[..text.len() - 3]), 1);
        assert_eq!(incomplete_tail("aé".as_bytes().split_last().unwrap().1), 1);
        assert_eq!(incomplete_tail(b""), 0);
        assert_eq!(incomplete_tail(&[0xff]), 0);
    }
}
