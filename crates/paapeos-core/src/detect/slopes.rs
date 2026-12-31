//! How much longer an echo takes for each byte it carries, from the times of
//! one sender.
//!
//! The times of one size are read by the mean of their lowest quarter, which
//! agrees with itself best from one round to the next. A cable that saves
//! energy sleeps while an answer is on its way, and waking it costs every
//! answer that comes later than some time the same few microseconds: that
//! step belongs to the sender, so it is looked for in all its devices
//! together, by time and not by size, and taken off before the growth is read.

use super::report::{Burst, SIZES};

/// What a growth is counted over, in bytes: the smallest echo to the largest
/// that a common network carries.
pub const SPAN: f64 = 1400.0;
/// How many times the growth is read again from times drawn at random from
/// those measured, to know how sure it is.
pub const REPLICAS: usize = 60;
/// The least times of one size that are read.
const LEAST: usize = 15;
/// The least there may be between the smallest and the largest echo, in bytes.
const REACH: u16 = 1200;
/// What the waking of a cable may cost, in microseconds: at least and at most.
const WAKE: std::ops::RangeInclusive<f64> = 8.0..=40.0;
/// After how long a cable may sleep, in microseconds, and in what steps it is
/// looked for.
const SLEEP: (f64, f64, usize) = (60.0, 5.0, 80);
/// How much better the times must fit with a step before it is believed.
const GAIN: f64 = 12.0;
/// The least error a time is given, in microseconds.
const ERROR_LEAST: f64 = 0.5;

/// The growth of one device's times, in microseconds for [`SPAN`] bytes.
#[derive(Debug, Clone, PartialEq)]
pub struct Slope {
    /// The growth.
    pub us: f64,
    /// The same, read again from times drawn at random.
    pub replicas: Vec<f64>,
}

/// What the waking of a sender's cable costs.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Step {
    /// The answers later than this pay it, in microseconds.
    pub after: f64,
    /// What they pay, in microseconds.
    pub costs: f64,
}

/// One value for each size.
type Values = [f64; SIZES];

/// The straight line through one device's times, by weighted least squares.
struct Line {
    sizes: Values,
    weights: Values,
    whole: f64,
    middle: f64,
    spread: f64,
}

impl Line {
    fn new(sizes: Values, errors: &Values) -> Line {
        let weights = errors.map(|error| error.max(ERROR_LEAST).powi(-2));
        let whole: f64 = weights.iter().sum();
        let middle = dot(&weights, &sizes) / whole;
        let spread = weights.iter().zip(&sizes);
        let spread = spread.map(|(w, s)| w * (s - middle).powi(2)).sum();
        Line {
            sizes,
            weights,
            whole,
            middle,
            spread,
        }
    }

    /// How much `values` grow for a byte, and where they are at the middle.
    fn through(&self, values: &Values) -> (f64, f64) {
        let mean = dot(&self.weights, values) / self.whole;
        let grows: f64 = (0..SIZES)
            .map(|i| self.weights[i] * (self.sizes[i] - self.middle) * (values[i] - mean))
            .sum();
        (grows / self.spread, mean)
    }

    /// What the line leaves of `values`.
    fn rest(&self, values: &Values) -> Values {
        let (grows, mean) = self.through(values);
        std::array::from_fn(|i| values[i] - mean - grows * (self.sizes[i] - self.middle))
    }

    fn product(&self, a: &Values, b: &Values) -> f64 {
        (0..SIZES).map(|i| self.weights[i] * a[i] * b[i]).sum()
    }
}

fn dot(a: &Values, b: &Values) -> f64 {
    a.iter().zip(b).map(|(a, b)| a * b).sum()
}

/// The mean of the lowest quarter of `times`, which it sorts.
fn low(times: &mut [f64]) -> f64 {
    times.sort_unstable_by(f64::total_cmp);
    let count = (times.len() / 4).max(3).min(times.len());
    times[..count].iter().sum::<f64>() / as_f64(count)
}

#[expect(clippy::cast_precision_loss, reason = "small counts")]
pub(super) fn as_f64(count: usize) -> f64 {
    count as f64
}

