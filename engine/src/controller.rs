//! The engine's side of the interface: turns [`Command`]s into actions and reports [`Event`]s.
//!
//! [`spawn`] starts a thread that owns the running [`Session`] and the sound output. The radio and
//! the sound device are opened on that thread, never on the interface's. It reaches the hardware
//! through [`Backend`], so it is tested with a synthetic radio and no sound card.

use std::path::PathBuf;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use flume::{Receiver, RecvTimeoutError, Sender};
use messages::{
    AgcSpeed, AmDetector, AudioCut, CaptureDelay, ChannelWidth, Command, Counts, DemodMode,
    DeviceId, DeviceInfo, DeviceSettings, Event, FftSize, FrameRate, Frequency, Gain, Hardware,
    NoiseBlanking, NoiseMethod, NoiseReduction, RecordingSettings, RecordingSetup, SampleRate,
    ScanEnd, Squelch, StateSnapshot, StereoMode, StereoThreshold, Tone, TunerBandwidth, VfoId,
    VfoSettings, VfoState, Volume, ZeroTail,
};
use ringbuf::HeapCons;

use crate::demod::chain::Demodulator;
use crate::demod::worker::audio_ring;
use crate::demod::{check_noise_method, model_missing};
use crate::device::{DeviceError, OpenRadio};
use crate::recorder::Recording;
use crate::runner::{FrameQueue, ListenSettings, RunnerError, Session};
use crate::tuning::{self, Capture, Tuning};

/// How often the thread looks at a running session when no command arrives.
const POLL: Duration = Duration::from_millis(100);

/// The least time between two gain steps written to the radio (answer BO). A dragged slider asks
/// for far more than that; only the newest is written.
const GAIN_INTERVAL: Duration = Duration::from_millis(100);

/// The hardware the controller drives.
pub trait Backend {
    /// The radios attached now.
    fn devices(&mut self) -> Vec<DeviceInfo>;
    /// Open one of them.
    fn open_radio(&mut self, id: &DeviceId) -> Result<OpenRadio, DeviceError>;
    /// Find the sound output, before anything is played.
    fn open_audio(&mut self) -> Result<Box<dyn AudioSink>, String>;
}

/// Sound that is playing. It stops when dropped.
pub trait Sound {
    /// How many times it has run out of audio.
    fn underruns(&self) -> u64;
    fn set_volume(&self, volume: Volume);
    fn set_muted(&self, muted: bool);
}

/// A sound output that has been found but is not playing yet.
pub trait AudioSink {
    /// The rate the audio must be made at.
    fn rate_hz(&self) -> u32;
    /// Start playing the ring.
    fn play(
        self: Box<Self>,
        ring: HeapCons<f32>,
        volume: Volume,
        muted: bool,
    ) -> Result<Box<dyn Sound>, String>;
}

/// A setting each mode keeps for itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PerMode<T> {
    pub wide_fm: T,
    pub narrow_fm: T,
    pub am: T,
    pub usb: T,
    pub lsb: T,
}

impl<T: Copy> PerMode<T> {
    pub fn of(self, mode: DemodMode) -> T {
        match mode {
            DemodMode::FmWide => self.wide_fm,
            DemodMode::FmNarrow => self.narrow_fm,
            DemodMode::Am => self.am,
            DemodMode::SsbUpper => self.usb,
            DemodMode::SsbLower => self.lsb,
        }
    }

    pub fn set(&mut self, mode: DemodMode, value: T) {
        match mode {
            DemodMode::FmWide => self.wide_fm = value,
            DemodMode::FmNarrow => self.narrow_fm = value,
            DemodMode::Am => self.am = value,
            DemodMode::SsbUpper => self.usb = value,
            DemodMode::SsbLower => self.lsb = value,
        }
    }
}

/// Each mode's tone control.
pub type Tones = PerMode<Tone>;
/// Each mode's audio cuts.
pub type Cuts = PerMode<AudioCut>;
/// Each mode's noise reduction; wide FM's is never used.
pub type NoiseReductions = PerMode<NoiseReduction>;
/// Each mode's zero-tail squelch.
pub type ZeroTails = PerMode<ZeroTail>;

impl Default for Tones {
    fn default() -> Self {
        let off = Tone::default();
        Self {
            wide_fm: off,
            narrow_fm: off,
            am: off,
            usb: off,
            lsb: off,
        }
    }
}

impl Default for NoiseReductions {
    fn default() -> Self {
        let off = NoiseReduction::default();
        Self {
            wide_fm: off,
            narrow_fm: off,
            am: off,
            usb: off,
            lsb: off,
        }
    }
}

impl Default for Cuts {
    fn default() -> Self {
        let off = AudioCut::default();
        Self {
            wide_fm: off,
            narrow_fm: off,
            am: off,
            usb: off,
            lsb: off,
        }
    }
}

impl Default for ZeroTails {
    fn default() -> Self {
        Self {
            wide_fm: ZeroTail::DEFAULT,
            narrow_fm: ZeroTail::DEFAULT,
            am: ZeroTail::DEFAULT,
            usb: ZeroTail::SSB_DEFAULT,
            lsb: ZeroTail::SSB_DEFAULT,
        }
    }
}

/// The width each mode was last used with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Widths {
    pub wide_fm: ChannelWidth,
    pub narrow_fm: ChannelWidth,
    pub am: ChannelWidth,
    /// Upper and lower sideband share one.
    pub ssb: ChannelWidth,
}

impl Default for Widths {
    fn default() -> Self {
        Self {
            wide_fm: ChannelWidth::WIDE_200_KHZ,
            narrow_fm: ChannelWidth::NARROW_12_5_KHZ,
            am: ChannelWidth::AM_10_KHZ,
            ssb: ChannelWidth::SSB_2_7_KHZ,
        }
    }
}

impl Widths {
    pub fn of(self, mode: DemodMode) -> ChannelWidth {
        match mode {
            DemodMode::FmWide => self.wide_fm,
            DemodMode::FmNarrow => self.narrow_fm,
            DemodMode::Am => self.am,
            DemodMode::SsbUpper | DemodMode::SsbLower => self.ssb,
        }
    }

