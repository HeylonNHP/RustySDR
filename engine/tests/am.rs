//! AM through the whole demodulator, from made-up signals to audio.

use std::f64::consts::TAU;

use engine::demod::{AUDIO_RATE_HZ, chain::Demodulator};
use messages::{AmDetector, ChannelWidth, DeEmphasis, DemodMode, SampleRate, Squelch, Tone};
use num_complex::Complex32;

const RATE_HZ: u32 = 1_024_000;
/// Where the station is above the radio's centre.
const OFFSET_HZ: i64 = 100_000;
const AUDIO: f64 = AUDIO_RATE_HZ as f64;

const ALL: [AmDetector; 4] = [
    AmDetector::Envelope,
    AmDetector::Synchronous,
    AmDetector::SynchronousUpper,
    AmDetector::SynchronousLower,
];

/// A station: a carrier with tones on it, each a pair of sidebands.
#[derive(Clone, Copy)]
struct Station<'a> {
    carrier: f32,
    /// Frequency and depth of each tone.
    tones: &'a [(f64, f64)],
    /// How far the carrier is from where the receiver listens.
    error_hz: f64,
    /// Extra single tones beside the carrier: frequency from it, and size against it.
    extras: &'a [(f64, f64)],
}

const PLAIN: Station<'static> = Station {
    carrier: 0.3,
    tones: &[(1_000.0, 0.8)],
    error_hz: 0.0,
    extras: &[],
};

impl Station<'_> {
    fn samples(self, from_s: f64, seconds: f64) -> Vec<Complex32> {
        let rate = f64::from(RATE_HZ);
        let first = (from_s * rate) as usize;
        (first..first + (seconds * rate) as usize)
            .map(|n| {
                let t = n as f64 / rate;
                let envelope = 1.0
                    + self
                        .tones
                        .iter()
                        .map(|(hz, depth)| depth * (TAU * hz * t).cos())
                        .sum::<f64>();
                let carrier = TAU * (OFFSET_HZ as f64 + self.error_hz) * t;
                let mut re = envelope * carrier.cos();
                let mut im = envelope * carrier.sin();
                for (hz, size) in self.extras {
                    let angle = carrier + TAU * hz * t;
                    re += size * angle.cos();
                    im += size * angle.sin();
                }
                Complex32::new(re as f32, im as f32) * self.carrier
            })
            .collect()
    }
}

