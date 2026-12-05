//! Connects the window to the view model and the message channels.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

use flume::{Receiver, Sender};
use messages::{Command, Event, SpectrumFrame};
use slint::{
    ComponentHandle, Image, LogicalSize, ModelRc, Rgb8Pixel, SharedPixelBuffer, SharedString,
    Timer, TimerMode, VecModel,
};
use thiserror::Error;

use crate::generated::MainWindow;
use crate::measure::{Measure, Meter, Report};
use crate::saved::{Layout, SECTIONS, Saved, Verbose, WindowWatch};
use crate::spectrum::{DisplayOptions, MAX_PIXELS, Spectrum};
use crate::view_model::{Target, ViewModel};

/// How often events from the engine are taken up.
const EVENT_POLL: Duration = Duration::from_millis(50);

/// How often the meter looks at the clock.
const METER_POLL: Duration = Duration::from_millis(100);

/// The window could not be shown.
#[derive(Debug, Error)]
#[error("could not open the window: {0}")]
pub struct UiError(#[from] slint::PlatformError);

/// Show the window and run it until it is closed. Must be called on the main thread.
///
/// # Errors
///
/// Returns [`UiError`] if there is no display or the window cannot be made.
pub fn run(
    commands: Sender<Command>,
    events: Receiver<Event>,
    frames: Receiver<SpectrumFrame>,
    display: DisplayOptions,
    layout: &Layout,
    save: Sender<Saved>,
    verbose: Verbose,
    measure: Option<Measure>,
) -> Result<Option<Report>, UiError> {
    let window = MainWindow::new()?;
    let link = Link::connect(&window, commands, &display);
    link.restore(&window, layout, save);
    let verbose = Rc::new(verbose);
    link.connect_verbose(&window, &verbose);
    let mut watch = WindowWatch::new(layout);
    let link_for_meter = link.clone();

    // The pictures have a timer of their own, at the rate frames are made. Only they are
    // redrawn on it.
    let frame_timer = Rc::new(Timer::default());
    let mut rate = display.frame_rate.per_second();
    frame_timer.start(TimerMode::Repeated, frame_interval(rate), {
        let link = link.clone();
        move || link.take_frames(frames.try_iter())
    });

    let timer = Timer::default();
    timer.start(TimerMode::Repeated, EVENT_POLL, move || {
        let mut changed = false;
        for event in events.try_iter() {
            changed |= link.take(event);
        }
        if changed {
            link.refresh();
        }
        // Frames must be taken as often as they are made, or rows are lost.
        if let Some(new) = link.model.borrow().frame_rate()
            && new != rate
        {
            rate = new;
            frame_timer.set_interval(frame_interval(rate));
        }
        // A resized window needs new pictures even when no frames are coming.
        link.draw_if_resized();
        link.note_window(&mut watch);
        // It can also be switched from outside, by a signal.
        link.show_verbose(&verbose);
    });

    // Counts the pictures once a second, and times a measured run if one was asked for.
    let meter_timer = Timer::default();
    meter_timer.start(TimerMode::Repeated, METER_POLL, {
        let link = link_for_meter.clone();
        move || {
            if link.meter.borrow_mut().poll(Instant::now()) {
                link.finish_measuring();
            }
        }
    });
    if let Some(measure) = measure {
        link_for_meter
            .meter
            .borrow_mut()
            .measure(measure, Instant::now());
    }

    window.run()?;
    let report = link_for_meter.meter.borrow_mut().report();
    Ok(report)
}

/// The window's size in logical pixels, which is what it is given back as.
fn logical_size(window: &slint::Window) -> (u32, u32) {
    let size = window.size().to_logical(window.scale_factor());
    (size.width.round() as u32, size.height.round() as u32)
}

fn frame_interval(frames_per_second: u32) -> Duration {
    Duration::from_secs(1) / frames_per_second.max(1)
}

/// What was last put on the window. Setting a text box or a list again would undo typing and
/// close choices, so only changes are written.
#[derive(Debug, Default)]
struct Shown {
    devices: Option<Vec<String>>,
    station: Option<String>,
    center: Option<String>,
    /// Boxes whose text was sent to the engine, to be rewritten from its answer.
    station_asked: bool,
    center_asked: bool,
    width: Option<String>,
    width_asked: bool,
    rate: Option<String>,
    rate_asked: bool,
    sample_rates: Vec<String>,
    delays: Vec<String>,
    widths: Vec<String>,
    filters: Vec<String>,
    axis: Vec<SharedString>,
    /// Commands sent whose state has not come back. While there are any, the controls are left
    /// as the user put them: an older state would pull a slider back under the pointer.
    awaiting: u32,
}

impl Shown {
    /// Something was asked for from a box: rewrite it when the answer comes, even if the
    /// frequency turns out unchanged.
    fn ask(&mut self, target: Target) {
        match target {
            Target::Station => self.station_asked = true,
            Target::Center => self.center_asked = true,
        }
    }

    /// The engine has reported its state.
    fn answered(&mut self) {
        if std::mem::take(&mut self.station_asked) {
            self.forget(Target::Station);
        }
        if std::mem::take(&mut self.center_asked) {
            self.forget(Target::Center);
        }
        if std::mem::take(&mut self.width_asked) {
            self.width = None;
        }
        if std::mem::take(&mut self.rate_asked) {
            self.rate = None;
        }
        // The engine answers every command with a state; it also sends some unasked, which can
        // only end the wait early.
        self.awaiting = self.awaiting.saturating_sub(1);
    }

    /// Forget what a box shows, so that the next refresh writes it again.
    fn forget(&mut self, target: Target) {
        match target {
            Target::Station => self.station = None,
            Target::Center => self.center = None,
        }
    }
}

/// The window, what it shows, and the way to the engine.
#[derive(Clone)]
struct Link {
    window: slint::Weak<MainWindow>,
    model: Rc<RefCell<ViewModel>>,
    shown: Rc<RefCell<Shown>>,
    commands: Sender<Command>,
    spectrum: Rc<RefCell<Spectrum>>,
    /// The size the pictures were last drawn at.
    drawn: Rc<Cell<Pictures>>,
    /// Counts what is drawn.
    meter: Rc<RefCell<Meter>>,
    /// Where settings to be kept go, once there is somewhere.
    save: Rc<RefCell<Option<Sender<Saved>>>>,
}

/// The pictures' size in screen pixels.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Pictures {
    width: usize,
    plot_height: usize,
    waterfall_height: usize,
}

