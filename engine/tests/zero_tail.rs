//! The zero-tail squelch through the whole demodulator: a transmission that stops, in every
//! mode, over made-up noise.

use std::f64::consts::TAU;

use engine::demod::chain::Demodulator;
use messages::{ChannelWidth, DeEmphasis, DemodMode, SampleRate, Squelch, Tone, ZeroTail};
use num_complex::Complex32;

const RATE_HZ: u32 = 1_024_000;
/// Where the station is above the radio's centre.
const DIAL_HZ: f64 = 100_000.0;
const AUDIO: f64 = 48_000.0;
const HOLD_S: f64 = 0.25;

const MODES: [(DemodMode, u32); 5] = [
    (DemodMode::FmWide, 200_000),
    (DemodMode::FmNarrow, 12_500),
    (DemodMode::Am, 10_000),
    (DemodMode::SsbUpper, 2_700),
    (DemodMode::SsbLower, 2_700),
];

/// Noise throughout, with a transmission modulated by a 1 kHz tone while `on` says.
fn signal(mode: DemodMode, on: &[(f64, f64)], seconds: f64) -> Vec<Complex32> {
    let rate = f64::from(RATE_HZ);
    // The same noise every time.
    let mut state = 0x2545_f491_4f6c_dd1d_u64;
    let mut uniform = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state >> 11) as f64 / (1_u64 << 53) as f64
    };
    (0..(seconds * rate) as usize)
        .map(|n| {
            let t = n as f64 / rate;
            let radius = 0.02 * (-2.0 * (1.0 - uniform()).ln()).sqrt();
            let angle = TAU * uniform();
            let (mut re, mut im) = (radius * angle.cos(), radius * angle.sin());
            if on.iter().any(|&(from, to)| t >= from && t < to) {
                let carrier = TAU * DIAL_HZ * t;
                let tone = (TAU * 1_000.0 * t).sin();
                let (size, phase) = match mode {
                    DemodMode::FmWide => (0.5, carrier + 50.0 * tone),
                    DemodMode::FmNarrow => (0.5, carrier + 1.5 * tone),
                    DemodMode::Am => (0.4 * (1.0 + 0.5 * tone), carrier),
                    DemodMode::SsbUpper => (0.4, carrier + TAU * 1_000.0 * t),
                    DemodMode::SsbLower => (0.4, carrier - TAU * 1_000.0 * t),
                };
                re += size * phase.cos();
                im += size * phase.sin();
            }
            Complex32::new(re as f32, im as f32)
        })
        .collect()
}

fn demodulator(mode: DemodMode, width: u32, zero_tail: bool) -> Demodulator {
    let mut demod = Demodulator::new(
        SampleRate::from_hz(RATE_HZ).expect("rate"),
        mode,
        ChannelWidth::from_hz(width).expect("width"),
        DeEmphasis::Us50,
        DIAL_HZ as i64,
    )
    .expect("demodulator");
    // A tone control, which must not leave anything ringing after the cut.
    demod.set_tone(Tone::new(true, 12).expect("tone"));
    demod.set_zero_tail(ZeroTail::new(zero_tail, (HOLD_S * 1e3) as u16).expect("tail"));
    demod.set_squelch(Squelch::from_db(-22.0));
    demod
}

fn run(demod: &mut Demodulator, samples: &[Complex32]) -> Vec<f32> {
    let mut audio = Vec::new();
    for block in samples.chunks(16_384) {
        demod.process(block, &mut audio);
    }
    audio
}

fn at(seconds: f64) -> usize {
    (seconds * AUDIO).round() as usize
}

fn peak(audio: &[f32]) -> f32 {
    audio.iter().fold(0.0, |most, s| most.max(s.abs()))
}