    pub fn remember(&mut self, mode: DemodMode, width: ChannelWidth) {
        match mode {
            DemodMode::FmWide => self.wide_fm = width,
            DemodMode::FmNarrow => self.narrow_fm = width,
            DemodMode::Am => self.am = width,
            DemodMode::SsbUpper | DemodMode::SsbLower => self.ssb = width,
        }
    }
}

/// What the controller starts from.
#[derive(Debug, Clone)]
pub struct Defaults {
    /// The station and how to receive it. `output_rate_hz` is set from the sound device at
    /// Start.
    pub listen: ListenSettings,
    /// Whether the tuner sets its own gain, and the manual gain for when it does not, if one
    /// has been chosen. These stand for `listen.gain`, which is made from them at Start.
    pub tuner_agc: bool,
    pub manual_gain: Option<Gain>,
    /// The widths to use on changing to each mode.
    pub widths: Widths,
    /// The tone controls; `listen.tone` is replaced by the mode's at the start.
    pub tones: Tones,
    /// The audio cuts; `listen.cut` is replaced by the mode's at the start.
    pub cuts: Cuts,
    /// The noise reduction; `listen.noise_reduction` is replaced by the mode's at the start.
    pub noise_reductions: NoiseReductions,
    /// The zero-tail squelches; `listen.zero_tail` is replaced by the mode's at the start.
    pub zero_tails: ZeroTails,
    pub volume: Volume,
    pub muted: bool,
    /// Where the squelch goes when switched on.
    pub squelch_threshold: Squelch,
    pub frame_rate: FrameRate,
    pub fft_size: FftSize,
    /// How recordings are made, and the folder they go in.
    pub recording: RecordingSettings,
    pub recording_folder: PathBuf,
    /// Where spectrum frames go while receiving. They are only made if `listen.spectrum` asks.
    pub frames: Option<FrameQueue>,
}

/// Start the controller thread. It runs until it is sent [`Command::Quit`] or the command
/// channel closes, and then stops whatever is running.
///
/// `backend` is built on the new thread, so what it holds need not be `Send`.
///
/// # Errors
///
/// Returns an error if the thread cannot start.
pub fn spawn<B: Backend>(
    backend: impl FnOnce() -> B + Send + 'static,
    defaults: Defaults,
    commands: Receiver<Command>,
    events: Sender<Event>,
) -> std::io::Result<JoinHandle<()>> {
    let mut defaults = defaults;
    defaults.listen.tone = defaults.tones.of(defaults.listen.mode);
    defaults.listen.cut = defaults.cuts.of(defaults.listen.mode);
    defaults.listen.noise_reduction = defaults.noise_reductions.of(defaults.listen.mode);
    // One left as a method that cannot be built here, such as a model since deleted, would stop
    // every Start: begin with the spectral method instead.
    if let Err(error) = check_noise_method(
        defaults.listen.noise_reduction.method(),
        defaults.listen.models,
    ) {
        tracing::warn!(event = "noise_method_unavailable", %error, "using the spectral method");
        defaults.listen.noise_reduction = defaults
            .listen
            .noise_reduction
            .with_method(NoiseMethod::Spectral);
    }
    defaults.listen.zero_tail = defaults.zero_tails.of(defaults.listen.mode);
    let listen = &mut defaults.listen;
    if listen.center.is_none() {
        listen.center = tuning::place(listen.frequency, capture_of(listen), listen.width)
            .map(|placed| placed.center);
    }
    let span = tracing::Span::current();
    std::thread::Builder::new()
        .name("controller".into())
        .spawn(move || {
            let _entered = span.enter();
            let listen = defaults.listen;
            Controller {
                backend: backend(),
                tuner_agc: defaults.tuner_agc,
                manual_gain: defaults.manual_gain,
                gain_steps: Vec::new(),
                filters: Vec::new(),
                gain_waiting: false,
                gain_written: None,
                widths: {
                    let mut widths = defaults.widths;
                    widths.remember(listen.mode, listen.width);
                    widths
                },
                defaults,
                events,
                devices: Vec::new(),
                selected: None,
                running: None,
                scan: None,
                scan_silenced: false,
            }
            .run(&commands);
        })
}

/// A session and the sound playing from it. The sound stops first when this is dropped.
struct Running {
    /// Declared first so that it is dropped, and the sound stops, before the session.
    sound: Box<dyn Sound>,
    session: Session,
    /// What has been logged so far, so only news is logged.
    underruns: u64,
    samples_lost: u64,
    underrun_reports: u32,
    loss_reports: u32,
    flow: Flow,
    started: Instant,
    /// The recording being made, if any.
    recording: Option<Recording>,
}

/// How long samples are counted for before judging whether they are all arriving, and how long
/// the first count after a start takes, which is not judged.
const FLOW_WINDOW: Duration = Duration::from_secs(2);
const FLOW_SETTLE: Duration = Duration::from_secs(1);
/// The fraction of the samples that must arrive. Less than the whole, because they come in
/// blocks; the radio's own clock is far closer than this.
const FLOW_ENOUGH: f64 = 0.98;

/// Watches for lost samples. A radio that sends faster than USB or the computer can carry loses
/// them silently, so they are counted and compared with the clock.
#[derive(Debug, Clone, Copy)]
struct Flow {
    since: Instant,
    captured: u64,
    lost: u64,
    settled: bool,
    losing: bool,
}

impl Flow {
    fn start(now: Instant) -> Self {
        Self {
            since: now,
            captured: 0,
            lost: 0,
            settled: false,
            losing: false,
        }
    }

    /// Take the totals of samples captured and lost further on. Returns whether samples are
    /// being lost, when that changes.
    fn update(&mut self, now: Instant, captured: u64, lost: u64, rate_hz: u32) -> Option<bool> {
        let elapsed = now.saturating_duration_since(self.since);
        if elapsed
            < if self.settled {
                FLOW_WINDOW
            } else {
                FLOW_SETTLE
            }
        {
            return None;
        }
        let expected = f64::from(rate_hz) * elapsed.as_secs_f64();
        let losing = self.settled
            && (((captured - self.captured) as f64) < expected * FLOW_ENOUGH || lost > self.lost);
        let changed = losing != self.losing;
        *self = Self {
            since: now,
            captured,
            lost,
            settled: true,
            losing,
        };
        changed.then_some(losing)
    }
}

