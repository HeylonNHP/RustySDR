use super::*;

fn mhz(mhz: f64) -> Frequency {
    Frequency::from_hz((mhz * 1e6) as u64).unwrap()
}

fn setup(mode: ScanMode, step_hz: u32) -> ScanSetup {
    ScanSetup {
        mode,
        step_hz,
        threshold: ScanThreshold::DEFAULT,
        timing: ScanTiming::DEFAULT,
        excluded: Vec::new(),
    }
}

#[test]
fn a_range_counts_both_ends() {
    let range = ScanMode::Range {
        from: mhz(100.0),
        to: mhz(100.1),
    };
    assert_eq!(setup(range, 25_000).steps(), Some(5));
}

#[test]
fn a_range_that_cannot_be_scanned_has_no_step_count() {
    let backwards = ScanMode::Range {
        from: mhz(101.0),
        to: mhz(100.0),
    };
    assert_eq!(setup(backwards, 25_000).steps(), None);
    let range = ScanMode::Range {
        from: mhz(100.0),
        to: mhz(101.0),
    };
    assert_eq!(setup(range.clone(), 0).steps(), None);
    assert_eq!(setup(range, 1).steps(), None, "a million and one steps");
    assert_eq!(setup(ScanMode::Channels(Vec::new()), 0).steps(), None);
}

#[test]
fn a_channel_list_counts_its_channels() {
    let list = ScanMode::Channels(vec![mhz(121.5), mhz(122.8)]);
    assert_eq!(setup(list, 0).steps(), Some(2));
}

#[test]
fn threshold_and_timing_reject_nonsense() {
    assert!(ScanThreshold::from_db(f32::NAN).is_none());
    assert!(ScanThreshold::from_db(1.0).is_none());
    assert!(ScanThreshold::from_db(-141.0).is_none());
    assert_eq!(ScanThreshold::from_db(-60.0), Some(ScanThreshold::DEFAULT));
    assert!(ScanTiming::new(1_001, 0, None).is_none());
    assert!(ScanTiming::new(0, 30_001, None).is_none());
    assert!(ScanTiming::new(0, 0, Some(0)).is_none());
    assert_eq!(ScanTiming::new(10, 2_000, None), Some(ScanTiming::DEFAULT));
}
