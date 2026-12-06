//! The file a recording is written to: WAV or FLAC, 16 bits a sample.

use std::fs::{File, OpenOptions};
use std::io::BufWriter;
use std::path::{Path, PathBuf};

use flac_codec::encode::{FlacSampleWriter, Options};
use messages::{FlacLevel, RecordingFormat};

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
        level: FlacLevel,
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
                FlacSampleWriter::new(writer, flac_options(level), rate_hz, 16, channels, None)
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

/// The encoder's settings for a level, as the `flac` program's `-0` to `-8` set them. Only the
/// slowest does the exhaustive channel search, which costs a lot for little: speech and radio
/// audio gain almost nothing from it.
fn flac_options(level: FlacLevel) -> Options {
    let (block_size, mid_side, partition_order, lpc_order) = match level.level() {
        0 => (1152, false, 3, None),
        1 => (1152, true, 3, None),
        2 => (1152, true, 4, None),
        3 => (4096, false, 4, Some(6)),
        4 => (4096, true, 4, Some(8)),
        5 => (4096, true, 5, Some(8)),
        6 => (4096, true, 6, Some(8)),
        // 7, and 8, which is the same but for the channel search below.
        _ => (4096, true, 6, Some(12)),
    };
    Options::default()
        .block_size(block_size)
        .and_then(|options| options.max_partition_order(partition_order))
        .and_then(|options| options.max_lpc_order(lpc_order))
        .expect("the table's block sizes and orders are within the encoder's limits")
        .mid_side(mid_side)
        .fast_channel_correlation(level.level() < FlacLevel::MAX)
}
