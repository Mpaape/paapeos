//! The rings of [`MeasureHistory`](paapeos_core::ports::MeasureHistory),
//! as both stores keep them: the number of the slot being filled (4 bytes),
//! how many values it has had (2), then 4 bytes a slot. A slot nothing was
//! recorded in holds a NaN.

use paapeos_core::ports::{Measure, Resolution, MEASURE_KEPT_SECONDS};

/// The bytes before the slots.
const HEAD: usize = 6;

/// A measure as the byte a series is filed under: never change one.
pub(crate) fn measure_code(measure: Measure) -> u8 {
    match measure {
        Measure::Processor => 0,
        Measure::Memory => 1,
        Measure::Disk => 2,
        Measure::Temperature => 3,
        Measure::Used => 4,
        Measure::Response => 5,
        Measure::Received => 6,
        Measure::Sent => 7,
    }
}

/// A resolution as the byte a series is filed under.
pub(crate) fn resolution_code(resolution: Resolution) -> u8 {
    match resolution {
        Resolution::Quarter => 0,
        Resolution::Day => 1,
    }
}

fn slot_of(at: u64, resolution: Resolution) -> u32 {
    u32::try_from(at / resolution.seconds()).unwrap_or(u32::MAX)
}

/// The slot being filled and how many values it has had. `None` for bytes
/// that are no ring of this resolution.
fn head(ring: &[u8], resolution: Resolution) -> Option<(u32, u16)> {
    if ring.len() != HEAD + 4 * resolution.slots() {
        return None;
    }
    let last = u32::from_le_bytes(ring[..4].try_into().ok()?);
    let count = u16::from_le_bytes(ring[4..HEAD].try_into().ok()?);
    Some((last, count))
}

/// Where the slot numbered `slot` is in the ring.
fn place(slot: u32, resolution: Resolution) -> std::ops::Range<usize> {
    let start = HEAD + 4 * (slot as usize % resolution.slots());
    start..start + 4
}

fn value_at(ring: &[u8], slot: u32, resolution: Resolution) -> f32 {
    let mut bytes = [0; 4];
    bytes.copy_from_slice(&ring[place(slot, resolution)]);
    f32::from_le_bytes(bytes)
}

fn empty(slot: u32, resolution: Resolution) -> Vec<u8> {
    let mut ring = Vec::with_capacity(HEAD + 4 * resolution.slots());
    ring.extend_from_slice(&slot.to_le_bytes());
    ring.extend_from_slice(&0u16.to_le_bytes());
    for _ in 0..resolution.slots() {
        ring.extend_from_slice(&f32::NAN.to_le_bytes());
    }
    ring
}

/// The ring with `value`, read at `at`, in the mean of its slot; `None` when
/// the value is left out, being no number or older than the slot being
/// filled.
pub(crate) fn add(
    ring: Option<&[u8]>,
    resolution: Resolution,
    at: u64,
    value: f32,
) -> Option<Vec<u8>> {
    if !value.is_finite() {
        return None;
    }
    let slot = slot_of(at, resolution);
    // A clock set back by the whole ring or more starts it again.
    let kept = ring.and_then(|ring| {
        let (last, count) = head(ring, resolution)?;
        let a_ring_ahead = last.saturating_sub(slot) as usize >= resolution.slots();
        (!a_ring_ahead).then_some((ring.to_vec(), last, count))
    });
    let (mut ring, last, mut count) = kept.unwrap_or_else(|| (empty(slot, resolution), slot, 0));
    if slot < last {
        return None;
    }
    if slot > last {
        // What was passed over had no reading, and neither has this one yet.
        let passed = (slot - last).min(resolution.slots() as u32);
        for passed in slot - passed + 1..=slot {
            ring[place(passed, resolution)].copy_from_slice(&f32::NAN.to_le_bytes());
        }
        count = 0;
    }
    count = count.saturating_add(1);
    let mean = match count {
        1 => value,
        _ => {
            let mean = value_at(&ring, slot, resolution);
            mean + (value - mean) / f32::from(count)
        }
    };
    ring[..4].copy_from_slice(&slot.to_le_bytes());
    ring[4..HEAD].copy_from_slice(&count.to_le_bytes());
    ring[place(slot, resolution)].copy_from_slice(&mean.to_le_bytes());
    Some(ring)
}

/// The slots that end with the one of `at`, oldest first.
pub(crate) fn read(ring: Option<&[u8]>, resolution: Resolution, at: u64) -> Vec<Option<f32>> {
    let slots = resolution.slots() as u32;
    let now = slot_of(at, resolution);
    let ring = ring.and_then(|ring| Some((ring, head(ring, resolution)?.0)));
    (0..slots)
        .map(|back| {
            let (ring, last) = ring?;
            let slot = now.checked_sub(slots - 1 - back)?;
            // The ring holds the slots up to the last, one turn back.
            if slot > last || last - slot >= slots {
                return None;
            }
            Some(value_at(ring, slot, resolution)).filter(|value| value.is_finite())
        })
        .collect()
}

/// Whether nothing was recorded in this ring of days for long enough to
/// forget its series.
pub(crate) fn stale(days: &[u8], now: u64) -> bool {
    let kept = MEASURE_KEPT_SECONDS / Resolution::Day.seconds();
    head(days, Resolution::Day).is_none_or(|(last, _)| {
        u64::from(slot_of(now, Resolution::Day).saturating_sub(last)) > kept
    })
}
