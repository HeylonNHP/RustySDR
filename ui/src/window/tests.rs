use std::cell::Cell;
use std::collections::BTreeSet;

use slint::Model as _;
use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
use slint::platform::{Key, Platform, WindowAdapter, WindowEvent};

use super::*;

/// A window that is drawn nowhere, so the test needs no display.
struct Offscreen(Rc<MinimalSoftwareWindow>);

impl Platform for Offscreen {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, slint::PlatformError> {
        Ok(self.0.clone())
    }
}

fn press(window: &MainWindow, key: impl Into<SharedString>) {
    let text = key.into();
    window
        .window()
        .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    window
        .window()
        .dispatch_event(WindowEvent::KeyReleased { text });
    slint::platform::update_timers_and_animations();
}

// One test, because the platform can only be set once in a process.
#[test]
fn the_window_works_by_keyboard_alone() {
    let adapter = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    slint::platform::set_platform(Box::new(Offscreen(adapter.clone()))).expect("platform");
    let window = MainWindow::new().expect("window");
    let started = Rc::new(Cell::new(0));
    let looked = Rc::new(Cell::new(0));
    window.on_start_stop({
        let started = Rc::clone(&started);
        move || started.set(started.get() + 1)
    });
    let stepped = Rc::new(RefCell::new(Vec::new()));
    window.on_step_frequency({
        let stepped = Rc::clone(&stepped);
        move |center, steps| stepped.borrow_mut().push((center, steps))
    });
    let submitted = Rc::new(RefCell::new(Vec::new()));
    window.on_submit_frequency({
        let submitted = Rc::clone(&submitted);
        move |center, text: SharedString| {
            submitted.borrow_mut().push((center, text.to_string()));
        }
    });
    let scrolled = Rc::new(RefCell::new(Vec::new()));
    window.on_scroll_frequency({
        let scrolled = Rc::clone(&scrolled);
        move |center, delta| scrolled.borrow_mut().push((center, delta))
    });
    let chosen_step = Rc::new(Cell::new(-1));
    window.on_choose_step({
        let chosen_step = Rc::clone(&chosen_step);
        move |index| chosen_step.set(index)
    });
    window.set_steps(ModelRc::new(VecModel::from(vec![
        SharedString::from("a"),
        SharedString::from("b"),
    ])));
    window.set_station_text("100.000".into());
    window.on_rescan({
        let looked = Rc::clone(&looked);
        move || looked.set(looked.get() + 1)
    });
    window.show().expect("show");
    adapter.set_size(slint::PhysicalSize::new(1_100, 700));
    // Every other control, enabled, noting when it is used.
    let used = Rc::new(Used::default());
    watch_controls(&window, &used);
    window
        .window()
        .dispatch_event(WindowEvent::WindowActiveChanged(true));

    // As it happens in real use: the window opens before the radios are known.
    window.set_devices(ModelRc::new(VecModel::from(vec![SharedString::from(
        "Radio",
    )])));
    window.set_selected_device(0);
    window.set_can_start(true);
    slint::platform::update_timers_and_animations();

    press(&window, " ");
    assert_eq!(started.get(), 1, "Space presses Start straight away");

    // Tab goes round the controls. At each, find out what the keys do.
    let mut looked_at = false;
    for _ in 0..100 {
        press(&window, Key::Tab);
        let steps_before = stepped.borrow().len();
        let chosen_before = chosen_step.get();
        let used_before = used.times.get();
        press(&window, Key::DownArrow);
        if stepped.borrow().len() > steps_before {
            // A frequency box: Up and Enter work there too.
            press(&window, Key::UpArrow);
            press(&window, Key::Return);
            continue;
        }
        // The frame rate box steps on Down and also takes Enter.
        let rate_stepped = || used.names.borrow().contains(&"frame rate stepped");
        if used.times.get() != used_before && rate_stepped() {
            press(&window, Key::Return);
            press(&window, Key::UpArrow);
        }
        // Lists answer to Down, sliders to Right, boxes and buttons to Space, and the
        // width box to Enter.
        press(&window, Key::RightArrow);
        if chosen_step.get() != chosen_before || used.times.get() != used_before {
            continue;
        }
        let before = looked.get();
        press(&window, " ");
        looked_at |= looked.get() > before;
        if used.times.get() == used_before && looked.get() == before {
            press(&window, Key::Return);
        }
    }
    let reached: Vec<_> = used.names.borrow().iter().copied().collect();
    assert_eq!(reached, EVERY_CONTROL, "every control works by keyboard");
    assert!(looked_at, "Tab must reach Look again");
    for center in [false, true] {
        assert!(stepped.borrow().contains(&(center, -1)), "{center}: Down");
        assert!(stepped.borrow().contains(&(center, 1)), "{center}: Up");
        assert!(
            submitted.borrow().iter().any(|(is, _)| *is == center),
            "{center}: Enter"
        );
    }
    assert!(chosen_step.get() >= 0, "the step list works by keyboard");

    // A list may be left open by the keys above; it would take the pointer.
    press(&window, Key::Escape);

    // The scroll wheel steps over the frequency boxes and the pictures; over the panel it
    // does not tune.
    let tunes_at = |x: f32, y: f32| {
        let before = scrolled.borrow().len();
        window
            .window()
            .dispatch_event(WindowEvent::PointerScrolled {
                position: slint::LogicalPosition::new(x, y),
                delta_x: 0.0,
                delta_y: 60.0,
            });
        scrolled.borrow().get(before).map(|(center, _)| *center)
    };
    let in_bar: Vec<_> = (4..1_100)
        .step_by(10)
        .filter_map(|x| tunes_at(x as f32, 22.0))
        .collect();
    assert!(in_bar.contains(&false), "station box");
    assert!(in_bar.contains(&true), "centre box");
    assert_eq!(tunes_at(150.0, 600.0), None, "over the panel");
    assert_eq!(tunes_at(1_078.0, 600.0), None, "over the dB scale");
    assert_eq!(tunes_at(700.0, 600.0), Some(false), "over the pictures");

    the_panel_hides_resizes_and_swaps_sides(&window, &tunes_at, &used);
    the_rest(&window, &adapter);
}