impl Pictures {
    /// The size the window now has room for.
    fn of(window: &MainWindow) -> Self {
        let scale = window.window().scale_factor();
        let pixels = |length: f32| ((length * scale).round().max(1.0) as usize).min(MAX_PIXELS);
        Self {
            width: pixels(window.get_picture_width()),
            plot_height: pixels(window.get_plot_height()),
            waterfall_height: pixels(window.get_waterfall_height()),
        }
    }
}

impl Link {
    /// Set up the window's callbacks.
    fn connect(window: &MainWindow, commands: Sender<Command>, display: &DisplayOptions) -> Self {
        let link = Self {
            window: window.as_weak(),
            model: Rc::default(),
            shown: Rc::default(),
            commands,
            spectrum: Rc::new(RefCell::new(Spectrum::new(display))),
            drawn: Rc::default(),
            meter: Rc::new(RefCell::new(Meter::new(Instant::now()))),
            save: Rc::default(),
        };
        let maps: Vec<SharedString> = Spectrum::color_map_names().map(Into::into).collect();
        window.set_color_maps(ModelRc::new(VecModel::from(maps)));
        window.set_rate_text(display.frame_rate.per_second().to_string().into());
        window.set_show_waterfall(display.show_waterfall);
        let steps: Vec<SharedString> = ViewModel::step_names()
            .into_iter()
            .map(Into::into)
            .collect();
        window.set_steps(ModelRc::new(VecModel::from(steps)));
        let modes: Vec<SharedString> = ViewModel::mode_names()
            .into_iter()
            .map(Into::into)
            .collect();
        window.set_modes(ModelRc::new(VecModel::from(modes)));
        link.refresh();

        window.on_start_stop({
            let link = link.clone();
            move || link.act(|model| Some(model.start_stop()))
        });
        window.on_choose_device({
            let link = link.clone();
            move |index| link.act(|model| model.choose(index))
        });
        window.on_rescan({
            let link = link.clone();
            move || link.act(|model| Some(model.rescan()))
        });
        window.on_dismiss_error({
            let link = link.clone();
            move || {
                link.act(|model| {
                    model.dismiss_error();
                    None
                });
            }
        });
        window.on_submit_frequency({
            let link = link.clone();
            move |center, text| {
                let target = target(center);
                let command = link.model.borrow_mut().submit(target, &text);
                // Text that was not a frequency is left to be corrected.
                if let Some(command) = command {
                    link.shown.borrow_mut().ask(target);
                    link.send(command);
                }
                link.refresh();
            }
        });
        window.on_step_frequency({
            let link = link.clone();
            move |center, steps| {
                link.shown.borrow_mut().ask(target(center));
                link.act(|model| model.step(target(center), steps));
            }
        });
        window.on_scroll_frequency({
            let link = link.clone();
            move |center, delta| link.act(|model| model.scroll(target(center), delta))
        });
        window.on_abandon_frequency({
            let link = link.clone();
            move |center| {
                link.shown.borrow_mut().forget(target(center));
                link.refresh();
            }
        });
        window.on_choose_step({
            let link = link.clone();
            move |index| {
                link.act(|model| {
                    model.choose_step(index);
                    None
                });
            }
        });
        link.connect_channel(window);
        link.connect_levels(window);
        link.connect_display(window);
        link.connect_frame_rate(window);
        link.connect_capture(window);
        window.on_picture_clicked({
            let link = link.clone();
            move |across| {
                let command = link.model.borrow_mut().click(across);
                if let Some(command) = command {
                    link.shown.borrow_mut().ask(Target::Station);
                    link.send(command);
                }
                link.refresh();
            }
        });
        link.meter.borrow_mut().new_rows_only(display.new_rows_only);
        link.show_scale();
        link.draw();
        link
    }

