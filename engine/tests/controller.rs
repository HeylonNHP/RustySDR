//! The controller: commands in, events out, with a synthetic radio and no sound card.

use std::ops::ControlFlow;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use engine::controller::{
    AudioSink, Backend, Cuts, Defaults, Sound, Tones, Widths, ZeroTails, spawn,
};
use engine::device::{
    DeviceError, OpenRadio, Radio, SampleSink, SampleStream, StopHandle, synthetic,
};
use engine::runner::{FrameQueue, ListenSettings, SpectrumOptions, tuning};
use engine::spectrum::Window;
use messages::{
    AgcSpeed, AmDetector, AudioCut, CaptureDelay, ChannelWidth, Command, DeEmphasis, DemodMode,
    DeviceId, DeviceInfo, Event, FrameRate, Frequency, Gain, SampleRate, Squelch, StateSnapshot,
    StereoMode, StereoThreshold, Tone, TunerBandwidth, VfoId, Volume, ZeroTail,
};
use ringbuf::HeapCons;
use ringbuf::traits::Observer as _;

fn listen() -> ListenSettings {
    ListenSettings {
        frequency: Frequency::from_hz(100_100_000).expect("frequency"),
        center: None,
        sample_rate: SampleRate::from_hz(1_024_000).expect("rate"),
        filter: None,
        delay: None,
        mode: DemodMode::FmWide,
        width: ChannelWidth::WIDE_200_KHZ,
        de_emphasis: DeEmphasis::Us50,
        am_detector: AmDetector::Envelope,
        tone: Tone::default(),
        cut: AudioCut::default(),
        noise_reduction: messages::NoiseReduction::default(),
        noise_blanking: messages::NoiseBlanking::default(),
        models: engine::demod::ModelFolder::none(),
        stereo: StereoMode::default(),
        stereo_threshold: StereoThreshold::default(),
        click_suppressor: true,
        agc_speed: AgcSpeed::default(),
        zero_tail: ZeroTail::DEFAULT,
        squelch: None,
        dc_block: false,
        hardware: messages::Hardware::default(),
        gain: None,
        rtl_agc: false,
        output_rate_hz: 48_000,
        spectrum: None,
    }
}

/// What the fake hardware does, and what it saw.
#[derive(Clone, Default)]
struct Plan {
    radios: usize,
    /// Where the neural noise reduction's model would be.
    models: engine::demod::ModelFolder,
    busy: bool,
    no_sound: bool,
    /// The radio is unplugged shortly after it starts.
    unplugged: bool,
    /// Where the radio was last told to put its centre.
    center_hz: Arc<AtomicU64>,
    /// The radio refuses to tune above this, if not zero.
    limit_hz: u64,
    /// Set while the sound is playing.
    playing: Arc<AtomicBool>,
    /// The volume last given to the sound, as `f32` bits, and whether it was muted.
    volume_bits: Arc<AtomicU32>,
    muted: Arc<AtomicBool>,
    /// The radio's gain steps, and what it was last told about gain.
    gains: Vec<Gain>,
    gain: Arc<Mutex<GainSeen>>,
}

struct Fake(Plan);

#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct GainSeen {
    gain: Option<Gain>,
    tuner_agc: bool,
    rtl_agc: bool,
    /// How many times a gain step and the automatic gain were written.
    gain_writes: u32,
    agc_writes: u32,
    rate_hz: u32,
    /// The filter last set, in hertz; 0 for automatic.
    filter_hz: u32,
}

/// A sample rate the fake radio refuses.
const REFUSED_RATE: u32 = 999_000;

/// A gain the fake radio refuses.
const REFUSED_TENTHS: i32 = 999;

/// Records where the radio is tuned, and refuses frequencies above its limit.
#[derive(Debug)]
struct Watched {
    inner: Box<dyn Radio>,
    center_hz: Arc<AtomicU64>,
    limit_hz: u64,
    gains: Vec<Gain>,
    gain: Arc<Mutex<GainSeen>>,
    filters: Vec<TunerBandwidth>,
}

impl Radio for Watched {
    fn filter_widths(&self) -> &[TunerBandwidth] {
        &self.filters
    }
    fn set_tuner_bandwidth(&mut self, width: Option<TunerBandwidth>) -> Result<(), DeviceError> {
        self.gain.lock().expect("gain").filter_hz = width.map_or(0, TunerBandwidth::hz);
        Ok(())
    }
    fn gains(&self) -> &[Gain] {
        &self.gains
    }
    fn set_center_frequency(&mut self, frequency: Frequency) -> Result<(), DeviceError> {
        if self.limit_hz != 0 && frequency.hz() > self.limit_hz {
            return Err(DeviceError::Control {
                operation: "set the centre frequency",
                code: -1,
            });
        }
        self.center_hz.store(frequency.hz(), Ordering::SeqCst);
        self.inner.set_center_frequency(frequency)
    }
    fn set_sample_rate(&mut self, rate: SampleRate) -> Result<(), DeviceError> {
        if rate.hz() == REFUSED_RATE {
            return Err(DeviceError::Control {
                operation: "set the sample rate",
                code: -1,
            });
        }
        self.gain.lock().expect("gain").rate_hz = rate.hz();
        self.inner.set_sample_rate(rate)
    }
    fn set_gain(&mut self, gain: Gain) -> Result<(), DeviceError> {
        if gain.tenths_db() == REFUSED_TENTHS {
            return Err(DeviceError::Control {
                operation: "set gain",
                code: -1,
            });
        }
        let mut seen = self.gain.lock().expect("gain");
        seen.gain = Some(gain);
        seen.gain_writes += 1;
        Ok(())
    }
    fn set_tuner_agc(&mut self, on: bool) -> Result<(), DeviceError> {
        let mut seen = self.gain.lock().expect("gain");
        seen.tuner_agc = on;
        seen.agc_writes += 1;
        Ok(())
    }
    fn set_rtl_agc(&mut self, on: bool) -> Result<(), DeviceError> {
        self.gain.lock().expect("gain").rtl_agc = on;
        Ok(())
    }
}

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
    plan: Plan,
    flag: Arc<AtomicBool>,
    ring: HeapCons<f32>,
}

