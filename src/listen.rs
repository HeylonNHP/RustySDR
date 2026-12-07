//! `--listen`: tune to a station and play it.
//!
//! Until the interface exists, this is the way to hear the receiver. It runs the whole chain:
//! the radio (or a synthetic station), the front end, the demodulator and the sound output.
// Without sound output most of this has nothing to call it.
#![cfg_attr(not(feature = "audio_output"), allow(dead_code, unused_imports))]

use std::io::{IsTerminal, Read, Write};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use clap::{Args, ValueEnum};
use engine::device::{self, OpenRadio, synthetic};
use engine::runner::{ListenSettings, Session, SpectrumOptions, Status, tuning};
use engine::spectrum::Window;
use messages::{
    AgcSpeed, AmDetector, AudioCut, ChannelWidth, DeEmphasis, DemodMode, DirectSampling, FrameRate,
    Frequency, Gain, Hardware, RecordingFormat, SampleRate, Squelch, StereoMode, StereoThreshold,
    Tone, Volume, ZeroTail,
};
use settings::Config;

use crate::spectrum_view;

/// Until a squelch has been tuned to a real receiver, start quiet: an empty channel is loud.
const DEFAULT_VOLUME: f32 = 0.3;
const NARROW_DEFAULT_WIDTH_HZ: u32 = 12_500;
/// How often the status is checked while listening.
const POLL: Duration = Duration::from_millis(250);
/// Columns of the terminal spectrum: with the level beside it, fits 80 columns.
const SPECTRUM_COLUMNS: usize = 60;

#[derive(Debug, Args)]
pub(crate) struct ListenArgs {
    /// Play a station: its frequency in MHz, for example 100.1. Press Enter to stop.
    #[arg(long, value_name = "MHZ")]
    pub listen: Option<f64>,
    /// With --listen: play a made-up station with a 1 kHz tone instead of using a radio.
    #[arg(long, requires = "listen")]
    synthetic: bool,
    /// With --listen: wide or narrow FM. The default is the config's `default_mode`.
    #[arg(long, value_enum, requires = "listen")]
    mode: Option<ModeArg>,
    /// With --listen: channel width in kHz. The default is 200 for wide FM, 12.5 for narrow.
    #[arg(long, value_name = "KHZ", requires = "listen")]
    width: Option<f64>,
    /// With --listen: de-emphasis. The default is the config's `de_emphasis`.
    #[arg(long, value_enum, requires = "listen")]
    de_emphasis: Option<DeEmphasisArg>,
    /// With --listen: squelch in dB (-120 to 0), or `off`. The default is the config's
    /// `default_squelch`.
    #[arg(long, value_name = "DB", requires = "listen")]
    squelch: Option<String>,
    /// With --listen: volume from 0 to 1. The default is 0.3.
    #[arg(long, value_name = "LEVEL", requires = "listen")]
    volume: Option<f32>,
    /// With --listen: fixed tuner gain in dB. The default is the tuner's automatic gain.
    #[arg(long, value_name = "DB", requires = "listen")]
    gain: Option<f64>,
    /// With --listen: remove the radio's DC spike. The default is the config's `dc_block`.
    #[arg(long, requires = "listen")]
    dc_block: bool,
    /// With --listen: draw a rough spectrum in the terminal, with the station marked.
    #[arg(long, requires = "listen")]
    spectrum: bool,
    /// With --listen: stop after this many seconds instead of waiting for Enter.
    #[arg(long, value_name = "SECONDS", requires = "listen")]
    seconds: Option<u64>,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum ModeArg {
    /// Broadcast FM, 200 kHz wide.
    #[value(name = "fm-wide")]
    FmWide,
    /// Narrow FM: two-way radio, 12.5 or 25 kHz.
    #[value(name = "fm-narrow")]
    FmNarrow,
    /// AM: aircraft and broadcast.
    #[value(name = "am")]
    Am,
    /// Single sideband, upper.
    #[value(name = "usb")]
    Usb,
    /// Single sideband, lower.
    #[value(name = "lsb")]
    Lsb,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum DeEmphasisArg {
    #[value(name = "off")]
    Off,
    #[value(name = "50us")]
    Us50,
    #[value(name = "75us")]
    Us75,
}

impl From<ModeArg> for DemodMode {
    fn from(mode: ModeArg) -> Self {
        match mode {
            ModeArg::FmWide => Self::FmWide,
            ModeArg::FmNarrow => Self::FmNarrow,
            ModeArg::Am => Self::Am,
            ModeArg::Usb => Self::SsbUpper,
            ModeArg::Lsb => Self::SsbLower,
        }
    }
}

impl From<DeEmphasisArg> for DeEmphasis {
    fn from(arg: DeEmphasisArg) -> Self {
        match arg {
            DeEmphasisArg::Off => Self::Off,
            DeEmphasisArg::Us50 => Self::Us50,
            DeEmphasisArg::Us75 => Self::Us75,
        }
    }
}

/// The mode the config names, if this build can demodulate it.
pub(crate) fn mode_from_config(name: &str) -> Option<DemodMode> {
    match name {
        "fm_w" => Some(DemodMode::FmWide),
        "fm_n" => Some(DemodMode::FmNarrow),
        "am" => Some(DemodMode::Am),
        "usb" => Some(DemodMode::SsbUpper),
        "lsb" => Some(DemodMode::SsbLower),
        _ => None,
    }
}

/// The config's name for a mode.
pub(crate) fn mode_name(mode: DemodMode) -> &'static str {
    match mode {
        DemodMode::FmWide => "fm_w",
        DemodMode::FmNarrow => "fm_n",
        DemodMode::Am => "am",
        DemodMode::SsbUpper => "usb",
        DemodMode::SsbLower => "lsb",
    }
}

/// The config's name for an AM detector.
pub(crate) fn am_detector_name(detector: AmDetector) -> &'static str {
    match detector {
        AmDetector::Envelope => "envelope",
        AmDetector::Synchronous => "sync",
        AmDetector::SynchronousUpper => "sync_upper",
        AmDetector::SynchronousLower => "sync_lower",
    }
}

