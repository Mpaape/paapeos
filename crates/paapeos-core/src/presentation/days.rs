//! The board of days ([`Block::Days`]): what cleans one before it is sent,
//! and the words that say what it shows. Its days are calendar days a person
//! names: no hour and no zone is in them, and none is called missed.

use super::chart::Words;
use super::ui::{Block, DaySeries, DayState, Tone};
use jiff::civil::Date;
use jiff::ToSpan;

/// The most series a board keeps.
pub const DAY_SERIES_MAX: usize = 8;
/// The most days a board of one series keeps: the newest ones.
pub const DAYS_MAX: usize = 92;
/// The most days a board of several series keeps, one column each.
pub const DAYS_OF_SEVERAL_MAX: usize = 7;

/// A [`Block::Days`] that is not clean yet; the fields are the block's.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Days {
    /// The heading.
    pub title: String,
    /// A sentence that explains how to read it.
    pub note: Option<String>,
    /// The first day, `YYYY-MM-DD`.
    pub first: String,
    /// The series, the first [`DAY_SERIES_MAX`] of which are kept.
    pub series: Vec<DaySeries>,
    /// The same content in words; empty to have it written from the days.
    pub summary: String,
}

impl Days {
    /// The block, which nothing is refused from but cleaned: series past
    /// [`DAY_SERIES_MAX`] are dropped, only the newest days are kept (with
    /// `first` moved to match), a state this build does not know is nothing
    /// said, and an empty summary is written by [`summary_of`]. A `first`
    /// that is no day leaves nothing to draw: a notice says so.
    #[must_use]
    pub fn block(self, tx: Words<'_>) -> Block {
        let Some(first) = day(&self.first) else {
            return Block::Notice {
                title: self.title,
                tone: Tone::Failed,
                text: tx.i18n.t(tx.lang, "apps.block_broken").to_string(),
                detail: None,
                code: None,
            };
        };
        let mut series = self.series;
        series.truncate(DAY_SERIES_MAX);
        let kept = most_days(series.len());
        let longest = series.iter().map(|one| one.days.len()).max().unwrap_or(0);
        let dropped = longest.saturating_sub(kept);
        for one in &mut series {
            one.days.drain(..dropped.min(one.days.len()));
            for day in &mut one.days {
                if !matches!(day, DayState::Done | DayState::Rest) {
                    *day = DayState::Unsaid;
                }
            }
        }
        let summary = if self.summary.trim().is_empty() {
            summary_of(&series, tx)
        } else {
            self.summary
        };
        Block::Days {
            title: self.title,
            note: self.note,
            first: after(first, dropped).to_string(),
            series,
            summary,
        }
    }
}

/// How many days a board of this many series keeps.
#[must_use]
pub fn most_days(series: usize) -> usize {
    if series > 1 {
        DAYS_OF_SEVERAL_MAX
    } else {
        DAYS_MAX
    }
}

/// What a board shows, in words: for each series how many days were done, of
/// rest and without a record, with its label first when there are several.
/// Never empty.
#[must_use]
pub fn summary_of(series: &[DaySeries], tx: Words<'_>) -> String {
    let nothing = || tx.i18n.t(tx.lang, "chart.nothing").to_string();
    let sentences: Vec<String> = series
        .iter()
        .map(|one| {
            let count = |state| one.days.iter().filter(|day| **day == state).count();
            let (done, rest) = (count(DayState::Done), count(DayState::Rest));
            let sentence = if one.days.is_empty() {
                nothing()
            } else {
                tx.i18n
                    .t(tx.lang, "days.summary")
                    .replace("{done}", &done.to_string())
                    .replace("{days}", &one.days.len().to_string())
                    .replace("{rest}", &rest.to_string())
                    .replace("{none}", &(one.days.len() - done - rest).to_string())
            };
            if series.len() > 1 && !one.label.is_empty() {
                format!("{}: {sentence}", one.label)
            } else {
                sentence
            }
        })
        .collect();
    if sentences.is_empty() {
        nothing()
    } else {
        sentences.join(" ")
    }
}

