//! The whole receive chain through a [`Session`], from a real-time synthetic station to audio.

use std::f64::consts::TAU;
use std::time::{Duration, Instant};

use engine::demod::worker::audio_ring;
use engine::device::synthetic;
use engine::runner::{ListenSettings, Session, SpectrumOptions, tuning};
use engine::spectrum::Window;
use messages::{
    AgcSpeed, AmDetector, AudioCut, ChannelWidth, DeEmphasis, DemodMode, FrameRate, Frequency,
    SampleRate, StereoMode, StereoThreshold, Tone, ZeroTail,
};
use ringbuf::HeapCons;
use ringbuf::traits::Consumer as _;

const RATE_HZ: u32 = 1_024_000;
const STATION_HZ: u64 = 100_100_000;

fn settings(output_rate_hz: u32) -> ListenSettings {
    ListenSettings {
        frequency: Frequency::from_hz(STATION_HZ).expect("frequency"),
        center: None,
        sample_rate: SampleRate::from_hz(RATE_HZ).expect("rate"),
        filter: None,
        delay: None,
        mode: DemodMode::FmWide,
        width: ChannelWidth::WIDE_200_KHZ,
        de_emphasis: DeEmphasis::Off,
        am_detector: AmDetector::Envelope,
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
        dc_block: true,
        hardware: messages::Hardware::default(),
        gain: None,
        rtl_agc: false,
        output_rate_hz,
        spectrum: None,
    }
}

fn start(output_rate_hz: u32) -> (Session, HeapCons<f32>) {
    let settings = settings(output_rate_hz);
    let station = synthetic::Station {
        frequency: settings.frequency,
        tone_hz: 1_000.0,
        deviation_hz: 75_000.0,
    };
    let (center, _) = tuning(settings.frequency, settings.sample_rate).expect("tuning");
    let open = synthetic::open(station, center, settings.sample_rate, true);
    let (producer, consumer) = audio_ring(output_rate_hz as usize).expect("ring");
    (
        Session::start(open, settings, producer).expect("session"),
        consumer,
    )
}

fn collect(audio: &mut HeapCons<f32>, duration: Duration) -> Vec<f32> {
    let end = Instant::now() + duration;
    let mut out = Vec::new();
    let mut chunk = [0.0_f32; 2_048];
    while Instant::now() < end {
        let n = audio.pop_slice(&mut chunk);
        // The left channel.
        out.extend(chunk[..n].iter().step_by(2));
        std::thread::sleep(Duration::from_millis(5));
    }
    out
}

/// Two seconds of audio. A release build must deliver more than a second's worth in that time;
/// a debug build on a slow or busy computer is given longer to produce the same amount.
fn collect_over_a_second_of_audio(audio: &mut HeapCons<f32>, rate_hz: u32) -> Vec<f32> {
    let mut out = collect(audio, Duration::from_millis(2_000));
    if cfg!(debug_assertions) {
        let give_up = Instant::now() + Duration::from_secs(60);
        while out.len() <= rate_hz as usize && Instant::now() < give_up {
            out.extend(collect(audio, Duration::from_millis(250)));
        }
    }
    out
}

fn level(audio: &[f32], frequency_hz: f64, rate_hz: f64) -> f64 {
    let (mut re, mut im) = (0.0, 0.0);
    for (n, sample) in audio.iter().enumerate() {
        let angle = -TAU * frequency_hz * n as f64 / rate_hz;
        re += f64::from(*sample) * angle.cos();
        im += f64::from(*sample) * angle.sin();
    }
    2.0 * re.hypot(im) / audio.len() as f64
}

/// The demodulator must keep up with the radio. Only checked in release builds: unoptimised
/// signal processing falls behind on a slow or busy computer, which says nothing about the program.
fn assert_kept_up(samples_lost: u64, what: &str) {
    if cfg!(debug_assertions) {
        if samples_lost > 0 {
            eprintln!("{what}: {samples_lost} samples lost (allowed in a debug build)");
        }
    } else {
        assert_eq!(samples_lost, 0, "{what}");
    }
}

#[test]
fn a_station_comes_out_as_its_tone_at_the_requested_rate_and_nothing_is_lost() {
    for output_hz in [48_000_u32, 44_100] {
        let (session, mut audio_out) = start(output_hz);
        let audio = collect_over_a_second_of_audio(&mut audio_out, output_hz);
        let status = session.status();
        assert!(status.capture_running);
        let end = session.stop().expect("clean stop");

        assert_kept_up(end.samples_lost, &format!("at {output_hz} Hz"));
        assert_eq!(end.worker.audio_dropped, 0);
        assert!(
            audio.len() > output_hz as usize,
            "only {} samples",
            audio.len()
        );
        let settled = &audio[output_hz as usize / 2..];
        let tone = level(settled, 1_000.0, f64::from(output_hz));
        assert!(
            (tone - 1.0).abs() < 0.03,
            "at {output_hz} Hz the tone was {tone}"
        );
    }
}