impl Sound for Playing {
    fn underruns(&self) -> u64 {
        0
    }
    fn set_volume(&self, volume: Volume) {
        self.plan
            .volume_bits
            .store(volume.level().to_bits(), Ordering::SeqCst);
    }
    fn set_muted(&self, muted: bool) {
        self.plan.muted.store(muted, Ordering::SeqCst);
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
        open.radio = Box::new(Watched {
            inner: open.radio,
            center_hz: Arc::clone(&self.0.center_hz),
            limit_hz: self.0.limit_hz,
            gains: self.0.gains.clone(),
            gain: Arc::clone(&self.0.gain),
            filters: [350_000, 900_000, 1_200_000]
                .into_iter()
                .filter_map(TunerBandwidth::from_hz)
                .collect(),
        });
        // A new radio follows the rate until told otherwise.
        self.0.gain.lock().expect("gain").filter_hz = 0;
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
        volume: Volume,
        muted: bool,
    ) -> Result<Box<dyn Sound>, String> {
        self.0.playing.store(true, Ordering::SeqCst);
        self.0
            .volume_bits
            .store(volume.level().to_bits(), Ordering::SeqCst);
        self.0.muted.store(muted, Ordering::SeqCst);
        Ok(Box::new(Playing {
            plan: self.0.clone(),
            flag: Arc::clone(&self.0.playing),
            ring,
        }))
    }
}

struct Harness {
    reports: std::cell::RefCell<Vec<messages::RecordingReport>>,
    /// How many of `reports` the tests have gone through.
    reports_read: std::cell::Cell<usize>,
    commands: flume::Sender<Command>,
    events: flume::Receiver<Event>,
    thread: std::thread::JoinHandle<()>,
}

impl Harness {
    fn start(plan: Plan) -> Self {
        Self::start_with(plan, None)
    }

    /// With a spectrum, whose frames go to `frames`.
    fn start_with(plan: Plan, frames: Option<FrameQueue>) -> Self {
        let (commands, command_rx) = flume::unbounded();
        let (event_tx, events) = flume::unbounded();
        let models = plan.models;
        let thread = spawn(
            move || Fake(plan),
            Defaults {
                listen: ListenSettings {
                    spectrum: frames.is_some().then_some(SpectrumOptions {
                        fft_size: 1_024,
                        window: Window::Hann,
                        frame_rate: FrameRate::new(30).expect("fps"),
                    }),
                    models,
                    ..listen()
                },
                frames,
                tuner_agc: true,
                manual_gain: None,
                widths: Widths::default(),
                tones: Tones::default(),
                cuts: Cuts::default(),
                noise_reductions: engine::controller::NoiseReductions::default(),
                zero_tails: ZeroTails::default(),
                volume: Volume::new(0.5).expect("volume"),
                muted: false,
                squelch_threshold: Squelch::from_db(-60.0).expect("squelch"),
                frame_rate: FrameRate::new(30).expect("fps"),
                fft_size: messages::FftSize::new(1_024).expect("size"),
                recording: messages::RecordingSettings::default(),
                recording_folder: std::env::temp_dir().join("rustysdr-controller-test"),
            },
            command_rx,
            event_tx,
        )
        .expect("controller");
        Self {
            reports: std::cell::RefCell::default(),
            reports_read: std::cell::Cell::new(0),
            commands,
            events,
            thread,
        }
    }

    fn send(&self, command: Command) {
        self.commands.send(command).expect("controller running");
    }