    /// Open the window as it was left, and from now on say what the user changes.
    fn restore(&self, window: &MainWindow, layout: &Layout, save: Sender<Saved>) {
        // Within what the window can be; a config from elsewhere may hold anything.
        let width = layout.width.clamp(820, 8_192);
        let height = layout.height.clamp(480, 8_192);
        window
            .window()
            .set_size(LogicalSize::new(width as f32, height as f32));
        window.window().set_maximized(layout.maximized);
        window.set_panel_shown(layout.panel_shown);
        window.set_panel_right(layout.panel_on_right);
        window.set_panel_width(layout.panel_width.clamp(260, 520) as f32);
        let open = |name: &str| !layout.folded_sections.iter().any(|folded| folded == name);
        let [radio, receiver, audio, display, diagnostics] = SECTIONS;
        window.set_radio_open(open(radio));
        window.set_receiver_open(open(receiver));
        window.set_audio_open(open(audio));
        window.set_display_open(open(display));
        window.set_diagnostics_open(open(diagnostics));

        *self.save.borrow_mut() = Some(save);
        window.on_layout_changed({
            let link = self.clone();
            move |what| link.save_layout(&what)
        });
    }

    fn connect_verbose(&self, window: &MainWindow, verbose: &Rc<Verbose>) {
        window.set_verbose_limited(verbose.limited);
        self.show_verbose(verbose);
        window.on_verbose_toggled({
            let link = self.clone();
            let verbose = Rc::clone(verbose);
            move |on| {
                if let Err(message) = (verbose.set)(on) {
                    link.take(Event::Error(message));
                    link.refresh();
                }
                link.show_verbose(&verbose);
            }
        });
    }

    /// Put the switch where the logging is.
    fn show_verbose(&self, verbose: &Verbose) {
        if let Some(window) = self.window.upgrade() {
            window.set_verbose((verbose.is_on)());
        }
    }

    fn save(&self, setting: Saved) {
        if let Some(save) = self.save.borrow().as_ref()
            && save.send(setting).is_err()
        {
            tracing::warn!(event = "settings_writer_gone", "a setting was not saved");
        }
    }

    /// The user changed the panel; `what` is the name `app.slint` gives it.
    fn save_layout(&self, what: &str) {
        let Some(window) = self.window.upgrade() else {
            return;
        };
        let setting = match what {
            "panel" => Saved::PanelShown(window.get_panel_shown()),
            "side" => Saved::PanelOnRight(window.get_panel_right()),
            "width" => Saved::PanelWidth(window.get_panel_width().round() as u32),
            // A section was folded or opened.
            _ => {
                let open = [
                    window.get_radio_open(),
                    window.get_receiver_open(),
                    window.get_audio_open(),
                    window.get_display_open(),
                    window.get_diagnostics_open(),
                ];
                Saved::FoldedSections(
                    SECTIONS
                        .into_iter()
                        .zip(open)
                        .filter(|(_, open)| !open)
                        .map(|(name, _)| name)
                        .collect(),
                )
            },
        };
        self.save(setting);
    }

