//! Signal processing blocks: the pieces the demodulators are built from.
//!
//! Every block keeps its state between calls, so a stream can be fed in blocks of any size and
//! give the same output as one long call. Blocks allocate when they are built and, once their
//! scratch space has grown to the largest block seen, not again.

pub mod blanker;
pub mod dcblock;
pub mod decimate;
pub mod deemphasis;
pub mod denoiser;
pub mod design;
pub mod fir;
pub mod mixer;
pub mod neural;
pub mod noise_reduction;
pub mod resample;
pub mod sideband;
pub mod speech_cut;
pub mod tone;

#[cfg(test)]
pub(crate) mod test_util;

/// Why a block could not be built.
#[derive(Debug, thiserror::Error)]
pub enum DspError {
    #[error(
        "cannot resample {rate_in} Hz to {rate_out} Hz: the ratio needs an interpolation factor of {up}"
    )]
    RatioTooComplex {
        rate_in: u32,
        rate_out: u32,
        up: usize,
    },
    #[error("a passband of {pass_hz} Hz does not fit below {stop_hz} Hz")]
    PassbandTooWide { pass_hz: f64, stop_hz: f64 },
}
