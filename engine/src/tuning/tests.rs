use super::*;

#[test]
fn a_narrow_filter_or_a_low_rate_keeps_the_station_near_the_centre() {
    let station = Frequency::from_hz(100_000_000).expect("frequency");
    let offset = |capture| {
        place(station, capture, ChannelWidth::WIDE_200_KHZ)
            .expect("placed")
            .offset_hz()
    };
    let usual = Capture::from(SampleRate::from_hz(2_048_000).expect("rate"));
    assert_eq!(offset(usual), 256_000);
    let filtered = |hz| Capture {
        filter: TunerBandwidth::from_hz(hz),
        ..usual
    };
    assert_eq!(offset(filtered(350_000)), 75_000);
    assert_eq!(offset(filtered(100_000)), 0);
    let low = SampleRate::from_hz(250_000).expect("rate");
    // The channel fills the usable band, so the station sits on the centre.
    assert_eq!(offset(low.into()), 0);
}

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
    place(f(100_000_000), rate().into(), WIDE).expect("tuning")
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
        let tuned = tune_station(now, f(station), rate().into(), WIDE).expect("tuning");
        assert_eq!(tuned.center, now.center, "station {station}");
        assert_eq!(tuned.station, f(station));
    }
}

#[test]
fn the_centre_jumps_when_the_channel_would_not_fit() {
    let now = at_100_mhz();
    for station in [now.center.hz() - REACH - 1, now.center.hz() + REACH + 1] {
        let tuned = tune_station(now, f(station), rate().into(), WIDE).expect("tuning");
        assert_eq!(tuned.offset_hz(), 256_000);
        assert_eq!(tuned.station, f(station));
    }
}

#[test]
fn moving_the_centre_takes_the_station_along_only_when_needed() {
    let now = at_100_mhz();
    let near = move_center(now, f(99_900_000), rate().into(), WIDE);
    assert_eq!(near.station, now.station);
    let up = move_center(now, f(105_000_000), rate().into(), WIDE);
    assert_eq!(up.station, f(105_000_000 - REACH));
    let down = move_center(now, f(90_000_000), rate().into(), WIDE);
    assert_eq!(down.station, f(90_000_000 + REACH));
}

#[test]
fn frequencies_near_zero_do_not_overflow() {
    assert_eq!(place(f(1_000), rate().into(), WIDE), None);
    let low = move_center(at_100_mhz(), f(1_000), rate().into(), WIDE);
    assert_eq!(low.station, f(1_000 + REACH));
}

#[test]
fn a_channel_wider_than_the_usable_band_sits_on_the_centre() {
    let filtered = Capture {
        filter: TunerBandwidth::from_hz(150_000),
        ..rate().into()
    };
    let tuning = place(f(100_000_000), filtered, WIDE).expect("tuning");
    assert_eq!(tuning.offset_hz(), 0);
}