    fn note_window(&self, watch: &mut WindowWatch) {
        let Some(window) = self.window.upgrade() else {
            return;
        };
        let window = window.window();
        if window.is_minimized() || window.is_fullscreen() {
            return;
        }
        for setting in watch.observe(logical_size(window), window.is_maximized()) {
            self.save(setting);
        }
    }

    /// Save the dB scale as it now is. The followed one is not a setting.
    fn save_levels(&self) {
        let spectrum = self.spectrum.borrow();
        if !spectrum.automatic() {
            let (floor, range) = spectrum.levels();
            self.save(Saved::FloorDb(floor));
            self.save(Saved::RangeDb(range));
        }
    }

    /// The scale and colours of the pictures. These never go to the engine.
    fn connect_display(&self, window: &MainWindow) {
        window.on_auto_range_toggled({
            let link = self.clone();
            move |on| {
                link.spectrum.borrow_mut().set_automatic(on);
                link.save(Saved::AutomaticRange(on));
                link.save_levels();
                link.show_scale();
                link.draw();
            }
        });
        window.on_new_rows_only_toggled({
            let link = self.clone();
            move |on| {
                link.spectrum.borrow_mut().set_new_rows_only(on);
                link.meter.borrow_mut().new_rows_only(on);
                link.save(Saved::NewRowsOnly(on));
                // The scale differs a little between the two.
                link.show_scale();
                link.draw();
            }
        });
        window.on_floor_moved({
            let link = self.clone();
            move |db| {
                link.spectrum.borrow_mut().set_floor(db);
                link.save_levels();
                link.draw();
            }
        });
        window.on_range_moved({
            let link = self.clone();
            move |db| {
                link.spectrum.borrow_mut().set_range(db);
                link.save_levels();
                link.draw();
            }
        });
        window.on_color_map_chosen({
            let link = self.clone();
            move |index| {
                if let Ok(index) = usize::try_from(index) {
                    link.spectrum.borrow_mut().choose_color_map(index);
                    let chosen = link.spectrum.borrow().color_map();
                    if let Some(name) = Spectrum::color_map_names().nth(chosen) {
                        link.save(Saved::ColorMap(name));
                    }
                    link.draw();
                }
            }
        });
    }

    /// The sample rate, the tuner's filter and the delay.
    fn connect_capture(&self, window: &MainWindow) {
        window.on_choose_sample_rate({
            let link = self.clone();
            move |index| link.act(|model| model.choose_rate(index))
        });
        window.on_choose_filter({
            let link = self.clone();
            move |index| link.act(|model| model.choose_filter(index))
        });
        window.on_choose_delay({
            let link = self.clone();
            move |index| link.act(|model| model.choose_delay(index))
        });
    }

    fn connect_frame_rate(&self, window: &MainWindow) {
        window.on_submit_rate({
            let link = self.clone();
            move |text| {
                let command = link.model.borrow_mut().submit_frame_rate(&text);
                // Text that was not a rate is replaced by the one in use.
                link.shown.borrow_mut().rate = None;
                if let Some(command) = command {
                    link.shown.borrow_mut().rate_asked = true;
                    link.send(command);
                }
                link.refresh();
            }
        });
        window.on_step_rate({
            let link = self.clone();
            move |steps| link.act(|model| model.step_frame_rate(steps))
        });
        window.on_abandon_rate({
            let link = self.clone();
            move || {
                link.shown.borrow_mut().rate = None;
                link.refresh();
            }
        });
    }

    fn draw_if_resized(&self) {
        if let Some(window) = self.window.upgrade()
            && Pictures::of(&window) != self.drawn.get()
        {
            self.draw();
        }
    }

    /// Put the scale's controls where the scale is.
    fn show_scale(&self) {
        let Some(window) = self.window.upgrade() else {
            return;
        };
        let spectrum = self.spectrum.borrow();
        let (floor, range) = spectrum.levels();
        window.set_auto_range(spectrum.automatic());
        window.set_new_rows_only(spectrum.new_rows_only());
        window.set_floor_db(floor.round());
        window.set_range_db(range.round());
        window.set_color_map_index(i32::try_from(spectrum.color_map()).unwrap_or(0));
    }

