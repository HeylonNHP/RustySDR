use super::*;
use messages::{NoiseMethod, NoiseReduction};

fn rate(hz: u32) -> SampleRate {
    SampleRate::from_hz(hz).expect("rate")
}

#[test]
fn an_offset_outside_the_captured_band_is_refused() {
    let error = Demodulator::new(
        rate(2_048_000),
        DemodMode::FmWide,
        ChannelWidth::WIDE_200_KHZ,
        DeEmphasis::Off,
        1_000_000,
    )
    .expect_err("outside the band");
    assert!(matches!(error, DemodError::OffsetOutOfBand { .. }));
}

#[test]
fn the_offset_can_be_moved_to_the_edge_of_the_band_but_no_further() {
    let mut demod = Demodulator::new(
        rate(2_048_000),
        DemodMode::FmNarrow,
        ChannelWidth::NARROW_12_5_KHZ,
        DeEmphasis::Off,
        0,
    )
    .expect("demodulator");
    assert!(demod.set_offset(1_017_000).is_ok());
    assert!(demod.set_offset(1_018_000).is_err());
    assert!(demod.set_offset(-1_017_000).is_ok());
}

#[test]
fn a_short_block_gives_no_audio_and_does_not_fail() {
    let mut demod = Demodulator::new(
        rate(2_048_000),
        DemodMode::FmWide,
        ChannelWidth::WIDE_200_KHZ,
        DeEmphasis::Off,
        0,
    )
    .expect("demodulator");
    let mut audio = Vec::new();
    demod.process(&[Complex32::new(1.0, 0.0); 10], &mut audio);
    assert_eq!(audio.len(), 0);
}

#[test]
fn a_noise_method_that_cannot_be_built_is_refused_and_the_old_reduction_kept() {
    let mut demod = Demodulator::new(
        rate(2_048_000),
        DemodMode::FmNarrow,
        ChannelWidth::NARROW_12_5_KHZ,
        DeEmphasis::Off,
        0,
    )
    .expect("demodulator");
    let spectral = NoiseReduction::new(true, 12).expect("amount");
    demod.set_noise_reduction(spectral).expect("spectral");
    let error = demod
        .set_noise_reduction(spectral.with_method(NoiseMethod::Neural))
        .expect_err("the neural method is not built");
    assert!(
        matches!(error, DemodError::NoiseReduction { .. }),
        "{error}"
    );
    let kept = demod.noise.as_ref().map(|noise| noise.method());
    assert_eq!(kept, Some(NoiseMethod::Spectral));
}
