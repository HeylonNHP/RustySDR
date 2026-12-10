//! The config's names for the receiver's settings, and values checked on the way in.

use anyhow::{Context, Result, bail};
use engine::runner::SpectrumOptions;
use engine::spectrum::Window;
use messages::{
    AgcSpeed, AmDetector, DeEmphasis, DemodMode, DirectSampling, FrameRate, Frequency,
    RecordingFormat, StereoMode,
};
use settings::Config;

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

pub(crate) fn frequency_from_mhz(mhz: f64) -> Result<Frequency> {
    if !mhz.is_finite() || mhz <= 0.0 {
        bail!("{mhz} MHz is not a frequency");
    }
    Frequency::from_hz((mhz * 1e6).round() as u64)
        .with_context(|| format!("{mhz} MHz is not a frequency"))
}

#[cfg(test)]
mod tests;
