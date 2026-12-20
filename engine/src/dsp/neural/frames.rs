//! The streaming frame loop around a speech-enhancement model, at the model's own 16 kHz.
//!
//! One sample goes in and one comes out, [`FrameEngine::latency`] samples late. Behind that, every
//! hop a window of the last 320 samples is turned into a spectrum, handed to the model, turned
//! back, and added into the overlapping output. This is the causal path of DPDFNet (see
//! `docs/NEURAL_NR_PLAN.md`, D2): a Vorbis window, no centring, no padding, and the inverse
//! transform scaled by one over its length with no other gain, because the window and its shift
//! by one hop square to one.

use std::f32::consts::PI;
use std::fmt::Debug;
use std::sync::Arc;

use num_complex::Complex32;
use rustfft::{Fft, FftPlanner};

/// The model's sample rate, in hertz.
pub const MODEL_RATE_HZ: u32 = 16_000;
/// The window, in samples: 20 ms.
pub const FRAME_LEN: usize = 320;
/// New samples to each frame: 10 ms.
pub const HOP: usize = FRAME_LEN / 2;
/// Frequency bins of a frame, zero to half the sample rate.
pub const BINS: usize = FRAME_LEN / 2 + 1;

/// Why a model could not process a frame.
#[derive(Debug, thiserror::Error)]
#[error("the noise-reduction model failed: {0}")]
pub struct ModelError(pub String);

/// A speech-enhancement model that works a frame at a time.
///
/// It keeps its own state from frame to frame, so one value serves one stream. It runs on the
/// demodulation thread: it must not block, and should allocate nothing once it is running.
pub trait FrameModel: Debug + Send {
    /// Turn the `spectrum` of one frame into the cleaned one. Both hold [`BINS`] bins.
    ///
    /// # Errors
    ///
    /// Returns why the frame could not be done. The audio is then passed through as it came.
    fn run(&mut self, spectrum: &[Complex32], enhanced: &mut [Complex32])
    -> Result<(), ModelError>;

    /// How many samples at [`MODEL_RATE_HZ`] later than the frame loop's own delay the model's
    /// output lines up with its input. Zero for a model that answers about the frame it is given.
    fn delay(&self) -> usize;

    /// Forget the signal heard so far and start again, as at the start of a stream. The default
    /// is for a model with nothing to forget.
    fn reset(&mut self) {}
}

/// The Vorbis window: `sin(π/2 · sin²(π (n + ½) / N))`. Not periodic, not a square root: the
/// half-sample offset is the whole difference.
fn vorbis_window() -> Vec<f32> {
    (0..FRAME_LEN)
        .map(|n| {
            let inner = (PI * (n as f32 + 0.5) / FRAME_LEN as f32).sin();
            (0.5 * PI * inner * inner).sin()
        })
        .collect()
}

/// Feeds a model a frame every hop, and puts what it gives back into a continuous stream.
pub struct FrameEngine<M> {
    model: M,
    forward: Arc<dyn Fft<f32>>,
    inverse: Arc<dyn Fft<f32>>,
    window: Vec<f32>,
    /// The newest [`FRAME_LEN`] samples.
    frame: Vec<f32>,
    /// New samples waiting for a whole hop, and the finished ones going out meanwhile.
    incoming: Vec<f32>,
    outgoing: Vec<f32>,
    filled: usize,
    /// Where the overlapping frames are added up.
    sum: Vec<f32>,
    work: Vec<Complex32>,
    scratch: Vec<Complex32>,
    spectrum: Vec<Complex32>,
    enhanced: Vec<Complex32>,
    /// Frames the model could not do.
    failures: u64,
    /// Whether the model is being left alone: frames go through as they came.
    resting: bool,
    /// Frames the model was spared while resting.
    spared: u64,
}

