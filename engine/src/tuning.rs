//! Where the radio's centre goes as the station or the centre is moved (answers BE and BF in
//! `docs/DSP_ARCH_DECISIONS.md`).
//!
//! The centre stays put while the whole channel fits in the usable part of the captured band,
//! and moves only when it has to.

use messages::{ChannelWidth, Frequency, SampleRate, TunerBandwidth};

use crate::demod::usable_width_hz;

/// The usable part of the captured band reaches this fraction of the sample rate either side of
/// the centre, as numerator and denominator: 40%, so 80% of the band in all. A receiver's
/// filters roll off towards the edges, so the last tenth on each side is left alone.
const USABLE: (u64, u64) = (2, 5);

/// A station placed by a jump sits this fraction of the sample rate above the centre, clear of
/// the spike many receivers make there. The same place `--listen` uses.
const PLACE_FRACTION: u32 = 8;

/// The radio's centre and the station being received.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Tuning {
    pub center: Frequency,
    pub station: Frequency,
}

impl Tuning {
    /// How far the station is above the centre, in hertz.
    pub fn offset_hz(self) -> i64 {
        // Frequencies are far below `i64::MAX`.
        self.station.hz().cast_signed() - self.center.hz().cast_signed()
    }
}

/// What the radio captures: its sample rate, and the tuner's filter if that has been set.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Capture {
    pub rate: SampleRate,
    pub filter: Option<TunerBandwidth>,
}

impl From<SampleRate> for Capture {
    fn from(rate: SampleRate) -> Self {
        Self { rate, filter: None }
    }
}

/// The furthest the station may be from the centre with its whole channel usable, and inside
/// the tuner's filter, which is centred there too.
pub fn reach_hz(capture: Capture, width: ChannelWidth) -> u64 {
    let mut half = u64::from(capture.rate.hz()) * USABLE.0 / USABLE.1;
    if let Some(filter) = capture.filter {
        half = half.min(u64::from(filter.hz()) / 2);
    }
    let width = usable_width_hz(capture.rate.hz(), width.hz());
    half.saturating_sub(u64::from(width) / 2)
}

/// A tuning with the centre placed for `station`, or `None` if the centre would be below zero.
pub fn place(station: Frequency, capture: Capture, width: ChannelWidth) -> Option<Tuning> {
    let offset = u64::from(capture.rate.hz() / PLACE_FRACTION).min(reach_hz(capture, width));
    let center = Frequency::from_hz(station.hz().checked_sub(offset)?)?;
    Some(Tuning { center, station })
}

/// Tune to `station`, keeping the centre if the channel still fits. `None` if it cannot be
/// received at all.
pub fn tune_station(
    now: Tuning,
    station: Frequency,
    capture: Capture,
    width: ChannelWidth,
) -> Option<Tuning> {
    if station.hz().abs_diff(now.center.hz()) <= reach_hz(capture, width) {
        Some(Tuning { station, ..now })
    } else {
        place(station, capture, width)
    }
}

/// Move the centre. A station that would no longer fit comes along, to the nearest frequency
/// that does.
pub fn move_center(
    now: Tuning,
    center: Frequency,
    capture: Capture,
    width: ChannelWidth,
) -> Tuning {
    let reach = reach_hz(capture, width);
    let lowest = center.hz().saturating_sub(reach).max(1);
    let highest = center.hz().saturating_add(reach).max(lowest);
    let station = now.station.hz().clamp(lowest, highest);
    Tuning {
        center,
        station: Frequency::from_hz(station).unwrap_or(center),
    }
}

#[cfg(test)]
mod tests;
