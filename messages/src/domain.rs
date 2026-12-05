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

/// The width of a tuner's filter ahead of the sampling, above zero. "Automatic" is `None`
/// where one is used: the filter then follows the sample rate.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct TunerBandwidth(NonZeroU32);

impl TunerBandwidth {
    pub fn from_hz(hz: u32) -> Option<Self> {
        NonZeroU32::new(hz).map(Self)
    }

    pub fn hz(self) -> u32 {
        self.0.get()
    }

    /// The part of a tuner's `steps` (narrowest first) worth offering at a sample rate: those
    /// narrower than it, and the first one that covers it.
    pub fn offered(steps: &[Self], rate: SampleRate) -> &[Self] {
        let covering = steps.iter().position(|step| step.hz() >= rate.hz());
        &steps[..covering.map_or(steps.len(), |index| index + 1)]
    }
}

/// How far behind the radio everything is heard and seen, so that a gap in supply shorter than
/// this is not. No delay is `None` where one is used.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CaptureDelay(u32);

impl CaptureDelay {
    /// The shortest and longest accepted, in milliseconds.
    pub const MS: std::ops::RangeInclusive<u32> = 50..=5_000;

    pub fn from_ms(ms: u32) -> Option<Self> {
        Self::MS.contains(&ms).then_some(Self(ms))
    }

    pub fn ms(self) -> u32 {
        self.0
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

/// The level below which the audio is muted, in decibels relative to full scale of the
/// channel's signal. Higher is a stricter squelch. "Off" is `None` where one is used.
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd)]
pub struct Squelch(f32);

impl Squelch {
    pub const MIN_DB: f32 = -120.0;
    pub const MAX_DB: f32 = 0.0;

    /// Rejects values outside -120 to 0 dB, including NaN.
    pub fn from_db(db: f32) -> Option<Self> {
        (Self::MIN_DB..=Self::MAX_DB)
            .contains(&db)
            .then_some(Self(db))
    }

    pub fn db(self) -> f32 {
        self.0
    }
}

/// The tone control: how much the high notes are raised or lowered, and whether it is in use.
/// Off, the audio is left exactly as it is, and the amount is remembered.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Tone {
    pub on: bool,
    db: i8,
}

impl Tone {
    pub const MIN_DB: i8 = -12;
    pub const MAX_DB: i8 = 12;

    /// Rejects amounts outside -12 to +12 dB.
    pub fn new(on: bool, db: i8) -> Option<Self> {
        (Self::MIN_DB..=Self::MAX_DB)
            .contains(&db)
            .then_some(Self { on, db })
    }

    pub fn db(self) -> i8 {
        self.db
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DemodMode {
    FmWide,
    FmNarrow,
    Am,
    /// Single sideband above the dial frequency.
    SsbUpper,
    /// Single sideband below it.
    SsbLower,
}

/// How quickly SSB's automatic gain rises again after a strong signal.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum AgcSpeed {
    Fast,
    #[default]
    Medium,
    Slow,
}

impl DemodMode {
    pub fn is_ssb(self) -> bool {
        matches!(self, Self::SsbUpper | Self::SsbLower)
    }

    pub fn is_fm(self) -> bool {
        matches!(self, Self::FmWide | Self::FmNarrow)
    }
}

/// How AM is detected.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum AmDetector {
    /// By the signal's size alone.
    #[default]
    Envelope,
    /// Locked to the carrier, using both sidebands.
    Synchronous,
    /// Locked to the carrier, using the sideband above it only.
    SynchronousUpper,
    /// Locked to the carrier, using the sideband below it only.
    SynchronousLower,
}

/// How a synchronous detector is getting on with the carrier.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CarrierLock {
    /// While not locked, the envelope is heard instead.
    pub locked: bool,
    /// How far the carrier is from the tuned frequency.
    pub offset_hz: f32,
}

/// The width of the channel a VFO listens to, which is also its receive filter width.
///
/// One value for both: the filter follows the chosen channel width, so there is no second control
/// to keep in step with it. See `docs/DSP_ARCH_DECISIONS.md`, answers N and O.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ChannelWidth(NonZeroU32);

impl ChannelWidth {
    /// The narrowest channel accepted, in hertz.
    pub const MIN_HZ: u32 = 1_000;
    /// The widest channel accepted, in hertz.
    pub const MAX_HZ: u32 = 500_000;
    /// Narrowband FM at 12.5 kHz channel spacing.
    pub const NARROW_12_5_KHZ: Self = Self(NonZeroU32::new(12_500).unwrap());
    /// Narrowband FM at 25 kHz channel spacing.
    pub const NARROW_25_KHZ: Self = Self(NonZeroU32::new(25_000).unwrap());
    /// The AM width to start with (answer DC).
    pub const AM_10_KHZ: Self = Self(NonZeroU32::new(10_000).unwrap());
    /// The SSB width to start with: audio from 150 Hz to 2850 Hz.
    pub const SSB_2_7_KHZ: Self = Self(NonZeroU32::new(2_700).unwrap());
    /// A broadcast FM channel.
    pub const WIDE_200_KHZ: Self = Self(NonZeroU32::new(200_000).unwrap());

    /// Accepts [`Self::MIN_HZ`] to [`Self::MAX_HZ`].
    pub fn from_hz(hz: u32) -> Option<Self> {
        NonZeroU32::new(hz)
            .filter(|width| (Self::MIN_HZ..=Self::MAX_HZ).contains(&width.get()))
            .map(Self)
    }

    pub fn hz(self) -> u32 {
        self.0.get()
    }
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
    fn filter_steps_stop_at_the_first_that_covers_the_rate() {
        let hz = |hz| TunerBandwidth::from_hz(hz).unwrap();
        let steps = [hz(350_000), hz(1_200_000), hz(2_050_000), hz(2_430_000)];
        let offered = |rate| TunerBandwidth::offered(&steps, SampleRate::from_hz(rate).unwrap());
        assert_eq!(offered(250_000), &steps[..1]);
        assert_eq!(offered(2_048_000), &steps[..3]);
        assert_eq!(offered(3_200_000), &steps[..]);
        let none: &[TunerBandwidth] = &[];
        assert_eq!(
            TunerBandwidth::offered(none, SampleRate::from_hz(1).unwrap()),
            none
        );
    }

    #[test]
    fn channel_width_accepts_only_a_sensible_range() {
        assert!(ChannelWidth::from_hz(0).is_none());
        assert!(ChannelWidth::from_hz(ChannelWidth::MIN_HZ - 1).is_none());
        assert!(ChannelWidth::from_hz(ChannelWidth::MAX_HZ + 1).is_none());
        assert_eq!(
            ChannelWidth::from_hz(12_500),
            Some(ChannelWidth::NARROW_12_5_KHZ)
        );
        assert_eq!(ChannelWidth::WIDE_200_KHZ.hz(), 200_000);
    }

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
    fn squelch_rejects_out_of_range_values() {
        assert!(Squelch::from_db(-60.0).is_some());
        assert!(Squelch::from_db(-120.0).is_some());
        assert!(Squelch::from_db(0.0).is_some());
        assert!(Squelch::from_db(0.1).is_none());
        assert!(Squelch::from_db(-120.1).is_none());
        assert!(Squelch::from_db(f32::NAN).is_none());
        assert_eq!(Squelch::from_db(-45.5).map(Squelch::db), Some(-45.5));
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
