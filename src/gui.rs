//! The window: connects the interface to the engine's controller and the real hardware.

use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use anyhow::{Context, Result};
#[cfg(feature = "audio_output")]
use engine::controller::Sound;
use engine::controller::{AudioSink, Backend, Defaults, Tones, Widths};
use engine::device::{self, DeviceError, OpenRadio};
use engine::runner::{FrameQueue, ListenSettings};
use engine::tuning::{Capture, Tuning, tune_station};
use messages::{
    CaptureDelay, ChannelWidth, Command, DeEmphasis, DemodMode, DeviceId, DeviceInfo, FrameRate,
    Frequency, Gain, SampleRate, Squelch, Tone, TunerBandwidth, Volume,
};
use settings::Config;

use crate::listen::{
    agc_speed_from_config, am_detector_from_config, de_emphasis_from_config, frequency_from_mhz,
    mode_from_config, spectrum_options,
};
use crate::logging::Toggle;
use crate::measure::{Opened, Receiver};
use crate::saver::Saver;

/// Where to start when no frequency has been saved and `--tune` gives none.
const DEFAULT_FREQUENCY_MHZ: f64 = 100.0;

/// The real radios and sound output.
#[derive(Default)]
struct Hardware {
    /// What was opened, for a measured run's record.
    opened: Arc<Mutex<Opened>>,
    devices: Vec<DeviceInfo>,
}

impl Hardware {
    fn note(&self, write: impl FnOnce(&mut Opened)) {
        // Nothing here can panic while holding it, and a poisoned record is still a record.
        write(&mut self.opened.lock().unwrap_or_else(PoisonError::into_inner));
    }
}

impl Backend for Hardware {
    fn devices(&mut self) -> Vec<DeviceInfo> {
        self.devices = device::list_devices();
        self.devices.clone()
    }

    fn open_radio(&mut self, id: &DeviceId) -> Result<OpenRadio, DeviceError> {
        let open = device::open(id)?;
        let name = self
            .devices
            .iter()
            .find(|d| d.id == *id)
            .map(|d| d.name.clone());
        let tuner = open.radio.tuner_name();
        self.note(|opened| {
            opened.radio = name;
            opened.tuner = tuner;
        });
        Ok(open)
    }

    #[cfg(feature = "audio_output")]
    fn open_audio(&mut self) -> Result<Box<dyn AudioSink>, String> {
        match engine::audio::device::AudioDevice::default_output() {
            Ok(found) => {
                let audio = format!(
                    "{}, {}, {} Hz",
                    engine::audio::device::AudioDevice::host_name(),
                    found.name(),
                    found.rate_hz()
                );
                self.note(|opened| opened.audio = Some(audio));
                Ok(Box::new(Speakers(found)))
            },
            Err(error) => {
                tracing::error!(event = "audio_open_failed", %error);
                Err(format!(
                    "Could not use the sound output: {error}. Check that one is connected and \
                     selected as the system default."
                ))
            },
        }
    }

    #[cfg(not(feature = "audio_output"))]
    fn open_audio(&mut self) -> Result<Box<dyn AudioSink>, String> {
        Err("This build has no sound output.".to_owned())
    }
}

#[cfg(feature = "audio_output")]
struct Speakers(engine::audio::device::AudioDevice);

#[cfg(feature = "audio_output")]
impl AudioSink for Speakers {
    fn rate_hz(&self) -> u32 {
        self.0.rate_hz()
    }

    fn play(
        self: Box<Self>,
        ring: ringbuf::HeapCons<f32>,
        volume: Volume,
        muted: bool,
    ) -> Result<Box<dyn Sound>, String> {
        match self.0.start(ring, volume, muted) {
            Ok(output) => Ok(Box::new(Playing(output))),
            Err(error) => {
                tracing::error!(event = "audio_start_failed", %error);
                Err(format!("The sound output would not start: {error}."))
            },
        }
    }
}

#[cfg(feature = "audio_output")]
struct Playing(engine::audio::device::AudioOutput);

#[cfg(feature = "audio_output")]
impl Sound for Playing {
    fn underruns(&self) -> u64 {
        self.0.control().underruns()
    }

