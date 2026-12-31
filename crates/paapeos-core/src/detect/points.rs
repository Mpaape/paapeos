//! The meeting points a map draws from a [`Fit`], and what an echo says of
//! the cable of the device that answered it.

use super::fit::{Fit, Verdict};
use super::MacAddr;
use std::collections::BTreeSet;

/// A place where branches of the network meet: a switch, or the ports of the
/// router. Which one of the two, no timing says.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Point {
    /// The point its measured edge leads to, by its place in the list; none
    /// for the first.
    pub up: Option<usize>,
    /// The devices whose branches surely leave this point.
    pub joined: Vec<MacAddr>,
    /// The devices on this side of every edge, of which no more is sure.
    pub near: Vec<MacAddr>,
    /// Whether an edge that stores and forwards surely parts it from the
    /// gateway: then the point is a switch, and not the router's ports.
    pub beyond: bool,
}

/// The points of `fit`, the one on the side of `gateway` first and each after
/// the one it leads to. One device alone makes no point.
#[must_use]
pub fn of(fit: &Fit, gateway: Option<MacAddr>) -> Vec<Point> {
    if !fit.holds || fit.rounds < super::fit::ROUNDS_LEAST {
        return Vec::new();
    }
    let settled = |one: &MacAddr| !fit.unsettled.contains(one);
    let known = gateway.filter(|one| fit.devices.contains(one) && settled(one));
    let Some(first) = known.or_else(|| fit.devices.iter().copied().find(|one| settled(one))) else {
        return Vec::new();
    };
    // Each edge as the devices beyond it, seen from the first.
    let mut beyond: Vec<BTreeSet<MacAddr>> = fit
        .edges
        .iter()
        .filter(|edge| edge.sure)
        .map(|edge| {
            let far = !edge.side.contains(&first);
            let of = |one: &&MacAddr| edge.side.contains(one) == far;
            fit.devices.iter().filter(of).copied().collect()
        })
        .collect();
    beyond.sort_by_key(|side| std::cmp::Reverse(side.len()));
    let holds = |side: &BTreeSet<MacAddr>, inner: &BTreeSet<MacAddr>| inner.is_subset(side);
    let mut points = vec![Point::default()];
    for (at, side) in beyond.iter().enumerate() {
        let around = (0..at).rev().find(|other| holds(&beyond[*other], side));
        points.push(Point {
            up: Some(around.map_or(0, |other| other + 1)),
            beyond: known.is_some(),
            ..Point::default()
        });
    }
    for device in fit.devices.iter().copied().filter(settled) {
        let at = (0..beyond.len())
            .rev()
            .find(|side| beyond[*side].contains(&device));
        points[at.map_or(0, |side| side + 1)].near.push(device);
    }
    for point in &mut points {
        point.joined = surely(fit, &point.near);
        let joined = &point.joined;
        point.near.retain(|one| !joined.contains(one));
    }
    // Without an edge, a point is only where two devices surely meet.
    if points.len() == 1 && points[0].joined.is_empty() {
        points.clear();
    }
    points
}

/// The most of `devices` that are each surely at the same point as all the
/// others; none for one alone.
fn surely(fit: &Fit, devices: &[MacAddr]) -> Vec<MacAddr> {
    let together = |a: MacAddr, b: MacAddr| fit.verdict(a, b) == Verdict::Together;
    let from = |first: MacAddr| {
        let mut out = vec![first];
        for one in devices.iter().copied().filter(|one| *one != first) {
            if out.iter().all(|other| together(one, *other)) {
                out.push(one);
            }
        }
        out.sort_unstable();
        out
    };
    let most = devices.iter().map(|one| from(*one));
    let most = most.reduce(|a, b| if b.len() > a.len() { b } else { a });
    most.filter(|all| all.len() > 1).unwrap_or_default()
}

/// What the quickest answers of a device say of its cable.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Likely {
    /// It answers like a device with a cable.
    Cable,
    /// It answers slowly, as one without a cable does. So may a busy one.
    Air,
}

/// How much later than the quickest device of the same sender one with a
/// cable answers, at most, and one without at least, in microseconds.
const CABLE_WITHIN: f64 = 500.0;
const AIR_BEYOND: f64 = 1000.0;

/// What `later` says: how much later than the quickest device of the same
/// sender each reading of it was, in microseconds. None between the two, and
/// none without a reading.
#[must_use]
pub fn likely(later: &[f64]) -> Option<Likely> {
    let mut later = later.to_vec();
    later.sort_unstable_by(f64::total_cmp);
    let middle = *later.get(later.len() / 2)?;
    if middle < CABLE_WITHIN {
        Some(Likely::Cable)
    } else if middle > AIR_BEYOND {
        Some(Likely::Air)
    } else {
        None
    }
}
