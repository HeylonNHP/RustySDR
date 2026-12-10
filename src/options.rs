//! Command-line options that set up the window as it opens.
//!
//! They stand in for what was saved, for this run. As with anything set by hand, the next change
//! made in the window saves the receiver as it then is.

use anyhow::{Context, Result};
use clap::{Args, ValueEnum};
use messages::{ChannelWidth, DeEmphasis, DemodMode, Gain, Squelch, Volume};

#[derive(Debug, Default, Args)]
pub(crate) struct WindowArgs {
    /// Start receiving as soon as the window opens.
    #[arg(long)]
    pub(crate) start: bool,
    /// Start receiving, then start the scanner as its window was left. The squelch must be on.
    #[arg(long)]
    pub(crate) scan: bool,
    /// Start receiving, then start recording the audio.
    #[arg(long)]
    pub(crate) record: bool,
    /// The station to start on, in MHz. The default is where it was left.
    #[arg(long, value_name = "MHZ", allow_negative_numbers = true)]
    pub(crate) tune: Option<f64>,
    /// The mode to start in.
    #[arg(long, value_enum)]
    pub(crate) mode: Option<ModeArg>,
    /// Channel width in kHz.
    #[arg(long, value_name = "KHZ")]
    pub(crate) width: Option<f64>,
    /// De-emphasis for FM.
    #[arg(long, value_enum)]
    pub(crate) de_emphasis: Option<DeEmphasisArg>,
    /// Squelch in dB (-120 to 0), or `off`.
    #[arg(long, value_name = "DB", allow_hyphen_values = true)]
    pub(crate) squelch: Option<String>,
    /// Volume from 0 to 1.
    #[arg(long, value_name = "LEVEL", allow_negative_numbers = true)]
    pub(crate) volume: Option<f32>,
    /// Fixed tuner gain in dB, in place of the automatic gain.
    #[arg(long, value_name = "DB", allow_negative_numbers = true)]
    pub(crate) gain: Option<f64>,
    /// Remove the radio's DC spike.
    #[arg(long)]
    pub(crate) dc_block: bool,
    /// Offer a made-up FM station with a 1 kHz tone in place of the radios.
    #[arg(long)]
    pub(crate) synthetic: bool,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
pub(crate) enum ModeArg {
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
pub(crate) enum DeEmphasisArg {
    #[value(name = "off")]
    Off,
    #[value(name = "50us")]
    Us50,
    #[value(name = "75us")]
    Us75,
}

/// What `--squelch` asked for.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum SquelchChoice {
    Off,
    At(Squelch),
}

impl WindowArgs {
    pub(crate) fn mode(&self) -> Option<DemodMode> {
        self.mode.map(|mode| match mode {
            ModeArg::FmWide => DemodMode::FmWide,
            ModeArg::FmNarrow => DemodMode::FmNarrow,
            ModeArg::Am => DemodMode::Am,
            ModeArg::Usb => DemodMode::SsbUpper,
            ModeArg::Lsb => DemodMode::SsbLower,
        })
    }

    pub(crate) fn de_emphasis(&self) -> Option<DeEmphasis> {
        self.de_emphasis.map(|arg| match arg {
            DeEmphasisArg::Off => DeEmphasis::Off,
            DeEmphasisArg::Us50 => DeEmphasis::Us50,
            DeEmphasisArg::Us75 => DeEmphasis::Us75,
        })
    }

    pub(crate) fn width(&self) -> Result<Option<ChannelWidth>> {
        self.width
            .map(|khz| {
                ChannelWidth::from_hz((khz * 1e3).round() as u32).with_context(|| {
                    format!("a channel {khz} kHz wide is outside what is supported")
                })
            })
            .transpose()
    }

    /// The squelch asked for, if one was.
    pub(crate) fn squelch(&self) -> Result<Option<SquelchChoice>> {
        let Some(text) = &self.squelch else {
            return Ok(None);
        };
        if text.eq_ignore_ascii_case("off") {
            return Ok(Some(SquelchChoice::Off));
        }
        let db: f32 = text
            .parse()
            .with_context(|| format!("squelch must be `off` or a number of dB, not `{text}`"))?;
        let squelch = Squelch::from_db(db)
            .with_context(|| format!("squelch {db} dB is outside -120 to 0"))?;
        Ok(Some(SquelchChoice::At(squelch)))
    }

    pub(crate) fn volume(&self) -> Result<Option<Volume>> {
        self.volume
            .map(|level| {
                Volume::new(level).with_context(|| format!("volume {level} is outside 0 to 1"))
            })
            .transpose()
    }

    pub(crate) fn gain(&self) -> Result<Option<Gain>> {
        self.gain
            .map(|db| {
                anyhow::ensure!(
                    (-100.0..=100.0).contains(&db),
                    "gain {db} dB is outside -100 to 100"
                );
                Ok(Gain::from_tenths_db((db * 10.0).round() as i32))
            })
            .transpose()
    }
}

#[cfg(test)]
mod tests;