struct Controller<B> {
    backend: B,
    defaults: Defaults,
    events: Sender<Event>,
    devices: Vec<DeviceInfo>,
    selected: Option<DeviceId>,
    running: Option<Running>,
    /// The gain settings are the truth; `defaults.listen.gain` is made from them at Start.
    tuner_agc: bool,
    /// Not known until chosen, or until a radio has said what its steps are.
    manual_gain: Option<Gain>,
    /// The steps of the radio last started, empty before that.
    gain_steps: Vec<Gain>,
    /// The tuner filter widths of that radio, empty before the first start.
    filters: Vec<TunerBandwidth>,
    /// Whether `manual_gain` has yet to be written to the running radio, and when a step was
    /// last written.
    gain_waiting: bool,
    gain_written: Option<Instant>,
    /// The width each mode was last used with.
    widths: Widths,
    /// The scan being made, if any.
    scan: Option<scanner::ScanRun>,
    /// Whether the scan has the sound silenced between signals.
    scan_silenced: bool,
}

impl<B: Backend> Controller<B> {
    fn run(mut self, commands: &Receiver<Command>) {
        self.find_devices();
        // Watching goes by the clock, not by quiet: a slider being dragged sends commands
        // without a pause, and that is when the level is wanted most.
        let mut next_watch = Instant::now() + POLL;
        let mut next_scan = Instant::now();
        loop {
            let wake = match self.gain_written {
                Some(written) if self.gain_waiting => next_watch.min(written + GAIN_INTERVAL),
                _ => next_watch,
            };
            let wake = if self.scan.is_some() {
                wake.min(next_scan)
            } else {
                wake
            };
            match commands.recv_deadline(wake) {
                Ok(Command::Quit) | Err(RecvTimeoutError::Disconnected) => break,
                Ok(command) => self.handle(command),
                Err(RecvTimeoutError::Timeout) => {},
            }
            self.write_waiting_gain();
            if self.scan.is_some() && Instant::now() >= next_scan {
                self.tick_scan();
                next_scan = Instant::now() + scanner::SCAN_INTERVAL;
            }
            if Instant::now() >= next_watch {
                self.watch();
                next_watch = Instant::now() + POLL;
            }
        }
        self.stop();
        tracing::info!(event = "controller_stopped", "finished");
    }

    fn log_command(command: &Command) {
        // A scroll wheel or a slider sends many commands, so those are only logged when
        // debugging.
        if matches!(
            command,
            Command::SetVfoFrequency { .. }
                | Command::StepVfoFrequency { .. }
                | Command::SetCenterFrequency(_)
                | Command::StepCenterFrequency(_)
                | Command::SetGain(_)
                | Command::SetSquelch { .. }
                | Command::SetVolume { .. }
        ) {
            tracing::debug!(event = "command", command = ?command, "received");
        } else {
            tracing::info!(event = "command", command = ?command, "received");
        }
    }

    fn handle(&mut self, command: Command) {
        Self::log_command(&command);
        if let Some(reason) = scanner::ends_scan(&command) {
            self.end_scan(reason);
        }
        // Every command but Quit is answered with at least one state: the window counts on it
        // to know when its controls are up to date.
        match command {
            command @ (Command::StartScan(_) | Command::StopScan) => self.handle_scan(command),
            command @ (Command::SetRecording(_)
            | Command::SetRecordingFolder(_)
            | Command::StartRecording
            | Command::StopRecording) => self.handle_recording(command),
            Command::FindDevices => self.find_devices(),
            Command::SelectDevice(id) => self.select(id),
            Command::Start => self.start(),
            Command::Stop => {
                self.stop();
                self.send_state();
            },
            // Handled by the loop.
            Command::Quit => {},
            Command::SetVfoFrequency { vfo, frequency } => {
                if self.known(vfo) {
                    self.tune_station(frequency);
                }
            },
            Command::StepVfoFrequency { vfo, by_hz } => {
                if self.known(vfo) {
                    match stepped(self.defaults.listen.frequency, by_hz) {
                        Some(frequency) => self.tune_station(frequency),
                        None => self.refuse_tuning(),
                    }
                }
            },
            Command::SetCenterFrequency(center) => self.move_center(center),
            Command::StepCenterFrequency(by_hz) => match stepped(self.tuning().center, by_hz) {
                Some(center) => self.move_center(center),
                None => self.refuse_tuning(),
            },
            Command::SetGain(gain) => {
                self.manual_gain = Some(gain);
                self.gain_waiting = self.running.is_some() && !self.tuner_agc;
                self.write_waiting_gain();
                self.send_state();
            },
            Command::SetTunerAgc(on) => self.set_gain(on, self.manual_gain),
            Command::SetRtlAgc(on) => self.set_rtl_agc(on),
            command @ (Command::SetFrequencyCorrection(_)
            | Command::SetDirectSampling(_)
            | Command::SetOffsetTuning(_)
            | Command::SetBiasTee(_)) => self.handle_hardware(command),
            Command::SetDcBlock(on) => {
                self.defaults.listen.dc_block = on;
                if let Some(running) = &mut self.running {
                    running.session.set_dc_block(on);
                }
                self.send_state();
            },
            Command::SetMode { vfo, mode } => {
                if self.known(vfo) {
                    self.set_channel(mode, self.widths.of(mode));
                }
            },
            Command::SetChannelWidth { vfo, width } => {
                if self.known(vfo) {
                    self.set_channel(self.defaults.listen.mode, width);
                }
            },
            Command::SetAmDetector { vfo, detector } => {
                if self.known(vfo) {
                    self.set_am_detector(detector);
                }
            },
            Command::SetAgcSpeed { vfo, speed } => {
                if self.known(vfo) {
                    self.set_agc_speed(speed);
                }
            },
            Command::SetDeEmphasis { vfo, de_emphasis } => {
                if self.known(vfo) {
                    self.defaults.listen.de_emphasis = de_emphasis;
                    if let Some(running) = &mut self.running {
                        running.session.set_de_emphasis(de_emphasis);
                    }
                    self.send_state();
                }
            },
            Command::SetTone { vfo, tone } => self.set_tone(vfo, tone),
            Command::SetCut { vfo, cut } => self.set_cut(vfo, cut),
            Command::SetNoiseReduction { vfo, reduction } => self.set_reduction(vfo, reduction),
            Command::SetNoiseBlanking { vfo, blanking } => self.set_noise_blanking(vfo, blanking),
            Command::SetStereo { vfo, stereo } => {
                self.if_known(vfo, |this| this.set_stereo(stereo));
            },
            Command::SetClickSuppressor { vfo, on } => self.set_click_suppressor(vfo, on),
            Command::SetStereoThreshold { vfo, threshold } => {
                self.if_known(vfo, |this| this.set_stereo_threshold(threshold));
            },
            Command::SetZeroTail { vfo, zero_tail } => {
                if self.known(vfo) {
                    let mode = self.defaults.listen.mode;
                    if self.apply_zero_tail(zero_tail) {
                        self.defaults.zero_tails.set(mode, zero_tail);
                    }
                    self.send_state();
                }
            },
            Command::SetSquelch { vfo, squelch } => {
                if self.known(vfo) {
                    self.defaults.listen.squelch = squelch;
                    if let Some(threshold) = squelch {
                        self.defaults.squelch_threshold = threshold;
                    }
                    if let Some(running) = &mut self.running {
                        running.session.set_squelch(squelch);
                    }
                    self.send_state();
                }
            },
            Command::SetVolume { vfo, volume } => {
                if self.known(vfo) {
                    self.defaults.volume = volume;
                    if let Some(running) = &self.running {
                        running.sound.set_volume(volume);
                    }
                    self.send_state();
                }
            },
            Command::SetMuted { vfo, muted } => {
                if self.known(vfo) {
                    self.defaults.muted = muted;
                    if let Some(running) = &self.running {
                        running.sound.set_muted(muted || self.scan_silenced);
                    }
                    self.send_state();
                }
            },
            Command::SetFrameRate(frame_rate) => {
                self.defaults.frame_rate = frame_rate;
                // What the next Start uses.
                if let Some(options) = &mut self.defaults.listen.spectrum {
                    options.frame_rate = frame_rate;
                }
                if let Some(running) = &mut self.running {
                    running.session.set_frame_rate(frame_rate);
                }
                self.send_state();
            },
            Command::SetFftSize(fft_size) => self.set_fft_size(fft_size),
            Command::SetSampleRate(rate) => self.set_sample_rate(rate),
            Command::SetTunerBandwidth(filter) => self.set_filter(filter),
            Command::SetCaptureDelay(delay) => self.set_delay(delay),
        }
    }