#[test]
fn nothing_at_all_is_heard_from_the_moment_the_signal_is_lost() {
    for (mode, width) in MODES {
        let samples = signal(mode, &[(0.5, 1.5)], 2.5);
        let mut demod = demodulator(mode, width, true);
        let delay = demod.zero_tail_delay();
        assert!(
            delay > at(HOLD_S) && delay < at(HOLD_S + 0.04),
            "{mode:?}: {delay}"
        );
        let audio = run(&mut demod, &samples);
        let after = &audio[at(1.5) + delay..];
        assert!(after.len() > at(0.5));
        assert_eq!(peak(after), 0.0, "{mode:?}");
        // The transmission itself is there, up to a little before its end, and from its start.
        for (from, to) in [(1.45, 1.46), (0.52, 0.55)] {
            let heard = peak(&audio[at(from) + delay..at(to) + delay]);
            assert!(heard > 0.01, "{mode:?} at {from}: {heard}");
        }
        // Before it, with only noise, silence.
        assert_eq!(peak(&audio[..at(0.49) + delay]), 0.0, "{mode:?}");
        assert!(!demod.squelch_open(), "{mode:?}");
    }
}

#[test]
fn nor_with_the_threshold_only_just_above_the_noise() {
    // The channel filter's ringing stays above a low threshold for longer. These are about
    // 10 dB above each channel's noise.
    for ((mode, width), threshold) in MODES.into_iter().zip([-28.0, -40.0, -41.0, -47.0, -47.0]) {
        let samples = signal(mode, &[(0.5, 1.5)], 2.5);
        let mut demod = demodulator(mode, width, true);
        demod.set_squelch(Squelch::from_db(threshold));
        let delay = demod.zero_tail_delay();
        let audio = run(&mut demod, &samples);
        assert_eq!(peak(&audio[at(1.5) + delay..]), 0.0, "{mode:?}");
        assert_eq!(peak(&audio[..at(0.47) + delay]), 0.0, "{mode:?}");
        assert!(peak(&audio[at(1.45) + delay..at(1.46) + delay]) > 0.01);
    }
}

#[test]
fn a_dropout_shorter_than_the_hold_is_played_through_and_a_longer_one_is_not() {
    for (mode, width) in MODES {
        let samples = signal(mode, &[(0.2, 0.7), (0.85, 1.3), (1.9, 2.3)], 3.0);
        let mut demod = demodulator(mode, width, true);
        let delay = demod.zero_tail_delay();
        let audio = run(&mut demod, &samples);
        // Not exactly silent anywhere across the short one: the gate stayed open.
        let short = &audio[at(0.69) + delay..at(0.86) + delay];
        assert!(short.chunks(480).all(|piece| peak(piece) > 0.0), "{mode:?}");
        assert_eq!(
            peak(&audio[at(1.3) + delay..at(1.89) + delay]),
            0.0,
            "{mode:?}"
        );
        assert!(peak(&audio[at(1.95) + delay..at(2.0) + delay]) > 0.01);
    }
}

#[test]
fn the_ordinary_squelch_lets_the_noise_after_a_transmission_through() {
    // So that the test above is known to be looking at something.
    let samples = signal(DemodMode::FmNarrow, &[(0.5, 1.5)], 2.5);
    let mut demod = demodulator(DemodMode::FmNarrow, 12_500, false);
    assert_eq!(demod.zero_tail_delay(), 0);
    let audio = run(&mut demod, &samples);
    assert!(peak(&audio[at(1.51)..at(1.53)]) > 0.1);
}

#[test]
fn tuning_drops_what_is_waiting() {
    let samples = signal(DemodMode::FmNarrow, &[(0.0, 1.0)], 1.0);
    let mut demod = demodulator(DemodMode::FmNarrow, 12_500, true);
    let delay = demod.zero_tail_delay();
    run(&mut demod, &samples);
    demod.set_offset(DIAL_HZ as i64 + 50_000).expect("offset");
    // The new channel holds only noise: none of the old one's audio is played after all.
    let audio = run(&mut demod, &samples);
    assert!(audio.len() > delay);
    assert_eq!(peak(&audio), 0.0);
}
