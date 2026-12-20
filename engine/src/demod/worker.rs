//! The demodulation worker: a thread that turns one fan-out consumer into audio.
//!
//! It reads blocks from its consumer, runs them through an [`Demodulator`] and writes the audio
//! into a ring that the audio output reads. It never blocks on that ring: if the audio side has
//! fallen behind, the audio that does not fit is dropped and counted. See
//! `docs/DSP_ARCH_DECISIONS.md`, "Threading".

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::thread::JoinHandle;
use std::time::Duration;

use messages::{
    AgcSpeed, AmDetector, AudioCut, CarrierLock, ChannelWidth, DeEmphasis, DemodMode,
    NoiseBlanking, NoiseReduction, SampleRate, Squelch, StereoMode, StereoThreshold, Tone,
    ZeroTail,
};
use num_complex::Complex32;
use ringbuf::traits::{Observer as _, Producer as _, Split};
use ringbuf::{CreateError, HeapCons, HeapProd, HeapRb};
use thiserror::Error;

use super::chain::{Demodulator, check_offset};
use super::{DemodError, ModelFolder};
use crate::device::BLOCK_SAMPLES;
use crate::fanout::Consumer;
use crate::recorder::Tap;

/// Samples in the audio ring: half a second at 48 kHz.
pub const AUDIO_RING_SAMPLES: usize = 24_000;

/// How long the worker sleeps when its consumer has nothing for it.
const IDLE: Duration = Duration::from_millis(1);

/// Blocks of dropped audio in a row before a persistent stall is reported again.
const DROP_REPORT_BLOCKS: u64 = 64;

/// What the worker listens to.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DemodSettings {
    pub sample_rate: SampleRate,
    pub mode: DemodMode,
    pub width: ChannelWidth,
    pub de_emphasis: DeEmphasis,
    /// Used while the mode is AM.
    pub am_detector: AmDetector,
    pub tone: Tone,
    pub cut: AudioCut,
    /// Used in every mode but wide FM.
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
    pub zero_tail: ZeroTail,
    /// `None` is off.
    pub squelch: Option<Squelch>,
    /// The rate of the audio ring: the sound device's rate.
    pub output_rate_hz: u32,
    /// How far the channel sits above the radio's centre frequency, in hertz.
    pub offset_hz: i64,
}

impl DemodSettings {
    fn build(self) -> Result<Demodulator, DemodError> {
        let mut demod = Demodulator::with_output_rate(
            self.sample_rate,
            self.mode,
            self.width,
            self.de_emphasis,
            self.offset_hz,
            self.output_rate_hz,
        )?;
        demod.set_am_detector(self.am_detector);
        demod.set_agc_speed(self.agc_speed);
        demod.set_tone(self.tone);
        demod.set_cut(self.cut);
        demod.set_model_folder(self.models);
        demod.set_noise_reduction(self.noise_reduction)?;
        demod.set_noise_blanking(self.noise_blanking);
        demod.set_stereo(self.stereo, self.stereo_threshold);
        demod.set_click_suppressor(self.click_suppressor);
        demod.set_zero_tail(self.zero_tail);
        demod.set_squelch(self.squelch);
        Ok(demod)
    }
}

