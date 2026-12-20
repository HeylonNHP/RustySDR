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

/// How many frequency bins the spectrum and waterfall have: a power of two. More bins show finer
/// detail and cost more processing; each doubling also lowers the noise in a bin by about 3 dB.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct FftSize(u32);

impl FftSize {
    pub const MIN: u32 = 64;
    pub const MAX: u32 = 65_536;
    /// What the spectrum starts with.
    pub const DEFAULT: Self = Self(2_048);
    /// The sizes the window offers, smallest first.
    const OFFERED: [u32; 8] = [256, 512, 1_024, 2_048, 4_096, 8_192, 16_384, 32_768];

    /// Accepts a power of two from [`Self::MIN`] to [`Self::MAX`].
    pub fn new(bins: u32) -> Option<Self> {
        (bins.is_power_of_two() && (Self::MIN..=Self::MAX).contains(&bins)).then_some(Self(bins))
    }

    pub fn bins(self) -> u32 {
        self.0
    }

    /// The sizes the window offers, smallest first.
    pub fn offered() -> impl Iterator<Item = Self> {
        Self::OFFERED.into_iter().map(Self)
    }
}

impl Default for FftSize {
    fn default() -> Self {
        Self::DEFAULT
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

/// How far the radio's crystal is out, in parts per million. Cheap dongles are a few ppm off,
/// which moves every station by that much of its frequency; this is added back.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct FrequencyCorrection(i16);

impl FrequencyCorrection {
    /// The most either way. Real crystals are within about 100; this leaves room.
    pub const PPM: std::ops::RangeInclusive<i32> = -1_000..=1_000;

    pub fn from_ppm(ppm: i32) -> Option<Self> {
        i16::try_from(ppm)
            .ok()
            .filter(|ppm| Self::PPM.contains(&i32::from(*ppm)))
            .map(Self)
    }

    pub fn ppm(self) -> i32 {
        i32::from(self.0)
    }
}

/// Reading the radio's converter directly, which reaches below the tuner's range (HF).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum DirectSampling {
    /// The tuner is used.
    #[default]
    Off,
    /// The converter's I input.
    IBranch,
    /// The converter's Q input.
    QBranch,
}

/// Settings of the radio's front end that only some radios have. A radio without one ignores it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Hardware {
    pub correction: FrequencyCorrection,
    pub direct_sampling: DirectSampling,
    /// Move the tuner's oscillator off the centre, away from the DC spike.
    pub offset_tuning: bool,
    /// Power an active antenna or amplifier through the antenna cable.
    pub bias_tee: bool,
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

/// How noise is reduced.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum NoiseMethod {
    /// Spectral: it learns the noise in each frequency and turns it down. Light on the processor.
    #[default]
    Spectral,
    /// A neural network trained to pick speech out of noise. Heavier, and it needs a model file.
    Neural,
}

impl NoiseMethod {
    /// Every method, in the order the window lists them.
    pub const ALL: [Self; 2] = [Self::Spectral, Self::Neural];

    /// What the window and the messages call it.
    pub fn name(self) -> &'static str {
        match self {
            Self::Spectral => "Spectral",
            Self::Neural => "Neural",
        }
    }
}

/// Noise reduction for speech: how, how far noise may be turned down, and whether it is in use.
/// Off, the audio is left exactly as it is, and the rest is remembered. It does nothing in
/// wide FM.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct NoiseReduction {
    pub on: bool,
    method: NoiseMethod,
    db: u8,
}

impl NoiseReduction {
    pub const MIN_DB: u8 = 6;
    pub const MAX_DB: u8 = 24;
    pub const DEFAULT: Self = Self {
        on: false,
        method: NoiseMethod::Spectral,
        db: 12,
    };

    /// With the spectral method. Rejects amounts outside 6 to 24 dB.
    pub fn new(on: bool, db: u8) -> Option<Self> {
        (Self::MIN_DB..=Self::MAX_DB).contains(&db).then_some(Self {
            on,
            method: NoiseMethod::Spectral,
            db,
        })
    }

    /// The same, by another method.
    #[must_use]
    pub fn with_method(self, method: NoiseMethod) -> Self {
        Self { method, ..self }
    }

    pub fn method(self) -> NoiseMethod {
        self.method
    }

    pub fn db(self) -> u8 {
        self.db
    }
}

impl Default for NoiseReduction {
    fn default() -> Self {
        Self::DEFAULT
    }
}

/// The impulse noise blanker: whether it is in use, and how loud a spike must be, in times the
/// usual level, to be muted. Off, the samples are left exactly as they are, and the number is
/// remembered. It works in every mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct NoiseBlanking {
    pub on: bool,
    times: u8,
}

impl NoiseBlanking {
    pub const MIN_TIMES: u8 = 2;
    pub const MAX_TIMES: u8 = 20;
    pub const DEFAULT: Self = Self {
        on: false,
        times: 5,
    };

    /// Rejects numbers outside 2 to 20.
    pub fn new(on: bool, times: u8) -> Option<Self> {
        (Self::MIN_TIMES..=Self::MAX_TIMES)
            .contains(&times)
            .then_some(Self { on, times })
    }

    pub fn times(self) -> u8 {
        self.times
    }
}

impl Default for NoiseBlanking {
    fn default() -> Self {
        Self::DEFAULT
    }
}

