//! Recording the audio to a file.
//!
//! The demodulation worker holds a [`Tap`] that copies each block of audio into a ring. A
//! recorder thread reads the ring, mixes to the chosen number of channels, resamples to the chosen
//! rate, converts to 16 bits and writes WAV or FLAC. The file work is all on that thread, so a slow
//! disk can lose recorded audio (counted) but never disturbs what is heard. See
//! `docs/DSP_ARCH_DECISIONS.md`, "Recording".

mod sink;
mod tap;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use messages::{Frequency, RecordingPhase, RecordingSettings};
use ringbuf::traits::{Consumer as _, Observer as _, Split};
use ringbuf::{HeapCons, HeapRb};
use thiserror::Error;

use self::sink::{Sink, WriteError, new_path};
pub use self::tap::Tap;
use crate::dsp::resample::Resampler;

/// How much audio the ring holds, in seconds.
const RING_SECONDS: usize = 4;
/// How long the thread sleeps when there is nothing to write.
const IDLE: Duration = Duration::from_millis(5);
/// Frames read at a time.
const CHUNK_FRAMES: usize = 2_048;
/// A WAV file's header is made valid this often, in seconds of audio written.
const CHECKPOINT_SECONDS: u64 = 5;

/// Why a recording could not start.
#[derive(Debug, Error)]
pub enum RecorderError {
    #[error("cannot make the folder {path}: {source}")]
    Folder {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("cannot create {path}: {source}")]
    Create {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("cannot start the file {path}: {message}")]
    Format { path: PathBuf, message: String },
    #[error("cannot convert {source_hz} Hz audio to {target_hz} Hz: {message}")]
    Rate {
        source_hz: u32,
        target_hz: u32,
        message: String,
    },
    #[error("cannot start the recorder thread: {0}")]
    Thread(#[source] std::io::Error),
}

/// What the tap and the thread share.
#[derive(Debug, Default)]
struct Shared {
    skip_silence: AtomicBool,
    paused: AtomicBool,
    stop: AtomicBool,
    finished: AtomicBool,
    dropped_frames: AtomicU64,
    /// Frames written to the file, at the file's rate.
    frames_written: AtomicU64,
    bytes: AtomicU64,
    clipped: AtomicU64,
    error: Mutex<Option<String>>,
}

/// How a recording is going.
#[derive(Debug, Clone, PartialEq)]
pub struct RecordingStats {
    pub phase: RecordingPhase,
    /// Length of the audio in the file.
    pub seconds: f64,
    pub bytes: u64,
    /// Audio lost because the thread could not keep up.
    pub dropped_frames: u64,
    /// Samples that were too loud for 16 bits and were cut off.
    pub clipped: u64,
    /// The recording has ended, by itself or on request.
    pub finished: bool,
    /// Why it ended, if it went wrong.
    pub error: Option<String>,
}

/// A recording in progress.
#[derive(Debug)]
pub struct Recording {
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
    path: PathBuf,
    rate_hz: u32,
}

/// Start recording into a new file in `folder`. `source_rate_hz` is the audio's rate.
///
/// Returns the recording, and the tap to give the demodulation worker.
///
/// # Errors
///
/// Returns a [`RecorderError`] if the folder or file cannot be made, or the rates cannot be
/// connected.
pub fn start(
    folder: &Path,
    settings: RecordingSettings,
    source_rate_hz: u32,
    frequency: Frequency,
) -> Result<(Recording, Tap), RecorderError> {
    std::fs::create_dir_all(folder).map_err(|source| RecorderError::Folder {
        path: folder.to_owned(),
        source,
    })?;
    let path = new_path(folder, frequency.hz(), settings.format);
    let channels = if settings.stereo { 2 } else { 1 };
    let target_hz = settings.rate.hz();
    let converter = Converter::new(source_rate_hz, target_hz, settings.stereo)?;
    let sink = Sink::create(
        &path,
        settings.format,
        settings.flac_level,
        target_hz,
        channels,
    )?;
    let shared = Arc::new(Shared::default());
    shared
        .skip_silence
        .store(settings.skip_silence, Ordering::Relaxed);
    let (producer, consumer) =
        HeapRb::<f32>::new(RING_SECONDS * source_rate_hz as usize * 2).split();
    let thread = std::thread::Builder::new()
        .name("recorder".into())
        .spawn({
            let shared = Arc::clone(&shared);
            let path = path.clone();
            let span = tracing::Span::current();
            move || {
                let _entered = span.enter();
                run(consumer, converter, sink, &shared, &path, target_hz);
            }
        })
        .map_err(RecorderError::Thread)?;
    tracing::info!(
        event = "recording_started",
        path = %path.display(),
        sample_rate_hz = target_hz,
        stereo = settings.stereo,
        "recording"
    );
    let tap = Tap::new(producer, Arc::clone(&shared), source_rate_hz);
    Ok((
        Recording {
            shared,
            thread: Some(thread),
            path,
            rate_hz: target_hz,
        },
        tap,
    ))
}

impl Recording {
    /// The file being written.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Pause, or stop pausing, while the squelch is shut.
    pub fn set_skip_silence(&self, skip: bool) {
        self.shared.skip_silence.store(skip, Ordering::Relaxed);
    }

