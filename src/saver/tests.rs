use super::*;
use settings::{SavedCut, SavedTail};

#[test]
fn only_the_newest_of_each_setting_is_written_and_nothing_is_lost_at_the_end() {
    let (send, changes) = flume::unbounded();
    let (stop, stopped) = flume::bounded(1);
    let (wrote, written) = flume::unbounded();
    let thread = std::thread::spawn(move || {
        run(&changes, &stopped, |waiting| {
            wrote.send(waiting.to_vec()).expect("test listening");
        });
    });
    for width in 300..350 {
        send.send(Saved::PanelWidth(width)).expect("send");
    }
    send.send(Saved::Maximized(true)).expect("send");
    send.send(Saved::PanelWidth(400)).expect("send");
    assert_eq!(
        written
            .recv_timeout(Duration::from_secs(5))
            .expect("a write"),
        [Setting::PanelWidth(400), Setting::Maximized(true)]
    );

    // Closing the window straight after a change still saves it.
    send.send(Saved::PanelShown(false)).expect("send");
    stop.send(()).expect("stop");
    thread.join().expect("ended");
    assert_eq!(
        written.try_iter().collect::<Vec<_>>(),
        [vec![Setting::PanelShown(false)]]
    );
}

#[test]
fn what_a_newer_state_does_not_know_is_not_forgotten() {
    let narrow = SessionConfig {
        wide_width_hz: Some(150_000),
        narrow_width_hz: Some(25_000),
        am_width_hz: Some(8_000),
        am_detector: Some("sync_upper".into()),
        stereo: Some("stereo".into()),
        stereo_threshold_db: Some(25),
        click_suppressor: Some(false),
        tone_fm_w: None,
        tone_fm_n: Some(SavedTone { on: false, db: 2 }),
        tone_am: Some(SavedTone { on: true, db: 7 }),
        tone_usb: Some(SavedTone { on: true, db: 3 }),
        tone_lsb: Some(SavedTone { on: true, db: -3 }),
        cut_fm_w: None,
        cut_fm_n: Some(SavedCut {
            high_pass: true,
            low_pass: false,
        }),
        cut_am: None,
        cut_usb: None,
        cut_lsb: None,
        tail_fm_w: None,
        tail_fm_n: Some(SavedTail {
            on: true,
            hold_ms: 300,
            margin_ms: Some(5),
        }),
        tail_am: None,
        tail_usb: None,
        tail_lsb: None,
        ssb_width_hz: Some(2_400),
        ssb_agc: Some("slow".into()),
        gain_db: Some(28.0),
        ..SessionConfig::default()
    };
    let wide = SessionConfig {
        volume: Some(0.5),
        ..SessionConfig::default()
    };
    let mut waiting = vec![Setting::Session(Box::new(narrow))];
    keep(&mut waiting, Setting::Session(Box::new(wide)));
    let expected = SessionConfig {
        wide_width_hz: Some(150_000),
        narrow_width_hz: Some(25_000),
        am_width_hz: Some(8_000),
        am_detector: Some("sync_upper".into()),
        stereo: Some("stereo".into()),
        stereo_threshold_db: Some(25),
        click_suppressor: Some(false),
        tone_fm_w: None,
        tone_fm_n: Some(SavedTone { on: false, db: 2 }),
        tone_am: Some(SavedTone { on: true, db: 7 }),
        tone_usb: Some(SavedTone { on: true, db: 3 }),
        tone_lsb: Some(SavedTone { on: true, db: -3 }),
        cut_fm_w: None,
        cut_fm_n: Some(SavedCut {
            high_pass: true,
            low_pass: false,
        }),
        cut_am: None,
        cut_usb: None,
        cut_lsb: None,
        tail_fm_w: None,
        tail_fm_n: Some(SavedTail {
            on: true,
            hold_ms: 300,
            margin_ms: Some(5),
        }),
        tail_am: None,
        tail_usb: None,
        tail_lsb: None,
        ssb_width_hz: Some(2_400),
        ssb_agc: Some("slow".into()),
        gain_db: Some(28.0),
        volume: Some(0.5),
        ..SessionConfig::default()
    };
    assert_eq!(waiting, [Setting::Session(Box::new(expected))]);
}

#[test]
fn it_ends_when_asked_even_with_changes_queued_and_the_window_still_there() {
    let (send, changes) = flume::unbounded();
    let (stop, stopped) = flume::bounded(1);
    let (done, ended) = flume::bounded(1);
    send.send(Saved::PanelShown(false)).expect("send");
    send.send(Saved::Maximized(true)).expect("send");
    stop.send(()).expect("stop");
    std::thread::spawn(move || {
        let mut written = Vec::new();
        run(&changes, &stopped, |waiting| {
            written.extend_from_slice(waiting);
        });
        done.send(written).expect("test listening");
    });
    assert_eq!(
        ended.recv_timeout(Duration::from_secs(10)).expect("ended"),
        [Setting::PanelShown(false), Setting::Maximized(true)]
    );
    drop(send);
}

#[test]
fn recording_settings_are_written_as_the_config_names_them() {
    use messages::{RecordingFormat, RecordingRate};
    let settings = [
        setting(Saved::RecordingFolder("/srv/radio".into())),
        setting(Saved::RecordingFormat(RecordingFormat::Wav)),
        setting(Saved::RecordingRate(
            RecordingRate::from_hz(22_050).expect("rate"),
        )),
        setting(Saved::RecordingStereo(false)),
        setting(Saved::RecordingSkipSilence(true)),
        setting(Saved::RecordingFlacLevel(
            messages::FlacLevel::new(2).expect("level"),
        )),
    ];
    assert_eq!(
        settings,
        [
            Setting::RecordingFolder("/srv/radio".into()),
            Setting::RecordingFormat("wav".into()),
            Setting::RecordingRate(22_050),
            Setting::RecordingStereo(false),
            Setting::RecordingSkipSilence(true),
            Setting::RecordingFlacLevel(2),
        ]
    );
}

#[test]
fn a_change_that_never_goes_quiet_is_still_written_after_the_longest_wait() {
    let (send, changes) = flume::unbounded();
    let (_stop, stopped) = flume::bounded(1);
    let (wrote, written) = flume::unbounded();
    let thread = std::thread::spawn(move || {
        run(&changes, &stopped, |waiting| {
            wrote.send(waiting.to_vec()).expect("test listening");
        });
    });
    // A change every 100 ms, so the quiet wait is never reached.
    let started = Instant::now();
    let mut width = 300;
    let first = loop {
        send.send(Saved::PanelWidth(width)).expect("send");
        width += 1;
        if let Ok(write) = written.recv_timeout(Duration::from_millis(100)) {
            break write;
        }
        assert!(
            started.elapsed() < Duration::from_secs(8),
            "nothing written"
        );
    };
    assert!(started.elapsed() >= LONGEST_WAIT);
    assert_eq!(first.len(), 1);
    drop(send);
    thread.join().expect("ended");
}
