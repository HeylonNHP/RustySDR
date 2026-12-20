//! Noise reduction by a neural network, for speech (see `docs/NEURAL_NR_PLAN.md`).
//!
//! The network works at 16 kHz in 20 ms frames, so the channel's audio is brought down to that
//! rate, passed through a [`FrameEngine`] around a [`FrameModel`], blended with the original so
//! that noise is never turned down by more than asked, and brought back up. The audio comes out
//! [`Denoiser::latency`] late: 40 ms or so for the real model, and a little more for the filters.
//!
//! Everything but the model is here and is tested with fake models; the real one is a
//! [`FrameModel`] too. The output is held to about 6.5 kHz, where the resamplers cut.

mod frames;
#[cfg(feature = "neural_nr")]
mod onnx;

use std::collections::VecDeque;
use std::fmt::Debug;

use super::DspError;
use super::denoiser::Denoiser;
use super::resample::Resampler;
pub use frames::{BINS, FRAME_LEN, FrameEngine, FrameModel, HOP, MODEL_RATE_HZ, ModelError};
#[cfg(feature = "neural_nr")]
pub use onnx::{LoadError, MODEL_FILE, MODEL_URL, OnnxModel};

/// Where the resamplers stop passing, and start rejecting, in hertz: just below the model's
/// Nyquist frequency.
const PASS_HZ: f64 = 6_500.0;
const STOP_HZ: f64 = 7_600.0;

/// Reduces the noise in one channel of speech audio with a neural network.
///
/// It is fed in blocks of any size, in place, and gives back as many samples as it was given. It
/// allocates when built, and again only while its scratch space grows to the largest block seen.
pub struct NeuralDenoiser<M> {
    /// The channel's rate to the model's, and back.
    down: Resampler,
    up: Resampler,
    engine: FrameEngine<M>,
    /// The audio as it came, held back as long as the engine holds it, to blend with.
    dry: VecDeque<f32>,
    /// How much of the original is let through: how far noise may be turned down, as a ratio.
    floor: f32,
    /// The finished audio, with zeros ahead of it to cover the resamplers' uneven counts.
    queue: VecDeque<f32>,
    /// Scratch for each stage, kept so that nothing is allocated block by block.
    at_model_rate: Vec<f32>,
    blended: Vec<f32>,
    at_channel_rate: Vec<f32>,
    latency: usize,
    /// Times the queue was empty when audio was due, and zeros went out. It should stay at zero.
    underruns: u64,
}

impl<M: FrameModel> NeuralDenoiser<M> {
    /// For audio at `rate_hz`, turning noise down by at most `most_db`, with `model`.
    ///
    /// # Errors
    ///
    /// Returns an error if `rate_hz` cannot be converted to the model's rate and back.
    pub fn new(rate_hz: u32, most_db: f32, model: M) -> Result<Self, DspError> {
        let down = Resampler::new(rate_hz, MODEL_RATE_HZ, PASS_HZ, STOP_HZ)?;
        let up = Resampler::new(MODEL_RATE_HZ, rate_hz, PASS_HZ, STOP_HZ)?;
        let engine = FrameEngine::new(model);
        let rate = f64::from(rate_hz);
        // The resamplers hold the signal back, and so does the engine.
        let engine_delay = engine.latency();
        let held = down.delay_seconds() + up.delay_seconds();
        let content = held * rate + engine_delay as f64 * rate / f64::from(MODEL_RATE_HZ);
        // A count of zeros ahead of the audio, so that the resamplers' rounding never leaves
        // the queue short: one sample of rounding at each end, and one more.
        let spare = 3 + rate_hz.div_ceil(MODEL_RATE_HZ) as usize;
        let mut denoiser = Self {
            down,
            up,
            engine,
            dry: std::iter::repeat_n(0.0, engine_delay).collect(),
            floor: 1.0,
            queue: std::iter::repeat_n(0.0, spare).collect(),
            at_model_rate: Vec::new(),
            blended: Vec::new(),
            at_channel_rate: Vec::new(),
            latency: content.round() as usize + spare,
            underruns: 0,
        };
        denoiser.set_most_db(most_db);
        Ok(denoiser)
    }

    /// Times audio was due and none was ready; it should be none.
    pub fn underruns(&self) -> u64 {
        self.underruns
    }

    /// Frames the model was spared while resting.
    pub fn spared(&self) -> u64 {
        self.engine.spared()
    }

    /// Frames the model failed on, which went through as they came.
    pub fn failures(&self) -> u64 {
        self.engine.failures()
    }
}

impl<M: FrameModel> Denoiser for NeuralDenoiser<M> {
    fn process(&mut self, audio: &mut [f32]) {
        for sample in audio.iter_mut() {
            // One bad sample would otherwise stay in the model's state for good.
            if !sample.is_finite() {
                *sample = 0.0;
            }
        }
        self.at_model_rate.clear();
        self.down.process(audio, &mut self.at_model_rate);

        self.blended.clear();
        for &sample in &self.at_model_rate {
            self.dry.push_back(sample);
            let original = self.dry.pop_front().unwrap_or(0.0);
            let cleaned = self.engine.push(sample);
            self.blended
                .push(cleaned + self.floor * (original - cleaned));
        }

        self.at_channel_rate.clear();
        self.up.process(&self.blended, &mut self.at_channel_rate);
        self.queue.extend(self.at_channel_rate.iter().copied());
        for sample in audio {
            *sample = self.queue.pop_front().unwrap_or_else(|| {
                self.underruns += 1;
                0.0
            });
        }
    }

    fn latency(&self) -> usize {
        self.latency
    }

    fn set_most_db(&mut self, most_db: f32) {
        self.floor = 10.0_f32.powf(-most_db.max(0.0) / 20.0);
    }

    fn set_resting(&mut self, resting: bool) {
        self.engine.set_resting(resting);
    }
}

impl<M: Debug> Debug for NeuralDenoiser<M> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NeuralDenoiser")
            .field("engine", &self.engine)
            .field("latency", &self.latency)
            .field("underruns", &self.underruns)
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests;
