//! What the scanner is asked to do, and how it reports.

use crate::domain::Frequency;

/// The level in the spectrum, on the spectrum's scale (0 dB is a full-scale tone), that a peak
/// must reach to be worth a look. It is not the squelch's scale.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ScanThreshold(f32);

impl ScanThreshold {
    pub const MIN_DB: f32 = -140.0;
    pub const MAX_DB: f32 = 0.0;
    pub const DEFAULT: Self = Self(-60.0);

    /// Rejects values outside -140 to 0 dB, including NaN.
    pub fn from_db(db: f32) -> Option<Self> {
        (Self::MIN_DB..=Self::MAX_DB)
            .contains(&db)
            .then_some(Self(db))
    }

    pub fn db(self) -> f32 {
        self.0
    }
}

/// How long the scanner waits at each point.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScanTiming {
    settle: u16,
    resume: u32,
    max_hold: Option<u32>,
}

impl ScanTiming {
    pub const MAX_SETTLE_MS: u16 = 1_000;
    pub const MAX_RESUME_MS: u32 = 30_000;
    pub const MAX_HOLD_MS: u32 = 600_000;

    /// 10 ms to let a retune settle, 2 s after a signal ends, no limit on how long to stay.
    pub const DEFAULT: Self = Self {
        settle: 10,
        resume: 2_000,
        max_hold: None,
    };

    /// `settle_ms`: after moving, before the level is read (one block more is always waited).
    /// `resume_ms`: how long after the squelch closes before the scan goes on.
    /// `max_hold_ms`: the longest to stay on one signal, or `None` for no limit.
    pub fn new(settle_ms: u16, resume_ms: u32, max_hold_ms: Option<u32>) -> Option<Self> {
        let hold_ok = max_hold_ms.is_none_or(|ms| (1..=Self::MAX_HOLD_MS).contains(&ms));
        (settle_ms <= Self::MAX_SETTLE_MS && resume_ms <= Self::MAX_RESUME_MS && hold_ok).then_some(
            Self {
                settle: settle_ms,
                resume: resume_ms,
                max_hold: max_hold_ms,
            },
        )
    }

    pub fn settle_ms(self) -> u16 {
        self.settle
    }

    pub fn resume_ms(self) -> u32 {
        self.resume
    }

    pub fn max_hold_ms(self) -> Option<u32> {
        self.max_hold
    }
}

impl Default for ScanTiming {
    fn default() -> Self {
        Self::DEFAULT
    }
}

/// What is scanned.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScanMode {
    /// Every step from `from` to `to`, both included.
    Range { from: Frequency, to: Frequency },
    /// Only these frequencies.
    Channels(Vec<Frequency>),
}

/// Everything a scan needs, fixed when it starts.
#[derive(Debug, Clone, PartialEq)]
pub struct ScanSetup {
    pub mode: ScanMode,
    /// The distance between frequencies looked at in range mode, in hertz. The main window's
    /// step when the scan starts.
    pub step_hz: u32,
    pub threshold: ScanThreshold,
    pub timing: ScanTiming,
    /// Frequencies never stopped on. A frequency the scan looks at is left out when it is one of
    /// these, or nearer to one than half the distance it searches either side.
    pub excluded: Vec<Frequency>,
}

impl ScanSetup {
    /// The most frequencies one pass looks at, so a typing slip cannot ask for billions.
    pub const MAX_STEPS: u64 = 1_000_000;

    /// How many frequencies one pass looks at, or `None` if the setup cannot be scanned: a step of
    /// zero, a range backwards or too long, or no channels.
    pub fn steps(&self) -> Option<u64> {
        let count = match &self.mode {
            ScanMode::Range { from, to } => {
                if self.step_hz == 0 || to < from {
                    return None;
                }
                (to.hz() - from.hz()) / u64::from(self.step_hz) + 1
            },
            ScanMode::Channels(channels) => u64::try_from(channels.len()).ok()?,
        };
        (1..=Self::MAX_STEPS).contains(&count).then_some(count)
    }
}

/// What the scanner is doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ScanPhase {
    #[default]
    Stopped,
    /// Looking at the spectrum, or checking a candidate. The VFO does nothing.
    Looking,
    /// A signal is open on this frequency and the VFO is on it.
    Holding(Frequency),
    /// The signal on this frequency has ended; waiting out the resume delay.
    Waiting(Frequency),
}

/// Sent when the scanner's phase changes, not on every step.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScanReport {
    pub phase: ScanPhase,
    /// The scan ended because it was asked to or something took the VFO away.
    pub reason: Option<ScanEnd>,
}

/// Why a scan stopped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScanEnd {
    /// Asked to stop.
    Requested,
    /// The user tuned by hand, or changed something that moves the radio.
    Tuned,
    /// The receiver stopped or was restarted.
    ReceiverStopped,
}

#[cfg(test)]
mod tests;