pub(crate) fn am_detector_from_config(name: &str) -> Option<AmDetector> {
    [
        AmDetector::Envelope,
        AmDetector::Synchronous,
        AmDetector::SynchronousUpper,
        AmDetector::SynchronousLower,
    ]
    .into_iter()
    .find(|&detector| am_detector_name(detector) == name)
}

/// The config's name for a direct sampling setting.
pub(crate) fn direct_sampling_name(mode: DirectSampling) -> &'static str {
    match mode {
        DirectSampling::Off => "off",
        DirectSampling::IBranch => "i",
        DirectSampling::QBranch => "q",
    }
}

pub(crate) fn direct_sampling_from_config(name: &str) -> Option<DirectSampling> {
    [
        DirectSampling::Off,
        DirectSampling::IBranch,
        DirectSampling::QBranch,
    ]
    .into_iter()
    .find(|&mode| direct_sampling_name(mode) == name)
}

/// The config's name for wide FM's stereo setting.
pub(crate) fn stereo_name(stereo: StereoMode) -> &'static str {
    match stereo {
        StereoMode::Mono => "mono",
        StereoMode::Stereo => "stereo",
        StereoMode::Auto => "auto",
    }
}

pub(crate) fn stereo_from_config(name: &str) -> Option<StereoMode> {
    [StereoMode::Mono, StereoMode::Stereo, StereoMode::Auto]
        .into_iter()
        .find(|&stereo| stereo_name(stereo) == name)
}

/// The config's name for a recording format.
pub(crate) fn recording_format_name(format: RecordingFormat) -> &'static str {
    match format {
        RecordingFormat::Flac => "flac",
        RecordingFormat::Wav => "wav",
    }
}

pub(crate) fn recording_format_from_config(name: &str) -> Option<RecordingFormat> {
    [RecordingFormat::Flac, RecordingFormat::Wav]
        .into_iter()
        .find(|&format| recording_format_name(format) == name)
}

/// The config's name for SSB's gain speed.
pub(crate) fn agc_speed_name(speed: AgcSpeed) -> &'static str {
    match speed {
        AgcSpeed::Fast => "fast",
        AgcSpeed::Medium => "medium",
        AgcSpeed::Slow => "slow",
    }
}