    fn take_frames(&self, frames: impl Iterator<Item = SpectrumFrame>) {
        let mut any = false;
        for frame in frames {
            self.spectrum.borrow_mut().add(&frame);
            any = true;
        }
        if any {
            let started = Instant::now();
            self.draw();
            self.meter.borrow_mut().picture(started, started.elapsed());
        }
    }

    /// A measured run is over: note what the window was, and close.
    fn finish_measuring(&self) {
        if let Some(window) = self.window.upgrade() {
            let window = window.window();
            self.meter
                .borrow_mut()
                .window(logical_size(window), window.is_maximized());
        }
        if let Err(error) = slint::quit_event_loop() {
            tracing::warn!(event = "measurement_quit_failed", %error);
        }
    }

    /// Draw both pictures, one pixel of picture to one of screen.
    fn draw(&self) {
        let Some(window) = self.window.upgrade() else {
            return;
        };
        let size = Pictures::of(&window);
        self.drawn.set(size);
        let mut spectrum = self.spectrum.borrow_mut();
        // New buffers each time: the window still holds the ones it is showing.
        let mut plot =
            SharedPixelBuffer::<Rgb8Pixel>::new(size.width as u32, size.plot_height as u32);
        spectrum.draw_plot(plot.make_mut_slice(), size.width);
        window.set_plot_image(Image::from_rgb8(plot));
        let waterfall = spectrum.waterfall(size.width, size.waterfall_height);
        window.set_waterfall_image(Image::from_rgb8(waterfall));
        let (floor, range) = spectrum.levels();
        window.set_top_text(format!("{:.0} dB", floor + range).into());
        window.set_bottom_text(format!("{floor:.0} dB").into());
    }

    /// Mode, de-emphasis and channel width.
    fn connect_channel(&self, window: &MainWindow) {
        window.on_choose_mode({
            let link = self.clone();
            move |index| link.act(|model| model.choose_mode(index))
        });
        window.on_choose_speed({
            let link = self.clone();
            move |index| link.act(|model| model.choose_speed(index))
        });
        window.on_choose_detector({
            let link = self.clone();
            move |index| link.act(|model| model.choose_detector(index))
        });
        window.on_choose_de_emphasis({
            let link = self.clone();
            move |index| link.act(|model| model.choose_de_emphasis(index))
        });
        window.on_choose_width({
            let link = self.clone();
            move |index| {
                link.shown.borrow_mut().width_asked = true;
                link.act(|model| model.choose_width(index));
            }
        });
        window.on_submit_width({
            let link = self.clone();
            move |text| {
                let command = link.model.borrow_mut().submit_width(&text);
                if let Some(command) = command {
                    link.shown.borrow_mut().width_asked = true;
                    link.send(command);
                }
                link.refresh();
            }
        });
        window.on_abandon_width({
            let link = self.clone();
            move || {
                link.shown.borrow_mut().width = None;
                link.refresh();
            }
        });
    }

    /// Gain, volume, squelch and the switches.
    fn connect_levels(&self, window: &MainWindow) {
        window.on_gain_moved({
            let link = self.clone();
            move |position| link.act(|model| model.move_gain(position))
        });
        window.on_tuner_agc_toggled({
            let link = self.clone();
            move |on| link.act(|model| Some(model.set_tuner_agc(on)))
        });
        window.on_rtl_agc_toggled({
            let link = self.clone();
            move |on| link.act(|model| Some(model.set_rtl_agc(on)))
        });
        window.on_dc_block_toggled({
            let link = self.clone();
            move |on| link.act(|model| Some(model.set_dc_block(on)))
        });
        window.on_volume_moved({
            let link = self.clone();
            move |percent| link.act(|model| model.move_volume(percent))
        });
        window.on_muted_toggled({
            let link = self.clone();
            move |on| link.act(|model| model.set_muted(on))
        });
        window.on_tone_changed({
            let link = self.clone();
            move |on, db| link.act(|model| model.set_tone(on, db))
        });
        window.on_squelch_toggled({
            let link = self.clone();
            move |on| link.act(|model| model.set_squelch_on(on))
        });
        window.on_squelch_moved({
            let link = self.clone();
            move |db| link.act(|model| model.move_squelch(db))
        });
    }

