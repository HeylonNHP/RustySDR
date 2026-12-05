//! Connects the window to the view model and the message channels.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use flume::{Receiver, Sender};
use messages::{Command, Event};
use slint::{ComponentHandle, ModelRc, SharedString, Timer, TimerMode, VecModel};
use thiserror::Error;

use crate::generated::MainWindow;
use crate::view_model::{Target, ViewModel};

/// How often events from the engine are taken up.
const EVENT_POLL: Duration = Duration::from_millis(50);

/// The window could not be shown.
#[derive(Debug, Error)]
#[error("could not open the window: {0}")]
pub struct UiError(#[from] slint::PlatformError);

/// Show the window and run it until it is closed. Must be called on the main thread.
///
/// # Errors
///
/// Returns [`UiError`] if there is no display or the window cannot be made.
pub fn run(commands: Sender<Command>, events: Receiver<Event>) -> Result<(), UiError> {
    let window = MainWindow::new()?;
    let link = Link::connect(&window, commands);

    let timer = Timer::default();
    timer.start(TimerMode::Repeated, EVENT_POLL, move || {
        let mut changed = false;
        for event in events.try_iter() {
            changed |= link.take(event);
        }
        if changed {
            link.refresh();
        }
    });

    window.run()?;
    Ok(())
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
}

impl Link {
    /// Set up the window's callbacks.
    fn connect(window: &MainWindow, commands: Sender<Command>) -> Self {
        let link = Self {
            window: window.as_weak(),
            model: Rc::default(),
            shown: Rc::default(),
            commands,
        };
        let steps: Vec<SharedString> = ViewModel::step_names()
            .into_iter()
            .map(Into::into)
            .collect();
        window.set_steps(ModelRc::new(VecModel::from(steps)));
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
        link
    }

    /// Mode, de-emphasis and channel width.
    fn connect_channel(&self, window: &MainWindow) {
        window.on_choose_mode({
            let link = self.clone();
            move |index| link.act(|model| model.choose_mode(index))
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
        if matches!(event, Event::State(_)) {
            self.shown.borrow_mut().answered();
        }
        self.model.borrow_mut().apply(event)
    }

    fn send(&self, command: Command) {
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

        window.set_narrow(model.narrow());
        window.set_gain_known(model.gain_known());
        window.set_gain_text(model.gain_text().into());
        window.set_level_text(model.level_text().into());

        let width = model.width_text();
        if shown.width.as_ref() != Some(&width) {
            window.set_width_text(width.as_str().into());
            shown.width = Some(width);
        }
        if shown.awaiting == 0 {
            window.set_mode_index(model.mode_index());
            window.set_de_emphasis_index(model.de_emphasis_index());
            window.set_width_index(model.width_index());
            window.set_tuner_agc(model.tuner_agc());
            window.set_rtl_agc(model.rtl_agc());
            window.set_dc_block(model.dc_block());
            // The end of the slider before its position, and never the same as its start.
            window.set_gain_last(model.gain_last().max(1) as f32);
            window.set_gain_position(model.gain_index() as f32);
            window.set_volume(model.volume_percent());
            window.set_muted(model.muted());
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
        adapter.set_size(slint::PhysicalSize::new(560, 500));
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
        for _ in 0..24 {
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
        assert_eq!(
            reached,
            [
                "dc block",
                "de-emphasis",
                "gain",
                "mode",
                "muted",
                "rtl agc",
                "squelch level",
                "squelch on",
                "tuner agc",
                "volume",
                "width",
                "width typed",
            ],
            "every control works by keyboard"
        );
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

        // The scroll wheel steps over the frequency boxes and nowhere else.
        let mut over = Vec::new();
        for y in (4..500).step_by(8) {
            let before = scrolled.borrow().len();
            window
                .window()
                .dispatch_event(WindowEvent::PointerScrolled {
                    position: slint::LogicalPosition::new(200.0, y as f32),
                    delta_x: 0.0,
                    delta_y: 60.0,
                });
            if scrolled.borrow().len() > before {
                over.push(y);
            }
        }
        assert!(scrolled.borrow().contains(&(false, 60.0)), "station box");
        assert!(scrolled.borrow().contains(&(true, 60.0)), "centre box");
        // Two boxes about 32 pixels high.
        assert!((6..=10).contains(&over.len()), "{over:?}");

        typing_is_only_overwritten_by_news(&window);
        a_slider_is_not_pulled_back_by_an_old_state(&window);
    }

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
        window.set_gain_known(true);
        window.set_gain_last(2.0);
        window.set_squelch_on(true);
        window.set_mode_index(0);
        window.set_de_emphasis_index(0);
        window.set_width_index(0);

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

    /// Run from the test above, which owns the platform.
    fn a_slider_is_not_pulled_back_by_an_old_state(window: &MainWindow) {
        use crate::view_model::tests::state;

        let (commands, sent) = flume::unbounded();
        let link = Link::connect(window, commands);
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
        let link = Link::connect(window, commands);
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
