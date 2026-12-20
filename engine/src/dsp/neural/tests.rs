use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use num_complex::Complex32;

use super::*;
use crate::dsp::test_util::{noise, real_component, real_tone};

/// A model that answers with what it was given.
#[derive(Debug)]
struct Identity {
    frames: Arc<AtomicUsize>,
}

impl Identity {
    fn new() -> Self {
        Self {
            frames: Arc::new(AtomicUsize::new(0)),
        }
    }
}

impl FrameModel for Identity {
    fn run(
        &mut self,
        spectrum: &[Complex32],
        enhanced: &mut [Complex32],
    ) -> Result<(), ModelError> {
        self.frames.fetch_add(1, Ordering::Relaxed);
        enhanced.copy_from_slice(spectrum);
        Ok(())
    }

    fn delay(&self) -> usize {
        0
    }
}

/// A model that removes everything.
#[derive(Debug)]
struct Mute;

impl FrameModel for Mute {
    fn run(&mut self, _: &[Complex32], enhanced: &mut [Complex32]) -> Result<(), ModelError> {
        enhanced.fill(Complex32::default());
        Ok(())
    }

    fn delay(&self) -> usize {
        0
    }
}

/// A model that always fails, and says it adds a delay of its own.
#[derive(Debug)]
struct Broken;

impl FrameModel for Broken {
    fn run(&mut self, _: &[Complex32], _: &mut [Complex32]) -> Result<(), ModelError> {
        Err(ModelError("on purpose".to_owned()))
    }

    fn delay(&self) -> usize {
        320
    }
}

/// The channel rates the demodulator works at for the usual channels at 2.048 MS/s, and 48 kHz.
const RATES: [u32; 4] = [32_000, 48_000, 51_200, 64_000];

fn identity(rate: u32) -> NeuralDenoiser<Identity> {
    NeuralDenoiser::new(rate, 24.0, Identity::new()).expect("denoiser")
}

fn run(denoiser: &mut impl Denoiser, input: &[f32], block: usize) -> Vec<f32> {
    let mut out = input.to_vec();
    for piece in out.chunks_mut(block) {
        denoiser.process(piece);
    }
    out
}

#[test]
fn the_frame_engine_gives_back_what_it_was_given_one_window_late() {
    let mut engine = FrameEngine::new(Identity::new());
    let input = noise(4_000, 5);
    let out: Vec<f32> = input.iter().map(|&s| engine.push(s)).collect();
    assert_eq!(engine.latency(), FRAME_LEN);
    // Perfect reconstruction: the window and its shift by a hop square to one.
    let late = engine.latency();
    for n in late..input.len() {
        assert!(
            (out[n] - input[n - late]).abs() < 1e-4,
            "sample {n}: {} against {}",
            out[n],
            input[n - late]
        );
    }
    assert!(out[..late].iter().all(|&s| s.abs() < 1e-5));
}

#[test]
fn the_model_is_called_once_a_hop() {
    let model = Identity::new();
    let frames = Arc::clone(&model.frames);
    let mut engine = FrameEngine::new(model);
    for sample in noise(HOP * 50, 1) {
        engine.push(sample);
    }
    // Every hop brings a frame: the first ones hold part silence, and the model sees them too.
    assert_eq!(frames.load(Ordering::Relaxed), 50);
}

#[test]
fn a_tone_goes_through_at_its_own_size_at_every_channel_rate() {
    for rate in RATES {
        let mut denoiser = identity(rate);
        let tone = real_tone(1_000.0, f64::from(rate), 0.5, 0, rate as usize);
        let out = run(&mut denoiser, &tone, 1_000);
        let late = denoiser.latency();
        let settled = &out[rate as usize / 4..];
        let level = real_component(settled, 1_000.0, f64::from(rate)) * 2.0;
        assert!((level - 0.5).abs() < 0.01, "{rate}: {level}");
        assert!(late > 0);
        assert_eq!(denoiser.underruns(), 0);
    }
}

#[test]
fn the_latency_it_reports_is_where_an_impulse_comes_out() {
    for rate in RATES {
        let mut denoiser = identity(rate);
        let mut input = vec![0.0_f32; rate as usize / 2];
        input[2_000] = 1.0;
        let out = run(&mut denoiser, &input, 997);
        let peak = out
            .iter()
            .enumerate()
            .max_by(|a, b| a.1.abs().total_cmp(&b.1.abs()))
            .map(|(n, _)| n)
            .expect("output");
        let expected = 2_000 + denoiser.latency();
        assert!(
            peak.abs_diff(expected) <= 2,
            "{rate}: the peak is at {peak}, the latency says {expected}"
        );
    }
}

#[test]
fn the_most_noise_is_turned_down_by_is_the_amount_asked_for() {
    let rate = 48_000;
    let tone = real_tone(1_000.0, f64::from(rate), 0.5, 0, rate as usize);
    for db in [6.0_f32, 12.0, 24.0] {
        let mut denoiser = NeuralDenoiser::new(rate, db, Mute).expect("denoiser");
        let out = run(&mut denoiser, &tone, 1_000);
        let level = real_component(&out[rate as usize / 4..], 1_000.0, f64::from(rate)) * 2.0;
        let turned_down = 20.0 * (0.5 / level).log10();
        assert!(
            (turned_down - f64::from(db)).abs() < 0.3,
            "{db}: {turned_down}"
        );
    }
    // The amount changes while it runs.
    let mut denoiser = NeuralDenoiser::new(rate, 6.0, Mute).expect("denoiser");
    run(&mut denoiser, &tone[..24_000], 1_000);
    denoiser.set_most_db(24.0);
    let out = run(&mut denoiser, &tone[24_000..], 1_000);
    let level = real_component(&out[12_000..], 1_000.0, f64::from(rate)) * 2.0;
    assert!(level < 0.05, "{level}");
}

#[test]
fn blocks_of_any_size_give_the_same_audio_and_never_run_short() {
    let rate = 51_200;
    let input = noise(rate as usize, 9);
    let mut whole = identity(rate);
    let expected = run(&mut whole, &input, input.len());
    for block in [1, 7, 160, 997, 5_000] {
        let mut denoiser = identity(rate);
        assert_eq!(run(&mut denoiser, &input, block), expected, "block {block}");
        assert_eq!(denoiser.underruns(), 0, "block {block}");
    }
}

#[test]
fn a_model_that_fails_lets_the_audio_through_and_says_so() {
    let rate = 48_000;
    let mut denoiser = NeuralDenoiser::new(rate, 24.0, Broken).expect("denoiser");
    let tone = real_tone(1_000.0, f64::from(rate), 0.5, 0, rate as usize);
    let out = run(&mut denoiser, &tone, 1_000);
    let level = real_component(&out[rate as usize / 2..], 1_000.0, f64::from(rate)) * 2.0;
    assert!((level - 0.5).abs() < 0.02, "{level}");
    assert!(denoiser.failures() > 50);
    // Its delay is part of the latency, so the squelch and gain wait for it.
    assert!(denoiser.latency() > identity(rate).latency() + 600);
}

#[test]
fn a_rate_that_cannot_be_converted_is_refused() {
    assert!(NeuralDenoiser::new(8_000, 12.0, Identity::new()).is_err());
}