/// Run from the test above, which owns the platform.
fn the_panel_hides_resizes_and_swaps_sides(
    window: &MainWindow,
    tunes_at: &dyn Fn(f32, f32) -> Option<bool>,
    used: &Used,
) {
    // Callbacks from the keyboard test would put things back.
    window.on_layout_changed(|_| {});
    let width = || {
        slint::platform::update_timers_and_animations();
        window.get_picture_width()
    };
    window.set_panel_width(300.0);
    let open = width();
    assert_eq!(window.get_picture_left(), 6.0 + 308.0);

    window.set_panel_shown(false);
    assert_eq!(width(), open + 308.0);
    window.set_panel_shown(true);

    // Drag the edge 60 pixels to the right.
    let button = slint::platform::PointerEventButton::Left;
    let at = |x| slint::LogicalPosition::new(x, 600.0);
    for event in [
        WindowEvent::PointerMoved {
            position: at(310.0),
        },
        WindowEvent::PointerPressed {
            position: at(310.0),
            button,
        },
        WindowEvent::PointerMoved {
            position: at(370.0),
        },
        WindowEvent::PointerReleased {
            position: at(370.0),
            button,
        },
    ] {
        window.window().dispatch_event(event);
    }
    assert_eq!(window.get_panel_width(), 360.0);
    assert_eq!(width(), open - 60.0);
    // However far it is asked for, the pictures keep some room.
    window.set_panel_width(5_000.0);
    assert_eq!(width(), open - 220.0);
    window.set_panel_width(300.0);

    window.set_panel_right(true);
    assert_eq!(width(), open);
    assert_eq!(window.get_picture_left(), 6.0);
    assert_eq!(tunes_at(100.0, 600.0), Some(false));
    assert_eq!(tunes_at(1_000.0, 600.0), None);
    window.set_panel_right(false);

    // The strip between the spectrum and the waterfall is dragged to share the height. Where it
    // is in the window is found by trying: a drag that starts on it moves the split, and one
    // that starts anywhere else does not.
    {
        window.set_plot_share(0.33);
        window
            .window()
            .set_size(slint::PhysicalSize::new(1_100, 700));
        slint::platform::update_timers_and_animations();
        let drag = |from: f32, by: f32| {
            let at = |y| slint::LogicalPosition::new(700.0, y);
            for event in [
                WindowEvent::PointerMoved { position: at(from) },
                WindowEvent::PointerPressed {
                    position: at(from),
                    button,
                },
                WindowEvent::PointerMoved {
                    position: at(from + by),
                },
                WindowEvent::PointerReleased {
                    position: at(from + by),
                    button,
                },
            ] {
                window.window().dispatch_event(event);
            }
            slint::platform::update_timers_and_animations();
        };
        let start = window.get_plot_height();
        let grabbed = (40..400)
            .map(|y| y as f32)
            .find(|&y| {
                drag(y, 40.0);
                (window.get_plot_share() - 0.33).abs() > 0.001
            })
            .expect("a strip to drag");
        let wider = window.get_plot_height();
        assert!(wider > start + 20.0, "{start} to {wider}");
        // Back up by the same amount, then far beyond either end.
        drag(grabbed + 40.0, -40.0);
        assert!((window.get_plot_height() - start).abs() < 2.0);
        drag(grabbed, 2_000.0);
        assert_eq!(window.get_plot_share(), 0.85);
        // The strip is lower now by as much as the spectrum has grown.
        drag(grabbed + (window.get_plot_height() - start), -4_000.0);
        assert_eq!(window.get_plot_share(), 0.15);
        window.set_plot_share(1.0 / 3.0);
    }

    // A panel scrolled to its end does not stay there once it all fits.
    let button_at = |height| {
        window
            .window()
            .set_size(slint::PhysicalSize::new(1_100, height));
        slint::platform::update_timers_and_animations();
    };
    button_at(480);
    window.set_panel_scroll(-200.0);
    slint::platform::update_timers_and_animations();
    button_at(2_400);
    assert_eq!(window.get_panel_scroll(), 0.0);
    button_at(700);

    // Controls that were taken away come back showing what they showed.
    let settle = || {
        slint::platform::update_timers_and_animations();
        window.window().request_redraw();
    };
    window.set_devices(ModelRc::new(VecModel::from(vec![
        SharedString::from("one"),
        SharedString::from("two"),
    ])));
    window.set_selected_device(1);
    window.set_mode_index(1);
    window.set_width_text("15".into());
    window.set_gain_last(20.0);
    window.set_gain_position(12.0);
    window.set_volume(65.0);
    window.set_muted(true);
    settle();
    let used_before = used.times.get();
    window.set_panel_shown(false);
    settle();
    window.set_panel_shown(true);
    window.set_radio_open(false);
    settle();
    window.set_radio_open(true);
    settle();
    for open in [false, true] {
        window.set_receiver_open(open);
        window.set_audio_open(open);
        window.set_display_open(open);
        window.set_panel_right(!open);
        settle();
    }
    // None of it counts as the user changing a setting, so nothing is sent to the radio.
    assert_eq!(used.times.get(), used_before);
    assert_eq!(window.get_selected_device(), 1);
    assert_eq!(window.get_mode_index(), 1);
    assert_eq!(window.get_width_text(), "15");
    assert_eq!(window.get_gain_position(), 12.0);
    assert_eq!(window.get_volume(), 65.0);
    assert!(window.get_muted());
    window.set_muted(false);
}

