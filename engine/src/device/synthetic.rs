//! A computed FM station, for testing without a radio.

use std::f64::consts::TAU;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use messages::{Frequency, Gain, SampleRate};
use num_complex::Complex32;

use super::{
    BLOCK_SAMPLES, DeviceError, OpenRadio, Pacer, Radio, SampleSink, SampleStream, StopHandle,
};

/// A station that carries one audio tone.
#[derive(Debug, Clone, Copy)]
pub struct Station {
    pub frequency: Frequency,
    pub tone_hz: f32,
    /// Peak frequency swing: about 75 kHz for wide FM, 2.5 to 5 kHz for narrow.
    pub deviation_hz: f32,
}

#[derive(Debug, Clone, Copy)]
struct Tuning {
    center: Frequency,
    rate: SampleRate,
}

/// Open a synthetic source. With `paced`, samples arrive in real time; without, as fast as possible.
pub fn open(station: Station, center: Frequency, rate: SampleRate, paced: bool) -> OpenRadio {
    let tuning = Arc::new(Mutex::new(Tuning { center, rate }));
    OpenRadio {
        radio: Box::new(SyntheticRadio {
            tuning: Arc::clone(&tuning),
        }),
        stream: Box::new(SyntheticStream {
            station,
            tuning,
            paced,
            stop: Arc::new(AtomicBool::new(false)),
            carrier_phase: 0.0,
            tone_phase: 0.0,
        }),
    }
}

#[derive(Debug)]
struct SyntheticRadio {
    tuning: Arc<Mutex<Tuning>>,
}

impl SyntheticRadio {
    fn change(&self, change: impl FnOnce(&mut Tuning)) {
        change(&mut self.tuning.lock().unwrap_or_else(PoisonError::into_inner));
    }
}

impl Radio for SyntheticRadio {
    fn gains(&self) -> &[Gain] {
        &[]
    }

    fn set_center_frequency(&mut self, frequency: Frequency) -> Result<(), DeviceError> {
        self.change(|tuning| tuning.center = frequency);
        Ok(())
    }

    fn set_sample_rate(&mut self, rate: SampleRate) -> Result<(), DeviceError> {
        self.change(|tuning| tuning.rate = rate);
        Ok(())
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
struct SyntheticStream {
    station: Station,
    tuning: Arc<Mutex<Tuning>>,
    paced: bool,
    stop: Arc<AtomicBool>,
    /// Radians, kept between blocks so the signal is continuous.
    carrier_phase: f64,
    tone_phase: f64,
}

impl SampleStream for SyntheticStream {
    fn run(&mut self, sink: &mut SampleSink<'_>) -> Result<(), DeviceError> {
        let mut block = vec![Complex32::default(); BLOCK_SAMPLES];
        let mut pacer = Pacer::new();
        while !self.stop.swap(false, Ordering::SeqCst) {
            let tuning = *self.tuning.lock().unwrap_or_else(PoisonError::into_inner);
            let rate = f64::from(tuning.rate.hz());
            let offset = self.station.frequency.offset_from(tuning.center) as f64;
            for sample in &mut block {
                *sample = Complex32::new(
                    self.carrier_phase.cos() as f32,
                    self.carrier_phase.sin() as f32,
                ) * 0.5;
                let swing = f64::from(self.station.deviation_hz) * self.tone_phase.sin();
                self.carrier_phase = (self.carrier_phase + TAU * (offset + swing) / rate) % TAU;
                self.tone_phase =
                    (self.tone_phase + TAU * f64::from(self.station.tone_hz) / rate) % TAU;
            }
            if self.paced {
                pacer.wait(block.len(), tuning.rate);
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