/// The weeks of a board of one series: seven columns, Monday first, the days
/// before the first and after the last left empty. `first` is the block's.
///
/// # Examples
///
/// ```
/// use paapeos_core::presentation::days::weeks;
/// use paapeos_core::presentation::ui::DayState::{Done, Rest};
///
/// // A Saturday, and the Sunday and Monday after it.
/// let weeks = weeks("2027-01-16", &[Done, Rest, Done]);
/// assert_eq!(weeks.len(), 2);
/// assert_eq!(weeks[0], [None, None, None, None, None, Some(Done), Some(Rest)]);
/// assert_eq!(weeks[1][0], Some(Done));
/// ```
#[must_use]
pub fn weeks(first: &str, days: &[DayState]) -> Vec<[Option<DayState>; 7]> {
    let before = day(first).map_or(0, column);
    let mut weeks = vec![[None; 7]; (before + days.len()).div_ceil(7)];
    for (at, day) in days.iter().enumerate() {
        let at = before + at;
        weeks[at / 7][at % 7] = Some(*day);
    }
    weeks
}

/// The column of a day in a week that begins on Monday, from 0.
fn column(day: Date) -> usize {
    usize::try_from(day.weekday().to_monday_zero_offset()).unwrap_or(0)
}

/// The day `count` days after `first`.
fn after(first: Date, count: usize) -> Date {
    first.saturating_add(
        i64::try_from(count)
            .unwrap_or(i64::MAX)
            .min(4_000_000)
            .days(),
    )
}

/// Which day of the week each of `count` days from `first` on is, as the key
/// of its short name (`date.day.short.mon`): the head of a board of several
/// series. None when `first` is no day.
#[must_use]
pub fn day_names(first: &str, count: usize) -> Vec<&'static str> {
    day(first).map_or_else(Vec::new, |first| {
        (0..count).map(|at| short_day(after(first, at))).collect()
    })
}

/// The key of the name of a day's state. One this build does not know is
/// nothing said.
#[must_use]
pub fn state_key(state: DayState) -> &'static str {
    match state {
        DayState::Done => "days.done",
        DayState::Rest => "days.rest",
        _ => "days.none",
    }
}

/// The keys of the short names of the days of the week, Monday first.
pub const SHORT_DAYS: [&str; 7] = [
    "date.day.short.mon",
    "date.day.short.tue",
    "date.day.short.wed",
    "date.day.short.thu",
    "date.day.short.fri",
    "date.day.short.sat",
    "date.day.short.sun",
];

/// The key of the short name of the day of the week of `day`.
pub(super) fn short_day(day: Date) -> &'static str {
    SHORT_DAYS[column(day)]
}

/// The day `text` names as `YYYY-MM-DD`, when it exists.
pub(super) fn day(text: &str) -> Option<Date> {
    // Written back it must be the same: other forms of a date are read too.
    let day: Date = text.parse().ok()?;
    (day.to_string() == text).then_some(day)
}