/// How wide FM's stereo is decoded: not at all, always when there is a pilot, or only as far as
/// the signal is good enough, like a car radio.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum StereoMode {
    Mono,
    Stereo,
    #[default]
    Auto,
}

/// How good the signal must be, as a carrier-to-noise ratio in decibels, for automatic stereo to
/// be complete. Six decibels below it the sound is mono.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct StereoThreshold(u8);

impl StereoThreshold {
    pub const MIN_DB: u8 = 12;
    pub const MAX_DB: u8 = 35;
    pub const DEFAULT: Self = Self(22);

    /// Rejects values outside 12 to 35 dB.
    pub fn new(db: u8) -> Option<Self> {
        (Self::MIN_DB..=Self::MAX_DB)
            .contains(&db)
            .then_some(Self(db))
    }

    pub fn db(self) -> u8 {
        self.0
    }
}

impl Default for StereoThreshold {
    fn default() -> Self {
        Self::DEFAULT
    }
}

/// The two audio cuts: a high-pass at 300 Hz, which removes the sub-tones sent with FM, and a
/// low-pass at 3 kHz, which takes off treble hiss. Off, the audio is left exactly as it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct AudioCut {
    pub high_pass: bool,
    pub low_pass: bool,
}

/// The zero-tail squelch: whether the audio is played late so that the squelch can cut it where
/// the signal was lost, the longest dropout it plays through, and how much more it cuts than it
/// must, for safety.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ZeroTail {
    pub on: bool,
    hold_ms: u16,
    margin_ms: u8,
}

impl ZeroTail {
    pub const MIN_HOLD_MS: u16 = 50;
    pub const MAX_HOLD_MS: u16 = 5_000;
    pub const MAX_MARGIN_MS: u8 = 100;
    /// Off, and a quarter of a second with a 3 ms margin when switched on.
    pub const DEFAULT: Self = Self {
        on: false,
        hold_ms: 250,
        margin_ms: 3,
    };
    /// SSB has no carrier, so its pauses between words are dropouts: a longer hold. Its sharp
    /// filter smears the loss of a signal, so a longer margin too.
    pub const SSB_DEFAULT: Self = Self {
        on: false,
        hold_ms: 1_000,
        margin_ms: 10,
    };

    /// Rejects hold times outside 50 ms to 5 s, and margins over 100 ms.
    pub fn new(on: bool, hold_ms: u16, margin_ms: u8) -> Option<Self> {
        ((Self::MIN_HOLD_MS..=Self::MAX_HOLD_MS).contains(&hold_ms)
            && margin_ms <= Self::MAX_MARGIN_MS)
            .then_some(Self {
                on,
                hold_ms,
                margin_ms,
            })
    }

    pub fn hold_ms(self) -> u16 {
        self.hold_ms
    }

    pub fn margin_ms(self) -> u8 {
        self.margin_ms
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

/// The file format of a recording.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum RecordingFormat {
    /// Lossless and about half the size of WAV.
    #[default]
    Flac,
    Wav,
}

impl RecordingFormat {
    /// The file name's ending, without the dot.
    pub fn extension(self) -> &'static str {
        match self {
            Self::Flac => "flac",
            Self::Wav => "wav",
        }
    }
}

/// The sample rate of a recording, one of a short list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct RecordingRate(u32);

impl RecordingRate {
    /// The rates offered, lowest first.
    pub const ALL: [Self; 5] = [
        Self(8_000),
        Self(16_000),
        Self(22_050),
        Self(44_100),
        Self(48_000),
    ];
    pub const DEFAULT: Self = Self(48_000);

    /// Rejects any rate not in [`Self::ALL`].
    pub fn from_hz(hz: u32) -> Option<Self> {
        Self::ALL.into_iter().find(|rate| rate.0 == hz)
    }

    pub fn hz(self) -> u32 {
        self.0
    }
}

impl Default for RecordingRate {
    fn default() -> Self {
        Self::DEFAULT
    }
}

/// How hard the FLAC encoder works to make the file small: 0 is fastest and largest, 8 slowest
/// and smallest. The numbers are those of the `flac` program's `-0` to `-8`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct FlacLevel(u8);

impl FlacLevel {
    pub const MIN: u8 = 0;
    pub const MAX: u8 = 8;
    /// The `flac` program's own default.
    pub const DEFAULT: Self = Self(5);

    /// Rejects a level above [`Self::MAX`].
    pub fn new(level: u8) -> Option<Self> {
        (level <= Self::MAX).then_some(Self(level))
    }

    pub fn level(self) -> u8 {
        self.0
    }
}

impl Default for FlacLevel {
    fn default() -> Self {
        Self::DEFAULT
    }
}

/// How the audio is recorded. 16 bits a sample, always.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct RecordingSettings {
    pub format: RecordingFormat,
    pub rate: RecordingRate,
    /// Two channels; otherwise one, the two mixed.
    pub stereo: bool,
    /// Pause while the squelch is shut.
    pub skip_silence: bool,
    /// For FLAC only.
    pub flac_level: FlacLevel,
}

impl Default for RecordingSettings {
    fn default() -> Self {
        Self {
            format: RecordingFormat::default(),
            rate: RecordingRate::DEFAULT,
            stereo: true,
            skip_silence: false,
            flac_level: FlacLevel::DEFAULT,
        }
    }
}

/// What a recording is doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecordingPhase {
    Recording,
    /// Skipping silence: the squelch is shut.
    Paused,
}

#[cfg(test)]
mod tests;
