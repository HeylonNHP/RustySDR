//! Signal sources: real radios, plus synthetic and recorded signals for testing.
//!
//! Opening a source gives two halves. The [`Radio`] half changes settings; the [`SampleStream`]
//! half delivers samples and blocks the thread that runs it.

pub mod file;
#[cfg(feature = "rtlsdr")]
mod rtlsdr;
pub mod synthetic;

use std::fmt;
use std::ops::ControlFlow;
use std::sync::Arc;
use std::time::{Duration, Instant};

use messages::{DeviceId, DeviceInfo, Frequency, Gain, SampleRate, TunerBandwidth};
use num_complex::Complex32;
use thiserror::Error;

/// Largest number of samples handed to a sink at once.
pub const BLOCK_SAMPLES: usize = 32_768;

/// How many samples to deliver at once at `rate`: about 16 ms of them, and no more than
/// [`BLOCK_SAMPLES`]. At a low rate a full block would hold more time than the audio is queued
/// ahead. A multiple of 256, which is 512 bytes of 8-bit samples, as USB transfers must be.
pub fn block_samples(rate: SampleRate) -> usize {
    const STEP: usize = 256;
    let wanted = (rate.hz() as usize).saturating_mul(16) / 1_000;
    (wanted / STEP * STEP).clamp(STEP, BLOCK_SAMPLES)
}

/// Receives each block of samples. Return [`ControlFlow::Break`] to stop the stream.
///
/// It runs on the capture path, so it must not block.
pub type SampleSink<'a> = dyn FnMut(&[Complex32]) -> ControlFlow<()> + 'a;

#[derive(Debug, Error)]
pub enum DeviceError {
    #[error("no radio called {id}")]
    NotFound { id: String },
    #[error("{id} is in use by another program")]
    Busy { id: String },
    #[error("no permission to open {id}; check the USB (udev) rules")]
    AccessDenied { id: String },
    #[error("could not open {id} (library error {code})")]
    Open { id: String, code: i32 },
    #[error("could not {operation} (library error {code})")]
    Control { operation: &'static str, code: i32 },
    #[error("this source does not support {0}")]
    Unsupported(&'static str),
    #[error("the radio stopped sending; was it unplugged? (library code {code})")]
    Disconnected { code: i32 },
    #[error("could not read the sample file")]
    Io(#[from] std::io::Error),
}

/// Settings of an open source.
pub trait Radio: Send + fmt::Debug {
    /// The manual gain steps, lowest first. Empty if the gain cannot be changed.
    fn gains(&self) -> &[Gain];
    fn set_center_frequency(&mut self, frequency: Frequency) -> Result<(), DeviceError>;
    fn set_sample_rate(&mut self, rate: SampleRate) -> Result<(), DeviceError>;
    /// Uses the nearest supported step. Takes effect while the tuner AGC is off.
    fn set_gain(&mut self, gain: Gain) -> Result<(), DeviceError>;
    fn set_tuner_agc(&mut self, on: bool) -> Result<(), DeviceError>;
    fn set_rtl_agc(&mut self, on: bool) -> Result<(), DeviceError>;

    /// The tuner chip's name, where the source has one.
    fn tuner_name(&self) -> Option<&'static str> {
        None
    }

    /// The widths the tuner's filter can be set to, narrowest first. Empty if it cannot.
    fn filter_widths(&self) -> &[TunerBandwidth] {
        &[]
    }

    /// Set the tuner's filter, or `None` to let it follow the sample rate. Set the rate and the
    /// centre frequency first.
    fn set_tuner_bandwidth(&mut self, _width: Option<TunerBandwidth>) -> Result<(), DeviceError> {
        Err(DeviceError::Unsupported("a tuner filter"))
    }
}

/// The samples of an open source.
pub trait SampleStream: Send + fmt::Debug {
    /// Deliver samples until the sink breaks, the [`StopHandle`] is used or the data ends.
    fn run(&mut self, sink: &mut SampleSink<'_>) -> Result<(), DeviceError>;
    /// A handle that ends [`Self::run`] from another thread.
    fn stop_handle(&self) -> StopHandle;
}

/// Ends a running [`SampleStream`].
#[derive(Clone)]
pub struct StopHandle(Arc<dyn Fn() + Send + Sync>);

impl StopHandle {
    fn new(stop: impl Fn() + Send + Sync + 'static) -> Self {
        Self(Arc::new(stop))
    }

    pub fn stop(&self) {
        (self.0)();
    }
}

impl fmt::Debug for StopHandle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("StopHandle")
    }
}

#[derive(Debug)]
pub struct OpenRadio {
    pub radio: Box<dyn Radio>,
    pub stream: Box<dyn SampleStream>,
}

/// The radios attached now. Empty when built without hardware support.
pub fn list_devices() -> Vec<DeviceInfo> {
    #[cfg(feature = "rtlsdr")]
    {
        rtlsdr::list()
    }
    #[cfg(not(feature = "rtlsdr"))]
    {
        Vec::new()
    }
}

/// Open a radio reported by [`list_devices`].
pub fn open(id: &DeviceId) -> Result<OpenRadio, DeviceError> {
    #[cfg(feature = "rtlsdr")]
    let opened = rtlsdr::open(id);
    #[cfg(not(feature = "rtlsdr"))]
    let opened = Err(DeviceError::NotFound { id: id.0.clone() });

    match &opened {
        Ok(_) => tracing::info!(event = "device_opened", device_id = %id.0),
        Err(error) => tracing::error!(event = "device_open_failed", device_id = %id.0, %error),
    }
    opened
}

/// The radio to use without asking: the only one there is.
pub fn only_device(devices: &[DeviceInfo]) -> Option<&DeviceInfo> {
    match devices {
        [device] => Some(device),
        _ => None,
    }
}

#[cfg(any(feature = "rtlsdr", test))]
fn nearest_gain(steps: &[Gain], wanted: Gain) -> Option<Gain> {
    steps
        .iter()
        .copied()
        .min_by_key(|step| step.tenths_db().abs_diff(wanted.tenths_db()))
}

/// Convert unsigned 8-bit I/Q pairs, the RTL-SDR format, into `out`, replacing its contents.
fn samples_from_u8(bytes: &[u8], out: &mut Vec<Complex32>) {
    let scale = |byte: u8| (f32::from(byte) - 127.5) / 127.5;
    out.clear();
    let (pairs, _odd_byte) = bytes.as_chunks::<2>();
    out.extend(
        pairs
            .iter()
            .map(|&[i, q]| Complex32::new(scale(i), scale(q))),
    );
}

/// Holds a source that is not hardware to its sample rate.
#[derive(Debug)]
struct Pacer {
    started: Instant,
    /// When, after `started`, the samples delivered so far would have arrived.
    due: Duration,
}

impl Pacer {
    fn new() -> Self {
        Self {
            started: Instant::now(),
            due: Duration::ZERO,
        }
    }

