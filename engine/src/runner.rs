//! Runs a radio through the whole receive chain: capture, front end, fan-out, demodulation.
//!
//! A [`Session`] opens the chain on a source, starts the capture thread and the demodulation
//! worker, and writes audio into a ring for the sound output to play. The interface will drive
//! the same thing later by sending `messages::Command`s.
//!
//! The runner does not touch the sound device: it is given the producer end of the audio ring
//! and the rate that ring is at, so it runs and is tested with no sound hardware.

use std::ops::ControlFlow;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::thread::JoinHandle;

use messages::{
    AgcSpeed, AmDetector, AudioCut, CaptureDelay, CarrierLock, ChannelWidth, DeEmphasis, DemodMode,
    DirectSampling, FftSize, FrameRate, Frequency, FrequencyCorrection, Gain, Hardware,
    NoiseBlanking, NoiseReduction, SampleRate, SpectrumFrame, Squelch, StereoMode, StereoThreshold,
    Tone, TunerBandwidth, ZeroTail,
};
use num_complex::Complex32;
use ringbuf::HeapProd;
use thiserror::Error;

use crate::delay::{self, Delay, DelayError, DelayInput};
use crate::demod::chain::check_offset;
use crate::demod::worker::{DemodSettings, DemodWorker, WorkerError, WorkerStats};
use crate::demod::{DemodError, ModelFolder, check_noise_method};
use crate::device::{BLOCK_SAMPLES, DeviceError, OpenRadio, Radio, StopHandle};
use crate::fanout::{Fanout, FanoutControl, FanoutError};
use crate::frontend::{FrontEnd, FrontEndControl};
use crate::spectrum::Window;
use crate::spectrum::worker::{
    SpectrumSettings, SpectrumStats, SpectrumWorker, SpectrumWorkerError,
};
use crate::tuning::Tuning;

/// The radio's centre sits this fraction of the sample rate away from the station, so the
/// station is clear of the spike many receivers make at their centre.
const OFFSET_FRACTION: u32 = 8;

/// How to make the spectrum, when one is wanted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SpectrumOptions {
    pub fft_size: usize,
    pub window: Window,
    pub frame_rate: FrameRate,
}

/// Where spectrum frames go: a short queue from which the oldest is thrown away to make room,
/// so what is in it is always recent. A queue can outlive a session, so that whoever reads it
/// need not be told when one starts.
#[derive(Debug, Clone)]
pub struct FrameQueue {
    sender: flume::Sender<SpectrumFrame>,
    frames: flume::Receiver<SpectrumFrame>,
    /// A second queue with the same frames, for the scanner. Each queue has its own reader, so
    /// neither takes frames from the other.
    scan_sender: flume::Sender<SpectrumFrame>,
    scan_frames: flume::Receiver<SpectrumFrame>,
}

impl FrameQueue {
    pub fn new() -> Self {
        let (sender, frames) = flume::bounded(2);
        let (scan_sender, scan_frames) = flume::bounded(2);
        Self {
            sender,
            frames,
            scan_sender,
            scan_frames,
        }
    }

    /// The end the scanner reads frames from.
    pub fn scan_frames(&self) -> flume::Receiver<SpectrumFrame> {
        self.scan_frames.clone()
    }

    /// The end to read frames from.
    pub fn frames(&self) -> flume::Receiver<SpectrumFrame> {
        self.frames.clone()
    }

    /// Add a frame. Returns whether there was room for it without losing one.
    fn push(&self, frame: SpectrumFrame) -> bool {
        // The scanner's copy; it too throws the oldest away. Nobody reading it costs only the
        // copy.
        if let Err(flume::TrySendError::Full(frame)) = self.scan_sender.try_send(frame.clone()) {
            let _ = self.scan_frames.try_recv();
            let _ = self.scan_sender.try_send(frame);
        }
        match self.sender.try_send(frame) {
            Ok(()) => true,
            // Full: throw the oldest away for the new one, and count that one as dropped.
            Err(flume::TrySendError::Full(frame)) => {
                let _ = self.frames.try_recv();
                let _ = self.sender.try_send(frame);
                false
            },
            Err(flume::TrySendError::Disconnected(_)) => false,
        }
    }
}