/// The parts of the test above that start with a window of their own making.
fn the_rest(window: &MainWindow, adapter: &MinimalSoftwareWindow) {
    the_pictures_follow_the_window_and_a_click_tunes(window, adapter);
    the_window_is_restored_and_changes_are_reported_for_saving(window);
    typing_is_only_overwritten_by_news(window);
    a_slider_is_not_pulled_back_by_an_old_state(window);
    frames_are_drawn_and_a_new_start_clears_them(window);
}

/// Run from the test above, which owns the platform.
fn the_window_is_restored_and_changes_are_reported_for_saving(window: &MainWindow) {
    use crate::view_model::tests::state;

    let (commands, _sent) = flume::unbounded();
    let (save, saved) = flume::unbounded();
    let display = DisplayOptions {
        color_map: "heat".to_owned(),
        automatic_range: false,
        new_rows_only: true,
        floor_db: -100.0,
        range_db: 40.0,
        ..DisplayOptions::default()
    };
    let link = Link::connect(window, commands, &display);
    let layout = Layout {
        width: 900,
        height: 600,
        maximized: false,
        panel_shown: true,
        panel_on_right: true,
        panel_width: 9_999,
        plot_percent: 90,
        folded_sections: vec!["audio".to_owned(), "unknown".to_owned()],
        scanner: crate::saved::ScannerStart {
            settings: crate::saved::ScannerSaved {
                range: true,
                from: String::new(),
                to: String::new(),
                threshold_db: -60.0,
                settle_ms: "10".to_owned(),
                resume_s: "2".to_owned(),
                hold_s: String::new(),
                excluded_hz: Vec::new(),
            },
            channels_csv: String::new(),
        },
    };
    // On a screen with two pixels to a logical one, the size comes back unchanged.
    let scale = |scale_factor| {
        window
            .window()
            .dispatch_event(WindowEvent::ScaleFactorChanged { scale_factor });
    };
    scale(2.0);
    link.restore(window, &layout, save);
    slint::platform::update_timers_and_animations();
    assert_eq!(logical_size(window.window()), (900, 600));
    scale(1.0);
    assert!(window.get_panel_right() && window.get_panel_shown());
    assert_eq!(window.get_panel_width(), 520.0);
    assert_eq!(
        window.get_plot_share(),
        0.85,
        "kept within what leaves a waterfall"
    );
    // The next part of the test expects exactly a third.
    window.set_plot_share(1.0 / 3.0);
    assert!(window.get_radio_open() && !window.get_audio_open());
    assert!(!window.get_auto_range());
    assert!(window.get_new_rows_only());
    assert_eq!(window.get_floor_db(), -100.0);
    assert_eq!(window.get_range_db(), 40.0);
    assert_eq!(window.get_color_map_index(), 1);
    assert_eq!(saved.try_iter().count(), 0, "restoring saves nothing");

    window.set_audio_open(true);
    window.set_radio_open(false);
    window.invoke_layout_changed("radio".into());
    window.set_panel_width(333.0);
    window.invoke_layout_changed("width".into());
    window.invoke_floor_moved(-80.0);
    window.invoke_color_map_chosen(2);
    link.take(Event::State(state(false, None)));
    link.refresh();
    // 2048 bins is the fourth of the eight offered sizes.
    assert_eq!(window.get_fft_size_index(), 3);
    assert_eq!(window.get_fft_sizes().row_count(), 8);
    window.invoke_submit_rate("12".into());
    window.invoke_choose_fft_size(4);
    window.invoke_new_rows_only_toggled(false);
    window.invoke_auto_range_toggled(true);
    assert_eq!(
        saved.try_iter().collect::<Vec<_>>(),
        [
            Saved::FoldedSections(vec!["radio"]),
            Saved::PanelWidth(333),
            Saved::FloorDb(-80.0),
            Saved::RangeDb(40.0),
            Saved::ColorMap("Grey"),
            Saved::FrameRate(messages::FrameRate::new(12).expect("fps")),
            Saved::FftSize(messages::FftSize::new(4_096).expect("size")),
            Saved::NewRowsOnly(false),
            Saved::AutomaticRange(true),
        ]
    );
    window.set_radio_open(true);
    window.set_panel_right(false);

    // The rate and filter are saved once the engine reports them changed.
    let mut changed = state(false, None);
    changed.device.sample_rate = messages::SampleRate::from_hz(250_000).expect("rate");
    changed.device.tuner_bandwidth = messages::TunerBandwidth::from_hz(350_000);
    changed.device.capture_delay = messages::CaptureDelay::from_ms(500);
    link.take(Event::State(changed.clone()));
    link.take(Event::State(changed.clone()));
    assert_eq!(
        saved.try_iter().collect::<Vec<_>>(),
        [
            Saved::SampleRate(changed.device.sample_rate),
            Saved::TunerBandwidth(changed.device.tuner_bandwidth),
            Saved::CaptureDelay(changed.device.capture_delay),
            Saved::Tuned {
                device: changed.device,
                vfo: changed.vfos[0].settings,
            },
        ]
    );
    link.refresh();
    assert_eq!(window.get_sample_rate_index(), 0);
    assert_eq!(window.get_filter_index(), 1);
    assert_eq!(window.get_delay_index(), 3);

    the_verbose_switch_follows_the_logging(&link, window);
}

