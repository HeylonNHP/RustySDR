//! The real DPDFNet model, against numbers from onnxruntime. These tests need the model file, so
//! they do nothing unless `RUSTYSDR_TEST_MODELS` names a folder that holds `dpdfnet2.onnx`
//! (see `docs/NEURAL_NR_PLAN.md`); the rest of the neural path is tested with fake models.
#![cfg(feature = "neural_nr")]

use engine::dsp::denoiser::Denoiser;
use engine::dsp::neural::{BINS, FrameModel, LoadError, NeuralDenoiser, OnnxModel};
use num_complex::Complex32;

/// The folder the tests were pointed at, if any.
fn folder() -> Option<std::path::PathBuf> {
    let folder = std::path::PathBuf::from(std::env::var_os("RUSTYSDR_TEST_MODELS")?);
    folder.join("dpdfnet2.onnx").is_file().then_some(folder)
}

#[test]
fn a_missing_model_says_where_to_get_it() {
    let empty = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("no_model_here");
    let error = OnnxModel::load(&empty).expect_err("no file");
    assert!(matches!(error, LoadError::Missing { .. }), "{error}");
    let message = error.to_string();
    assert!(
        message.contains("dpdfnet2.onnx") && message.contains("huggingface.co"),
        "{message}"
    );
}

#[test]
fn a_file_that_is_not_a_model_is_refused_not_trusted() {
    let folder = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("junk_model");
    std::fs::create_dir_all(&folder).expect("folder");
    std::fs::write(folder.join("dpdfnet2.onnx"), b"this is not an onnx file").expect("file");
    let error = OnnxModel::load(&folder).expect_err("junk");
    assert!(matches!(error, LoadError::Unreadable { .. }), "{error}");
}

/// Frames of a fixed pseudo-random spectrum, the same as the reference's.
#[test]
fn the_model_matches_onnxruntime_frame_by_frame() {
    let Some(folder) = folder() else { return };
    let mut model = OnnxModel::load(&folder).expect("model");
    let reference = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/data/dpdfnet2_reference.txt"
    ))
    .expect("reference");
    let mut seed = 12_345_u32;
    let mut random = move || {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (seed >> 8) as f32 / 8_388_608.0 - 1.0
    };
    let mut enhanced = vec![Complex32::default(); BINS];
    let mut frames = 0;
    for line in reference.lines().filter(|line| !line.starts_with('#')) {
        let (energy, state) = line.split_once(' ').expect("two numbers");
        let (energy, state): (f64, f64) = (
            energy.parse().expect("energy"),
            state.parse().expect("state"),
        );
        let spectrum: Vec<Complex32> = (0..BINS)
            .map(|_| Complex32::new(random() * 0.05, random() * 0.05))
            .collect();
        model.run(&spectrum, &mut enhanced).expect("frame");
        let found: f64 = enhanced
            .iter()
            .map(|bin| f64::from(bin.re).powi(2) + f64::from(bin.im).powi(2))
            .sum();
        // The answers are tiny (it takes noise for noise), so the energy has a floor.
        assert!(
            (found - energy).abs() <= 1e-9 + 1e-3 * energy,
            "frame {frames}: {found} against {energy}"
        );
        // The state is carried from frame to frame, so a wrong carry would show here.
        let carried = model.state_sum();
        assert!(
            (carried - state).abs() <= 1e-3 * state,
            "frame {frames}: state {carried} against {state}"
        );
        frames += 1;
    }
    assert_eq!(frames, 100);
}

/// Speech in noise through the whole denoiser: it is cleaner, and arrives when it says.
#[test]
fn speech_in_noise_comes_out_cleaner_and_when_the_latency_says() {
    let Some(folder) = folder() else { return };
    let wav = "/usr/share/sounds/alsa/Front_Center.wav";
    let Ok(mut reader) = hound::WavReader::open(wav) else {
        return;
    };
    let spec = reader.spec();
    let rate = spec.sample_rate;
    let speech: Vec<f32> = reader
        .samples::<i16>()
        .step_by(usize::from(spec.channels))
        .map(|sample| f32::from(sample.expect("sample")) / 32_768.0)
        .collect();
    let mut clean = vec![0.0_f32; rate as usize / 2];
    clean.extend(&speech);
    clean.extend(vec![0.0_f32; rate as usize / 2]);
    let loud: Vec<f32> = clean.iter().copied().filter(|s| s.abs() > 0.01).collect();
    let level = (loud.iter().map(|s| s * s).sum::<f32>() / loud.len() as f32).sqrt();
    let mut seed = 1_u32;
    let noisy: Vec<f32> = clean
        .iter()
        .map(|speech| {
            let mut total = 0.0;
            for _ in 0..12 {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                total += (seed >> 8) as f32 / 8_388_608.0 - 1.0;
            }
            // Twelve uniform values: close to a normal one, with a spread of two.
            speech + total * 0.5 * level * 0.3162
        })
        .collect();
    let mut denoiser = NeuralDenoiser::new(rate, 24.0, OnnxModel::load(&folder).expect("model"))
        .expect("denoiser");
    let mut out = noisy.clone();
    for block in out.chunks_mut(1_000) {
        denoiser.process(block);
    }
    let latency = denoiser.latency();
    let error = |signal: &[f32]| -> f64 {
        let n = clean.len() - latency;
        signal[latency..latency + n]
            .iter()
            .zip(&clean[..n])
            .map(|(a, b)| f64::from(a - b).powi(2))
            .sum::<f64>()
    };
    let before = error(&{
        let mut shifted = vec![0.0; latency];
        shifted.extend(&noisy);
        shifted
    });
    let after = error(&out);
    assert!(
        after < before * 0.5,
        "the error went from {before} to {after}"
    );
    // Where the output matches the speech best.
    let best = (0..latency * 2)
        .max_by(|&a, &b| {
            let at = |lag: usize| -> f64 {
                out[lag..]
                    .iter()
                    .zip(&clean)
                    .take(clean.len() - lag)
                    .map(|(a, b)| f64::from(a * b))
                    .sum()
            };
            at(a).total_cmp(&at(b))
        })
        .expect("lags");
    let tolerance = (rate / 100) as usize;
    assert!(
        best.abs_diff(latency) <= tolerance,
        "best {best}, latency {latency}"
    );
    assert_eq!(denoiser.underruns(), 0);
    assert_eq!(denoiser.failures(), 0);
}

