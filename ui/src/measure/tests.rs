use super::*;

fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

/// A clock that has used a quarter of a second more each time it is asked.
fn run(seconds: u64) -> Measure {
    let mut used = Duration::ZERO;
    Measure {
        length: Duration::from_secs(seconds),
        cpu: Box::new(move || {
            used += ms(250);
            Some(used)
        }),
    }
}

/// Drive the meter with ten pictures a second until it says it is over.
fn drive(meter: &mut Meter, start: Instant, stall: std::ops::Range<u64>) -> u64 {
    for step in 1..1_000 {
        let now = start + ms(step * 100);
        if !stall.contains(&step) {
            meter.picture(now, ms(2));
        }
        meter.counts(Counts {
            captured: step,
            ..Counts::default()
        });
        if meter.poll(now) {
            return step;
        }
    }
    panic!("the run never ended");
}

#[test]
fn a_run_settles_then_counts_for_its_length() {
    let start = Instant::now();
    let mut meter = Meter::new(start);
    meter.measure(run(20), start);
    let ended = drive(&mut meter, start, 0..0);
    // The first picture, five seconds of settling, then twenty measured.
    assert_eq!(ended, 1 + 50 + 200);
    let report = meter.report().expect("a report");
    assert!(report.complete);
    assert_eq!(report.measured, Duration::from_secs(20));
    assert_eq!(report.pictures, 200);
    assert_eq!(report.cpu, Some(ms(250)));
    assert_eq!(report.longest_at_five, 20);
    assert!((report.lowest_per_second - 10.0).abs() < 0.01);
    assert_eq!(report.draw_mean, ms(2));
    assert_eq!(report.end.captured - report.begin.captured, 200);
}

#[test]
fn a_stall_shows_in_the_slowest_second() {
    let start = Instant::now();
    let mut meter = Meter::new(start);
    meter.measure(run(20), start);
    // Nothing for three seconds, starting about five seconds into the measuring.
    drive(&mut meter, start, 101..131);
    let report = meter.report().expect("a report");
    assert!(report.lowest_per_second < 1.0);
    assert!(report.longest_at_five < 20);
}

#[test]
fn the_report_says_how_the_waterfall_was_drawn() {
    let start = Instant::now();
    let drawn = |new_rows_only: bool, change_at: Option<u64>| {
        let mut meter = Meter::new(start);
        meter.new_rows_only(new_rows_only);
        meter.measure(run(2), start);
        for step in 1..100 {
            let now = start + ms(step * 100);
            if change_at == Some(step) {
                meter.new_rows_only(!new_rows_only);
            }
            meter.picture(now, ms(1));
            if meter.poll(now) {
                break;
            }
        }
        meter.report().expect("a report").drawing
    };
    assert_eq!(drawn(false, None), Drawing::Everything);
    assert_eq!(drawn(true, None), Drawing::NewRows);
    // Changed before measuring began, then during it.
    assert_eq!(drawn(false, Some(10)), Drawing::NewRows);
    assert_eq!(drawn(false, Some(60)), Drawing::Mixed);
}

#[test]
fn a_failed_start_or_no_pictures_ends_the_run_incomplete() {
    let start = Instant::now();
    let mut meter = Meter::new(start);
    meter.measure(run(20), start);
    meter.error("The radio is busy.");
    assert!(meter.poll(start + ms(100)));
    assert!(!meter.report().expect("a report").complete);

    let mut meter = Meter::new(start);
    meter.measure(run(20), start);
    assert!(!meter.poll(start + ms(19_999)));
    assert!(meter.poll(start + PATIENCE));
    assert!(!meter.report().expect("a report").complete);
}

#[test]
fn an_ordinary_run_has_no_report_and_never_closes_the_window() {
    let start = Instant::now();
    let mut meter = Meter::new(start);
    meter.picture(start, ms(1));
    assert!(!meter.poll(start + Duration::from_secs(600)));
    assert_eq!(meter.report(), None);
}
