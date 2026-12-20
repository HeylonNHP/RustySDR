//! Wide-FM stereo through the whole demodulator, on made-up stations: a stereo multiplex
//! frequency modulated on a carrier, with noise at a known carrier-to-noise ratio.

use std::f64::consts::TAU;

use engine::demod::chain::Demodulator;
use messages::{
    ChannelWidth, DeEmphasis, DemodMode, SampleRate, Squelch, StereoMode, StereoThreshold, ZeroTail,
};
use num_complex::Complex32;

const RATE_HZ: u32 = 1_024_000;
const DIAL_HZ: f64 = 100_000.0;
const AUDIO: f64 = 48_000.0;
const WIDTH_HZ: u32 = 200_000;
/// The noise is counted in this bandwidth, the channel's.
const NOISE_BAND_HZ: f64 = 200_000.0;

/// A noisy generator that makes the same numbers every time.
struct Noise(u64);

impl Noise {
    fn uniform(&mut self) -> f64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        ((self.0 >> 11) as f64 + 0.5) / (1_u64 << 53) as f64
    }
}

/// A stereo station of `seconds` whose left channel carries a tone and whose right is silent,
/// or with `pilot` off, a mono one; with noise `cnr_db` below the carrier in the channel. `None`
/// is no noise.
fn station(left_hz: f64, pilot: bool, cnr_db: Option<f64>, seconds: f64) -> Vec<Complex32> {
    station_with(left_hz, 0.5, pilot, cnr_db, seconds)
}

/// A stereo station whose left tone has amplitude `level` of full swing.
fn station_scaled(level: f64, cnr_db: Option<f64>, seconds: f64) -> Vec<Complex32> {
    station_with(1_000.0, level, true, cnr_db, seconds)
}

fn station_with(
    left_hz: f64,
    level: f64,
    pilot: bool,
    cnr_db: Option<f64>,
    seconds: f64,
) -> Vec<Complex32> {
    let rate = f64::from(RATE_HZ);
    let mut noise = Noise(0x2545_f491_4f6c_dd1d);
    let sigma = cnr_db.map_or(0.0, |cnr| {
        // Complex noise power over the whole capture band that is `cnr` below a unit carrier in
        // the channel.
        (rate / NOISE_BAND_HZ / 10.0_f64.powf(cnr / 10.0)).sqrt()
    });
    let mut phase = 0.0_f64;
    (0..(seconds * rate) as usize)
        .map(|n| {
            let t = n as f64 / rate;
            let left = level * (TAU * left_hz * t).sin();
            let w = TAU * 19_000.0 * t;
            let mpx = if pilot {
                // Right is silent: sum and difference are both half of the left.
                0.9 * (left / 2.0 + left / 2.0 * (2.0 * w).sin()) + 0.1 * w.sin()
            } else {
                0.9 * left
            };
            phase += TAU * (DIAL_HZ + 75_000.0 * mpx) / rate;
            let radius = sigma * (-(noise.uniform().ln())).sqrt();
            let angle = TAU * noise.uniform();
            Complex32::new(
                (phase.cos() + radius * angle.cos()) as f32,
                (phase.sin() + radius * angle.sin()) as f32,
            )
        })
        .collect()
}

fn demodulator(mode: StereoMode, threshold: u8) -> Demodulator {
    let mut demod = Demodulator::new(
        SampleRate::from_hz(RATE_HZ).expect("rate"),
        DemodMode::FmWide,
        ChannelWidth::from_hz(WIDTH_HZ).expect("width"),
        DeEmphasis::Off,
        DIAL_HZ as i64,
    )
    .expect("demodulator");
    demod.set_stereo(mode, StereoThreshold::new(threshold).expect("threshold"));
    demod
}

