//! Checked domain values. A value of one of these types is always usable.

use std::num::{NonZeroU32, NonZeroU64};

/// A radio frequency, above zero. Whether a device can tune it is the engine's check.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Frequency(NonZeroU64);

impl Frequency {
    pub fn from_hz(hz: u64) -> Option<Self> {
        NonZeroU64::new(hz).map(Self)
    }

    pub fn hz(self) -> u64 {
        self.0.get()
    }

    /// Signed distance in hertz from `center` to this frequency, as a VFO offset.
    pub fn offset_from(self, center: Self) -> i64 {
        let distance = i64::try_from(self.hz().abs_diff(center.hz())).unwrap_or(i64::MAX);
        if self >= center { distance } else { -distance }
    }
}

/// Samples per second delivered by a device, above zero.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SampleRate(NonZeroU32);

impl SampleRate {
    pub fn from_hz(hz: u32) -> Option<Self> {
        NonZeroU32::new(hz).map(Self)
    }

    pub fn hz(self) -> u32 {
        self.0.get()
    }
}

/// A gain in tenths of a decibel, the unit `librtlsdr` uses.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Gain(i32);

impl Gain {
    pub fn from_tenths_db(tenths: i32) -> Self {
        Self(tenths)
    }

    pub fn tenths_db(self) -> i32 {
        self.0
    }

    pub fn db(self) -> f64 {
        f64::from(self.0) / 10.0
    }
}

/// Spectrum and waterfall updates per second.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct FrameRate(NonZeroU32);

impl FrameRate {
    pub const MAX: u32 = 120;

    /// Accepts 1 to [`Self::MAX`].
    pub fn new(per_second: u32) -> Option<Self> {
        NonZeroU32::new(per_second)
            .filter(|rate| rate.get() <= Self::MAX)
            .map(Self)
    }

    pub fn per_second(self) -> u32 {
        self.0.get()
    }
}

/// Audio volume from silent (0.0) to full (1.0).
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd)]
pub struct Volume(f32);

impl Volume {
    /// Rejects values outside 0.0 to 1.0, including NaN.
    pub fn new(level: f32) -> Option<Self> {
        (0.0..=1.0).contains(&level).then_some(Self(level))
    }

    pub fn level(self) -> f32 {
        self.0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DemodMode {
    FmWide,
    FmNarrow,
}

/// FM de-emphasis time constant.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DeEmphasis {
    Off,
    Us50,
    Us75,
}

/// Identifies one VFO. The MVP has exactly one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct VfoId(pub u32);

/// Identifies one attached radio, as reported by the engine.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct DeviceId(pub String);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zero_is_not_a_frequency_or_sample_rate() {
        assert!(Frequency::from_hz(0).is_none());
        assert!(SampleRate::from_hz(0).is_none());
    }

    #[test]
    fn vfo_offset_is_signed() {
        let center = Frequency::from_hz(100_000_000).unwrap();
        let above = Frequency::from_hz(100_200_000).unwrap();
        let below = Frequency::from_hz(99_800_000).unwrap();
        assert_eq!(above.offset_from(center), 200_000);
        assert_eq!(below.offset_from(center), -200_000);
        assert_eq!(center.offset_from(center), 0);
    }

    #[test]
    fn gain_converts_to_decibels() {
        assert!((Gain::from_tenths_db(496).db() - 49.6).abs() < 1e-9);
    }

    #[test]
    fn frame_rate_is_limited() {
        assert!(FrameRate::new(0).is_none());
        assert_eq!(FrameRate::new(30).map(FrameRate::per_second), Some(30));
        assert!(FrameRate::new(FrameRate::MAX + 1).is_none());
    }

    #[test]
    fn volume_rejects_out_of_range_values() {
        assert!(Volume::new(0.0).is_some());
        assert!(Volume::new(1.0).is_some());
        assert!(Volume::new(-0.1).is_none());
        assert!(Volume::new(1.1).is_none());
        assert!(Volume::new(f32::NAN).is_none());
    }
}
