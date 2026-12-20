//! Noise reduction's place in the chain: the reducer, and the channel samples held back to match
//! the audio it gives late, so that the squelch opens and closes with the audio.

use std::collections::VecDeque;

use num_complex::Complex32;

use messages::{NoiseMethod, NoiseReduction};

use super::DemodError;
use super::squelch;
use crate::dsp::denoiser::Denoiser;
use crate::dsp::noise_reduction::NoiseReducer;

#[derive(Debug)]
pub(super) struct Reduction {
    method: NoiseMethod,
    reducer: Box<dyn Denoiser>,
    /// The channel samples still to be judged.
    waiting: VecDeque<Complex32>,
    delayed: Vec<Complex32>,
    /// The channel's level as it is now, not held back: a scanner reads it just after moving.
    level_db: Option<f32>,
}

/// Whether `method` can be built.
pub(super) fn check(method: NoiseMethod) -> Result<(), DemodError> {
    match method {
        NoiseMethod::Spectral => Ok(()),
        NoiseMethod::Neural => Err(DemodError::NoiseReduction {
            method: method.name(),
            reason: "the neural method is not built yet".to_owned(),
        }),
    }
}

impl Reduction {
    /// The reduction `noise_reduction` asks for, for audio at `rate_hz`.
    pub(super) fn new(rate_hz: f64, noise_reduction: NoiseReduction) -> Result<Self, DemodError> {
        let method = noise_reduction.method();
        let most_db = f32::from(noise_reduction.db());
        check(method)?;
        let reducer: Box<dyn Denoiser> = match method {
            NoiseMethod::Spectral => Box::new(NoiseReducer::new(rate_hz, most_db)),
            NoiseMethod::Neural => unreachable!("check refuses the neural method"),
        };
        let mut waiting = VecDeque::new();
        waiting.resize(reducer.latency(), Complex32::default());
        Ok(Self {
            method,
            reducer,
            waiting,
            delayed: Vec::new(),
            level_db: None,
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

    /// As many of the channel's samples as were given, one reducer's delay late.
    pub(super) fn delayed(&mut self, channel: &[Complex32]) -> &[Complex32] {
        self.level_db = squelch::power_db(channel).or(self.level_db);
        self.waiting.extend(channel);
        self.delayed.clear();
        self.delayed.extend(self.waiting.drain(..channel.len()));
        &self.delayed
    }
}
