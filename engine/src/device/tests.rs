use super::*;

fn info(id: &str) -> DeviceInfo {
    DeviceInfo {
        id: DeviceId(id.into()),
        name: id.into(),
    }
}

#[test]
fn blocks_hold_about_sixteen_milliseconds_at_most() {
    let at = |hz| block_samples(SampleRate::from_hz(hz).expect("rate"));
    assert_eq!(at(250_000), 3_840);
    assert_eq!(at(1_024_000), 16_384);
    assert_eq!(at(2_048_000), BLOCK_SAMPLES);
    assert_eq!(at(3_200_000), BLOCK_SAMPLES);
    assert_eq!(at(1), 256);
}

#[test]
fn a_device_is_chosen_only_when_there_is_one() {
    assert!(only_device(&[]).is_none());
    assert_eq!(only_device(&[info("a")]), Some(&info("a")));
    assert!(only_device(&[info("a"), info("b")]).is_none());
}

#[test]
fn gain_snaps_to_the_nearest_step() {
    let steps = [0, 9, 14, 496].map(Gain::from_tenths_db);
    let nearest = |tenths| nearest_gain(&steps, Gain::from_tenths_db(tenths));
    assert_eq!(nearest(10), Some(Gain::from_tenths_db(9)));
    assert_eq!(nearest(1000), Some(Gain::from_tenths_db(496)));
    assert_eq!(nearest(-50), Some(Gain::from_tenths_db(0)));
    assert_eq!(nearest_gain(&[], Gain::default()), None);
}

#[test]
fn bytes_become_samples_between_minus_one_and_one() {
    let mut out = vec![Complex32::new(9.0, 9.0)];
    samples_from_u8(&[0, 255, 255, 0, 7], &mut out);
    assert_eq!(out, [Complex32::new(-1.0, 1.0), Complex32::new(1.0, -1.0)]);
}

#[test]
fn an_unknown_device_is_an_error() {
    let error = open(&DeviceId("nothing".into())).unwrap_err();
    assert!(matches!(error, DeviceError::NotFound { .. }));
}
