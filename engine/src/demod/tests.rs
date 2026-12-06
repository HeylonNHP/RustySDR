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
