//! SSB through the whole demodulator, from made-up signals to audio.

use std::f64::consts::TAU;

use engine::demod::{AUDIO_RATE_HZ, chain::Demodulator};
use messages::{AgcSpeed, ChannelWidth, DeEmphasis, DemodMode, NoiseReduction, SampleRate};
use num_complex::Complex32;

const RATE_HZ: u32 = 1_024_000;
/// Where the dial is above the radio's centre.
const DIAL_HZ: i64 = 100_000;
const AUDIO: f64 = AUDIO_RATE_HZ as f64;

/// Tones, each a distance from the dial frequency (negative below it) and a size.
fn samples(tones: &[(f64, f64)], seconds: f64) -> Vec<Complex32> {
    let rate = f64::from(RATE_HZ);
    (0..(seconds * rate) as usize)
        .map(|n| {
            let t = n as f64 / rate;
            let (mut re, mut im) = (0.0, 0.0);
            for (hz, size) in tones {
                let angle = TAU * (DIAL_HZ as f64 + hz) * t;
                re += size * angle.cos();
                im += size * angle.sin();
            }
            Complex32::new(re as f32, im as f32)
        })
        .collect()
}

fn width() -> ChannelWidth {
    ChannelWidth::from_hz(2_700).expect("width")
}

fn demodulator(mode: DemodMode, speed: AgcSpeed) -> Demodulator {
    let mut demod = Demodulator::new(
        SampleRate::from_hz(RATE_HZ).expect("rate"),
        mode,
        width(),
        // Asked for, and not to be applied.
        DeEmphasis::Us75,
        DIAL_HZ,
    )
    .expect("demodulator");
    demod.set_agc_speed(speed);
    demod
}

fn run(demod: &mut Demodulator, samples: &[Complex32]) -> Vec<f32> {
    let mut audio = Vec::new();
    for block in samples.chunks(16_384) {
        demod.process(block, &mut audio);
    }
    audio
}

/// The size of a tone in the audio.
fn level(audio: &[f32], hz: f64) -> f64 {
    let (mut re, mut im, mut weight) = (0.0, 0.0, 0.0);
    let len = audio.len() as f64;
    for (n, sample) in audio.iter().enumerate() {
        // A Blackman-Harris window, for a floor far below what is being looked for.
        let x = TAU * n as f64 / len;
        let w = 0.35875 - 0.48829 * x.cos() + 0.14128 * (2.0 * x).cos() - 0.01168 * (3.0 * x).cos();
        let angle = TAU * hz * n as f64 / AUDIO;
        re += w * f64::from(*sample) * angle.cos();
        im += w * f64::from(*sample) * angle.sin();
        weight += w;
    }
    2.0 * re.hypot(im) / weight
}

/// The last half second.
fn settled(audio: &[f32]) -> &[f32] {
    &audio[audio.len() - 24_000..]
}

/// The sign that puts a tone in a mode's own sideband.
const SIDES: [(DemodMode, f64); 2] = [(DemodMode::SsbUpper, 1.0), (DemodMode::SsbLower, -1.0)];

#[test]
fn a_tone_in_the_sideband_comes_out_at_its_own_pitch_and_a_steady_level() {
    for (mode, side) in SIDES {
        for size in [0.7, 0.0005] {
            for hz in [300.0, 1_000.0, 2_700.0] {
                let signal = samples(&[(side * hz, size)], 1.0);
                let audio = run(&mut demodulator(mode, AgcSpeed::Medium), &signal);
                let heard = level(settled(&audio), hz);
                assert!(
                    (heard - 0.5).abs() < 0.02,
                    "{mode:?} {hz} Hz at {size}: {heard}"
                );
            }
        }
    }
}

