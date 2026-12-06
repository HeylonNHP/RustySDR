//! The default sound output, through `cpal`.
//!
//! The stream is opened at 48 kHz when the device offers it, so the demodulator's audio needs no
//! conversion; otherwise at the device's own rate, and the demodulator resamples to that. See
//! `docs/AUDIO_PLAN.md` section 2.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SampleFormat, SizedSample, Stream, SupportedStreamConfig};
use messages::Volume;
use ringbuf::HeapCons;
use thiserror::Error;

use super::{AudioControl, PREBUFFER_S, Playback};
use crate::demod::AUDIO_RATE_HZ;

#[derive(Debug, Error)]
pub enum AudioError {
    #[error("there is no sound output device")]
    NoDevice,
    #[error("could not ask the sound device what it supports: {0}")]
    Query(#[source] cpal::Error),
    #[error("the sound device only offers the sample format {0}, which is not supported")]
    UnsupportedFormat(SampleFormat),
    #[error("could not open the sound device: {0}")]
    Build(#[source] cpal::Error),
    #[error("could not start the sound device: {0}")]
    Play(#[source] cpal::Error),
}

/// The default output device and the way it will be opened.
#[derive(Debug)]
pub struct AudioDevice {
    device: cpal::Device,
    config: SupportedStreamConfig,
    name: String,
}

impl AudioDevice {
    /// Find the system's default output and choose how to open it: 48 kHz if it has that,
    /// preferring `f32` and fewer channels, otherwise the device's own default.
    ///
    /// # Errors
    ///
    /// Returns [`AudioError::NoDevice`] if there is no output, or [`AudioError::Query`] if it
    /// cannot be asked what it supports.
    pub fn default_output() -> Result<Self, AudioError> {
        let device = cpal::default_host()
            .default_output_device()
            .ok_or(AudioError::NoDevice)?;
        let name = device
            .id()
            .map_or_else(|_| "unknown".to_owned(), |id| id.to_string());
        let ranges = device
            .supported_output_configs()
            .map_err(AudioError::Query)?;
        let wanted = ranges
            .filter(|range| range.contains_rate(AUDIO_RATE_HZ))
            .min_by_key(|range| {
                (
                    format_rank(range.sample_format()),
                    channel_rank(range.channels()),
                )
            })
            .and_then(|range| range.try_with_sample_rate(AUDIO_RATE_HZ));
        let config = match wanted {
            Some(config) => config,
            None => device.default_output_config().map_err(AudioError::Query)?,
        };
        Ok(Self {
            device,
            config,
            name,
        })
    }

    /// The rate the stream will run at, which the demodulator's audio must be made at.
    pub fn rate_hz(&self) -> u32 {
        self.config.sample_rate()
    }

    pub fn channels(&self) -> u16 {
        self.config.channels()
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    /// The sound system the device belongs to, such as ALSA.
    pub fn host_name() -> &'static str {
        cpal::default_host().id().name()
    }

    /// Open the stream and start playing `ring`, which must hold audio at [`Self::rate_hz`].
    ///
    /// # Errors
    ///
    /// Returns [`AudioError::UnsupportedFormat`], [`AudioError::Build`] or [`AudioError::Play`].
    pub fn start(
        self,
        ring: HeapCons<f32>,
        volume: Volume,
        muted: bool,
    ) -> Result<AudioOutput, AudioError> {
        // Two ring entries to a frame.
        let prebuffer = (self.rate_hz() as f32 * PREBUFFER_S) as usize * 2;
        let (playback, control) = Playback::new(ring, self.rate_hz(), volume, muted, prebuffer);
        let stream_errors = Arc::new(AtomicU64::new(0));
        let config = self.config.config();
        let channels = usize::from(config.channels);
        let errors = Arc::clone(&stream_errors);
        let stream = match self.config.sample_format() {
            SampleFormat::F32 => build::<f32>(&self.device, config, channels, playback, errors),
            SampleFormat::I16 => build::<i16>(&self.device, config, channels, playback, errors),
            SampleFormat::U16 => build::<u16>(&self.device, config, channels, playback, errors),
            SampleFormat::I32 => build::<i32>(&self.device, config, channels, playback, errors),
            other => return Err(AudioError::UnsupportedFormat(other)),
        }?;
        stream.play().map_err(AudioError::Play)?;
        tracing::info!(
            event = "audio_started",
            device = %self.name,
            sample_rate_hz = self.config.sample_rate(),
            channels = self.config.channels(),
            sample_format = %self.config.sample_format(),
            resampled = self.config.sample_rate() != AUDIO_RATE_HZ,
            "playing audio",
        );
        Ok(AudioOutput {
            _stream: stream,
            control,
            stream_errors,
            rate_hz: self.config.sample_rate(),
        })
    }
}

/// How much to prefer a channel count: lower is better. Stereo, then more, and mono last, since
/// a mono device plays the two channels mixed.
fn channel_rank(channels: u16) -> u16 {
    match channels {
        2 => 0,
        0 | 1 => u16::MAX,
        more => more,
    }
}

/// How much to prefer a sample format: lower is better.
fn format_rank(format: SampleFormat) -> u8 {
    match format {
        SampleFormat::F32 => 0,
        SampleFormat::I16 => 1,
        SampleFormat::I32 => 2,
        SampleFormat::U16 => 3,
        _ => 9,
    }
}

fn build<T>(
    device: &cpal::Device,
    config: cpal::StreamConfig,
    channels: usize,
    mut playback: Playback,
    stream_errors: Arc<AtomicU64>,
) -> Result<Stream, AudioError>
where
    T: SizedSample + FromSample<f32> + Send + 'static,
{
    device
        .build_output_stream(
            config,
            move |data: &mut [T], _| {
                let count = data.len() / channels;
                let mut frames = data.chunks_mut(channels);
                playback.fill_frames(count, |left, right| {
                    if let Some(frame) = frames.next() {
                        match frame {
                            // A mono device gets both channels mixed.
                            [only] => *only = T::from_sample(f32::midpoint(left, right)),
                            [first, second, rest @ ..] => {
                                *first = T::from_sample(left);
                                *second = T::from_sample(right);
                                // Other channels are not used, and silent.
                                for slot in rest {
                                    *slot = T::from_sample(0.0);
                                }
                            },
                            [] => {},
                        }
                    }
                });
            },
            move |error| {
                // The error path may allocate: the stream has already failed.
                stream_errors.fetch_add(1, Ordering::Relaxed);
                tracing::error!(
                    event = "audio_stream_error",
                    error_kind = ?error.kind(),
                    error = %error,
                    "the sound device reported an error",
                );
            },
            None,
        )
        .map_err(AudioError::Build)
}

/// A playing stream. Dropping it stops the sound.
pub struct AudioOutput {
    _stream: Stream,
    control: AudioControl,
    stream_errors: Arc<AtomicU64>,
    rate_hz: u32,
}

impl AudioOutput {
    pub fn control(&self) -> AudioControl {
        self.control.clone()
    }

    pub fn rate_hz(&self) -> u32 {
        self.rate_hz
    }

    /// Errors the sound device has reported since it started.
    pub fn stream_errors(&self) -> u64 {
        self.stream_errors.load(Ordering::Relaxed)
    }
}

impl std::fmt::Debug for AudioOutput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AudioOutput")
            .field("rate_hz", &self.rate_hz)
            .field("control", &self.control)
            .finish_non_exhaustive()
    }
}
