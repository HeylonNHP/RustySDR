use super::*;

#[test]
fn filter_steps_stop_at_the_first_that_covers_the_rate() {
    let hz = |hz| TunerBandwidth::from_hz(hz).unwrap();
    let steps = [hz(350_000), hz(1_200_000), hz(2_050_000), hz(2_430_000)];
    let offered = |rate| TunerBandwidth::offered(&steps, SampleRate::from_hz(rate).unwrap());
    assert_eq!(offered(250_000), &steps[..1]);
    assert_eq!(offered(2_048_000), &steps[..3]);
    assert_eq!(offered(3_200_000), &steps[..]);
    let none: &[TunerBandwidth] = &[];
    assert_eq!(
        TunerBandwidth::offered(none, SampleRate::from_hz(1).unwrap()),
        none
    );
}

#[test]
fn channel_width_accepts_only_a_sensible_range() {
    assert!(ChannelWidth::from_hz(0).is_none());
    assert!(ChannelWidth::from_hz(ChannelWidth::MIN_HZ - 1).is_none());
    assert!(ChannelWidth::from_hz(ChannelWidth::MAX_HZ + 1).is_none());
    assert_eq!(
        ChannelWidth::from_hz(12_500),
        Some(ChannelWidth::NARROW_12_5_KHZ)
    );
    assert_eq!(ChannelWidth::WIDE_200_KHZ.hz(), 200_000);
}

#[test]
fn zero_is_not_a_frequency_or_sample_rate() {
    assert!(Frequency::from_hz(0).is_none());
    assert!(SampleRate::from_hz(0).is_none());
}

#[test]
fn vfo_offset_is_signed() {
    let center = Frequency::from_hz(100_000_000).unwrap();
    let above = Frequency::from_hz(100_200_000).unwrap();
    let below = Frequency::from_hz(99_800_000).unwrap();
    assert_eq!(above.offset_from(center), 200_000);
    assert_eq!(below.offset_from(center), -200_000);
    assert_eq!(center.offset_from(center), 0);
}

#[test]
fn gain_converts_to_decibels() {
    assert!((Gain::from_tenths_db(496).db() - 49.6).abs() < 1e-9);
}

#[test]
fn frame_rate_is_limited() {
    assert!(FrameRate::new(0).is_none());
    assert_eq!(FrameRate::new(30).map(FrameRate::per_second), Some(30));
    assert!(FrameRate::new(FrameRate::MAX + 1).is_none());
}

#[test]
fn squelch_rejects_out_of_range_values() {
    assert!(Squelch::from_db(-60.0).is_some());
    assert!(Squelch::from_db(-120.0).is_some());
    assert!(Squelch::from_db(0.0).is_some());
    assert!(Squelch::from_db(0.1).is_none());
    assert!(Squelch::from_db(-120.1).is_none());
    assert!(Squelch::from_db(f32::NAN).is_none());
    assert_eq!(Squelch::from_db(-45.5).map(Squelch::db), Some(-45.5));
}

#[test]
fn volume_rejects_out_of_range_values() {
    assert!(Volume::new(0.0).is_some());
    assert!(Volume::new(1.0).is_some());
    assert!(Volume::new(-0.1).is_none());
    assert!(Volume::new(1.1).is_none());
    assert!(Volume::new(f32::NAN).is_none());
}

#[test]
fn an_fft_size_is_a_power_of_two_in_range() {
    assert_eq!(FftSize::new(2_048).map(FftSize::bins), Some(2_048));
    assert!(FftSize::new(0).is_none());
    assert!(FftSize::new(1_000).is_none());
    assert!(FftSize::new(32).is_none());
    assert!(FftSize::new(131_072).is_none());
    assert_eq!(FftSize::new(FftSize::MIN).map(FftSize::bins), Some(64));
    assert_eq!(FftSize::new(FftSize::MAX).map(FftSize::bins), Some(65_536));
    assert_eq!(FftSize::default().bins(), 2_048);
}

#[test]
fn every_size_offered_is_valid_and_ascending() {
    let offered: Vec<u32> = FftSize::offered().map(FftSize::bins).collect();
    assert_eq!(offered.first(), Some(&256));
    assert_eq!(offered.last(), Some(&32_768));
    assert!(offered.windows(2).all(|pair| pair[0] < pair[1]));
    assert!(offered.iter().all(|bins| FftSize::new(*bins).is_some()));
    assert!(offered.contains(&FftSize::DEFAULT.bins()));
}

#[test]
fn noise_reduction_starts_with_the_spectral_method_and_keeps_what_it_is_given() {
    let reduction = NoiseReduction::new(true, 18).expect("amount");
    assert_eq!(reduction.method(), NoiseMethod::Spectral);
    assert_eq!(NoiseReduction::default().method(), NoiseMethod::Spectral);
    let neural = reduction.with_method(NoiseMethod::Neural);
    assert_eq!(
        (neural.on, neural.method(), neural.db()),
        (true, NoiseMethod::Neural, 18)
    );
    // Every method has a place in the list the window shows, and a name.
    assert!(NoiseMethod::ALL.contains(&NoiseMethod::Spectral));
    assert!(NoiseMethod::ALL.contains(&NoiseMethod::Neural));
    assert!(
        NoiseMethod::ALL
            .iter()
            .all(|method| !method.name().is_empty())
    );
}
