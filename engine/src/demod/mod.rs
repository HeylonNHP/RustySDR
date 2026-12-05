//! Demodulators: turn the samples around one VFO into audio.

use messages::{ChannelWidth, DemodMode, SampleRate};
use thiserror::Error;

use crate::dsp::DspError;

mod am;
pub mod chain;
mod fm;
pub mod squelch;
mod ssb;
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
    #[error(transparent)]
    Dsp(#[from] DspError),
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
mod tests {
    use super::*;

    fn rate(hz: u32) -> SampleRate {
        SampleRate::from_hz(hz).expect("rate")
    }

    #[test]
    fn the_rates_for_the_two_capture_rates() {
        let plan = |hz, width| plan_rates(rate(hz), width).expect("plan");
        // 2.048 MS/s.
        assert_eq!(
            plan(2_048_000, ChannelWidth::WIDE_200_KHZ),
            Rates {
                intermediate_hz: 512_000,
                decimation: 4
            }
        );
        assert_eq!(
            plan(2_048_000, ChannelWidth::NARROW_25_KHZ),
            Rates {
                intermediate_hz: 64_000,
                decimation: 32
            }
        );
        assert_eq!(
            plan(2_048_000, ChannelWidth::NARROW_12_5_KHZ),
            Rates {
                intermediate_hz: 51_200,
                decimation: 40
            }
        );
        // 2.4 MS/s is 50 times 48 kHz, so narrow FM needs no resampling at all.
        assert_eq!(
            plan(2_400_000, ChannelWidth::WIDE_200_KHZ),
            Rates {
                intermediate_hz: 600_000,
                decimation: 4
            }
        );
        assert_eq!(
            plan(2_400_000, ChannelWidth::NARROW_12_5_KHZ),
            Rates {
                intermediate_hz: 48_000,
                decimation: 50
            }
        );
    }

    #[test]
    fn the_intermediate_rate_is_never_below_the_target() {
        for hz in [
            250_000, 1_024_000, 1_920_000, 2_048_000, 2_400_000, 2_560_000, 3_200_000,
        ] {
            for width in [12_500, 25_000, 75_000, 200_000] {
                let width = ChannelWidth::from_hz(width).expect("width");
                let Ok(plan) = plan_rates(rate(hz), width) else {
                    continue;
                };
                assert!(
                    f64::from(plan.intermediate_hz) >= f64::from(width.hz()) * 2.5
                        || plan.decimation == 1
                );
                assert!(plan.intermediate_hz >= AUDIO_RATE_HZ);
                assert_eq!(plan.intermediate_hz * plan.decimation, hz);
            }
        }
    }

    #[test]
    fn a_rate_too_low_for_the_channel_is_an_error() {
        // Wide FM at a rate with no room to spare is attempted without reducing the rate.
        let low = plan_rates(rate(250_000), ChannelWidth::WIDE_200_KHZ).expect("attempted");
        assert_eq!((low.intermediate_hz, low.decimation), (250_000, 1));
        assert_eq!(usable_width_hz(250_000, 200_000), 200_000);
        assert_eq!(usable_width_hz(250_000, 500_000), 200_000);
        assert_eq!(usable_width_hz(1_024_000, 200_000), 200_000);

        let error = plan_rates(rate(40_000), ChannelWidth::WIDE_200_KHZ).expect_err("too low");
        assert!(matches!(
            error,
            DemodError::SampleRateTooLow {
                needed_hz: 48_000,
                ..
            }
        ));
        assert!(plan_rates(rate(40_000), ChannelWidth::NARROW_12_5_KHZ).is_err());
    }

    #[test]
    fn deviation_follows_the_mode_and_a_fifth_of_the_narrow_width() {
        assert_eq!(
            peak_deviation_hz(DemodMode::FmWide, ChannelWidth::WIDE_200_KHZ),
            Some(75_000.0)
        );
        assert_eq!(
            peak_deviation_hz(DemodMode::FmNarrow, ChannelWidth::NARROW_12_5_KHZ),
            Some(2_500.0)
        );
        assert_eq!(
            peak_deviation_hz(DemodMode::FmNarrow, ChannelWidth::NARROW_25_KHZ),
            Some(5_000.0)
        );
        let custom = ChannelWidth::from_hz(20_000).expect("width");
        assert_eq!(
            peak_deviation_hz(DemodMode::FmNarrow, custom),
            Some(4_000.0)
        );
    }
}
