//! Reading what the API server writes: timestamps, the `Date` header,
//! base64 values of a `Secret`, quantities of processor time, and the
//! timestamped lines of a container's log.

use paapeos_core::pool::{limits, LogChunk, LogStream};

/// Days from 1970-01-01 to the proleptic Gregorian date (Howard Hinnant's
/// `days_from_civil`), for years from 1970 on.
fn days_from_civil(year: u64, month: u64, day: u64) -> Option<u64> {
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) || year < 1970 {
        return None;
    }
    let year = if month <= 2 { year - 1 } else { year };
    let era = year / 400;
    let year_of_era = year - era * 400;
    let month_index = if month > 2 { month - 3 } else { month + 9 };
    let day_of_year = (153 * month_index + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    (era * 146_097 + day_of_era).checked_sub(719_468)
}

fn digits(text: &str) -> Option<u64> {
    (!text.is_empty() && text.bytes().all(|b| b.is_ascii_digit()))
        .then(|| text.parse().ok())
        .flatten()
}

/// Nanoseconds since 1970 of an RFC 3339 timestamp such as
/// `2026-12-15T10:00:00.123456789Z` (the format of `metadata` times and of
/// log lines); a fraction and an offset other than `Z` are read too.
pub(crate) fn rfc3339_nanos(text: &str) -> Option<u64> {
    let text = text.trim();
    if text.len() < 20 || !text.is_char_boundary(10) || !text.is_char_boundary(19) {
        return None;
    }
    let (date, rest) = text.split_at(10);
    let mut parts = date.split('-');
    let year = digits(parts.next()?)?;
    let month = digits(parts.next()?)?;
    let day = digits(parts.next()?)?;
    let rest = rest.strip_prefix(['T', 't', ' '])?;
    let (clock, rest) = rest.split_at(8);
    let mut parts = clock.split(':');
    let hour = digits(parts.next()?)?;
    let minute = digits(parts.next()?)?;
    let second = digits(parts.next()?)?;
    if hour > 23 || minute > 59 || second > 60 {
        return None;
    }
    let (fraction, zone) = match rest.strip_prefix('.') {
        Some(after) => {
            let end = after
                .find(|c: char| !c.is_ascii_digit())
                .unwrap_or(after.len());
            (&after[..end], &after[end..])
        }
        None => ("", rest),
    };
    let mut nanos = 0u64;
    for (index, digit) in fraction.bytes().take(9).enumerate() {
        let place = 10u64.pow(8 - u32::try_from(index).ok()?);
        nanos += u64::from(digit - b'0') * place;
    }
    let offset: i64 = match zone {
        "Z" | "z" => 0,
        _ => {
            let sign = match zone.chars().next()? {
                '+' => 1,
                '-' => -1,
                _ => return None,
            };
            let (hours, minutes) = zone[1..].split_once(':')?;
            let hours = i64::try_from(digits(hours)?).ok()?;
            let minutes = i64::try_from(digits(minutes)?).ok()?;
            sign * (hours * 3600 + minutes * 60)
        }
    };
    let days = days_from_civil(year, month, day)?;
    let local = days * 86_400 + hour * 3600 + minute * 60 + second;
    let seconds = u64::try_from(i64::try_from(local).ok()?.checked_sub(offset)?).ok()?;
    seconds.checked_mul(1_000_000_000)?.checked_add(nanos)
}

/// Seconds since 1970 of an RFC 3339 timestamp.
pub(crate) fn rfc3339_seconds(text: &str) -> Option<u64> {
    rfc3339_nanos(text).map(|nanos| nanos / 1_000_000_000)
}

/// Seconds since 1970 of an HTTP `Date` header (`Tue, 15 Dec 2026
/// 10:00:00 GMT`): the API server's clock, so that a Job's age is never
/// measured against a clock that drifted from the cluster's.
pub(crate) fn http_date(text: &str) -> Option<u64> {
    let mut words = text.split_whitespace();
    let _weekday = words.next()?;
    let day = digits(words.next()?)?;
    let month = match words.next()? {
        "Jan" => 1,
        "Feb" => 2,
        "Mar" => 3,
        "Apr" => 4,
        "May" => 5,
        "Jun" => 6,
        "Jul" => 7,
        "Aug" => 8,
        "Sep" => 9,
        "Oct" => 10,
        "Nov" => 11,
        "Dec" => 12,
        _ => return None,
    };
    let year = digits(words.next()?)?;
    let mut clock = words.next()?.split(':');
    let hour = digits(clock.next()?)?;
    let minute = digits(clock.next()?)?;
    let second = digits(clock.next()?)?;
    if words.next()? != "GMT" || hour > 23 || minute > 59 || second > 60 {
        return None;
    }
    Some(days_from_civil(year, month, day)? * 86_400 + hour * 3600 + minute * 60 + second)
}