fn demodulator(detector: AmDetector) -> Demodulator {
    let mut demod = Demodulator::new(
        SampleRate::from_hz(RATE_HZ).expect("rate"),
        DemodMode::Am,
        ChannelWidth::AM_10_KHZ,
        // Asked for, and not to be applied.
        DeEmphasis::Us75,
        OFFSET_HZ,
    )
    .expect("demodulator");
    demod.set_am_detector(detector);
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
    for (n, sample) in audio.iter().enumerate() {
        // A Hann window, so a strong tone does not leak into the measure of a weak one.
        let w = 0.5 - 0.5 * (TAU * n as f64 / audio.len() as f64).cos();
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

#[test]
fn every_detector_gives_the_same_tone_at_any_signal_strength() {
    for detector in ALL {
        for carrier in [0.6, 0.002] {
            let station = Station { carrier, ..PLAIN };
            let audio = run(&mut demodulator(detector), &station.samples(0.0, 1.5));
            let tone = level(settled(&audio), 1_000.0);
            // Full modulation is 0.5, so 80% is 0.4.
            assert!(
                (tone - 0.4).abs() < 0.02,
                "{detector:?} at {carrier}: {tone}"
            );
            // Nothing else of any size: no distortion and no steady level.
            let rms = (settled(&audio)
                .iter()
                .map(|s| f64::from(*s).powi(2))
                .sum::<f64>()
                / 24_000.0)
                .sqrt();
            assert!(
                (rms - tone / std::f64::consts::SQRT_2).abs() < 0.01,
                "{detector:?}: rms {rms}"
            );
        }
    }
}

#[test]
fn the_audio_reaches_half_the_width() {
    for detector in ALL {
        let station = Station {
            tones: &[(200.0, 0.3), (4_500.0, 0.3)],
            ..PLAIN
        };
        let audio = run(&mut demodulator(detector), &station.samples(0.0, 1.5));
        for hz in [200.0, 4_500.0] {
            let tone = level(settled(&audio), hz);
            assert!((tone - 0.15).abs() < 0.02, "{detector:?} {hz} Hz: {tone}");
        }
    }
}

#[test]
fn a_synchronous_detector_locks_to_a_carrier_off_frequency_and_says_how_far() {
    for error_hz in [-900.0, 3.0, 400.0] {
        let mut demod = demodulator(AmDetector::Synchronous);
        let station = Station { error_hz, ..PLAIN };
        // A large error takes a few seconds to pull in.
        run(&mut demod, &station.samples(0.0, 6.0));
        let lock = demod.carrier_lock().expect("synchronous");
        assert!(lock.locked, "{error_hz}: {lock:?}");
        assert!(
            (f64::from(lock.offset_hz) - error_hz).abs() < 5.0,
            "{error_hz}: {lock:?}"
        );
    }
    assert!(demodulator(AmDetector::Envelope).carrier_lock().is_none());
}

#[test]
fn without_a_lock_the_envelope_is_heard() {
    // Further off than the loop will follow.
    let mut demod = demodulator(AmDetector::Synchronous);
    let station = Station {
        error_hz: 3_500.0,
        tones: &[(500.0, 0.8)],
        ..PLAIN
    };
    let audio = run(&mut demod, &station.samples(0.0, 1.5));
    assert!(!demod.carrier_lock().expect("synchronous").locked);
    let tone = level(settled(&audio), 500.0);
    assert!((tone - 0.4).abs() < 0.03, "{tone}");
}

#[test]
fn one_sideband_leaves_out_interference_on_the_other() {
    // A whistle 3 kHz above the carrier, with little enough on the carrier that the two
    // together do not exceed full modulation.
    let station = Station {
        tones: &[(1_000.0, 0.4)],
        extras: &[(3_000.0, 0.2)],
        ..PLAIN
    };
    let whistle = |detector| {
        let audio = run(&mut demodulator(detector), &station.samples(0.0, 1.5));
        level(settled(&audio), 3_000.0)
    };
    assert!(whistle(AmDetector::Envelope) > 0.05);
    assert!(whistle(AmDetector::SynchronousUpper) > 0.15);
    let rejected = whistle(AmDetector::SynchronousLower);
    assert!(rejected < 0.002, "{rejected}");
}

#[test]
fn a_transmission_starting_and_stopping_does_not_thump() {
    for detector in ALL {
        let mut demod = demodulator(detector);
        let noise = |seed: u32, seconds: f64| {
            let mut state = seed;
            let mut next = move || {
                state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (state >> 8) as f32 / 16_777_216.0 - 0.5
            };
            (0..(seconds * f64::from(RATE_HZ)) as usize)
                .map(|_| Complex32::new(next(), next()) * 0.002)
                .collect::<Vec<_>>()
        };
        run(&mut demod, &noise(1, 0.5));
        let on = run(&mut demod, &PLAIN.samples(0.5, 0.5));
        let off = run(&mut demod, &noise(2, 0.5));

        // The audio filter may overshoot a step a little; the sound output limits it.
        let peak = on
            .iter()
            .chain(&off)
            .fold(0.0_f32, |most, s| most.max(s.abs()));
        assert!(peak <= 1.2, "{detector:?}: {peak}");
        // Soon after it starts, the tone is there at its proper size and nothing lies under it.
        let early = &on[4_800..9_600];
        let tone = level(early, 1_000.0);
        assert!((tone - 0.4).abs() < 0.04, "{detector:?}: {tone}");
        let mean = early.iter().sum::<f32>() / early.len() as f32;
        assert!(mean.abs() < 0.03, "{detector:?}: a step of {mean}");
    }
}

#[test]
fn squelch_mutes_an_empty_am_channel() {
    let mut demod = demodulator(AmDetector::Envelope);
    demod.set_squelch(Squelch::from_db(-20.0));
    let weak = Station {
        carrier: 0.001,
        ..PLAIN
    };
    let audio = run(&mut demod, &weak.samples(0.0, 1.0));
    assert!(!demod.squelch_open());
    assert!(settled(&audio).iter().all(|s| s.abs() < 1e-3));
}

#[test]
fn the_tone_control_brightens_am_and_off_leaves_it_alone() {
    let station = Station {
        tones: &[(300.0, 0.3), (4_000.0, 0.3)],
        ..PLAIN
    };
    let samples = station.samples(0.0, 1.5);
    let hear = |tone: Option<Tone>| {
        let mut demod = demodulator(AmDetector::Envelope);
        if let Some(tone) = tone {
            demod.set_tone(tone);
        }
        run(&mut demod, &samples)
    };
    let untouched = hear(None);
    let bits = |audio: &[f32]| audio.iter().map(|s| s.to_bits()).collect::<Vec<_>>();
    assert_eq!(bits(&hear(Tone::new(false, 12))), bits(&untouched));

    let bright = hear(Tone::new(true, 12));
    let gained = |hz| level(settled(&bright), hz) / level(settled(&untouched), hz);
    assert!(gained(300.0) < 1.1, "{}", gained(300.0));
    assert!(gained(4_000.0) > 2.4, "{}", gained(4_000.0));
}
