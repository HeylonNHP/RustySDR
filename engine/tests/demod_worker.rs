//! The demodulation worker, with the capture thread, front end and fan-out in front of it.
//!
//! The source runs in real time at 512 kS/s, which a debug build keeps up with.

use std::f64::consts::TAU;
use std::ops::ControlFlow;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use engine::demod::worker::{DemodSettings, DemodWorker, audio_ring};
use engine::device::{self, synthetic};
use engine::fanout::Fanout;
use engine::frontend::FrontEnd;
use messages::{
    AgcSpeed, AudioCut, ChannelWidth, DeEmphasis, DemodMode, Frequency, SampleRate, StereoMode,
    StereoThreshold, Tone, ZeroTail,
};
use ringbuf::HeapCons;
use ringbuf::traits::Consumer as _;

const RATE_HZ: u32 = 512_000;
const AUDIO: f64 = 48_000.0;
const CENTER_HZ: u64 = 100_000_000;
const OFFSET_HZ: i64 = 50_000;

fn hz(hz: u64) -> Frequency {
    Frequency::from_hz(hz).expect("frequency")
}

fn rate() -> SampleRate {
    SampleRate::from_hz(RATE_HZ).expect("rate")
}

fn settings() -> DemodSettings {
    DemodSettings {
        sample_rate: rate(),
        mode: DemodMode::FmNarrow,
        width: ChannelWidth::NARROW_25_KHZ,
        de_emphasis: DeEmphasis::Off,
        am_detector: messages::AmDetector::Envelope,
        tone: Tone::default(),
        cut: AudioCut::default(),
        noise_reduction: messages::NoiseReduction::default(),
        noise_blanking: messages::NoiseBlanking::default(),
        models: engine::demod::ModelFolder::none(),
        stereo: StereoMode::default(),
        stereo_threshold: StereoThreshold::default(),
        click_suppressor: true,
        agc_speed: AgcSpeed::default(),
        zero_tail: ZeroTail::DEFAULT,
        squelch: None,
        output_rate_hz: 48_000,
        offset_hz: OFFSET_HZ,
    }
}

/// A running capture thread: a real-time synthetic station through the front end and fan-out.
struct Capture {
    control: std::sync::Arc<engine::fanout::FanoutControl>,
    stop: device::StopHandle,
    thread: JoinHandle<()>,
}

impl Capture {
    /// Stop the capture and return how many samples the fan-out dropped.
    fn stop(self) -> u64 {
        self.stop.stop();
        self.thread.join().expect("capture thread");
        self.control.total_samples_lost()
    }
}

/// Start the capture thread and return it with a consumer to read from.
fn start_capture(tone_hz: f32) -> (Capture, engine::fanout::Consumer) {
    let station = synthetic::Station {
        frequency: hz((CENTER_HZ.cast_signed() + OFFSET_HZ).cast_unsigned()),
        tone_hz,
        deviation_hz: 5_000.0,
    };
    let mut open = synthetic::open(station, hz(CENTER_HZ), rate(), true);
    let (mut fanout, control) = Fanout::create();
    let control = std::sync::Arc::new(control);
    let consumer = control.add_consumer().expect("consumer");
    let kept = std::sync::Arc::clone(&control);
    let (mut front, _front_control) = FrontEnd::new(rate(), false);
    let stop = open.stream.stop_handle();
    let thread = std::thread::spawn(move || {
        // Keep the control side alive for as long as the capture runs.
        let _control = control;
        let mut block = Vec::with_capacity(device::BLOCK_SAMPLES);
        open.stream
            .run(&mut |samples| {
                block.clear();
                block.extend_from_slice(samples);
                front.process(&mut block);
                fanout.copy_block(&block);
                ControlFlow::Continue(())
            })
            .expect("stream");
    });
    (
        Capture {
            control: kept,
            stop,
            thread,
        },
        consumer,
    )
}

