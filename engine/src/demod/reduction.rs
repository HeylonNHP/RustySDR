//! Noise reduction's place in the chain: the reducer, and the channel samples held back to match
//! the audio it gives late, so that the squelch opens and closes with the audio.

use std::collections::VecDeque;

use num_complex::Complex32;

use messages::{NoiseMethod, NoiseReduction};

use super::squelch;
use super::{DemodError, ModelFolder};
use crate::dsp::denoiser::Denoiser;
#[cfg(feature = "neural_nr")]
use crate::dsp::neural::{NeuralDenoiser, OnnxModel};
use crate::dsp::noise_reduction::NoiseReducer;

/// How long the channel must stay below the squelch, with the squelch closed, before the reducer
/// rests, in seconds. It covers the gaps in speech and fades, so that it does not flicker.
const REST_AFTER_S: f64 = 0.5;

#[derive(Debug)]
pub(super) struct Reduction {
    method: NoiseMethod,
    reducer: Box<dyn Denoiser>,
    /// The channel samples still to be judged.
    waiting: VecDeque<Complex32>,
    delayed: Vec<Complex32>,
    /// The channel's level as it is now, not held back: a scanner reads it just after moving.
    level_db: Option<f32>,
    /// Channel samples since the channel was last loud enough for the squelch, or it was open.
    quiet: usize,
    /// How many of those make the reducer rest.
    rest_after: usize,
    resting: bool,
}

/// Whether `method` can be built.
pub(super) fn check(method: NoiseMethod, models: ModelFolder) -> Result<(), DemodError> {
    match method {
        NoiseMethod::Spectral => Ok(()),
        // The only check that means anything is to build it, which loads the model.
        NoiseMethod::Neural => neural(48_000, 12.0, models).map(drop),
    }
}

/// Whether `method` needs a model file that is not in the folder.
#[cfg(feature = "neural_nr")]
pub(super) fn missing(method: NoiseMethod, models: ModelFolder) -> bool {
    method == NoiseMethod::Neural
        && models
            .path()
            .is_some_and(|folder| !folder.join(crate::dsp::neural::MODEL_FILE).is_file())
}

#[cfg(not(feature = "neural_nr"))]
pub(super) fn missing(_: NoiseMethod, _: ModelFolder) -> bool {
    false
}

/// The neural method for audio at `rate_hz`.
#[cfg(feature = "neural_nr")]
fn neural(
    rate_hz: u32,
    most_db: f32,
    models: ModelFolder,
) -> Result<Box<dyn Denoiser>, DemodError> {
    let refuse = |reason: String| DemodError::NoiseReduction {
        method: NoiseMethod::Neural.name(),
        reason,
    };
    let folder = models
        .path()
        .ok_or_else(|| refuse("no folder is set for the model files".to_owned()))?;
    let model = OnnxModel::load(folder).map_err(|error| refuse(error.to_string()))?;
    let denoiser =
        NeuralDenoiser::new(rate_hz, most_db, model).map_err(|error| refuse(error.to_string()))?;
    Ok(Box::new(denoiser))
}

#[cfg(not(feature = "neural_nr"))]
fn neural(_: u32, _: f32, _: ModelFolder) -> Result<Box<dyn Denoiser>, DemodError> {
    Err(DemodError::NoiseReduction {
        method: NoiseMethod::Neural.name(),
        reason: "this build of RustySDR was made without it".to_owned(),
    })
}

impl Reduction {
    /// The reduction `noise_reduction` asks for, for audio at `rate_hz`.
    pub(super) fn new(
        rate_hz: f64,
        noise_reduction: NoiseReduction,
        models: ModelFolder,
    ) -> Result<Self, DemodError> {
        let method = noise_reduction.method();
        let most_db = f32::from(noise_reduction.db());
        let reducer: Box<dyn Denoiser> = match method {
            NoiseMethod::Spectral => Box::new(NoiseReducer::new(rate_hz, most_db)),
            NoiseMethod::Neural => neural(rate_hz.round() as u32, most_db, models)?,
        };
        let mut waiting = VecDeque::new();
        waiting.resize(reducer.latency(), Complex32::default());
        Ok(Self {
            method,
            reducer,
            waiting,
            delayed: Vec::new(),
            level_db: None,
            quiet: 0,
            rest_after: (rate_hz * REST_AFTER_S).round() as usize,
            resting: false,
        })
    }

    pub(super) fn method(&self) -> NoiseMethod {
        self.method
    }

    pub(super) fn reducer(&mut self) -> &mut dyn Denoiser {
        &mut *self.reducer
    }

    pub(super) fn level_db(&self) -> Option<f32> {
        self.level_db
    }

    /// Take the level of the newest `channel` samples and let the reducer rest, or not, before it
    /// is given the audio they make.
    ///
    /// Nobody hears the audio while the squelch is closed, so a costly reducer is left alone once
    /// the channel has been below `threshold_db` for a while. The level is of the newest samples,
    /// not the held-back ones the squelch judges, so the reducer is awake a whole delay before
    /// the audio of a signal reaches the squelch. With the squelch off there is no threshold, and
    /// the reducer never rests.
    pub(super) fn observe(
        &mut self,
        channel: &[Complex32],
        threshold_db: Option<f32>,
        squelch_open: bool,
    ) {
        let Some(level) = squelch::power_db(channel) else {
            return;
        };
        self.level_db = Some(level);
        let loud = threshold_db.is_none_or(|threshold| level >= threshold);
        if loud || squelch_open {
            self.quiet = 0;
        } else {
            self.quiet = self.quiet.saturating_add(channel.len());
        }
        let resting = self.quiet >= self.rest_after;
        if resting != self.resting {
            self.resting = resting;
            self.reducer.set_resting(resting);
        }
    }

    /// As many of the channel's samples as were given, one reducer's delay late.
    pub(super) fn delayed(&mut self, channel: &[Complex32]) -> &[Complex32] {
        self.waiting.extend(channel);
        self.delayed.clear();
        self.delayed.extend(self.waiting.drain(..channel.len()));
        &self.delayed
    }
}

#[cfg(test)]
mod tests;
