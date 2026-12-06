//! Plays a tone on the real sound device. Needs one, so it is ignored by default:
//! `cargo test -p engine --test audio_device -- --ignored --nocapture`
#![cfg(feature = "audio_output")]

use std::f32::consts::TAU;
use std::time::{Duration, Instant};

use engine::audio::device::AudioDevice;
use engine::demod::worker::audio_ring;
use messages::Volume;
use ringbuf::traits::{Observer as _, Producer as _};

#[test]
#[ignore = "needs a sound output device, and is meant to be listened to"]
fn a_tone_plays_on_the_default_device_without_underruns() {
    let device = AudioDevice::default_output().expect("a sound output");
    let rate = device.rate_hz();
    println!(
        "{} at {rate} Hz, {} channels",
        device.name(),
        device.channels()
    );
    let (mut producer, consumer) = audio_ring(rate as usize).expect("ring");
    let output = device
        .start(consumer, Volume::new(0.3).expect("volume"), false)
        .expect("start");
    let control = output.control();

    // Feed two seconds of 440 Hz in small pieces, as the demodulation worker does.
    let total = rate as usize * 2;
    let mut written = 0;
    let started = Instant::now();
    while written < total {
        // Stay about a quarter of a second ahead of the device.
        let ahead =
            written.saturating_sub((started.elapsed().as_secs_f64() * f64::from(rate)) as usize);
        if ahead < rate as usize / 4 && producer.vacant_len() > 960 {
            let chunk: Vec<f32> = (written..written + 480)
                .map(|n| (TAU * 440.0 * n as f32 / rate as f32).sin())
                .collect();
            let frames: Vec<f32> = chunk.iter().flat_map(|&s| [s, s]).collect();
            written += producer.push_slice(&frames) / 2;
        } else {
            std::thread::sleep(Duration::from_millis(2));
        }
    }
    // Count before the ring is left to run dry at the end.
    let underruns = control.underruns();
    std::thread::sleep(Duration::from_millis(300));
    println!(
        "{} frames played, {underruns} underruns while feeding",
        control.frames_played()
    );
    assert_eq!(underruns, 0);
    assert!(control.frames_played() > u64::from(rate));
    assert_eq!(output.stream_errors(), 0);
}