impl Default for FrameQueue {
    fn default() -> Self {
        Self::new()
    }
}

/// What to listen to.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ListenSettings {
    /// The station's frequency.
    pub frequency: Frequency,
    /// The radio's centre frequency, or `None` to place it by [`tuning`].
    pub center: Option<Frequency>,
    pub sample_rate: SampleRate,
    /// The tuner's filter, or `None` to follow the sample rate.
    pub filter: Option<TunerBandwidth>,
    /// How far behind the radio to run, or `None` for no delay.
    pub delay: Option<CaptureDelay>,
    pub mode: DemodMode,
    pub width: ChannelWidth,
    pub de_emphasis: DeEmphasis,
    /// Used while the mode is AM.
    pub am_detector: AmDetector,
    /// The tone control for the mode in use.
    pub tone: Tone,
    /// The audio cuts for the mode in use.
    pub cut: AudioCut,
    /// The noise reduction for the mode in use.
    pub noise_reduction: NoiseReduction,
    /// Used in every mode.
    pub noise_blanking: NoiseBlanking,
    /// Where the neural noise reduction's model is kept.
    pub models: ModelFolder,
    /// Used while the mode is wide FM.
    pub stereo: StereoMode,
    pub stereo_threshold: StereoThreshold,
    /// Used while the mode is wide FM.
    pub click_suppressor: bool,
    /// Used while the mode is SSB.
    pub agc_speed: AgcSpeed,
    /// The zero-tail squelch for the mode in use.
    pub zero_tail: ZeroTail,
    pub squelch: Option<Squelch>,
    /// Remove the receiver's DC spike before anything else sees the samples.
    pub dc_block: bool,
    /// A fixed tuner gain, or `None` for the tuner's own automatic gain.
    pub gain: Option<Gain>,
    /// The demodulator chip's own automatic gain, separate from the tuner's.
    pub rtl_agc: bool,
    /// The front-end settings that only some radios have.
    pub hardware: Hardware,
    /// The rate of the audio ring, which is the sound device's rate.
    pub output_rate_hz: u32,
    /// `None` costs nothing: no consumer and no thread.
    pub spectrum: Option<SpectrumOptions>,
}