#[test]
fn changes_made_while_running_take_effect() {
    let (mut session, mut audio_out) = start(48_000);
    collect(&mut audio_out, Duration::from_millis(1_200));
    // Switching the DC blocker and the de-emphasis on a live session must not disturb the tone.
    session.set_dc_block(false);
    session.set_de_emphasis(DeEmphasis::Off);
    session.set_squelch(None);
    collect(&mut audio_out, Duration::from_millis(500));
    let audio = collect(&mut audio_out, Duration::from_millis(1_000));
    assert!((level(&audio, 1_000.0, 48_000.0) - 1.0).abs() < 0.03);
    assert!(!session.settings().dc_block);
    session.stop().expect("clean stop");
}

#[test]
fn dropping_a_session_stops_its_threads() {
    let (session, _audio_out) = start(48_000);
    let started = Instant::now();
    drop(session);
    assert!(started.elapsed() < Duration::from_secs(2));
}

#[test]
fn a_station_the_radio_cannot_reach_is_refused_before_anything_starts() {
    let mut settings = settings(48_000);
    settings.frequency = Frequency::from_hz(50_000).expect("frequency");
    let station = synthetic::Station {
        frequency: settings.frequency,
        tone_hz: 1_000.0,
        deviation_hz: 75_000.0,
    };
    let open = synthetic::open(
        station,
        Frequency::from_hz(100_000_000).expect("frequency"),
        settings.sample_rate,
        true,
    );
    let (producer, _consumer) = audio_ring(2_000).expect("ring");
    assert!(Session::start(open, settings, producer).is_err());
}

#[test]
fn a_session_with_a_spectrum_shows_the_station_and_reports_its_level() {
    let mut settings = settings(48_000);
    settings.spectrum = Some(SpectrumOptions {
        fft_size: 1_024,
        window: Window::Hann,
        frame_rate: FrameRate::new(30).expect("fps"),
    });
    // An unmodulated carrier, so that the spectrum has one clear peak.
    let station = synthetic::Station {
        frequency: settings.frequency,
        tone_hz: 1_000.0,
        deviation_hz: 0.0,
    };
    let (center, offset) = tuning(settings.frequency, settings.sample_rate).expect("tuning");
    let open = synthetic::open(station, center, settings.sample_rate, true);
    let (producer, mut audio_out) = audio_ring(48_000).expect("ring");
    let session = Session::start(open, settings, producer).expect("session");
    collect(&mut audio_out, Duration::from_millis(800));

    let frame = session.latest_spectrum().expect("a frame");
    assert_eq!(frame.center, center);
    let (peak, _) = frame
        .bins_db
        .iter()
        .enumerate()
        .max_by(|a, b| a.1.total_cmp(b.1))
        .expect("bins");
    // 1,000 Hz a bin at 1.024 MS/s: the station is an eighth of the rate above the middle.
    assert_eq!(peak, 512 + usize::try_from(offset / 1_000).expect("bins"));

    let status = session.status();
    let level = status.level_db.expect("a level");
    assert!((level + 6.0).abs() < 0.5, "level {level} dB");
    assert!(status.squelch_open);
    assert!(status.spectrum.expect("stats").frames > 0);
    let end = session.stop().expect("clean stop");
    assert_kept_up(end.samples_lost, "with a spectrum");
}

#[test]
fn the_latest_spectrum_is_the_newest_even_after_nobody_collected_for_a_while() {
    let mut settings = settings(48_000);
    settings.spectrum = Some(SpectrumOptions {
        fft_size: 1_024,
        window: Window::Hann,
        frame_rate: FrameRate::new(30).expect("fps"),
    });
    let station = synthetic::Station {
        frequency: settings.frequency,
        tone_hz: 1_000.0,
        deviation_hz: 0.0,
    };
    let (center, offset) = tuning(settings.frequency, settings.sample_rate).expect("tuning");
    let open = synthetic::open(station, center, settings.sample_rate, true);
    let (producer, mut audio_out) = audio_ring(48_000).expect("ring");
    let mut session = Session::start(open, settings, producer).expect("session");
    collect(&mut audio_out, Duration::from_millis(300));
    let _ = session.latest_spectrum();

    // Move the radio up 100 kHz, so the station appears 100 bins lower, and collect nothing
    // for a while: many frames are made and have nowhere to go.
    let moved = Frequency::from_hz(center.hz() + 100_000).expect("frequency");
    let station = session.settings().frequency;
    session.retune(moved, station).expect("retune");
    collect(&mut audio_out, Duration::from_millis(500));

    let frame = session.latest_spectrum().expect("a frame");
    let (peak, _) = frame
        .bins_db
        .iter()
        .enumerate()
        .max_by(|a, b| a.1.total_cmp(b.1))
        .expect("bins");
    let old = 512 + usize::try_from(offset / 1_000).expect("bins");
    assert_eq!(
        frame.center, moved,
        "the frame must be labelled with the new centre"
    );
    assert_eq!(
        peak,
        old - 100,
        "the frame shows the station where it used to be"
    );

    // A channel outside the captured band is refused and nothing changes.
    let far = Frequency::from_hz(moved.hz() + 5_000_000).expect("frequency");
    assert!(session.retune(moved, far).is_err());
    assert_eq!(session.settings().frequency, station);
    session.stop().expect("clean stop");
}