/// Whether `text` is a day that exists, written `YYYY-MM-DD`.
///
/// # Examples
///
/// ```
/// use paapeos_core::presentation::days::is_day;
///
/// assert!(is_day("2028-02-29"));
/// assert!(!is_day("2027-02-29"));
/// assert!(!is_day("2027-02-28T10:00"));
/// ```
#[must_use]
pub fn is_day(text: &str) -> bool {
    day(text).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::presentation::i18n::{I18n, Lang};
    use DayState::{Done, Rest, Unknown, Unsaid};

    fn board(first: &str, series: Vec<DaySeries>) -> Days {
        Days {
            title: "Last weeks".into(),
            note: None,
            first: first.into(),
            series,
            summary: String::new(),
        }
    }

    fn series(label: &str, days: &[DayState]) -> DaySeries {
        DaySeries {
            label: label.into(),
            days: days.to_vec(),
        }
    }

    fn cleaned(days: Days, lang: Lang) -> (String, Vec<DaySeries>, String) {
        let i18n = I18n::load().unwrap();
        match days.block(Words { i18n: &i18n, lang }) {
            Block::Days {
                first,
                series,
                summary,
                ..
            } => (first, series, summary),
            other => panic!("a board: {other:?}"),
        }
    }

    #[test]
    fn a_day_is_one_that_exists() {
        assert!(is_day("1970-01-01"));
        assert!(is_day("2028-02-29"));
        for no in [
            "",
            "2027-02-29",
            "2027-13-01",
            "2027-00-10",
            "2027-01-00",
            "20270101",
            "27-01-01",
            "2027-1-1",
            "2027-01-01T00",
            "aaaa-bb-cc",
            "２０２７-01-01",
        ] {
            assert!(!is_day(no), "{no}");
        }
    }

    #[test]
    fn the_newest_days_are_kept_and_the_first_moves() {
        let mut long = vec![Rest; 108];
        long.extend([Done; 92]);
        let (first, kept, summary) =
            cleaned(board("2027-01-01", vec![series("", &long)]), Lang::En);
        assert_eq!(kept[0].days, [Done; 92]);
        // 108 days after the first of January.
        assert_eq!(first, "2027-04-19");
        assert_eq!(
            summary,
            "92 of 92 days done, 0 of rest, 0 without a record."
        );

        let one = series("Walk", &[Rest, Done, Done, Done, Done, Done, Done, Unknown]);
        let ten = vec![one; 10];
        let (first, kept, _) = cleaned(board("2027-02-27", ten), Lang::En);
        assert_eq!((kept.len(), kept[0].days.len()), (8, 7));
        assert_eq!(kept[0].days[6], Unsaid, "one it does not know was not said");
        assert_eq!(first, "2027-02-28");
    }

    #[test]
    fn the_summary_is_written_in_each_language() {
        let days = [Done, Rest, Unsaid, Done];
        for (lang, expected) in [
            (Lang::En, "2 of 4 days done, 1 of rest, 1 without a record."),
            (
                Lang::Es,
                "2 de 4 días hechos, 1 de descanso, 1 sin registro.",
            ),
            (Lang::Pt, "2 de 4 dias feitos, 1 de folga, 1 sem registro."),
        ] {
            let (_, _, summary) = cleaned(board("2027-01-01", vec![series("Walk", &days)]), lang);
            assert_eq!(summary, expected);
        }
        let two = vec![series("Walk", &days), series("Read", &[Done])];
        let (_, _, summary) = cleaned(board("2027-01-01", two), Lang::En);
        assert_eq!(
            summary,
            "Walk: 2 of 4 days done, 1 of rest, 1 without a record. \
             Read: 1 of 1 days done, 0 of rest, 0 without a record."
        );
        let mut said = board("2027-01-01", vec![series("Walk", &days)]);
        said.summary = "Two walks.".into();
        assert_eq!(cleaned(said, Lang::Pt).2, "Two walks.");
        let (_, _, none) = cleaned(board("2027-01-01", Vec::new()), Lang::En);
        assert_eq!(none, "No data yet.");
    }

    #[test]
    fn a_first_that_is_no_day_is_a_notice() {
        let i18n = I18n::load().unwrap();
        let tx = Words {
            i18n: &i18n,
            lang: Lang::Pt,
        };
        let block = board("2027-02-30", vec![series("", &[Done])]).block(tx);
        assert!(
            matches!(&block, Block::Notice { tone: Tone::Failed, text, .. }
                if text == "O aplicativo enviou um bloco que não pôde ser lido."),
            "{block:?}"
        );
    }

    #[test]
    fn a_week_begins_on_monday() {
        // 2027-04-12 is a Monday.
        assert_eq!(weeks("2027-04-12", &[Done; 28]).len(), 4);
        assert_eq!(weeks("2027-04-13", &[Done; 28]).len(), 5);
        assert!(weeks("2027-04-13", &[Done; 28])[4][1..]
            .iter()
            .all(Option::is_none));
        assert!(weeks("2027-04-12", &[]).is_empty());
        assert_eq!(
            day_names("2027-04-17", 3),
            [
                "date.day.short.sat",
                "date.day.short.sun",
                "date.day.short.mon"
            ]
        );
    }
}
