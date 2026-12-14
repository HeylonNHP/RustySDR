use messages::{SampleRate, ScanThreshold};

use super::*;

const NOTHING: [Action; 0] = [];
const MS: Duration = Duration::from_millis(1);

fn mhz(mhz: f64) -> Frequency {
    Frequency::from_hz((mhz * 1e6).round() as u64).unwrap()
}

/// A frame of 1000 bins over 1 MHz at `center`, quiet but for peaks at the given frequencies.
fn frame(center: Frequency, peaks: &[Frequency]) -> SpectrumFrame {
    let mut bins_db = vec![-100.0; 1000];
    let lowest = center.hz() - 500_000;
    for peak in peaks {
        if let Some(offset) = peak.hz().checked_sub(lowest)
            && offset < 1_000_000
        {
            bins_db[(offset / 1000) as usize] = -40.0;
        }
    }
    SpectrumFrame {
        center,
        span: SampleRate::from_hz(1_000_000).unwrap(),
        bins_db,
    }
}

fn setup(mode: ScanMode, timing: ScanTiming) -> ScanSetup {
    ScanSetup {
        mode,
        step_hz: 25_000,
        threshold: ScanThreshold::from_db(-60.0).unwrap(),
        timing,
        excluded: Vec::new(),
    }
}

fn range(from: f64, to: f64) -> ScanMode {
    ScanMode::Range {
        from: mhz(from),
        to: mhz(to),
    }
}

/// A scanner, a clock, and what it has asked for.
struct Rig {
    scanner: Scanner,
    now: Instant,
    actions: Vec<Action>,
}

impl Rig {
    /// Reach 400 kHz either side of the centre.
    fn new(setup: &ScanSetup, center: Frequency) -> Self {
        let now = Instant::now();
        let mut actions = Vec::new();
        let scanner = Scanner::new(setup, 400_000, 12_500, center, now, &mut actions).unwrap();
        Self {
            scanner,
            now,
            actions,
        }
    }

    /// Advance the clock and tick; returns what the scanner asked for in this tick.
    fn tick(
        &mut self,
        after: Duration,
        frame: Option<&SpectrumFrame>,
        level: Option<f32>,
        open: bool,
    ) -> Vec<Action> {
        self.now += after;
        self.actions.clear();
        self.scanner.tick(
            Inputs {
                now: self.now,
                frame,
                level_db: level,
                squelch_open: open,
                squelch_db: -50.0,
            },
            &mut self.actions,
        );
        self.actions.clone()
    }
}

#[test]
fn it_starts_silent_and_looking() {
    let mut actions = Vec::new();
    let setup = setup(range(100.0, 100.3), ScanTiming::DEFAULT);
    Scanner::new(
        &setup,
        400_000,
        12_500,
        mhz(100.0),
        Instant::now(),
        &mut actions,
    )
    .unwrap();
    assert_eq!(
        actions,
        [Action::Silence(true), Action::Phase(ScanPhase::Looking)]
    );
}

#[test]
fn a_peak_is_checked_and_held_when_the_squelch_opens() {
    let setup = setup(range(99.8, 100.2), ScanTiming::DEFAULT);
    let mut rig = Rig::new(&setup, mhz(100.0));
    let peak = mhz(100.05);
    let f = frame(mhz(100.0), &[peak]);
    assert_eq!(rig.tick(MS, Some(&f), None, false), [Action::Station(peak)]);
    // Too soon to read the level.
    assert_eq!(rig.tick(MS, None, Some(-30.0), true), NOTHING);
    let actions = rig.tick(100 * MS, None, Some(-30.0), true);
    assert_eq!(
        actions,
        [
            Action::Silence(false),
            Action::Phase(ScanPhase::Holding(peak))
        ]
    );
}

#[test]
fn a_candidate_that_does_not_open_the_squelch_is_passed_over() {
    let setup = setup(range(99.8, 100.2), ScanTiming::DEFAULT);
    let mut rig = Rig::new(&setup, mhz(100.0));
    let (first, second) = (mhz(99.9), mhz(100.1));
    let f = frame(mhz(100.0), &[first, second]);
    assert_eq!(
        rig.tick(MS, Some(&f), None, false),
        [Action::Station(first)]
    );
    // Too weak: no phase change, the scan simply goes on with the next peak.
    assert_eq!(rig.tick(100 * MS, None, Some(-80.0), false), NOTHING);
    assert_eq!(
        rig.tick(MS, Some(&f), None, false),
        [Action::Station(second)]
    );
    // The first is left alone for a while, so it is not checked again at the next frame.
    assert_eq!(rig.tick(100 * MS, None, Some(-80.0), false), NOTHING);
    assert_eq!(rig.tick(MS, Some(&f), None, false), NOTHING);
}

