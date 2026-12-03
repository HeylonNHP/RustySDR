//! Connects the window to the view model and the message channels.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use flume::{Receiver, Sender};
use messages::{Command, Event};
use slint::{ComponentHandle, ModelRc, SharedString, Timer, TimerMode, VecModel};
use thiserror::Error;

use crate::generated::MainWindow;
use crate::view_model::ViewModel;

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
    let model = Rc::new(RefCell::new(ViewModel::default()));
    refresh(&window, &model.borrow());

    let send = move |command: Command| {
        if commands.send(command).is_err() {
            tracing::error!(event = "engine_gone", "the engine is not listening");
        }
    };
    // Each callback gets its own handle on the model and on the way to send.
    window.on_start_stop({
        let (model, send, weak) = (Rc::clone(&model), send.clone(), window.as_weak());
        move || {
            let command = model.borrow_mut().start_stop();
            send(command);
            if let Some(window) = weak.upgrade() {
                refresh(&window, &model.borrow());
            }
        }
    });
    window.on_choose_device({
        let (model, send) = (Rc::clone(&model), send.clone());
        move |index| {
            let command = model.borrow_mut().choose(index);
            if let Some(command) = command {
                send(command);
            }
        }
    });
    window.on_rescan({
        let (model, send, weak) = (Rc::clone(&model), send.clone(), window.as_weak());
        move || {
            let command = model.borrow_mut().rescan();
            send(command);
            if let Some(window) = weak.upgrade() {
                refresh(&window, &model.borrow());
            }
        }
    });
    window.on_dismiss_error({
        let (model, weak) = (Rc::clone(&model), window.as_weak());
        move || {
            model.borrow_mut().dismiss_error();
            if let Some(window) = weak.upgrade() {
                refresh(&window, &model.borrow());
            }
        }
    });

    let timer = Timer::default();
    timer.start(TimerMode::Repeated, EVENT_POLL, {
        let weak = window.as_weak();
        move || {
            let mut changed = false;
            for event in events.try_iter() {
                changed |= model.borrow_mut().apply(event);
            }
            if changed && let Some(window) = weak.upgrade() {
                refresh(&window, &model.borrow());
            }
        }
    });

    window.run()?;
    Ok(())
}

/// Put the view model on the window.
fn refresh(window: &MainWindow, model: &ViewModel) {
    let names: Vec<SharedString> = model.device_names().into_iter().map(Into::into).collect();
    // The list before the index: setting a list resets which entry is chosen.
    window.set_devices(ModelRc::new(VecModel::from(names)));
    window.set_selected_device(model.selected_index());
    window.set_running(model.running());
    window.set_can_start(model.can_start());
    window.set_status(model.status().into());
    window.set_error(model.error().into());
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
        window.on_rescan({
            let looked = Rc::clone(&looked);
            move || looked.set(looked.get() + 1)
        });
        window.show().expect("show");
        adapter.set_size(slint::PhysicalSize::new(560, 240));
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

        // Tab reaches the other controls and comes round to Start again.
        let mut looked_at_step = None;
        for step in 1..=6 {
            press(&window, Key::Tab);
            let before = looked.get();
            press(&window, " ");
            if looked.get() > before {
                looked_at_step = Some(step);
                break;
            }
        }
        assert!(looked_at_step.is_some(), "Tab must reach Look again");
    }
}
