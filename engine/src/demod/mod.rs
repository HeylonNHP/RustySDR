//! Demodulators: turn the samples around one VFO into audio.

use messages::{ChannelWidth, DemodMode, NoiseMethod, SampleRate};
use thiserror::Error;

use crate::dsp::DspError;

mod am;
pub mod chain;
mod fm;
mod post;
mod reduction;
pub mod squelch;
mod ssb;
mod stereo;
mod tail;
pub mod worker;

/// The rate of the audio every demodulator produces.
pub const AUDIO_RATE_HZ: u32 = 48_000;

/// Peak deviation of broadcast FM, in hertz.
const WIDE_DEVIATION_HZ: f64 = 75_000.0;

/// Why a demodulator could not be built or changed.
#[derive(Debug, Error)]
pub enum DemodError {
    #[error(
        "the sample rate {rate_hz} Hz is too low for a {width_hz} Hz channel; it needs at least {needed_hz} Hz"
    )]
    SampleRateTooLow {
        rate_hz: u32,
        width_hz: u32,
        needed_hz: u32,
    },
    #[error(
        "an offset of {offset_hz} Hz puts a {width_hz} Hz channel outside the {rate_hz} Hz that the radio captures"
    )]
    OffsetOutOfBand {
        offset_hz: i64,
        width_hz: u32,
        rate_hz: u32,
    },
    #[error("{method} noise reduction is not available: {reason}")]
    NoiseReduction {
        method: &'static str,
        reason: String,
    },
    #[error(transparent)]
    Dsp(#[from] DspError),
}

/// Whether `method` of noise reduction can be built here, without building it: the settings use
/// it to refuse a method while the receiver is stopped, instead of at the next Start.
///
/// # Errors
///
/// Returns why the method is not available.
pub fn check_noise_method(method: NoiseMethod, models: ModelFolder) -> Result<(), DemodError> {
    reduction::check(method, models)
}

/// Whether `method` needs a model file that is not there, so that it could be fetched.
#[must_use]
pub fn model_missing(method: NoiseMethod, models: ModelFolder) -> bool {
    reduction::missing(method, models)
}

/// Where the files of the models are kept, if anywhere. It is small and `Copy` so that it can
/// ride along in the settings; the folder's name lives for the whole run, as the program's
/// own settings folder does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ModelFolder(Option<&'static std::path::Path>);

impl ModelFolder {
    /// Models are kept in `folder`. Its name is kept for the rest of the run, so call this once.
    #[must_use]
    pub fn new(folder: std::path::PathBuf) -> Self {
        Self(Some(Box::leak(folder.into_boxed_path())))
    }

    /// No folder: no model can be loaded.
    #[must_use]
    pub const fn none() -> Self {
        Self(None)
    }

    #[must_use]
    pub const fn path(self) -> Option<&'static std::path::Path> {
        self.0
    }
}

/// The peak frequency swing a full-scale audio signal makes, in hertz.
///
/// Wide FM is the broadcast standard, 75 kHz. Narrow FM is a fifth of the channel width, so a
/// 12.5 kHz channel swings 2.5 kHz and a 25 kHz channel 5 kHz. `None` for modes that are not FM.
pub fn peak_deviation_hz(mode: DemodMode, width: ChannelWidth) -> Option<f64> {
    match mode {
        DemodMode::FmWide => Some(WIDE_DEVIATION_HZ),
        DemodMode::FmNarrow => Some(f64::from(width.hz()) / 5.0),
        DemodMode::Am | DemodMode::SsbUpper | DemodMode::SsbLower => None,
    }
}

/// The rates a channel is processed at, worked out from the capture rate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rates {
    /// Capture rate divided by `decimation`, in hertz.
    pub intermediate_hz: u32,
    /// How many capture samples become one intermediate sample.
    pub decimation: u32,
}

/// The channel width actually received at a sample rate: the one asked for, up to four fifths
/// of the rate, which leaves the channel filter room to fall off. Where there is less room than
/// it likes, the filter falls off more steeply; the channel is not narrowed for it.
pub fn usable_width_hz(rate_hz: u32, width_hz: u32) -> u32 {
    let most = u64::from(rate_hz) * 4 / 5;
    width_hz.min(u32::try_from(most).unwrap_or(u32::MAX))
}

/// Pick the intermediate rate for a channel.
///
/// The target is two and a half channel widths, and at least the audio rate. The decimation is
/// the largest whole number that divides the capture rate exactly and does not go below that
/// target, so the intermediate rate is a whole number of hertz and the step to 48 kHz is a ratio
/// of whole numbers.
pub fn plan_rates(sample_rate: SampleRate, width: ChannelWidth) -> Result<Rates, DemodError> {
    let rate_hz = sample_rate.hz();
    // A capture rate below the target is used as it is: the channel is then received as well as
    // it can be (answer CJ).
    let target = (f64::from(width.hz()) * 2.5)
        .min(f64::from(rate_hz))
        .max(f64::from(AUDIO_RATE_HZ));
    if f64::from(rate_hz) < target {
        return Err(DemodError::SampleRateTooLow {
            rate_hz,
            width_hz: width.hz(),
            needed_hz: target.ceil() as u32,
        });
    }
    let most = (f64::from(rate_hz) / target).floor() as u32;
    let decimation = (1..=most)
        .rev()
        .find(|factor| rate_hz.is_multiple_of(*factor))
        .unwrap_or(1);
    Ok(Rates {
        intermediate_hz: rate_hz / decimation,
        decimation,
    })
}

#[cfg(test)]
mod tests;
