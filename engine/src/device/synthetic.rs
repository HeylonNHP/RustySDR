//! A computed FM station, for testing without a radio.

use std::f64::consts::TAU;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use messages::{Frequency, Gain, SampleRate};
use num_complex::Complex32;

use super::{
    BLOCK_SAMPLES, DeviceError, OpenRadio, Pacer, Radio, SampleSink, SampleStream, StopHandle,
    block_samples,
};

/// A station that carries one audio tone.
#[derive(Debug, Clone, Copy)]
pub struct Station {
    pub frequency: Frequency,
    pub tone_hz: f32,
    /// Peak frequency swing: about 75 kHz for wide FM, 2.5 to 5 kHz for narrow.
    pub deviation_hz: f32,
}

/// Faults a real receiver adds to the signal. All zero means a clean signal.
///
/// They give the front-end corrections known ground truth to be tested against.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Impairments {
    /// Added to every sample.
    pub dc_offset: Complex32,
    /// The quadrature (Q) arm is scaled by `1 + iq_gain_error`.
    pub iq_gain_error: f32,
    /// The quadrature (Q) arm is skewed by this angle, in radians.
    pub iq_phase_error: f32,
    /// How far the receiver's clock is off, in parts per million. The station appears shifted by
    /// this fraction of its own frequency.
    pub frequency_error_ppm: f32,
}

#[derive(Debug, Clone, Copy)]
struct Tuning {
    center: Frequency,
    rate: SampleRate,
}

/// Open a synthetic source. With `paced`, samples arrive in real time; without, as fast as possible.
pub fn open(station: Station, center: Frequency, rate: SampleRate, paced: bool) -> OpenRadio {
    open_with(station, Impairments::default(), center, rate, paced)
}

/// Like [`open`], with faults added to the signal.
pub fn open_with(
    station: Station,
    impairments: Impairments,
    center: Frequency,
    rate: SampleRate,
    paced: bool,
) -> OpenRadio {
    let tuning = Arc::new(Mutex::new(Tuning { center, rate }));
    OpenRadio {
        radio: Box::new(SyntheticRadio {
            tuning: Arc::clone(&tuning),
        }),
        stream: Box::new(SyntheticStream {
            station,
            impairments,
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
    impairments: Impairments,
    tuning: Arc<Mutex<Tuning>>,
    paced: bool,
    stop: Arc<AtomicBool>,
    /// Radians, kept between blocks so the signal is continuous.
    carrier_phase: f64,
    tone_phase: f64,
}

impl SampleStream for SyntheticStream {
    fn run(&mut self, sink: &mut SampleSink<'_>) -> Result<(), DeviceError> {
        let mut block = Vec::with_capacity(BLOCK_SAMPLES);
        let mut pacer = Pacer::new();
        while !self.stop.swap(false, Ordering::SeqCst) {
            let tuning = *self.tuning.lock().unwrap_or_else(PoisonError::into_inner);
            let rate = f64::from(tuning.rate.hz());
            let clock_error_hz = f64::from(self.impairments.frequency_error_ppm)
                * 1e-6
                * self.station.frequency.hz() as f64;
            let offset = self.station.frequency.offset_from(tuning.center) as f64 + clock_error_hz;
            let (sin_skew, cos_skew) = f64::from(self.impairments.iq_phase_error).sin_cos();
            let q_gain = 1.0 + f64::from(self.impairments.iq_gain_error);
            block.resize(block_samples(tuning.rate), Complex32::default());
            for sample in &mut block {
                let (sin, cos) = self.carrier_phase.sin_cos();
                // The Q arm is scaled, then skewed toward the I arm.
                let q = q_gain * (sin * cos_skew + cos * sin_skew);
                *sample = Complex32::new(cos as f32, q as f32) * 0.5 + self.impairments.dc_offset;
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
