use std::f64::consts::TAU;
use std::path::Path;

use flac_codec::decode::FlacSampleReader;
use messages::{
    FlacLevel, Frequency, RecordingFormat, RecordingPhase, RecordingRate, RecordingSettings,
};

use super::*;

fn tone(rate_hz: u32, hz: f64, seconds: f64, amplitude: f64) -> Vec<f32> {
    (0..(f64::from(rate_hz) * seconds) as usize)
        .map(|n| (amplitude * (TAU * hz * n as f64 / f64::from(rate_hz)).sin()) as f32)
        .collect()
}

/// What a file holds: rate, channels and interleaved samples.
fn read_back(path: &Path) -> (u32, u16, Vec<i16>) {
    if path.extension().is_some_and(|e| e == "wav") {
        let mut reader = hound::WavReader::open(path).expect("wav opens");
        let spec = reader.spec();
        let samples = reader
            .samples::<i16>()
            .collect::<Result<Vec<_>, _>>()
            .expect("wav reads");
        (spec.sample_rate, spec.channels, samples)
    } else {
        let mut reader = FlacSampleReader::open(path).expect("flac opens");
        let info = reader.metadata().streaminfo().clone();
        let mut wide = Vec::new();
        reader.read_to_end(&mut wide).expect("flac reads");
        (
            info.sample_rate,
            u16::from(info.channels.get()),
            wide.into_iter().map(|s| s as i16).collect(),
        )
    }
}

/// The share of a signal's power at `hz`, found by correlating with it.
fn power_at(samples: &[f64], rate_hz: u32, hz: f64) -> f64 {
    let (mut re, mut im) = (0.0, 0.0);
    for (n, &s) in samples.iter().enumerate() {
        let phase = TAU * hz * n as f64 / f64::from(rate_hz);
        re += s * phase.cos();
        im += s * phase.sin();
    }
    let amplitude = 2.0 * re.hypot(im) / samples.len() as f64;
    amplitude * amplitude / 2.0
}

fn settings(format: RecordingFormat, rate_hz: u32, stereo: bool, skip: bool) -> RecordingSettings {
    RecordingSettings {
        format,
        rate: RecordingRate::from_hz(rate_hz).expect("an offered rate"),
        stereo,
        skip_silence: skip,
        flac_level: FlacLevel::default(),
    }
}