/// Why the worker could not be started.
#[derive(Debug, Error)]
pub enum WorkerError {
    #[error(transparent)]
    Demod(#[from] DemodError),
    #[error("could not allocate an audio ring of {capacity} samples")]
    Allocation {
        capacity: usize,
        #[source]
        source: CreateError,
    },
    #[error("could not start the demodulation thread")]
    Thread(#[source] std::io::Error),
}

/// What the worker has done so far.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct WorkerStats {
    /// Samples read from the consumer's ring.
    pub samples_in: u64,
    /// Audio samples produced.
    pub audio_out: u64,
    /// Audio samples that did not fit in the audio ring and were dropped.
    pub audio_dropped: u64,
    /// Radio samples the fan-out dropped because this worker fell behind.
    pub samples_lost: u64,
}

#[derive(Debug, Default)]
struct SharedStats {
    samples_in: AtomicU64,
    audio_out: AtomicU64,
    audio_dropped: AtomicU64,
    samples_lost: AtomicU64,
    /// The channel level as `f32` bits; NaN until the first block.
    level_bits: AtomicU32,
    squelch_closed: AtomicBool,
    /// The synchronous detector's carrier offset as `f32` bits, or NaN without one.
    carrier_bits: AtomicU32,
    carrier_locked: AtomicBool,
    /// How much stereo is decoded, as `f32` bits, or NaN outside wide FM.
    stereo_bits: AtomicU32,
}

/// A change for the worker to apply between blocks.
enum Control {
    Offset(i64),
    DeEmphasis(DeEmphasis),
    Tone(Tone),
    Cut(AudioCut),
    /// Only the amount: switching it on or off takes a new chain.
    NoiseReduction(NoiseReduction),
    NoiseBlanking(NoiseBlanking),
    StereoThreshold(StereoThreshold),
    ClickSuppressor(bool),
    /// Start or stop copying the audio to a recording.
    Tap(Option<Tap>),
    Squelch(Option<Squelch>),
    /// A demodulator built elsewhere, so the worker thread never plans filters.
    Replace(Box<Demodulator>),
}

/// The audio ring: the producer end goes to the worker and the consumer end to the audio output.
/// It holds frames of two samples, left then right, so `capacity` is twice the frames it holds.
///
/// # Errors
///
/// Returns [`WorkerError::Allocation`] if the ring cannot be allocated.
pub fn audio_ring(capacity: usize) -> Result<(HeapProd<f32>, HeapCons<f32>), WorkerError> {
    let ring = HeapRb::<f32>::try_new(capacity)
        .map_err(|source| WorkerError::Allocation { capacity, source })?;
    Ok(Arc::new(ring).split())
}

/// A running demodulation thread.
#[derive(Debug)]
pub struct DemodWorker {
    settings: DemodSettings,
    control: flume::Sender<Control>,
    stop: Arc<AtomicBool>,
    stats: Arc<SharedStats>,
    thread: Option<JoinHandle<()>>,
}

impl DemodWorker {
    /// Start a worker reading `consumer` and writing audio to `audio`.
    ///
    /// The demodulator is built here, so an unusable setting is an error now, not a failure on
    /// the new thread.
    pub fn spawn(
        consumer: Consumer,
        settings: DemodSettings,
        audio: HeapProd<f32>,
    ) -> Result<Self, WorkerError> {
        let demod = settings.build()?;
        let (control, commands) = flume::unbounded();
        let stop = Arc::new(AtomicBool::new(false));
        let stats = Arc::new(SharedStats {
            level_bits: AtomicU32::new(f32::NAN.to_bits()),
            carrier_bits: AtomicU32::new(f32::NAN.to_bits()),
            stereo_bits: AtomicU32::new(f32::NAN.to_bits()),
            ..SharedStats::default()
        });
        let thread = std::thread::Builder::new()
            .name("demod".into())
            .spawn({
                let stop = Arc::clone(&stop);
                let stats = Arc::clone(&stats);
                let span = tracing::Span::current();
                move || {
                    let _entered = span.enter();
                    run(consumer, demod, audio, &commands, &stop, &stats);
                }
            })
            .map_err(WorkerError::Thread)?;
        Ok(Self {
            settings,
            control,
            stop,
            stats,
            thread: Some(thread),
        })
    }

    pub fn settings(&self) -> DemodSettings {
        self.settings
    }

    /// Move to another channel in the same capture, without a gap.
    pub fn set_offset(&mut self, offset_hz: i64) -> Result<(), DemodError> {
        check_offset(
            offset_hz,
            self.settings.sample_rate.hz(),
            self.settings.width.hz(),
        )?;
        self.settings.offset_hz = offset_hz;
        self.send(Control::Offset(offset_hz));
        Ok(())
    }

    /// Change the de-emphasis, without a gap.
    pub fn set_de_emphasis(&mut self, de_emphasis: DeEmphasis) {
        self.settings.de_emphasis = de_emphasis;
        self.send(Control::DeEmphasis(de_emphasis));
    }

    /// Start copying the audio to a recording, or with `None` stop. Without a gap.
    pub fn set_tap(&mut self, tap: Option<Tap>) {
        self.send(Control::Tap(tap));
    }

    /// Turn the click suppressor on or off, without a gap.
    pub fn set_click_suppressor(&mut self, on: bool) {
        self.settings.click_suppressor = on;
        self.send(Control::ClickSuppressor(on));
    }

    /// Move the point where automatic stereo is complete, without a gap.
    pub fn set_stereo_threshold(&mut self, threshold: StereoThreshold) {
        self.settings.stereo_threshold = threshold;
        self.send(Control::StereoThreshold(threshold));
    }

    /// How much stereo is being decoded: 0 is mono and 1 full stereo. `None` outside wide FM.
    pub fn stereo_blend(&self) -> Option<f32> {
        let blend = f32::from_bits(self.stats.stereo_bits.load(Ordering::Relaxed));
        (!blend.is_nan()).then_some(blend)
    }

