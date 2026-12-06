use super::*;

#[test]
fn samples_short_of_the_clock_or_dropped_inside_count_as_losing() {
    let start = Instant::now();
    let at = |seconds| start + Duration::from_secs(seconds);
    let mut flow = Flow::start(start);
    // The first second is not judged, however few arrive.
    assert_eq!(flow.update(at(1), 10, 0, 1_000), None);
    assert_eq!(flow.update(at(2), 20, 0, 1_000), None);
    assert_eq!(flow.update(at(3), 2_000, 0, 1_000), None);
    // 1900 of 2000.
    assert_eq!(flow.update(at(5), 3_900, 0, 1_000), Some(true));
    assert_eq!(flow.update(at(7), 5_890, 0, 1_000), Some(false));
    // All arrived, but some were dropped on the way to the demodulator.
    assert_eq!(flow.update(at(9), 7_890, 5, 1_000), Some(true));
    assert_eq!(flow.update(at(11), 9_890, 5, 1_000), Some(false));
}