    fn next(&self) -> Event {
        let event = self
            .events
            .recv_timeout(Duration::from_secs(5))
            .expect("an event");
        // Kept, so that a test waiting for a state does not lose a recording's reports.
        if let Event::Recording(report) = &event {
            self.reports.borrow_mut().push(report.clone());
        }
        event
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
            reports: _,
            reports_read: _,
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

const V0: VfoId = VfoId(0);

fn hz(hz: u64) -> Frequency {
    Frequency::from_hz(hz).expect("frequency")
}

/// The station and centre a state reports.
fn tuned(state: &StateSnapshot) -> (u64, u64) {
    (
        state.active().expect("a receiver").settings.frequency.hz(),
        state.device.center.hz(),
    )
}

#[test]
fn tuning_while_stopped_is_kept_for_start() {
    let plan = Plan {
        radios: 1,
        ..Plan::default()
    };
    let radio_center = Arc::clone(&plan.center_hz);
    let harness = Harness::start(plan);
    harness.next();
    // 1.024 MS/s: the centre starts 128 kHz below the station.
    assert_eq!(tuned(&harness.next_state().0), (100_100_000, 99_972_000));

    // Within reach, so the centre stays.
    harness.send(Command::StepVfoFrequency {
        vfo: V0,
        by_hz: 100_000,
    });
    assert_eq!(tuned(&harness.next_state().0), (100_200_000, 99_972_000));
    // Far away, so the centre follows.
    harness.send(Command::SetVfoFrequency {
        vfo: V0,
        frequency: hz(94_300_000),
    });
    assert_eq!(tuned(&harness.next_state().0), (94_300_000, 94_172_000));

    harness.send(Command::Start);
    let (state, error) = harness.next_state();
    assert_eq!(error, None);
    assert!(state.running);
    assert_eq!(radio_center.load(Ordering::SeqCst), 94_172_000);
    harness.quit();
}

#[test]
fn tuning_while_receiving_moves_the_radio_only_when_needed() {
    let plan = Plan {
        radios: 1,
        ..Plan::default()
    };
    let radio_center = Arc::clone(&plan.center_hz);
    let harness = Harness::start(plan);
    harness.next();
    harness.next_state();
    harness.send(Command::Start);
    harness.next_state();

    // Several quick steps all count.
    for _ in 0..3 {
        harness.send(Command::StepVfoFrequency {
            vfo: V0,
            by_hz: 12_500,
        });
    }
    harness.next_state();
    harness.next_state();
    assert_eq!(tuned(&harness.next_state().0), (100_137_500, 99_972_000));
    assert_eq!(radio_center.load(Ordering::SeqCst), 99_972_000);

    // Moving the centre far takes the station along.
    harness.send(Command::SetCenterFrequency(hz(105_000_000)));
    let (station, center) = tuned(&harness.next_state().0);
    assert_eq!(center, 105_000_000);
    assert_eq!(station, 105_000_000 - 309_600);
    assert_eq!(radio_center.load(Ordering::SeqCst), 105_000_000);
    harness.send(Command::StepCenterFrequency(-100_000));
    assert_eq!(tuned(&harness.next_state().0).1, 104_900_000);
    harness.quit();
}

#[test]
fn a_tuning_the_radio_refuses_changes_nothing() {
    let harness = Harness::start(Plan {
        radios: 1,
        limit_hz: 200_000_000,
        ..Plan::default()
    });
    harness.next();
    let before = tuned(&harness.next_state().0);
    harness.send(Command::Start);
    harness.next_state();

    harness.send(Command::SetVfoFrequency {
        vfo: V0,
        frequency: hz(900_000_000),
    });
    let (state, error) = harness.next_state();
    assert!(
        error
            .expect("a message")
            .contains("would not tune to 900.000")
    );
    assert!(state.running);
    assert_eq!(tuned(&state), before);

    harness.send(Command::StepCenterFrequency(i64::MIN));
    let (state, error) = harness.next_state();
    assert!(error.expect("a message").contains("out of range"));
    assert_eq!(tuned(&state), before);

    harness.send(Command::SetVfoFrequency {
        vfo: VfoId(7),
        frequency: hz(100_000_000),
    });
    // Running, so levels and totals may come before the answer.
    let (_, error) = harness.next_state();
    assert!(error.expect("a message").contains("number 7"));
    harness.quit();
}

fn gain(tenths: i32) -> Gain {
    Gain::from_tenths_db(tenths)
}

#[test]
fn volume_mute_and_squelch_apply_live_and_are_kept_for_start() {
    let plan = Plan {
        radios: 1,
        ..Plan::default()
    };
    let (volume, muted) = (Arc::clone(&plan.volume_bits), Arc::clone(&plan.muted));
    let heard = move || f32::from_bits(volume.load(Ordering::SeqCst));
    let harness = Harness::start(plan);
    harness.next();
    harness.next_state();

    let level = |v| Volume::new(v).expect("volume");
    harness.send(Command::SetVolume {
        vfo: V0,
        volume: level(0.25),
    });
    assert_eq!(harness.next_state().0.vfos[0].settings.volume, level(0.25));
    harness.send(Command::Start);
    harness.next_state();
    assert!((heard() - 0.25).abs() < 1e-6);

    harness.send(Command::SetVolume {
        vfo: V0,
        volume: level(0.5),
    });
    harness.send(Command::SetMuted {
        vfo: V0,
        muted: true,
    });
    harness.next_state();
    assert!(harness.next_state().0.vfos[0].settings.muted);
    assert!((heard() - 0.5).abs() < 1e-6);
    assert!(muted.load(Ordering::SeqCst));

    // A squelch nothing can pass, then off: the threshold is remembered.
    let strict = Squelch::from_db(0.0).expect("squelch");
    harness.send(Command::SetSquelch {
        vfo: V0,
        squelch: Some(strict),
    });
    harness.next_state();
    let wait_for_level = |open: bool| {
        let end = Instant::now() + Duration::from_secs(30);
        loop {
            if let Event::Level {
                db, squelch_open, ..
            } = harness.next()
                && squelch_open == open
            {
                return db;
            }
            assert!(Instant::now() < end, "no level with the squelch {open}");
        }
    };
    assert!(wait_for_level(false) < 0.0);
    harness.send(Command::SetSquelch {
        vfo: V0,
        squelch: None,
    });
    let settings = harness.next_state().0.vfos[0].settings;
    assert_eq!(settings.squelch, None);
    assert_eq!(settings.squelch_threshold, strict);
    wait_for_level(true);
    harness.quit();
}

#[test]
fn the_level_keeps_coming_while_commands_do_not_stop() {
    let harness = Harness::start(Plan {
        radios: 1,
        ..Plan::default()
    });
    harness.next();
    harness.next_state();
    harness.send(Command::Start);
    harness.next_state();
    // As a slider being dragged: a command every few milliseconds.
    let end = Instant::now() + Duration::from_secs(30);
    let mut levels = 0;
    while levels < 3 {
        assert!(Instant::now() < end, "the level stopped coming");
        harness.send(Command::SetMuted {
            vfo: V0,
            muted: false,
        });
        std::thread::sleep(Duration::from_millis(5));
        levels += harness
            .events
            .try_iter()
            .filter(|event| matches!(event, Event::Level { .. }))
            .count();
    }
    harness.quit();
}

#[test]
fn gain_waits_for_the_radios_steps_and_is_then_set_live() {
    let plan = Plan {
        radios: 1,
        gains: vec![gain(0), gain(90), gain(496)],
        ..Plan::default()
    };
    let seen = Arc::clone(&plan.gain);
    let now = move || *seen.lock().expect("gain");
    let harness = Harness::start(plan);
    harness.next();
    assert!(harness.next_state().0.device.tuner_agc);

    // Automatic gain switched off before the radio has been asked for its steps.
    harness.send(Command::SetTunerAgc(false));
    assert!(!harness.next_state().0.device.tuner_agc);
    harness.send(Command::Start);
    let steps = loop {
        if let Event::GainSteps(steps) = harness.next() {
            break steps;
        }
    };
    assert_eq!(steps.len(), 3);
    assert_eq!(
        harness.next_state().0.device.gain,
        Some(gain(90)),
        "the middle"
    );
    assert_eq!(now().gain, Some(gain(90)));
    assert!(!now().tuner_agc);

    harness.send(Command::SetGain(gain(496)));
    harness.next_state();
    assert_eq!(now().gain, Some(gain(496)));
    harness.send(Command::SetTunerAgc(true));
    let state = harness.next_state().0;
    assert!(now().tuner_agc);
    assert_eq!(state.device.gain, Some(gain(496)), "remembered");
    harness.send(Command::SetRtlAgc(true));
    assert!(harness.next_state().0.device.rtl_agc);
    assert!(now().rtl_agc);

    // Both survive a stop and start.
    harness.send(Command::Stop);
    harness.next_state();
    harness.send(Command::SetTunerAgc(false));
    harness.next_state();
    harness.send(Command::Start);
    harness.next_state();
    assert_eq!(now().gain, Some(gain(496)));
    assert!(now().rtl_agc);
    harness.quit();
}

#[test]
fn mode_and_width_change_live_and_each_width_is_remembered() {
    let plan = Plan {
        radios: 1,
        ..Plan::default()
    };
    let radio_center = Arc::clone(&plan.center_hz);
    let harness = Harness::start(plan);
    harness.next();
    harness.next_state();
    harness.send(Command::Start);
    harness.next_state();

    let width = |state: &StateSnapshot| state.vfos[0].settings.channel_width.hz();
    let narrow = |hz| Command::SetChannelWidth {
        vfo: V0,
        width: ChannelWidth::from_hz(hz).expect("width"),
    };
    let mode = |mode| Command::SetMode { vfo: V0, mode };

    harness.send(narrow(150_000));
    let (state, error) = harness.next_state();
    assert_eq!(error, None);
    assert_eq!(width(&state), 150_000);

    harness.send(mode(DemodMode::FmNarrow));
    let (state, error) = harness.next_state();
    assert_eq!(error, None);
    assert_eq!(width(&state), 12_500);
    harness.send(narrow(8_000));
    assert_eq!(width(&harness.next_state().0), 8_000);

    // Near the edge of the band with a narrow channel, a wide one no longer fits.
    harness.send(Command::SetVfoFrequency {
        vfo: V0,
        frequency: hz(99_972_000 + 400_000),
    });
    assert_eq!(tuned(&harness.next_state().0), (100_372_000, 99_972_000));
    harness.send(mode(DemodMode::FmWide));
    let (state, error) = harness.next_state();
    assert_eq!(error, None);
    assert_eq!(width(&state), 150_000);
    assert_eq!(tuned(&state), (100_372_000, 100_244_000));
    assert_eq!(radio_center.load(Ordering::SeqCst), 100_244_000);

    harness.send(mode(DemodMode::FmNarrow));
    assert_eq!(width(&harness.next_state().0), 8_000);

    // The narrowest and widest the protocol allows are either used or refused in words.
    for extreme in [ChannelWidth::MIN_HZ, ChannelWidth::MAX_HZ] {
        harness.send(narrow(extreme));
        let (state, error) = harness.next_state();
        eprintln!("{extreme} Hz: width now {}, {error:?}", width(&state));
        assert!(state.running);
        assert!(width(&state) == extreme || error.is_some());
    }
    harness.quit();
}

#[test]
fn a_dragged_gain_slider_writes_only_the_newest_steps() {
    let plan = Plan {
        radios: 1,
        gains: (0..=29).map(|n| gain(n * 17)).collect(),
        ..Plan::default()
    };
    let seen = Arc::clone(&plan.gain);
    let now = move || *seen.lock().expect("gain");
    let harness = Harness::start(plan);
    harness.next();
    harness.next_state();
    harness.send(Command::SetTunerAgc(false));
    harness.next_state();
    harness.send(Command::Start);
    harness.next_state();
    let before = now();

    // A quick drag: every step twice over, as pointer movements repeat them.
    let started = Instant::now();
    for n in 0..60 {
        harness.send(Command::SetGain(gain(n / 2 * 17)));
    }
    for _ in 0..60 {
        harness.next_state();
    }
    let last = gain(29 * 17);
    while now().gain != Some(last) {
        assert!(started.elapsed() < Duration::from_secs(10), "{:?}", now());
        std::thread::sleep(Duration::from_millis(5));
    }
    // One at once, then one for each tenth of a second that went by.
    let writes = now().gain_writes - before.gain_writes;
    let allowed = 2 + started.elapsed().as_millis() / 100;
    assert!(u128::from(writes) <= allowed, "{writes} writes");
    assert_eq!(now().agc_writes, before.agc_writes, "left manual");

    // The same step again is not written.
    std::thread::sleep(Duration::from_millis(150));
    let before = now();
    harness.send(Command::SetGain(last));
    harness.next_state();
    assert_eq!(now(), before);

    // A refused step leaves the one the radio has, and says so.
    harness.send(Command::SetGain(gain(REFUSED_TENTHS)));
    // The write may have been held back, so the refusal can follow the first answer.
    let state = loop {
        let (state, error) = harness.next_state();
        if let Some(error) = error {
            assert!(error.contains("change the gain"), "{error}");
            break state;
        }
    };
    assert_eq!(state.device.gain, Some(last));
    assert_eq!(now().gain, Some(last));
    harness.quit();
}

#[test]
fn spectrum_frames_arrive_while_receiving_and_old_ones_make_way() {
    let queue = FrameQueue::new();
    let frames = queue.frames();
    let harness = Harness::start_with(
        Plan {
            radios: 1,
            ..Plan::default()
        },
        Some(queue),
    );
    harness.next();
    harness.next_state();
    assert!(frames.try_recv().is_err(), "nothing before Start");

    // The same queue serves one start after another.
    for center in [99_972_000_u64, 100_000_000] {
        harness.send(Command::SetCenterFrequency(hz(center)));
        harness.next_state();
        harness.send(Command::Start);
        harness.next_state();
        // Nobody reads for a while: only the newest two are kept.
        std::thread::sleep(Duration::from_millis(500));
        harness.send(Command::Stop);
        harness.next_state();
        let waiting: Vec<_> = frames.try_iter().collect();
        assert_eq!(waiting.len(), 2);
        assert!(waiting.iter().all(|frame| frame.center == hz(center)));
        assert_eq!(waiting[0].bins_db.len(), 1_024);
    }
    harness.quit();
}

#[test]
fn the_frame_rate_is_kept_for_start_and_changes_live() {
    let queue = FrameQueue::new();
    let frames = queue.frames();
    let harness = Harness::start_with(
        Plan {
            radios: 1,
            ..Plan::default()
        },
        Some(queue),
    );
    harness.next();
    harness.next_state();
    let rate = |per_second| FrameRate::new(per_second).expect("fps");
    // Frames over a second, taking each as it comes so that none make way.
    let count = || {
        frames.try_iter().count();
        let end = Instant::now() + Duration::from_secs(1);
        let mut count = 0;
        while Instant::now() < end {
            count += frames.try_iter().count();
            std::thread::sleep(Duration::from_millis(5));
        }
        count
    };

    harness.send(Command::SetFrameRate(rate(5)));
    assert_eq!(harness.next_state().0.frame_rate, rate(5));
    harness.send(Command::Start);
    harness.next_state();
    let slow = count();
    assert!((1..=8).contains(&slow), "{slow} frames at 5 a second");

    harness.send(Command::SetFrameRate(rate(50)));
    assert_eq!(harness.next_state().0.frame_rate, rate(50));
    let fast = count();
    assert!(fast > 15, "{fast} frames at 50 a second");
    harness.quit();
}

#[test]
fn the_fft_size_is_kept_for_start_and_changes_live() {
    let queue = FrameQueue::new();
    let frames = queue.frames();
    let harness = Harness::start_with(
        Plan {
            radios: 1,
            ..Plan::default()
        },
        Some(queue),
    );
    harness.next();
    let size = |bins| messages::FftSize::new(bins).expect("size");
    assert_eq!(harness.next_state().0.fft_size, size(1_024));
    // The bins of the next frame that has `bins` of them, within a few seconds.
    let wait_for = |bins: usize| {
        let end = Instant::now() + Duration::from_secs(5);
        while Instant::now() < end {
            if frames.try_iter().any(|frame| frame.bins_db.len() == bins) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        false
    };

    harness.send(Command::SetFftSize(size(4_096)));
    assert_eq!(harness.next_state().0.fft_size, size(4_096));
    harness.send(Command::Start);
    harness.next_state();
    assert!(wait_for(4_096), "no frame of 4096 bins after Start");

    harness.send(Command::SetFftSize(size(512)));
    assert_eq!(harness.next_state().0.fft_size, size(512));
    assert!(wait_for(512), "no frame of 512 bins after the change");
    harness.quit();
}

#[test]
fn the_sample_rate_and_filter_apply_live_and_are_kept_for_start() {
    let plan = Plan {
        radios: 1,
        ..Plan::default()
    };
    let seen = Arc::clone(&plan.gain);
    let center = Arc::clone(&plan.center_hz);
    let harness = Harness::start(plan);
    harness.next_state();
    let rate = |hz| Command::SetSampleRate(SampleRate::from_hz(hz).expect("rate"));
    let filter = |hz| Command::SetTunerBandwidth(TunerBandwidth::from_hz(hz));
    let state = |command| {
        harness.send(command);
        harness.next_state()
    };
    let seen = move || *seen.lock().expect("seen");

    // Chosen while stopped, used at Start.
    let (stopped, error) = state(rate(250_000));
    assert_eq!((stopped.device.sample_rate.hz(), error), (250_000, None));
    let (running, error) = state(Command::Start);
    assert!(running.running, "{error:?}");
    assert_eq!(seen().rate_hz, 250_000);

    // Changed while receiving: started again at the new rate.
    let (changed, error) = state(rate(1_024_000));
    assert_eq!((changed.running, error), (true, None));
    assert_eq!(seen().rate_hz, 1_024_000);
    let (station, _) = tuned(&changed);
    assert_eq!(station - changed.device.center.hz(), 128_000);

    // A narrow filter brings the centre close enough to hold the channel.
    let (narrow, _) = state(filter(350_000));
    assert_eq!(
        narrow.device.tuner_bandwidth.map(TunerBandwidth::hz),
        Some(350_000)
    );
    assert_eq!(seen().filter_hz, 350_000);
    assert_eq!(station - narrow.device.center.hz(), 75_000);
    assert_eq!(center.load(Ordering::SeqCst), narrow.device.center.hz());

    // It stays through a restart, which is a newly opened radio.
    let (kept, _) = state(rate(2_048_000));
    assert_eq!(
        kept.device.tuner_bandwidth.map(TunerBandwidth::hz),
        Some(350_000)
    );
    assert_eq!(seen().filter_hz, 350_000);

    // A rate the radio refuses leaves everything as it was, still receiving.
    let (refused, error) = state(rate(REFUSED_RATE));
    assert!(refused.running && error.expect("said").contains("would not use"));
    assert_eq!(refused.device.sample_rate.hz(), 2_048_000);
    assert_eq!(seen().rate_hz, 2_048_000);
    assert_eq!(seen().filter_hz, 350_000);

    // A filter wider than a new, lower rate goes back to automatic.
    state(filter(1_200_000));
    let (low, _) = state(rate(250_000));
    assert_eq!(low.device.tuner_bandwidth, None);
    assert_eq!(seen().filter_hz, 0);
    harness.quit();
}

#[test]
fn running_totals_are_sent_while_receiving() {
    let harness = Harness::start(Plan {
        radios: 1,
        ..Plan::default()
    });
    harness.send(Command::Start);
    let mut totals = Vec::new();
    while totals.len() < 5 {
        if let Event::Counts(counts) = harness.next() {
            totals.push(counts);
        }
    }
    let (first, last) = (totals[0], totals[4]);
    assert!(last.since_start > first.since_start);
    assert!(last.captured > first.captured, "{first:?} then {last:?}");
    assert_eq!(last.underruns, 0);
    harness.quit();
}

#[test]
fn the_delay_applies_at_once_and_is_kept_for_start() {
    let harness = Harness::start(Plan {
        radios: 1,
        ..Plan::default()
    });
    harness.next_state();
    let delay = CaptureDelay::from_ms(500);
    let state = |command| {
        harness.send(command);
        harness.next_state()
    };

    // Chosen while stopped, used at Start.
    let (stopped, error) = state(Command::SetCaptureDelay(delay));
    assert_eq!((stopped.device.capture_delay, error), (delay, None));
    let (running, error) = state(Command::Start);
    assert!(running.running, "{error:?}");
    assert_eq!(running.device.capture_delay, delay);

    // Changed while receiving: it starts again and goes on.
    let (changed, error) = state(Command::SetCaptureDelay(None));
    assert!(changed.running, "{error:?}");
    assert_eq!(changed.device.capture_delay, None);
}

#[test]
fn am_keeps_its_width_and_detector_while_receiving_and_across_modes() {
    let harness = Harness::start(Plan {
        radios: 1,
        ..Plan::default()
    });
    harness.next_state();
    let vfo = VfoId(0);
    let settings = |command| {
        harness.send(command);
        let (state, error) = harness.next_state();
        assert_eq!(error, None);
        (state.running, state.vfos[0].settings)
    };
    settings(Command::Start);
    let mode = |mode| Command::SetMode { vfo, mode };
    let (_, am) = settings(mode(DemodMode::Am));
    assert_eq!(am.channel_width, ChannelWidth::AM_10_KHZ);

    let eight = ChannelWidth::from_hz(8_000).expect("width");
    settings(Command::SetChannelWidth { vfo, width: eight });
    let detector = AmDetector::SynchronousLower;
    let (running, set) = settings(Command::SetAmDetector { vfo, detector });
    assert!(running);
    assert_eq!((set.channel_width, set.am_detector), (eight, detector));

    settings(mode(DemodMode::FmWide));
    let (running, back) = settings(mode(DemodMode::Am));
    assert!(running);
    assert_eq!((back.channel_width, back.am_detector), (eight, detector));
}

#[test]
fn each_mode_keeps_its_own_tone_control() {
    let harness = Harness::start(Plan {
        radios: 1,
        ..Plan::default()
    });
    harness.next_state();
    let vfo = VfoId(0);
    let tone = |command| {
        harness.send(command);
        let (state, error) = harness.next_state();
        assert_eq!(error, None);
        state.vfos[0].settings.tone
    };
    let mode = |mode| Command::SetMode { vfo, mode };
    let bright = Tone::new(true, 8).expect("tone");
    let dull = Tone::new(true, -3).expect("tone");

    // Set while stopped, in wide FM and then in AM, and found again while receiving.
    assert_eq!(tone(Command::SetTone { vfo, tone: dull }), dull);
    assert_eq!(tone(mode(DemodMode::Am)), Tone::default());
    assert_eq!(tone(Command::SetTone { vfo, tone: bright }), bright);
    assert_eq!(tone(Command::Start), bright);
    assert_eq!(tone(mode(DemodMode::FmWide)), dull);
    assert_eq!(tone(mode(DemodMode::FmNarrow)), Tone::default());
    assert_eq!(tone(mode(DemodMode::Am)), bright);
}

#[test]
fn the_sidebands_share_a_width_and_keep_the_gain_speed() {
    let harness = Harness::start(Plan {
        radios: 1,
        ..Plan::default()
    });
    harness.next_state();
    let vfo = VfoId(0);
    let settings = |command| {
        harness.send(command);
        let (state, error) = harness.next_state();
        assert_eq!(error, None);
        state.vfos[0].settings
    };
    let mode = |mode| Command::SetMode { vfo, mode };
    let width = ChannelWidth::from_hz(1_800).expect("width");

    let usb = settings(mode(DemodMode::SsbUpper));
    assert_eq!(usb.channel_width, ChannelWidth::SSB_2_7_KHZ);
    settings(Command::SetChannelWidth { vfo, width });
    settings(Command::Start);
    let set = settings(Command::SetAgcSpeed {
        vfo,
        speed: AgcSpeed::Slow,
    });
    assert_eq!(set.agc_speed, AgcSpeed::Slow);
    let lsb = settings(mode(DemodMode::SsbLower));
    assert_eq!((lsb.channel_width, lsb.agc_speed), (width, AgcSpeed::Slow));
}

#[test]
fn each_mode_keeps_its_own_zero_tail() {
    let harness = Harness::start(Plan {
        radios: 1,
        ..Plan::default()
    });
    harness.next_state();
    let vfo = VfoId(0);
    let tail = |command| {
        harness.send(command);
        let (state, error) = harness.next_state();
        assert_eq!(error, None);
        state.vfos[0].settings.zero_tail
    };
    let mode = |mode| Command::SetMode { vfo, mode };
    let set = ZeroTail::new(true, 400, 5).expect("tail");

    assert_eq!(tail(mode(DemodMode::FmNarrow)), ZeroTail::DEFAULT);
    assert_eq!(tail(Command::Start), ZeroTail::DEFAULT);
    assert_eq!(
        tail(Command::SetZeroTail {
            vfo,
            zero_tail: set
        }),
        set
    );
    assert_eq!(tail(mode(DemodMode::SsbUpper)), ZeroTail::SSB_DEFAULT);
    assert_eq!(tail(mode(DemodMode::FmNarrow)), set);
    assert_eq!(tail(Command::Stop), set);
}

#[test]
fn each_mode_keeps_its_own_audio_cuts() {
    let harness = Harness::start(Plan {
        radios: 1,
        ..Plan::default()
    });
    harness.next_state();
    let vfo = VfoId(0);
    let cut = |command| {
        harness.send(command);
        let (state, error) = harness.next_state();
        assert_eq!(error, None);
        state.vfos[0].settings.cut
    };
    let mode = |mode| Command::SetMode { vfo, mode };
    let set = AudioCut {
        high_pass: true,
        low_pass: false,
    };
    assert_eq!(cut(mode(DemodMode::FmNarrow)), AudioCut::default());
    assert_eq!(cut(Command::Start), AudioCut::default());
    assert_eq!(cut(Command::SetCut { vfo, cut: set }), set);
    assert_eq!(cut(mode(DemodMode::Am)), AudioCut::default());
    assert_eq!(cut(mode(DemodMode::FmNarrow)), set);
}

/// A new empty folder for a recording test.
fn recording_dir(name: &str) -> std::path::PathBuf {
    let dir =
        std::env::temp_dir().join(format!("rustysdr-controller-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

impl Harness {
    /// The next recording report, after the last one asked for, that `wanted` accepts.
    fn recording_report(
        &self,
        wanted: impl Fn(&messages::RecordingReport) -> bool,
    ) -> messages::RecordingReport {
        let deadline = Instant::now() + Duration::from_secs(8);
        while Instant::now() < deadline {
            let found = {
                let reports = self.reports.borrow();
                reports
                    .iter()
                    .enumerate()
                    .skip(self.reports_read.get())
                    .find(|(_, report)| wanted(report))
                    .map(|(n, report)| (n, report.clone()))
            };
            if let Some((n, report)) = found {
                self.reports_read.set(n + 1);
                return report;
            }
            self.next();
        }
        panic!(
            "no wanted recording report; saw {:?}",
            self.reports.borrow()
        );
    }

    /// A started receiver recording into `dir`, with the recording already running.
    fn recording(plan: Plan, dir: &std::path::Path) -> Self {
        let harness = Self::start(plan);
        harness.next();
        harness.next_state();
        harness.send(Command::SetRecordingFolder(dir.to_owned()));
        assert_eq!(harness.next_state().0.recording.folder, dir);
        harness.send(Command::Start);
        harness.next_state();
        harness.send(Command::StartRecording);
        let (state, error) = harness.next_state();
        assert_eq!(error, None);
        assert!(state.recording.active);
        harness
    }
}

fn files_in(dir: &std::path::Path) -> Vec<std::path::PathBuf> {
    let mut files: Vec<_> = std::fs::read_dir(dir)
        .map(|entries| entries.filter_map(|e| e.ok().map(|e| e.path())).collect())
        .unwrap_or_default();
    files.sort();
    files
}

#[test]
fn recording_needs_a_running_receiver() {
    let dir = recording_dir("needs-running");
    let harness = Harness::start(Plan {
        radios: 1,
        ..Plan::default()
    });
    harness.next();
    harness.next_state();
    harness.send(Command::SetRecordingFolder(dir.clone()));
    harness.next_state();
    harness.send(Command::StartRecording);
    let (state, error) = harness.next_state();
    assert!(error.is_some_and(|message| message.contains("Start the receiver")));
    assert!(!state.recording.active);
    assert_eq!(files_in(&dir), Vec::<std::path::PathBuf>::new());
    harness.quit();
}

#[test]
fn a_recording_goes_on_through_a_mode_change_and_ends_as_one_file() {
    let dir = recording_dir("one-file");
    let harness = Harness::recording(
        Plan {
            radios: 1,
            ..Plan::default()
        },
        &dir,
    );
    let early = harness.recording_report(|report| report.seconds > 0.3);
    assert!(!early.ended && early.bytes > 0);
    harness.send(Command::SetMode {
        vfo: V0,
        mode: DemodMode::FmNarrow,
    });
    let (state, _) = harness.next_state();
    assert!(state.recording.active, "a mode change keeps recording");
    let later = harness.recording_report(|report| report.seconds > early.seconds + 0.3);
    assert!(!later.ended);

    harness.send(Command::StopRecording);
    let (state, error) = harness.next_state();
    assert_eq!(error, None);
    assert!(!state.recording.active);
    let last = harness.recording_report(|report| report.ended);
    assert_eq!(last.error, None);
    assert!(last.seconds > early.seconds);
    let files = files_in(&dir);
    assert_eq!(files, vec![last.path.clone()]);
    assert!(files[0].extension().is_some_and(|e| e == "flac"));
    harness.quit();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn stopping_or_restarting_the_receiver_closes_the_file() {
    let dir = recording_dir("closes");
    let harness = Harness::recording(
        Plan {
            radios: 1,
            ..Plan::default()
        },
        &dir,
    );
    harness.recording_report(|report| report.seconds > 0.2);
    harness.send(Command::SetSampleRate(
        SampleRate::from_hz(2_048_000).expect("rate"),
    ));
    let (state, _) = harness.next_state();
    assert!(!state.recording.active, "a restart ends the recording");
    let last = harness.recording_report(|report| report.ended);
    assert!(last.seconds > 0.1 && last.error.is_none());
    assert!(std::fs::metadata(&last.path).is_ok_and(|meta| meta.len() > 100));

    harness.send(Command::StartRecording);
    let (state, _) = harness.next_state();
    assert!(state.recording.active);
    harness.recording_report(|report| report.seconds > 0.2);
    harness.send(Command::Stop);
    let (state, _) = harness.next_state();
    assert!(!state.running && !state.recording.active);
    let second = harness.recording_report(|report| report.ended);
    assert_ne!(second.path, last.path);
    assert_eq!(files_in(&dir).len(), 2);
    harness.quit();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_folder_that_cannot_be_used_is_said_in_words_and_changes_nothing() {
    let dir = recording_dir("bad-folder");
    std::fs::create_dir_all(&dir).expect("dir");
    let file = dir.join("not-a-folder");
    std::fs::write(&file, b"x").expect("file");
    let harness = Harness::start(Plan {
        radios: 1,
        ..Plan::default()
    });
    harness.next();
    harness.next_state();
    harness.send(Command::Start);
    harness.next_state();
    harness.send(Command::SetRecordingFolder(file.join("inside")));
    harness.next_state();
    harness.send(Command::StartRecording);
    let (state, error) = harness.next_state();
    assert!(error.is_some_and(|message| message.contains("Recording could not start")));
    assert!(state.running && !state.recording.active);
    harness.quit();
    let _ = std::fs::remove_dir_all(&dir);
}

fn scan_setup(from: u64, to: u64) -> messages::ScanSetup {
    messages::ScanSetup {
        mode: messages::ScanMode::Range {
            from: hz(from),
            to: hz(to),
        },
        step_hz: 25_000,
        // Everything counts as a peak, so the scan goes straight to checking.
        threshold: messages::ScanThreshold::from_db(-140.0).expect("threshold"),
        timing: messages::ScanTiming::new(0, 0, None).expect("timing"),
        excluded: Vec::new(),
    }
}

impl Harness {
    /// The next scan report that `wanted` accepts. Other events are skipped.
    fn scan_report(&self, wanted: impl Fn(&messages::ScanReport) -> bool) -> messages::ScanReport {
        let deadline = Instant::now() + Duration::from_secs(8);
        while Instant::now() < deadline {
            if let Event::Scan(report) = self.next()
                && wanted(&report)
            {
                return report;
            }
        }
        panic!("no wanted scan report");
    }

    /// A receiver that is running with its spectrum and the squelch on.
    fn scanning_ready() -> Self {
        let harness = Self::start_with(
            Plan {
                radios: 1,
                ..Plan::default()
            },
            Some(FrameQueue::new()),
        );
        harness.next();
        harness.next_state();
        harness.send(Command::SetSquelch {
            vfo: V0,
            squelch: Some(Squelch::from_db(-120.0).expect("squelch")),
        });
        harness.next_state();
        harness.send(Command::Start);
        harness.next_state();
        harness
    }
}

#[test]
fn a_scan_is_refused_in_plain_words_when_it_cannot_work() {
    let harness = Harness::start_with(
        Plan {
            radios: 1,
            ..Plan::default()
        },
        Some(FrameQueue::new()),
    );
    harness.next();
    harness.next_state();
    let setup = scan_setup(100_000_000, 100_200_000);
    // Not receiving.
    harness.send(Command::StartScan(setup.clone()));
    let (_, error) = harness.next_state();
    assert!(error.expect("a message").contains("Start the receiver"));
    // Squelch off.
    harness.send(Command::Start);
    harness.next_state();
    harness.send(Command::StartScan(setup));
    let (_, error) = harness.next_state();
    assert!(error.expect("a message").contains("squelch"));
    // A range that runs backwards.
    harness.send(Command::SetSquelch {
        vfo: V0,
        squelch: Some(Squelch::from_db(-120.0).expect("squelch")),
    });
    harness.next_state();
    harness.send(Command::StartScan(scan_setup(100_200_000, 100_000_000)));
    let (_, error) = harness.next_state();
    assert!(error.expect("a message").contains("cannot be scanned"));
    harness.quit();
}

#[test]
fn a_scan_holds_on_a_signal_and_stopping_it_leaves_the_vfo_there() {
    let harness = Harness::scanning_ready();
    harness.send(Command::StartScan(scan_setup(100_000_000, 100_200_000)));
    harness.scan_report(|r| r.phase == messages::ScanPhase::Looking);
    let held = harness.scan_report(|r| matches!(r.phase, messages::ScanPhase::Holding(_)));
    let messages::ScanPhase::Holding(frequency) = held.phase else {
        unreachable!()
    };
    assert!((100_000_000..=100_200_000).contains(&frequency.hz()));
    harness.send(Command::StopScan);
    let stopped = harness.scan_report(|r| r.phase == messages::ScanPhase::Stopped);
    assert_eq!(stopped.reason, Some(messages::ScanEnd::Requested));
    let (state, _) = harness.next_state();
    let (station, _) = tuned(&state);
    assert!(
        (100_000_000..=100_200_000).contains(&station),
        "the VFO stays inside the range it was scanning"
    );
    harness.quit();
}

#[test]
fn tuning_by_hand_or_stopping_the_receiver_ends_a_scan() {
    let harness = Harness::scanning_ready();
    harness.send(Command::StartScan(scan_setup(100_000_000, 100_200_000)));
    harness.scan_report(|r| r.phase == messages::ScanPhase::Looking);
    harness.send(Command::SetVfoFrequency {
        vfo: V0,
        frequency: hz(100_100_000),
    });
    let stopped = harness.scan_report(|r| r.phase == messages::ScanPhase::Stopped);
    assert_eq!(stopped.reason, Some(messages::ScanEnd::Tuned));

    harness.send(Command::StartScan(scan_setup(100_000_000, 100_200_000)));
    harness.scan_report(|r| r.phase == messages::ScanPhase::Looking);
    harness.send(Command::Stop);
    let stopped = harness.scan_report(|r| r.phase == messages::ScanPhase::Stopped);
    assert_eq!(stopped.reason, Some(messages::ScanEnd::ReceiverStopped));
    harness.quit();
}

#[test]
fn front_end_settings_are_kept_whether_or_not_the_radio_has_them() {
    use messages::{DirectSampling, FrequencyCorrection};
    let harness = Harness::start(Plan {
        radios: 1,
        ..Plan::default()
    });
    harness.next();
    harness.next_state();

    // Before Start.
    let ppm = FrequencyCorrection::from_ppm(-23).expect("ppm");
    harness.send(Command::SetFrequencyCorrection(ppm));
    assert_eq!(harness.next_state().0.device.hardware.correction, ppm);
    harness.send(Command::SetBiasTee(true));
    assert!(harness.next_state().0.device.hardware.bias_tee);

    // The fake radio has none of them, which is not an error, and they are kept.
    harness.send(Command::Start);
    harness.next_state();
    harness.send(Command::SetDirectSampling(DirectSampling::QBranch));
    let hardware = harness.next_state().0.device.hardware;
    assert_eq!(hardware.direct_sampling, DirectSampling::QBranch);
    assert_eq!(hardware.correction, ppm);
    assert!(hardware.bias_tee);
    // Offset tuning is the exception: asking for it from a radio that cannot is said, and not
    // kept, so the box does not show something that is not so.
    harness.send(Command::SetOffsetTuning(true));
    let (state, error) = harness.next_state();
    assert!(error.is_some());
    assert!(!state.device.hardware.offset_tuning);
    harness.quit();
}

#[test]
fn each_mode_keeps_its_own_noise_reduction() {
    let harness = Harness::start(Plan {
        radios: 1,
        ..Plan::default()
    });
    harness.next_state();
    let vfo = VfoId(0);
    let after = |command| {
        harness.send(command);
        let (state, error) = harness.next_state();
        assert_eq!(error, None);
        state.vfos[0].settings.noise_reduction
    };
    let mode = |mode| Command::SetMode { vfo, mode };
    let off = messages::NoiseReduction::default();
    let set = |on, db| messages::NoiseReduction::new(on, db).expect("amount");
    let choose = |reduction| Command::SetNoiseReduction { vfo, reduction };
    assert_eq!(after(mode(DemodMode::FmNarrow)), off);
    assert_eq!(after(Command::Start), off);
    // On, then another amount, while running.
    assert_eq!(after(choose(set(true, 18))), set(true, 18));
    assert_eq!(after(choose(set(true, 9))), set(true, 9));
    assert_eq!(after(mode(DemodMode::Am)), off);
    assert_eq!(after(mode(DemodMode::FmNarrow)), set(true, 9));
}

#[test]
fn the_noise_blanker_is_one_setting_for_every_mode() {
    let harness = Harness::start(Plan {
        radios: 1,
        ..Plan::default()
    });
    harness.next_state();
    let vfo = VfoId(0);
    let after = |command| {
        harness.send(command);
        let (state, error) = harness.next_state();
        assert_eq!(error, None);
        state.vfos[0].settings.noise_blanking
    };
    let off = messages::NoiseBlanking::default();
    let set = |on, times| messages::NoiseBlanking::new(on, times).expect("number");
    let choose = |blanking| Command::SetNoiseBlanking { vfo, blanking };
    assert_eq!(
        after(Command::SetMode {
            vfo,
            mode: DemodMode::FmNarrow
        }),
        off
    );
    // On while stopped, then another number while running.
    assert_eq!(after(choose(set(true, 8))), set(true, 8));
    assert_eq!(after(Command::Start), set(true, 8));
    assert_eq!(after(choose(set(true, 4))), set(true, 4));
    // Unlike noise reduction, a change of mode leaves it as it is.
    assert_eq!(
        after(Command::SetMode {
            vfo,
            mode: DemodMode::Am
        }),
        set(true, 4)
    );
    assert_eq!(
        after(Command::SetMode {
            vfo,
            mode: DemodMode::FmWide
        }),
        set(true, 4)
    );
}

#[test]
fn a_noise_method_that_cannot_be_built_is_refused_and_the_old_one_kept() {
    let harness = Harness::start(Plan {
        radios: 1,
        ..Plan::default()
    });
    harness.next_state();
    let vfo = VfoId(0);
    let reduction = messages::NoiseReduction::new(true, 12).expect("amount");
    let neural = reduction.with_method(messages::NoiseMethod::Neural);
    let choose = |reduction| Command::SetNoiseReduction { vfo, reduction };
    for running in [false, true] {
        if running {
            harness.send(Command::Start);
            harness.next_state();
        }
        harness.send(choose(reduction));
        assert_eq!(
            harness.next_state().0.vfos[0].settings.noise_reduction,
            reduction
        );
        harness.send(choose(neural));
        let (state, error) = harness.next_state();
        let message = error.expect("the user is told");
        assert!(message.contains("Neural"), "{message}");
        // The old method is still in use, and still shown.
        assert_eq!(state.vfos[0].settings.noise_reduction, reduction);
    }
    harness.quit();
}

#[test]
fn a_model_file_that_is_not_there_is_asked_about_not_reported_as_an_error() {
    let folder = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("controller_models");
    std::fs::create_dir_all(&folder).expect("folder");
    let harness = Harness::start(Plan {
        radios: 1,
        models: engine::demod::ModelFolder::new(folder),
        ..Plan::default()
    });
    harness.next_state();
    let reduction = messages::NoiseReduction::new(true, 12).expect("amount");
    let neural = reduction.with_method(messages::NoiseMethod::Neural);
    harness.send(Command::SetNoiseReduction {
        vfo: VfoId(0),
        reduction: neural,
    });
    let mut asked = false;
    let state = loop {
        match harness.next() {
            Event::ModelNeeded => asked = true,
            Event::Error(message) => panic!("an error was shown: {message}"),
            Event::State(state) => break state,
            _ => {},
        }
    };
    assert!(asked);
    // The old method is kept, and shown.
    assert_ne!(
        state.vfos[0].settings.noise_reduction.method(),
        messages::NoiseMethod::Neural
    );
    harness.quit();
}