    pub fn stats(&self) -> RecordingStats {
        let shared = &self.shared;
        let finished = shared.finished.load(Ordering::Relaxed);
        let paused = shared.paused.load(Ordering::Relaxed);
        RecordingStats {
            phase: if paused && !finished {
                RecordingPhase::Paused
            } else {
                RecordingPhase::Recording
            },
            seconds: shared.frames_written.load(Ordering::Relaxed) as f64 / f64::from(self.rate_hz),
            bytes: shared.bytes.load(Ordering::Relaxed),
            dropped_frames: shared.dropped_frames.load(Ordering::Relaxed),
            clipped: shared.clipped.load(Ordering::Relaxed),
            finished,
            error: shared.error.lock().ok().and_then(|error| error.clone()),
        }
    }

    /// Write what is left and close the file. The tap should already be taken from the worker.
    pub fn stop(mut self) -> RecordingStats {
        self.finish();
        self.stats()
    }

    fn finish(&mut self) {
        self.shared.stop.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take()
            && thread.join().is_err()
        {
            tracing::error!(event = "recorder_panicked", "the recorder thread panicked");
        }
    }
}

impl Drop for Recording {
    fn drop(&mut self) {
        self.finish();
    }
}

/// Mix, resample and convert audio to 16-bit samples.
struct Converter {
    stereo: bool,
    /// One resampler for each channel written; `None` when the rates are the same.
    resamplers: Option<Vec<Resampler>>,
    left: Vec<f32>,
    right: Vec<f32>,
    out_left: Vec<f32>,
    out_right: Vec<f32>,
}

impl Converter {
    fn new(source_hz: u32, target_hz: u32, stereo: bool) -> Result<Self, RecorderError> {
        let resamplers = if source_hz == target_hz {
            None
        } else {
            // Up to nine tenths of the lower rate's Nyquist frequency is kept; nothing above it.
            let nyquist = f64::from(source_hz.min(target_hz)) / 2.0;
            let make = || {
                Resampler::new(source_hz, target_hz, 0.9 * nyquist, nyquist).map_err(|error| {
                    RecorderError::Rate {
                        source_hz,
                        target_hz,
                        message: error.to_string(),
                    }
                })
            };
            let count = if stereo { 2 } else { 1 };
            Some((0..count).map(|_| make()).collect::<Result<Vec<_>, _>>()?)
        };
        Ok(Self {
            stereo,
            resamplers,
            left: Vec::new(),
            right: Vec::new(),
            out_left: Vec::new(),
            out_right: Vec::new(),
        })
    }