/// Run from the test above, which owns the platform.
fn the_verbose_switch_follows_the_logging(link: &Link, window: &MainWindow) {
    let on = Rc::new(Cell::new(false));
    let works = Rc::new(Cell::new(true));
    let verbose = Rc::new(Verbose {
        is_on: Box::new({
            let on = Rc::clone(&on);
            move || on.get()
        }),
        set: Box::new({
            let on = Rc::clone(&on);
            let works = Rc::clone(&works);
            move |new| {
                if !works.get() {
                    return Err("no log file".to_owned());
                }
                on.set(new);
                Ok(())
            }
        }),
        limited: true,
    });
    link.connect_verbose(window, &verbose);
    assert!(window.get_verbose_limited() && !window.get_verbose());

    window.set_verbose(true);
    window.invoke_verbose_toggled(true);
    assert!(on.get() && window.get_verbose());
    // Switched from outside.
    on.set(false);
    link.show_verbose(&verbose);
    assert!(!window.get_verbose());
    // One that cannot be switched says why, and the box goes back.
    works.set(false);
    window.set_verbose(true);
    window.invoke_verbose_toggled(true);
    assert!(!window.get_verbose());
    assert_eq!(window.get_error(), "no log file");
    window.invoke_dismiss_error();
}

/// Run from the test above, which owns the platform.
fn the_pictures_follow_the_window_and_a_click_tunes(
    window: &MainWindow,
    adapter: &MinimalSoftwareWindow,
) {
    use crate::view_model::tests::state;

    let (commands, sent) = flume::unbounded();
    let link = Link::connect(window, commands, &DisplayOptions::default());
    link.take(Event::State(state(false, Some("r0"))));
    link.refresh();
    let sizes = || {
        let plot = window.get_plot_image().size();
        let waterfall = window.get_waterfall_image().size();
        assert_eq!(plot.width, waterfall.width);
        // A third of the height for the plot, less the axis, and twice that below.
        assert!(waterfall.height.abs_diff(2 * plot.height) <= 2);
        (plot.width, waterfall.height)
    };
    let before = sizes();
    assert_eq!(before.0, window.get_picture_width().round() as u32);

    adapter.set_size(slint::PhysicalSize::new(1_900, 1_000));
    slint::platform::update_timers_and_animations();
    link.draw_if_resized();
    let after = sizes();
    assert_eq!(after.0, before.0 + 800, "{before:?} {after:?}");
    assert!(after.1 > before.1, "{before:?} {after:?}");
    adapter.set_size(slint::PhysicalSize::new(1_100, 700));
    slint::platform::update_timers_and_animations();

    // The middle of the pictures is the centre frequency, 102.3 MHz.
    let position = slint::LogicalPosition::new(
        window.get_picture_left() + window.get_picture_width() / 2.0,
        window.get_picture_top() + 200.0,
    );
    let button = slint::platform::PointerEventButton::Left;
    for event in [
        WindowEvent::PointerMoved { position },
        WindowEvent::PointerPressed { position, button },
        WindowEvent::PointerReleased { position, button },
    ] {
        window.window().dispatch_event(event);
    }
    let Ok(Command::SetVfoFrequency { frequency, .. }) = sent.try_recv() else {
        panic!("the click did not tune");
    };
    assert_eq!(frequency.hz(), 102_300_000);
    assert!(sent.try_recv().is_err());
}

