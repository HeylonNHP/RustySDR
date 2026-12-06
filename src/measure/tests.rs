use messages::Counts;

use super::*;

#[test]
fn processor_time_is_read_past_a_name_with_spaces_and_brackets() {
    let stat = "12 (a b) c) S 1 2 3 4 5 6 7 8 9 10 250 50 0 0 20 0";
    assert_eq!(cpu_time_in(stat), Some(Duration::from_secs(3)));
    assert_eq!(cpu_time_in("nonsense"), None);
}

#[test]
fn the_record_judges_losses_and_gives_processor_use() {
    let receiver = Receiver {
        sample_rate_hz: 1_000,
        filter_hz: None,
        delay_ms: None,
        mode: DemodMode::FmWide,
        frequency_hz: 100_000_000,
        frames_per_second: 30,
        waterfall: true,
    };
    let counts = |seconds: u64, captured| Counts {
        since_start: Duration::from_secs(seconds),
        captured,
        ..Counts::default()
    };
    let mut report = ui::Report {
        complete: true,
        measured: Duration::from_secs(10),
        cpu: Some(Duration::from_secs(5)),
        pictures: 300,
        begin: counts(5, 5_000),
        end: counts(15, 15_000),
        ..ui::Report::default()
    };
    let good = render(&report, &Opened::default(), &receiver, "a machine");
    assert!(good.contains("50.0% of one core"), "{good}");
    assert!(good.contains("30.0 a second"), "{good}");
    assert!(good.contains("everything at each update"), "{good}");
    assert!(good.contains("Delay: none"), "{good}");
    assert!(good.contains("sound: yes"), "{good}");

    // A tenth of the samples never came from the radio.
    report.end.captured = 14_000;
    let short = render(&report, &Opened::default(), &receiver, "a machine");
    assert!(short.contains("90.0% of the rate"), "{short}");
    assert!(short.contains("sound: NO"), "{short}");

    // Everything arrived, but the sound ran out once.
    report.end.captured = 15_000;
    report.end.underruns = 1;
    let gappy = render(&report, &Opened::default(), &receiver, "a machine");
    assert!(gappy.contains("sound: NO"), "{gappy}");
}
