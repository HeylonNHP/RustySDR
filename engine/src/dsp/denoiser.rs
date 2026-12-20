//! What the chain asks of a noise reducer, so that methods can be swapped without touching it.
//!
//! The demodulator knows only this interface. A method is a type that implements [`Denoiser`];
//! where one is built (`demod/reduction.rs`) is the single place that names it.

use std::fmt::Debug;

/// Reduces the noise in one channel of audio, a block at a time.
///
/// An implementation:
///
/// - works in place, and gives back as many samples as it was given;
/// - keeps its state between calls, so any block size gives the same audio as one long call;
/// - may give its audio [`latency`](Denoiser::latency) samples late, and must say so, because the
///   squelch and the single-sideband gain are held back to match;
/// - allocates when built and never in [`process`](Denoiser::process), which runs on the
///   demodulation thread;
/// - is `Send`, because the demodulator is built on one thread and run on another.
pub trait Denoiser: Debug + Send {
    /// Reduce the noise in `audio`, in place.
    fn process(&mut self, audio: &mut [f32]);

    /// How many samples late the audio comes out. It does not change while the reducer lives.
    fn latency(&self) -> usize;

    /// Change how far noise is turned down, to at most `most_db` decibels, without a gap or an
    /// allocation.
    fn set_most_db(&mut self, most_db: f32);

    /// Whether nobody is listening: the audio is going to be thrown away. A reducer that is
    /// costly may do as little as it can, but must go on taking in and giving out samples, so
    /// that its latency holds, and must be right again when told to stop resting. The default is
    /// to carry on as usual.
    fn set_resting(&mut self, _resting: bool) {}
}

#[cfg(test)]
mod tests;