/// What came out: the left and right audio, and the blend at the end.
fn run(demod: &mut Demodulator, samples: &[Complex32]) -> (Vec<f32>, Vec<f32>, f32) {
    let (mut left, mut right) = (Vec::new(), Vec::new());
    for block in samples.chunks(16_384) {
        let before = left.len();
        demod.process(block, &mut left);
        if demod.right().is_empty() {
            right.extend_from_slice(&left[before..]);
        } else {
            right.extend_from_slice(demod.right());
        }
    }
    (left, right, demod.stereo_blend().expect("wide FM"))
}

fn rms(audio: &[f32]) -> f64 {
    (audio.iter().map(|&s| f64::from(s).powi(2)).sum::<f64>() / audio.len() as f64).sqrt()
}

fn last_second(audio: &[f32]) -> &[f32] {
    &audio[audio.len() - AUDIO as usize..]
}

#[test]
fn a_strong_stereo_station_comes_out_in_stereo_in_forced_and_auto() {
    let samples = station(1_000.0, true, None, 5.0);
    for mode in [StereoMode::Stereo, StereoMode::Auto] {
        let mut demod = demodulator(mode, 22);
        let (left, right, blend) = run(&mut demod, &samples);
        let (l, r) = (rms(last_second(&left)), rms(last_second(&right)));
        assert!(blend > 0.99, "{mode:?}: {blend}");
        assert!(l > 0.25 && r < l * 0.03, "{mode:?}: left {l}, right {r}");
    }
}

#[test]
fn mono_mode_gives_the_same_on_both_sides() {
    let samples = station(1_000.0, true, None, 2.0);
    let mut demod = demodulator(StereoMode::Mono, 22);
    let (left, right, blend) = run(&mut demod, &samples);
    assert_eq!(left, right);
    assert!(blend.abs() <= 0.0);
    // The sum of the channels only: the station's left tone at half.
    assert!(rms(last_second(&left)) > 0.1);
}

#[test]
fn a_mono_station_is_mono_in_every_mode() {
    let samples = station(1_000.0, false, None, 3.0);
    for mode in [StereoMode::Stereo, StereoMode::Auto] {
        let mut demod = demodulator(mode, 22);
        let (left, right, blend) = run(&mut demod, &samples);
        assert_eq!(left, right, "{mode:?}");
        assert!(blend.abs() <= 0.0, "{mode:?}");
        assert!(rms(last_second(&left)) > 0.3, "{mode:?}");
    }
}

#[test]
#[ignore = "prints figures to calibrate the carrier-to-noise estimate"]
fn measure_the_blend_against_the_carrier_to_noise_ratio() {
    for cnr in [
        8.0, 10.0, 12.0, 14.0, 16.0, 18.0, 20.0, 22.0, 25.0, 28.0, 32.0,
    ] {
        let samples = station(1_000.0, true, Some(cnr), 5.0);
        let mut demod = demodulator(StereoMode::Auto, 22);
        let (_, _, blend) = run(&mut demod, &samples);
        println!("CNR {cnr} dB: blend {blend:.3}");
    }
}

#[test]
fn automatic_stereo_follows_the_signal_and_the_threshold() {
    let blend = |cnr: f64, threshold: u8| {
        let samples = station(1_000.0, true, Some(cnr), 5.0);
        let mut demod = demodulator(StereoMode::Auto, threshold);
        run(&mut demod, &samples).2
    };
    assert!(blend(30.0, 22) > 0.99);
    assert!(blend(12.0, 22) < 0.02);
    let middle = blend(19.0, 22);
    assert!(middle > 0.1 && middle < 0.9, "{middle}");
    // The same signal needs a higher bar to be called good, or a lower one.
    assert!(blend(24.0, 30) < 0.3);
    assert!(blend(15.0, 14) > 0.9);
}