/// Drain the audio ring into `audio` for `duration`.
fn collect(audio: &mut HeapCons<f32>, out: &mut Vec<f32>, duration: Duration) {
    let end = Instant::now() + duration;
    let mut chunk = [0.0_f32; 4_096];
    while Instant::now() < end {
        let n = audio.pop_slice(&mut chunk);
        // The left channel.
        out.extend(chunk[..n].iter().step_by(2));
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn level(audio: &[f32], frequency_hz: f64) -> f64 {
    let (mut re, mut im) = (0.0, 0.0);
    for (n, sample) in audio.iter().enumerate() {
        let angle = -TAU * frequency_hz * n as f64 / AUDIO;
        re += f64::from(*sample) * angle.cos();
        im += f64::from(*sample) * angle.sin();
    }
    2.0 * re.hypot(im) / audio.len() as f64
}

fn seconds(audio: usize) -> f64 {
    audio as f64 / AUDIO
}

#[test]
fn the_worker_turns_a_live_stream_into_the_tone_without_losing_anything() {
    let (capture, consumer) = start_capture(1_000.0);
    let (producer, mut audio_out) = audio_ring(48_000).expect("ring");
    let worker = DemodWorker::spawn(consumer, settings(), producer).expect("worker");

    let mut audio = Vec::new();
    collect(&mut audio_out, &mut audio, Duration::from_millis(2_500));
    let level_db = worker.channel_level_db();
    assert!(worker.squelch_open());
    let fanout_lost = capture.stop();
    let stats = worker.stop();
    assert_eq!(
        fanout_lost, 0,
        "the fan-out dropped samples: the machine is too slow for this test"
    );

    // Over two seconds of audio came out; skip the first half second while the filters fill.
    assert!(
        seconds(audio.len()) > 1.5,
        "only {} s of audio",
        seconds(audio.len())
    );
    let settled = &audio[24_000..];
    let tone = level(settled, 1_000.0);
    assert!((tone - 1.0).abs() < 0.03, "the tone was {tone}");
    assert_eq!(stats.audio_dropped, 0);
    // The synthetic carrier has amplitude 0.5: -6 dB in its channel.
    let level = level_db.expect("a level");
    assert!((level + 6.0).abs() < 0.5, "channel level {level} dB");
    assert!(stats.samples_in > u64::from(RATE_HZ));
}

#[test]
fn de_emphasis_changes_while_running_with_no_rebuild() {
    // A tone of 6 kHz is cut by 75 microsecond de-emphasis: 1 / sqrt(1 + (2 pi f tau)^2).
    let (capture, consumer) = start_capture(6_000.0);
    let (producer, mut audio_out) = audio_ring(48_000).expect("ring");
    let mut worker = DemodWorker::spawn(consumer, settings(), producer).expect("worker");

    let mut before = Vec::new();
    collect(&mut audio_out, &mut before, Duration::from_millis(1_500));
    worker.set_de_emphasis(DeEmphasis::Us75);
    // Let the change take effect and the block in flight pass, then collect.
    let mut transition = Vec::new();
    collect(&mut audio_out, &mut transition, Duration::from_millis(700));
    let mut after = Vec::new();
    collect(&mut audio_out, &mut after, Duration::from_millis(1_000));
    capture.stop();
    let _ = worker.stop();

    let full = level(&before[24_000..], 6_000.0);
    let cut = level(&after, 6_000.0);
    let expected = 1.0 / (1.0 + (TAU * 6_000.0 * 75e-6).powi(2)).sqrt();
    assert!(
        (full - 1.0).abs() < 0.03,
        "before the change the tone was {full}"
    );
    assert!(
        (cut - expected).abs() < 0.05,
        "after the change it was {cut}, expected {expected}"
    );
}

#[test]
fn a_full_audio_ring_drops_audio_and_counts_it_and_the_worker_still_stops() {
    let (capture, consumer) = start_capture(1_000.0);
    // A ring far smaller than a block of audio, and nothing reading it.
    let (producer, _audio_out) = audio_ring(1_000).expect("ring");
    let worker = DemodWorker::spawn(consumer, settings(), producer).expect("worker");
    std::thread::sleep(Duration::from_millis(1_500));
    capture.stop();
    let started = Instant::now();
    let stats = worker.stop();
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "stopping took too long"
    );
    assert!(stats.audio_dropped > 0, "{stats:?}");
    assert!(stats.audio_out > stats.audio_dropped, "{stats:?}");
}

#[test]
fn settings_that_cannot_work_are_refused_up_front() {
    let (capture, consumer) = start_capture(1_000.0);
    let (producer, _audio_out) = audio_ring(48_000).expect("ring");
    let outside = DemodSettings {
        offset_hz: 1_000_000,
        ..settings()
    };
    // A 512 kHz capture ends 256 kHz from its centre.
    assert!(DemodWorker::spawn(consumer, outside, producer).is_err());
    capture.stop();
}

#[test]
fn offset_and_reconfigure_are_checked_and_a_bad_change_leaves_the_worker_as_it_was() {
    let (capture, consumer) = start_capture(1_000.0);
    let (producer, _audio_out) = audio_ring(48_000).expect("ring");
    let mut worker = DemodWorker::spawn(consumer, settings(), producer).expect("worker");

    assert!(worker.set_offset(1_000_000).is_err());
    assert_eq!(worker.settings().offset_hz, OFFSET_HZ);
    assert!(worker.set_offset(-100_000).is_ok());
    assert_eq!(worker.settings().offset_hz, -100_000);

    let bad = DemodSettings {
        offset_hz: 1_000_000,
        ..settings()
    };
    assert!(worker.reconfigure(bad).is_err());
    assert_eq!(worker.settings().offset_hz, -100_000);
    let good = DemodSettings {
        width: ChannelWidth::NARROW_12_5_KHZ,
        ..settings()
    };
    assert!(worker.reconfigure(good).is_ok());
    assert_eq!(worker.settings().width, ChannelWidth::NARROW_12_5_KHZ);

    capture.stop();
    let _ = worker.stop();
}

#[test]
fn dropping_a_worker_stops_its_thread() {
    let (capture, consumer) = start_capture(1_000.0);
    let (producer, _audio_out) = audio_ring(48_000).expect("ring");
    let worker = DemodWorker::spawn(consumer, settings(), producer).expect("worker");
    let started = Instant::now();
    drop(worker);
    assert!(started.elapsed() < Duration::from_secs(2));
    capture.stop();
}
