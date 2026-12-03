//! The controller: commands in, events out, with a synthetic radio and no sound card.

use std::ops::ControlFlow;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use engine::controller::{AudioSink, Backend, Defaults, Sound, spawn};
use engine::device::{DeviceError, OpenRadio, SampleSink, SampleStream, StopHandle, synthetic};
use engine::runner::{ListenSettings, tuning};
use messages::{
    ChannelWidth, Command, DeEmphasis, DemodMode, DeviceId, DeviceInfo, Event, FrameRate,
    Frequency, SampleRate, StateSnapshot, Volume,
};
use ringbuf::HeapCons;
use ringbuf::traits::Observer as _;

fn listen() -> ListenSettings {
    ListenSettings {
        frequency: Frequency::from_hz(100_100_000).expect("frequency"),
        center: None,
        sample_rate: SampleRate::from_hz(1_024_000).expect("rate"),
        mode: DemodMode::FmWide,
        width: ChannelWidth::WIDE_200_KHZ,
        de_emphasis: DeEmphasis::Us50,
        squelch: None,
        dc_block: false,
        gain: None,
        output_rate_hz: 48_000,
        spectrum: None,
    }
}

/// What the fake hardware does, and what it saw.
#[derive(Clone, Default)]
struct Plan {
    radios: usize,
    busy: bool,
    no_sound: bool,
    /// The radio is unplugged shortly after it starts.
    unplugged: bool,
    /// Set while the sound is playing.
    playing: Arc<AtomicBool>,
}

struct Fake(Plan);

/// A stream that fails after a few blocks, as an unplugged radio does.
#[derive(Debug)]
struct Unplugs(Box<dyn SampleStream>);

impl SampleStream for Unplugs {
    fn run(&mut self, sink: &mut SampleSink<'_>) -> Result<(), DeviceError> {
        let mut blocks = 0;
        self.0.run(&mut |block| {
            blocks += 1;
            if blocks > 3 {
                ControlFlow::Break(())
            } else {
                sink(block)
            }
        })?;
        Err(DeviceError::Disconnected { code: -1 })
    }

    fn stop_handle(&self) -> StopHandle {
        self.0.stop_handle()
    }
}

struct FakeSink(Plan);

/// Stands for the playing sound: dropping it stops it. It keeps the ring so audio can arrive.
struct Playing {
    flag: Arc<AtomicBool>,
    ring: HeapCons<f32>,
}

impl Sound for Playing {
    fn underruns(&self) -> u64 {
        0
    }
}

impl Drop for Playing {
    fn drop(&mut self) {
        let _ = self.ring.occupied_len();
        self.flag.store(false, Ordering::SeqCst);
    }
}

impl Backend for Fake {
    fn devices(&mut self) -> Vec<DeviceInfo> {
        (0..self.0.radios)
            .map(|n| DeviceInfo {
                id: DeviceId(format!("fake:{n}")),
                name: format!("Fake radio {n}"),
            })
            .collect()
    }

    fn open_radio(&mut self, id: &DeviceId) -> Result<OpenRadio, DeviceError> {
        if self.0.busy {
            return Err(DeviceError::Busy { id: id.0.clone() });
        }
        let settings = listen();
        let (center, _) = tuning(settings.frequency, settings.sample_rate).expect("tuning");
        let station = synthetic::Station {
            frequency: settings.frequency,
            tone_hz: 1_000.0,
            deviation_hz: 75_000.0,
        };
        let mut open = synthetic::open(station, center, settings.sample_rate, true);
        if self.0.unplugged {
            open.stream = Box::new(Unplugs(open.stream));
        }
        Ok(open)
    }

    fn open_audio(&mut self) -> Result<Box<dyn AudioSink>, String> {
        if self.0.no_sound {
            return Err("There is no sound output.".to_owned());
        }
        Ok(Box::new(FakeSink(self.0.clone())))
    }
}

impl AudioSink for FakeSink {
    fn rate_hz(&self) -> u32 {
        48_000
    }

    fn play(
        self: Box<Self>,
        ring: HeapCons<f32>,
        _volume: Volume,
        _muted: bool,
    ) -> Result<Box<dyn Sound>, String> {
        self.0.playing.store(true, Ordering::SeqCst);
        Ok(Box::new(Playing {
            flag: Arc::clone(&self.0.playing),
            ring,
        }))
    }
}

struct Harness {
    commands: flume::Sender<Command>,
    events: flume::Receiver<Event>,
    thread: std::thread::JoinHandle<()>,
}

impl Harness {
    fn start(plan: Plan) -> Self {
        let (commands, command_rx) = flume::unbounded();
        let (event_tx, events) = flume::unbounded();
        let thread = spawn(
            move || Fake(plan),
            Defaults {
                listen: listen(),
                volume: Volume::new(0.5).expect("volume"),
                muted: false,
                frame_rate: FrameRate::new(30).expect("fps"),
            },
            command_rx,
            event_tx,
        )
        .expect("controller");
        Self {
            commands,
            events,
            thread,
        }
    }

