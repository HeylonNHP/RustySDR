//! The spectrum worker next to the demodulation worker, on a live synthetic station.

use std::ops::ControlFlow;
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use engine::demod::worker::{DemodSettings, DemodWorker, audio_ring};
use engine::device::{self, synthetic};
use engine::fanout::{Fanout, FanoutControl};
use engine::spectrum::Window;
use engine::spectrum::worker::{SpectrumSettings, SpectrumWorker};
use messages::{
    AgcSpeed, AudioCut, ChannelWidth, DeEmphasis, DemodMode, FrameRate, Frequency, SampleRate,
    SpectrumFrame, StereoMode, StereoThreshold, Tone, ZeroTail,
};
use ringbuf::traits::Consumer as _;

const RATE_HZ: u32 = 512_000;
const CENTER_HZ: u64 = 100_000_000;
const STATION_OFFSET_HZ: u64 = 50_000;

fn hz(hz: u64) -> Frequency {
    Frequency::from_hz(hz).expect("frequency")
}

fn rate() -> SampleRate {
    SampleRate::from_hz(RATE_HZ).expect("rate")
}

fn spectrum_settings() -> SpectrumSettings {
    SpectrumSettings {
        fft_size: 1_024,
        window: Window::Hann,
        sample_rate: rate(),
        frame_rate: FrameRate::new(30).expect("fps"),
        center: hz(CENTER_HZ),
    }
}

struct Capture {
    control: Arc<FanoutControl>,
    stop: device::StopHandle,
    thread: JoinHandle<()>,
}

impl Capture {
    /// A real-time station with no modulation, so its carrier is one clear peak.
    fn start() -> Self {
        let station = synthetic::Station {
            frequency: hz(CENTER_HZ + STATION_OFFSET_HZ),
            tone_hz: 1_000.0,
            deviation_hz: 0.0,
        };
        let mut open = synthetic::open(station, hz(CENTER_HZ), rate(), true);
        let (mut fanout, control) = Fanout::create();
        let stop = open.stream.stop_handle();
        let thread = std::thread::spawn(move || {
            open.stream
                .run(&mut |block| {
                    fanout.copy_block(block);
                    ControlFlow::Continue(())
                })
                .expect("stream");
        });
        Self {
            control: Arc::new(control),
            stop,
            thread,
        }
    }

    fn stop(self) {
        self.stop.stop();
        self.thread.join().expect("capture thread");
    }
}

#[test]
fn the_station_shows_as_a_peak_at_its_frequency_at_the_frame_rate() {
    let capture = Capture::start();
    let consumer = capture.control.add_consumer().expect("consumer");
    let (sender, frames) = flume::unbounded::<SpectrumFrame>();
    let worker = SpectrumWorker::spawn(consumer, spectrum_settings(), move |frame| {
        sender.send(frame).is_ok()
    })
    .expect("worker");

    std::thread::sleep(Duration::from_millis(1_500));
    capture.stop();
    let stats = worker.stop();

    let frames: Vec<_> = frames.drain().collect();
    // About 45 frames in 1.5 s; allow for a slow start.
    assert!((30..=50).contains(&frames.len()), "{} frames", frames.len());
    assert_eq!(stats.frames, frames.len() as u64);
    assert_eq!(stats.samples_lost, 0);
    let frame = frames.last().expect("a frame");
    assert_eq!(frame.center, hz(CENTER_HZ));
    assert_eq!(frame.span, rate());
    let (peak, _) = frame
        .bins_db
        .iter()
        .enumerate()
        .max_by(|a, b| a.1.total_cmp(b.1))
        .expect("bins");
    // 500 Hz a bin: +50 kHz is 100 bins above the middle one.
    assert_eq!(peak, 512 + 100);
}

#[test]
fn a_new_fft_size_changes_the_bins_and_the_peak_stays_at_its_frequency() {
    let capture = Capture::start();
    let consumer = capture.control.add_consumer().expect("consumer");
    let (sender, frames) = flume::unbounded::<SpectrumFrame>();
    let mut worker = SpectrumWorker::spawn(consumer, spectrum_settings(), move |frame| {
        sender.send(frame).is_ok()
    })
    .expect("worker");

    std::thread::sleep(Duration::from_millis(500));
    worker.set_fft_size(4_096);
    std::thread::sleep(Duration::from_millis(1_000));
    capture.stop();
    worker.stop();

    let frames: Vec<_> = frames.drain().collect();
    assert!(frames.iter().any(|frame| frame.bins_db.len() == 1_024));
    let frame = frames
        .iter()
        .rev()
        .find(|frame| frame.bins_db.len() == 4_096)
        .expect("a frame after the change");
    let (peak, _) = frame
        .bins_db
        .iter()
        .enumerate()
        .max_by(|a, b| a.1.total_cmp(b.1))
        .expect("bins");
    // 125 Hz a bin now: +50 kHz is 400 bins above the middle one.
    assert_eq!(peak, 2_048 + 400);
}

#[test]
fn a_slow_spectrum_loses_only_its_own_samples_and_the_audio_loses_nothing() {
    let capture = Capture::start();
    let demod_consumer = capture.control.add_consumer().expect("consumer");
    let spectrum_consumer = capture.control.add_consumer().expect("consumer");
    let (producer, mut audio) = audio_ring(48_000).expect("ring");
    let demod = DemodWorker::spawn(
        demod_consumer,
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
            offset_hz: STATION_OFFSET_HZ.cast_signed(),
        },
        producer,
    )
    .expect("demod");
    // A display that takes a fifth of a second over every frame.
    let spectrum = SpectrumWorker::spawn(spectrum_consumer, spectrum_settings(), |_| {
        std::thread::sleep(Duration::from_millis(200));
        true
    })
    .expect("spectrum");

    let end = Instant::now() + Duration::from_millis(2_000);
    let mut sink = [0.0_f32; 4_096];
    while Instant::now() < end {
        audio.pop_slice(&mut sink);
        std::thread::sleep(Duration::from_millis(5));
    }
    capture.stop();
    let spectrum = spectrum.stop();
    let demod = demod.stop();

    assert!(
        spectrum.samples_lost > 0,
        "the spectrum was meant to fall behind: {spectrum:?}"
    );
    assert_eq!(demod.samples_lost, 0, "{demod:?}");
    assert_eq!(demod.audio_dropped, 0, "{demod:?}");
}

#[test]
fn frames_nobody_takes_are_counted_and_the_frame_rate_can_change() {
    let capture = Capture::start();
    let consumer = capture.control.add_consumer().expect("consumer");
    let mut worker =
        SpectrumWorker::spawn(consumer, spectrum_settings(), |_| false).expect("worker");
    std::thread::sleep(Duration::from_millis(500));
    let before = worker.stats().frames_dropped;
    worker.set_frame_rate(FrameRate::new(5).expect("fps"));
    std::thread::sleep(Duration::from_millis(1_000));
    let after = worker.stats().frames_dropped - before;
    capture.stop();
    let stats = worker.stop();
    assert_eq!(stats.frames, 0);
    assert!(before >= 8, "{before} frames in half a second at 30 fps");
    assert!(
        (3..=8).contains(&after),
        "{after} frames in a second at 5 fps"
    );
}
