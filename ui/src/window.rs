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
        link
    }

    /// Take an event from the engine. Returns whether the window needs refreshing.
    fn take(&self, event: Event) -> bool {
        if matches!(event, Event::State(_)) {
            self.shown.borrow_mut().answered();
        }
        self.model.borrow_mut().apply(event)
    }

    fn send(&self, command: Command) {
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
        adapter.set_size(slint::PhysicalSize::new(560, 320));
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
        for _ in 0..10 {
            press(&window, Key::Tab);
            let steps_before = stepped.borrow().len();
            let chosen_before = chosen_step.get();
            press(&window, Key::DownArrow);
            if stepped.borrow().len() > steps_before {
                // A frequency box: Up and Enter work there too.
                press(&window, Key::UpArrow);
                press(&window, Key::Return);
                continue;
            }
            if chosen_step.get() != chosen_before {
                continue;
            }
            let before = looked.get();
            press(&window, " ");
            looked_at |= looked.get() > before;
        }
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

        // The scroll wheel steps over the frequency boxes and nowhere else.
        let mut over = Vec::new();
        for y in (4..320).step_by(8) {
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
