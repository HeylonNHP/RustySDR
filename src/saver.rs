//! Writes the settings the window reports into the config, on a thread of its own.
//!
//! Dragging a slider or an edge reports many values. They are gathered until the changes stop for
//! a moment, and only the newest of each is written.

use std::mem::discriminant;
use std::path::PathBuf;
use std::thread::JoinHandle;
use std::time::Duration;

use flume::{Receiver, RecvTimeoutError, Sender};
use messages::{Event, TunerBandwidth};
use settings::store::{Setting, save_settings};
use ui::Saved;

/// How long without a change before writing.
const QUIET: Duration = Duration::from_millis(500);

/// The writer thread. Dropping it without [`finish`](Self::finish) may lose the last changes.
pub(crate) struct Saver {
    thread: JoinHandle<()>,
    stop: Sender<()>,
}

impl Saver {
    /// Start writing what arrives on `changes` into the config in `dir`. A failure is logged
    /// and sent to `events` for the user to see.
    pub(crate) fn spawn(
        dir: PathBuf,
        changes: Receiver<Saved>,
        events: Sender<Event>,
    ) -> std::io::Result<Self> {
        let (stop, stopped) = flume::bounded(1);
        let span = tracing::Span::current();
        let thread = std::thread::Builder::new()
            .name("settings".into())
            .spawn(move || {
                let _entered = span.enter();
                run(&changes, &stopped, |waiting| {
                    if let Err(error) = save_settings(&dir, waiting) {
                        tracing::error!(event = "config_save_failed", %error);
                        // The window may already be closed.
                        let _ = events.send(Event::Error(format!(
                            "Could not save the settings: {error}."
                        )));
                    } else {
                        tracing::info!(event = "config_saved", settings = ?waiting);
                    }
                });
            })?;
        Ok(Self { thread, stop })
    }

    /// Write what is still waiting and end the thread.
    pub(crate) fn finish(self) {
        let _ = self.stop.send(());
        if self.thread.join().is_err() {
            tracing::error!(event = "settings_writer_panicked", "settings may be lost");
        }
    }
}

fn run(changes: &Receiver<Saved>, stopped: &Receiver<()>, mut write: impl FnMut(&[Setting])) {
    let mut waiting: Vec<Setting> = Vec::new();
    // Once asked to end it stays asked: the question is only in the channel once.
    let mut finishing = false;
    loop {
        finishing |= !matches!(stopped.try_recv(), Err(flume::TryRecvError::Empty));
        match changes.recv_timeout(QUIET) {
            Ok(change) => keep(&mut waiting, setting(change)),
            Err(error) => {
                if !waiting.is_empty() {
                    write(&waiting);
                    waiting.clear();
                }
                // Asked to end before this last, empty wait; or nothing more can arrive.
                if finishing || error == RecvTimeoutError::Disconnected {
                    return;
                }
            },
        }
    }
}

/// Add a change, in place of an older one of the same setting.
fn keep(waiting: &mut Vec<Setting>, new: Setting) {
    match waiting
        .iter_mut()
        .find(|old| discriminant(*old) == discriminant(&new))
    {
        Some(old) => *old = new,
        None => waiting.push(new),
    }
}

fn setting(saved: Saved) -> Setting {
    match saved {
        Saved::FrameRate(rate) => Setting::FrameRate(rate.per_second()),
        Saved::SampleRate(rate) => Setting::SampleRate(rate.hz()),
        Saved::TunerBandwidth(width) => {
            Setting::TunerBandwidth(width.map_or(0, TunerBandwidth::hz))
        },
        Saved::ColorMap(name) => Setting::ColorMap(name.to_owned()),
        Saved::AutomaticRange(on) => Setting::AutomaticRange(on),
        Saved::FloorDb(db) => Setting::FloorDb(f64::from(db.round())),
        Saved::RangeDb(db) => Setting::RangeDb(f64::from(db.round())),
        Saved::WindowSize { width, height } => Setting::WindowSize { width, height },
        Saved::Maximized(on) => Setting::Maximized(on),
        Saved::PanelShown(on) => Setting::PanelShown(on),
        Saved::PanelOnRight(on) => Setting::PanelOnRight(on),
        Saved::PanelWidth(width) => Setting::PanelWidth(width),
        Saved::FoldedSections(names) => {
            Setting::FoldedSections(names.into_iter().map(str::to_owned).collect())
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