/// The bytes of standard base64 text (with or without padding), how the
/// API server hands out a `Secret`'s values.
pub(crate) fn base64(text: &str) -> Option<Vec<u8>> {
    let value = |byte: u8| -> Option<u32> {
        Some(u32::from(match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        }))
    };
    let clean: Vec<u8> = text
        .trim()
        .trim_end_matches('=')
        .bytes()
        .filter(|byte| !byte.is_ascii_whitespace())
        .collect();
    if clean.len() % 4 == 1 {
        return None;
    }
    let mut bytes = Vec::with_capacity(clean.len() * 3 / 4);
    for group in clean.chunks(4) {
        let mut word = 0u32;
        for (index, byte) in group.iter().enumerate() {
            word |= value(*byte)? << (18 - 6 * index);
        }
        let [_, first, second, third] = word.to_be_bytes();
        bytes.push(first);
        if group.len() > 2 {
            bytes.push(second);
        }
        if group.len() > 3 {
            bytes.push(third);
        }
    }
    Some(bytes)
}

/// Processor time of a Kubernetes quantity (`2`, `250m`, `1.5`,
/// `123456789n`, `500u`), in thousandths of a processor, rounded up as
/// Kubernetes rounds requests. `None` for anything else.
pub(crate) fn cpu_millis(quantity: &str) -> Option<u64> {
    let quantity = quantity.trim();
    let (number, per_milli) = [("n", 1e-6), ("u", 1e-3), ("m", 1.0), ("k", 1e6)]
        .iter()
        .find_map(|(suffix, factor)| {
            quantity
                .strip_suffix(suffix)
                .map(|number| (number, *factor))
        })
        .unwrap_or((quantity, 1000.0));
    if number.is_empty() || !number.chars().all(|c| c.is_ascii_digit() || c == '.') {
        return None;
    }
    let millis = number.parse::<f64>().ok()? * per_milli;
    // Finite, non-negative and far inside u64.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    (millis.is_finite() && millis < 1e18).then(|| millis.ceil() as u64)
}

/// One line of a log read with `timestamps=true`: when the node received
/// it, in nanoseconds since 1970, and the text after the timestamp.
pub(crate) fn log_line(line: &str) -> Option<(u64, &str)> {
    let (stamp, text) = line.split_once(' ').unwrap_or((line, ""));
    Some((rfc3339_nanos(stamp)?, text))
}

/// The complete lines of `body` that came after `after` (nanoseconds),
/// as chunks of at most [`limits::LOG_CHUNK_MAX_BYTES`]. Each chunk is
/// numbered with the timestamp of its last line, so the numbers increase
/// and a resend is recognised; a chunk only ends where the timestamp
/// changes. When `cut` says the body was cut at a byte limit, its last
/// line may be partial and is left for the next read, unless it is the
/// only one.
pub(crate) fn chunks(body: &str, after: u64, cut: bool, now: u64) -> Vec<LogChunk> {
    let mut lines: Vec<&str> = body.split_inclusive('\n').collect();
    if cut && lines.len() > 1 && lines.last().is_some_and(|line| !line.ends_with('\n')) {
        lines.pop();
    }
    let mut chunks: Vec<LogChunk> = Vec::new();
    let mut text = String::new();
    let mut last = 0u64;
    for line in lines {
        let line = line.trim_end_matches(['\n', '\r']);
        let Some((stamp, words)) = log_line(line) else {
            continue;
        };
        if stamp <= after {
            continue;
        }
        let room = limits::LOG_CHUNK_MAX_BYTES.saturating_sub(text.len());
        if !text.is_empty() && stamp > last && words.len() + 1 > room {
            chunks.push(chunk(std::mem::take(&mut text), last, now));
        }
        text.push_str(words);
        text.push('\n');
        last = stamp;
    }
    if !text.is_empty() {
        chunks.push(chunk(text, last, now));
    }
    chunks
}

