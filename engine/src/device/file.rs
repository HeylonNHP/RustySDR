//! Replays a recording made by `rtl_sdr`: unsigned 8-bit I/Q pairs with no header.

use std::fs::File;
use std::io::Read;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use messages::{Frequency, Gain, SampleRate};

use super::{
    BLOCK_SAMPLES, DeviceError, OpenRadio, Pacer, Radio, SampleSink, SampleStream, StopHandle,
    block_samples, samples_from_u8,
};

/// Open a recording made at `rate`. The stream ends at the end of the file.
///
/// With `paced`, samples arrive in real time; without, as fast as possible.
pub fn open(path: &Path, rate: SampleRate, paced: bool) -> Result<OpenRadio, DeviceError> {
    Ok(OpenRadio {
        radio: Box::new(Recording),
        stream: Box::new(FileStream {
            file: File::open(path)?,
            rate,
            paced,
            stop: Arc::new(AtomicBool::new(false)),
        }),
    })
}

/// A recording's settings were fixed when it was made.
#[derive(Debug)]
struct Recording;

impl Radio for Recording {
    fn gains(&self) -> &[Gain] {
        &[]
    }

    fn set_center_frequency(&mut self, _frequency: Frequency) -> Result<(), DeviceError> {
        Err(DeviceError::Unsupported("tuning"))
    }

    fn set_sample_rate(&mut self, _rate: SampleRate) -> Result<(), DeviceError> {
        Err(DeviceError::Unsupported("changing the sample rate"))
    }

    fn set_gain(&mut self, _gain: Gain) -> Result<(), DeviceError> {
        Err(DeviceError::Unsupported("gain"))
    }

    fn set_tuner_agc(&mut self, _on: bool) -> Result<(), DeviceError> {
        Err(DeviceError::Unsupported("automatic gain"))
    }

    fn set_rtl_agc(&mut self, _on: bool) -> Result<(), DeviceError> {
        Err(DeviceError::Unsupported("automatic gain"))
    }
}

#[derive(Debug)]
struct FileStream {
    file: File,
    rate: SampleRate,
    paced: bool,
    stop: Arc<AtomicBool>,
}

impl SampleStream for FileStream {
    fn run(&mut self, sink: &mut SampleSink<'_>) -> Result<(), DeviceError> {
        let mut bytes = Vec::with_capacity(BLOCK_SAMPLES * 2);
        let mut block = Vec::with_capacity(BLOCK_SAMPLES);
        let mut pacer = Pacer::new();
        while !self.stop.swap(false, Ordering::SeqCst) {
            bytes.clear();
            (&mut self.file)
                .take(block_samples(self.rate) as u64 * 2)
                .read_to_end(&mut bytes)?;
            samples_from_u8(&bytes, &mut block);
            if block.is_empty() {
                break;
            }
            if self.paced {
                pacer.wait(block.len(), self.rate);
            }
            if sink(&block).is_break() {
                break;
            }
        }
        Ok(())
    }

    fn stop_handle(&self) -> StopHandle {
        let stop = Arc::clone(&self.stop);
        StopHandle::new(move || stop.store(true, Ordering::SeqCst))
    }
}