#[test]
fn moving_the_threshold_while_it_runs_moves_the_blend() {
    let samples = station(1_000.0, true, Some(24.0), 8.0);
    let mut demod = demodulator(StereoMode::Auto, 22);
    let (first, second) = samples.split_at(samples.len() * 5 / 8);
    let (_, _, before) = run(&mut demod, first);
    demod.set_stereo_threshold(StereoThreshold::new(35).expect("threshold"));
    let (_, _, after) = run(&mut demod, second);
    assert!(before > 0.99 && after < 0.2, "{before} then {after}");
}

#[test]
fn with_the_zero_tail_both_channels_are_silent_together_after_the_station_stops() {
    // A stereo station for two seconds, then only noise: the same generator at a carrier
    // 15 dB below the noise, turned down to be well under the squelch.
    let mut samples = station(1_000.0, true, Some(40.0), 2.0);
    samples.extend(
        station(1_000.0, true, Some(-15.0), 2.0)
            .iter()
            .map(|s| s * 0.001),
    );
    let mut demod = demodulator(StereoMode::Stereo, 22);
    demod.set_zero_tail(ZeroTail::new(true, 250, 10).expect("tail"));
    demod.set_squelch(Squelch::from_db(-35.0));
    let delay = demod.zero_tail_delay();
    let (left, right, _) = run(&mut demod, &samples);
    let from = (2.0 * AUDIO) as usize + delay;
    assert!(left.len() > from + 4_800);
    assert!(left[from..].iter().all(|s| s.abs() <= 0.0), "left");
    assert!(right[from..].iter().all(|s| s.abs() <= 0.0), "right");
    // And it was heard before.
    assert!(rms(&left[(1.5 * AUDIO) as usize + delay..(1.9 * AUDIO) as usize + delay]) > 0.2);
}

#[test]
fn it_builds_for_every_rate_the_radio_offers_and_both_usual_audio_rates() {
    for rate_hz in [
        1_024_000, 1_536_000, 1_920_000, 2_048_000, 2_400_000, 2_560_000, 2_880_000, 3_200_000,
    ] {
        for audio_hz in [48_000, 44_100] {
            for width_hz in [200_000, 150_000] {
                let mut demod = Demodulator::with_output_rate(
                    SampleRate::from_hz(rate_hz).expect("rate"),
                    DemodMode::FmWide,
                    ChannelWidth::from_hz(width_hz).expect("width"),
                    DeEmphasis::Off,
                    0,
                    audio_hz,
                )
                .expect("mono builds");
                demod.set_stereo(StereoMode::Auto, StereoThreshold::default());
                let mut audio = Vec::new();
                demod.process(&vec![Complex32::new(1.0, 0.0); 65_536], &mut audio);
                assert!(
                    !audio.is_empty() && demod.right().len() == audio.len(),
                    "{rate_hz} Hz to {audio_hz} Hz at {width_hz} Hz wide"
                );
            }
        }
    }
}

#[test]
fn a_channel_too_narrow_for_the_difference_signal_is_mono() {
    let mut demod = Demodulator::new(
        SampleRate::from_hz(RATE_HZ).expect("rate"),
        DemodMode::FmWide,
        ChannelWidth::from_hz(120_000).expect("width"),
        DeEmphasis::Off,
        0,
    )
    .expect("demodulator");
    demod.set_stereo(StereoMode::Auto, StereoThreshold::default());
    let mut audio = Vec::new();
    demod.process(&vec![Complex32::new(1.0, 0.0); 65_536], &mut audio);
    assert_eq!(demod.right(), [0.0_f32; 0]);
    assert!(demod.stereo_blend().is_some_and(|blend| blend.abs() <= 0.0));
}

#[test]
fn a_new_station_after_tuning_starts_in_mono() {
    let samples = station(1_000.0, true, None, 4.0);
    let mut demod = demodulator(StereoMode::Stereo, 22);
    let (_, _, blend) = run(&mut demod, &samples);
    assert!(blend > 0.99);
    demod.set_offset(DIAL_HZ as i64 + 200_000).expect("offset");
    let mut audio = Vec::new();
    demod.process(&samples[..4_096], &mut audio);
    assert!(demod.stereo_blend().is_some_and(|blend| blend < 0.2));
}

