//! The chart block ([`Block::Chart`]): what cleans one before it is sent,
//! the words that say what it shows, and the one scale every front end draws
//! it on. The numbers are always readable without the picture.

use super::days::{day, short_day};
use super::format::{number, shortened};
use super::i18n::{I18n, Lang};
use super::ui::{Axis, Block, ChartStyle, Every, Named, Series};
use jiff::civil::Date;
use jiff::tz::TimeZone;
use jiff::{Span, ToSpan};

/// The most series a chart keeps.
pub const SERIES_MAX: usize = 4;
/// The most points of a series a chart keeps: the newest ones.
pub const CHART_POINTS_MAX: usize = 360;
/// The most points with a word a chart keeps.
pub const NAMED_MAX: usize = 3;
/// The most characters of such a word.
pub const NAMED_TEXT_MAX: usize = 16;
/// The most points that have a name each under a chart of calendar periods.
pub const AXIS_LABELS_MAX: usize = 14;
/// Seconds in a day.
const DAY: u32 = 86_400;
/// Seconds in a month, on average.
const MONTH: u32 = 2_629_800;

/// The translations a summary is written with, and the reader's language.
#[derive(Debug, Clone, Copy)]
pub struct Words<'a> {
    /// The translations.
    pub i18n: &'a I18n,
    /// The reader's language.
    pub lang: Lang,
}

/// A [`Block::Chart`] that is not clean yet; the fields are the block's.
#[derive(Debug, Clone, PartialEq)]
pub struct Chart {
    /// The heading.
    pub title: String,
    /// A sentence that explains how to read it.
    pub note: Option<String>,
    /// What the values are counted in; empty for a plain count.
    pub unit: String,
    /// How it is drawn.
    pub style: ChartStyle,
    /// When the first point was measured, seconds since 1970, UTC.
    pub start: u64,
    /// Seconds between two points.
    pub step: u32,
    /// The series, the first [`SERIES_MAX`] of which are kept.
    pub series: Vec<Series>,
    /// The same content in words; empty to have it written from the points.
    pub summary: String,
    /// Where the values usually are.
    pub range: Option<[f64; 2]>,
    /// Points with a word each, the first [`NAMED_MAX`] of which are kept.
    pub named: Vec<Named>,
}

/// `range` with the lower first; absent when an end is not a number.
pub(super) fn ordered(range: Option<[f64; 2]>) -> Option<[f64; 2]> {
    range
        .filter(|range| range.iter().all(|end| end.is_finite()))
        .map(|[a, b]| [a.min(b), a.max(b)])
}

/// `named` after the first `dropped` of `points` points went: without the
/// ones that name no point or say nothing, at most [`NAMED_MAX`], each cut at
/// [`NAMED_TEXT_MAX`] characters.
pub(super) fn named_points(named: Vec<Named>, dropped: usize, points: usize) -> Vec<Named> {
    named
        .into_iter()
        .filter(|one| usize::from(one.at) < points)
        .filter_map(|one| {
            let at = usize::from(one.at).checked_sub(dropped)?;
            let text = shortened(&one.text, NAMED_TEXT_MAX);
            (!text.is_empty()).then_some(Named {
                at: at.try_into().ok()?,
                text,
            })
        })
        .take(NAMED_MAX)
        .collect()
}

impl Chart {
    /// The block, which nothing is refused from but cleaned: a number that
    /// is not finite becomes unknown, series past [`SERIES_MAX`] are dropped,
    /// only the newest [`CHART_POINTS_MAX`] points are kept (with `start`
    /// and `named` moved to match), `step` is at least 1, and an empty summary
    /// is written by [`summary_of`].
    #[must_use]
    pub fn block(self, tx: Words<'_>) -> Block {
        let mut series = self.series;
        series.truncate(SERIES_MAX);
        let step = self.step.max(1);
        let longest = series.iter().map(|s| s.points.len()).max().unwrap_or(0);
        let dropped = longest.saturating_sub(CHART_POINTS_MAX);
        for one in &mut series {
            one.points.drain(..dropped.min(one.points.len()));
            for point in &mut one.points {
                *point = point.filter(|value| value.is_finite());
            }
        }
        let summary = if self.summary.trim().is_empty() {
            summary_of(&series, &self.unit, tx)
        } else {
            self.summary
        };
        Block::Chart {
            title: self.title,
            note: self.note,
            unit: self.unit,
            style: self.style,
            start: self
                .start
                .saturating_add((dropped as u64).saturating_mul(u64::from(step))),
            step,
            series,
            summary,
            axis: None,
            range: ordered(self.range),
            named: named_points(self.named, dropped, longest),
        }
    }
}