#[test]
fn a_rejected_candidate_is_looked_at_again_later() {
    let setup = setup(range(99.8, 100.2), ScanTiming::DEFAULT);
    let mut rig = Rig::new(&setup, mhz(100.0));
    let peak = mhz(99.9);
    let f = frame(mhz(100.0), &[peak]);
    rig.tick(MS, Some(&f), None, false);
    rig.tick(100 * MS, None, Some(-80.0), false);
    assert_eq!(
        rig.tick(REJECT_FOR + MS, Some(&f), None, false),
        [Action::Station(peak)]
    );
}

#[test]
fn it_holds_while_open_then_waits_the_delay_and_goes_on() {
    let timing = ScanTiming::new(10, 2_000, None).unwrap();
    let setup = setup(range(99.8, 100.2), timing);
    let mut rig = Rig::new(&setup, mhz(100.0));
    let peak = mhz(100.0);
    let f = frame(mhz(100.0), &[peak]);
    rig.tick(MS, Some(&f), None, false);
    rig.tick(100 * MS, None, Some(-30.0), true);
    assert_eq!(rig.tick(5_000 * MS, None, Some(-30.0), true), NOTHING);
    assert_eq!(
        rig.tick(MS, None, Some(-80.0), false),
        [Action::Phase(ScanPhase::Waiting(peak))]
    );
    assert_eq!(rig.tick(1_900 * MS, None, None, false), NOTHING);
    assert_eq!(
        rig.tick(200 * MS, None, None, false),
        [Action::Silence(true), Action::Phase(ScanPhase::Looking)]
    );
}

#[test]
fn a_signal_coming_back_during_the_delay_is_held_again() {
    let setup = setup(range(99.8, 100.2), ScanTiming::DEFAULT);
    let mut rig = Rig::new(&setup, mhz(100.0));
    let peak = mhz(100.0);
    let f = frame(mhz(100.0), &[peak]);
    rig.tick(MS, Some(&f), None, false);
    rig.tick(100 * MS, None, Some(-30.0), true);
    rig.tick(MS, None, Some(-80.0), false);
    assert_eq!(
        rig.tick(500 * MS, None, Some(-30.0), true),
        [Action::Phase(ScanPhase::Holding(peak))]
    );
}

#[test]
fn it_does_not_stay_longer_than_the_maximum_hold() {
    let timing = ScanTiming::new(10, 2_000, Some(10_000)).unwrap();
    let setup = setup(range(99.8, 100.2), timing);
    let mut rig = Rig::new(&setup, mhz(100.0));
    let f = frame(mhz(100.0), &[mhz(100.0)]);
    rig.tick(MS, Some(&f), None, false);
    rig.tick(100 * MS, None, Some(-30.0), true);
    assert_eq!(rig.tick(9_000 * MS, None, Some(-30.0), true), NOTHING);
    assert_eq!(
        rig.tick(2_000 * MS, None, Some(-30.0), true),
        [Action::Silence(true), Action::Phase(ScanPhase::Looking)]
    );
    // And it is not picked straight up again.
    assert_eq!(rig.tick(MS, Some(&f), None, false), NOTHING);
}

#[test]
fn a_range_wider_than_the_view_is_covered_by_hops() {
    let setup = setup(range(100.0, 103.0), ScanTiming::DEFAULT);
    let mut rig = Rig::new(&setup, mhz(100.4));
    let quiet = |center| frame(center, &[]);
    // View is 100.0 to 100.8; nothing there, so the next stretch starts at 100.8 (the first
    // target after the view), and the centre is put above it.
    let first = rig.tick(MS, Some(&quiet(mhz(100.4))), None, false);
    let [Action::Hop { center, station }] = first[..] else {
        panic!("expected a hop, got {first:?}")
    };
    assert_eq!(station, mhz(100.825));
    assert_eq!(center, mhz(101.025));
    // Frames of the old centre, and the first of the new, say nothing.
    assert_eq!(rig.tick(MS, Some(&quiet(mhz(100.4))), None, false), NOTHING);
    assert_eq!(
        rig.tick(20 * MS, Some(&quiet(center)), None, false),
        NOTHING
    );
    let next = rig.tick(MS, Some(&quiet(center)), None, false);
    assert!(matches!(next[..], [Action::Hop { .. }]));
}

#[test]
fn a_peak_found_after_a_hop_is_checked() {
    let setup = setup(range(100.0, 103.0), ScanTiming::DEFAULT);
    let mut rig = Rig::new(&setup, mhz(100.4));
    let [Action::Hop { center, .. }] = rig.tick(MS, Some(&frame(mhz(100.4), &[])), None, false)[..]
    else {
        panic!("expected a hop")
    };
    let peak = mhz(101.2);
    let f = frame(center, &[peak]);
    rig.tick(20 * MS, Some(&f), None, false);
    assert_eq!(rig.tick(MS, Some(&f), None, false), [Action::Station(peak)]);
}