pub(crate) fn agc_speed_from_config(name: &str) -> Option<AgcSpeed> {
    [AgcSpeed::Fast, AgcSpeed::Medium, AgcSpeed::Slow]
        .into_iter()
        .find(|&speed| agc_speed_name(speed) == name)
}

/// The config's name for a de-emphasis.
pub(crate) fn de_emphasis_name(de_emphasis: DeEmphasis) -> &'static str {
    match de_emphasis {
        DeEmphasis::Off => "off",
        DeEmphasis::Us50 => "50us",
        DeEmphasis::Us75 => "75us",
    }
}

pub(crate) fn de_emphasis_from_config(name: &str) -> Option<DeEmphasis> {
    match name {
        "off" | "none" => Some(DeEmphasis::Off),
        "50us" => Some(DeEmphasis::Us50),
        "75us" => Some(DeEmphasis::Us75),
        _ => None,
    }
}

fn window_from_config(name: &str) -> Option<Window> {
    match name {
        "hann" => Some(Window::Hann),
        "hamming" => Some(Window::Hamming),
        "blackman" => Some(Window::Blackman),
        "bartlett" => Some(Window::Bartlett),
        _ => None,
    }
}

/// The spectrum settings from the config.
pub(crate) fn spectrum_options(config: &Config) -> Result<SpectrumOptions> {
    let spectrum = &config.spectrum;
    Ok(SpectrumOptions {
        fft_size: spectrum.fft_size as usize,
        window: window_from_config(&spectrum.fft_window).with_context(|| {
            format!(
                "the config's fft_window `{}` is not known",
                spectrum.fft_window
            )
        })?,
        frame_rate: FrameRate::new(spectrum.fft_rate)
            .with_context(|| format!("the config's fft_rate {}", spectrum.fft_rate))?,
    })
}

/// `off`, or a level in decibels.
fn parse_squelch(text: &str) -> Result<Option<Squelch>> {
    if text.eq_ignore_ascii_case("off") {
        return Ok(None);
    }
    let db: f32 = text
        .parse()
        .with_context(|| format!("squelch must be `off` or a number of dB, not `{text}`"))?;
    Squelch::from_db(db)
        .map(Some)
        .with_context(|| format!("squelch {db} dB is outside -120 to 0"))
}

pub(crate) fn frequency_from_mhz(mhz: f64) -> Result<Frequency> {
    if !mhz.is_finite() || mhz <= 0.0 {
        bail!("{mhz} MHz is not a frequency");
    }
    Frequency::from_hz((mhz * 1e6).round() as u64)
        .with_context(|| format!("{mhz} MHz is not a frequency"))
}

fn width_from_khz(khz: f64) -> Result<ChannelWidth> {
    ChannelWidth::from_hz((khz * 1e3).round() as u32)
        .with_context(|| format!("a channel {khz} kHz wide is outside what is supported"))
}

/// Work out what to play from the options, falling back to the config.
fn listen_settings(
    args: &ListenArgs,
    config: &Config,
    frequency: Frequency,
    output_rate_hz: u32,
) -> Result<ListenSettings> {
    let mode = match args.mode {
        Some(mode) => mode.into(),
        None => mode_from_config(&config.demod.default_mode).unwrap_or_else(|| {
            tracing::warn!(
                event = "mode_unsupported",
                mode = %config.demod.default_mode,
                "the config's default mode is not available yet; using wide FM",
            );
            DemodMode::FmWide
        }),
    };
    let width = match (args.width, mode) {
        (Some(khz), _) => width_from_khz(khz)?,
        (None, DemodMode::FmWide) => ChannelWidth::WIDE_200_KHZ,
        (None, DemodMode::FmNarrow) => {
            ChannelWidth::from_hz(NARROW_DEFAULT_WIDTH_HZ).context("default width")?
        },
        (None, DemodMode::Am) => ChannelWidth::AM_10_KHZ,
        (None, DemodMode::SsbUpper | DemodMode::SsbLower) => ChannelWidth::SSB_2_7_KHZ,
    };
    let de_emphasis = match args.de_emphasis {
        Some(arg) => arg.into(),
        None => de_emphasis_from_config(&config.demod.de_emphasis).unwrap_or(DeEmphasis::Off),
    };
    let squelch = match &args.squelch {
        Some(text) => parse_squelch(text)?,
        None => Squelch::from_db(config.demod.default_squelch as f32),
    };
    let gain = args
        .gain
        .map(|db| Gain::from_tenths_db((db * 10.0).round() as i32));
    Ok(ListenSettings {
        frequency,
        center: None,
        sample_rate: SampleRate::from_hz(config.device.sample_rate.round() as u32)
            .context("the config's sample rate")?,
        filter: None,
        delay: None,
        mode,
        width,
        de_emphasis,
        am_detector: AmDetector::Envelope,
        tone: Tone::default(),
        cut: AudioCut::default(),
        stereo: StereoMode::default(),
        stereo_threshold: StereoThreshold::default(),
        click_suppressor: true,
        agc_speed: AgcSpeed::default(),
        zero_tail: ZeroTail::DEFAULT,
        squelch,
        dc_block: args.dc_block || config.device.dc_block,
        gain,
        rtl_agc: false,
        hardware: Hardware::default(),
        output_rate_hz,
        spectrum: args
            .spectrum
            .then(|| spectrum_options(config))
            .transpose()?,
    })
}

