use messages::{ScanEnd, ScanReport};

use super::*;
use crate::view_model::tests::state;

fn mhz(text: &str) -> Frequency {
    parse_mhz(text).expect("frequency")
}

fn running_model() -> ViewModel {
    let mut model = ViewModel::default();
    model.apply(Event::State(state(true, Some("r0"))));
    model
}

use messages::Event;

#[test]
fn a_range_becomes_a_scan_with_the_main_windows_step() {
    let mut model = running_model();
    model.choose_step(6);
    let step = STEPS_HZ[6];
    model.scanner_edited(true, "100", "100.1", -70.0, "10", "2", "");
    let setup = model.scan_setup().expect("a scan");
    assert_eq!(i64::from(setup.step_hz), step);
    assert_eq!(
        setup.mode,
        ScanMode::Range {
            from: mhz("100"),
            to: mhz("100.1")
        }
    );
    assert_eq!(setup.threshold.db(), -70.0);
    assert_eq!(setup.timing.resume_ms(), 2_000);
    assert_eq!(setup.timing.max_hold_ms(), None);
    assert!(model.scan_size_text().contains("steps in a pass"));
}

#[test]
fn bad_boxes_are_said_in_words_and_start_nothing() {
    let mut model = running_model();
    model.scanner_edited(true, "x", "100", -60.0, "10", "2", "");
    assert!(model.scan_toggle().is_none());
    assert!(model.scanner().message.contains("From"));
    model.scanner_edited(true, "101", "100", -60.0, "10", "2", "");
    assert!(model.scan_setup().unwrap_err().contains("backwards"));
    model.scanner_edited(true, "100", "101", -60.0, "ten", "2", "");
    assert!(model.scan_setup().unwrap_err().contains("Settle"));
    model.scanner_edited(true, "100", "101", -60.0, "10", "2", "90000");
    assert!(model.scan_setup().unwrap_err().contains("too long"));
    model.scanner_edited(true, "100", "101", -60.0, "10", "2", "20");
    assert_eq!(
        model.scan_setup().expect("ok").timing.max_hold_ms(),
        Some(20_000)
    );
}

#[test]
fn the_button_starts_and_then_stops_a_scan_and_tuning_is_locked_meanwhile() {
    let mut model = running_model();
    model.scanner_edited(true, "100", "100.1", -60.0, "10", "2", "");
    assert!(matches!(model.scan_toggle(), Some(Command::StartScan(_))));
    model.apply(Event::Scan(ScanReport {
        phase: ScanPhase::Looking,
        reason: None,
    }));
    assert!(model.scanning());
    assert_eq!(model.scan_toggle(), Some(Command::StopScan));
    assert!(
        model
            .submit(crate::view_model::Target::Station, "101")
            .is_none()
    );
    assert!(model.step(crate::view_model::Target::Station, 1).is_none());
    assert!(model.click(0.5).is_none());
    assert!(model.status().starts_with("Scanning."));
    model.apply(Event::Scan(ScanReport {
        phase: ScanPhase::Stopped,
        reason: Some(ScanEnd::Tuned),
    }));
    assert!(!model.scanning());
    assert!(model.scanner().message.contains("tuned"));
    assert!(model.step(crate::view_model::Target::Station, 1).is_some());
}

#[test]
fn the_channel_list_is_sorted_and_only_ticked_channels_are_scanned() {
    let mut model = running_model();
    for text in ["121.5", "118.1", "121.5", "nonsense"] {
        model.add_channel(text);
    }
    assert!(model.scanner().message.contains("nonsense"));
    assert_eq!(model.scanner().channels.len(), 2);
    model.toggle_channel(0);
    model.scanner_edited(false, "", "", -60.0, "10", "2", "");
    let setup = model.scan_setup().expect("a scan");
    assert_eq!(setup.mode, ScanMode::Channels(vec![mhz("121.5")]));
    model.toggle_channel(1);
    assert!(model.scan_setup().is_err(), "nothing ticked");
    model.remove_channel(0);
    assert_eq!(model.scanner().channels.len(), 1);
    assert_eq!(model.channel_names().len(), 1);
}

