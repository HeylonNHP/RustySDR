//! The window: connects the interface to the engine's controller and the real hardware.

use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use anyhow::{Context, Result};
#[cfg(feature = "audio_output")]
use engine::controller::Sound;
use engine::controller::{
    AudioSink, Backend, Cuts, Defaults, NoiseReductions, Tones, Widths, ZeroTails,
};
use engine::demod::ModelFolder;
use engine::device::{self, DeviceError, OpenRadio, synthetic};
use engine::runner::{FrameQueue, ListenSettings};
use engine::tuning::{Capture, Tuning, tune_station};
use messages::{
    AudioCut, CaptureDelay, ChannelWidth, Command, DeEmphasis, DemodMode, DeviceId, DeviceInfo,
    FftSize, FlacLevel, FrameRate, Frequency, FrequencyCorrection, Gain, NoiseBlanking,
    NoiseMethod, NoiseReduction, RecordingRate, RecordingSettings, SampleRate, Squelch,
    StereoThreshold, Tone, TunerBandwidth, Volume, ZeroTail,
};
use settings::{Config, SavedNoiseMethod, SessionConfig};

use crate::logging::Toggle;
use crate::measure::{Opened, Receiver};
use crate::names::{
    agc_speed_from_config, am_detector_from_config, de_emphasis_from_config,
    direct_sampling_from_config, frequency_from_mhz, mode_from_config,
    recording_format_from_config, spectrum_options, stereo_from_config,
};
use crate::options::{SquelchChoice, WindowArgs};
use crate::saver::Saver;

/// Where to start when no frequency has been saved and `--tune` gives none.
const DEFAULT_FREQUENCY_MHZ: f64 = 100.0;

/// The name the made-up station goes by in the list of radios.
const SYNTHETIC: &str = "synthetic";

/// The real radios and sound output, or the made-up station of `--synthetic`.
#[derive(Default)]
struct Hardware {
    /// What was opened, for a measured run's record.
    opened: Arc<Mutex<Opened>>,
    devices: Vec<DeviceInfo>,
    synthetic: Option<(synthetic::Station, SampleRate)>,
}

impl Hardware {
    fn note(&self, write: impl FnOnce(&mut Opened)) {
        // Nothing here can panic while holding it, and a poisoned record is still a record.
        write(&mut self.opened.lock().unwrap_or_else(PoisonError::into_inner));
    }
}

impl Backend for Hardware {
    fn devices(&mut self) -> Vec<DeviceInfo> {
        self.devices = if self.synthetic.is_some() {
            vec![DeviceInfo {
                id: DeviceId(SYNTHETIC.into()),
                name: "Made-up station".into(),
            }]
        } else {
            device::list_devices()
        };
        self.devices.clone()
    }