fn open_source(args: &ListenArgs, settings: ListenSettings) -> Result<OpenRadio> {
    if args.synthetic {
        let (center, _) = tuning(settings.frequency, settings.sample_rate)?;
        let station = synthetic::Station {
            frequency: settings.frequency,
            tone_hz: 1_000.0,
            deviation_hz: messages_deviation(settings),
        };
        return Ok(synthetic::open(station, center, settings.sample_rate, true));
    }
    let devices = device::list_devices();
    for found in &devices {
        println!("found {}: {}", found.id.0, found.name);
    }
    if devices.len() > 1 {
        bail!("several radios are attached; leave one plugged in");
    }
    let chosen = device::only_device(&devices)
        .context("no radio found (use --synthetic to hear a made-up station)")?;
    Ok(device::open(&chosen.id)?)
}

fn messages_deviation(settings: ListenSettings) -> f32 {
    // The synthetic station is FM whatever the mode.
    engine::demod::peak_deviation_hz(settings.mode, settings.width).unwrap_or(2_500.0) as f32
}

/// Set when the user asks to stop: Enter, or Ctrl-C on Unix.
fn stop_requested() -> Arc<AtomicBool> {
    let flag = Arc::new(AtomicBool::new(false));
    #[cfg(unix)]
    for signal in [signal_hook::consts::SIGINT, signal_hook::consts::SIGTERM] {
        if let Err(error) = signal_hook::flag::register(signal, Arc::clone(&flag)) {
            tracing::warn!(event = "signal_unavailable", signal, %error, "Ctrl-C will not stop cleanly");
        }
    }
    let on_enter = Arc::clone(&flag);
    let reader = std::thread::Builder::new()
        .name("stdin".into())
        .spawn(move || {
            let mut byte = [0_u8; 1];
            // End of input (a closed stdin) is not a request to stop.
            if matches!(std::io::stdin().read(&mut byte), Ok(1)) {
                on_enter.store(true, Ordering::Relaxed);
            }
        });
    if let Err(error) = reader {
        tracing::warn!(event = "stdin_thread_failed", %error, "Enter will not stop it");
    }
    flag
}