/// Run from the test above, which owns the platform.
fn frames_are_drawn_and_a_new_start_clears_them(window: &MainWindow) {
    use crate::view_model::tests::state;

    let (commands, sent) = flume::unbounded();
    let link = Link::connect(window, commands, &DisplayOptions::default());
    let picture = || window.get_waterfall_image().to_rgb8().expect("pixels");
    let blank = picture();

    link.take(Event::State(state(true, Some("r0"))));
    link.refresh();
    assert!((window.get_marker() - 0.5).abs() < 1e-6);
    let mut bins_db = vec![-80.0; 2_048];
    bins_db[1_000] = -10.0;
    let frame = SpectrumFrame {
        center: messages::Frequency::from_hz(102_300_000).expect("frequency"),
        span: messages::SampleRate::from_hz(2_048_000).expect("rate"),
        bins_db,
    };
    link.take_frames(std::iter::once(frame));
    assert_ne!(picture().as_slice(), blank.as_slice());
    // Lines of frequency come with the first frame, each labelled in megahertz.
    let frequencies: Vec<_> = window
        .get_freq_ticks()
        .iter()
        .map(|tick| tick.text)
        .collect();
    assert_ne!(frequencies.len(), 0);
    assert!(
        frequencies.iter().all(|text| text
            .parse::<f64>()
            .is_ok_and(|mhz| (101.2..103.4).contains(&mhz))),
        "{frequencies:?}"
    );

    // Stopping keeps the picture; the next start clears it.
    link.take(Event::State(state(false, Some("r0"))));
    assert_ne!(picture().as_slice(), blank.as_slice());
    link.take(Event::State(state(true, Some("r0"))));
    assert_eq!(picture().as_slice(), blank.as_slice());

    // The display's controls change nothing in the engine.
    window.invoke_auto_range_toggled(false);
    assert!(!window.get_auto_range());
    window.invoke_floor_moved(-100.0);
    // The grid's labels follow the scale: -90 dB is a line, 10 dB above the new floor.
    let levels: Vec<_> = window.get_db_ticks().iter().map(|tick| tick.text).collect();
    assert!(levels.iter().any(|text| text == "-90 dB"), "{levels:?}");
    window.invoke_color_map_chosen(2);
    window.invoke_new_rows_only_toggled(true);
    assert!(sent.try_recv().is_err());
}

