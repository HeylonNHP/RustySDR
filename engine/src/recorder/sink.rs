//! The file a recording is written to: WAV or FLAC, 16 bits a sample.

use std::fs::{File, OpenOptions};
use std::io::BufWriter;
use std::path::{Path, PathBuf};

use flac_codec::encode::{FlacSampleWriter, Options};
use messages::RecordingFormat;

use super::RecorderError;

/// The largest a WAV file may grow, a little under the 4 GiB its header can count.
const WAV_LIMIT_BYTES: u64 = 4_000_000_000;

/// A recording file being written.
pub(super) enum Sink {
    Wav(hound::WavWriter<BufWriter<File>>),
    Flac(Box<FlacSampleWriter<BufWriter<File>>>),
}

/// How a sink was not written.
#[derive(Debug)]
pub(super) enum WriteError {
    Io(String),
    /// A WAV file reached its size limit.
    TooBig,
}

impl Sink {
    /// Create `path`, which must not exist, in `format`.
    pub(super) fn create(
        path: &Path,
        format: RecordingFormat,
        rate_hz: u32,
        channels: u8,
    ) -> Result<Self, RecorderError> {
        let file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)
            .map_err(|source| RecorderError::Create {
                path: path.to_owned(),
                source,
            })?;
        let failed = |message: String| RecorderError::Format {
            path: path.to_owned(),
            message,
        };
        let writer = BufWriter::new(file);
        match format {
            RecordingFormat::Wav => {
                let spec = hound::WavSpec {
                    channels: u16::from(channels),
                    sample_rate: rate_hz,
                    bits_per_sample: 16,
                    sample_format: hound::SampleFormat::Int,
                };
                hound::WavWriter::new(writer, spec)
                    .map(Self::Wav)
                    .map_err(|error| failed(error.to_string()))
            },
            RecordingFormat::Flac => {
                // Cheaper than the default's exhaustive channel search, for the small
                // machines; the speech and radio audio here is not very sensitive to it.
                let options = Options::default().fast_channel_correlation(true);
                FlacSampleWriter::new(writer, options, rate_hz, 16, channels, None)
                    .map(|writer| Self::Flac(Box::new(writer)))
                    .map_err(|error| failed(error.to_string()))
            },
        }
    }

    /// Append interleaved samples.
    pub(super) fn write(&mut self, samples: &[i16], written_bytes: u64) -> Result<(), WriteError> {
        match self {
            Self::Wav(writer) => {
                if written_bytes + 2 * samples.len() as u64 > WAV_LIMIT_BYTES {
                    return Err(WriteError::TooBig);
                }
                for &sample in samples {
                    writer
                        .write_sample(sample)
                        .map_err(|error| WriteError::Io(error.to_string()))?;
                }
                Ok(())
            },
            Self::Flac(writer) => {
                let wide: Vec<i32> = samples.iter().map(|&s| i32::from(s)).collect();
                writer
                    .write(&wide)
                    .map_err(|error| WriteError::Io(error.to_string()))
            },
        }
    }

    /// Make what is written so far a valid file, in case the program dies.
    pub(super) fn checkpoint(&mut self) -> Result<(), WriteError> {
        match self {
            Self::Wav(writer) => writer
                .flush()
                .map_err(|error| WriteError::Io(error.to_string())),
            Self::Flac(_) => Ok(()),
        }
    }

    /// Write the rest and the header's final figures.
    pub(super) fn finish(self) -> Result<(), WriteError> {
        match self {
            Self::Wav(writer) => writer
                .finalize()
                .map_err(|error| WriteError::Io(error.to_string())),
            Self::Flac(writer) => writer
                .finalize()
                .map_err(|error| WriteError::Io(error.to_string())),
        }
    }
}

/// A file name in `folder` that does not exist yet: the local time and the frequency, with a
/// number added if there already is one.
pub(super) fn new_path(folder: &Path, frequency_hz: u64, format: RecordingFormat) -> PathBuf {
    let now = jiff::ZonedDateTime::now().strftime("%Y-%m-%d_%H-%M-%S");
    let mhz = frequency_hz as f64 / 1e6;
    let stem = format!("{now}_{mhz:.3}MHz");
    let extension = format.extension();
    let mut path = folder.join(format!("{stem}.{extension}"));
    let mut number = 2;
    while path.exists() {
        path = folder.join(format!("{stem}-{number}.{extension}"));
        number += 1;
    }
    path
}