    /// Write the newest gain asked for, unless one was written too recently; the loop comes back
    /// for it then. If the radio refuses, what it has stands.
    fn write_waiting_gain(&mut self) {
        if !self.gain_waiting
            || self
                .gain_written
                .is_some_and(|written| written.elapsed() < GAIN_INTERVAL)
        {
            return;
        }
        self.gain_waiting = false;
        let Some(running) = &mut self.running else {
            return;
        };
        let result = running.session.set_gain(self.manual_gain);
        self.gain_written = Some(Instant::now());
        if let Err(error) = result {
            tracing::warn!(event = "gain_failed", %error);
            self.manual_gain = running.session.settings().gain;
            self.report("The radio would not change the gain.".to_owned());
            self.send_state();
        }
    }

    /// Switch the tuner's automatic gain on or off. If the radio refuses, the old setting stands.
    fn set_gain(&mut self, tuner_agc: bool, manual: Option<Gain>) {
        // This writes the newest step itself.
        self.gain_waiting = false;
        let manual = manual.or_else(|| middle(&self.gain_steps));
        if let Some(running) = &mut self.running
            && let Err(error) = running
                .session
                .set_gain(if tuner_agc { None } else { manual })
        {
            tracing::warn!(event = "gain_failed", %error);
            self.report("The radio would not change the gain.".to_owned());
        } else {
            self.tuner_agc = tuner_agc;
            self.manual_gain = manual;
        }
        self.send_state();
    }

    fn set_rtl_agc(&mut self, on: bool) {
        if let Some(running) = &mut self.running
            && let Err(error) = running.session.set_rtl_agc(on)
        {
            tracing::warn!(event = "rtl_agc_failed", %error);
            self.report("The radio would not change its automatic gain.".to_owned());
        } else {
            self.defaults.listen.rtl_agc = on;
        }
        self.send_state();
    }

    fn handle_hardware(&mut self, command: Command) {
        match command {
            Command::SetFrequencyCorrection(correction) => self.set_hardware(
                "frequency correction",
                |hardware| hardware.correction = correction,
                |session| session.set_frequency_correction(correction),
            ),
            Command::SetDirectSampling(mode) => self.set_hardware(
                "direct sampling",
                |hardware| hardware.direct_sampling = mode,
                |session| session.set_direct_sampling(mode),
            ),
            Command::SetOffsetTuning(on) => self.set_hardware(
                "offset tuning",
                |hardware| hardware.offset_tuning = on,
                |session| session.set_offset_tuning(on),
            ),
            Command::SetBiasTee(on) => self.set_hardware(
                "the bias tee",
                |hardware| hardware.bias_tee = on,
                |session| session.set_bias_tee(on),
            ),
            _ => unreachable!("only front-end commands are sent here"),
        }
    }

    /// Change one of the radio's front-end settings. While receiving, the radio must accept it
    /// first; otherwise the user is told and the setting stays as it was.
    fn set_hardware(
        &mut self,
        name: &str,
        change: impl FnOnce(&mut Hardware),
        apply: impl FnOnce(&mut Session) -> Result<(), RunnerError>,
    ) {
        match self
            .running
            .as_mut()
            .map(|running| apply(&mut running.session))
        {
            Some(Err(error)) => {
                tracing::warn!(event = "hardware_setting_failed", setting = name, %error);
                self.report(format!("The radio would not change {name}: {error}."));
            },
            _ => change(&mut self.defaults.listen.hardware),
        }
        self.send_state();
    }