    /// Change the audio cuts, without a gap.
    pub fn set_cut(&mut self, cut: AudioCut) {
        self.settings.cut = cut;
        self.send(Control::Cut(cut));
    }

    /// Change the noise reduction: the amount without a gap, on or off or the method with a
    /// new chain.
    pub fn set_noise_reduction(
        &mut self,
        noise_reduction: NoiseReduction,
    ) -> Result<(), DemodError> {
        let before = self.settings.noise_reduction;
        if noise_reduction.on != before.on || noise_reduction.method() != before.method() {
            return self.reconfigure(DemodSettings {
                noise_reduction,
                ..self.settings
            });
        }
        self.settings.noise_reduction = noise_reduction;
        self.send(Control::NoiseReduction(noise_reduction));
        Ok(())
    }

    /// Change the noise blanker, on or off or how loud a spike must be, without a gap.
    pub fn set_noise_blanking(&mut self, noise_blanking: NoiseBlanking) {
        self.settings.noise_blanking = noise_blanking;
        self.send(Control::NoiseBlanking(noise_blanking));
    }

    /// Change the tone control, without a gap.
    pub fn set_tone(&mut self, tone: Tone) {
        self.settings.tone = tone;
        self.send(Control::Tone(tone));
    }

    /// Change the squelch, without a gap.
    pub fn set_squelch(&mut self, squelch: Option<Squelch>) {
        self.settings.squelch = squelch;
        self.send(Control::Squelch(squelch));
    }

    /// Change anything, by building a new chain. The audio has a short gap while the new
    /// filters fill.
    pub fn reconfigure(&mut self, settings: DemodSettings) -> Result<(), DemodError> {
        let demod = settings.build()?;
        self.settings = settings;
        self.send(Control::Replace(Box::new(demod)));
        Ok(())
    }

    pub fn stats(&self) -> WorkerStats {
        WorkerStats {
            samples_in: self.stats.samples_in.load(Ordering::Relaxed),
            audio_out: self.stats.audio_out.load(Ordering::Relaxed),
            audio_dropped: self.stats.audio_dropped.load(Ordering::Relaxed),
            samples_lost: self.stats.samples_lost.load(Ordering::Relaxed),
        }
    }

    /// The channel's level in dB below full scale, once there has been a block to measure.
    pub fn channel_level_db(&self) -> Option<f32> {
        let level = f32::from_bits(self.stats.level_bits.load(Ordering::Relaxed));
        (!level.is_nan()).then_some(level)
    }

    /// How the synchronous AM detector is getting on, if one is running.
    pub fn carrier_lock(&self) -> Option<CarrierLock> {
        let offset_hz = f32::from_bits(self.stats.carrier_bits.load(Ordering::Relaxed));
        (!offset_hz.is_nan()).then(|| CarrierLock {
            locked: self.stats.carrier_locked.load(Ordering::Relaxed),
            offset_hz,
        })
    }

    /// Whether the squelch is passing audio.
    pub fn squelch_open(&self) -> bool {
        !self.stats.squelch_closed.load(Ordering::Relaxed)
    }

    /// Stop the thread and wait for it. Returns what it did.
    pub fn stop(mut self) -> WorkerStats {
        self.shut_down();
        self.stats()
    }

    fn send(&self, control: Control) {
        // The thread only stops after `stop`, which consumes the worker, so a closed channel
        // here would mean the thread died. Its panic is reported when the worker is stopped.
        if self.control.send(control).is_err() {
            tracing::error!(
                event = "demod_worker_gone",
                "the demodulation thread has stopped"
            );
        }
    }

