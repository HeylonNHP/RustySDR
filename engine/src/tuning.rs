//! Where the radio's centre goes as the station or the centre is moved (answers BE and BF in
//! `docs/DSP_ARCH_DECISIONS.md`).
//!
//! The centre stays put while the whole channel fits in the usable part of the captured band,
//! and moves only when it has to.

use messages::{ChannelWidth, Frequency, SampleRate};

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

/// The furthest the station may be from the centre with its whole channel usable.
fn reach_hz(rate: SampleRate, width: ChannelWidth) -> u64 {
    (u64::from(rate.hz()) * USABLE.0 / USABLE.1).saturating_sub(u64::from(width.hz()) / 2)
}

/// A tuning with the centre placed for `station`, or `None` if the centre would be below zero.
pub fn place(station: Frequency, rate: SampleRate, width: ChannelWidth) -> Option<Tuning> {
    let offset = u64::from(rate.hz() / PLACE_FRACTION).min(reach_hz(rate, width));
    let center = Frequency::from_hz(station.hz().checked_sub(offset)?)?;
    Some(Tuning { center, station })
}

/// Tune to `station`, keeping the centre if the channel still fits. `None` if it cannot be
/// received at all.
pub fn tune_station(
    now: Tuning,
    station: Frequency,
    rate: SampleRate,
    width: ChannelWidth,
) -> Option<Tuning> {
    if station.hz().abs_diff(now.center.hz()) <= reach_hz(rate, width) {
        Some(Tuning { station, ..now })
    } else {
        place(station, rate, width)
    }
}

/// Move the centre. A station that would no longer fit comes along, to the nearest frequency
/// that does.
pub fn move_center(
    now: Tuning,
    center: Frequency,
    rate: SampleRate,
    width: ChannelWidth,
) -> Tuning {
    let reach = reach_hz(rate, width);
    let lowest = center.hz().saturating_sub(reach).max(1);
    let highest = center.hz().saturating_add(reach).max(lowest);
    let station = now.station.hz().clamp(lowest, highest);
    Tuning {
        center,
        station: Frequency::from_hz(station).unwrap_or(center),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn f(hz: u64) -> Frequency {
        Frequency::from_hz(hz).expect("frequency")
    }

    fn rate() -> SampleRate {
        SampleRate::from_hz(2_048_000).expect("rate")
    }

    const WIDE: ChannelWidth = ChannelWidth::WIDE_200_KHZ;
    /// 40% of 2.048 MHz less half of 200 kHz.
    const REACH: u64 = 719_200;

    fn at_100_mhz() -> Tuning {
        place(f(100_000_000), rate(), WIDE).expect("tuning")
    }

    #[test]
    fn a_station_is_placed_an_eighth_of_the_rate_above_the_centre() {
        let tuning = at_100_mhz();
        assert_eq!(tuning.center, f(99_744_000));
        assert_eq!(tuning.offset_hz(), 256_000);
    }

    #[test]
    fn the_centre_stays_while_the_channel_fits() {
        let now = at_100_mhz();
        for station in [now.center.hz() - REACH, now.center.hz() + REACH] {
            let tuned = tune_station(now, f(station), rate(), WIDE).expect("tuning");
            assert_eq!(tuned.center, now.center, "station {station}");
            assert_eq!(tuned.station, f(station));
        }
    }

    #[test]
    fn the_centre_jumps_when_the_channel_would_not_fit() {
        let now = at_100_mhz();
        for station in [now.center.hz() - REACH - 1, now.center.hz() + REACH + 1] {
            let tuned = tune_station(now, f(station), rate(), WIDE).expect("tuning");
            assert_eq!(tuned.offset_hz(), 256_000);
            assert_eq!(tuned.station, f(station));
        }
    }

    #[test]
    fn moving_the_centre_takes_the_station_along_only_when_needed() {
        let now = at_100_mhz();
        let near = move_center(now, f(99_900_000), rate(), WIDE);
        assert_eq!(near.station, now.station);
        let up = move_center(now, f(105_000_000), rate(), WIDE);
        assert_eq!(up.station, f(105_000_000 - REACH));
        let down = move_center(now, f(90_000_000), rate(), WIDE);
        assert_eq!(down.station, f(90_000_000 + REACH));
    }

    #[test]
    fn frequencies_near_zero_do_not_overflow() {
        assert_eq!(place(f(1_000), rate(), WIDE), None);
        let low = move_center(at_100_mhz(), f(1_000), rate(), WIDE);
        assert_eq!(low.station, f(1_000 + REACH));
    }

    #[test]
    fn a_channel_wider_than_the_usable_band_sits_on_the_centre() {
        let narrow_rate = SampleRate::from_hz(230_000).expect("rate");
        let tuning = place(f(100_000_000), narrow_rate, WIDE).expect("tuning");
        assert_eq!(tuning.offset_hz(), 0);
    }
}