    /// Take an event from the engine. Returns whether the window needs refreshing.
    fn take(&self, event: Event) -> bool {
        match &event {
            // Several a second, and nothing on the window shows them.
            Event::Counts(counts) => {
                self.meter.borrow_mut().counts(*counts);
                return false;
            },
            Event::Error(message) => self.meter.borrow_mut().error(message),
            _ => {},
        }
        if matches!(event, Event::State(_)) {
            self.shown.borrow_mut().answered();
        }
        let was_running = self.model.borrow().running();
        let before = self.model.borrow().capture();
        let delay = self
            .model
            .borrow()
            .device_settings()
            .map(|d| d.capture_delay);
        let tuned = self.model.borrow().tuned();
        let changed = self.model.borrow_mut().apply(event);
        // Saved from what the engine reports, so that a rate the radio refused is not.
        if let (Some((rate, filter)), Some((new_rate, new_filter))) =
            (before, self.model.borrow().capture())
        {
            if new_rate != rate {
                self.save(Saved::SampleRate(new_rate));
            }
            if new_filter != filter {
                self.save(Saved::TunerBandwidth(new_filter));
            }
        }
        let new_delay = self
            .model
            .borrow()
            .device_settings()
            .map(|d| d.capture_delay);
        if let (Some(old), Some(new)) = (delay, new_delay)
            && old != new
        {
            self.save(Saved::CaptureDelay(new));
        }
        let now = self.model.borrow().tuned();
        if tuned.is_some()
            && now != tuned
            && let Some((device, vfo)) = now
        {
            self.save(Saved::Tuned { device, vfo });
        }
        // A new start begins with empty pictures; after a stop they stay to be looked at.
        if !was_running && self.model.borrow().running() {
            self.spectrum.borrow_mut().clear();
            self.draw();
        }
        changed
    }

    fn send(&self, command: Command) {
        if let Command::SetFrameRate(rate) = command {
            self.save(Saved::FrameRate(rate));
        }
        self.shown.borrow_mut().awaiting += 1;
        if self.commands.send(command).is_err() {
            tracing::error!(event = "engine_gone", "the engine is not listening");
        }
    }

    /// Let the view model deal with something the user did, send what it asks, and show it.
    fn act(&self, done: impl FnOnce(&mut ViewModel) -> Option<Command>) {
        let command = done(&mut self.model.borrow_mut());
        if let Some(command) = command {
            self.send(command);
        }
        self.refresh();
    }