    fn open_radio(&mut self, id: &DeviceId) -> Result<OpenRadio, DeviceError> {
        let open = match self.synthetic {
            // The receiver moves the centre where it wants it.
            Some((station, rate)) => synthetic::open(station, station.frequency, rate, true),
            None => device::open(id)?,
        };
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

/// The recorder as it was left, and the folder it records into. A relative folder is inside the
/// config folder.
fn recording_defaults(config: &Config, dir: &Path) -> (RecordingSettings, PathBuf) {
    let recording = &config.recording;
    let recording_settings = RecordingSettings {
        format: restored(
            "recording format",
            Some(recording.format.as_str()),
            recording_format_from_config,
        )
        .unwrap_or_default(),
        rate: restored(
            "recording sample rate",
            Some(recording.sample_rate),
            RecordingRate::from_hz,
        )
        .unwrap_or_default(),
        stereo: recording.stereo,
        skip_silence: recording.skip_silence,
        flac_level: restored(
            "recording FLAC level",
            Some(recording.flac_level),
            FlacLevel::new,
        )
        .unwrap_or_default(),
    };
    (recording_settings, dir.join(&recording.folder))
}

/// Each mode's channel width as it was left.
fn widths(session: &SessionConfig) -> Widths {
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
    widths
}

/// Each mode's audio cuts as they were left.
fn cuts(session: &SessionConfig) -> Cuts {
    let mut cuts = Cuts::default();
    for (mode, key, saved) in [
        (DemodMode::FmWide, "cut_fm_w", session.cut_fm_w),
        (DemodMode::FmNarrow, "cut_fm_n", session.cut_fm_n),
        (DemodMode::Am, "cut_am", session.cut_am),
        (DemodMode::SsbUpper, "cut_usb", session.cut_usb),
        (DemodMode::SsbLower, "cut_lsb", session.cut_lsb),
    ] {
        let cut = restored(key, saved, |saved| {
            Some(AudioCut {
                high_pass: saved.high_pass,
                low_pass: saved.low_pass,
            })
        });
        if let Some(cut) = cut {
            cuts.set(mode, cut);
        }
    }
    cuts
}

/// Each mode's zero-tail squelch as it was left.
fn zero_tails(session: &SessionConfig) -> ZeroTails {
    let mut zero_tails = ZeroTails::default();
    for (mode, key, saved) in [
        (DemodMode::FmWide, "tail_fm_w", session.tail_fm_w),
        (DemodMode::FmNarrow, "tail_fm_n", session.tail_fm_n),
        (DemodMode::Am, "tail_am", session.tail_am),
        (DemodMode::SsbUpper, "tail_usb", session.tail_usb),
        (DemodMode::SsbLower, "tail_lsb", session.tail_lsb),
    ] {
        let usual = zero_tails.of(mode);
        let zero_tail = restored(key, saved, |saved| {
            let margin_ms = match saved.margin_ms {
                Some(margin_ms) => u8::try_from(margin_ms).ok()?,
                None => usual.margin_ms(),
            };
            ZeroTail::new(saved.on, u16::try_from(saved.hold_ms).ok()?, margin_ms)
        });
        if let Some(zero_tail) = zero_tail {
            zero_tails.set(mode, zero_tail);
        }
    }
    zero_tails
}

/// Each mode's tone control as it was left.
fn tones(session: &SessionConfig) -> Tones {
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
    tones
}

/// The noise blanker as it was left.
fn noise_blanking(session: &SessionConfig) -> NoiseBlanking {
    restored("nb", session.nb, |saved| {
        NoiseBlanking::new(saved.on, u8::try_from(saved.times).ok()?)
    })
    .unwrap_or_default()
}

/// A noise-reduction method as the config names it; one this version does not know is the
/// spectral method.
fn noise_method_from_config(saved: SavedNoiseMethod) -> NoiseMethod {
    match saved {
        SavedNoiseMethod::Spectral => NoiseMethod::Spectral,
        SavedNoiseMethod::Neural => NoiseMethod::Neural,
        SavedNoiseMethod::Other => {
            tracing::warn!(
                event = "saved_value_ignored",
                name = "nr method",
                "unknown method"
            );
            NoiseMethod::Spectral
        },
    }
}

/// Each mode's noise reduction as it was left.
fn noise_reductions(session: &SessionConfig) -> NoiseReductions {
    let mut reductions = NoiseReductions::default();
    for (mode, key, saved) in [
        (DemodMode::FmNarrow, "nr_fm_n", session.nr_fm_n),
        (DemodMode::Am, "nr_am", session.nr_am),
        (DemodMode::SsbUpper, "nr_usb", session.nr_usb),
        (DemodMode::SsbLower, "nr_lsb", session.nr_lsb),
    ] {
        let reduction = restored(key, saved, |saved| {
            let reduction = NoiseReduction::new(saved.on, u8::try_from(saved.db).ok()?)?;
            Some(reduction.with_method(noise_method_from_config(saved.method)))
        });
        if let Some(reduction) = reduction {
            reductions.set(mode, reduction);
        }
    }
    reductions
}

/// What the receiver starts with: as it was left, and otherwise from the config.
/// The radio's front-end settings as the session left them.
fn hardware_from(session: &SessionConfig) -> messages::Hardware {
    messages::Hardware {
        correction: session
            .ppm
            .and_then(|ppm| i32::try_from(ppm).ok())
            .and_then(FrequencyCorrection::from_ppm)
            .unwrap_or_default(),
        direct_sampling: session
            .direct_sampling
            .as_deref()
            .and_then(direct_sampling_from_config)
            .unwrap_or_default(),
        offset_tuning: session.offset_tuning.unwrap_or(false),
        bias_tee: session.bias_tee.unwrap_or(false),
    }
}

fn defaults(
    config: &Config,
    dir: &Path,
    args: &WindowArgs,
    frames: FrameQueue,
) -> Result<Defaults> {
    let session = &config.session;
    let saved_frequency = restored("frequency_hz", session.frequency_hz, Frequency::from_hz);
    let frequency = match args.tune {
        Some(mhz) => frequency_from_mhz(mhz)?,
        None => match saved_frequency {
            Some(frequency) => frequency,
            None => frequency_from_mhz(DEFAULT_FREQUENCY_MHZ)?,
        },
    };
    let mode = args
        .mode()
        .or_else(|| restored("mode", session.mode.as_deref(), mode_from_config))
        .or_else(|| mode_from_config(&config.demod.default_mode))
        .unwrap_or(DemodMode::FmWide);
    let widths = widths(session);
    let width = args.width()?.unwrap_or_else(|| widths.of(mode));
    let agc_speed =
        restored("ssb_agc", session.ssb_agc.as_deref(), agc_speed_from_config).unwrap_or_default();
    let zero_tails = zero_tails(session);
    let cuts = cuts(session);
    let cut = cuts.of(mode);
    // Replaced by the controller with the mode's.
    let zero_tail = zero_tails.of(mode);
    let tones = tones(session);
    let noise_reductions = noise_reductions(session);
    let stereo =
        restored("stereo", session.stereo.as_deref(), stereo_from_config).unwrap_or_default();
    let stereo_threshold = restored("stereo_threshold_db", session.stereo_threshold_db, |db| {
        StereoThreshold::new(u8::try_from(db).ok()?)
    })
    .unwrap_or_default();
    let click_suppressor = session.click_suppressor.unwrap_or(true);
    let noise_blanking = noise_blanking(session);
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
        .filter(|_| args.tune.is_none() && saved_frequency.is_some())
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
    let (squelch, threshold) = match args.squelch()? {
        Some(SquelchChoice::At(asked)) => (Some(asked), asked),
        Some(SquelchChoice::Off) => (None, threshold),
        None => (
            session.squelch_on.unwrap_or(false).then_some(threshold),
            threshold,
        ),
    };
    let volume = restored("volume", session.volume, |level| Volume::new(level as f32));
    let asked_volume = args.volume()?;
    let volume = match asked_volume.or(volume) {
        Some(volume) => volume,
        None => Volume::new(config.demod.default_volume as f32).with_context(|| {
            format!(
                "the config's default_volume {}",
                config.demod.default_volume
            )
        })?,
    };
    let asked_gain = args.gain()?;
    let saved_gain = restored("gain_db", session.gain_db, |db| {
        (-100.0..=100.0)
            .contains(&db)
            .then(|| Gain::from_tenths_db((db * 10.0).round() as i32))
    });
    let de_emphasis = args
        .de_emphasis()
        .or_else(|| {
            restored(
                "de_emphasis",
                session.de_emphasis.as_deref(),
                de_emphasis_from_config,
            )
        })
        .or_else(|| de_emphasis_from_config(&config.demod.de_emphasis))
        .unwrap_or(DeEmphasis::Off);
    let (recording_settings, recording_folder) = recording_defaults(config, dir);
    Ok(Defaults {
        recording: recording_settings,
        recording_folder,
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
            cut,
            noise_reduction: NoiseReduction::default(),
            noise_blanking,
            // Leaked once, here: `defaults` is built once per run.
            models: ModelFolder::new(dir.join("models")),
            stereo,
            stereo_threshold,
            click_suppressor,
            agc_speed,
            zero_tail,
            squelch,
            dc_block: args.dc_block || session.dc_block.unwrap_or(config.device.dc_block),
            gain: None,
            rtl_agc: session.rtl_agc.unwrap_or(false),
            hardware: hardware_from(session),
            // Replaced with the sound device's rate at Start.
            output_rate_hz: 48_000,
            spectrum: Some(spectrum_options(config)?),
        },
        tuner_agc: asked_gain.is_none() && session.tuner_agc.unwrap_or(true),
        manual_gain: asked_gain.or(saved_gain),
        widths,
        tones,
        cuts,
        noise_reductions,
        zero_tails,
        volume,
        muted: session.muted.unwrap_or(false),
        squelch_threshold: threshold,
        frame_rate: FrameRate::new(config.spectrum.fft_rate)
            .with_context(|| format!("the config's fft_rate {}", config.spectrum.fft_rate))?,
        fft_size: FftSize::new(config.spectrum.fft_size)
            .with_context(|| format!("the config's fft_size {}", config.spectrum.fft_size))?,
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

/// The scanner's saved channel lists: the built-in ones and those in the config directory.
fn channel_lists(dir: &Path) -> ui::ChannelLists {
    let say = |error: settings::ConfigError| error.to_string();
    ui::ChannelLists {
        list: Box::new({
            let dir = dir.to_path_buf();
            move || {
                settings::channel_lists::list(&dir)
                    .map(|entries| {
                        entries
                            .into_iter()
                            .map(|e| ui::ChannelListInfo {
                                name: e.name,
                                built_in: e.built_in,
                            })
                            .collect()
                    })
                    .map_err(say)
            }
        }),
        load: Box::new({
            let dir = dir.to_path_buf();
            move |name| settings::channel_lists::load(&dir, name).map_err(say)
        }),
        save: Box::new({
            let dir = dir.to_path_buf();
            move |name, csv| {
                let saved = settings::channel_lists::save(&dir, name, csv);
                if saved.is_ok() {
                    tracing::info!(event = "channel_list_saved", name);
                }
                saved.map_err(say)
            }
        }),
        delete: Box::new({
            let dir = dir.to_path_buf();
            move |name| {
                let deleted = settings::channel_lists::delete(&dir, name);
                if deleted.is_ok() {
                    tracing::info!(event = "channel_list_deleted", name);
                }
                deleted.map_err(say)
            }
        }),
    }
}

/// Set when Ctrl-C or the system asks the program to end, so that it can end as for a closed
/// window, with any recording finished. A second Ctrl-C ends it at once. Unix only.
fn quit_requested() -> Arc<AtomicBool> {
    let quit = Arc::new(AtomicBool::new(false));
    #[cfg(unix)]
    {
        use signal_hook::consts::{SIGINT, SIGTERM};
        use signal_hook::flag;

        // First, so that it sees the flag as the earlier signal left it.
        let registered = flag::register_conditional_shutdown(SIGINT, 1, Arc::clone(&quit))
            .and_then(|_| flag::register(SIGINT, Arc::clone(&quit)))
            .and_then(|_| flag::register(SIGTERM, Arc::clone(&quit)));
        if let Err(error) = registered {
            tracing::warn!(event = "signal_unavailable", %error, "Ctrl-C will not stop cleanly");
        }
    }
    quit
}

/// Open the window and run until it is closed.
pub(crate) fn run(
    config: &Config,
    dir: &Path,
    args: &WindowArgs,
    log: Toggle,
    measure: Option<u64>,
) -> Result<()> {
    let queue = FrameQueue::new();
    let frames = queue.frames();
    let defaults = defaults(config, dir, args, queue)?;
    let synthetic = args.synthetic.then(|| {
        let listen = &defaults.listen;
        let station = synthetic::Station {
            frequency: listen.frequency,
            tone_hz: 1_000.0,
            // The station is FM whatever the mode.
            deviation_hz: engine::demod::peak_deviation_hz(listen.mode, listen.width)
                .unwrap_or(2_500.0) as f32,
        };
        (station, listen.sample_rate)
    });
    let display = ui::DisplayOptions {
        averaging: config.spectrum.spectrum_averaging,
        history_rows: config.spectrum.waterfall_history,
        color_map: config.spectrum.color_map.clone(),
        automatic_range: config.spectrum.auto_range,
        floor_db: config.spectrum.floor_db as f32,
        range_db: config.spectrum.range_db as f32,
        auto_range_db: config.spectrum.auto_range_db as f32,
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
        plot_percent: config.ui.plot_percent,
        folded_sections: config.ui.folded_sections.clone(),
        scanner: ui::ScannerStart {
            settings: ui::ScannerSaved {
                range: config.scanner.range,
                from: config.scanner.from.clone(),
                to: config.scanner.to.clone(),
                threshold_db: config.scanner.threshold_db as f32,
                settle_ms: config.scanner.settle_ms.clone(),
                resume_s: config.scanner.resume_s.clone(),
                hold_s: config.scanner.hold_s.clone(),
                excluded_hz: config.scanner.excluded_hz.clone(),
            },
            // Not there yet is the same as an empty list.
            channels_csv: std::fs::read_to_string(dir.join(settings::store::CHANNELS_FILE))
                .unwrap_or_default(),
        },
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
            synthetic,
            ..Hardware::default()
        }
    };
    let (downloads, model_fetch) = model_downloads(dir, &event_tx);
    let engine = engine::controller::spawn(hardware, defaults, command_rx, event_tx)
        .context("starting the engine")?;
    let shown = ui::run(
        commands.clone(),
        events,
        frames,
        display,
        &layout,
        save,
        verbose(log),
        ui::Startup {
            start: args.start || args.scan || args.record || measure.is_some(),
            scan: args.scan,
            record: args.record,
            measure: measure.map(|seconds| ui::Measure {
                length: Duration::from_secs(seconds),
                cpu: Box::new(crate::measure::cpu_time),
            }),
            quit: quit_requested(),
            channel_lists: Some(channel_lists(dir)),
            models: model_fetch,
        },
    );
    saver.finish();
    #[cfg(feature = "model_download")]
    if let Some(downloads) = &downloads {
        downloads.finish();
    }
    #[cfg(not(feature = "model_download"))]
    let () = downloads;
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
mod tests;

/// The downloader for the neural model, to stop at the end, and what the window asks it with.
#[cfg(feature = "model_download")]
fn model_downloads(
    dir: &Path,
    events: &flume::Sender<messages::Event>,
) -> (
    Option<Arc<crate::models::Downloads>>,
    Option<ui::ModelDownloads>,
) {
    let downloads = Arc::new(crate::models::Downloads::new(
        dir.join("models"),
        events.clone(),
    ));
    let asked = ui::ModelDownloads {
        start: Box::new({
            let downloads = Arc::clone(&downloads);
            move || downloads.start()
        }),
        cancel: Box::new({
            let downloads = Arc::clone(&downloads);
            move || downloads.cancel()
        }),
    };
    (Some(downloads), Some(asked))
}

#[cfg(not(feature = "model_download"))]
fn model_downloads(
    _: &Path,
    _: &flume::Sender<messages::Event>,
) -> ((), Option<ui::ModelDownloads>) {
    ((), None)
}