    fn set_volume(&self, volume: Volume) {
        self.0.control().set_volume(volume);
    }

    fn set_muted(&self, muted: bool) {
        self.0.control().set_muted(muted);
    }
}

/// A saved value turned into what it stands for. One that cannot be is logged and ignored.
fn restored<S: std::fmt::Debug + Clone, T>(
    name: &'static str,
    saved: Option<S>,
    convert: impl FnOnce(S) -> Option<T>,
) -> Option<T> {
    let saved = saved?;
    let converted = convert(saved.clone());
    if converted.is_none() {
        tracing::warn!(event = "saved_value_ignored", name, value = ?saved, "out of range");
    }
    converted
}

/// What the receiver starts with: as it was left, and otherwise from the config.
fn defaults(config: &Config, tune: Option<f64>, frames: FrameQueue) -> Result<Defaults> {
    let session = &config.session;
    let saved_frequency = restored("frequency_hz", session.frequency_hz, Frequency::from_hz);
    let frequency = match tune {
        Some(mhz) => frequency_from_mhz(mhz)?,
        None => match saved_frequency {
            Some(frequency) => frequency,
            None => frequency_from_mhz(DEFAULT_FREQUENCY_MHZ)?,
        },
    };
    let mode = restored("mode", session.mode.as_deref(), mode_from_config)
        .or_else(|| mode_from_config(&config.demod.default_mode))
        .unwrap_or(DemodMode::FmWide);
    let mut widths = Widths::default();
    for (mode, key, saved) in [
        (DemodMode::FmWide, "wide_width_hz", session.wide_width_hz),
        (
            DemodMode::FmNarrow,
            "narrow_width_hz",
            session.narrow_width_hz,
        ),
        (DemodMode::Am, "am_width_hz", session.am_width_hz),
        (DemodMode::SsbUpper, "ssb_width_hz", session.ssb_width_hz),
    ] {
        if let Some(width) = restored(key, saved, ChannelWidth::from_hz) {
            widths.remember(mode, width);
        }
    }
    let width = widths.of(mode);
    let agc_speed =
        restored("ssb_agc", session.ssb_agc.as_deref(), agc_speed_from_config).unwrap_or_default();
    let mut tones = Tones::default();
    for (mode, key, saved) in [
        (DemodMode::FmWide, "tone_fm_w", session.tone_fm_w),
        (DemodMode::FmNarrow, "tone_fm_n", session.tone_fm_n),
        (DemodMode::Am, "tone_am", session.tone_am),
        (DemodMode::SsbUpper, "tone_usb", session.tone_usb),
        (DemodMode::SsbLower, "tone_lsb", session.tone_lsb),
    ] {
        let tone = restored(key, saved, |saved| {
            Tone::new(saved.on, i8::try_from(saved.db).ok()?)
        });
        if let Some(tone) = tone {
            tones.set(mode, tone);
        }
    }
    let am_detector = restored(
        "am_detector",
        session.am_detector.as_deref(),
        am_detector_from_config,
    )
    .unwrap_or_default();
    let sample_rate = SampleRate::from_hz(config.device.sample_rate.round() as u32)
        .context("the config's sample rate")?;
    // 0, or nonsense below it, is automatic.
    let filter = TunerBandwidth::from_hz(config.device.tuner_bandwidth.round() as u32);
    // 0 is no delay.
    let delay = restored(
        "capture_delay_ms",
        Some(config.device.capture_delay_ms).filter(|&ms| ms != 0),
        CaptureDelay::from_ms,
    );
    // The saved centre goes with the saved station, and only if it still holds it.
    let center = restored("center_hz", session.center_hz, Frequency::from_hz)
        .filter(|_| tune.is_none() && saved_frequency.is_some())
        .and_then(|center| {
            let left = Tuning {
                center,
                station: frequency,
            };
            let capture = Capture {
                rate: sample_rate,
                filter,
            };
            tune_station(left, frequency, capture, width)
        })
        .map(|tuning| tuning.center);
    // The config's value, or the same -60 dB if it is out of range.
    let threshold = restored("squelch_db", session.squelch_db, |db| {
        Squelch::from_db(db as f32)
    })
    .or_else(|| Squelch::from_db(config.demod.default_squelch as f32))
    .or_else(|| Squelch::from_db(-60.0))
    .context("the squelch threshold")?;
    let volume = restored("volume", session.volume, |level| Volume::new(level as f32));
    let volume = match volume {
        Some(volume) => volume,
        None => Volume::new(config.demod.default_volume as f32).with_context(|| {
            format!(
                "the config's default_volume {}",
                config.demod.default_volume
            )
        })?,
    };
    let manual_gain = restored("gain_db", session.gain_db, |db| {
        (-100.0..=100.0)
            .contains(&db)
            .then(|| Gain::from_tenths_db((db * 10.0).round() as i32))
    });
    let de_emphasis = restored(
        "de_emphasis",
        session.de_emphasis.as_deref(),
        de_emphasis_from_config,
    )
    .or_else(|| de_emphasis_from_config(&config.demod.de_emphasis))
    .unwrap_or(DeEmphasis::Off);
    Ok(Defaults {
        frames: Some(frames),
        listen: ListenSettings {
            frequency,
            center,
            sample_rate,
            filter,
            delay,
            mode,
            width,
            de_emphasis,
            am_detector,
            tone: Tone::default(),
            agc_speed,
            squelch: session.squelch_on.unwrap_or(false).then_some(threshold),
            dc_block: session.dc_block.unwrap_or(config.device.dc_block),
            gain: None,
            rtl_agc: session.rtl_agc.unwrap_or(false),
            // Replaced with the sound device's rate at Start.
            output_rate_hz: 48_000,
            spectrum: Some(spectrum_options(config)?),
        },
        tuner_agc: session.tuner_agc.unwrap_or(true),
        manual_gain,
        widths,
        tones,
        volume,
        muted: session.muted.unwrap_or(false),
        squelch_threshold: threshold,
        frame_rate: FrameRate::new(config.spectrum.fft_rate)
            .with_context(|| format!("the config's fft_rate {}", config.spectrum.fft_rate))?,
    })
}

