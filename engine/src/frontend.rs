//! Corrections applied to the raw samples on the capture thread, before they are split between
//! the consumers, so the spectrum and every demodulator see the same signal.
//!
//! Only the DC blocker exists. I/Q imbalance and frequency (ppm) correction are deferred; see
//! `docs/DSP_ARCH_DECISIONS.md`, "Front-end corrections".

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use messages::SampleRate;
use num_complex::Complex32;

use crate::dsp::dcblock::{DcBlocker, NOTCH_HZ};

/// The capture thread's side: corrects each block in place. It never blocks or allocates.
#[derive(Debug)]
pub struct FrontEnd {
    dc_blocker: DcBlocker,
    dc_block: Arc<AtomicBool>,
    /// Whether the blocker ran on the last block, to restart it when it is switched on.
    was_on: bool,
}

/// The other threads' side: switches corrections on and off. The change takes effect at the start
/// of the next block.
#[derive(Debug, Clone)]
pub struct FrontEndControl {
    dc_block: Arc<AtomicBool>,
}

impl FrontEnd {
    pub fn new(sample_rate: SampleRate, dc_block: bool) -> (FrontEnd, FrontEndControl) {
        let flag = Arc::new(AtomicBool::new(dc_block));
        (
            FrontEnd {
                dc_blocker: DcBlocker::new(f64::from(sample_rate.hz()), NOTCH_HZ),
                dc_block: Arc::clone(&flag),
                was_on: false,
            },
            FrontEndControl { dc_block: flag },
        )
    }

    /// Follow a change of the radio's sample rate.
    pub fn set_sample_rate(&mut self, sample_rate: SampleRate) {
        self.dc_blocker.set_sample_rate(f64::from(sample_rate.hz()));
    }

    pub fn process(&mut self, block: &mut [Complex32]) {
        let on = self.dc_block.load(Ordering::Relaxed);
        if on && !self.was_on {
            self.dc_blocker.reset();
        }
        self.was_on = on;
        if on {
            self.dc_blocker.process(block);
        }
    }
}

impl FrontEndControl {
    pub fn set_dc_block(&self, on: bool) {
        self.dc_block.store(on, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests;