#[test]
fn clearing_empties_the_channel_list_and_leaves_the_exclusions() {
    let mut model = running_model();
    model.add_channel("118.1");
    model.add_channel("121.5");
    model.add_excluded("162.4");
    model.clear_channels();
    assert_eq!(model.scanner().channels, []);
    assert_eq!(model.excluded_names(), ["162.400"]);
}

#[test]
fn excluded_frequencies_are_added_changed_and_removed_and_go_into_the_scan() {
    let mut model = running_model();
    for text in ["162.4", "100.5", "162.4", "nonsense"] {
        model.add_excluded(text);
    }
    assert!(model.scanner().message.contains("nonsense"));
    assert_eq!(model.excluded_names(), ["100.500", "162.400"]);
    // A change keeps the list in order, and a bad value leaves it as it was.
    model.change_excluded(0, "170");
    assert_eq!(model.excluded_names(), ["162.400", "170.000"]);
    model.change_excluded(0, "x");
    assert_eq!(model.excluded_names(), ["162.400", "170.000"]);
    assert!(model.scanner().message.contains("\u{201c}x\u{201d}"));
    model.change_excluded(5, "120");
    assert!(model.scanner().message.contains("Click"));
    // Changed onto one already there: one entry, not two.
    model.change_excluded(0, "170");
    assert_eq!(model.excluded_names(), ["170.000"]);
    model.add_excluded("118.1");
    model.remove_excluded(1);
    assert_eq!(model.excluded_names(), ["118.100"]);
    model.scanner_edited(true, "100", "200", -60.0, "10", "2", "");
    assert_eq!(model.scan_setup().expect("a scan").excluded, [mhz("118.1")]);
}

#[test]
fn a_saved_exclusion_of_zero_is_dropped() {
    let mut start = crate::saved::ScannerStart {
        settings: ViewModel::default().scanner_saved(),
        channels_csv: String::new(),
    };
    start.settings.excluded_hz = vec![200_000_000, 0, 100_000_000, 100_000_000];
    let mut model = ViewModel::default();
    model.restore_scanner(&start);
    assert_eq!(model.excluded_names(), ["100.000", "200.000"]);
}

#[test]
fn csv_goes_round_and_accepts_what_other_programs_write() {
    let list = vec![
        Channel {
            frequency: mhz("118.1"),
            enabled: true,
            note: "Tower, north".to_owned(),
        },
        Channel {
            frequency: mhz("121.5"),
            enabled: false,
            note: "say \"guard\"".to_owned(),
        },
    ];
    assert_eq!(parse_channels(&channels_csv(&list)).expect("parsed"), list);
    // Just frequencies, in any order, with a header or without, and duplicates.
    let plain = parse_channels("121500000\n118100000\n121500000\n").expect("parsed");
    assert_eq!(plain.len(), 2);
    assert!(plain[0].frequency < plain[1].frequency);
    assert!(plain.iter().all(|c| c.enabled));
    assert!(parse_channels("Freq (Hz),Enable\n100000000,1\n").is_ok());
    // Blank lines before the header do not make it a bad line.
    assert!(parse_channels("\n\nFreq (Hz),Enable\n100000000,1\n").is_ok());
    // A header is only the first line with anything on it.
    assert!(parse_channels("100000000\nhello\n").is_err());
}

#[test]
fn a_bad_csv_leaves_the_list_as_it_was() {
    let mut model = running_model();
    model.add_channel("100");
    model.import_channels("100000000,maybe\n");
    assert!(model.scanner().message.contains("Enable"));
    assert_eq!(model.scanner().channels.len(), 1);
    model.import_channels("100000000\n200000000\n");
    assert_eq!(model.scanner().channels.len(), 2);
    assert!(
        parse_channels("100000000\nhello\n")
            .unwrap_err()
            .contains("Line 2")
    );
    assert!(parse_channels("0\n").is_err());
}