/// The neural method inside the receive chain: it builds, runs and gives audio.
#[test]
fn the_receive_chain_runs_with_the_neural_method() {
    use engine::demod::{ModelFolder, chain::Demodulator};
    use messages::{ChannelWidth, DeEmphasis, DemodMode, NoiseMethod, NoiseReduction, SampleRate};
    let Some(folder) = folder() else { return };
    let rate = SampleRate::from_hz(2_048_000).expect("rate");
    let mut demod = Demodulator::new(
        rate,
        DemodMode::FmNarrow,
        ChannelWidth::NARROW_12_5_KHZ,
        DeEmphasis::Off,
        0,
    )
    .expect("demodulator");
    demod.set_model_folder(ModelFolder::new(folder));
    let reduction = NoiseReduction::new(true, 18)
        .expect("amount")
        .with_method(NoiseMethod::Neural);
    demod.set_noise_reduction(reduction).expect("neural");
    let mut audio = Vec::new();
    for _ in 0..20 {
        demod.process(&vec![Complex32::new(1.0, 0.0); 65_536], &mut audio);
    }
    assert!(!audio.is_empty() && audio.iter().all(|sample| sample.is_finite()));
}

#[test]
fn a_resting_model_costs_little_and_cleans_speech_as_well_when_it_wakes() {
    let Some(folder) = folder() else { return };
    let wav = "/usr/share/sounds/alsa/Front_Center.wav";
    let Ok(mut reader) = hound::WavReader::open(wav) else {
        return;
    };
    let spec = reader.spec();
    let rate = spec.sample_rate;
    let speech: Vec<f32> = reader
        .samples::<i16>()
        .step_by(usize::from(spec.channels))
        .map(|sample| f32::from(sample.expect("sample")) / 32_768.0)
        .collect();
    let loud: Vec<f32> = speech.iter().copied().filter(|s| s.abs() > 0.01).collect();
    let level = (loud.iter().map(|s| s * s).sum::<f32>() / loud.len() as f32).sqrt();
    let mut seed = 7_u32;
    let mut hiss = |len: usize| -> Vec<f32> {
        (0..len)
            .map(|_| {
                let mut total = 0.0;
                for _ in 0..12 {
                    seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    total += (seed >> 8) as f32 / 8_388_608.0 - 1.0;
                }
                total * 0.5 * level * 0.3162
            })
            .collect()
    };
    let gap = hiss(rate as usize * 2);
    let noise_with_speech: Vec<f32> = speech
        .iter()
        .zip(hiss(speech.len()))
        .map(|(s, n)| s + n)
        .collect();
    let new = || {
        NeuralDenoiser::new(rate, 24.0, OnnxModel::load(&folder).expect("model")).expect("denoiser")
    };
    let feed = |denoiser: &mut NeuralDenoiser<OnnxModel>, input: &[f32]| -> Vec<f32> {
        let mut out = input.to_vec();
        for block in out.chunks_mut(1_000) {
            denoiser.process(block);
        }
        out
    };

    let mut awake = new();
    let started = std::time::Instant::now();
    feed(&mut awake, &gap);
    let awake_time = started.elapsed();

    let mut resting = new();
    resting.set_resting(true);
    let started = std::time::Instant::now();
    feed(&mut resting, &gap);
    let rest_time = started.elapsed();
    assert!(
        rest_time * 4 < awake_time,
        "resting took {rest_time:?}, awake {awake_time:?}"
    );
    assert!(resting.spared() > 150);

    // Waking just before the speech: the result is nearly as clean as a model that never rested.
    resting.set_resting(false);
    let after_rest = feed(&mut resting, &noise_with_speech);
    let latency = resting.latency();
    let error = |signal: &[f32]| -> f64 {
        let n = speech.len() - latency;
        signal[latency..latency + n]
            .iter()
            .zip(&speech[..n])
            .map(|(a, b)| f64::from(a - b).powi(2))
            .sum()
    };
    let before = error(&{
        let mut shifted = vec![0.0; latency];
        shifted.extend(&noise_with_speech);
        shifted
    });
    assert!(
        error(&after_rest) < before * 0.5,
        "the error went from {before} to {}",
        error(&after_rest)
    );
    assert_eq!(resting.underruns(), 0);
    assert_eq!(resting.failures(), 0);
}
