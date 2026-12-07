//! Needs a real RTL-SDR plugged in: `cargo test -p engine --features rtlsdr --test rtlsdr_hardware -- --ignored --test-threads=1` (one at a time: they share the radio).

use engine::device;
use messages::{DirectSampling, Frequency, FrequencyCorrection, SampleRate};

#[test]
#[ignore = "needs a radio"]
fn the_front_end_settings_are_accepted_by_a_real_radio() {
    let devices = device::list_devices();
    assert!(!devices.is_empty(), "no radio found");
    let mut open = device::open(&devices[0].id).expect("opens");
    let radio = &mut open.radio;
    println!("tuner: {:?}", radio.tuner_name());
    radio
        .set_sample_rate(SampleRate::from_hz(2_400_000).expect("rate"))
        .expect("rate");
    radio
        .set_center_frequency(Frequency::from_hz(94_200_000).expect("frequency"))
        .expect("tune");

    for ppm in [37, 37, -12, 0] {
        radio
            .set_frequency_correction(FrequencyCorrection::from_ppm(ppm).expect("ppm"))
            .unwrap_or_else(|error| panic!("{ppm} ppm: {error}"));
    }
    // A value already set is not an error, and a retune afterwards works.
    radio
        .set_center_frequency(Frequency::from_hz(94_200_000).expect("frequency"))
        .expect("tune");

    println!("offset on: {:?}", radio.set_offset_tuning(true));
    println!("offset off: {:?}", radio.set_offset_tuning(false));
    println!("bias on: {:?}", radio.set_bias_tee(true));
    println!("bias off: {:?}", radio.set_bias_tee(false));
    for mode in [
        DirectSampling::IBranch,
        DirectSampling::QBranch,
        DirectSampling::Off,
    ] {
        radio
            .set_direct_sampling(mode)
            .unwrap_or_else(|error| panic!("{mode:?}: {error}"));
        radio
            .set_center_frequency(Frequency::from_hz(7_100_000).expect("frequency"))
            .unwrap_or_else(|error| panic!("{mode:?} tune: {error}"));
    }
}

/// Power spectrum of `count` samples from the stream, averaged over a few blocks.
fn spectrum(stream: &mut dyn device::SampleStream, size: usize) -> Vec<f32> {
    use num_complex::Complex32;
    use rustfft::FftPlanner;
    let fft = FftPlanner::<f32>::new().plan_fft_forward(size);
    let mut power = vec![0.0_f32; size];
    let mut blocks = 0;
    let mut kept: Vec<Complex32> = Vec::new();
    let mut skipped = 0;
    stream
        .run(&mut |samples| {
            // The first blocks hold the old tuning.
            skipped += 1;
            if skipped <= 8 {
                return std::ops::ControlFlow::Continue(());
            }
            kept.extend_from_slice(samples);
            while kept.len() >= size && blocks < 24 {
                let mut buffer: Vec<Complex32> = kept.drain(..size).collect();
                fft.process(&mut buffer);
                for (sum, bin) in power.iter_mut().zip(&buffer) {
                    *sum += bin.norm_sqr();
                }
                blocks += 1;
            }
            if blocks >= 24 {
                std::ops::ControlFlow::Break(())
            } else {
                std::ops::ControlFlow::Continue(())
            }
        })
        .expect("streams");
    power
}

#[test]
#[ignore = "needs a radio and a station"]
fn a_correction_moves_what_the_radio_receives() {
    let devices = device::list_devices();
    let open = device::open(&devices[0].id).expect("opens");
    let (mut radio, mut stream) = (open.radio, open.stream);
    radio
        .set_sample_rate(SampleRate::from_hz(2_400_000).expect("rate"))
        .expect("rate");
    let centre = Frequency::from_hz(98_000_000).expect("frequency");
    // The radio keeps its correction between runs, so start from none.
    radio
        .set_frequency_correction(FrequencyCorrection::default())
        .expect("ppm");
    radio.set_center_frequency(centre).expect("tune");
    let size = 1_usize << 16;
    let bin_hz = 2_400_000.0 / f64::from(1_u32 << 16);
    let len = 1_i64 << 16;
    let base = spectrum(stream.as_mut(), size);

    let ppm = 60;
    radio
        .set_frequency_correction(FrequencyCorrection::from_ppm(ppm).expect("ppm"))
        .expect("ppm");
    radio.set_center_frequency(centre).expect("tune");
    let shifted = spectrum(stream.as_mut(), size);

    // Which shift of the second spectrum best matches the first.
    let log = |spectrum: &[f32]| -> Vec<f32> { spectrum.iter().map(|p| (p + 1e-9).ln()).collect() };
    let (a, b) = (log(&base), log(&shifted));
    let best = (-400_i64..=400)
        .max_by(|&x, &y| {
            let score = |shift: i64| -> f64 {
                (500..len - 500)
                    .map(|n| f64::from(a[n as usize]) * f64::from(b[(n + shift) as usize]))
                    .sum()
            };
            score(x).total_cmp(&score(y))
        })
        .expect("a shift");
    radio
        .set_frequency_correction(FrequencyCorrection::default())
        .expect("ppm");
    let expected = 98_000_000.0 * f64::from(ppm) * 1e-6 / bin_hz;
    println!("shift {best} bins, expected about {expected:.0} (either sign)");
    assert!(
        (best.abs() as f64 - expected).abs() < 0.2 * expected,
        "shift {best}"
    );
}

#[test]
#[ignore = "needs a radio"]
fn samples_keep_coming_in_each_direct_sampling_mode() {
    let devices = device::list_devices();
    let open = device::open(&devices[0].id).expect("opens");
    let (mut radio, mut stream) = (open.radio, open.stream);
    radio
        .set_sample_rate(SampleRate::from_hz(2_400_000).expect("rate"))
        .expect("rate");
    for mode in [
        DirectSampling::IBranch,
        DirectSampling::QBranch,
        DirectSampling::Off,
    ] {
        radio.set_direct_sampling(mode).expect("mode");
        radio
            .set_center_frequency(Frequency::from_hz(7_100_000).expect("frequency"))
            .expect("tune");
        let mut count = 0;
        stream
            .run(&mut |samples| {
                count += samples.len();
                if count > 200_000 {
                    std::ops::ControlFlow::Break(())
                } else {
                    std::ops::ControlFlow::Continue(())
                }
            })
            .expect("streams");
        assert!(count > 200_000, "{mode:?}");
    }
}