    /// Whether a chosen filter still makes sense at another sample rate.
    fn suits(&self, filter: TunerBandwidth, rate: SampleRate) -> bool {
        if self.filters.is_empty() {
            filter.hz() <= rate.hz()
        } else {
            TunerBandwidth::offered(&self.filters, rate).contains(&filter)
        }
    }

    /// Change the sample rate. A running receiver is stopped and started again, which leaves a
    /// short gap; if the radio will not use the new rate, the old one comes back.
    /// The spectrum's number of bins: kept for the next Start, and applied to one running.
    fn set_fft_size(&mut self, fft_size: FftSize) {
        self.defaults.fft_size = fft_size;
        if let Some(options) = &mut self.defaults.listen.spectrum {
            options.fft_size = fft_size.bins() as usize;
        }
        if let Some(running) = &mut self.running {
            running.session.set_fft_size(fft_size);
        }
        self.send_state();
    }

    fn set_sample_rate(&mut self, rate: SampleRate) {
        let before = self.defaults.listen;
        if rate == before.sample_rate {
            self.send_state();
            return;
        }
        let filter = before.filter.filter(|&filter| self.suits(filter, rate));
        let capture = Capture { rate, filter };
        let Some(placed) = tuning::place(before.frequency, capture, before.width) else {
            self.refuse_tuning();
            return;
        };
        let was_running = self.running.is_some();
        self.stop();
        self.defaults.listen.sample_rate = rate;
        self.defaults.listen.filter = filter;
        self.defaults.listen.center = Some(placed.center);
        if was_running {
            match self.try_start() {
                Ok(running) => self.running = Some(running),
                Err(message) => {
                    self.report(format!(
                        "The radio would not use {} MS/s. {message}",
                        f64::from(rate.hz()) / 1e6
                    ));
                    self.defaults.listen = before;
                    match self.try_start() {
                        Ok(running) => self.running = Some(running),
                        Err(message) => self.report(message),
                    }
                },
            }
        }
        self.send_state();
    }

    /// Change the delay. The receiver is started again, as its buffers are of a fixed size.
    fn set_delay(&mut self, delay: Option<CaptureDelay>) {
        let before = self.defaults.listen.delay;
        if delay != before {
            let was_running = self.running.is_some();
            self.stop();
            self.defaults.listen.delay = delay;
            if was_running {
                match self.try_start() {
                    Ok(running) => self.running = Some(running),
                    Err(message) => {
                        self.report(message);
                        self.defaults.listen.delay = before;
                        match self.try_start() {
                            Ok(running) => self.running = Some(running),
                            Err(message) => self.report(message),
                        }
                    },
                }
            }
        }
        self.send_state();
    }

    /// Set the tuner's filter, moving the centre first if the station would be outside it.
    fn set_filter(&mut self, filter: Option<TunerBandwidth>) {
        let listen = self.defaults.listen;
        let capture = Capture {
            rate: listen.sample_rate,
            filter,
        };
        let Some(new) =
            tuning::tune_station(self.tuning(), listen.frequency, capture, listen.width)
        else {
            self.refuse_tuning();
            return;
        };
        if let Some(running) = &mut self.running {
            // The centre first: the library retunes to it as it changes the filter.
            let result = running
                .session
                .retune(new.center, new.station)
                .and_then(|()| running.session.set_filter(filter));
            if let Err(error) = result {
                tracing::warn!(event = "filter_failed", %error);
                self.defaults.listen.center = running.session.settings().center;
                self.report("The radio would not change its filter.".to_owned());
                self.send_state();
                return;
            }
        }
        self.defaults.listen.filter = filter;
        self.defaults.listen.center = Some(new.center);
        self.send_state();
    }

    /// Change the mode and width, moving the centre only if the channel no longer fits.
    fn set_channel(&mut self, mode: DemodMode, width: ChannelWidth) {
        let listen = self.defaults.listen;
        let new = tuning::tune_station(self.tuning(), listen.frequency, capture_of(&listen), width)
            .filter(|new| {
                // Try building it, so a width that cannot be used is refused now, not at Start.
                Demodulator::with_output_rate(
                    listen.sample_rate,
                    mode,
                    width,
                    listen.de_emphasis,
                    new.offset_hz(),
                    listen.output_rate_hz,
                )
                .inspect_err(|error| tracing::warn!(event = "channel_refused", %error))
                .is_ok()
            });
        let Some(new) = new else {
            self.report(format!(
                "A channel {} kHz wide cannot be received here.",
                f64::from(width.hz()) / 1e3
            ));
            self.send_state();
            return;
        };
        if let Some(running) = &mut self.running
            && let Err(error) = running.session.set_channel(mode, width, new.center)
        {
            tracing::warn!(event = "channel_failed", %error);
            self.report("The receiver could not change the channel.".to_owned());
        } else {
            self.defaults.listen.mode = mode;
            self.defaults.listen.width = width;
            self.defaults.listen.center = Some(new.center);
            self.widths.remember(mode, width);
            self.apply_tone(self.defaults.tones.of(mode));
            self.apply_cut(self.defaults.cuts.of(mode));
            self.apply_noise_reduction(self.defaults.noise_reductions.of(mode));
            self.apply_zero_tail(self.defaults.zero_tails.of(mode));
        }
        self.send_state();
    }

    /// Give the receiver a zero-tail squelch. Returns whether it took it.
    fn apply_zero_tail(&mut self, zero_tail: ZeroTail) -> bool {
        if let Some(running) = &mut self.running
            && let Err(error) = running.session.set_zero_tail(zero_tail)
        {
            tracing::warn!(event = "zero_tail_failed", %error);
            self.report("The receiver could not change the squelch.".to_owned());
            return false;
        }
        self.defaults.listen.zero_tail = zero_tail;
        true
    }

    fn set_cut(&mut self, vfo: VfoId, cut: AudioCut) {
        if self.known(vfo) {
            let mode = self.defaults.listen.mode;
            self.defaults.cuts.set(mode, cut);
            self.apply_cut(cut);
            self.send_state();
        }
    }

