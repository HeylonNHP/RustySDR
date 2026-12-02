//! Tests of the signal sources through their public interface.
//!
//! The ignored tests need one radio: run them with `--ignored --test-threads=1`.

use std::f32::consts::TAU;
use std::ops::ControlFlow;

use engine::device::{self, BLOCK_SAMPLES, DeviceError, OpenRadio, file, synthetic};
use messages::{Frequency, SampleRate};
use num_complex::Complex32;

const RATE: u32 = 2_048_000;

fn hz(hz: u64) -> Frequency {
    Frequency::from_hz(hz).expect("non-zero frequency")
}

fn rate() -> SampleRate {
    SampleRate::from_hz(RATE).expect("non-zero rate")
}

/// Read `blocks` blocks from a source.
fn read(open: &mut OpenRadio, blocks: usize) -> Vec<Complex32> {
    let mut out = Vec::new();
    let mut seen = 0;
    open.stream
        .run(&mut |block| {
            out.extend_from_slice(block);
            seen += 1;
            if seen < blocks {
                ControlFlow::Continue(())
            } else {
                ControlFlow::Break(())
            }
        })
        .expect("stream");
    out
}

/// Instantaneous frequency in hertz between neighbouring samples.
fn frequencies(samples: &[Complex32]) -> Vec<f32> {
    samples
        .windows(2)
        .map(|pair| (pair[1] * pair[0].conj()).arg() * RATE as f32 / TAU)
        .collect()
}

#[test]
fn synthetic_station_has_the_requested_offset_deviation_and_tone() {
    for deviation_hz in [75_000.0, 5_000.0] {
        let station = synthetic::Station {
            frequency: hz(100_200_000),
            tone_hz: 1_000.0,
            deviation_hz,
        };
        let mut open = synthetic::open(station, hz(100_000_000), rate(), false);
        // 8 blocks are 128 ms, or 128 cycles of the tone.
        let freq = frequencies(&read(&mut open, 8));

        let mean = freq.iter().sum::<f32>() / freq.len() as f32;
        assert!((mean - 200_000.0).abs() < 500.0, "offset {mean}");
        let peak = freq
            .iter()
            .fold(0.0_f32, |max, f| max.max((f - mean).abs()));
        assert!(
            (peak - deviation_hz).abs() < 0.05 * deviation_hz,
            "deviation {peak}"
        );
        let rises = freq
            .windows(2)
            .filter(|w| w[0] < mean && w[1] >= mean)
            .count();
        assert!((127..=129).contains(&rises), "tone cycles {rises}");
    }
}

#[test]
fn retuning_a_synthetic_source_moves_the_station() {
    let station = synthetic::Station {
        frequency: hz(100_200_000),
        tone_hz: 1_000.0,
        deviation_hz: 0.0,
    };
    let mut open = synthetic::open(station, hz(100_000_000), rate(), false);
    open.radio
        .set_center_frequency(hz(100_300_000))
        .expect("retune");
    let freq = frequencies(&read(&mut open, 1));
    assert!(
        (freq[100] + 100_000.0).abs() < 100.0,
        "offset {}",
        freq[100]
    );
}

#[test]
fn a_stop_handle_ends_the_stream() {
    let station = synthetic::Station {
        frequency: hz(100_000_000),
        tone_hz: 1_000.0,
        deviation_hz: 75_000.0,
    };
    let mut open = synthetic::open(station, hz(100_000_000), rate(), true);
    let handle = open.stream.stop_handle();
    let reader = std::thread::spawn(move || open.stream.run(&mut |_| ControlFlow::Continue(())));
    std::thread::sleep(std::time::Duration::from_millis(50));
    handle.stop();
    reader.join().expect("join").expect("stream");
}

#[test]
fn a_recording_is_replayed_to_its_end() {
    let path = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("tone.cu8");
    let samples = BLOCK_SAMPLES + 10;
    std::fs::write(&path, vec![255_u8; samples * 2]).expect("write recording");
    let mut open = file::open(&path, rate(), false).expect("open recording");
    let out = read(&mut open, usize::MAX);
    assert_eq!(out.len(), samples);
    assert_eq!(out[samples - 1], Complex32::new(1.0, 1.0));
    assert!(matches!(
        open.radio.set_center_frequency(hz(1)),
        Err(DeviceError::Unsupported(_))
    ));
}

#[test]
fn a_missing_recording_is_an_error() {
    let error = file::open(std::path::Path::new("/no/such/file"), rate(), false).unwrap_err();
    assert!(matches!(error, DeviceError::Io(_)));
}

/// Needs a real radio, so CI only compiles it. Run with
/// `cargo test -p engine --features rtlsdr -- --ignored --test-threads=1`.
#[test]
#[ignore = "needs an RTL-SDR"]
fn radio_delivers_samples_at_its_rate_and_a_second_open_is_busy() {
    let devices = device::list_devices();
    let id = device::only_device(&devices)
        .expect("exactly one radio")
        .id
        .clone();
    let mut open = device::open(&id).expect("open");
    assert!(matches!(device::open(&id), Err(DeviceError::Busy { .. })));
    open.radio.set_sample_rate(rate()).expect("sample rate");
    open.radio
        .set_center_frequency(hz(100_000_000))
        .expect("tune");
    assert!(open.radio.gains().len() > 1);
    for on in [true, false] {
        open.radio.set_tuner_agc(on).expect("tuner AGC");
        open.radio.set_rtl_agc(on).expect("RTL AGC");
    }
    open.radio.set_gain(open.radio.gains()[5]).expect("gain");

    // Skip the first block, then time about two seconds. Run twice to check restarting.
    for _ in 0..2 {
        let mut count = 0_usize;
        let mut started = None;
        open.stream
            .run(&mut |block| {
                let Some(start) = started else {
                    started = Some(std::time::Instant::now());
                    return ControlFlow::Continue(());
                };
                count += block.len();
                if std::time::Instant::elapsed(&start).as_secs() < 2 {
                    ControlFlow::Continue(())
                } else {
                    ControlFlow::Break(())
                }
            })
            .expect("stream");
        let seconds = started.expect("data arrived").elapsed().as_secs_f64();
        let measured = count as f64 / seconds;
        assert!(
            (measured - f64::from(RATE)).abs() < 0.02 * f64::from(RATE),
            "measured {measured} samples per second"
        );
        println!("measured {measured:.0} samples per second");
    }
}