    /// Sleep until `samples` more would have arrived at `rate`.
    fn wait(&mut self, samples: usize, rate: SampleRate) {
        // Added up per block, so that a change of rate only affects later blocks.
        self.due += Duration::from_secs_f64(samples as f64 / f64::from(rate.hz()));
        if let Some(early) = self.due.checked_sub(self.started.elapsed()) {
            std::thread::sleep(early);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info(id: &str) -> DeviceInfo {
        DeviceInfo {
            id: DeviceId(id.into()),
            name: id.into(),
        }
    }

    #[test]
    fn blocks_hold_about_sixteen_milliseconds_at_most() {
        let at = |hz| block_samples(SampleRate::from_hz(hz).expect("rate"));
        assert_eq!(at(250_000), 3_840);
        assert_eq!(at(1_024_000), 16_384);
        assert_eq!(at(2_048_000), BLOCK_SAMPLES);
        assert_eq!(at(3_200_000), BLOCK_SAMPLES);
        assert_eq!(at(1), 256);
    }

    #[test]
    fn a_device_is_chosen_only_when_there_is_one() {
        assert!(only_device(&[]).is_none());
        assert_eq!(only_device(&[info("a")]), Some(&info("a")));
        assert!(only_device(&[info("a"), info("b")]).is_none());
    }

    #[test]
    fn gain_snaps_to_the_nearest_step() {
        let steps = [0, 9, 14, 496].map(Gain::from_tenths_db);
        let nearest = |tenths| nearest_gain(&steps, Gain::from_tenths_db(tenths));
        assert_eq!(nearest(10), Some(Gain::from_tenths_db(9)));
        assert_eq!(nearest(1000), Some(Gain::from_tenths_db(496)));
        assert_eq!(nearest(-50), Some(Gain::from_tenths_db(0)));
        assert_eq!(nearest_gain(&[], Gain::default()), None);
    }

    #[test]
    fn bytes_become_samples_between_minus_one_and_one() {
        let mut out = vec![Complex32::new(9.0, 9.0)];
        samples_from_u8(&[0, 255, 255, 0, 7], &mut out);
        assert_eq!(out, [Complex32::new(-1.0, 1.0), Complex32::new(1.0, -1.0)]);
    }

    #[test]
    fn an_unknown_device_is_an_error() {
        let error = open(&DeviceId("nothing".into())).unwrap_err();
        assert!(matches!(error, DeviceError::NotFound { .. }));
    }
}