/// The controls that must all be reachable, in alphabetical order.
const EVERY_CONTROL: &[&str] = &[
    "am detector",
    "audio",
    "auto range",
    "click suppressor",
    "colors",
    "dc block",
    "de-emphasis",
    "delay",
    "diagnostics",
    "display",
    "floor",
    "frame rate stepped",
    "frame rate typed",
    "gain",
    "high-pass",
    "hold",
    "hold typed",
    "low-pass",
    "margin",
    "margin typed",
    "mode",
    "muted",
    "new rows only",
    "noise blanker amount",
    "noise blanker on",
    "panel",
    "radio",
    "range",
    "receiver",
    "record",
    "recording",
    "recording flac level",
    "recording folder",
    "recording format",
    "recording rate",
    "recording skip",
    "recording stereo",
    "rtl agc",
    "sample rate",
    "scanner",
    "side",
    "squelch level",
    "squelch on",
    "ssb levelling",
    "stereo",
    "stereo threshold",
    "tail on",
    "tone level",
    "tone on",
    "tuner agc",
    "tuner filter",
    "verbose",
    "volume",
    "width",
    "width dragged",
    "width typed",
];

/// Which controls have been used, and how many uses in all.
#[derive(Default)]
struct Used {
    names: RefCell<BTreeSet<&'static str>>,
    times: Cell<u32>,
}