    fn set_tone(&mut self, vfo: VfoId, tone: Tone) {
        if self.known(vfo) {
            let mode = self.defaults.listen.mode;
            self.defaults.tones.set(mode, tone);
            self.apply_tone(tone);
            self.send_state();
        }
    }

    fn set_reduction(&mut self, vfo: VfoId, noise_reduction: NoiseReduction) {
        if self.known(vfo) {
            let mode = self.defaults.listen.mode;
            if self.apply_noise_reduction(noise_reduction) {
                self.defaults.noise_reductions.set(mode, noise_reduction);
            }
            self.send_state();
        }
    }

    /// Give the receiver its noise reduction. Returns whether it took it.
    fn apply_noise_reduction(&mut self, noise_reduction: NoiseReduction) -> bool {
        // Running, the session builds it; stopped, only ask whether it could be built.
        let result = match &mut self.running {
            Some(running) => running
                .session
                .set_noise_reduction(noise_reduction)
                .map_err(|error| error.to_string()),
            None => check_noise_method(noise_reduction.method(), self.defaults.listen.models)
                .map_err(|error| error.to_string()),
        };
        if result.is_err() && model_missing(noise_reduction.method(), self.defaults.listen.models) {
            // Not an error: the user may want it fetched. The receiver goes on as it was.
            tracing::info!(event = "model_needed", "the neural model file is not there");
            self.send(Event::ModelNeeded);
            return false;
        }
        if let Err(error) = result {
            tracing::warn!(event = "noise_reduction_failed", %error);
            self.report(format!(
                "The receiver could not change the noise reduction: {error}."
            ));
            return false;
        }
        self.defaults.listen.noise_reduction = noise_reduction;
        true
    }

    fn apply_cut(&mut self, cut: AudioCut) {
        self.defaults.listen.cut = cut;
        if let Some(running) = &mut self.running {
            running.session.set_cut(cut);
        }
    }

    fn apply_tone(&mut self, tone: Tone) {
        self.defaults.listen.tone = tone;
        if let Some(running) = &mut self.running {
            running.session.set_tone(tone);
        }
    }

    fn set_agc_speed(&mut self, speed: AgcSpeed) {
        if let Some(running) = &mut self.running
            && let Err(error) = running.session.set_agc_speed(speed)
        {
            tracing::warn!(event = "agc_speed_failed", %error);
            self.report("The receiver could not change the SSB levelling.".to_owned());
        } else {
            self.defaults.listen.agc_speed = speed;
        }
        self.send_state();
    }

    /// Run `change` only for a VFO that exists.
    fn if_known(&mut self, vfo: VfoId, change: impl FnOnce(&mut Self)) {
        if self.known(vfo) {
            change(self);
        }
    }

    fn set_noise_blanking(&mut self, vfo: VfoId, blanking: NoiseBlanking) {
        self.if_known(vfo, |this| {
            this.defaults.listen.noise_blanking = blanking;
            if let Some(running) = &mut this.running {
                running.session.set_noise_blanking(blanking);
            }
            this.send_state();
        });
    }

    fn set_click_suppressor(&mut self, vfo: VfoId, on: bool) {
        self.if_known(vfo, |this| {
            this.defaults.listen.click_suppressor = on;
            if let Some(running) = &mut this.running {
                running.session.set_click_suppressor(on);
            }
            this.send_state();
        });
    }

    fn set_stereo_threshold(&mut self, threshold: StereoThreshold) {
        self.defaults.listen.stereo_threshold = threshold;
        if let Some(running) = &mut self.running {
            running.session.set_stereo_threshold(threshold);
        }
        self.send_state();
    }

    fn set_stereo(&mut self, stereo: StereoMode) {
        if let Some(running) = &mut self.running
            && let Err(error) = running.session.set_stereo(stereo)
        {
            tracing::warn!(event = "stereo_failed", %error);
            self.report("The receiver could not change the stereo setting.".to_owned());
        } else {
            self.defaults.listen.stereo = stereo;
        }
        self.send_state();
    }

    fn set_am_detector(&mut self, detector: AmDetector) {
        if let Some(running) = &mut self.running
            && let Err(error) = running.session.set_am_detector(detector)
        {
            tracing::warn!(event = "am_detector_failed", %error);
            self.report("The receiver could not change the AM detector.".to_owned());
        } else {
            self.defaults.listen.am_detector = detector;
        }
        self.send_state();
    }

    /// Where the radio and the station are now, or will be at Start.
    fn tuning(&self) -> Tuning {
        let listen = self.defaults.listen;
        Tuning {
            // Filled in by `spawn`; the station itself stands in if it could not be placed.
            center: listen.center.unwrap_or(listen.frequency),
            station: listen.frequency,
        }
    }

    /// Whether there is such a VFO; says so if not.
    fn known(&self, vfo: VfoId) -> bool {
        let known = vfo == VfoId(0);
        if !known {
            self.report(format!("There is no receiver number {}.", vfo.0));
            self.send_state();
        }
        known
    }

    fn refuse_tuning(&self) {
        self.report("That frequency is out of range.".to_owned());
        self.send_state();
    }

    fn tune_station(&mut self, station: Frequency) {
        let listen = self.defaults.listen;
        match tuning::tune_station(self.tuning(), station, capture_of(&listen), listen.width) {
            Some(new) => self.retune(new),
            None => self.refuse_tuning(),
        }
    }

    fn move_center(&mut self, center: Frequency) {
        let listen = self.defaults.listen;
        self.retune(tuning::move_center(
            self.tuning(),
            center,
            capture_of(&listen),
            listen.width,
        ));
    }

    /// Apply a new tuning, live if receiving. If the radio refuses, the old one stands.
    fn retune(&mut self, new: Tuning) {
        self.apply_tuning(new);
        self.send_state();
    }

    /// As [`Self::retune`], without answering with a state. Returns whether it worked.
    fn apply_tuning(&mut self, new: Tuning) -> bool {
        if let Some(running) = &mut self.running
            && let Err(error) = running.session.retune(new.center, new.station)
        {
            tracing::warn!(event = "retune_failed", center_hz = new.center.hz(), %error);
            self.report(format!(
                "The radio would not tune to {:.3} MHz.",
                new.station.hz() as f64 / 1e6
            ));
            false
        } else {
            self.defaults.listen.center = Some(new.center);
            self.defaults.listen.frequency = new.station;
            true
        }
    }