impl Chart {
    /// The block, whose points are the calendar periods `axis` names: cleaned
    /// as [`block`](Self::block) cleans it, with the first period moved when
    /// old points are dropped, a name for each point (or for the first and
    /// the last when there are more than [`AXIS_LABELS_MAX`]), and `start`
    /// and `step` written again for a front end that knows no axis: the
    /// instants it prints fall on the right day, or in the right month.
    ///
    /// With a period this build does not know, or a first day that does not
    /// exist, it is the chart as it was sent, without an axis. What `axis`
    /// says in `labels` is never read.
    #[must_use]
    pub fn block_by(self, tx: Words<'_>, axis: Axis) -> Block {
        let Some(periods) = Periods::of(&axis) else {
            return self.block(tx);
        };
        let kept = self.series.iter().take(SERIES_MAX);
        let points = kept.map(|one| one.points.len()).max().unwrap_or(0);
        let dropped = points.saturating_sub(CHART_POINTS_MAX);
        let periods = periods.after(dropped);
        let mut block = self.block(tx);
        if let Block::Chart {
            start,
            step,
            axis: named,
            ..
        } = &mut block
        {
            (*start, *step) = periods.instants();
            *named = Some(Axis {
                every: axis.every,
                first: periods.first.to_string(),
                labels: periods.labels(points - dropped, tx),
            });
        }
        block
    }
}

/// The `start` and the `step` that say the points of `axis` as instants, for
/// a front end that knows no axis; `None` for an axis that cannot be read.
#[must_use]
pub fn instants(axis: &Axis) -> Option<(u64, u32)> {
    Periods::of(axis).map(|periods| periods.instants())
}

/// Calendar periods one after another.
#[derive(Debug, Clone, Copy)]
struct Periods {
    every: Every,
    /// The first day of the first: of its month, for months.
    first: Date,
}

impl Periods {
    fn of(axis: &Axis) -> Option<Periods> {
        let first = day(&axis.first)?;
        let first = match axis.every {
            Every::Day | Every::Week => first,
            Every::Month => first.first_of_month(),
            _ => return None,
        };
        Some(Periods {
            every: axis.every,
            first,
        })
    }

    /// The first day of the period `count` after the first.
    fn day(&self, count: usize) -> Date {
        // No answer of an app holds as many points as a day has seconds.
        let count = i64::try_from(count).unwrap_or(0).min(i64::from(DAY));
        let span: Span = match self.every {
            Every::Week => count.weeks(),
            Every::Month => count.months(),
            _ => count.days(),
        };
        self.first.saturating_add(span)
    }

    fn after(self, count: usize) -> Periods {
        Periods {
            first: self.day(count),
            ..self
        }
    }

    /// The `start` and the `step` of the same points as instants: noon, UTC,
    /// so that no zone moves the day, and the middle of a month.
    fn instants(&self) -> (u64, u32) {
        let (day, step) = match self.every {
            Every::Week => (self.first, 7 * DAY),
            Every::Month => (self.first.saturating_add(14.days()), MONTH),
            _ => (self.first, DAY),
        };
        let noon = TimeZone::UTC.to_timestamp(day.at(12, 0, 0, 0));
        let start = noon.map_or(0, |noon| u64::try_from(noon.as_second()).unwrap_or(0));
        (start, step)
    }