fn folder(name: &str) -> PathBuf {
    let path =
        std::env::temp_dir().join(format!("rustysdr-recorder-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&path);
    path
}

fn frequency() -> Frequency {
    Frequency::from_hz(102_300_000).expect("frequency")
}

/// Record `left` and `right` in blocks, as the worker would.
fn record(
    dir: &Path,
    settings: RecordingSettings,
    source_hz: u32,
    left: &[f32],
    right: &[f32],
) -> (PathBuf, RecordingStats) {
    let (recording, mut tap) = start(dir, settings, source_hz, frequency()).expect("starts");
    for (l, r) in left.chunks(1_000).zip(right.chunks(1_000)) {
        tap.push(l, r, true, 0);
    }
    let path = recording.path().to_owned();
    drop(tap);
    let stats = recording.stop();
    (path, stats)
}

#[test]
fn a_tone_comes_back_at_the_same_pitch_in_every_format_and_rate() {
    for format in [RecordingFormat::Wav, RecordingFormat::Flac] {
        for source_hz in [48_000, 44_100] {
            for rate in RecordingRate::ALL {
                let target = rate.hz();
                let hz = 1_000.0;
                let audio = tone(source_hz, hz, 1.0, 0.5);
                let dir = folder(&format!("tone-{}-{source_hz}-{target}", format.extension()));
                let (path, stats) = record(
                    &dir,
                    settings(format, target, true, false),
                    source_hz,
                    &audio,
                    &audio,
                );
                let (rate_hz, channels, samples) = read_back(&path);
                assert_eq!((rate_hz, channels), (target, 2), "{path:?}");
                assert_eq!(stats.error, None);
                assert!(stats.finished && stats.dropped_frames == 0);
                let left: Vec<f64> = samples
                    .iter()
                    .step_by(2)
                    .map(|&s| f64::from(s) / 32_768.0)
                    .collect();
                let seconds = left.len() as f64 / f64::from(target);
                assert!((seconds - 1.0).abs() < 0.05, "{seconds} s");
                // Half-scale tone: power 0.125.
                let found = power_at(&left[left.len() / 4..], target, hz);
                assert!(found > 0.11 && found < 0.14, "{path:?}: {found}");
                let _ = std::fs::remove_dir_all(&dir);
            }
        }
    }
}

#[test]
fn a_tone_above_the_new_rates_limit_is_removed_not_folded_down() {
    let audio = tone(48_000, 6_000.0, 1.0, 0.5);
    let dir = folder("alias");
    let (path, _) = record(
        &dir,
        settings(RecordingFormat::Wav, 8_000, false, false),
        48_000,
        &audio,
        &audio,
    );
    let (_, channels, samples) = read_back(&path);
    assert_eq!(channels, 1);
    let mono: Vec<f64> = samples.iter().map(|&s| f64::from(s) / 32_768.0).collect();
    let body = &mono[mono.len() / 4..];
    // A 6 kHz tone would fold to 2 kHz at 8 kHz; there must be almost nothing anywhere.
    let total: f64 = body.iter().map(|s| s * s).sum::<f64>() / body.len() as f64;
    assert!(total < 0.125 * 0.001, "{total}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn mono_mixes_the_two_channels() {
    let left = tone(48_000, 1_000.0, 1.0, 0.5);
    let right: Vec<f32> = left.iter().map(|s| -s).collect();
    let dir = folder("mono");
    let (path, _) = record(
        &dir,
        settings(RecordingFormat::Flac, 48_000, false, false),
        48_000,
        &left,
        &right,
    );
    let (_, channels, samples) = read_back(&path);
    assert_eq!(channels, 1);
    assert!(
        samples.iter().all(|s| s.abs() <= 1),
        "opposite channels cancel"
    );
    let (path, _) = record(
        &dir,
        settings(RecordingFormat::Flac, 48_000, false, false),
        48_000,
        &left,
        &left,
    );
    let (_, _, samples) = read_back(&path);
    let mono: Vec<f64> = samples.iter().map(|&s| f64::from(s) / 32_768.0).collect();
    assert!(power_at(&mono, 48_000, 1_000.0) > 0.11);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn too_loud_audio_is_cut_off_and_counted() {
    let loud = tone(48_000, 1_000.0, 0.5, 1.5);
    let dir = folder("clip");
    let (_, stats) = record(
        &dir,
        settings(RecordingFormat::Wav, 48_000, true, false),
        48_000,
        &loud,
        &loud,
    );
    assert!(stats.clipped > 1_000, "{}", stats.clipped);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A transmission in the middle of silence: `before` s, `during` s, `after` s.
fn pushed_with_squelch(
    dir: &Path,
    skip: bool,
    delay: usize,
    (before, during, after): (f64, f64, f64),
) -> f64 {
    let rate = 48_000;
    let (recording, mut tap) = start(
        dir,
        settings(RecordingFormat::Wav, rate, true, skip),
        rate,
        frequency(),
    )
    .expect("starts");
    let block = tone(rate, 1_000.0, 0.01, 0.3);
    for (seconds, open) in [(before, false), (during, true), (after, false)] {
        for _ in 0..(seconds / 0.01).round() as usize {
            tap.push(&block, &block, open, delay);
            std::thread::sleep(Duration::from_micros(300));
        }
    }
    drop(tap);
    let stats = recording.stop();
    assert_eq!(stats.error, None);
    stats.seconds
}

#[test]
fn skipping_silence_keeps_the_transmission_with_a_lead_in_and_a_tail() {
    let dir = folder("skip");
    let all = pushed_with_squelch(&dir, false, 0, (1.0, 1.0, 1.0));
    assert!((all - 3.0).abs() < 0.02, "{all}");
    let kept = pushed_with_squelch(&dir, true, 0, (1.0, 1.0, 1.0));
    // 0.1 s lead-in, the second, 0.3 s of tail.
    assert!((kept - 1.4).abs() < 0.03, "{kept}");
    // The zero tail's delay is added to the tail.
    let delayed = pushed_with_squelch(&dir, true, 12_000, (1.0, 1.0, 1.0));
    assert!((delayed - 1.65).abs() < 0.03, "{delayed}");
    // With no silence before, nothing is lost at the start.
    let early = pushed_with_squelch(&dir, true, 0, (0.0, 1.0, 1.0));
    assert!((early - 1.3).abs() < 0.03, "{early}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_status_says_paused_while_the_squelch_is_shut() {
    let dir = folder("paused");
    let (recording, mut tap) = start(
        &dir,
        settings(RecordingFormat::Wav, 48_000, true, true),
        48_000,
        frequency(),
    )
    .expect("starts");
    let block = tone(48_000, 1_000.0, 0.5, 0.3);
    tap.push(&block, &block, true, 0);
    assert_eq!(recording.stats().phase, RecordingPhase::Recording);
    tap.push(&block, &block, false, 0);
    tap.push(&block, &block, false, 0);
    assert_eq!(recording.stats().phase, RecordingPhase::Paused);
    // Turning skipping off at once resumes.
    recording.set_skip_silence(false);
    tap.push(&block, &block, false, 0);
    assert_eq!(recording.stats().phase, RecordingPhase::Recording);
    drop(tap);
    let _ = recording.stop();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_second_recording_in_the_same_second_gets_its_own_file() {
    let dir = folder("names");
    let audio = tone(48_000, 1_000.0, 0.2, 0.3);
    let one = record(
        &dir,
        settings(RecordingFormat::Wav, 48_000, true, false),
        48_000,
        &audio,
        &audio,
    )
    .0;
    let two = record(
        &dir,
        settings(RecordingFormat::Wav, 48_000, true, false),
        48_000,
        &audio,
        &audio,
    )
    .0;
    assert_ne!(one, two);
    assert!(one.exists() && two.exists());
    let name = one
        .file_name()
        .expect("name")
        .to_string_lossy()
        .into_owned();
    assert!(name.ends_with("_102.300MHz.wav"), "{name}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_folder_that_cannot_be_made_is_an_error_not_a_panic() {
    let dir = folder("blocked");
    std::fs::create_dir_all(&dir).expect("dir");
    let file = dir.join("file");
    std::fs::write(&file, b"x").expect("file");
    let result = start(
        &file.join("inside"),
        RecordingSettings::default(),
        48_000,
        frequency(),
    );
    assert!(matches!(result, Err(RecorderError::Folder { .. })));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn pushing_never_waits_even_if_the_thread_cannot_keep_up() {
    let dir = folder("flood");
    let (recording, mut tap) =
        start(&dir, RecordingSettings::default(), 48_000, frequency()).expect("starts");
    let block = tone(48_000, 1_000.0, 1.0, 0.3);
    let started = std::time::Instant::now();
    // 40 seconds of audio offered at once, ten times the ring.
    for _ in 0..40 {
        tap.push(&block, &block, true, 0);
    }
    assert!(started.elapsed() < Duration::from_secs(2));
    drop(tap);
    let stats = recording.stop();
    assert!(stats.dropped_frames > 0 || stats.seconds > 39.0);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn every_flac_level_is_lossless_and_higher_levels_make_smaller_files() {
    // Noisy speech-like audio: a tone with noise from a fixed generator.
    let mut seed = 12_345_u32;
    let mut noise = || {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (seed >> 8) as f32 / 8_388_608.0 - 1.0
    };
    let audio: Vec<f32> = tone(8_000, 440.0, 3.0, 0.3)
        .into_iter()
        .map(|s| s + 0.02 * noise())
        .collect();
    let mut sizes = Vec::new();
    let mut first: Option<Vec<i16>> = None;
    for level in FlacLevel::MIN..=FlacLevel::MAX {
        let mut recording = settings(RecordingFormat::Flac, 8_000, false, false);
        recording.flac_level = FlacLevel::new(level).expect("a level");
        let dir = folder(&format!("level-{level}"));
        let (path, stats) = record(&dir, recording, 8_000, &audio, &audio);
        assert_eq!(stats.error, None);
        let (_, _, samples) = read_back(&path);
        match &first {
            None => first = Some(samples),
            Some(first) => assert_eq!(&samples, first, "level {level} changed the audio"),
        }
        sizes.push(std::fs::metadata(&path).expect("file").len());
        let _ = std::fs::remove_dir_all(&dir);
    }
    eprintln!("sizes by level: {sizes:?}");
    assert!(
        sizes[8] < sizes[0],
        "the best level is smaller than the fastest: {sizes:?}"
    );
}

#[test]
fn a_file_name_already_taken_gets_a_number() {
    let dir = std::env::temp_dir().join("rustysdr-new-path-test");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("folder");
    let first = new_path(&dir, 102_300_000, RecordingFormat::Flac);
    std::fs::write(&first, b"x").expect("taken");
    let second = new_path(&dir, 102_300_000, RecordingFormat::Flac);
    assert_ne!(first, second);
    assert!(!second.exists());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_final_size_is_that_of_the_closed_file() {
    for format in [RecordingFormat::Wav, RecordingFormat::Flac] {
        let folder = folder(&format!("final_size_{}", format.extension()));
        let (recording, mut tap) = start(
            &folder,
            settings(format, 48_000, true, false),
            48_000,
            frequency(),
        )
        .expect("start");
        tap.push(&tone(48_000, 1_000.0, 0.1, 0.5), &[], true, 0);
        let path = recording.path().to_owned();
        let stats = recording.stop();
        let on_disk = std::fs::metadata(path).expect("the file").len();
        assert_eq!(stats.bytes, on_disk, "{format:?}");
    }
}