#[derive(Debug, Error)]
pub enum RunnerError {
    #[error(transparent)]
    Device(#[from] DeviceError),
    #[error(transparent)]
    Demod(#[from] DemodError),
    #[error(transparent)]
    Worker(#[from] WorkerError),
    #[error(transparent)]
    Fanout(#[from] FanoutError),
    #[error(transparent)]
    Spectrum(#[from] SpectrumWorkerError),
    #[error(
        "{frequency_hz} Hz with the radio {offset_hz} Hz away from it is outside what it can tune"
    )]
    OutOfRange { frequency_hz: u64, offset_hz: i64 },
    #[error(transparent)]
    Delay(#[from] DelayError),
    #[error("could not start the capture thread")]
    Thread(#[source] std::io::Error),
    #[error("the capture thread panicked")]
    CapturePanicked,
}

/// What a session has counted so far.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Status {
    /// Radio samples the demodulator lost by falling behind, and any there was no room for in
    /// the delay. The spectrum's are separate.
    pub samples_lost: u64,
    /// Times the delay emptied and had to fill again.
    pub refills: u64,
    pub worker: WorkerStats,
    /// What the spectrum worker has done, if there is one.
    pub spectrum: Option<SpectrumStats>,
    /// Samples that have arrived from the radio since the start.
    pub captured: u64,
    /// The channel's power in dB below full scale, once measured.
    pub level_db: Option<f32>,
    /// With synchronous AM only.
    pub carrier: Option<CarrierLock>,
    /// How much stereo is decoded, 0 to 1; with wide FM only.
    pub stereo: Option<f32>,
    /// Whether the squelch is passing audio. Always true with the squelch off.
    pub squelch_open: bool,
    /// Whether the capture thread is still delivering samples.
    pub capture_running: bool,
}

/// The radio centre and the offset of the station from it, for a station and a sample rate.
///
/// # Errors
///
/// Returns [`RunnerError::OutOfRange`] if the centre would be at or below zero hertz.
pub fn tuning(
    frequency: Frequency,
    sample_rate: SampleRate,
) -> Result<(Frequency, i64), RunnerError> {
    // A wide channel at a very low rate has little room to be moved aside.
    let room = u64::from(sample_rate.hz() * 2 / 5).saturating_sub(100_000);
    let offset = u64::from(sample_rate.hz() / OFFSET_FRACTION).min(room);
    let offset_hz = offset.cast_signed();
    let out_of_range = || RunnerError::OutOfRange {
        frequency_hz: frequency.hz(),
        offset_hz,
    };
    let center = frequency
        .hz()
        .checked_sub(offset_hz.unsigned_abs())
        .and_then(Frequency::from_hz)
        .ok_or_else(out_of_range)?;
    Ok((center, offset_hz))
}

/// Treat a source's "not supported" as success, because not every source has every control.
fn allow_unsupported(result: Result<(), DeviceError>) -> Result<(), DeviceError> {
    match result {
        Err(DeviceError::Unsupported(what)) => {
            tracing::debug!(event = "radio_control_unsupported", what, "skipped");
            Ok(())
        },
        other => other,
    }
}

/// Write the front-end settings, skipping what the radio does not have. Offset tuning that is off
/// is the radio's state already, so only a request to turn it on is sent. The bias tee is always
/// written: it keeps its state after the radio is closed, so "off" must be sent too.
fn apply_hardware(radio: &mut dyn Radio, hardware: Hardware) -> Result<(), DeviceError> {
    allow_unsupported(radio.set_frequency_correction(hardware.correction))?;
    allow_unsupported(radio.set_direct_sampling(hardware.direct_sampling))?;
    if hardware.offset_tuning {
        allow_unsupported(radio.set_offset_tuning(true))?;
    }
    if hardware.bias_tee {
        allow_unsupported(radio.set_bias_tee(true))?;
    } else if let Err(error) = allow_unsupported(radio.set_bias_tee(false)) {
        // Failing to switch it off must not stop a receiver that never used it.
        tracing::warn!(event = "bias_tee_off_failed", %error, "could not switch the bias tee off");
    }
    Ok(())
}

/// A fixed tuner gain, or `None` for the tuner's own automatic gain. A source with no gain
/// control (a recording, a synthetic station) is not an error.
fn apply_gain(radio: &mut dyn Radio, gain: Option<Gain>) -> Result<(), DeviceError> {
    match gain {
        // The step first: leaving automatic gain then goes straight to it.
        Some(gain) => {
            allow_unsupported(radio.set_gain(gain))?;
            allow_unsupported(radio.set_tuner_agc(false))
        },
        None => allow_unsupported(radio.set_tuner_agc(true)),
    }
}

/// A running receive chain.
#[derive(Debug)]
pub struct Session {
    settings: ListenSettings,
    radio: Box<dyn Radio>,
    stop: StopHandle,
    capture: Option<JoinHandle<Result<(), DeviceError>>>,
    capture_running: Arc<AtomicBool>,
    captured: Arc<AtomicU64>,
    /// Taken when the session stops.
    worker: Option<DemodWorker>,
    delay: Option<Delay>,
    front: FrontEndControl,
    /// Kept alive with the session: it is how consumers are added and removed.
    _fanout: FanoutControl,
    spectrum: Option<(SpectrumWorker, flume::Receiver<SpectrumFrame>)>,
}

impl Session {
    /// Set up the radio and start the capture thread and the demodulation worker.
    ///
    /// Audio goes to `audio`, at `settings.output_rate_hz`.
    ///
    /// # Errors
    ///
    /// Returns a [`RunnerError`] if the radio rejects a setting, the demodulator cannot be built
    /// for these settings, or a thread cannot start.
    pub fn start(
        open: OpenRadio,
        settings: ListenSettings,
        audio: HeapProd<f32>,
    ) -> Result<Self, RunnerError> {
        Self::start_with_frames(open, settings, audio, None)
    }

    /// As [`Session::start`], with the spectrum frames going to `queue` if one is given.
    ///
    /// # Errors
    ///
    /// As [`Session::start`].
    pub fn start_with_frames(
        open: OpenRadio,
        settings: ListenSettings,
        audio: HeapProd<f32>,
        queue: Option<FrameQueue>,
    ) -> Result<Self, RunnerError> {
        let OpenRadio {
            mut radio,
            mut stream,
        } = open;
        let (center, offset_hz) = match settings.center {
            Some(center) => (
                center,
                Tuning {
                    center,
                    station: settings.frequency,
                }
                .offset_hz(),
            ),
            None => tuning(settings.frequency, settings.sample_rate)?,
        };
        radio.set_sample_rate(settings.sample_rate)?;
        // Before the centre: each of these changes how the centre is tuned.
        apply_hardware(radio.as_mut(), settings.hardware)?;
        radio.set_center_frequency(center)?;
        // After the centre: the library retunes when the filter changes. A new radio follows the
        // rate already.
        if settings.filter.is_some() {
            allow_unsupported(radio.set_tuner_bandwidth(settings.filter))?;
        }
        apply_gain(radio.as_mut(), settings.gain)?;
        allow_unsupported(radio.set_rtl_agc(settings.rtl_agc))?;

        let (fanout, fanout_control) = Fanout::create();
        let consumer = fanout_control.add_consumer()?;
        let worker = DemodWorker::spawn(
            consumer,
            DemodSettings {
                sample_rate: settings.sample_rate,
                mode: settings.mode,
                width: settings.width,
                de_emphasis: settings.de_emphasis,
                am_detector: settings.am_detector,
                tone: settings.tone,
                cut: settings.cut,
                noise_reduction: settings.noise_reduction,
                noise_blanking: settings.noise_blanking,
                models: settings.models,
                stereo: settings.stereo,
                stereo_threshold: settings.stereo_threshold,
                click_suppressor: settings.click_suppressor,
                agc_speed: settings.agc_speed,
                zero_tail: settings.zero_tail,
                squelch: settings.squelch,
                output_rate_hz: settings.output_rate_hz,
                offset_hz,
            },
            audio,
        )?;

        let spectrum = settings
            .spectrum
            .map(|options| {
                start_spectrum(
                    &fanout_control,
                    options,
                    settings.sample_rate,
                    center,
                    queue.unwrap_or_default(),
                )
            })
            .transpose()?;

        let (mut front, front_control) = FrontEnd::new(settings.sample_rate, settings.dc_block);
        let stop = stream.stop_handle();
        let capture_running = Arc::new(AtomicBool::new(true));
        let running = Arc::clone(&capture_running);
        let captured = Arc::new(AtomicU64::new(0));
        let count = Arc::clone(&captured);
        // With a delay, its thread takes the fan-out over and the capture thread fills it.
        let (mut out, delay) = match settings.delay {
            Some(wanted) => {
                let (input, delay) = delay::start(fanout, settings.sample_rate, wanted)?;
                (Onward::Delayed(input), Some(delay))
            },
            None => (Onward::Direct(fanout), None),
        };
        let capture = std::thread::Builder::new()
            .name("capture".into())
            .spawn({
                let span = tracing::Span::current();
                move || {
                    let _entered = span.enter();
                    let mut block: Vec<Complex32> = Vec::with_capacity(BLOCK_SAMPLES);
                    let result = stream.run(&mut |samples| {
                        count.fetch_add(samples.len() as u64, Ordering::Relaxed);
                        // The front end corrects in place, so work on a copy of the block.
                        block.clear();
                        block.extend_from_slice(samples);
                        front.process(&mut block);
                        match &mut out {
                            Onward::Direct(fanout) => fanout.copy_block(&block),
                            Onward::Delayed(input) => input.push(&block),
                        }
                        ControlFlow::Continue(())
                    });
                    running.store(false, Ordering::Relaxed);
                    result
                }
            })
            .map_err(RunnerError::Thread)?;
        tracing::info!(
            event = "listening",
            frequency_hz = settings.frequency.hz(),
            center_hz = center.hz(),
            offset_hz,
            sample_rate_hz = settings.sample_rate.hz(),
            output_rate_hz = settings.output_rate_hz,
            delay_ms = settings.delay.map_or(0, CaptureDelay::ms),
            "receive chain started",
        );
        Ok(Self {
            settings: ListenSettings {
                center: Some(center),
                ..settings
            },
            radio,
            stop,
            capture: Some(capture),
            capture_running,
            captured,
            worker: Some(worker),
            front: front_control,
            delay,
            _fanout: fanout_control,
            spectrum,
        })
    }

    pub fn settings(&self) -> ListenSettings {
        self.settings
    }

    pub fn status(&self) -> Status {
        let worker = self.worker.as_ref();
        let stats = worker.map(DemodWorker::stats).unwrap_or_default();
        Status {
            samples_lost: stats.samples_lost + self.delay.as_ref().map_or(0, Delay::samples_lost),
            refills: self.delay.as_ref().map_or(0, Delay::refills),
            worker: stats,
            spectrum: self.spectrum.as_ref().map(|(worker, _)| worker.stats()),
            level_db: worker.and_then(DemodWorker::channel_level_db),
            carrier: worker.and_then(DemodWorker::carrier_lock),
            stereo: worker.and_then(DemodWorker::stereo_blend),
            squelch_open: worker.is_some_and(DemodWorker::squelch_open),
            capture_running: self.capture_running.load(Ordering::Relaxed),
            captured: self.captured.load(Ordering::Relaxed),
        }
    }

    /// The newest spectrum frame since the last call, if there is one. Older ones are skipped.
    pub fn latest_spectrum(&self) -> Option<SpectrumFrame> {
        let (_, frames) = self.spectrum.as_ref()?;
        frames.try_iter().last()
    }

    /// Move the radio's centre and the station while receiving.
    ///
    /// Samples already on their way when the centre moves give a very short glitch.
    ///
    /// # Errors
    ///
    /// Returns a [`RunnerError`] if the channel would not be inside the captured band, or the
    /// radio will not tune to `center`. Nothing is changed in either case.
    pub fn retune(&mut self, center: Frequency, station: Frequency) -> Result<(), RunnerError> {
        let offset_hz = Tuning { center, station }.offset_hz();
        check_offset(
            offset_hz,
            self.settings.sample_rate.hz(),
            self.settings.width.hz(),
        )?;
        if self.settings.center != Some(center) {
            self.radio.set_center_frequency(center)?;
            // What waits in the delay was heard at the old centre.
            if let Some(delay) = &self.delay {
                delay.flush();
            }
            if let Some((spectrum, _)) = &mut self.spectrum {
                spectrum.set_center(center);
            }
        }
        if let Some(worker) = &mut self.worker {
            worker.set_offset(offset_hz)?;
        }
        self.settings.center = Some(center);
        self.settings.frequency = station;
        Ok(())
    }

    /// Change the mode and channel width, moving the radio's centre to `center` if it differs.
    /// The audio has a short gap while the new filters fill.
    ///
    /// # Errors
    ///
    /// Returns a [`RunnerError`] if the channel would not be inside the captured band, the
    /// demodulator cannot be built for it, or the radio will not tune to `center`. Nothing is
    /// changed in any of these cases.
    pub fn set_channel(
        &mut self,
        mode: DemodMode,
        width: ChannelWidth,
        center: Frequency,
    ) -> Result<(), RunnerError> {
        let offset_hz = Tuning {
            center,
            station: self.settings.frequency,
        }
        .offset_hz();
        let old_center = self.settings.center;
        let moved = old_center != Some(center);
        if moved {
            self.radio.set_center_frequency(center)?;
        }
        if let Some(worker) = &mut self.worker
            && let Err(error) = worker.reconfigure(DemodSettings {
                mode,
                width,
                offset_hz,
                ..worker.settings()
            })
        {
            if moved && let Some(old) = old_center {
                self.radio.set_center_frequency(old)?;
            }
            return Err(error.into());
        }
        if moved && let Some(delay) = &self.delay {
            delay.flush();
        }
        if moved && let Some((spectrum, _)) = &mut self.spectrum {
            spectrum.set_center(center);
        }
        self.settings.mode = mode;
        self.settings.width = width;
        self.settings.center = Some(center);
        Ok(())
    }

    /// Change the audio cuts while receiving.
    pub fn set_cut(&mut self, cut: AudioCut) {
        if let Some(worker) = &mut self.worker {
            worker.set_cut(cut);
        }
        self.settings.cut = cut;
    }

    /// Change the noise reduction while receiving. Switching it on or off leaves a short gap.
    ///
    /// # Errors
    ///
    /// Returns an error if the new chain cannot be built.
    pub fn set_noise_reduction(
        &mut self,
        noise_reduction: NoiseReduction,
    ) -> Result<(), RunnerError> {
        // Receiving, the worker builds it; if not, only ask whether it could be built, so that a
        // method that could not be is never kept for the next start.
        // Wide FM has no noise reduction to build, but a method that could not be built there
        // would fail the switch to another mode later, so it is asked about all the same.
        match &mut self.worker {
            Some(worker) if self.settings.mode != DemodMode::FmWide => {
                worker.set_noise_reduction(noise_reduction)?;
            },
            _ => {
                check_noise_method(noise_reduction.method(), self.settings.models)?;
                if let Some(worker) = &mut self.worker {
                    worker.set_noise_reduction(noise_reduction)?;
                }
            },
        }
        self.settings.noise_reduction = noise_reduction;
        Ok(())
    }

    /// Change the noise blanker while receiving, without a gap.
    pub fn set_noise_blanking(&mut self, noise_blanking: NoiseBlanking) {
        if let Some(worker) = &mut self.worker {
            worker.set_noise_blanking(noise_blanking);
        }
        self.settings.noise_blanking = noise_blanking;
    }

    /// Change the tone control while receiving.
    pub fn set_tone(&mut self, tone: Tone) {
        if let Some(worker) = &mut self.worker {
            worker.set_tone(tone);
        }
        self.settings.tone = tone;
    }

    /// Change how fast SSB's automatic gain recovers. The audio has a short gap.
    ///
    /// # Errors
    ///
    /// Returns a [`RunnerError`] if the demodulator cannot be rebuilt.
    pub fn set_agc_speed(&mut self, speed: AgcSpeed) -> Result<(), RunnerError> {
        if let Some(worker) = &mut self.worker {
            worker.reconfigure(DemodSettings {
                agc_speed: speed,
                ..worker.settings()
            })?;
        }
        self.settings.agc_speed = speed;
        Ok(())
    }

    /// Change how AM is detected. The audio has a short gap.
    ///
    /// # Errors
    ///
    /// Returns a [`RunnerError`] if the demodulator cannot be rebuilt.
    pub fn set_am_detector(&mut self, detector: AmDetector) -> Result<(), RunnerError> {
        if let Some(worker) = &mut self.worker {
            worker.reconfigure(DemodSettings {
                am_detector: detector,
                ..worker.settings()
            })?;
        }
        self.settings.am_detector = detector;
        Ok(())
    }

    /// Choose how wide FM's stereo is decoded. The audio has a short gap.
    ///
    /// # Errors
    ///
    /// Returns a [`RunnerError`] if the demodulator cannot be rebuilt.
    pub fn set_stereo(&mut self, stereo: StereoMode) -> Result<(), RunnerError> {
        if let Some(worker) = &mut self.worker
            && worker.settings().stereo != stereo
        {
            worker.reconfigure(DemodSettings {
                stereo,
                ..worker.settings()
            })?;
        }
        self.settings.stereo = stereo;
        Ok(())
    }

    /// Turn wide FM's click suppressor on or off, while receiving.
    pub fn set_click_suppressor(&mut self, on: bool) {
        if let Some(worker) = &mut self.worker {
            worker.set_click_suppressor(on);
        }
        self.settings.click_suppressor = on;
    }

    /// Move the point where automatic stereo is complete, while receiving.
    pub fn set_stereo_threshold(&mut self, threshold: StereoThreshold) {
        if let Some(worker) = &mut self.worker {
            worker.set_stereo_threshold(threshold);
        }
        self.settings.stereo_threshold = threshold;
    }

    /// Change the tuner gain while receiving: a fixed gain, or `None` for automatic.
    ///
    /// # Errors
    ///
    /// Returns a [`RunnerError`] if the radio rejects it.
    pub fn set_gain(&mut self, gain: Option<Gain>) -> Result<(), RunnerError> {
        match (self.settings.gain, gain) {
            (old, new) if old == new => {},
            // Already manual: only the new step is written. Switching the automatic gain off
            // again would put the old step back for a moment.
            (Some(_), Some(new)) => allow_unsupported(self.radio.set_gain(new))?,
            _ => apply_gain(self.radio.as_mut(), gain)?,
        }
        self.settings.gain = gain;
        Ok(())
    }

    /// Switch the demodulator chip's automatic gain while receiving.
    ///
    /// # Errors
    ///
    /// Returns a [`RunnerError`] if the radio rejects it.
    pub fn set_rtl_agc(&mut self, on: bool) -> Result<(), RunnerError> {
        allow_unsupported(self.radio.set_rtl_agc(on))?;
        self.settings.rtl_agc = on;
        Ok(())
    }

    /// Correct the radio's crystal error while receiving. The centre is tuned again, so the
    /// correction is used at once.
    ///
    /// # Errors
    ///
    /// Returns a [`RunnerError`] if the radio rejects it.
    pub fn set_frequency_correction(
        &mut self,
        correction: FrequencyCorrection,
    ) -> Result<(), RunnerError> {
        allow_unsupported(self.radio.set_frequency_correction(correction))?;
        self.settings.hardware.correction = correction;
        self.tune_again()
    }

    /// Read the converter directly, or use the tuner, while receiving.
    ///
    /// # Errors
    ///
    /// Returns a [`RunnerError`] if the radio rejects it.
    pub fn set_direct_sampling(&mut self, mode: DirectSampling) -> Result<(), RunnerError> {
        allow_unsupported(self.radio.set_direct_sampling(mode))?;
        self.settings.hardware.direct_sampling = mode;
        self.tune_again()
    }

    /// Move the tuner's oscillator off the centre, while receiving.
    ///
    /// # Errors
    ///
    /// Returns a [`RunnerError`] if the tuner cannot do it.
    pub fn set_offset_tuning(&mut self, on: bool) -> Result<(), RunnerError> {
        self.radio.set_offset_tuning(on)?;
        self.settings.hardware.offset_tuning = on;
        self.tune_again()
    }

    /// Power the antenna through its cable, while receiving.
    ///
    /// # Errors
    ///
    /// Returns a [`RunnerError`] if the radio rejects it.
    pub fn set_bias_tee(&mut self, on: bool) -> Result<(), RunnerError> {
        self.radio.set_bias_tee(on)?;
        self.settings.hardware.bias_tee = on;
        Ok(())
    }

    /// Tune to the centre it already has: the library applies these settings when it tunes.
    fn tune_again(&mut self) -> Result<(), RunnerError> {
        if let Some(center) = self.settings.center {
            self.radio.set_center_frequency(center)?;
            if let Some(delay) = &self.delay {
                delay.flush();
            }
        }
        Ok(())
    }

    /// The radio's manual gain steps, lowest first. Empty if its gain cannot be changed.
    pub fn gain_steps(&self) -> &[Gain] {
        self.radio.gains()
    }

    pub fn set_squelch(&mut self, squelch: Option<Squelch>) {
        self.settings.squelch = squelch;
        if let Some(worker) = &mut self.worker {
            worker.set_squelch(squelch);
        }
    }

    /// Change the zero-tail squelch. A change rebuilds the demodulator, with a gap.
    ///
    /// # Errors
    ///
    /// Returns a [`RunnerError`] if the demodulator cannot be rebuilt.
    pub fn set_zero_tail(&mut self, zero_tail: ZeroTail) -> Result<(), RunnerError> {
        if let Some(worker) = &mut self.worker
            && worker.settings().zero_tail != zero_tail
        {
            worker.reconfigure(DemodSettings {
                zero_tail,
                ..worker.settings()
            })?;
        }
        self.settings.zero_tail = zero_tail;
        Ok(())
    }

    pub fn set_de_emphasis(&mut self, de_emphasis: DeEmphasis) {
        self.settings.de_emphasis = de_emphasis;
        if let Some(worker) = &mut self.worker {
            worker.set_de_emphasis(de_emphasis);
        }
    }

    /// Change how often spectrum frames are made. Nothing to do without a spectrum.
    pub fn set_frame_rate(&mut self, frame_rate: FrameRate) {
        if let Some(options) = &mut self.settings.spectrum {
            options.frame_rate = frame_rate;
        }
        if let Some((worker, _)) = &mut self.spectrum {
            worker.set_frame_rate(frame_rate);
        }
    }

    /// Change how many bins the spectrum has. Nothing to do without a spectrum.
    pub fn set_fft_size(&mut self, fft_size: FftSize) {
        let bins = fft_size.bins() as usize;
        if let Some(options) = &mut self.settings.spectrum {
            options.fft_size = bins;
        }
        if let Some((worker, _)) = &mut self.spectrum {
            worker.set_fft_size(bins);
        }
    }

    /// Set the tuner's filter while receiving.
    ///
    /// # Errors
    ///
    /// Returns the radio's error; the filter is then as it was.
    pub fn set_filter(&mut self, filter: Option<TunerBandwidth>) -> Result<(), RunnerError> {
        allow_unsupported(self.radio.set_tuner_bandwidth(filter))?;
        self.settings.filter = filter;
        Ok(())
    }

    /// The widths the tuner's filter can be set to; empty if it cannot be.
    pub fn filter_widths(&self) -> &[TunerBandwidth] {
        self.radio.filter_widths()
    }

    /// Start copying the audio to a recording, or with `None` stop.
    pub fn set_tap(&mut self, tap: Option<crate::recorder::Tap>) {
        if let Some(worker) = &mut self.worker {
            worker.set_tap(tap);
        }
    }

    /// The rate of the audio the receiver makes, which is what a recording starts from.
    pub fn output_rate_hz(&self) -> u32 {
        self.settings.output_rate_hz
    }

    pub fn set_dc_block(&mut self, on: bool) {
        self.settings.dc_block = on;
        self.front.set_dc_block(on);
    }

    /// Stop everything and wait for the threads. Returns the final counts.
    ///
    /// # Errors
    ///
    /// Returns the error that ended the capture thread, if it ended with one.
    pub fn stop(mut self) -> Result<Status, RunnerError> {
        self.stop.stop();
        let result = match self.capture.take() {
            Some(thread) => thread.join().map_err(|_| RunnerError::CapturePanicked)?,
            None => Ok(()),
        };
        let delayed_lost = self.delay.as_ref().map_or(0, Delay::samples_lost);
        let refills = self.delay.as_ref().map_or(0, Delay::refills);
        self.delay = None;
        let level_db = self.worker.as_ref().and_then(DemodWorker::channel_level_db);
        let worker = self
            .worker
            .take()
            .map(DemodWorker::stop)
            .unwrap_or_default();
        let spectrum = self.spectrum.take().map(|(worker, _)| worker.stop());
        tracing::info!(
            event = "listening_stopped",
            samples_lost = worker.samples_lost + delayed_lost,
            delay_refills = refills,
            spectrum_samples_lost = spectrum.map_or(0, |s| s.samples_lost),
            audio_out = worker.audio_out,
            audio_dropped = worker.audio_dropped,
            "receive chain stopped",
        );
        result?;
        Ok(Status {
            samples_lost: worker.samples_lost + delayed_lost,
            refills,
            worker,
            spectrum,
            level_db,
            carrier: None,
            stereo: None,
            squelch_open: false,
            captured: self.captured.load(Ordering::Relaxed),
            capture_running: false,
        })
    }
}

/// Where the capture thread puts its blocks.
enum Onward {
    Direct(Fanout),
    Delayed(DelayInput),
}

/// Add the spectrum's consumer and start its worker.
fn start_spectrum(
    fanout: &FanoutControl,
    options: SpectrumOptions,
    sample_rate: SampleRate,
    center: Frequency,
    queue: FrameQueue,
) -> Result<(SpectrumWorker, flume::Receiver<SpectrumFrame>), RunnerError> {
    let frames = queue.frames();
    let worker = SpectrumWorker::spawn(
        fanout.add_consumer()?,
        SpectrumSettings {
            fft_size: options.fft_size,
            window: options.window,
            sample_rate,
            frame_rate: options.frame_rate,
            center,
        },
        move |frame| queue.push(frame),
    )?;
    Ok((worker, frames))
}

impl Drop for Session {
    /// A session dropped without [`Session::stop`] still ends its capture thread.
    fn drop(&mut self) {
        self.stop.stop();
        if let Some(thread) = self.capture.take() {
            // Its error, if any, has nowhere to go: `stop` is the way to see it.
            let _ = thread.join();
        }
    }
}

#[cfg(test)]
mod tests;