#[test]
fn the_mode_and_width_change_while_running() {
    let (mut session, mut audio_out) = start(48_000);
    collect(&mut audio_out, Duration::from_millis(500));
    let center = session.settings().center.expect("centre");
    let narrow = ChannelWidth::NARROW_25_KHZ;
    session
        .set_channel(DemodMode::FmNarrow, narrow, center)
        .expect("narrow");
    assert_eq!(session.settings().width, narrow);
    collect(&mut audio_out, Duration::from_millis(300));
    session
        .set_channel(DemodMode::FmWide, ChannelWidth::WIDE_200_KHZ, center)
        .expect("wide");
    // Longer than the audio ring holds, so what is measured was made after the change.
    collect(&mut audio_out, Duration::from_millis(1_500));
    let audio = collect(&mut audio_out, Duration::from_millis(1_000));
    let tone = level(&audio, 1_000.0, 48_000.0);
    assert!((tone - 1.0).abs() < 0.03, "the tone was {tone}");

    // A centre that would leave the station outside is refused, and nothing changes.
    let far = Frequency::from_hz(center.hz() + 5_000_000).expect("frequency");
    assert!(
        session
            .set_channel(DemodMode::FmNarrow, narrow, far)
            .is_err()
    );
    assert_eq!(session.settings().mode, DemodMode::FmWide);
    assert_eq!(session.settings().center, Some(center));
    session.stop().expect("clean stop");
}

#[test]
fn the_lowest_and_highest_rates_give_audio_for_wide_fm() {
    // 0.25 MS/s is less than wide FM wants: it is attempted all the same.
    for rate_hz in [250_000_u32, 3_200_000] {
        let mut settings = settings(48_000);
        settings.sample_rate = SampleRate::from_hz(rate_hz).expect("rate");
        let station = synthetic::Station {
            frequency: settings.frequency,
            tone_hz: 1_000.0,
            deviation_hz: 75_000.0,
        };
        let (center, _) = tuning(settings.frequency, settings.sample_rate).expect("tuning");
        let open = synthetic::open(station, center, settings.sample_rate, true);
        let (producer, mut audio_out) = audio_ring(48_000).expect("ring");
        let session = Session::start(open, settings, producer).expect("session");
        let audio = collect_over_a_second_of_audio(&mut audio_out, 48_000);
        assert!(audio.len() > 48_000, "{rate_hz}: {} samples", audio.len());
        // The middle one of the tenths of a second, so that one glitch on a busy computer does
        // not decide it. A debug build may lose samples throughout, which breaks the tone up.
        let mut tone: Vec<_> = audio[24_000..]
            .as_chunks::<4_800>()
            .0
            .iter()
            .map(|part| level(part, 1_000.0, 48_000.0))
            .collect();
        tone.sort_by(f64::total_cmp);
        if !cfg!(debug_assertions) {
            assert!(tone[tone.len() / 2] > 0.9, "{rate_hz}: {tone:.2?}");
        }
        assert!(session.status().captured > u64::from(rate_hz), "{rate_hz}");
        let end = session.stop().expect("clean stop");
        assert_kept_up(end.samples_lost, &format!("at {rate_hz} samples a second"));
    }
}

#[test]
fn a_delayed_station_is_heard_late_and_a_new_centre_empties_the_delay() {
    let mut settings = settings(48_000);
    settings.delay = messages::CaptureDelay::from_ms(1_000);
    let station = synthetic::Station {
        frequency: settings.frequency,
        tone_hz: 1_000.0,
        deviation_hz: 75_000.0,
    };
    let (center, _) = tuning(settings.frequency, settings.sample_rate).expect("tuning");
    let open = synthetic::open(station, center, settings.sample_rate, true);
    let (producer, mut audio_out) = audio_ring(48_000).expect("ring");
    let mut session = Session::start(open, settings, producer).expect("session");

    assert_eq!(collect(&mut audio_out, Duration::from_millis(700)).len(), 0);
    let heard = collect_over_a_second_of_audio(&mut audio_out, 48_000);
    let tone = level(&heard[heard.len() - 24_000..], 1_000.0, 48_000.0);
    assert!((tone - 1.0).abs() < 0.03, "the tone was {tone}");

    // What waits was heard at the old centre, so none of it comes out after the move.
    let moved = Frequency::from_hz(center.hz() + 25_000).expect("frequency");
    session
        .retune(moved, session.settings().frequency)
        .expect("retune");
    // Long enough for a slow debug build to play what was already past the delay.
    collect(&mut audio_out, Duration::from_millis(300));
    assert_eq!(collect(&mut audio_out, Duration::from_millis(500)).len(), 0);
    let back = collect(&mut audio_out, Duration::from_millis(1_000));
    assert_ne!(back.len(), 0);

    let end = session.stop().expect("clean stop");
    assert_kept_up(end.samples_lost, "delayed");
}