#[test]
fn the_pass_wraps_round_to_the_start() {
    let setup = setup(range(100.0, 100.5), ScanTiming::DEFAULT);
    let mut rig = Rig::new(&setup, mhz(100.25));
    // Everything is in view: no hops at all.
    for _ in 0..3 {
        assert_eq!(
            rig.tick(30 * MS, Some(&frame(mhz(100.25), &[])), None, false),
            NOTHING
        );
    }
}

#[test]
fn only_the_listed_channels_are_looked_at() {
    let channels = ScanMode::Channels(vec![mhz(100.3), mhz(100.1), mhz(100.1)]);
    let setup = setup(channels, ScanTiming::DEFAULT);
    let mut rig = Rig::new(&setup, mhz(100.2));
    // A strong signal on a frequency that is not listed is ignored.
    let unlisted = frame(mhz(100.2), &[mhz(100.2)]);
    assert_eq!(rig.tick(MS, Some(&unlisted), None, false), NOTHING);
    let listed = frame(mhz(100.2), &[mhz(100.3), mhz(100.1)]);
    // In ascending order, whatever order they were given in.
    assert_eq!(
        rig.tick(MS, Some(&listed), None, false),
        [Action::Station(mhz(100.1))]
    );
}

#[test]
fn an_excluded_frequency_is_never_stopped_on() {
    let mut setup = setup(range(99.8, 100.2), ScanTiming::DEFAULT);
    // Off the 25 kHz grid, but within half a step of 99.9 MHz.
    setup.excluded = vec![mhz(99.905)];
    let mut rig = Rig::new(&setup, mhz(100.0));
    let (excluded, other) = (mhz(99.9), mhz(100.1));
    let f = frame(mhz(100.0), &[excluded, other]);
    assert_eq!(
        rig.tick(MS, Some(&f), None, false),
        [Action::Station(other)]
    );
    // Passed over on every look, not only the first.
    rig.tick(100 * MS, None, Some(-80.0), false);
    let only_excluded = frame(mhz(100.0), &[excluded]);
    assert_eq!(rig.tick(MS, Some(&only_excluded), None, false), NOTHING);
}

#[test]
fn an_excluded_channel_is_never_stopped_on() {
    let channels = ScanMode::Channels(vec![mhz(100.1), mhz(100.3)]);
    let mut setup = setup(channels, ScanTiming::DEFAULT);
    setup.excluded = vec![mhz(100.1)];
    let mut rig = Rig::new(&setup, mhz(100.2));
    let f = frame(mhz(100.2), &[mhz(100.1), mhz(100.3)]);
    assert_eq!(
        rig.tick(MS, Some(&f), None, false),
        [Action::Station(mhz(100.3))]
    );
}

#[test]
fn an_exclusion_halfway_between_steps_takes_neither() {
    let mut setup = setup(range(99.8, 100.2), ScanTiming::DEFAULT);
    setup.excluded = vec![mhz(100.0125)];
    let rig = Rig::new(&setup, mhz(100.0));
    assert!(!rig.scanner.excluded(100_000_000));
    assert!(!rig.scanner.excluded(100_025_000));
}

#[test]
fn a_scan_picks_up_after_the_last_hit() {
    let setup = setup(range(99.8, 100.2), ScanTiming::new(10, 0, None).unwrap());
    let mut rig = Rig::new(&setup, mhz(100.0));
    let (first, second) = (mhz(99.9), mhz(100.1));
    let f = frame(mhz(100.0), &[first, second]);
    rig.tick(MS, Some(&f), None, false);
    rig.tick(100 * MS, None, Some(-30.0), true);
    rig.tick(MS, None, None, false);
    rig.tick(MS, None, None, false);
    // After the first signal ends the second comes next, not the first again.
    assert_eq!(
        rig.tick(MS, Some(&f), None, false),
        [Action::Station(second)]
    );
}

#[test]
fn a_frame_of_another_centre_is_ignored() {
    let setup = setup(range(99.8, 100.2), ScanTiming::DEFAULT);
    let mut rig = Rig::new(&setup, mhz(100.0));
    let elsewhere = frame(mhz(90.0), &[mhz(99.9)]);
    assert_eq!(rig.tick(MS, Some(&elsewhere), None, false), NOTHING);
}

#[test]
fn the_peak_search_stays_inside_the_frame() {
    let f = frame(mhz(100.0), &[mhz(100.2)]);
    assert!(peak_db(&f, 100_200_000, 12_500) > -60.0);
    assert!(peak_db(&f, 100_300_000, 12_500) < -60.0);
    assert_eq!(peak_db(&f, 90_000_000, 12_500), f32::NEG_INFINITY);
    assert_eq!(peak_db(&f, 110_000_000, 12_500), f32::NEG_INFINITY);
    // A target on the very edge still looks at the bins that exist.
    assert!(peak_db(&f, 99_500_000, 25_000) < -60.0);
}