#[test]
fn the_other_sideband_is_removed() {
    for (mode, side) in SIDES {
        for unwanted_hz in [300.0, 1_700.0, 2_500.0] {
            // A wanted tone, so that the gain is set by it, and an equal one on the far side.
            let signal = samples(&[(side * 1_000.0, 0.3), (-side * unwanted_hz, 0.3)], 1.0);
            let audio = run(&mut demodulator(mode, AgcSpeed::Medium), &signal);
            let wanted = level(settled(&audio), 1_000.0);
            let leaked = level(settled(&audio), unwanted_hz);
            let rejection = 20.0 * (wanted / leaked.max(1e-12)).log10();
            assert!(
                rejection > 60.0,
                "{mode:?} {unwanted_hz} Hz: {rejection} dB"
            );
        }
    }
}

#[test]
fn the_gain_comes_down_at_once_and_goes_up_as_fast_as_chosen() {
    // Strong, then 40 dB weaker.
    let strong = samples(&[(1_000.0, 0.5)], 0.5);
    let weak = samples(&[(1_000.0, 0.005)], 2.0);
    let after = |speed, from_s: f64| {
        let mut demod = demodulator(DemodMode::SsbUpper, speed);
        let first = run(&mut demod, &strong);
        // No overshoot to speak of, even from a standing start.
        let peak = first.iter().fold(0.0_f32, |most, s| most.max(s.abs()));
        assert!(peak < 0.75, "{speed:?}: {peak}");
        let then = run(&mut demod, &weak);
        let from = (from_s * AUDIO) as usize;
        level(&then[from..from + 2_400], 1_000.0)
    };
    // Half a second after the drop: fast is back, medium is on its way, slow is still waiting.
    let fast = after(AgcSpeed::Fast, 0.5);
    let medium = after(AgcSpeed::Medium, 0.5);
    let slow = after(AgcSpeed::Slow, 0.5);
    assert!((fast - 0.5).abs() < 0.05, "{fast}");
    assert!(medium > 0.01 && medium < 0.2, "{medium}");
    assert!(slow < 0.02, "{slow}");
    assert!(after(AgcSpeed::Slow, 1.9) > 0.02);
}

/// White noise across the whole capture, the same every time.
fn add_noise(samples: &mut [Complex32], amplitude: f32) {
    let mut state = 0x2545_F491_4F6C_DD1D_u64;
    let mut next = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        ((state >> 40) as f32 / (1_u64 << 23) as f32) - 1.0
    };
    for sample in samples {
        *sample += Complex32::new(next(), next()) * amplitude;
    }
}

fn rms(audio: &[f32]) -> f64 {
    (audio.iter().map(|&s| f64::from(s).powi(2)).sum::<f64>() / audio.len() as f64).sqrt()
}

#[test]
fn noise_reduction_quietens_the_gaps_and_keeps_the_tone_with_the_gain_in_step() {
    // A tone keyed 200 ms on and off, in noise: the gain rises in every gap.
    let mut signal = samples(&[(1_000.0, 0.1)], 4.0);
    let syllable = RATE_HZ as usize / 5;
    for (n, sample) in signal.iter_mut().enumerate() {
        if (n / syllable).is_multiple_of(2) {
            *sample = Complex32::default();
        }
    }
    add_noise(&mut signal, 0.05);
    let heard = |reduce| {
        let mut demod = demodulator(DemodMode::SsbUpper, AgcSpeed::Fast);
        demod
            .set_noise_reduction(NoiseReduction::new(reduce, 18).expect("amount"))
            .expect("noise reduction");
        run(&mut demod, &signal)
    };
    let (plain, reduced) = (heard(false), heard(true));
    // The reducer holds its audio back by one frame, about 1000 samples at 48 kHz.
    let late = 1_000;
    // The middle of the 18th syllable (on) and of the 19th (off).
    let on = 17 * 9_600 + 3_000..18 * 9_600 - 3_000;
    let off = 18 * 9_600 + 5_000..19 * 9_600 - 1_000;
    let kept =
        level(&reduced[on.start + late..on.end + late], 1_000.0) / level(&plain[on], 1_000.0);
    assert!((0.8..1.2).contains(&kept), "the tone was scaled by {kept}");
    let quieter =
        20.0 * (rms(&plain[off.clone()]) / rms(&reduced[off.start + late..off.end + late])).log10();
    assert!(quieter > 9.0, "the gap went down only {quieter:.1} dB");
}