#[test]
fn what_was_kept_comes_back_and_a_bad_list_is_said() {
    let mut model = running_model();
    model.add_channel("118.1");
    model.add_excluded("162.4");
    model.scanner_edited(false, "100", "101", -80.0, "20", "3", "45");
    assert_eq!(
        model.scanner().excluded,
        [mhz("162.4")],
        "kept through an edit"
    );
    let kept = crate::saved::ScannerStart {
        settings: model.scanner_saved(),
        channels_csv: model.export_channels(),
    };
    let mut fresh = ViewModel::default();
    fresh.restore_scanner(&kept);
    assert_eq!(fresh.scanner(), model.scanner());
    // Out-of-range levels are brought in; a broken list is not used and says so.
    let mut odd = kept.clone();
    odd.settings.threshold_db = -500.0;
    odd.channels_csv = "100000000\nnonsense\n".to_owned();
    let mut model = ViewModel::default();
    model.add_channel("100");
    model.restore_scanner(&odd);
    assert_eq!(model.scanner().threshold_db, ScanThreshold::MIN_DB);
    assert!(model.scanner().message.contains("not used"));
}

#[test]
fn a_file_of_megahertz_is_refused_not_read_as_empty() {
    let error = parse_channels("121.5\n").unwrap_err();
    assert!(error.contains("hertz"));
    assert!(
        parse_channels("Frequency\n121500000\n").is_ok(),
        "a word is a header"
    );
}

#[test]
fn a_byte_order_mark_does_not_cost_the_first_channel() {
    for text in [
        "\u{feff}145500000,1\n",
        "\u{feff}Freq (Hz),Enable,Notes\n145500000,1\n",
    ] {
        let channels = parse_channels(text).expect("readable");
        assert_eq!(channels.len(), 1, "{text:?}");
        assert_eq!(channels[0].frequency, mhz("145.5"));
    }
}

#[test]
fn what_was_asked_at_start_waits_for_the_receiver_and_is_sent_once() {
    let mut model = ViewModel::default();
    model.after_start(true, true);
    model.scanner_edited(true, "100", "101", -50.0, "50", "2", "");
    model.apply(Event::State(state(false, Some("a"))));
    assert_eq!(model.take_after_start(), Vec::new());
    model.apply(Event::State(state(true, Some("a"))));
    assert!(matches!(
        model.take_after_start().as_slice(),
        [Command::StartScan(_), Command::StartRecording]
    ));
    assert_eq!(model.take_after_start(), Vec::new());
}

#[test]
fn a_scan_that_cannot_be_had_is_said_and_the_recording_still_starts() {
    let mut model = running_model();
    model.after_start(true, true);
    assert_eq!(model.take_after_start(), vec![Command::StartRecording]);
    assert!(model.error.as_ref().is_some_and(|e| e.contains("scan")));
}

#[test]
fn a_receiver_that_would_not_start_forgets_what_was_to_follow() {
    let mut model = ViewModel::default();
    model.after_start(false, true);
    model.apply(Event::Error("No radio found.".into()));
    model.apply(Event::State(state(true, Some("a"))));
    assert_eq!(model.take_after_start(), Vec::new());
}

#[test]
fn the_built_in_cb_list_is_read_whole() {
    let csv = include_str!("../../../../settings/channel_lists/australian_uhf_cb.csv");
    let channels = parse_channels(csv).expect("the list parses");
    // All 80 channels, including 61 to 63, which are reserved for transmitting.
    assert_eq!(channels.len(), 80);
    assert!(channels.iter().all(|c| c.enabled));
    assert_eq!(channels[0].frequency.hz(), 476_425_000);
    assert_eq!(channels[79].frequency.hz(), 477_412_500);
    // Channel 5 is the emergency channel.
    assert!(
        channels
            .iter()
            .any(|c| c.frequency.hz() == 476_525_000 && c.note.contains("emergency"))
    );
}

#[test]
fn a_saved_list_replaces_the_channels_and_a_bad_one_changes_nothing() {
    let mut model = ViewModel::default();
    model.add_channel("100");
    model.use_channel_list("Mine", "Freq (Hz),Enable,Notes\n146500000,1,x\n");
    assert_eq!(model.scanner().channels.len(), 1);
    assert_eq!(model.scanner().channels[0].frequency.hz(), 146_500_000);
    assert!(model.scanner().message.contains("Mine"));
    model.use_channel_list("Broken", "not a number\n146500000\nrubbish\n");
    assert_eq!(model.scanner().channels.len(), 1);
    assert!(model.scanner().message.contains("Broken"));
}