/// The window's switch for detailed logging.
fn verbose(log: Toggle) -> ui::Verbose {
    ui::Verbose {
        is_on: Box::new({
            let log = log.clone();
            move || log.is_on()
        }),
        set: Box::new(move |on| {
            log.set(on).map_err(|error| {
                tracing::warn!(event = "log_verbosity_change_failed", error = %format!("{error:#}"));
                format!("Could not change the logging: {error:#}.")
            })
        }),
        limited: Toggle::limited(),
    }
}

/// Open the window and run until it is closed.
pub(crate) fn run(
    config: &Config,
    dir: &Path,
    tune: Option<f64>,
    log: Toggle,
    measure: Option<u64>,
) -> Result<()> {
    let queue = FrameQueue::new();
    let frames = queue.frames();
    let defaults = defaults(config, tune, queue)?;
    let display = ui::DisplayOptions {
        averaging: config.spectrum.spectrum_averaging,
        history_rows: config.spectrum.waterfall_history,
        color_map: config.spectrum.color_map.clone(),
        automatic_range: config.spectrum.auto_range,
        floor_db: config.spectrum.floor_db as f32,
        range_db: config.spectrum.range_db as f32,
        show_waterfall: config.ui.show_waterfall,
        new_rows_only: config.spectrum.waterfall_new_rows_only,
        frame_rate: defaults.frame_rate,
    };
    let layout = ui::Layout {
        width: config.ui.geometry.width,
        height: config.ui.geometry.height,
        maximized: config.ui.maximized,
        panel_shown: config.ui.panel_shown,
        panel_on_right: config.ui.panel_on_right,
        panel_width: config.ui.panel_width,
        folded_sections: config.ui.folded_sections.clone(),
    };
    let (commands, command_rx) = flume::unbounded();
    // Events are few; the spectrum frames, which are many, have a short queue of their own.
    let (event_tx, events) = flume::unbounded();
    let (save, saves) = flume::unbounded();
    let saver = Saver::spawn(dir.to_path_buf(), saves, event_tx.clone())
        .context("starting the settings writer")?;
    let settings = measure.map(|_| Receiver::of(&defaults, config.ui.show_waterfall));
    let opened: Arc<Mutex<Opened>> = Arc::default();
    let hardware = {
        let opened = Arc::clone(&opened);
        move || Hardware {
            opened,
            ..Hardware::default()
        }
    };
    let engine = engine::controller::spawn(hardware, defaults, command_rx, event_tx)
        .context("starting the engine")?;
    if measure.is_some() {
        // The engine looks for radios before it takes this, and chooses an only one.
        commands
            .send(Command::Start)
            .context("starting the receiver")?;
    }
    let shown = ui::run(
        commands.clone(),
        events,
        frames,
        display,
        &layout,
        save,
        verbose(log),
        measure.map(|seconds| ui::Measure {
            length: Duration::from_secs(seconds),
            cpu: Box::new(crate::measure::cpu_time),
        }),
    );
    saver.finish();
    // However the window ended, stop the radio and the sound before leaving.
    let _ = commands.send(Command::Quit);
    if engine.join().is_err() {
        anyhow::bail!("the engine stopped unexpectedly; see the log");
    }
    let report = shown.context("is there a desktop session?")?;
    if let (Some(report), Some(settings)) = (report, settings) {
        let opened = opened.lock().unwrap_or_else(PoisonError::into_inner);
        crate::measure::report(&report, &opened, &settings)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use settings::SavedTone;
    use settings::SessionConfig;

    use super::*;

    fn start(session: SessionConfig, tune: Option<f64>) -> Defaults {
        let config = Config {
            session,
            ..Config::default()
        };
        defaults(&config, tune, FrameQueue::new()).expect("defaults")
    }

    #[test]
    fn the_receiver_starts_as_it_was_left() {
        let left = SessionConfig {
            frequency_hz: Some(101_500_000),
            center_hz: Some(101_300_000),
            mode: Some("fm_n".into()),
            wide_width_hz: None,
            narrow_width_hz: Some(25_000),
            am_width_hz: Some(8_000),
            am_detector: Some("sync_upper".into()),
            tone_fm_w: None,
            tone_fm_n: None,
            tone_am: Some(SavedTone { on: true, db: 7 }),
            tone_usb: None,
            tone_lsb: None,
            ssb_width_hz: None,
            ssb_agc: Some("slow".into()),
            gain_db: Some(28.0),
            tuner_agc: Some(true),
            squelch_on: Some(true),
            squelch_db: Some(-45.0),
            muted: Some(true),
            ..SessionConfig::default()
        };
        let back = start(left.clone(), None);
        assert_eq!(back.listen.frequency.hz(), 101_500_000);
        assert_eq!(back.listen.center.map(Frequency::hz), Some(101_300_000));
        assert_eq!(back.listen.mode, DemodMode::FmNarrow);
        assert_eq!(back.listen.width.hz(), 25_000);
        // Automatic gain is on, and the manual step is still remembered.
        assert!(back.tuner_agc);
        assert_eq!(back.manual_gain, Some(Gain::from_tenths_db(280)));
        assert_eq!(back.listen.squelch, Some(back.squelch_threshold));
        assert!(back.muted);

        // `--tune` wins, and takes no notice of where the centre was.
        let tuned = start(left.clone(), Some(102.3));
        assert_eq!(tuned.listen.frequency.hz(), 102_300_000);
        assert_eq!(tuned.listen.center, None);

        // A centre too far from the station is replaced.
        let far = start(
            SessionConfig {
                center_hz: Some(90_000_000),
                ..left
            },
            None,
        );
        let center = far.listen.center.expect("placed").hz();
        assert!(center.abs_diff(101_500_000) < 1_000_000, "{center}");
    }

    #[test]
    fn saved_values_out_of_range_are_ignored_one_by_one() {
        let back = start(
            SessionConfig {
                frequency_hz: Some(0),
                mode: Some("morse".into()),
                gain_db: Some(f64::NAN),
                volume: Some(7.0),
                rtl_agc: Some(true),
                ..SessionConfig::default()
            },
            None,
        );
        assert_eq!(back.listen.frequency.hz(), 100_000_000);
        assert_eq!(back.listen.mode, DemodMode::FmWide);
        assert_eq!(back.manual_gain, None);
        assert!(back.volume.level() <= 1.0);
        assert!(back.listen.rtl_agc);
    }
}