#[cfg(feature = "audio_output")]
pub(crate) fn run(args: &ListenArgs, config: &Config) -> Result<()> {
    use engine::audio::device::AudioDevice;
    use engine::demod::worker::audio_ring;

    let Some(mhz) = args.listen else {
        return Ok(());
    };
    let frequency = frequency_from_mhz(mhz)?;
    let volume = {
        let level = args.volume.unwrap_or(DEFAULT_VOLUME);
        Volume::new(level).with_context(|| format!("volume {level} is outside 0 to 1"))?
    };

    let audio = AudioDevice::default_output().context("opening the sound output")?;
    let settings = listen_settings(args, config, frequency, audio.rate_hz())?;
    let open = open_source(args, settings)?;
    let (producer, consumer) = audio_ring(audio.rate_hz() as usize)?;
    let session = Session::start(open, settings, producer).context("starting the receiver")?;
    // The sound output belongs to this thread; dropping it stops the sound.
    let output = audio
        .start(consumer, volume, false)
        .context("starting the sound output")?;
    let control = output.control();

    println!(
        "Listening to {mhz} MHz ({:?}, {} kHz wide), volume {:.1}. {}",
        settings.mode,
        f64::from(settings.width.hz()) / 1e3,
        volume.level(),
        match args.seconds {
            Some(seconds) => format!("Stopping in {seconds} s."),
            None => "Press Enter to stop.".to_owned(),
        },
    );
    // Redrawn lines only make sense on a terminal; piped output stays plain.
    let live = std::io::stdout().is_terminal();
    let (center, offset_hz) = tuning(settings.frequency, settings.sample_rate)?;
    if live && settings.spectrum.is_some() {
        println!(
            "{}",
            spectrum_view::axis(
                center.hz(),
                settings.sample_rate.hz(),
                offset_hz,
                SPECTRUM_COLUMNS
            )
        );
    }
    let mut drawn = String::new();
    let stop = stop_requested();
    let started = Instant::now();
    let deadline = args.seconds.map(Duration::from_secs);
    let mut reported_underruns = 0_u64;
    let mut reported_lost = 0_u64;
    let mut ended_early = false;
    while !stop.load(Ordering::Relaxed) && deadline.is_none_or(|limit| started.elapsed() < limit) {
        std::thread::sleep(POLL);
        let status = session.status();
        report(
            status,
            &control,
            &mut reported_underruns,
            &mut reported_lost,
        );
        if let Some(frame) = session.latest_spectrum() {
            drawn = spectrum_view::draw(&frame.bins_db, SPECTRUM_COLUMNS);
        }
        if live {
            show(&drawn, status);
        }
        if !status.capture_running {
            ended_early = true;
            break;
        }
    }

    if live {
        // Leave the redrawn line behind.
        println!();
    }
    drop(output);
    let end = session.stop();
    println!(
        "Stopped. {} audio underruns, {} radio samples lost.",
        control.underruns(),
        end.as_ref().map_or(0, |status| status.samples_lost),
    );
    end.context("the receiver stopped with an error")?;
    if ended_early {
        bail!("the radio stopped sending samples");
    }
    Ok(())
}

/// Redraw the status line: the spectrum if there is one, the channel level and the squelch.
#[cfg(feature = "audio_output")]
fn show(spectrum: &str, status: Status) {
    let level = status
        .level_db
        .map_or_else(|| "--".to_owned(), |db| format!("{db:.0}"));
    let squelch = if status.squelch_open { "" } else { " muted" };
    // `\x1b[K` clears to the end of the line, so a shorter line leaves nothing behind.
    print!("\r{spectrum} {level} dB{squelch}\x1b[K");
    // A failed flush only delays the line.
    let _ = std::io::stdout().flush();
}

/// Log anything new that went wrong since the last check.
#[cfg(feature = "audio_output")]
fn report(
    status: Status,
    control: &engine::audio::AudioControl,
    reported_underruns: &mut u64,
    reported_lost: &mut u64,
) {
    let underruns = control.underruns();
    if underruns > *reported_underruns {
        // The first few are a warning; after that it is a steady fault, so say less.
        if *reported_underruns < 5 {
            tracing::warn!(
                event = "audio_underrun",
                underruns,
                "the sound output ran out of audio"
            );
        } else if underruns / 50 > *reported_underruns / 50 {
            tracing::info!(
                event = "audio_underrun",
                underruns,
                "the sound output is still running dry"
            );
        }
        *reported_underruns = underruns;
    }
    if status.samples_lost > *reported_lost {
        tracing::warn!(
            event = "samples_lost",
            samples_lost = status.samples_lost,
            "the demodulator is not keeping up with the radio",
        );
        *reported_lost = status.samples_lost;
    }
}

#[cfg(not(feature = "audio_output"))]
pub(crate) fn run(args: &ListenArgs, _config: &Config) -> Result<()> {
    if args.listen.is_some() {
        bail!("this build has no sound output; rebuild with the `audio_output` feature");
    }
    Ok(())
}

#[cfg(test)]
mod tests;