fn chunk(text: String, seq: u64, now: u64) -> LogChunk {
    LogChunk {
        seq,
        stream: LogStream::Stdout,
        received_unix: now,
        text: paapeos_core::pool::redact(&text, &[]),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timestamps_are_read_to_the_nanosecond() {
        assert_eq!(rfc3339_nanos("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(
            rfc3339_nanos("2027-01-01T00:00:00Z"),
            Some(1_798_761_600_000_000_000)
        );
        assert_eq!(
            rfc3339_nanos("2027-01-01T00:00:01.5Z"),
            Some(1_798_761_601_500_000_000)
        );
        assert_eq!(
            rfc3339_nanos("2027-01-01T00:00:00.000000001Z"),
            Some(1_798_761_600_000_000_001)
        );
        assert_eq!(
            rfc3339_nanos("2027-01-01T01:00:00+01:00"),
            Some(1_798_761_600_000_000_000)
        );
        assert_eq!(rfc3339_seconds("2026-02-28T23:59:59Z"), Some(1_772_323_199));
        for bad in [
            "",
            "yesterday",
            "2027-13-01T00:00:00Z",
            "2027-01-01T25:00:00Z",
        ] {
            assert_eq!(rfc3339_nanos(bad), None, "{bad}");
        }
        // The other way round agrees with the kernel's formatter.
        for unix in [0, 951_782_400, 1_798_761_600, 4_102_444_799] {
            let text = paapeos_core::model::time::rfc3339(unix);
            assert_eq!(rfc3339_seconds(&text), Some(unix), "{text}");
        }
    }

    #[test]
    fn the_date_header_is_the_clusters_clock() {
        assert_eq!(
            http_date("Fri, 01 Jan 2027 00:00:00 GMT"),
            Some(1_798_761_600)
        );
        assert_eq!(http_date("Fri, 01 Jan 2027 00:00:00 CET"), None);
        assert_eq!(http_date("soon"), None);
    }

    #[test]
    fn base64_values_are_decoded() {
        assert_eq!(base64("aHVudGVyMjI=").as_deref(), Some(&b"hunter22"[..]));
        assert_eq!(base64("aHVudGVyMg==").as_deref(), Some(&b"hunter2"[..]));
        assert_eq!(base64("aHVudGVy").as_deref(), Some(&b"hunter"[..]));
        assert_eq!(base64("").as_deref(), Some(&b""[..]));
        assert_eq!(base64("a"), None);
        assert_eq!(base64("a*bc"), None);
    }

    #[test]
    fn processor_time_is_read_in_thousandths() {
        assert_eq!(cpu_millis("2"), Some(2000));
        assert_eq!(cpu_millis("250m"), Some(250));
        assert_eq!(cpu_millis("1.5"), Some(1500));
        assert_eq!(cpu_millis("123456789n"), Some(124));
        assert_eq!(cpu_millis("500u"), Some(1));
        assert_eq!(cpu_millis("0"), Some(0));
        assert_eq!(cpu_millis("-1"), None);
        assert_eq!(cpu_millis("lots"), None);
    }

    #[test]
    fn log_lines_become_numbered_chunks_after_the_cursor() {
        let body = "2027-01-01T00:00:00.000000001Z first\n\
                    2027-01-01T00:00:00.000000002Z second\n\
                    2027-01-01T00:00:01Z third\n";
        let all = chunks(body, 0, false, 7);
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].text, "first\nsecond\nthird\n");
        assert_eq!(all[0].seq, 1_798_761_601_000_000_000);
        assert_eq!(all[0].received_unix, 7);
        let rest = chunks(body, 1_798_761_600_000_000_001, false, 7);
        assert_eq!(rest[0].text, "second\nthird\n");
        assert!(chunks(body, all[0].seq, false, 7).is_empty());
    }

    #[test]
    fn a_partial_last_line_waits_for_the_next_read() {
        let body = "2027-01-01T00:00:00Z whole\n2027-01-01T00:00:01Z hal";
        let read = chunks(body, 0, true, 0);
        assert_eq!(read.len(), 1);
        assert_eq!(read[0].text, "whole\n");
        let only = chunks("2027-01-01T00:00:01Z a very long line", 0, true, 0);
        assert_eq!(only[0].text, "a very long line\n", "a lone line is taken");
        let whole = chunks(body, 0, false, 0);
        assert_eq!(whole[0].text, "whole\nhal\n");
    }

    #[test]
    fn chunks_stay_under_the_limit_and_break_between_timestamps() {
        let line = "x".repeat(40 * 1024);
        let body = format!(
            "2027-01-01T00:00:00Z {line}\n2027-01-01T00:00:00Z {line}\n2027-01-01T00:00:01Z {line}\n"
        );
        let read = chunks(&body, 0, false, 0);
        assert_eq!(read.len(), 2, "two lines of the same moment stay together");
        assert!(read[0].seq < read[1].seq);
        assert!(read
            .iter()
            .all(|chunk| chunk.text.len() <= limits::LOG_CHUNK_MAX_BYTES));
    }
}