    /// The names of `points` periods, or of the first and the last.
    fn labels(&self, points: usize, tx: Words<'_>) -> Vec<String> {
        let Some(last) = points.checked_sub(1) else {
            return Vec::new();
        };
        let passes = self.first.year() != self.day(last).year();
        let each = points <= AXIS_LABELS_MAX;
        let named: Vec<usize> = if each {
            (0..points).collect()
        } else {
            vec![0, last]
        };
        let name = |at: usize| {
            let day = self.day(at);
            let key = format!("date.month.short.{}", day.month());
            let month = tx.i18n.t(tx.lang, &key);
            match self.every {
                Every::Day if points <= 7 => tx.i18n.t(tx.lang, short_day(day)).to_string(),
                // Where a year begins, it is said.
                Every::Month if passes && (at == 0 || day.month() == 1 || !each) => {
                    format!("{month} {}", day.year())
                }
                Every::Month => month.to_string(),
                _ => format!("{} {month}", day.day()),
            }
        };
        named.into_iter().map(name).collect()
    }
}

/// What a chart shows, in words: for each series its newest, average and
/// peak known value, as in "Now 12 Mbit/s, average 8, peak 40.". It says
/// "last known" when the newest point itself is unknown (or the series ends
/// before the others do), names each series when there are several, and is
/// never empty.
#[must_use]
pub fn summary_of(series: &[Series], unit: &str, tx: Words<'_>) -> String {
    let nothing = || tx.i18n.t(tx.lang, "chart.nothing").to_string();
    let times = series.iter().map(|one| one.points.len()).max().unwrap_or(0);
    let sentences: Vec<String> = series
        .iter()
        .map(|one| {
            let known: Vec<f64> = one
                .points
                .iter()
                .flatten()
                .copied()
                .filter(|value| value.is_finite())
                .collect();
            let sentence = match known.last() {
                None => nothing(),
                Some(&newest) => {
                    // Each value divided first, so that no sum overflows.
                    #[allow(clippy::cast_precision_loss)]
                    let count = known.len() as f64;
                    let average: f64 = known.iter().map(|value| value / count).sum();
                    let peak = known.iter().copied().fold(newest, f64::max);
                    let key = match one.points.get(times - 1) {
                        Some(Some(value)) if value.is_finite() => "chart.summary",
                        _ => "chart.summary_gap",
                    };
                    tx.i18n
                        .t(tx.lang, key)
                        .replace("{now}", &with_unit(tx.lang, newest, unit))
                        .replace("{average}", &number(tx.lang, average))
                        .replace("{peak}", &number(tx.lang, peak))
                }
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

/// `value` written in `lang`, followed by its unit when it has one.
#[must_use]
pub fn with_unit(lang: Lang, value: f64, unit: &str) -> String {
    if unit.is_empty() {
        number(lang, value)
    } else {
        format!("{} {unit}", number(lang, value))
    }
}

/// The values at the bottom and at the top of a chart: one scale for all its
/// series. It starts at zero, except for lines whose every value is far
/// from zero (all on one side of it, the nearest more than half as far as
/// the farthest), which start at the lowest value; bars always start at
/// zero, since their length is read. `None` when no value is known.
#[must_use]
pub fn scale(series: &[Series], style: ChartStyle) -> Option<(f64, f64)> {
    let (low, high) = series
        .iter()
        .flat_map(|one| one.points.iter().flatten().copied())
        .filter(|value| value.is_finite())
        .fold(None, |range: Option<(f64, f64)>, value| {
            let (low, high) = range.unwrap_or((value, value));
            Some((low.min(value), high.max(value)))
        })?;
    let far = (low > 0.0 && low > high / 2.0) || (high < 0.0 && high < low / 2.0);
    if far && low < high && style != ChartStyle::Bars {
        return Some((low, high));
    }
    let (bottom, top) = (low.min(0.0), high.max(0.0));
    // Nothing but zeros.
    Some(if bottom < top {
        (bottom, top)
    } else {
        (0.0, 1.0)
    })
}

/// Where `value` is on a scale of [`scale`], from 0 (bottom) to 1 (top).
#[must_use]
pub fn height(value: f64, (bottom, top): (f64, f64)) -> f64 {
    // Halved first, so that the widest range does not overflow.
    let height = (value / 2.0 - bottom / 2.0) / (top / 2.0 - bottom / 2.0);
    if height.is_finite() {
        height.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn series(label: &str, points: &[Option<f64>]) -> Series {
        Series {
            label: label.to_string(),
            points: points.to_vec(),
            ..Series::default()
        }
    }

    fn chart(series: Vec<Series>) -> Chart {
        Chart {
            title: "Traffic".to_string(),
            note: None,
            unit: "Mbit/s".to_string(),
            style: ChartStyle::Line,
            start: 1_000,
            step: 60,
            series,
            summary: String::new(),
            range: None,
            named: Vec::new(),
        }
    }

    #[test]
    fn a_chart_is_cleaned_and_never_refused() {
        let i18n = I18n::load().unwrap();
        let tx = Words {
            i18n: &i18n,
            lang: Lang::En,
        };
        let holed = series(
            "a",
            &[
                Some(1.0),
                None,
                Some(f64::INFINITY),
                Some(f64::NAN),
                Some(3.0),
            ],
        );
        let long: Vec<Option<f64>> = (0..400).map(|i| Some(f64::from(i))).collect();
        let mut five = vec![holed.clone(), series("b", &long)];
        five.extend(vec![holed; 3]);
        let Block::Chart {
            series: kept,
            start,
            step,
            summary,
            ..
        } = chart(five).block(tx)
        else {
            panic!("a chart")
        };
        assert_eq!(kept.len(), SERIES_MAX);
        // The oldest 40 points go, of every series, and the first time moves.
        assert_eq!(kept[1].points.len(), CHART_POINTS_MAX);
        assert_eq!(kept[1].points[0], Some(40.0));
        assert_eq!((start, step), (1_000 + 40 * 60, 60));
        assert!(kept[0].points.is_empty(), "older than what is kept");
        assert!(!summary.is_empty());
        let block = chart(vec![series(
            "a",
            &[Some(1.0), None, Some(f64::NEG_INFINITY), Some(3.0)],
        )])
        .block(tx);
        let Block::Chart { series: kept, .. } = &block else {
            panic!("a chart")
        };
        assert_eq!(kept[0].points, [Some(1.0), None, None, Some(3.0)]);
        let json = serde_json::to_string(&block).unwrap();
        assert_eq!(serde_json::from_str::<Block>(&json).unwrap(), block);
        let mut none = chart(Vec::new());
        none.step = 0;
        assert!(matches!(
            none.block(tx),
            Block::Chart { step: 1, summary, .. } if summary == "No data yet."
        ));
    }

    /// The chart by `axis` of `count` points: `first`, `labels`, `start` and
    /// `step`.
    fn by(every: Every, first: &str, count: usize, lang: Lang) -> (String, Vec<String>, u64, u32) {
        let i18n = I18n::load().unwrap();
        let axis = Axis {
            every,
            first: first.into(),
            labels: vec!["<b>".into()],
        };
        let points = vec![Some(1.0); count];
        match chart(vec![series("a", &points)]).block_by(Words { i18n: &i18n, lang }, axis) {
            Block::Chart {
                axis: Some(axis),
                start,
                step,
                ..
            } => (axis.first, axis.labels, start, step),
            other => panic!("a chart by its days: {other:?}"),
        }
    }

    #[test]
    fn the_points_of_an_axis_are_named_in_the_readers_language() {
        // 2027-01-16 is a Saturday.
        let week = |lang| by(Every::Day, "2027-01-16", 7, lang).1.join(" ");
        assert_eq!(week(Lang::En), "Sat Sun Mon Tue Wed Thu Fri");
        assert_eq!(week(Lang::Es), "sáb dom lun mar mié jue vie");
        assert_eq!(week(Lang::Pt), "sáb dom seg ter qua qui sex");
        let ends = |every, first, count, lang| by(every, first, count, lang).1;
        assert_eq!(
            ends(Every::Day, "2027-01-17", 31, Lang::Pt),
            ["17 jan", "16 fev"]
        );
        assert_eq!(
            ends(Every::Day, "2027-01-17", 31, Lang::Es),
            ["17 ene", "16 feb"]
        );
        let eight = ends(Every::Day, "2027-01-27", 8, Lang::En);
        assert_eq!((eight.len(), eight[7].as_str()), (8, "3 Feb"));
        assert_eq!(
            ends(Every::Week, "2027-01-18", 3, Lang::En),
            ["18 Jan", "25 Jan", "1 Feb"]
        );
        assert_eq!(
            ends(Every::Month, "2027-01-20", 12, Lang::Pt).join(" "),
            "jan fev mar abr mai jun jul ago set out nov dez"
        );
        assert_eq!(
            ends(Every::Month, "2026-11-30", 14, Lang::En).join(", "),
            "Nov 2026, Dec, Jan 2027, Feb, Mar, Apr, May, Jun, Jul, Aug, Sep, Oct, Nov, Dec"
        );
        assert_eq!(
            ends(Every::Month, "2026-11-30", 15, Lang::En),
            ["Nov 2026", "Jan 2028"]
        );
        assert!(ends(Every::Day, "2027-01-17", 0, Lang::En).is_empty());
        assert_eq!(ends(Every::Week, "2027-01-17", 1, Lang::En), ["17 Jan"]);
    }

    #[test]
    fn the_instants_of_an_axis_fall_in_its_periods() {
        let noon = |day: &str| crate::model::time::unix(&format!("{day}T12:00:00Z")).unwrap();
        let (first, _, start, step) = by(Every::Day, "2027-01-17", 7, Lang::En);
        assert_eq!(
            (first.as_str(), start, step),
            ("2027-01-17", noon(&first), 86_400)
        );
        let (_, _, start, step) = by(Every::Week, "2027-01-17", 7, Lang::En);
        assert_eq!((start, step), (noon("2027-01-17"), 604_800));
        // Old points go, and the first moves by as many periods.
        assert_eq!(by(Every::Day, "2027-01-01", 370, Lang::En).0, "2027-01-11");
        assert_eq!(by(Every::Week, "2027-01-01", 362, Lang::En).0, "2027-01-15");
        let (first, _, start, _) = by(Every::Month, "2026-12-31", 362, Lang::En);
        assert_eq!((first.as_str(), start), ("2027-02-01", noon("2027-02-15")));
        // Each month of ten years, seen from each of them.
        for from in 0..120_u64 {
            let first = format!("{}-{:02}-28", 2027 + from / 12, from % 12 + 1);
            let axis = Axis {
                every: Every::Month,
                first: first.clone(),
                labels: Vec::new(),
            };
            let (start, step) = instants(&axis).unwrap();
            for at in 0..120 - from {
                let printed = crate::model::time::rfc3339(start + at * u64::from(step));
                let month = from + at;
                let expected = format!("{}-{:02}-", 2027 + month / 12, month % 12 + 1);
                assert!(printed.starts_with(&expected), "{first}, {at}: {printed}");
            }
        }
    }

    #[test]
    fn an_axis_that_cannot_be_read_leaves_the_chart_as_it_was() {
        let i18n = I18n::load().unwrap();
        let tx = Words {
            i18n: &i18n,
            lang: Lang::En,
        };
        let sent = || chart(vec![series("a", &[Some(1.0)])]);
        for (every, first) in [
            (Every::Unknown, "2027-01-01"),
            (Every::Day, "2027-02-30"),
            (Every::Month, "January"),
        ] {
            let axis = Axis {
                every,
                first: first.into(),
                labels: Vec::new(),
            };
            assert_eq!(sent().block_by(tx, axis), sent().block(tx), "{first}");
        }
    }

    #[test]
    fn the_range_and_the_named_points_follow_the_kept_ones() {
        let i18n = I18n::load().unwrap();
        let tx = Words {
            i18n: &i18n,
            lang: Lang::En,
        };
        let named = |at, text: &str| Named {
            at,
            text: text.to_string(),
        };
        let long: Vec<Option<f64>> = (0..400).map(|i| Some(f64::from(i))).collect();
        let mut sent = chart(vec![series("a", &long)]);
        sent.range = Some([9.0, 2.0]);
        sent.named = vec![
            named(3, "Dropped"),
            named(400, "Past the end"),
            named(40, "  "),
            named(41, "A word that is much too long"),
            named(42, "Rent"),
            named(43, "Trip"),
            named(44, "One too many"),
        ];
        let Block::Chart { range, named, .. } = sent.clone().block(tx) else {
            panic!("a chart")
        };
        assert_eq!(range, Some([2.0, 9.0]));
        let read: Vec<(u16, &str)> = named.iter().map(|n| (n.at, n.text.as_str())).collect();
        assert_eq!(read, [(1, "A word that is…"), (2, "Rent"), (3, "Trip")]);
        sent.range = Some([f64::NAN, 2.0]);
        assert!(matches!(sent.block(tx), Block::Chart { range: None, .. }));
    }

    #[test]
    fn a_summary_says_the_newest_the_average_and_the_peak() {
        let i18n = I18n::load().unwrap();
        let known = [series(
            "a",
            &[Some(2.0), Some(40.0), None, Some(0.5), Some(12.0)],
        )];
        for (lang, expected) in [
            (Lang::En, "Now 12 Mbit/s, average 13.6, peak 40."),
            (Lang::Es, "Ahora 12 Mbit/s, media 13,6, máximo 40."),
            (Lang::Pt, "Agora 12 Mbit/s, média 13,6, pico 40."),
        ] {
            let tx = Words { i18n: &i18n, lang };
            assert_eq!(summary_of(&known, "Mbit/s", tx), expected);
        }
        let tx = Words {
            i18n: &i18n,
            lang: Lang::En,
        };
        assert_eq!(
            summary_of(
                &[
                    series("Down", &[Some(4.0), None]),
                    series("Up", &[None, None])
                ],
                "",
                tx
            ),
            "Down: Last known 4, average 4, peak 4. Up: No data yet."
        );
        // A series that ends before the others is not known now.
        assert_eq!(
            summary_of(
                &[
                    series("Down", &[Some(4.0), Some(6.0)]),
                    series("Up", &[Some(2.0)])
                ],
                "",
                tx
            ),
            "Down: Now 6, average 5, peak 6. Up: Last known 2, average 2, peak 2."
        );
    }

    #[test]
    fn one_scale_from_zero_unless_every_value_is_far_from_it() {
        let of = |points: &[f64], style| {
            let points: Vec<Option<f64>> = points.iter().copied().map(Some).collect();
            scale(&[series("a", &points)], style)
        };
        assert_eq!(of(&[2.0, 40.0], ChartStyle::Line), Some((0.0, 40.0)));
        assert_eq!(of(&[90.0, 100.0], ChartStyle::Line), Some((90.0, 100.0)));
        assert_eq!(of(&[90.0, 100.0], ChartStyle::Bars), Some((0.0, 100.0)));
        assert_eq!(
            of(&[-100.0, -90.0], ChartStyle::Line),
            Some((-100.0, -90.0))
        );
        assert_eq!(of(&[-1.0, 3.0], ChartStyle::Line), Some((-1.0, 3.0)));
        assert_eq!(of(&[5.0, 5.0], ChartStyle::Line), Some((0.0, 5.0)));
        assert_eq!(of(&[0.0], ChartStyle::Bars), Some((0.0, 1.0)));
        assert_eq!(of(&[], ChartStyle::Line), None);
        // Two series share it.
        let two = [series("a", &[Some(1.0)]), series("b", &[Some(10.0)])];
        assert_eq!(scale(&two, ChartStyle::Line), Some((0.0, 10.0)));
        assert!((height(5.0, (0.0, 10.0)) - 0.5).abs() < 1e-9);
        assert!((height(f64::MAX, (-f64::MAX, f64::MAX)) - 1.0).abs() < 1e-9);
    }
}