    fn send(&self, event: Event) {
        // A closed channel means the interface has gone; the loop ends with the command channel.
        let _ = self.events.send(event);
    }

    fn report(&self, message: String) {
        tracing::error!(event = "user_error", message = %message, "shown to the user");
        self.send(Event::Error(message));
    }

    /// Look for radios. Exactly one is chosen without asking.
    fn find_devices(&mut self) {
        self.devices = self.backend.devices();
        tracing::info!(
            event = "devices_found",
            count = self.devices.len(),
            "looked for radios"
        );
        let still_there = self
            .selected
            .as_ref()
            .is_some_and(|id| self.devices.iter().any(|d| d.id == *id));
        if !still_there {
            self.forget_gain_steps();
            self.selected = match self.devices.as_slice() {
                [only] => Some(only.id.clone()),
                _ => None,
            };
        }
        self.send(Event::DevicesFound(self.devices.clone()));
        self.send_state();
    }

    fn select(&mut self, id: DeviceId) {
        if self.running.is_some() {
            self.report("Stop the receiver before choosing another radio.".to_owned());
        } else if self.devices.iter().any(|d| d.id == id) {
            if self.selected.as_ref() != Some(&id) {
                self.forget_gain_steps();
            }
            self.selected = Some(id);
        } else {
            self.report("That radio is no longer there. Look for radios again.".to_owned());
        }
        self.send_state();
    }

    /// Another radio may have other steps.
    fn forget_gain_steps(&mut self) {
        if !self.filters.is_empty() {
            self.filters.clear();
            self.send(Event::TunerFilters(Vec::new()));
        }
        if !self.gain_steps.is_empty() {
            self.gain_steps.clear();
            self.send(Event::GainSteps(Vec::new()));
        }
    }

    fn start(&mut self) {
        if self.running.is_some() {
            self.send_state();
            return;
        }
        match self.try_start() {
            Ok(running) => {
                self.gain_steps = running.session.gain_steps().to_vec();
                self.send(Event::GainSteps(self.gain_steps.clone()));
                self.filters = running.session.filter_widths().to_vec();
                self.send(Event::TunerFilters(self.filters.clone()));
                self.running = Some(running);
            },
            Err(message) => self.report(message),
        }
        self.send_state();
    }

    fn try_start(&mut self) -> Result<Running, String> {
        let Some(id) = self.selected.clone() else {
            return Err(if self.devices.is_empty() {
                "No radio found. Plug one in, then look for radios again.".to_owned()
            } else {
                "Choose a radio first.".to_owned()
            });
        };
        // The sound output first: it decides the audio rate, and failing early leaves the radio
        // untouched.
        let sink = self.backend.open_audio()?;
        let open = self
            .backend
            .open_radio(&id)
            .map_err(|error| device_message(&error))?;
        self.manual_gain = self.manual_gain.or_else(|| middle(open.radio.gains()));
        let settings = ListenSettings {
            gain: if self.tuner_agc {
                None
            } else {
                self.manual_gain
            },
            output_rate_hz: sink.rate_hz(),
            ..self.defaults.listen
        };
        let (producer, consumer) = audio_ring(sink.rate_hz() as usize)
            .map_err(|error| format!("Could not set up the audio: {error}."))?;
        let session =
            Session::start_with_frames(open, settings, producer, self.defaults.frames.clone())
                .map_err(|error| match error {
                    RunnerError::Device(device) => device_message(&device),
                    other => format!("The receiver could not start: {other}."),
                })?;
        let sound = sink.play(consumer, self.defaults.volume, self.defaults.muted)?;
        Ok(Running {
            sound,
            session,
            underruns: 0,
            samples_lost: 0,
            underrun_reports: 0,
            loss_reports: 0,
            flow: Flow::start(Instant::now()),
            started: Instant::now(),
            recording: None,
        })
    }

    /// Stop whatever is running. Returns whether a fault was reported while doing so.
    fn stop(&mut self) -> bool {
        // Start applies the newest gain.
        self.gain_waiting = false;
        self.end_scan(ScanEnd::ReceiverStopped);
        let Some(mut running) = self.running.take() else {
            return false;
        };
        let recording = running.recording.take();
        let Running {
            sound,
            session,
            flow,
            ..
        } = running;
        if flow.losing {
            self.send(Event::Losing(false));
        }
        let underruns = sound.underruns();
        drop(sound);
        let stopped = session.stop();
        // The file is closed after the receiver, so it has everything the receiver made.
        if let Some(recording) = recording {
            self.finish_recording(recording);
        }
        match stopped {
            Ok(totals) => {
                tracing::info!(
                    event = "run_totals",
                    captured = totals.captured,
                    samples_lost = totals.samples_lost,
                    spectrum_samples_lost = totals.spectrum.map_or(0, |s| s.samples_lost),
                    audio_dropped = totals.worker.audio_dropped,
                    underruns,
                    "what the run lost",
                );
                false
            },
            Err(error) => {
                self.report(match error {
                    RunnerError::Device(device) => device_message(&device),
                    other => format!("The receiver stopped with a fault: {other}."),
                });
                true
            },
        }
    }