impl<M: FrameModel> FrameEngine<M> {
    pub fn new(model: M) -> Self {
        let mut planner = FftPlanner::new();
        let forward = planner.plan_fft_forward(FRAME_LEN);
        let inverse = planner.plan_fft_inverse(FRAME_LEN);
        let scratch_len = forward
            .get_inplace_scratch_len()
            .max(inverse.get_inplace_scratch_len());
        Self {
            model,
            forward,
            inverse,
            window: vorbis_window(),
            frame: vec![0.0; FRAME_LEN],
            incoming: vec![0.0; HOP],
            outgoing: vec![0.0; HOP],
            filled: 0,
            sum: vec![0.0; FRAME_LEN],
            work: vec![Complex32::default(); FRAME_LEN],
            scratch: vec![Complex32::default(); scratch_len],
            spectrum: vec![Complex32::default(); BINS],
            enhanced: vec![Complex32::default(); BINS],
            failures: 0,
            resting: false,
            spared: 0,
        }
    }

    /// How many samples late the output comes: the window, and what the model adds.
    pub fn latency(&self) -> usize {
        FRAME_LEN + self.model.delay()
    }

    /// Frames the model failed on, which were passed through as they came.
    pub fn failures(&self) -> u64 {
        self.failures
    }

    /// Frames the model was spared while resting.
    pub fn spared(&self) -> u64 {
        self.spared
    }

    /// Leave the model alone, or take it up again.
    ///
    /// While resting, frames go through as they came and the model is not run, so the signal
    /// path keeps its timing and nothing is heard to jump. Coming back, the model starts again
    /// as at the start of a stream, which is what it is made for, not from the state of a signal
    /// that has gone.
    pub fn set_resting(&mut self, resting: bool) {
        if self.resting && !resting {
            self.model.reset();
        }
        self.resting = resting;
    }

    /// Take in one sample and give out the one [`FrameEngine::latency`] samples older.
    pub fn push(&mut self, sample: f32) -> f32 {
        self.incoming[self.filled] = sample;
        let out = self.outgoing[self.filled];
        self.filled += 1;
        if self.filled == HOP {
            self.filled = 0;
            self.turn();
        }
        out
    }

    /// Take in a hop of new samples and finish a hop of old ones.
    fn turn(&mut self) {
        self.frame.copy_within(HOP.., 0);
        self.frame[FRAME_LEN - HOP..].copy_from_slice(&self.incoming);
        for ((bin, sample), window) in self.work.iter_mut().zip(&self.frame).zip(&self.window) {
            *bin = Complex32::new(sample * window, 0.0);
        }
        self.forward
            .process_with_scratch(&mut self.work, &mut self.scratch);
        self.spectrum.copy_from_slice(&self.work[..BINS]);
        if self.resting {
            self.spared += 1;
            self.enhanced.copy_from_slice(&self.spectrum);
        } else if let Err(error) = self.model.run(&self.spectrum, &mut self.enhanced) {
            if self.failures == 0 {
                tracing::warn!(event = "neural_frame_failed", %error, "passing the audio through");
            }
            self.failures += 1;
            self.enhanced.copy_from_slice(&self.spectrum);
        }
        // The other half of the spectrum of a real signal is the mirror of this one.
        self.work[..BINS].copy_from_slice(&self.enhanced);
        for bin in BINS..FRAME_LEN {
            self.work[bin] = self.enhanced[FRAME_LEN - bin].conj();
        }
        self.inverse
            .process_with_scratch(&mut self.work, &mut self.scratch);
        let scale = 1.0 / FRAME_LEN as f32;
        for ((sum, bin), window) in self.sum.iter_mut().zip(&self.work).zip(&self.window) {
            *sum += bin.re * scale * window;
        }
        self.outgoing.copy_from_slice(&self.sum[..HOP]);
        self.sum.copy_within(HOP.., 0);
        self.sum[FRAME_LEN - HOP..].fill(0.0);
    }
}

impl<M: Debug> Debug for FrameEngine<M> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FrameEngine")
            .field("model", &self.model)
            .field("failures", &self.failures)
            .finish_non_exhaustive()
    }
}
