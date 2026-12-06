use super::*;

fn frequency(hz: u64) -> Frequency {
    Frequency::from_hz(hz).expect("frequency")
}

fn rate(hz: u32) -> SampleRate {
    SampleRate::from_hz(hz).expect("rate")
}

#[test]
fn the_radio_is_tuned_an_eighth_of_the_rate_below_the_station() {
    let (center, offset) = tuning(frequency(100_100_000), rate(2_048_000)).expect("tuning");
    assert_eq!(offset, 256_000);
    assert_eq!(center.hz(), 99_844_000);
    let (center, offset) = tuning(frequency(100_100_000), rate(2_400_000)).expect("tuning");
    assert_eq!((center.hz(), offset), (99_800_000, 300_000));
}

#[test]
fn a_station_too_near_zero_cannot_be_tuned() {
    assert!(matches!(
        tuning(frequency(100_000), rate(2_048_000)),
        Err(RunnerError::OutOfRange { .. })
    ));
}
