//! Connects the window to the view model and the message channels.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use flume::{Receiver, Sender};
use messages::{Command, Event, SpectrumFrame};
use slint::{
    ComponentHandle, Image, LogicalSize, ModelRc, SharedString, Timer, TimerMode, VecModel,
};
use thiserror::Error;

use crate::generated::{MainWindow, ScannerWindow, Tick};
use crate::measure::{Meter, Report};
use crate::saved::{
    ChannelListInfo, ChannelLists, Layout, ModelDownloads, SECTIONS, Saved, Verbose, WindowWatch,
};
use crate::spectrum::{DisplayOptions, Grid, Line, MAX_PIXELS, Spectrum};
use crate::startup::Startup;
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
    mut startup: Startup,
) -> Result<Option<Report>, UiError> {
    let window = MainWindow::new()?;
    let link = Link::connect(&window, commands, &display);
    link.restore(&window, layout, save);
    link.saved_lists.borrow_mut().source = startup.channel_lists.take().map(Rc::new);
    *link.models.borrow_mut() = startup.models.take().map(Rc::new);
    let verbose = Rc::new(verbose);
    link.connect_verbose(&window, &verbose);
    // The scanner's window is shown on its own; left open it would keep the program running
    // after the main window is closed.
    window.window().on_close_requested({
        let link = link.clone();
        move || {
            if let Some(scanner) = link.scanner.borrow().as_ref() {
                let _ = scanner.hide();
            }
            slint::CloseRequestResponse::HideWindow
        }
    });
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
    let quit = Arc::clone(&startup.quit);
    timer.start(TimerMode::Repeated, EVENT_POLL, move || {
        if quit.load(Ordering::Relaxed)
            && let Err(error) = slint::quit_event_loop()
        {
            tracing::warn!(event = "quit_failed", %error);
        }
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
    link_for_meter
        .model
        .borrow_mut()
        .after_start(startup.scan, startup.record);
    if startup.start {
        // The engine looks for radios before it takes this, and chooses an only one.
        link_for_meter.send(Command::Start);
    }
    if let Some(measure) = startup.measure {
        link_for_meter
            .meter
            .borrow_mut()
            .measure(measure, Instant::now());
    }

    window.run()?;
    // The scanner's window and the link hold each other; let go.
    if let Some(scanner) = link_for_meter.scanner.borrow_mut().take() {
        let _ = scanner.hide();
    }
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
    ppm: Option<String>,
    ppm_asked: bool,
    hold: Option<String>,
    hold_asked: bool,
    recording_folder: Option<String>,
    recording_folder_asked: bool,
    recording_rates: Vec<String>,
    margin: Option<String>,
    margin_asked: bool,
    rate: Option<String>,
    rate_asked: bool,
    sample_rates: Vec<String>,
    fft_sizes: Vec<String>,
    delays: Vec<String>,
    widths: Vec<String>,
    filters: Vec<String>,
    /// Commands sent whose state has not come back. While there are any, the controls are left
    /// as the user put them: an older state would pull a slider back under the pointer.
    awaiting: u32,
}

/// The noise blanker's and the noise reduction's controls.
fn show_noise_controls(window: &MainWindow, model: &ViewModel) {
    window.set_noise_blanking_on(model.noise_blanking_on());
    window.set_noise_blanking_times(model.noise_blanking_times());
    window.set_noise_method_index(model.noise_method_index());
    window.set_model_phase(model.model_phase());
    window.set_model_fraction(model.model_fraction());
    window.set_model_text(model.model_text().into());
    window.set_noise_reduction_on(model.noise_reduction_on());
    window.set_noise_reduction_db(model.noise_reduction_db());
}

impl Shown {
    /// The spectrum's number of bins: the list when it has changed, and the choice unless the
    /// user's own is still to be answered.
    fn show_fft_sizes(&mut self, window: &MainWindow, model: &ViewModel) {
        let sizes = model.fft_size_names();
        let new_sizes = self.fft_sizes != sizes;
        if new_sizes {
            let names: Vec<SharedString> = sizes.iter().map(Into::into).collect();
            window.set_fft_sizes(ModelRc::new(VecModel::from(names)));
            self.fft_sizes = sizes;
        }
        if new_sizes || self.awaiting == 0 {
            window.set_fft_size_index(model.fft_size_index());
        }
    }

    /// The recording section, which is written only when it has changed.
    fn show_recording(&mut self, window: &MainWindow, model: &ViewModel) {
        let folder = model.recording_folder();
        if self.recording_folder.as_ref() != Some(&folder) {
            window.set_recording_folder(folder.as_str().into());
            self.recording_folder = Some(folder);
        }
        let rates = ViewModel::recording_rate_names();
        if self.recording_rates != rates {
            window.set_recording_rates(
                rates
                    .iter()
                    .map(SharedString::from)
                    .collect::<Vec<_>>()
                    .as_slice()
                    .into(),
            );
            self.recording_rates = rates;
            window.set_recording_rate_index(model.recording_rate_index());
        }
        window.set_recording_flac(model.recording_flac_shown());
        window.set_recording_active(model.recording_active());
        window.set_recording_can_toggle(model.recording_can_toggle());
        window.set_recording_button_text(model.recording_button_text().into());
        window.set_recording_text(model.recording_text().into());
    }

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
        if std::mem::take(&mut self.ppm_asked) {
            self.ppm = None;
        }
        if std::mem::take(&mut self.hold_asked) {
            self.hold = None;
        }
        if std::mem::take(&mut self.recording_folder_asked) {
            self.recording_folder = None;
        }
        if std::mem::take(&mut self.margin_asked) {
            self.margin = None;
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
    /// The grid whose labels the window shows.
    grid: Rc<RefCell<Grid>>,
    /// Counts what is drawn.
    meter: Rc<RefCell<Meter>>,
    /// Where settings to be kept go, once there is somewhere.
    save: Rc<RefCell<Option<Sender<Saved>>>>,
    /// The scanner's window, made the first time it is asked for.
    scanner: Rc<RefCell<Option<ScannerWindow>>>,
    /// What the scanner window's list showed last.
    scanner_channels: Rc<RefCell<Vec<String>>>,
    /// What the scanner window's excluded list showed last.
    scanner_excluded: Rc<RefCell<Vec<String>>>,
    /// The saved channel lists, where there are any, and what the window's dropdown holds.
    saved_lists: Rc<RefCell<SavedLists>>,
    /// Fetching the neural model, where the program can.
    models: Rc<RefCell<Option<Rc<ModelDownloads>>>>,
}

/// Where the saved channel lists are kept, and the ones the dropdown shows.
#[derive(Default)]
struct SavedLists {
    source: Option<Rc<ChannelLists>>,
    shown: Vec<ChannelListInfo>,
}

/// The labels for a grid's lines, as the window takes them.
fn ticks(lines: &[Line]) -> ModelRc<Tick> {
    ModelRc::new(VecModel::from(
        lines
            .iter()
            .map(|line| Tick {
                pos: line.pos,
                text: line.text.as_str().into(),
            })
            .collect::<Vec<_>>(),
    ))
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
            grid: Rc::default(),
            meter: Rc::new(RefCell::new(Meter::new(Instant::now()))),
            save: Rc::default(),
            scanner: Rc::default(),
            scanner_channels: Rc::default(),
            scanner_excluded: Rc::default(),
            saved_lists: Rc::default(),
            models: Rc::default(),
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
        let holds: Vec<SharedString> = ViewModel::hold_names()
            .into_iter()
            .map(Into::into)
            .collect();
        window.set_holds(ModelRc::new(VecModel::from(holds)));
        let margins: Vec<SharedString> = ViewModel::margin_names()
            .into_iter()
            .map(Into::into)
            .collect();
        window.set_margins(ModelRc::new(VecModel::from(margins)));
        link.refresh();

        window.on_open_scanner({
            let link = link.clone();
            move || link.open_scanner()
        });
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
        link.connect_model_download(window);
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
        link.connect_zero_tail(window);
        link.connect_recording(window);
        link.connect_levels(window);
        link.connect_display(window);
        link.connect_frame_rate(window);
        link.connect_capture(window);
        // The last tuning sent from the pictures, so a drag sends only when the frequency changes.
        let last = Rc::new(RefCell::new(None));
        window.on_picture_clicked({
            let link = link.clone();
            let last = last.clone();
            move |across| {
                let command = link.model.borrow_mut().click(across);
                if let Some(command) = command.clone() {
                    link.shown.borrow_mut().ask(Target::Station);
                    link.send(command);
                }
                *last.borrow_mut() = command;
                link.refresh();
            }
        });
        window.on_picture_dragged({
            let link = link.clone();
            move |across| {
                let command = link.model.borrow_mut().click(across);
                if command.is_some() && *last.borrow() != command {
                    link.shown.borrow_mut().ask(Target::Station);
                    if let Some(command) = command.clone() {
                        link.send(command);
                    }
                    *last.borrow_mut() = command;
                    link.refresh();
                }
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
        window.set_plot_share(layout.plot_percent.clamp(15, 85) as f32 / 100.0);
        let open = |name: &str| !layout.folded_sections.iter().any(|folded| folded == name);
        let [radio, receiver, audio, recording, display, diagnostics] = SECTIONS;
        window.set_radio_open(open(radio));
        window.set_receiver_open(open(receiver));
        window.set_audio_open(open(audio));
        window.set_recording_open(open(recording));
        window.set_display_open(open(display));
        window.set_diagnostics_open(open(diagnostics));

        self.model.borrow_mut().restore_scanner(&layout.scanner);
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
            "split" => Saved::PlotPercent((window.get_plot_share() * 100.0).round() as u32),
            // A section was folded or opened.
            _ => {
                let open = [
                    window.get_radio_open(),
                    window.get_receiver_open(),
                    window.get_audio_open(),
                    window.get_recording_open(),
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
        window.on_auto_range_db_moved({
            let link = self.clone();
            move |db| {
                let height = {
                    let mut spectrum = link.spectrum.borrow_mut();
                    spectrum.set_auto_range(db);
                    spectrum.auto_range()
                };
                link.save(Saved::AutoRangeDb(height));
                link.show_scale();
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
        window.on_choose_fft_size({
            let link = self.clone();
            move |index| link.act(|model| model.choose_fft_size(index))
        });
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
        window.set_auto_range_db(spectrum.auto_range().round());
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
        // The window still holds the pictures it is showing, so each is drawn into the other of
        // two buffers, which the window let go of when it took the newer picture.
        let plot = spectrum.plot(size.width, size.plot_height);
        window.set_plot_image(Image::from_rgb8(plot));
        let waterfall = spectrum.waterfall(size.width, size.waterfall_height);
        window.set_waterfall_image(Image::from_rgb8(waterfall));
        // The greyed sliders show where the automatic scale is.
        if spectrum.automatic() {
            let (floor, range) = spectrum.levels();
            window.set_floor_db(floor.round());
            window.set_range_db(range.round());
        }
        // The labels beside the grid's lines are written only when a line has moved.
        let grid = spectrum.grid(size.width, size.plot_height);
        let mut shown = self.grid.borrow_mut();
        if *shown != grid {
            window.set_freq_ticks(ticks(&grid.columns));
            window.set_db_ticks(ticks(&grid.rows));
            *shown = grid;
        }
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
        window.on_submit_ppm({
            let link = self.clone();
            move |text| {
                let command = link.model.borrow_mut().submit_ppm(&text);
                if let Some(command) = command {
                    link.shown.borrow_mut().ppm_asked = true;
                    link.send(command);
                }
                link.refresh();
            }
        });
        window.on_abandon_ppm({
            let link = self.clone();
            move || {
                link.shown.borrow_mut().ppm = None;
                link.refresh();
            }
        });
        window.on_choose_direct_sampling({
            let link = self.clone();
            move |index| link.act(|model| model.choose_direct_sampling(index))
        });
        window.on_offset_tuning_toggled({
            let link = self.clone();
            move |on| link.act(|model| Some(model.set_offset_tuning(on)))
        });
        window.on_bias_tee_toggled({
            let link = self.clone();
            move |on| link.act(|model| Some(model.set_bias_tee(on)))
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

    /// The recording section's controls.
    fn connect_recording(&self, window: &MainWindow) {
        window.on_choose_recording_format({
            let link = self.clone();
            move |index| link.act(|model| model.choose_recording_format(index))
        });
        window.on_choose_recording_rate({
            let link = self.clone();
            move |index| link.act(|model| model.choose_recording_rate(index))
        });
        window.on_recording_stereo_toggled({
            let link = self.clone();
            move |on| link.act(|model| Some(model.set_recording_stereo(on)))
        });
        window.on_recording_flac_level_moved({
            let link = self.clone();
            move |level| link.act(|model| model.move_recording_flac_level(level))
        });
        window.on_recording_skip_toggled({
            let link = self.clone();
            move |on| link.act(|model| Some(model.set_recording_skip_silence(on)))
        });
        window.on_record_clicked({
            let link = self.clone();
            move || link.act(ViewModel::toggle_recording)
        });
        window.on_submit_recording_folder({
            let link = self.clone();
            move |text| {
                let command = link.model.borrow_mut().submit_recording_folder(&text);
                if let Some(command) = command {
                    link.shown.borrow_mut().recording_folder_asked = true;
                    link.send(command);
                }
                link.refresh();
            }
        });
        window.on_abandon_recording_folder({
            let link = self.clone();
            move || {
                link.shown.borrow_mut().recording_folder = None;
                link.refresh();
            }
        });
    }

    /// The zero-tail squelch's box and hold time.
    fn connect_zero_tail(&self, window: &MainWindow) {
        window.on_tail_toggled({
            let link = self.clone();
            move |on| link.act(|model| model.set_tail_on(on))
        });
        window.on_choose_hold({
            let link = self.clone();
            move |index| {
                link.shown.borrow_mut().hold_asked = true;
                link.act(|model| model.choose_hold(index));
            }
        });
        window.on_submit_hold({
            let link = self.clone();
            move |text| {
                let command = link.model.borrow_mut().submit_hold(&text);
                if let Some(command) = command {
                    link.shown.borrow_mut().hold_asked = true;
                    link.send(command);
                }
                link.refresh();
            }
        });
        window.on_abandon_hold({
            let link = self.clone();
            move || {
                link.shown.borrow_mut().hold = None;
                link.refresh();
            }
        });
        window.on_choose_margin({
            let link = self.clone();
            move |index| {
                link.shown.borrow_mut().margin_asked = true;
                link.act(|model| model.choose_margin(index));
            }
        });
        window.on_submit_margin({
            let link = self.clone();
            move |text| {
                let command = link.model.borrow_mut().submit_margin(&text);
                if let Some(command) = command {
                    link.shown.borrow_mut().margin_asked = true;
                    link.send(command);
                }
                link.refresh();
            }
        });
        window.on_abandon_margin({
            let link = self.clone();
            move || {
                link.shown.borrow_mut().margin = None;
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
        window.on_choose_noise_method({
            let link = self.clone();
            move |index| link.act(|model| model.choose_noise_method(index))
        });
        window.on_noise_blanking_changed({
            let link = self.clone();
            move |on, times| link.act(|model| model.set_noise_blanking(on, times))
        });
        window.on_noise_reduction_changed({
            let link = self.clone();
            move |on, db| link.act(|model| model.set_noise_reduction(on, db))
        });
        window.on_choose_stereo({
            let link = self.clone();
            move |index| link.act(|model| model.choose_stereo(index))
        });
        window.on_click_suppressor_toggled({
            let link = self.clone();
            move |on| link.act(|model| model.set_click_suppressor(on))
        });
        window.on_stereo_threshold_moved({
            let link = self.clone();
            move |db| link.act(|model| model.move_stereo_threshold(db))
        });
        window.on_high_pass_toggled({
            let link = self.clone();
            move |high, low| link.act(|model| model.set_cut(high, low))
        });
        window.on_low_pass_toggled({
            let link = self.clone();
            move |high, low| link.act(|model| model.set_cut(high, low))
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

    /// The question about fetching the neural model, and its progress.
    fn connect_model_download(&self, window: &MainWindow) {
        let link = self;
        window.on_download_model({
            let link = link.clone();
            move || {
                if let Some(models) = link.models.borrow().as_ref() {
                    (models.start)();
                }
                link.act(|model| {
                    model.model_download_asked();
                    None
                });
            }
        });
        window.on_decline_model({
            let link = link.clone();
            move || {
                link.act(|model| {
                    model.model_declined();
                    None
                });
            }
        });
        window.on_cancel_download({
            let link = link.clone();
            move || {
                if let Some(models) = link.models.borrow().as_ref() {
                    (models.cancel)();
                }
            }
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
        // A model that has just arrived: make the choice again that asked for it.
        let retry = self.model.borrow_mut().take_model_retry();
        if let Some(command) = retry {
            self.send(command);
        }
        let asked_at_start = self.model.borrow_mut().take_after_start();
        for command in asked_at_start {
            // The scanner's window is where a scan is watched and stopped.
            if matches!(command, Command::StartScan(_)) {
                self.open_scanner();
            }
            self.send(command);
        }
        changed
    }

    fn send(&self, command: Command) {
        match &command {
            Command::SetFrameRate(rate) => self.save(Saved::FrameRate(*rate)),
            Command::SetFftSize(size) => self.save(Saved::FftSize(*size)),
            Command::SetRecording(settings) => {
                self.save(Saved::RecordingFormat(settings.format));
                self.save(Saved::RecordingRate(settings.rate));
                self.save(Saved::RecordingStereo(settings.stereo));
                self.save(Saved::RecordingSkipSilence(settings.skip_silence));
                self.save(Saved::RecordingFlacLevel(settings.flac_level));
            },
            Command::SetRecordingFolder(folder) => {
                self.save(Saved::RecordingFolder(folder.clone()));
            },
            _ => {},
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
    /// Show the scanner's window, making it the first time.
    fn open_scanner(&self) {
        let existing = self.scanner.borrow().is_some();
        if !existing {
            let Ok(window) = ScannerWindow::new() else {
                self.model
                    .borrow_mut()
                    .scanner_message("The scanner window could not be opened.".to_owned());
                return;
            };
            {
                let model = self.model.borrow();
                let panel = model.scanner();
                window.set_range_mode(panel.range);
                window.set_from_text(panel.from.as_str().into());
                window.set_to_text(panel.to.as_str().into());
                window.set_threshold(panel.threshold_db);
                window.set_settle_text(panel.settle_ms.as_str().into());
                window.set_resume_text(panel.resume_s.as_str().into());
                window.set_hold_text(panel.hold_s.as_str().into());
            }
            self.connect_scanner(&window);
            *self.scanner.borrow_mut() = Some(window);
            self.refresh_saved_lists(None);
        }
        self.refresh_scanner();
        if let Some(window) = &*self.scanner.borrow() {
            let _ = window.show();
        }
    }

    fn connect_scanner(&self, window: &ScannerWindow) {
        window.on_edited({
            let link = self.clone();
            move |range, from, to, threshold, settle, resume, hold| {
                link.model
                    .borrow_mut()
                    .scanner_edited(range, &from, &to, threshold, &settle, &resume, &hold);
                link.save_scanner();
                link.refresh_scanner();
            }
        });
        window.on_start_stop({
            let link = self.clone();
            move || link.act(ViewModel::scan_toggle)
        });
        window.on_add_channel({
            let link = self.clone();
            move |text| {
                link.model.borrow_mut().add_channel(&text);
                link.save_scanner();
                link.refresh_scanner();
            }
        });
        window.on_remove_channel({
            let link = self.clone();
            move |index| {
                link.model.borrow_mut().remove_channel(index);
                link.save_scanner();
                link.refresh_scanner();
            }
        });
        window.on_clear_channels({
            let link = self.clone();
            move || {
                link.model.borrow_mut().clear_channels();
                link.save_scanner();
                link.refresh_scanner();
            }
        });
        window.on_toggle_channel({
            let link = self.clone();
            move |index| {
                link.model.borrow_mut().toggle_channel(index);
                link.save_scanner();
                link.refresh_scanner();
            }
        });
        window.on_import_file({
            let link = self.clone();
            move |path| {
                match std::fs::read_to_string(path.as_str()) {
                    Ok(text) => link.model.borrow_mut().import_channels(&text),
                    Err(error) => link
                        .model
                        .borrow_mut()
                        .scanner_message(format!("Could not read {path}: {error}.")),
                }
                link.save_scanner();
                link.refresh_scanner();
            }
        });
        window.on_export_file({
            let link = self.clone();
            move |path| {
                let text = link.model.borrow().export_channels();
                let message = match std::fs::write(path.as_str(), text) {
                    Ok(()) => format!("Saved the list to {path}."),
                    Err(error) => format!("Could not write {path}: {error}."),
                };
                link.model.borrow_mut().scanner_message(message);
                link.refresh_scanner();
            }
        });
        window.on_load_list({
            let link = self.clone();
            move |index| link.load_saved_list(index)
        });
        window.on_save_list({
            let link = self.clone();
            move |name| link.save_saved_list(name.trim())
        });
        window.on_delete_list({
            let link = self.clone();
            move |index| link.delete_saved_list(index)
        });
        window.on_add_excluded({
            let (link, weak) = (self.clone(), window.as_weak());
            move |text| {
                link.model.borrow_mut().add_excluded(&text);
                link.excluded_edited(&weak);
            }
        });
        window.on_change_excluded({
            let (link, weak) = (self.clone(), window.as_weak());
            move |index, text| {
                link.model.borrow_mut().change_excluded(index, &text);
                link.excluded_edited(&weak);
            }
        });
        window.on_remove_excluded({
            let link = self.clone();
            move |index| {
                link.model.borrow_mut().remove_excluded(index);
                link.save_scanner();
                link.refresh_scanner();
            }
        });
    }

    /// The saved list at `index` of the dropdown, and where the lists are kept.
    fn saved_list_at(&self, index: i32) -> Option<(Rc<ChannelLists>, ChannelListInfo)> {
        let lists = self.saved_lists.borrow();
        let source = lists.source.clone()?;
        let entry = usize::try_from(index)
            .ok()
            .and_then(|i| lists.shown.get(i))?
            .clone();
        Some((source, entry))
    }

    fn load_saved_list(&self, index: i32) {
        let Some((source, entry)) = self.saved_list_at(index) else {
            return;
        };
        match (source.load)(&entry.name) {
            Ok(text) => {
                self.model.borrow_mut().use_channel_list(&entry.name, &text);
                self.save_scanner();
            },
            Err(error) => self.model.borrow_mut().scanner_message(format!(
                "Could not load \u{201c}{}\u{201d}: {error}",
                entry.name
            )),
        }
        self.refresh_scanner();
    }

    fn save_saved_list(&self, name: &str) {
        let source = self.saved_lists.borrow().source.clone();
        let message = match source {
            None => "There is nowhere to keep saved lists.".to_owned(),
            Some(_) if name.is_empty() => "Type a name to save the list under.".to_owned(),
            Some(_) if self.model.borrow().scanner().channels.is_empty() => {
                "The list is empty; there is nothing to save.".to_owned()
            },
            Some(source) => {
                let csv = self.model.borrow().export_channels();
                match (source.save)(name, &csv) {
                    Ok(()) => {
                        self.refresh_saved_lists(Some(name));
                        format!("Saved the list as \u{201c}{name}\u{201d}.")
                    },
                    Err(error) => format!("Could not save the list: {error}"),
                }
            },
        };
        self.model.borrow_mut().scanner_message(message);
        self.refresh_scanner();
    }

    fn delete_saved_list(&self, index: i32) {
        let Some((source, entry)) = self.saved_list_at(index) else {
            return;
        };
        let message = if entry.built_in {
            format!(
                "\u{201c}{}\u{201d} comes with the program and cannot be deleted.",
                entry.name
            )
        } else {
            match (source.delete)(&entry.name) {
                Ok(()) => {
                    self.refresh_saved_lists(None);
                    format!("Deleted \u{201c}{}\u{201d}.", entry.name)
                },
                Err(error) => format!("Could not delete the list: {error}"),
            }
        };
        self.model.borrow_mut().scanner_message(message);
        self.refresh_scanner();
    }

    /// Read the saved lists again into the scanner window's dropdown, choosing `select` if it is
    /// there, and otherwise keeping the choice as near as it can be.
    fn refresh_saved_lists(&self, select: Option<&str>) {
        let Some(source) = self.saved_lists.borrow().source.clone() else {
            return;
        };
        let entries = match (source.list)() {
            Ok(entries) => entries,
            Err(error) => {
                self.model
                    .borrow_mut()
                    .scanner_message(format!("Could not read the saved lists: {error}"));
                return;
            },
        };
        if let Some(window) = &*self.scanner.borrow() {
            let names: Vec<SharedString> = entries
                .iter()
                .map(|e| {
                    if e.built_in {
                        format!("{} (built in)", e.name).into()
                    } else {
                        e.name.as_str().into()
                    }
                })
                .collect();
            let built_in: Vec<bool> = entries.iter().map(|e| e.built_in).collect();
            let chosen = select
                .and_then(|name| entries.iter().position(|e| e.name == name))
                .unwrap_or_else(|| {
                    usize::try_from(window.get_list_index())
                        .unwrap_or(0)
                        .min(entries.len().saturating_sub(1))
                });
            window.set_list_names(ModelRc::new(VecModel::from(names)));
            window.set_list_built_in(ModelRc::new(VecModel::from(built_in)));
            // After the list: setting a list resets which entry is chosen.
            window.set_list_index(i32::try_from(chosen).unwrap_or(0));
        }
        self.saved_lists.borrow_mut().shown = entries;
    }

    /// After adding or changing an excluded frequency: keep it, and empty the box if it was
    /// taken. A mistyped value stays in the box to be put right.
    fn excluded_edited(&self, window: &slint::Weak<ScannerWindow>) {
        let taken = self.model.borrow().scanner().message.is_empty();
        if taken && let Some(window) = window.upgrade() {
            window.set_new_excluded(SharedString::new());
            window.set_excluded_selected(-1);
        }
        self.save_scanner();
        self.refresh_scanner();
    }

    /// Keep what the scanner window holds, and its list.
    fn save_scanner(&self) {
        let (saved, csv) = {
            let model = self.model.borrow();
            (model.scanner_saved(), model.export_channels())
        };
        self.save(Saved::Scanner(saved));
        self.save(Saved::ScannerChannels(csv));
    }

    /// Bring the scanner window up to date. The boxes being typed in are left alone.
    fn refresh_scanner(&self) {
        let guard = self.scanner.borrow();
        let Some(window) = guard.as_ref() else {
            return;
        };
        let model = self.model.borrow();
        window.set_size_text(model.scan_size_text().into());
        window.set_status_text(model.scan_status_text().into());
        window.set_message(model.scanner().message.as_str().into());
        window.set_button_text(model.scan_button_text().into());
        window.set_scanning(model.scanning());
        window.set_can_start(model.scan_can_start());
        let names = model.channel_names();
        if *self.scanner_channels.borrow() != names {
            let list: Vec<SharedString> = names.iter().map(Into::into).collect();
            window.set_channels(ModelRc::new(VecModel::from(list)));
            *self.scanner_channels.borrow_mut() = names;
        }
        let excluded = model.excluded_names();
        if *self.scanner_excluded.borrow() != excluded {
            let list: Vec<SharedString> = excluded.iter().map(Into::into).collect();
            window.set_excluded(ModelRc::new(VecModel::from(list)));
            // The entry clicked may have moved or gone.
            window.set_excluded_selected(-1);
            *self.scanner_excluded.borrow_mut() = excluded;
        }
    }

    fn refresh(&self) {
        self.refresh_scanner();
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
        window.set_scanning(model.scanning());
        window.set_can_start(model.can_start());
        window.set_status(model.status().into());
        window.set_error(model.error().into());

        let (at, width) = model.marker().unwrap_or((-1.0, 0.0));
        window.set_marker(at);
        window.set_marker_width(width);
        window.set_marker_side(model.marker_side());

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
        shown.show_fft_sizes(&window, &model);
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

        window.set_fm(model.fm());
        window.set_am(model.am());
        window.set_wide_fm(model.wide_fm());
        window.set_stereo_auto(model.stereo_auto());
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
        shown.show_recording(&window, &model);
        if shown.awaiting == 0 {
            window.set_recording_format_index(model.recording_format_index());
            window.set_recording_rate_index(model.recording_rate_index());
            window.set_recording_stereo(model.recording_stereo());
            window.set_recording_skip(model.recording_skip_silence());
            window.set_recording_flac_level(model.recording_flac_level());
        }
        window.set_gain_known(model.gain_known());
        window.set_gain_text(model.gain_text().into());
        window.set_level_text(model.level_text().into());

        let width = model.width_text();
        let hold = model.hold_text();
        let margin = model.margin_text();
        let rate = model.frame_rate_text();
        if shown.rate.as_ref() != Some(&rate) {
            window.set_rate_text(rate.as_str().into());
            shown.rate = Some(rate);
        }
        let ppm = model.ppm_text();
        if shown.ppm.as_ref() != Some(&ppm) {
            window.set_ppm_text(ppm.as_str().into());
            shown.ppm = Some(ppm);
        }
        if shown.width.as_ref() != Some(&width) {
            window.set_width_text(width.as_str().into());
            shown.width = Some(width);
        }
        if shown.hold.as_ref() != Some(&hold) {
            window.set_hold_text(hold.as_str().into());
            window.set_hold_index(model.hold_index());
            shown.hold = Some(hold);
        }
        if shown.margin.as_ref() != Some(&margin) {
            window.set_margin_text(margin.as_str().into());
            window.set_margin_index(model.margin_index());
            shown.margin = Some(margin);
        }
        if shown.awaiting == 0 {
            window.set_mode_index(model.mode_index());
            window.set_de_emphasis_index(model.de_emphasis_index());
            window.set_detector_index(model.detector_index());
            window.set_stereo_index(model.stereo_index());
            window.set_stereo_db(model.stereo_db());
            window.set_click_suppressor(model.click_suppressor());
            window.set_speed_index(model.speed_index());
            window.set_tuner_agc(model.tuner_agc());
            window.set_rtl_agc(model.rtl_agc());
            window.set_dc_block(model.dc_block());
            window.set_direct_sampling_index(model.direct_sampling_index());
            window.set_offset_tuning(model.offset_tuning());
            window.set_bias_tee(model.bias_tee());
            // The end of the slider before its position, and never the same as its start.
            window.set_gain_last(model.gain_last().max(1) as f32);
            window.set_gain_position(model.gain_index() as f32);
            window.set_volume(model.volume_percent());
            window.set_muted(model.muted());
            window.set_high_pass_on(model.high_pass_on());
            window.set_low_pass_on(model.low_pass_on());
            window.set_tone_on(model.tone_on());
            window.set_tone_db(model.tone_db());
            show_noise_controls(&window, &model);
            window.set_tail_on(model.tail_on());
            window.set_hold_index(model.hold_index());
            window.set_margin_index(model.margin_index());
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
mod tests;