impl Used {
    fn note(self: &Rc<Self>, name: &'static str) -> impl Fn() + 'static {
        let used = Rc::clone(self);
        move || {
            used.names.borrow_mut().insert(name);
            used.times.set(used.times.get() + 1);
        }
    }
}

/// The squelch's box and slider.
fn watch_squelch(window: &MainWindow, used: &Rc<Used>) {
    let note = used.note("squelch on");
    let weak = window.as_weak();
    window.on_squelch_toggled(move |_| {
        note();
        if let Some(window) = weak.upgrade() {
            window.set_squelch_on(true);
        }
    });
    let note = used.note("squelch level");
    window.on_squelch_moved(move |_| note());
}

/// The stereo list and threshold slider, which exist for wide FM in Auto.
fn watch_stereo(window: &MainWindow, used: &Rc<Used>) {
    window.set_wide_fm(true);
    window.set_stereo_auto(true);
    let note = used.note("stereo");
    window.on_choose_stereo(move |_| note());
    let note = used.note("click suppressor");
    window.on_click_suppressor_toggled(move |_| note());
    let note = used.note("stereo threshold");
    window.on_stereo_threshold_moved(move |_| note());
}

/// The recording section's controls. Its button works while receiving, so it is made to.
fn watch_recording(window: &MainWindow, used: &Rc<Used>) {
    window.set_recording_can_toggle(true);
    let note = used.note("record");
    window.on_record_clicked(note);
    let note = used.note("scanner");
    window.on_open_scanner(note);
    let note = used.note("recording folder");
    window.on_submit_recording_folder(move |_| note());
    let note = used.note("recording format");
    window.on_choose_recording_format(move |_| note());
    let note = used.note("recording flac level");
    window.on_recording_flac_level_moved(move |_| note());
    window.set_recording_flac(true);
    let note = used.note("recording rate");
    window.on_choose_recording_rate(move |_| note());
    let note = used.note("recording stereo");
    window.on_recording_stereo_toggled(move |_| note());
    let note = used.note("recording skip");
    window.on_recording_skip_toggled(move |_| note());
}

/// The audio cuts' two boxes.
fn watch_cuts(window: &MainWindow, used: &Rc<Used>) {
    let note = used.note("high-pass");
    window.on_high_pass_toggled(move |_, _| note());
    let note = used.note("low-pass");
    window.on_low_pass_toggled(move |_, _| note());
}

/// The zero-tail squelch's box and hold time.
fn watch_zero_tail(window: &MainWindow, used: &Rc<Used>) {
    window.set_hold_index(0);
    window.set_tail_on(true);
    let note = used.note("tail on");
    let weak = window.as_weak();
    window.on_tail_toggled(move |_| {
        note();
        // Unticking it would take the hold time out of reach.
        if let Some(window) = weak.upgrade() {
            window.set_tail_on(true);
        }
    });
    let note = used.note("hold");
    window.on_choose_hold(move |_| note());
    let note = used.note("hold typed");
    window.on_submit_hold(move |_| note());
    window.set_margin_index(0);
    let note = used.note("margin");
    window.on_choose_margin(move |_| note());
    let note = used.note("margin typed");
    window.on_submit_margin(move |_| note());
}

/// The noise blanker's and the noise reduction's controls.
fn watch_noise_controls(window: &MainWindow, used: &Rc<Used>) {
    watch_noise_blanking(window, used);
    watch_noise_reduction(window, used);
}

/// As for the tone control: one callback for the box and the slider.
fn watch_noise_blanking(window: &MainWindow, used: &Rc<Used>) {
    window.set_noise_blanking_on(true);
    let toggled = used.note("noise blanker on");
    let moved = used.note("noise blanker amount");
    let weak = window.as_weak();
    window.on_noise_blanking_changed(move |on, _| {
        if on {
            moved();
        } else {
            toggled();
            // Unticking it would take the slider out of reach.
            if let Some(window) = weak.upgrade() {
                window.set_noise_blanking_on(true);
            }
        }
    });
}

/// As for the tone control: one callback for the box and the slider.
fn watch_noise_reduction(window: &MainWindow, used: &Rc<Used>) {
    window.set_noise_reduction_on(true);
    let toggled = used.note("noise reduction on");
    let moved = used.note("noise reduction amount");
    let weak = window.as_weak();
    window.on_noise_reduction_changed(move |on, _| {
        if on {
            moved();
        } else {
            toggled();
            // Unticking it would take the slider out of reach.
            if let Some(window) = weak.upgrade() {
                window.set_noise_reduction_on(true);
            }
        }
    });
}

/// Enable every control and record its use.
fn watch_controls(window: &MainWindow, used: &Rc<Used>) {
    window.set_fm(true);
    window.set_am(true);
    window.set_ssb(true);
    window.set_speed_index(0);
    let note = used.note("ssb levelling");
    window.on_choose_speed(move |_| note());
    window.set_detector_index(0);
    window.set_modes(ModelRc::new(VecModel::from(vec![
        SharedString::from("a"),
        SharedString::from("b"),
    ])));
    window.set_widths(ModelRc::new(VecModel::from(vec![
        SharedString::from("a"),
        SharedString::from("b"),
    ])));
    let note = used.note("am detector");
    window.on_choose_detector(move |_| note());
    window.set_gain_known(true);
    window.set_gain_last(2.0);
    window.set_tone_on(true);
    // One callback for both: the box leaves it unticked, which only the box can do here.
    let toggled = used.note("tone on");
    let moved = used.note("tone level");
    let weak = window.as_weak();
    window.on_tone_changed(move |on, _| {
        if on {
            moved();
        } else {
            toggled();
            // Unticking it would take the slider out of reach.
            if let Some(window) = weak.upgrade() {
                window.set_tone_on(true);
            }
        }
    });
    watch_noise_controls(window, used);
    window.set_squelch_on(true);
    watch_zero_tail(window, used);
    watch_cuts(window, used);
    watch_stereo(window, used);
    watch_recording(window, used);
    window.set_mode_index(0);
    window.set_de_emphasis_index(0);
    window.set_width_index(0);
    // The sliders only exist while the scale is not automatic.
    window.set_auto_range(false);
    window.set_color_map_index(0);
    window.set_color_maps(ModelRc::new(VecModel::from(vec![
        SharedString::from("a"),
        SharedString::from("b"),
    ])));
    let two = || {
        ModelRc::new(VecModel::from(vec![
            SharedString::from("a"),
            SharedString::from("b"),
        ]))
    };
    window.set_sample_rates(two());
    window.set_sample_rate_index(0);
    window.set_filter_widths(two());
    window.set_holds(two());
    window.set_margins(two());
    window.set_filter_index(0);
    window.set_delays(two());
    window.set_delay_index(0);
    let note = used.note("delay");
    window.on_choose_delay(move |_| note());
    let note = used.note("sample rate");
    window.on_choose_sample_rate(move |_| note());
    let note = used.note("tuner filter");
    window.on_choose_filter(move |_| note());

    window.set_rate_text("30".into());
    let note = used.note("verbose");
    window.on_verbose_toggled(move |_| note());
    let note = used.note("frame rate typed");
    window.on_submit_rate(move |_| note());
    let note = used.note("frame rate stepped");
    window.on_step_rate(move |_| note());

    let note = used.note("mode");
    window.on_choose_mode(move |_| note());
    let note = used.note("de-emphasis");
    window.on_choose_de_emphasis(move |_| note());
    let note = used.note("width");
    window.on_choose_width(move |_| note());
    let note = used.note("width typed");
    window.on_submit_width(move |_| note());
    let note = used.note("tuner agc");
    // The slider after it must stay enabled, so the box is put back.
    let weak = window.as_weak();
    window.on_tuner_agc_toggled(move |_| {
        note();
        if let Some(window) = weak.upgrade() {
            window.set_tuner_agc(false);
        }
    });
    let note = used.note("gain");
    window.on_gain_moved(move |_| note());
    let note = used.note("rtl agc");
    window.on_rtl_agc_toggled(move |_| note());
    let note = used.note("dc block");
    window.on_dc_block_toggled(move |_| note());
    let note = used.note("volume");
    window.on_volume_moved(move |_| note());
    let note = used.note("muted");
    window.on_muted_toggled(move |_| note());
    let note = used.note("new rows only");
    window.on_new_rows_only_toggled(move |_| note());
    watch_squelch(window, used);
    let note = used.note("auto range");
    let weak = window.as_weak();
    window.on_auto_range_toggled(move |_| {
        note();
        if let Some(window) = weak.upgrade() {
            window.set_auto_range(false);
        }
    });
    let note = used.note("floor");
    window.on_floor_moved(move |_| note());
    let note = used.note("range");
    window.on_range_moved(move |_| note());
    let note = used.note("colors");
    window.on_color_map_chosen(move |_| note());
    // The panel's own controls. What they change is put back, so that Tab can go on.
    let notes: Vec<_> = [
        ("panel", "panel"),
        ("radio", "radio"),
        ("receiver", "receiver"),
        ("audio", "audio"),
        ("recording", "recording"),
        ("display", "display"),
        ("diagnostics", "diagnostics"),
        ("side", "side"),
        ("width", "width dragged"),
    ]
    .into_iter()
    .map(|(what, name)| (what, used.note(name)))
    .collect();
    let weak = window.as_weak();
    window.on_layout_changed(move |changed| {
        for (what, note) in &notes {
            if *what == changed.as_str() {
                note();
            }
        }
        if let Some(window) = weak.upgrade() {
            window.set_panel_shown(true);
            window.set_panel_right(false);
            window.set_radio_open(true);
            window.set_receiver_open(true);
            window.set_audio_open(true);
            window.set_recording_open(true);
            window.set_display_open(true);
            window.set_diagnostics_open(true);
        }
    });
}

/// Run from the test above, which owns the platform.
fn a_slider_is_not_pulled_back_by_an_old_state(window: &MainWindow) {
    use crate::view_model::tests::state;

    let (commands, sent) = flume::unbounded();
    let link = Link::connect(window, commands, &DisplayOptions::default());
    let report = |percent: f32| {
        let mut shown = state(false, None);
        shown.vfos[0].settings.volume = messages::Volume::new(percent / 100.0).expect("volume");
        link.take(Event::State(shown));
        link.refresh();
    };
    report(30.0);
    assert_eq!(window.get_volume(), 30.0);

    // Two moves of a drag, before the engine has answered either.
    window.set_volume(50.0);
    window.invoke_volume_moved(50.0);
    window.set_volume(70.0);
    window.invoke_volume_moved(70.0);
    assert_eq!(sent.try_iter().count(), 2);
    report(50.0);
    assert_eq!(window.get_volume(), 70.0, "the older answer is not shown");
    report(70.0);
    assert_eq!(window.get_volume(), 70.0);

    // Nothing outstanding, so what the engine says is shown, as after a refusal.
    report(40.0);
    assert_eq!(window.get_volume(), 40.0);
}

/// Run from the test above, which owns the platform.
fn typing_is_only_overwritten_by_news(window: &MainWindow) {
    use crate::view_model::tests::state;

    let (commands, sent) = flume::unbounded();
    let link = Link::connect(window, commands, &DisplayOptions::default());
    let report = |shown: messages::StateSnapshot| {
        link.take(Event::State(shown));
        link.refresh();
    };
    report(state(false, None));
    assert_eq!(window.get_station_text(), "102.300");

    // The user is part way through typing when the same state arrives again.
    window.set_station_text("94.".into());
    report(state(false, None));
    assert_eq!(window.get_station_text(), "94.");

    // Leaving the box without Enter puts the real frequency back.
    window.invoke_abandon_frequency(false);
    assert_eq!(window.get_station_text(), "102.300");

    // Enter sends it, and the answer rewrites the box even when nothing changed.
    window.set_station_text("102,3000".into());
    window.invoke_submit_frequency(false, "102,3000".into());
    assert!(matches!(
        sent.try_recv(),
        Ok(Command::SetVfoFrequency { .. })
    ));
    // Until the answer comes, the box does not flash the old frequency back.
    assert_eq!(window.get_station_text(), "102,3000");
    report(state(false, None));
    assert_eq!(window.get_station_text(), "102.300");

    // Nonsense is left in the box to be corrected, and explained.
    window.set_station_text("abc".into());
    window.invoke_submit_frequency(false, "abc".into());
    assert_eq!(window.get_station_text(), "abc");
    assert!(window.get_error().contains("abc"));
    assert!(sent.try_recv().is_err());
}
