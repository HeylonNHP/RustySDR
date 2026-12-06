use super::*;
use crate::dsp::test_util::{component, tone};

const RATE: f64 = 48_000.0;

/// The level of a tone at `hz` after the filter, in dB.
fn level_db(hz: f64) -> f64 {
    let mut filter = SidebandFilter::new(RATE, 0.0, 5_000.0, 300.0, 80.0, 1_440);
    let mut out = Vec::new();
    filter.process(&tone(hz, RATE, 1.0, 0, 48_000), &mut out);
    let settled = &out[8_000..32_000];
    20.0 * component(settled, hz, RATE).max(1e-12).log10()
}

#[test]
fn one_side_passes_and_its_mirror_is_removed() {
    for hz in [400.0, 2_500.0, 4_600.0] {
        assert!(level_db(hz).abs() < 0.1, "{hz}: {}", level_db(hz));
        assert!(level_db(-hz) < -70.0, "-{hz}: {}", level_db(-hz));
    }
    // Half way down at the edges.
    assert!((level_db(0.0) + 6.02).abs() < 0.2, "{}", level_db(0.0));
}