    /// Put the view model on the window.
    fn refresh(&self) {
        let Some(window) = self.window.upgrade() else {
            return;
        };
        let model = self.model.borrow();
        let mut shown = self.shown.borrow_mut();

        let names = model.device_names();
        if shown.devices.as_ref() != Some(&names) {
            let list: Vec<SharedString> = names.iter().map(Into::into).collect();
            // The list before the index: setting a list resets which entry is chosen.
            window.set_devices(ModelRc::new(VecModel::from(list)));
            shown.devices = Some(names);
        }
        window.set_selected_device(model.selected_index());

        let station = model.text_of(Target::Station);
        if shown.station.as_ref() != Some(&station) {
            window.set_station_text(station.as_str().into());
            shown.station = Some(station);
        }
        let center = model.text_of(Target::Center);
        if shown.center.as_ref() != Some(&center) {
            window.set_center_text(center.as_str().into());
            shown.center = Some(center);
        }
        window.set_step_index(i32::try_from(model.step_index()).unwrap_or(0));

        window.set_running(model.running());
        window.set_can_start(model.can_start());
        window.set_status(model.status().into());
        window.set_error(model.error().into());

        let (at, width) = model.marker().unwrap_or((-1.0, 0.0));
        window.set_marker(at);
        window.set_marker_width(width);
        window.set_marker_side(model.marker_side());
        let labels: Vec<SharedString> = model.axis_labels().into_iter().map(Into::into).collect();
        if shown.axis != labels {
            window.set_axis_labels(ModelRc::new(VecModel::from(labels.clone())));
            shown.axis = labels;
        }

        window.set_losing_text(model.losing_text().into());

        // A list before its index: setting a list resets which entry is chosen.
        let list = |names: &[String]| {
            let names: Vec<SharedString> = names.iter().map(Into::into).collect();
            ModelRc::new(VecModel::from(names))
        };
        let rates = model.rate_names();
        let new_rates = shown.sample_rates != rates;
        if new_rates {
            window.set_sample_rates(list(&rates));
            shown.sample_rates = rates;
        }
        if new_rates || shown.awaiting == 0 {
            window.set_sample_rate_index(model.rate_index());
        }
        let delays = model.delay_names();
        let new_delays = shown.delays != delays;
        if new_delays {
            window.set_delays(list(&delays));
            shown.delays = delays;
        }
        if new_delays || shown.awaiting == 0 {
            window.set_delay_index(model.delay_index());
        }
        let filters = model.filter_names();
        let new_filters = shown.filters != filters;
        if new_filters {
            window.set_filter_widths(list(&filters));
            shown.filters = filters;
        }
        if new_filters || shown.awaiting == 0 {
            window.set_filter_index(model.filter_index());
        }

        window.set_narrow(model.narrow());
        window.set_fm(model.fm());
        window.set_am(model.am());
        window.set_ssb(model.ssb());
        let widths = model.width_names();
        let new_widths = shown.widths != widths;
        if new_widths {
            window.set_widths(list(&widths));
            shown.widths = widths;
        }
        if new_widths || shown.awaiting == 0 {
            window.set_width_index(model.width_index());
        }
        window.set_gain_known(model.gain_known());
        window.set_gain_text(model.gain_text().into());
        window.set_level_text(model.level_text().into());

        let width = model.width_text();
        let rate = model.frame_rate_text();
        if shown.rate.as_ref() != Some(&rate) {
            window.set_rate_text(rate.as_str().into());
            shown.rate = Some(rate);
        }
        if shown.width.as_ref() != Some(&width) {
            window.set_width_text(width.as_str().into());
            shown.width = Some(width);
        }
        if shown.awaiting == 0 {
            window.set_mode_index(model.mode_index());
            window.set_de_emphasis_index(model.de_emphasis_index());
            window.set_detector_index(model.detector_index());
            window.set_speed_index(model.speed_index());
            window.set_tuner_agc(model.tuner_agc());
            window.set_rtl_agc(model.rtl_agc());
            window.set_dc_block(model.dc_block());
            // The end of the slider before its position, and never the same as its start.
            window.set_gain_last(model.gain_last().max(1) as f32);
            window.set_gain_position(model.gain_index() as f32);
            window.set_volume(model.volume_percent());
            window.set_muted(model.muted());
            window.set_tone_on(model.tone_on());
            window.set_tone_db(model.tone_db());
            window.set_squelch_on(model.squelch_on());
            window.set_squelch_db(model.squelch_db());
        }
    }
}

fn target(center: bool) -> Target {
    if center {
        Target::Center
    } else {
        Target::Station
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::collections::BTreeSet;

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
        for _ in 0..73 {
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
        button_at(1_400);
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
            folded_sections: vec!["audio".to_owned(), "unknown".to_owned()],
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
        window.invoke_submit_rate("12".into());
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

        // Stopping keeps the picture; the next start clears it.
        link.take(Event::State(state(false, Some("r0"))));
        assert_ne!(picture().as_slice(), blank.as_slice());
        link.take(Event::State(state(true, Some("r0"))));
        assert_eq!(picture().as_slice(), blank.as_slice());

        // The display's controls change nothing in the engine.
        window.invoke_auto_range_toggled(false);
        assert!(!window.get_auto_range());
        window.invoke_floor_moved(-100.0);
        assert_eq!(window.get_bottom_text(), "-100 dB");
        window.invoke_color_map_chosen(2);
        window.invoke_new_rows_only_toggled(true);
        assert!(sent.try_recv().is_err());
    }

    /// The controls that must all be reachable, in alphabetical order.
    const EVERY_CONTROL: &[&str] = &[
        "am detector",
        "audio",
        "auto range",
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
        "mode",
        "muted",
        "new rows only",
        "panel",
        "radio",
        "range",
        "receiver",
        "rtl agc",
        "sample rate",
        "side",
        "squelch level",
        "squelch on",
        "ssb levelling",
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

    /// Enable every control and record its use.
    fn watch_controls(window: &MainWindow, used: &Rc<Used>) {
        window.set_narrow(true);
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
        window.set_squelch_on(true);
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
}
