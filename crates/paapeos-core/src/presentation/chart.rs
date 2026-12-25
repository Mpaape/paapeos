//! The chart block ([`Block::Chart`]): what cleans one before it is sent,
//! the words that say what it shows, and the one scale every front end draws
//! it on. The numbers are always readable without the picture.

use super::format::{number, shortened};
use super::i18n::{I18n, Lang};
use super::ui::{Block, ChartStyle, Named, Series};

/// The most series a chart keeps.
pub const SERIES_MAX: usize = 4;
/// The most points of a series a chart keeps: the newest ones.
pub const CHART_POINTS_MAX: usize = 360;
/// The most points with a word a chart keeps.
pub const NAMED_MAX: usize = 3;
/// The most characters of such a word.
pub const NAMED_TEXT_MAX: usize = 16;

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
