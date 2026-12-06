use messages::{Event, RecordingReport};

use super::*;
use crate::view_model::tests::{model, state};

fn report(phase: RecordingPhase, seconds: f64, ended: bool) -> RecordingReport {
    RecordingReport {
        phase,
        seconds,
        bytes: 2_400_000,
        dropped_frames: 0,
        clipped: 0,
        path: PathBuf::from("/rec/2026-12-06_14-03-22_102.300MHz.flac"),
        ended,
        error: None,
    }
}

#[test]
fn the_controls_show_the_settings_and_send_changes_that_build_on_each_other() {
    let mut model = model(1, state(true, Some("a")));
    assert_eq!(
        (model.recording_format_index(), model.recording_rate_index()),
        (0, 4)
    );
    assert!(model.recording_stereo() && !model.recording_skip_silence());
    let sent = model.choose_recording_rate(1);
    // A second change before the answer keeps the first.
    let then = model.set_recording_skip_silence(true);
    let (Some(Command::SetRecording(first)), Command::SetRecording(second)) = (sent, then) else {
        panic!("two settings commands");
    };
    assert_eq!(first.rate.hz(), 16_000);
    assert_eq!((second.rate.hz(), second.skip_silence), (16_000, true));
    assert_eq!(
        model
            .choose_recording_format(1)
            .map(|c| matches!(c, Command::SetRecording(s) if s.format == RecordingFormat::Wav)),
        Some(true)
    );
    assert_eq!(model.choose_recording_format(9), None);
}

#[test]
fn the_button_starts_stops_and_waits_for_the_receiver() {
    let mut model = model(1, state(false, Some("a")));
    assert!(!model.recording_can_toggle());
    assert_eq!(model.toggle_recording(), None);
    assert_eq!(model.recording_text(), "Start the receiver to record.");
    let mut running = state(true, Some("a"));
    model.apply(Event::State(running.clone()));
    assert!(model.recording_can_toggle());
    assert_eq!(model.recording_button_text(), "Record");
    assert_eq!(model.toggle_recording(), Some(Command::StartRecording));
    running.recording.active = true;
    model.apply(Event::State(running));
    assert_eq!(model.recording_button_text(), "Stop recording");
    assert_eq!(model.toggle_recording(), Some(Command::StopRecording));
}

#[test]
fn the_status_line_tells_how_it_is_going() {
    let mut model = model(1, state(true, Some("a")));
    let mut say = |report: RecordingReport| {
        model.apply(Event::Recording(report));
        model.recording_text()
    };
    assert_eq!(
        say(report(RecordingPhase::Recording, 83.4, false)),
        "Recording 1:23, 2.4 MB"
    );
    assert_eq!(
        say(report(RecordingPhase::Paused, 5.0, false)),
        "Paused until the squelch opens: 0:05, 2.4 MB"
    );
    assert_eq!(
        say(report(RecordingPhase::Recording, 3_725.0, true)),
        "Saved 2026-12-06_14-03-22_102.300MHz.flac (1:02:05, 2.4 MB)"
    );
    let mut bad = report(RecordingPhase::Recording, 1.0, true);
    bad.error = Some("Could not write the recording: disk full".into());
    bad.dropped_frames = 5;
    bad.clipped = 5;
    let text = say(bad);
    assert!(
        text.contains("It stopped: Could not write")
            && text.contains("lost")
            && text.contains("too loud")
    );
}

#[test]
fn a_new_recording_clears_the_old_report() {
    let mut model = model(1, state(true, Some("a")));
    model.apply(Event::Recording(report(
        RecordingPhase::Recording,
        9.0,
        true,
    )));
    assert!(model.recording_text().starts_with("Saved"));
    let mut active = state(true, Some("a"));
    active.recording.active = true;
    model.apply(Event::State(active));
    assert_eq!(model.recording_text(), "");
}

#[test]
fn the_folder_is_sent_as_typed_and_never_empty() {
    let mut model = model(1, state(true, Some("a")));
    assert_eq!(
        model.submit_recording_folder("  /home/me/radio  "),
        Some(Command::SetRecordingFolder(PathBuf::from("/home/me/radio")))
    );
    assert_eq!(model.submit_recording_folder("  "), None);
    assert!(model.error().contains("folder"));
}

#[test]
fn a_relative_folder_is_made_absolute_so_the_saved_one_is_the_one_used() {
    let mut model = model(1, state(true, Some("a")));
    let Some(Command::SetRecordingFolder(folder)) = model.submit_recording_folder(" myrecs ")
    else {
        panic!("a folder command");
    };
    assert!(folder.is_absolute());
    assert!(folder.ends_with("myrecs"));
    let Some(Command::SetRecordingFolder(same)) = model.submit_recording_folder("/srv/radio")
    else {
        panic!("a folder command");
    };
    assert_eq!(same, std::path::Path::new("/srv/radio"));
}

#[test]
fn the_compression_slider_is_for_flac_only_and_changes_only_when_the_level_does() {
    let mut model = model(1, state(true, Some("a")));
    assert!(model.recording_flac_shown());
    assert_eq!(model.recording_flac_level(), 5.0);
    assert_eq!(model.move_recording_flac_level(5.2), None);
    let Some(Command::SetRecording(settings)) = model.move_recording_flac_level(7.4) else {
        panic!("a recording command");
    };
    assert_eq!(settings.flac_level.level(), 7);
    assert_eq!(model.recording_flac_level(), 7.0);
    // Past the ends it stops at them.
    let Some(Command::SetRecording(settings)) = model.move_recording_flac_level(99.0) else {
        panic!("a recording command");
    };
    assert_eq!(settings.flac_level.level(), 8);
    model.choose_recording_format(1);
    assert!(!model.recording_flac_shown());
}
