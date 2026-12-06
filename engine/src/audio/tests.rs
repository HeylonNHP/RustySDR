use ringbuf::traits::{Producer as _, Split};
use ringbuf::{HeapProd, HeapRb};

use super::*;

const RATE: u32 = 48_000;

fn volume(level: f32) -> Volume {
    Volume::new(level).expect("volume")
}

fn playback(level: f32, muted: bool) -> (HeapProd<f32>, Playback, AudioControl) {
    let (producer, consumer) = HeapRb::<f32>::new(20_000).split();
    let (playback, control) = Playback::new(consumer, RATE, volume(level), muted, 0);
    (producer, playback, control)
}

/// Queue mono samples: each is both channels.
fn push(producer: &mut HeapProd<f32>, samples: &[f32]) {
    for &sample in samples {
        producer.try_push(sample).unwrap();
        producer.try_push(sample).unwrap();
    }
}

fn pull(playback: &mut Playback, frames: usize) -> Vec<f32> {
    let mut out = Vec::new();
    playback.fill_frames(frames, |left, _| out.push(left));
    out
}

#[test]
fn samples_come_out_in_order_at_full_volume() {
    let (mut producer, mut playback, control) = playback(1.0, false);
    push(&mut producer, &[0.1, 0.2, 0.3, 0.4]);
    let out = pull(&mut playback, 4);
    for (got, want) in out.iter().zip([0.1, 0.2, 0.3, 0.4]) {
        assert!((got - want).abs() < 1e-6, "{out:?}");
    }
    assert_eq!(control.frames_played(), 4);
    assert_eq!(control.underruns(), 0);
}

#[test]
fn an_empty_ring_plays_silence_and_counts_one_underrun_per_callback() {
    let (mut producer, mut playback, control) = playback(1.0, false);
    // Before the first audio arrives, silence is not an underrun.
    assert_eq!(pull(&mut playback, 100), vec![0.0; 100]);
    assert_eq!(control.underruns(), 0);

    push(&mut producer, &[0.5; 10]);
    let out = pull(&mut playback, 50);
    assert_eq!(out.len(), 50);
    assert!(out[..10].iter().all(|s| *s > 0.4));
    assert!(out[10..].iter().all(|s| s.abs() < 1e-6));
    assert_eq!(control.underruns(), 1);
    pull(&mut playback, 50);
    assert_eq!(control.underruns(), 2);
    // A callback that is fully served adds none.
    push(&mut producer, &[0.5; 50]);
    pull(&mut playback, 50);
    assert_eq!(control.underruns(), 2);
}

#[test]
fn volume_is_a_square_and_follows_without_a_step() {
    let (mut producer, mut playback, control) = playback(1.0, false);
    push(&mut producer, &vec![1.0; 5_000]);
    pull(&mut playback, 100);
    control.set_volume(volume(0.5));
    let out = pull(&mut playback, 4_000);
    // Settles at 0.5 squared.
    assert!((out[3_999] - 0.25).abs() < 0.001, "{}", out[3_999]);
    // Smoothly: no step bigger than a small fraction of the change.
    let biggest = out
        .windows(2)
        .map(|w| (w[1] - w[0]).abs())
        .fold(0.0_f32, f32::max);
    assert!(biggest < 0.005, "step of {biggest}");
}

#[test]
fn the_limit_is_after_the_volume() {
    let (mut producer, mut playback, _control) = playback(0.5, false);
    push(&mut producer, &[2.0, -2.0, 7.0, -7.0]);
    // 0.5 squared is a quarter.
    assert_eq!(pull(&mut playback, 4), [0.5, -0.5, 1.0, -1.0]);
}

#[test]
fn mute_fades_to_silence_and_back() {
    let (mut producer, mut playback, control) = playback(1.0, false);
    push(&mut producer, &vec![1.0; 9_000]);
    control.set_muted(true);
    let out = pull(&mut playback, 4_000);
    assert!(
        out[0] > 0.9,
        "the first sample is still near full: {}",
        out[0]
    );
    assert!(out[3_999].abs() < 0.001, "muted: {}", out[3_999]);
    control.set_muted(false);
    let out = pull(&mut playback, 4_000);
    assert!(out[3_999] > 0.99, "unmuted: {}", out[3_999]);
    assert_eq!(control.underruns(), 0);
}

#[test]
fn starting_muted_or_at_a_volume_does_not_fade_in_from_nothing() {
    let (mut producer, mut playback, _control) = playback(0.5, false);
    push(&mut producer, &[1.0; 10]);
    let out = pull(&mut playback, 10);
    assert!((out[0] - 0.25).abs() < 1e-3, "{}", out[0]);
    let (mut producer, mut playback, _control) = self::playback(1.0, true);
    push(&mut producer, &[1.0; 10]);
    assert!(pull(&mut playback, 10).iter().all(|s| s.abs() < 1e-6));
}

#[test]
fn bad_samples_are_silenced_or_limited() {
    let (mut producer, mut playback, _control) = playback(1.0, false);
    push(&mut producer, &[f32::NAN, f32::INFINITY, 7.0, -7.0, 0.5]);
    let out = pull(&mut playback, 5);
    assert!(out[0].abs() < 1e-6 && out[1].abs() < 1e-6);
    assert!((out[2] - 1.0).abs() < 1e-6 && (out[3] + 1.0).abs() < 1e-6);
    assert!((out[4] - 0.5).abs() < 1e-6);
}

#[test]
fn it_waits_for_the_cushion_to_fill_and_again_after_running_dry() {
    let (mut producer, consumer) = HeapRb::<f32>::new(20_000).split();
    let (mut playback, control) = Playback::new(consumer, RATE, volume(1.0), false, 2_000);
    // Not enough queued yet: silence, and not an underrun.
    push(&mut producer, &vec![0.5; 600]);
    assert!(pull(&mut playback, 300).iter().all(|s| s.abs() < 1e-6));
    assert_eq!(control.underruns(), 0);
    // Enough: it plays, from the start of the queue.
    push(&mut producer, &vec![0.5; 600]);
    let out = pull(&mut playback, 100);
    assert!(out.iter().all(|s| *s > 0.4));
    // Run dry: one underrun, then silence while the cushion refills, with no more counted.
    pull(&mut playback, 2_000);
    assert_eq!(control.underruns(), 1);
    push(&mut producer, &vec![0.5; 500]);
    assert!(pull(&mut playback, 100).iter().all(|s| s.abs() < 1e-6));
    assert_eq!(control.underruns(), 1);
    push(&mut producer, &vec![0.5; 600]);
    assert!(pull(&mut playback, 100).iter().all(|s| *s > 0.4));
}

#[test]
fn left_and_right_come_out_as_they_went_in_and_a_stray_sample_is_not_a_frame() {
    let (mut producer, mut playback, control) = playback(1.0, false);
    producer.push_slice(&[0.1, -0.2, 0.3, -0.4, 0.5]);
    let mut frames = Vec::new();
    playback.fill_frames(3, |left, right| frames.push((left, right)));
    for (got, want) in frames.iter().zip([(0.1, -0.2), (0.3, -0.4), (0.0, 0.0)]) {
        assert!(
            (got.0 - want.0).abs() < 1e-6 && (got.1 - want.1).abs() < 1e-6,
            "{frames:?}"
        );
    }
    assert_eq!(control.underruns(), 1);
}
