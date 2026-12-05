//! The window: connects the interface to the engine's controller and the real hardware.

use std::path::Path;

use anyhow::{Context, Result};
#[cfg(feature = "audio_output")]
use engine::controller::Sound;
use engine::controller::{AudioSink, Backend, Defaults};
use engine::device::{self, DeviceError, OpenRadio};
use engine::runner::{FrameQueue, ListenSettings};
use messages::{
    ChannelWidth, Command, DeEmphasis, DemodMode, DeviceId, DeviceInfo, FrameRate, Frequency,
    SampleRate, Squelch, TunerBandwidth, Volume,
};
use settings::Config;

use crate::listen::{
    de_emphasis_from_config, frequency_from_mhz, mode_from_config, spectrum_options,
};
use crate::logging::Toggle;
use crate::saver::Saver;

/// The tuned frequency is not saved between runs, so each starts here unless `--tune` says
/// otherwise.
const DEFAULT_FREQUENCY_MHZ: f64 = 100.0;

/// The real radios and sound output.
struct Hardware;

impl Backend for Hardware {
    fn devices(&mut self) -> Vec<DeviceInfo> {
        device::list_devices()
    }

    fn open_radio(&mut self, id: &DeviceId) -> Result<OpenRadio, DeviceError> {
        device::open(id)
    }

    #[cfg(feature = "audio_output")]
    fn open_audio(&mut self) -> Result<Box<dyn AudioSink>, String> {
        match engine::audio::device::AudioDevice::default_output() {
            Ok(found) => Ok(Box::new(Speakers(found))),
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

/// What the receiver starts with, from the config.
fn defaults(config: &Config, tune: Option<f64>, frames: FrameQueue) -> Result<Defaults> {
    let frequency: Frequency = frequency_from_mhz(tune.unwrap_or(DEFAULT_FREQUENCY_MHZ))?;
    let mode = mode_from_config(&config.demod.default_mode).unwrap_or(DemodMode::FmWide);
    let width = match mode {
        DemodMode::FmWide => ChannelWidth::WIDE_200_KHZ,
        DemodMode::FmNarrow => ChannelWidth::from_hz(12_500).context("default width")?,
    };
    let volume = config.demod.default_volume as f32;
    Ok(Defaults {
        frames: Some(frames),
        listen: ListenSettings {
            frequency,
            center: None,
            sample_rate: SampleRate::from_hz(config.device.sample_rate.round() as u32)
                .context("the config's sample rate")?,
            // 0, or nonsense below it, is automatic.
            filter: TunerBandwidth::from_hz(config.device.tuner_bandwidth.round() as u32),
            mode,
            width,
            de_emphasis: de_emphasis_from_config(&config.demod.de_emphasis)
                .unwrap_or(DeEmphasis::Off),
            // Off until the user switches it on in the window.
            squelch: None::<Squelch>,
            dc_block: config.device.dc_block,
            gain: None,
            rtl_agc: false,
            // Replaced with the sound device's rate at Start.
            output_rate_hz: 48_000,
            spectrum: Some(spectrum_options(config)?),
        },
        volume: Volume::new(volume)
            .with_context(|| format!("the config's default_volume {volume}"))?,
        muted: false,
        // The config's value, or the same -60 dB if it is out of range.
        squelch_threshold: Squelch::from_db(config.demod.default_squelch as f32)
            .or_else(|| Squelch::from_db(-60.0))
            .context("the squelch threshold")?,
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
pub(crate) fn run(config: &Config, dir: &Path, tune: Option<f64>, log: Toggle) -> Result<()> {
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
    let engine = engine::controller::spawn(|| Hardware, defaults, command_rx, event_tx)
        .context("starting the engine")?;
    let shown = ui::run(
        commands.clone(),
        events,
        frames,
        display,
        &layout,
        save,
        verbose(log),
    );
    saver.finish();
    // However the window ended, stop the radio and the sound before leaving.
    let _ = commands.send(Command::Quit);
    if engine.join().is_err() {
        anyhow::bail!("the engine stopped unexpectedly; see the log");
    }
    shown.context("is there a desktop session?")
}
