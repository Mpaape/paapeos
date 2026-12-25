//! What a row says at a glance, a board of days and a chart by calendar
//! periods (ADR 87, part 3).

use paapeos_core::presentation::chart::instants;
use paapeos_core::presentation::ui::{
    Axis, Block, Card, ChartStyle, DaySeries, DayState, Every, Mark, Meter, Series, Target,
};

/// A row of a list: a card for a [`Block::Cards`] of style
/// [`Row`](paapeos_core::presentation::ui::CardStyle::Row). [`RowExt`] says
/// the rest of it.
///
/// A thing that is in order says nothing: give a row a `status` only when
/// something degraded, stopped or has no data.
///
/// # Examples
///
/// ```
/// use paapeos_app_sdk::ui::{Block, CardStyle, Mark};
/// use paapeos_app_sdk::{row, RowExt};
///
/// let walk = row("Walk")
///     .icon("training")
///     .mark(Mark::Active)
///     .value("3 of 5 km")
///     .progress("How far", 60.0);
/// assert_eq!(walk.mark, Some(Mark::Active));
/// assert_eq!(walk.meters[0].percent, Some(60.0));
///
/// let today = Block::Cards {
///     title: "Today".into(),
///     style: CardStyle::Row,
///     cards: vec![walk, row("Read").mark(Mark::Todo)],
/// };
/// # let _ = today;
/// ```
#[must_use]
pub fn row(title: impl Into<String>) -> Card {
    Card {
        title: title.into(),
        ..Card::default()
    }
}

/// What a [`row()`] says besides its title.
pub trait RowExt: Sized {
    /// The name of an icon, one of
    /// [`ROW_ICONS`](paapeos_core::presentation::icons::ROW_ICONS), drawn
    /// before the title; any other is a neutral shape.
    #[must_use]
    fn icon(self, name: &str) -> Self;

    /// The state of something a person does, drawn in place of the icon.
    /// paapeOS says its name.
    #[must_use]
    fn mark(self, mark: Mark) -> Self;

    /// The row's number or word, at its end: at most 48 bytes.
    #[must_use]
    fn value(self, text: impl Into<String>) -> Self;

    /// How far it is, from 0 to 100, as a line under the words named by
    /// `label`.
    #[must_use]
    fn progress(self, label: impl Into<String>, percent: f64) -> Self;

    /// Where it leads: a screen of this app.
    #[must_use]
    fn opens(self, target: Target) -> Self;
}

impl RowExt for Card {
    fn icon(mut self, name: &str) -> Card {
        self.icon = Some(name.to_string());
        self
    }

    fn mark(mut self, mark: Mark) -> Card {
        self.mark = Some(mark);
        self
    }

    fn value(mut self, text: impl Into<String>) -> Card {
        self.value = Some(text.into());
        self
    }

    fn progress(mut self, label: impl Into<String>, percent: f64) -> Card {
        // The first is the one drawn under the words.
        let meter = Meter {
            label: label.into(),
            percent: Some(percent),
            ..Meter::default()
        };
        self.meters.insert(0, meter);
        self
    }

    fn opens(mut self, target: Target) -> Card {
        self.target = Some(target);
        self
    }
}

/// A board of days, for a widget that lists `days` in its `blocks`: one
/// series of at most 92 days, drawn as weeks, or two to eight of at most
/// seven, a line each. Every series begins on `first`, a day of the person's
/// written `YYYY-MM-DD`. paapeOS writes the summary in the reader's language.
///
/// # Examples
///
/// ```
/// use paapeos_app_sdk::days;
/// use paapeos_app_sdk::ui::{Block, DayState::{Done, Rest, Unsaid}};
///
/// let board = days("Last days", "2027-04-12", [("Walk", vec![Done, Rest, Unsaid])]);
/// assert!(matches!(board, Block::Days { series, .. } if series[0].days.len() == 3));
/// ```
#[must_use]
pub fn days<L: Into<String>>(
    title: impl Into<String>,
    first: impl Into<String>,
    series: impl IntoIterator<Item = (L, Vec<DayState>)>,
) -> Block {
    Block::Days {
        title: title.into(),
        note: None,
        first: first.into(),
        series: series
            .into_iter()
            .map(|(label, days)| DaySeries {
                label: label.into(),
                days,
            })
            .collect(),
        summary: String::new(),
    }
}

/// A chart whose points are calendar periods, one after another from the one
/// that holds `first` (`YYYY-MM-DD`): the days, weeks or months of the person,
/// not instants. paapeOS names the points and writes the summary in the
/// reader's language; a paapeOS older than 0.17.0 draws the same points by
/// their dates.
///
/// # Examples
///
/// ```
/// use paapeos_app_sdk::chart_by;
/// use paapeos_app_sdk::ui::{Block, ChartStyle, Every};
///
/// let points = vec![Some(70.6), None, Some(70.2)];
/// let chart = chart_by(Every::Day, "2027-01-17", "Weight", "kg", ChartStyle::Line, [("", points)]);
/// let Block::Chart { axis: Some(axis), step, .. } = chart else {
///     unreachable!()
/// };
/// assert_eq!((axis.first.as_str(), step), ("2027-01-17", 86_400));
/// ```
#[must_use]
pub fn chart_by<L: Into<String>>(
    every: Every,
    first: impl Into<String>,
    title: impl Into<String>,
    unit: impl Into<String>,
    style: ChartStyle,
    series: impl IntoIterator<Item = (L, Vec<Option<f64>>)>,
) -> Block {
    let axis = Axis {
        every,
        first: first.into(),
        labels: Vec::new(),
    };
    let (start, step) = instants(&axis).unwrap_or((0, 86_400));
    Block::Chart {
        title: title.into(),
        note: None,
        unit: unit.into(),
        style,
        start,
        step,
        series: series
            .into_iter()
            .map(|(label, points)| Series {
                label: label.into(),
                points,
                ..Series::default()
            })
            .collect(),
        summary: String::new(),
        axis: Some(axis),
        range: None,
        named: Vec::new(),
    }
}

/// The day of an instant (seconds since 1970) in UTC, as [`days()`] and
/// [`chart_by()`] take one. For what an app counts by the clock of its
/// server: the days of a person are theirs to say, in their own zone.
///
/// # Examples
///
/// ```
/// assert_eq!(paapeos_app_sdk::utc_day(1_800_230_400), "2027-01-18");
/// ```
#[must_use]
pub fn utc_day(unix: u64) -> String {
    let instant = paapeos_core::model::time::rfc3339(unix);
    let (day, _) = instant.split_once('T').unwrap_or((&instant, ""));
    day.to_string()
}