    fn send(&self, command: Command) {
        self.commands.send(command).expect("controller running");
    }

    fn next(&self) -> Event {
        self.events
            .recv_timeout(Duration::from_secs(5))
            .expect("an event")
    }

    /// The next state, with any error message that came before it.
    fn next_state(&self) -> (StateSnapshot, Option<String>) {
        let mut error = None;
        loop {
            match self.next() {
                Event::State(state) => return (state, error),
                Event::Error(message) => error = Some(message),
                _ => {},
            }
        }
    }

    fn quit(self) {
        self.send(Command::Quit);
        let started = Instant::now();
        self.thread.join().expect("controller thread");
        assert!(started.elapsed() < Duration::from_secs(3));
    }
}

#[test]
fn one_radio_is_chosen_at_once_but_nothing_plays_until_start() {
    let plan = Plan {
        radios: 1,
        ..Plan::default()
    };
    let playing = Arc::clone(&plan.playing);
    let harness = Harness::start(plan);
    assert!(matches!(harness.next(), Event::DevicesFound(list) if list.len() == 1));
    let (state, error) = harness.next_state();
    assert_eq!(state.selected_device, Some(DeviceId("fake:0".into())));
    assert!(!state.running);
    assert_eq!(error, None);
    assert!(!playing.load(Ordering::SeqCst));

    harness.send(Command::Start);
    let (state, error) = harness.next_state();
    assert_eq!(error, None);
    assert!(state.running);
    assert!(playing.load(Ordering::SeqCst));

    harness.send(Command::Stop);
    let (state, error) = harness.next_state();
    assert_eq!(error, None);
    assert!(!state.running);
    assert!(!playing.load(Ordering::SeqCst), "the sound must stop");
    harness.quit();
}

#[test]
fn with_several_radios_one_has_to_be_chosen() {
    let harness = Harness::start(Plan {
        radios: 2,
        ..Plan::default()
    });
    harness.next();
    let (state, _) = harness.next_state();
    assert_eq!(state.selected_device, None);

    harness.send(Command::Start);
    let (state, error) = harness.next_state();
    assert!(!state.running);
    assert_eq!(error.as_deref(), Some("Choose a radio first."));

    harness.send(Command::SelectDevice(DeviceId("fake:1".into())));
    let (state, _) = harness.next_state();
    assert_eq!(state.selected_device, Some(DeviceId("fake:1".into())));
    harness.send(Command::SelectDevice(DeviceId("gone".into())));
    let (state, error) = harness.next_state();
    assert!(error.expect("a message").contains("no longer there"));
    assert_eq!(state.selected_device, Some(DeviceId("fake:1".into())));
    harness.quit();
}

#[test]
fn problems_are_said_in_plain_words_and_leave_it_stopped() {
    for (plan, expected) in [
        (Plan::default(), "No radio found"),
        (
            Plan {
                radios: 1,
                busy: true,
                ..Plan::default()
            },
            "Another program is using the radio",
        ),
        (
            Plan {
                radios: 1,
                no_sound: true,
                ..Plan::default()
            },
            "There is no sound output",
        ),
    ] {
        let harness = Harness::start(plan);
        harness.next();
        harness.next_state();
        harness.send(Command::Start);
        let (state, error) = harness.next_state();
        assert!(!state.running);
        let error = error.expect("a message");
        assert!(error.contains(expected), "{error}");
        harness.quit();
    }
}

#[test]
fn quitting_or_closing_the_channel_stops_a_running_receiver() {
    for close_channel in [false, true] {
        let plan = Plan {
            radios: 1,
            ..Plan::default()
        };
        let playing = Arc::clone(&plan.playing);
        let harness = Harness::start(plan);
        harness.next();
        harness.next_state();
        harness.send(Command::Start);
        assert!(harness.next_state().0.running);
        let Harness {
            commands,
            events: _events,
            thread,
        } = harness;
        if close_channel {
            drop(commands);
        } else {
            commands.send(Command::Quit).expect("send");
        }
        thread.join().expect("thread");
        assert!(!playing.load(Ordering::SeqCst));
    }
}

#[test]
fn an_unplugged_radio_stops_the_receiver_and_says_so() {
    let plan = Plan {
        radios: 1,
        unplugged: true,
        ..Plan::default()
    };
    let playing = Arc::clone(&plan.playing);
    let harness = Harness::start(plan);
    harness.next();
    harness.next_state();
    harness.send(Command::Start);
    assert!(harness.next_state().0.running);

    let (_, error) = loop {
        let (state, error) = harness.next_state();
        if !state.running {
            break (state, error);
        }
    };
    assert!(error.expect("a message").contains("stopped responding"));
    assert!(!playing.load(Ordering::SeqCst));
    harness.quit();
}