    /// Log new losses, and notice a radio that has stopped sending, for example because it was
    /// unplugged.
    fn watch(&mut self) {
        let Some(running) = &mut self.running else {
            return;
        };
        let status = running.session.status();
        self.watch_recording();
        let Some(running) = &mut self.running else {
            return;
        };
        if let Some(db) = status.level_db {
            let _ = self.events.send(Event::Level {
                db,
                squelch_open: status.squelch_open,
                carrier: status.carrier,
                stereo: status.stereo,
            });
        }
        let underruns = running.sound.underruns();
        let _ = self.events.send(Event::Counts(Counts {
            since_start: running.started.elapsed(),
            captured: status.captured,
            demod_lost: status.samples_lost,
            spectrum_lost: status.spectrum.map_or(0, |s| s.samples_lost),
            audio_dropped: status.worker.audio_dropped,
            underruns,
        }));
        // A few are warnings; after that it is a steady fault, so say less (CLAUDE.md 4.3).
        if underruns > running.underruns {
            match news(&mut running.underrun_reports, underruns, running.underruns) {
                Some(News::Warn) => {
                    tracing::warn!(
                        event = "audio_underrun",
                        underruns,
                        "the sound ran out of audio"
                    );
                },
                Some(News::Info) => {
                    tracing::info!(
                        event = "audio_underrun",
                        underruns,
                        "still running out of audio"
                    );
                },
                None => {},
            }
            running.underruns = underruns;
        }
        let samples_lost = status.samples_lost;
        let rate_hz = self.defaults.listen.sample_rate.hz();
        if let Some(losing) =
            running
                .flow
                .update(Instant::now(), status.captured, samples_lost, rate_hz)
        {
            if losing {
                tracing::warn!(
                    event = "samples_arriving_short",
                    sample_rate_hz = rate_hz,
                    captured = status.captured,
                    samples_lost,
                    "samples are being lost",
                );
            } else {
                tracing::info!(event = "samples_arriving", "no longer losing samples");
            }
            let _ = self.events.send(Event::Losing(losing));
        }
        if samples_lost > running.samples_lost {
            // Counted in samples, so a "step" is about a second of them.
            let step = u64::from(self.defaults.listen.sample_rate.hz());
            match news(
                &mut running.loss_reports,
                samples_lost / step * NEWS_EVERY,
                running.samples_lost / step * NEWS_EVERY,
            ) {
                Some(News::Warn) => tracing::warn!(
                    event = "samples_lost",
                    samples_lost,
                    "the demodulator is not keeping up with the radio",
                ),
                Some(News::Info) => tracing::info!(
                    event = "samples_lost",
                    samples_lost,
                    "the demodulator is still not keeping up",
                ),
                None => {},
            }
            running.samples_lost = samples_lost;
        }
        if !status.capture_running {
            if !self.stop() {
                self.report("The radio stopped sending samples.".to_owned());
            }
            self.find_devices();
        }
    }

    fn send_state(&self) {
        let listen = self.defaults.listen;
        self.send(Event::State(StateSnapshot {
            running: self.running.is_some(),
            selected_device: self.selected.clone(),
            device: DeviceSettings {
                center: self.tuning().center,
                sample_rate: listen.sample_rate,
                tuner_bandwidth: listen.filter,
                capture_delay: listen.delay,
                gain: self.manual_gain,
                tuner_agc: self.tuner_agc,
                rtl_agc: listen.rtl_agc,
                dc_block: listen.dc_block,
                hardware: listen.hardware,
            },
            vfos: vec![VfoState {
                id: VfoId(0),
                settings: VfoSettings {
                    frequency: listen.frequency,
                    mode: listen.mode,
                    channel_width: listen.width,
                    am_detector: listen.am_detector,
                    agc_speed: listen.agc_speed,
                    de_emphasis: listen.de_emphasis,
                    tone: listen.tone,
                    cut: listen.cut,
                    noise_reduction: listen.noise_reduction,
                    noise_blanking: listen.noise_blanking,
                    stereo: listen.stereo,
                    stereo_threshold: listen.stereo_threshold,
                    click_suppressor: listen.click_suppressor,
                    zero_tail: listen.zero_tail,
                    squelch: listen.squelch,
                    squelch_threshold: self.defaults.squelch_threshold,
                    volume: self.defaults.volume,
                    muted: self.defaults.muted,
                },
            }],
            active_vfo: VfoId(0),
            frame_rate: self.defaults.frame_rate,
            fft_size: self.defaults.fft_size,
            recording: RecordingSetup {
                settings: self.defaults.recording,
                folder: self.defaults.recording_folder.clone(),
                active: self.running.as_ref().is_some_and(|r| r.recording.is_some()),
            },
        }));
    }
}

/// What the settings capture.
fn capture_of(listen: &ListenSettings) -> Capture {
    Capture {
        rate: listen.sample_rate,
        filter: listen.filter,
    }
}

/// How many new faults are logged as warnings before they count as a steady state.
const NEWS_WARNINGS: u32 = 5;
/// After that, one line each time the count passes a multiple of this.
const NEWS_EVERY: u64 = 50;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum News {
    Warn,
    Info,
}

/// Whether a count that has just risen from `before` to `now` is worth a log line.
fn news(reports: &mut u32, now: u64, before: u64) -> Option<News> {
    if *reports < NEWS_WARNINGS {
        *reports += 1;
        Some(News::Warn)
    } else if now / NEWS_EVERY > before / NEWS_EVERY {
        Some(News::Info)
    } else {
        None
    }
}

/// A gain to start from when automatic gain is switched off and none has been chosen.
fn middle(steps: &[Gain]) -> Option<Gain> {
    steps.get(steps.len() / 2).copied()
}

/// `from` moved by `by_hz`, if that is still a frequency.
fn stepped(from: Frequency, by_hz: i64) -> Option<Frequency> {
    from.hz()
        .checked_add_signed(by_hz)
        .and_then(Frequency::from_hz)
}

/// A radio error in plain words, with what to do about it.
fn device_message(error: &DeviceError) -> String {
    match error {
        DeviceError::NotFound { .. } => {
            "The radio is no longer there. Plug it in and look for radios again.".to_owned()
        },
        DeviceError::Busy { .. } => {
            "Another program is using the radio. Close it, then press Start again.".to_owned()
        },
        DeviceError::AccessDenied { .. } => {
            "No permission to use the radio. On Linux, install the RTL-SDR udev rules and plug \
             the radio in again."
                .to_owned()
        },
        DeviceError::Disconnected { .. } => {
            "The radio stopped responding. Check that it is still plugged in.".to_owned()
        },
        DeviceError::Open { .. }
        | DeviceError::Control { .. }
        | DeviceError::Unsupported(_)
        | DeviceError::Io(_) => format!("The radio reported a problem: {error}."),
    }
}

mod recording;
mod scanner;

#[cfg(test)]
mod tests;

#[cfg(test)]
mod flow_tests;