/// How the engine uses a radio: stream on one thread, change settings and stop from another.
#[test]
#[ignore = "needs an RTL-SDR"]
fn radio_can_be_retuned_and_stopped_from_another_thread() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, mpsc};
    use std::time::Duration;

    let devices = device::list_devices();
    let id = device::only_device(&devices)
        .expect("exactly one radio")
        .id
        .clone();
    let OpenRadio {
        mut radio,
        mut stream,
    } = device::open(&id).expect("open");
    radio.set_sample_rate(rate()).expect("sample rate");
    radio.set_center_frequency(hz(100_000_000)).expect("tune");

    let stop = stream.stop_handle();
    let blocks = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&blocks);
    let (done, finished) = mpsc::channel();
    let reader = std::thread::spawn(move || {
        let result = stream.run(&mut |_| {
            counted.fetch_add(1, Ordering::SeqCst);
            ControlFlow::Continue(())
        });
        done.send(result).expect("report");
    });

    let wait = || std::thread::sleep(Duration::from_millis(50));
    wait();
    let gains = radio.gains().to_vec();
    for step in 0..20_usize {
        radio
            .set_center_frequency(hz(90_000_000 + step as u64 * 500_000))
            .expect("retune while streaming");
        radio
            .set_gain(gains[step % gains.len()])
            .expect("gain while streaming");
        radio
            .set_tuner_agc(step % 2 == 0)
            .expect("tuner AGC while streaming");
        radio
            .set_rtl_agc(step % 3 == 0)
            .expect("RTL AGC while streaming");
    }
    let before = blocks.load(Ordering::SeqCst);
    wait();
    wait();
    assert!(
        blocks.load(Ordering::SeqCst) > before,
        "samples stopped arriving"
    );

    stop.stop();
    finished
        .recv_timeout(Duration::from_secs(2))
        .expect("the stream did not end")
        .expect("stream");
    reader.join().expect("join");
}

fn station() -> synthetic::Station {
    synthetic::Station {
        frequency: hz(100_200_000),
        tone_hz: 1_000.0,
        deviation_hz: 5_000.0,
    }
}

fn impaired(impairments: synthetic::Impairments) -> Vec<Complex32> {
    let mut open = synthetic::open_with(station(), impairments, hz(100_000_000), rate(), false);
    read(&mut open, 8)
}

#[test]
fn no_impairments_gives_the_same_signal_as_the_plain_source() {
    let mut plain = synthetic::open(station(), hz(100_000_000), rate(), false);
    assert_eq!(
        read(&mut plain, 2),
        impaired(synthetic::Impairments::default())[..2 * BLOCK_SAMPLES]
    );
}

#[test]
fn dc_offset_is_added_to_every_sample() {
    let dc = Complex32::new(0.1, -0.05);
    let samples = impaired(synthetic::Impairments {
        dc_offset: dc,
        ..Default::default()
    });
    let mean = samples.iter().sum::<Complex32>() / samples.len() as f32;
    // The carrier itself averages to about zero over many cycles.
    assert!((mean - dc).norm() < 0.002, "mean was {mean}");
}

#[test]
fn iq_gain_error_scales_the_quadrature_arm() {
    let samples = impaired(synthetic::Impairments {
        iq_gain_error: 0.2,
        ..Default::default()
    });
    let power = |part: fn(&Complex32) -> f32| {
        (samples.iter().map(|s| part(s).powi(2)).sum::<f32>() / samples.len() as f32).sqrt()
    };
    let ratio = power(|s| s.im) / power(|s| s.re);
    assert!((ratio - 1.2).abs() < 0.01, "ratio was {ratio}");
}

#[test]
fn iq_phase_error_correlates_the_two_arms() {
    let phase = 0.1_f32;
    let samples = impaired(synthetic::Impairments {
        iq_phase_error: phase,
        ..Default::default()
    });
    let n = samples.len() as f32;
    let cross = samples.iter().map(|s| s.re * s.im).sum::<f32>() / n;
    let i_power = samples.iter().map(|s| s.re * s.re).sum::<f32>() / n;
    let q_power = samples.iter().map(|s| s.im * s.im).sum::<f32>() / n;
    let correlation = cross / (i_power * q_power).sqrt();
    assert!(
        (correlation - phase.sin()).abs() < 0.01,
        "correlation was {correlation}"
    );
}

#[test]
fn frequency_error_shifts_the_station_by_its_own_ppm() {
    let ppm = 10.0_f32;
    let mean_hz = |impairments| {
        let freq = frequencies(&impaired(impairments));
        // Summed in f64: 260,000 f32 additions lose about 90 Hz.
        freq.iter().map(|f| f64::from(*f)).sum::<f64>() / freq.len() as f64
    };
    let shift = mean_hz(synthetic::Impairments {
        frequency_error_ppm: ppm,
        ..Default::default()
    }) - mean_hz(synthetic::Impairments::default());
    // 10 ppm of 100.2 MHz.
    assert!((shift - 1_002.0).abs() < 2.0, "shift was {shift} Hz");
}