    fn shut_down(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take()
            && thread.join().is_err()
        {
            tracing::error!(
                event = "demod_worker_panicked",
                "the demodulation thread panicked"
            );
        }
    }
}

impl Drop for DemodWorker {
    fn drop(&mut self) {
        self.shut_down();
    }
}

fn run(
    mut consumer: Consumer,
    mut demod: Demodulator,
    mut audio: HeapProd<f32>,
    commands: &flume::Receiver<Control>,
    stop: &AtomicBool,
    stats: &SharedStats,
) {
    tracing::info!(
        event = "demod_worker_started",
        consumer_id = consumer.id().0,
        "demodulating"
    );
    let mut input = vec![Complex32::default(); BLOCK_SAMPLES];
    let mut output: Vec<f32> = Vec::with_capacity(BLOCK_SAMPLES);
    // The same, as frames of left and right.
    let mut frames: Vec<f32> = Vec::with_capacity(2 * BLOCK_SAMPLES);
    let mut tap: Option<Tap> = None;
    let mut dropping = false;
    let mut dropped_blocks = 0_u64;
    while !stop.load(Ordering::Relaxed) {
        while let Ok(control) = commands.try_recv() {
            match control {
                Control::Offset(offset_hz) => {
                    // Checked by the caller; a failure here means the chain was replaced since.
                    if let Err(error) = demod.set_offset(offset_hz) {
                        tracing::warn!(event = "demod_offset_rejected", error = %error, "offset not applied");
                    }
                },
                Control::DeEmphasis(de_emphasis) => demod.set_de_emphasis(de_emphasis),
                Control::Tone(tone) => demod.set_tone(tone),
                Control::Cut(cut) => demod.set_cut(cut),
                Control::NoiseReduction(noise_reduction) => {
                    // Only the amount changes here, which cannot fail.
                    if let Err(error) = demod.set_noise_reduction(noise_reduction) {
                        tracing::warn!(event = "noise_reduction_rejected", %error);
                    }
                },
                Control::NoiseBlanking(noise_blanking) => {
                    demod.set_noise_blanking(noise_blanking);
                },
                Control::StereoThreshold(threshold) => demod.set_stereo_threshold(threshold),
                Control::ClickSuppressor(on) => demod.set_click_suppressor(on),
                Control::Tap(new) => tap = new,
                Control::Squelch(squelch) => demod.set_squelch(squelch),
                Control::Replace(new) => demod = *new,
            }
        }
        stats
            .samples_lost
            .store(consumer.samples_lost(), Ordering::Relaxed);
        let read = consumer.read(&mut input);
        if read == 0 {
            std::thread::sleep(IDLE);
            continue;
        }
        stats.samples_in.fetch_add(read as u64, Ordering::Relaxed);
        output.clear();
        demod.process(&input[..read], &mut output);
        if let Some(level) = demod.channel_level_db() {
            stats.level_bits.store(level.to_bits(), Ordering::Relaxed);
        }
        stats
            .squelch_closed
            .store(!demod.signal_passes(), Ordering::Relaxed);
        stats.stereo_bits.store(
            demod.stereo_blend().unwrap_or(f32::NAN).to_bits(),
            Ordering::Relaxed,
        );
        let carrier = demod.carrier_lock();
        stats.carrier_bits.store(
            carrier.map_or(f32::NAN, |c| c.offset_hz).to_bits(),
            Ordering::Relaxed,
        );
        stats
            .carrier_locked
            .store(carrier.is_some_and(|c| c.locked), Ordering::Relaxed);
        // The right channel when there is one; otherwise the left again.
        let right = demod.right();
        let right = if right.len() == output.len() {
            right
        } else {
            &[]
        };
        // The recording gets everything, even what a full playback ring has to drop.
        if let Some(tap) = &mut tap {
            tap.push(
                &output,
                right,
                demod.squelch_open(),
                demod.zero_tail_delay(),
            );
        }
        // Whole frames only, left then right: half of one would swap the channels for good.
        let fit = (audio.vacant_len() / 2).min(output.len());
        frames.clear();
        frames.extend(
            output[..fit]
                .iter()
                .enumerate()
                .flat_map(|(n, &left)| [left, right.get(n).copied().unwrap_or(left)]),
        );
        audio.push_slice(&frames);
        stats
            .audio_out
            .fetch_add(output.len() as u64, Ordering::Relaxed);
        let lost = output.len() - fit;
        if lost > 0 {
            stats
                .audio_dropped
                .fetch_add(lost as u64, Ordering::Relaxed);
            dropped_blocks += 1;
            if !dropping {
                dropping = true;
                tracing::warn!(
                    event = "audio_ring_full",
                    audio_samples_dropped = lost as u64,
                    "the audio output is not keeping up; dropping audio",
                );
            } else if dropped_blocks.is_multiple_of(DROP_REPORT_BLOCKS) {
                tracing::info!(
                    event = "audio_ring_full",
                    audio_samples_dropped_total = stats.audio_dropped.load(Ordering::Relaxed),
                    "the audio output is still not keeping up",
                );
            }
        } else if dropping {
            dropping = false;
            dropped_blocks = 0;
            tracing::info!(
                event = "audio_ring_recovered",
                "the audio output is keeping up again"
            );
        }
    }
    stats
        .samples_lost
        .store(consumer.samples_lost(), Ordering::Relaxed);
    tracing::info!(
        event = "demod_worker_stopped",
        samples_in = stats.samples_in.load(Ordering::Relaxed),
        audio_out = stats.audio_out.load(Ordering::Relaxed),
        audio_dropped = stats.audio_dropped.load(Ordering::Relaxed),
        "stopped",
    );
}