/// The growth of each row of `values`, and the step they share.
fn together(lines: &[Line], values: &[Values]) -> (Vec<f64>, Option<Step>) {
    let rests: Vec<Values> = lines
        .iter()
        .zip(values)
        .map(|(line, values)| line.rest(values))
        .collect();
    let late = |after: f64, row: &Values| -> Values {
        std::array::from_fn(|i| if row[i] > after { 1.0 } else { 0.0 })
    };
    let (first, by, count) = SLEEP;
    let mut best: Option<(f64, Step)> = None;
    for at in 0..count {
        let after = first + by * as_f64(at);
        let (mut own, mut shared) = (0.0, 0.0);
        for ((line, row), rest) in lines.iter().zip(values).zip(&rests) {
            let step = line.rest(&late(after, row));
            own += line.product(&step, &step);
            shared += line.product(&step, rest);
        }
        // Every time, or none, is later: the lines have it already.
        if own < 1e-9 {
            continue;
        }
        let costs = shared / own;
        let gain = shared * costs;
        if WAKE.contains(&costs) && best.is_none_or(|(most, _)| gain > most) {
            best = Some((gain, Step { after, costs }));
        }
    }
    let step = best.filter(|(gain, _)| *gain > GAIN).map(|(_, step)| step);
    let growths = lines.iter().zip(values).map(|(line, row)| {
        let row = match step {
            Some(step) => {
                let late = late(step.after, row);
                std::array::from_fn(|i| row[i] - step.costs * late[i])
            }
            None => *row,
        };
        line.through(&row).0 * SPAN
    });
    (growths.collect(), step)
}

/// The times of `burst` in microseconds, when there are enough at every size
/// and the sizes are far enough from each other.
fn read(burst: &Burst) -> Option<(Values, Vec<Vec<f64>>)> {
    let sizes: [u16; SIZES] = burst.sizes.as_slice().try_into().ok()?;
    let enough = burst.times.len() == SIZES && burst.times.iter().all(|one| one.len() >= LEAST);
    if !enough || sizes[SIZES - 1].saturating_sub(sizes[0]) < REACH {
        return None;
    }
    let times = burst.times.iter();
    let times = times.map(|one| one.iter().map(|tenths| f64::from(*tenths) / 10.0).collect());
    Some((sizes.map(f64::from), times.collect()))
}

/// The growth of each of `bursts`, all of one sender, in their order; none
/// for one with too few times. The draws at random are the same for the same
/// times.
#[must_use]
pub fn of_sender(bursts: &[&Burst]) -> (Vec<Option<Slope>>, Option<Step>) {
    let read: Vec<_> = bursts.iter().map(|burst| read(burst)).collect();
    let rows: Vec<&(Values, Vec<Vec<f64>>)> = read.iter().flatten().collect();
    if rows.is_empty() {
        return (vec![None; bursts.len()], None);
    }
    let locate = |times: &[Vec<f64>]| -> Values {
        std::array::from_fn(|size| low(&mut times[size].clone()))
    };
    let values: Vec<Values> = rows.iter().map(|(_, times)| locate(times)).collect();
    let mut dice = fastrand::Rng::with_seed(1);
    let mut draw = |times: &Vec<f64>| {
        let mut drawn: Vec<f64> = (0..times.len())
            .map(|_| times[dice.usize(..times.len())])
            .collect();
        low(&mut drawn)
    };
    let drawn: Vec<Vec<Values>> = (0..REPLICAS)
        .map(|_| {
            let row = |(_, times): &&(Values, Vec<Vec<f64>>)| -> Values {
                std::array::from_fn(|size| draw(&times[size]))
            };
            rows.iter().map(row).collect()
        })
        .collect();
    let lines: Vec<Line> = (0..rows.len())
        .map(|row| {
            let errors = std::array::from_fn(|size| {
                let again: Vec<f64> = drawn.iter().map(|one| one[row][size]).collect();
                deviation(&again)
            });
            Line::new(rows[row].0, &errors)
        })
        .collect();
    let (growths, step) = together(&lines, &values);
    let again: Vec<Vec<f64>> = drawn.iter().map(|one| together(&lines, one).0).collect();
    let mut slopes = growths.into_iter().enumerate().map(|(row, us)| Slope {
        us,
        replicas: again.iter().map(|one| one[row]).collect(),
    });
    let out = read
        .iter()
        .map(|row| row.as_ref().and_then(|_| slopes.next()));
    (out.collect(), step)
}

/// The standard deviation of `values`.
pub(super) fn deviation(values: &[f64]) -> f64 {
    if values.len() < 2 {
        return 0.0;
    }
    let mean = values.iter().sum::<f64>() / as_f64(values.len());
    let squares: f64 = values.iter().map(|value| (value - mean).powi(2)).sum();
    (squares / as_f64(values.len() - 1)).sqrt()
}

/// The quickest a device answers the smallest echo, in microseconds: a tenth
/// of its answers are quicker. None without an answer.
#[must_use]
pub fn floor(burst: &Burst) -> Option<f64> {
    let mut times = burst.times.first()?.clone();
    if times.is_empty() {
        return None;
    }
    times.sort_unstable();
    Some(f64::from(times[(times.len() - 1) / 10]) / 10.0)
}