    /// Convert interleaved left and right audio, appending samples to `out` (interleaved if
    /// stereo). Returns how many were too loud.
    fn process(&mut self, frames: &[f32], out: &mut Vec<i16>) -> u64 {
        self.left.clear();
        self.right.clear();
        for pair in frames.as_chunks::<2>().0 {
            if self.stereo {
                self.left.push(pair[0]);
                self.right.push(pair[1]);
            } else {
                self.left.push(f32::midpoint(pair[0], pair[1]));
            }
        }
        let (left, right): (&[f32], &[f32]) = match &mut self.resamplers {
            None => (&self.left, &self.right),
            Some(resamplers) => {
                self.out_left.clear();
                resamplers[0].process(&self.left, &mut self.out_left);
                if let Some(resampler) = resamplers.get_mut(1) {
                    self.out_right.clear();
                    resampler.process(&self.right, &mut self.out_right);
                }
                (&self.out_left, &self.out_right)
            },
        };
        let mut clipped = 0;
        let mut convert = |x: f32| {
            let scaled = x * 32_768.0;
            if !(-32_768.0..=32_767.0).contains(&scaled) {
                clipped += 1;
            }
            // `as` saturates, and NaN becomes 0.
            scaled as i16
        };
        if self.stereo {
            for (&l, &r) in left.iter().zip(right) {
                out.push(convert(l));
                out.push(convert(r));
            }
        } else {
            out.extend(left.iter().map(|&l| convert(l)));
        }
        clipped
    }
}

/// The recorder thread.
fn run(
    mut ring: HeapCons<f32>,
    mut converter: Converter,
    mut sink: Sink,
    shared: &Shared,
    path: &Path,
    target_hz: u32,
) {
    let channels = if converter.stereo { 2_u64 } else { 1 };
    let mut input = vec![0.0_f32; CHUNK_FRAMES * 2];
    let mut samples: Vec<i16> = Vec::with_capacity(CHUNK_FRAMES * 2);
    let mut written_bytes = 0_u64;
    let mut last_checkpoint = 0_u64;
    let mut failure: Option<String> = None;
    loop {
        let stopping = shared.stop.load(Ordering::Relaxed);
        let available = ring.occupied_len() / 2 * 2;
        let count = available.min(input.len());
        if count == 0 {
            if stopping {
                break;
            }
            std::thread::sleep(IDLE);
            continue;
        }
        ring.pop_slice(&mut input[..count]);
        samples.clear();
        let clipped = converter.process(&input[..count], &mut samples);
        shared.clipped.fetch_add(clipped, Ordering::Relaxed);
        if let Err(error) = sink.write(&samples, written_bytes) {
            failure = Some(match error {
                WriteError::TooBig => {
                    "A WAV file cannot be bigger than 4 GB. Use FLAC for long recordings."
                        .to_owned()
                },
                WriteError::Io(message) => format!("Could not write the recording: {message}"),
            });
            break;
        }
        written_bytes += 2 * samples.len() as u64;
        let frames = samples.len() as u64 / channels;
        let total = shared.frames_written.fetch_add(frames, Ordering::Relaxed) + frames;
        // The file's own size: for FLAC, smaller than the samples; a little behind the buffer.
        let size = std::fs::metadata(path).map_or(written_bytes, |meta| meta.len());
        shared.bytes.store(size, Ordering::Relaxed);
        if total / (u64::from(target_hz) * CHECKPOINT_SECONDS) > last_checkpoint {
            last_checkpoint = total / (u64::from(target_hz) * CHECKPOINT_SECONDS);
            if let Err(WriteError::Io(message)) = sink.checkpoint() {
                failure = Some(format!("Could not write the recording: {message}"));
                break;
            }
        }
    }
    if let Err(error) = sink.finish()
        && failure.is_none()
        && let WriteError::Io(message) = error
    {
        failure = Some(format!("Could not finish the recording: {message}"));
    }
    // Closing wrote what was still buffered, so only now is the size the final one.
    if let Ok(meta) = std::fs::metadata(path) {
        shared.bytes.store(meta.len(), Ordering::Relaxed);
    }
    if let Some(message) = &failure {
        tracing::error!(event = "recording_failed", %message, "recording stopped");
        if let Ok(mut error) = shared.error.lock() {
            *error = Some(message.clone());
        }
    } else {
        tracing::info!(event = "recording_finished", "recording closed");
    }
    shared.finished.store(true, Ordering::Relaxed);
}

#[cfg(test)]
mod tests;