#[test]
fn the_programme_loudness_does_not_change_the_blend() {
    let blend_for = |level: f64| {
        let samples: Vec<Complex32> = station_scaled(level, Some(19.0), 5.0);
        let mut demod = demodulator(StereoMode::Auto, 22);
        run(&mut demod, &samples).2
    };
    let (quiet, loud) = (blend_for(0.1), blend_for(0.9));
    assert!((quiet - loud).abs() < 0.15, "quiet {quiet}, loud {loud}");
}

#[test]
fn the_size_of_the_blocks_makes_no_difference() {
    let samples = station(1_000.0, true, Some(24.0), 3.0);
    let feed = |size: usize| {
        let mut demod = demodulator(StereoMode::Auto, 22);
        let (mut left, mut right) = (Vec::new(), Vec::new());
        for block in samples.chunks(size) {
            let before = left.len();
            demod.process(block, &mut left);
            if demod.right().is_empty() {
                right.extend_from_slice(&left[before..]);
            } else {
                right.extend_from_slice(demod.right());
            }
        }
        (left, right)
    };
    let (a_left, a_right) = feed(1_000);
    let (b_left, b_right) = feed(16_384);
    let n = a_left.len().min(b_left.len());
    assert!(n > 100_000);
    let worst = |a: &[f32], b: &[f32]| {
        a[..n]
            .iter()
            .zip(&b[..n])
            .map(|(x, y)| (x - y).abs())
            .fold(0.0_f32, f32::max)
    };
    // The lock and blend target are decided once per block, so the block size moves them a
    // little (0.010 on a signal of 0.5 here, about -34 dB, with the 25 ms fade), never by a step.
    assert!(worst(&a_left, &b_left) < 0.02, "left");
    assert!(worst(&a_right, &b_right) < 0.02, "right");
}

#[test]
fn moving_the_threshold_makes_no_click() {
    let samples = station(1_000.0, true, Some(24.0), 8.0);
    let mut demod = demodulator(StereoMode::Auto, 22);
    let (first, second) = samples.split_at(samples.len() * 5 / 8);
    let (left, right, _) = run(&mut demod, first);
    let steady = |audio: &[f32]| {
        audio[audio.len() - 24_000..]
            .windows(2)
            .map(|w| (w[1] - w[0]).abs())
            .fold(0.0_f32, f32::max)
    };
    let (steady_left, steady_right) = (steady(&left), steady(&right));
    demod.set_stereo_threshold(StereoThreshold::new(35).expect("threshold"));
    let (after_left, after_right, _) = run(&mut demod, second);
    let worst = |audio: &[f32]| {
        audio
            .windows(2)
            .map(|w| (w[1] - w[0]).abs())
            .fold(0.0_f32, f32::max)
    };
    assert!(worst(&after_left) < steady_left * 1.5 + 0.01, "left");
    assert!(worst(&after_right) < steady_right * 1.5 + 0.01, "right");
}

#[test]
fn the_click_suppressor_can_be_turned_off_and_back_on() {
    // A strong station with a burst of noise in the middle, as a weak one makes clicks.
    let mut samples = station(1_000.0, false, None, 1.0);
    let at = samples.len() / 2;
    for sample in &mut samples[at..at + 3] {
        *sample = -*sample;
    }
    let loudest = |on: bool| {
        let mut demod = demodulator(StereoMode::Mono, 22);
        demod.set_click_suppressor(on);
        let (left, _, _) = run(&mut demod, &samples);
        left[left.len() / 4..]
            .iter()
            .fold(0.0_f32, |worst, s| worst.max(s.abs()))
    };
    let (off, on) = (loudest(false), loudest(true));
    assert!(on <= off, "on {on}, off {off}");
}
