//! End-to-end tests of FM demodulation: a synthetic station in, a recovered tone out.

use std::f64::consts::TAU;
use std::ops::ControlFlow;

use engine::demod::{AUDIO_RATE_HZ, chain::Demodulator, peak_deviation_hz};
use engine::device::{BLOCK_SAMPLES, OpenRadio, synthetic};
use engine::frontend::FrontEnd;
use messages::{
    ChannelWidth, DeEmphasis, DemodMode, Frequency, NoiseBlanking, NoiseReduction, SampleRate,
    Squelch,
};
use num_complex::Complex32;

const CENTER_HZ: u64 = 100_000_000;
const AUDIO: f64 = AUDIO_RATE_HZ as f64;
/// Blocks of audio to skip while the filters fill and settle: 8 blocks is about 0.13 s.
const SETTLE_BLOCKS: usize = 8;

fn hz(hz: u64) -> Frequency {
    Frequency::from_hz(hz).expect("frequency")
}

fn rate(hz: u32) -> SampleRate {
    SampleRate::from_hz(hz).expect("rate")
}

/// What the test runs: a station and how the demodulator is set up for it.
#[derive(Clone, Copy)]
struct Case {
    rate_hz: u32,
    mode: DemodMode,
    width: ChannelWidth,
    de_emphasis: DeEmphasis,
    /// Where the station is above the radio's centre, and where the demodulator listens.
    station_offset_hz: i64,
    listen_offset_hz: i64,
    tone_hz: f32,
    deviation_hz: f32,
}

impl Case {
    fn wide(rate_hz: u32) -> Self {
        Self {
            rate_hz,
            mode: DemodMode::FmWide,
            width: ChannelWidth::WIDE_200_KHZ,
            de_emphasis: DeEmphasis::Off,
            station_offset_hz: 0,
            listen_offset_hz: 0,
            tone_hz: 1_000.0,
            deviation_hz: 75_000.0,
        }
    }

    fn narrow(rate_hz: u32, width: ChannelWidth) -> Self {
        Self {
            mode: DemodMode::FmNarrow,
            width,
            deviation_hz: peak_deviation_hz(DemodMode::FmNarrow, width).expect("FM") as f32,
            ..Self::wide(rate_hz)
        }
    }

    fn station(self, offset_hz: i64) -> synthetic::Station {
        synthetic::Station {
            frequency: hz((CENTER_HZ.cast_signed() + offset_hz).cast_unsigned()),
            tone_hz: self.tone_hz,
            deviation_hz: self.deviation_hz,
        }
    }

    fn demodulator(self) -> Demodulator {
        Demodulator::new(
            rate(self.rate_hz),
            self.mode,
            self.width,
            self.de_emphasis,
            self.listen_offset_hz,
        )
        .expect("demodulator")
    }
}

/// Read `blocks` blocks of IQ from a source, one `Vec` per block.
fn read_blocks(open: &mut OpenRadio, blocks: usize) -> Vec<Vec<Complex32>> {
    let mut out = Vec::new();
    open.stream
        .run(&mut |block| {
            out.push(block.to_vec());
            if out.len() < blocks {
                ControlFlow::Continue(())
            } else {
                ControlFlow::Break(())
            }
        })
        .expect("stream");
    out
}

fn open(case: Case, offset_hz: i64) -> OpenRadio {
    synthetic::open(
        case.station(offset_hz),
        hz(CENTER_HZ),
        rate(case.rate_hz),
        false,
    )
}

/// Demodulate `blocks` blocks of a station, one block at a time as the engine will.
fn demodulate(case: Case, blocks: usize) -> Vec<f32> {
    let mut demod = case.demodulator();
    let mut audio = Vec::new();
    for block in read_blocks(&mut open(case, case.station_offset_hz), blocks) {
        demod.process(&block, &mut audio);
    }
    audio
}

/// Audio after the start-up period.
fn settled(audio: &[f32]) -> &[f32] {
    // One block of IQ is 32,768 samples; at 2.048 MS/s that is 16 ms, or 768 samples of audio.
    &audio[SETTLE_BLOCKS * 768..]
}

/// The size of the component of `audio` at `frequency_hz`.
fn level(audio: &[f32], frequency_hz: f64) -> f64 {
    let (mut re, mut im) = (0.0, 0.0);
    for (n, sample) in audio.iter().enumerate() {
        let angle = -TAU * frequency_hz * n as f64 / AUDIO;
        re += f64::from(*sample) * angle.cos();
        im += f64::from(*sample) * angle.sin();
    }
    // A real tone of amplitude a has a / 2 at its positive frequency, so double it.
    2.0 * re.hypot(im) / audio.len() as f64
}

/// Add a noise floor, as a real receiver has: an FM discriminator follows whatever is strongest in
/// its channel, however weak, so without noise it would happily demodulate a station 60 dB down.
fn add_noise(blocks: &mut [Vec<Complex32>], amplitude: f32) {
    let mut state = 0x2545_F491_4F6C_DD1D_u64;
    let mut next = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        ((state >> 40) as f32 / (1_u64 << 23) as f32) - 1.0
    };
    for sample in blocks.iter_mut().flatten() {
        *sample += Complex32::new(next(), next()) * amplitude;
    }
}

fn rms(audio: &[f32]) -> f64 {
    (audio.iter().map(|s| f64::from(*s).powi(2)).sum::<f64>() / audio.len() as f64).sqrt()
}

#[track_caller]
fn assert_tone(audio: &[f32], tone_hz: f64, amplitude: f64) {
    let got = level(audio, tone_hz);
    assert!(
        (got - amplitude).abs() < amplitude * 0.03 + 0.002,
        "tone at {tone_hz} Hz was {got}, expected {amplitude}"
    );
    // Almost everything in the audio is that tone: noise and distortion are small.
    let distortion = (rms(audio) * std::f64::consts::SQRT_2 - got).abs();
    assert!(
        distortion < 0.05 * amplitude + 0.003,
        "off-tone content was {distortion}"
    );
}

#[test]
fn wide_fm_recovers_the_tone_at_both_capture_rates() {
    for rate_hz in [2_048_000, 2_400_000] {
        let audio = demodulate(Case::wide(rate_hz), 40);
        assert_tone(settled(&audio), 1_000.0, 1.0);
    }
}

#[test]
fn narrow_fm_recovers_the_tone_at_both_widths_and_both_capture_rates() {
    for rate_hz in [2_048_000, 2_400_000] {
        for width in [ChannelWidth::NARROW_12_5_KHZ, ChannelWidth::NARROW_25_KHZ] {
            let audio = demodulate(Case::narrow(rate_hz, width), 40);
            assert_tone(settled(&audio), 1_000.0, 1.0);
        }
    }
}

#[test]
fn a_custom_narrow_width_follows_the_fifth_of_the_width_rule() {
    let width = ChannelWidth::from_hz(20_000).expect("width");
    let case = Case::narrow(2_048_000, width);
    assert_eq!(case.deviation_hz, 4_000.0);
    assert_tone(settled(&demodulate(case, 40)), 1_000.0, 1.0);
}

#[test]
fn the_audio_level_follows_the_deviation_so_the_scale_is_checked() {
    // Half the deviation is half the audio.
    let case = Case {
        deviation_hz: 37_500.0,
        ..Case::wide(2_048_000)
    };
    assert_tone(settled(&demodulate(case, 40)), 1_000.0, 0.5);
    let case = Case {
        deviation_hz: 1_250.0,
        ..Case::narrow(2_048_000, ChannelWidth::NARROW_12_5_KHZ)
    };
    assert_tone(settled(&demodulate(case, 40)), 1_000.0, 0.5);
}

#[test]
fn a_station_away_from_the_centre_is_found_by_the_vfo_offset() {
    for (mode_case, offset) in [
        (Case::wide(2_048_000), 300_000),
        (Case::wide(2_048_000), -450_000),
        (
            Case::narrow(2_048_000, ChannelWidth::NARROW_12_5_KHZ),
            123_000,
        ),
        (
            Case::narrow(2_400_000, ChannelWidth::NARROW_25_KHZ),
            -800_000,
        ),
    ] {
        let case = Case {
            station_offset_hz: offset,
            listen_offset_hz: offset,
            ..mode_case
        };
        assert_tone(settled(&demodulate(case, 40)), 1_000.0, 1.0);
    }
}

#[test]
fn listening_at_the_wrong_offset_gives_no_tone() {
    let case = Case {
        station_offset_hz: 300_000,
        listen_offset_hz: -300_000,
        ..Case::wide(2_048_000)
    };
    let mut demod = case.demodulator();
    let mut blocks = read_blocks(&mut open(case, case.station_offset_hz), 40);
    add_noise(&mut blocks, 0.05);
    let mut audio = Vec::new();
    for block in &blocks {
        demod.process(block, &mut audio);
    }
    assert!(level(settled(&audio), 1_000.0) < 0.05);
}

#[test]
fn the_offset_can_change_while_running() {
    let case = Case {
        station_offset_hz: 200_000,
        listen_offset_hz: 0,
        ..Case::narrow(2_048_000, ChannelWidth::NARROW_25_KHZ)
    };
    let mut demod = case.demodulator();
    let mut blocks = read_blocks(&mut open(case, 200_000), 100);
    add_noise(&mut blocks, 0.05);
    let (mut before, mut after, mut gone) = (Vec::new(), Vec::new(), Vec::new());
    for (n, block) in blocks.iter().enumerate() {
        if n == 30 {
            demod.set_offset(200_000).expect("set offset");
        }
        if n == 70 {
            demod.set_offset(-200_000).expect("set offset");
        }
        let out = match n {
            0..30 => &mut before,
            30..70 => &mut after,
            _ => &mut gone,
        };
        demod.process(block, out);
    }
    // Tuned away: no tone. Tuned on, without rebuilding anything: the tone. Away again: gone.
    assert!(level(settled(&before), 1_000.0) < 0.05);
    assert_tone(settled(&after), 1_000.0, 1.0);
    assert!(level(settled(&gone), 1_000.0) < 0.05);
}

/// What a de-emphasis filter does to a tone at 48 kHz, from its transfer function.
fn de_emphasis_gain(tau: f64, frequency_hz: f64) -> f64 {
    let alpha = 1.0 - (-1.0 / (AUDIO * tau)).exp();
    let keep = 1.0 - alpha;
    let omega = TAU * frequency_hz / AUDIO;
    alpha / (1.0 - 2.0 * keep * omega.cos() + keep * keep).sqrt()
}

#[test]
fn de_emphasis_off_50_and_75_attenuate_a_high_tone_as_the_theory_says() {
    for (de_emphasis, tau) in [
        (DeEmphasis::Off, None),
        (DeEmphasis::Us50, Some(50e-6)),
        (DeEmphasis::Us75, Some(75e-6)),
    ] {
        let case = Case {
            tone_hz: 8_000.0,
            de_emphasis,
            ..Case::wide(2_048_000)
        };
        let audio = demodulate(case, 40);
        let expected = tau.map_or(1.0, |tau| de_emphasis_gain(tau, 8_000.0));
        assert_tone(settled(&audio), 8_000.0, expected);
    }
}

/// Add a second station, scaled in amplitude, to a stream of blocks.
fn add_neighbour(blocks: &mut [Vec<Complex32>], neighbour: Case, offset_hz: i64, amplitude: f32) {
    let mut open = open(neighbour, offset_hz);
    for (block, other) in blocks.iter_mut().zip(read_blocks(&mut open, 40)) {
        for (sample, extra) in block.iter_mut().zip(other) {
            *sample += extra * amplitude;
        }
    }
}

#[test]
fn a_stronger_station_one_channel_away_does_not_drown_the_wanted_one() {
    for width in [ChannelWidth::NARROW_12_5_KHZ, ChannelWidth::NARROW_25_KHZ] {
        let wanted = Case::narrow(2_048_000, width);
        let spacing = i64::from(width.hz());
        // The neighbours carry a different tone and are 20 times stronger (26 dB), on both sides.
        let neighbour = Case {
            tone_hz: 2_300.0,
            ..wanted
        };
        let mut blocks = read_blocks(&mut open(wanted, 0), 40);
        add_neighbour(&mut blocks, neighbour, spacing, 20.0);
        add_neighbour(&mut blocks, neighbour, -spacing, 20.0);

        let mut demod = wanted.demodulator();
        let mut audio = Vec::new();
        for block in &blocks {
            demod.process(block, &mut audio);
        }
        let audio = settled(&audio);
        let wanted_level = level(audio, 1_000.0);
        let leaked = level(audio, 2_300.0);
        assert!(
            wanted_level > 0.9,
            "{} Hz: the wanted tone was {wanted_level}",
            width.hz()
        );
        assert!(
            leaked < wanted_level / 10.0,
            "{} Hz: the neighbour's tone leaked at {leaked}",
            width.hz()
        );
    }
}

#[test]
fn blocks_of_any_size_give_the_same_audio_as_whole_blocks() {
    let case = Case::narrow(2_048_000, ChannelWidth::NARROW_25_KHZ);
    let blocks = read_blocks(&mut open(case, 0), 12);
    let whole: Vec<Complex32> = blocks.concat();

    let mut a = case.demodulator();
    let mut by_block = Vec::new();
    for block in &blocks {
        a.process(block, &mut by_block);
    }

    let mut b = case.demodulator();
    let mut by_piece = Vec::new();
    let mut rest = &whole[..];
    for size in [1, 17, 5_000, 40_000, 7, 123_456] {
        let (head, tail) = rest.split_at(size.min(rest.len()));
        b.process(head, &mut by_piece);
        rest = tail;
    }
    b.process(rest, &mut by_piece);

    // The block-FFT filter releases audio in blocks, so the two may differ in how much has come
    // out so far, but what has come out must agree.
    let common = by_block.len().min(by_piece.len());
    assert!(common > 5_000, "only {common} samples to compare");
    for (n, (x, y)) in by_block.iter().zip(&by_piece).take(common).enumerate() {
        assert!((x - y).abs() < 1e-3, "sample {n}: {x} against {y}");
    }
}

#[test]
fn the_block_size_the_engine_uses_is_the_one_the_tests_use() {
    // The settling arithmetic in `settled` assumes 32,768-sample blocks.
    assert_eq!(BLOCK_SAMPLES, 32_768);
}

/// Demodulate a station that sits on the radio's centre frequency, with the faults of a real
/// receiver, through the front end.
fn demodulate_through_front_end(
    case: Case,
    impairments: synthetic::Impairments,
    dc_block: bool,
) -> Vec<f32> {
    let mut open = synthetic::open_with(
        case.station(0),
        impairments,
        hz(CENTER_HZ),
        rate(case.rate_hz),
        false,
    );
    let (mut front, _control) = FrontEnd::new(rate(case.rate_hz), dc_block);
    let mut demod = case.demodulator();
    let mut audio = Vec::new();
    for mut block in read_blocks(&mut open, 40) {
        front.process(&mut block);
        demod.process(&block, &mut audio);
    }
    audio
}

#[test]
fn the_dc_blocker_rescues_a_station_on_the_centre_that_a_dc_spike_would_swamp() {
    // The spike is stronger than the station's 0.5 carrier, so the discriminator follows the
    // spike and the tone is lost, unless the front end takes it out first.
    let impairments = synthetic::Impairments {
        dc_offset: Complex32::new(0.6, -0.3),
        ..Default::default()
    };
    for case in [
        Case::wide(2_048_000),
        Case::narrow(2_048_000, ChannelWidth::NARROW_12_5_KHZ),
        Case::narrow(2_400_000, ChannelWidth::NARROW_25_KHZ),
    ] {
        let without = demodulate_through_front_end(case, impairments, false);
        assert!(
            level(settled(&without), 1_000.0) < 0.5,
            "the spike should have suppressed the tone, but it was {}",
            level(settled(&without), 1_000.0)
        );
        let with = demodulate_through_front_end(case, impairments, true);
        assert_tone(settled(&with), 1_000.0, 1.0);
    }
}

#[test]
fn the_dc_blocker_leaves_a_clean_signal_alone() {
    for case in [
        Case::wide(2_048_000),
        Case::narrow(2_048_000, ChannelWidth::NARROW_12_5_KHZ),
    ] {
        let audio = demodulate_through_front_end(case, synthetic::Impairments::default(), true);
        assert_tone(settled(&audio), 1_000.0, 1.0);
    }
}

#[test]
fn the_stereo_pilot_of_a_broadcast_station_is_removed_from_wide_fm_audio() {
    // A 19 kHz pilot at 10% of the 75 kHz deviation is a full-size 0.1 if nothing removes it.
    for rate_hz in [2_048_000, 2_400_000] {
        let case = Case {
            tone_hz: 19_000.0,
            deviation_hz: 7_500.0,
            ..Case::wide(rate_hz)
        };
        let audio = demodulate(case, 40);
        let pilot = level(settled(&audio), 19_000.0);
        assert!(
            pilot < 0.01,
            "the pilot came out at {pilot} (limit -40 dB below full scale)"
        );
        // A 15 kHz tone at the same size passes.
        let case = Case {
            tone_hz: 15_000.0,
            ..case
        };
        let audio = demodulate(case, 40);
        assert!((level(settled(&audio), 15_000.0) - 0.1).abs() < 0.01);
    }
}

#[test]
fn narrow_fm_audio_is_cut_just_above_its_own_bandwidth() {
    // 12.5 kHz channel: audio passes to 3.75 kHz. Tones at the same deviation, one in and one out.
    let width = ChannelWidth::NARROW_12_5_KHZ;
    let inside = Case {
        tone_hz: 3_000.0,
        ..Case::narrow(2_048_000, width)
    };
    let outside = Case {
        tone_hz: 8_000.0,
        ..inside
    };
    let kept = level(settled(&demodulate(inside, 40)), 3_000.0);
    let cut = level(settled(&demodulate(outside, 40)), 8_000.0);
    assert!(kept > 0.5, "the in-band tone was {kept}");
    assert!(cut < 0.02, "the tone above the cut was {cut}");
}

#[test]
fn the_squelch_mutes_an_empty_channel_and_passes_a_station() {
    let case = Case::wide(2_048_000);
    // A station at amplitude 0.5 is -6 dB; a squelch at -40 dB lets it through.
    let run = |station_amplitude: f32, squelch_db: Option<f32>| {
        let mut demod = case.demodulator();
        demod.set_squelch(squelch_db.and_then(Squelch::from_db));
        let mut blocks = read_blocks(&mut open(case, 0), 40);
        for block in &mut blocks {
            for sample in block.iter_mut() {
                *sample *= station_amplitude / 0.5;
            }
        }
        add_noise(&mut blocks, 0.0005);
        let mut audio = Vec::new();
        for block in &blocks {
            demod.process(block, &mut audio);
        }
        audio
    };
    let rms =
        |audio: &[f32]| (audio.iter().map(|s| s * s).sum::<f32>() / audio.len() as f32).sqrt();

    // Off: noise alone is loud, at about the level of a full-deviation signal.
    let loud = run(0.0, None);
    assert!(
        rms(settled(&loud)) > 0.1,
        "noise alone was {}",
        rms(settled(&loud))
    );
    // On: the same empty channel is silent once the gate has closed.
    let quiet = run(0.0, Some(-40.0));
    let tail = &quiet[quiet.len() - 4_000..];
    assert!(rms(tail) < 1e-4, "squelched noise was {}", rms(tail));
    // On with a station: the tone passes at full level.
    let station = run(0.5, Some(-40.0));
    assert_tone(settled(&station), 1_000.0, 1.0);
}

#[test]
fn audio_can_come_out_at_the_rate_of_the_sound_device() {
    // 44.1 kHz and 96 kHz: the tone keeps its frequency and level.
    for output_hz in [44_100_u32, 96_000] {
        let case = Case::wide(2_048_000);
        let mut demod = Demodulator::with_output_rate(
            rate(case.rate_hz),
            case.mode,
            case.width,
            case.de_emphasis,
            0,
            output_hz,
        )
        .expect("demodulator");
        let mut audio = Vec::new();
        for block in read_blocks(&mut open(case, 0), 40) {
            demod.process(&block, &mut audio);
        }
        let settled = &audio[audio.len() / 4..];
        let (mut re, mut im) = (0.0_f64, 0.0_f64);
        for (n, sample) in settled.iter().enumerate() {
            let angle = -TAU * 1_000.0 * n as f64 / f64::from(output_hz);
            re += f64::from(*sample) * angle.cos();
            im += f64::from(*sample) * angle.sin();
        }
        let tone = 2.0 * re.hypot(im) / settled.len() as f64;
        assert!(
            (tone - 1.0).abs() < 0.03,
            "at {output_hz} Hz the tone was {tone}"
        );
        // 40 blocks of 32,768 samples at 2.048 MS/s is 0.64 s.
        let seconds = audio.len() as f64 / f64::from(output_hz);
        assert!(
            (seconds - 0.64).abs() < 0.02,
            "{seconds} s at {output_hz} Hz"
        );
    }
}

/// Every rate that can be picked, with every kind of channel: each builds and passes a block,
/// none panics in the filter design.
#[test]
fn every_selectable_rate_builds_for_every_channel() {
    use engine::tuning::{Capture, place};
    let station = Frequency::from_hz(100_000_000).expect("frequency");
    for rate_hz in [
        250_000, 1_024_000, 1_536_000, 1_920_000, 2_048_000, 2_400_000, 2_560_000, 2_880_000,
        3_200_000,
    ] {
        let rate = SampleRate::from_hz(rate_hz).expect("rate");
        for (mode, width_hz) in [
            (DemodMode::FmWide, 200_000),
            (DemodMode::FmNarrow, 3_000),
            (DemodMode::FmNarrow, 12_500),
            (DemodMode::FmNarrow, 25_000),
            (DemodMode::FmNarrow, ChannelWidth::MAX_HZ),
        ] {
            let width = ChannelWidth::from_hz(width_hz).expect("width");
            let offset = place(station, Capture::from(rate), width)
                .expect("placed")
                .offset_hz();
            for output_hz in [48_000, 44_100] {
                let case = format!("{rate_hz} Hz, {width_hz} Hz wide, to {output_hz} Hz");
                let mut demodulator = Demodulator::with_output_rate(
                    rate,
                    mode,
                    width,
                    DeEmphasis::Off,
                    offset,
                    output_hz,
                )
                .unwrap_or_else(|error| panic!("{case}: {error}"));
                let input = vec![Complex32::new(0.5, 0.0); rate_hz as usize / 10];
                let mut audio = Vec::new();
                demodulator.process(&input, &mut audio);
                assert!(
                    !audio.is_empty() && audio.iter().all(|s| s.is_finite()),
                    "{case}"
                );
            }
        }
    }
}

/// The audio of `blocks` through a squelched narrow-FM receiver, with a station that goes off
/// half way, and the reducer on or off.
fn squelched_through_an_over(reduce: bool) -> Vec<f32> {
    let case = Case {
        mode: DemodMode::FmNarrow,
        width: ChannelWidth::NARROW_12_5_KHZ,
        ..Case::wide(1_024_000)
    };
    let mut open = open(case, 0);
    let mut blocks = read_blocks(&mut open, 40);
    for block in &mut blocks[20..] {
        block.fill(Complex32::default());
    }
    add_noise(&mut blocks, 0.001);
    let mut demod = Demodulator::new(
        rate(case.rate_hz),
        case.mode,
        case.width,
        DeEmphasis::Off,
        0,
    )
    .expect("demodulator");
    demod
        .set_noise_reduction(NoiseReduction::new(reduce, 12).expect("amount"))
        .expect("noise reduction");
    demod.set_squelch(Some(Squelch::from_db(-20.0).expect("squelch")));
    let mut audio = Vec::new();
    for block in &blocks {
        demod.process(block, &mut audio);
    }
    audio
}

#[test]
fn noise_reduction_keeps_the_squelch_in_step_with_the_audio() {
    let plain = squelched_through_an_over(false);
    let reduced = squelched_through_an_over(true);
    assert_eq!(plain.len(), reduced.len());
    // The last sample that is not silence: where the gate finished closing.
    let end = |audio: &[f32]| audio.iter().rposition(|s| s.abs() > 1e-6).expect("audio");
    let late = end(&reduced) as f64 - end(&plain) as f64;
    // One frame: 1024 samples at the 51.2 kHz the channel is worked at, 960 at 48 kHz. The gate
    // moves a chunk of the channel filter's output at a time, so the measure is that coarse.
    assert!(
        (400.0..1_500.0).contains(&late),
        "the gate closed {late} samples later"
    );
}

/// Narrow FM at 1.024 MS/s: each part is seconds of carrier and the size of the 1 kHz tone on it,
/// or no carrier at all. There is a little noise throughout.
fn overs(parts: &[(f64, Option<f64>)]) -> Vec<Vec<Complex32>> {
    const RATE: f64 = 1_024_000.0;
    let mut phase = 0.0_f64;
    let mut signal = Vec::new();
    for &(seconds, over) in parts {
        for n in 0..(seconds * RATE) as usize {
            signal.push(match over {
                Some(size) => {
                    let angle = TAU * 1_000.0 * n as f64 / RATE;
                    phase += TAU * 2_500.0 * size * angle.sin() / RATE;
                    Complex32::new(phase.cos() as f32, phase.sin() as f32)
                },
                None => Complex32::default(),
            });
        }
    }
    let mut blocks: Vec<Vec<Complex32>> = signal.chunks(BLOCK_SAMPLES).map(<[_]>::to_vec).collect();
    add_noise(&mut blocks, 0.001);
    blocks
}

#[test]
fn noise_reduction_does_not_swallow_quiet_speech_after_a_silence() {
    // Carrier, then speech; two seconds of nothing; and the same again. The speech is quiet, as
    // one part of a voice is: a full-strength tone stands far above anything learned.
    let over = [(0.2, Some(0.0)), (0.4, Some(0.1))];
    let mut parts = vec![(0.3, None)];
    parts.extend(over);
    parts.push((2.0, None));
    parts.extend(over);
    let heard = |reduce| {
        let mut demod = Demodulator::new(
            rate(1_024_000),
            DemodMode::FmNarrow,
            ChannelWidth::NARROW_12_5_KHZ,
            DeEmphasis::Off,
            0,
        )
        .expect("demodulator");
        demod
            .set_noise_reduction(NoiseReduction::new(reduce, 18).expect("amount"))
            .expect("noise reduction");
        demod.set_squelch(Some(Squelch::from_db(-20.0).expect("squelch")));
        let mut audio = Vec::new();
        for block in &overs(&parts) {
            demod.process(block, &mut audio);
        }
        audio
    };
    let (plain, reduced) = (heard(false), heard(true));
    let late = 960;
    // The quiet speech of each over, clear of its ends.
    for (name, from) in [("first", 0.5), ("second", 3.1)] {
        let at = |seconds: f64| (seconds * AUDIO) as usize;
        let span = at(from + 0.02)..at(from + 0.3);
        let change = 20.0
            * (level(&reduced[span.start + late..span.end + late], 1_000.0)
                / level(&plain[span], 1_000.0))
            .log10();
        assert!(
            change.abs() < 3.0,
            "the {name} over's speech changed by {change:.1} dB"
        );
    }
}

/// Narrow FM of a 1 kHz tone on a steady carrier, the tone keyed 200 ms off and on, in noise.
fn keyed_narrow_fm(reduce: bool) -> Vec<f32> {
    const RATE: f64 = 1_024_000.0;
    let syllable = 204_800;
    let mut phase = 0.0_f64;
    let signal: Vec<Complex32> = (0..(4.0 * RATE) as usize)
        .map(|n| {
            if !(n / syllable).is_multiple_of(2) {
                phase += TAU * 1_500.0 * (TAU * 1_000.0 * n as f64 / RATE).sin() / RATE;
            }
            Complex32::new(phase.cos() as f32, phase.sin() as f32) * 0.5
        })
        .collect();
    let mut blocks: Vec<Vec<Complex32>> = signal.chunks(BLOCK_SAMPLES).map(<[_]>::to_vec).collect();
    add_noise(&mut blocks, 0.3);
    let mut demod = Demodulator::new(
        rate(1_024_000),
        DemodMode::FmNarrow,
        ChannelWidth::NARROW_12_5_KHZ,
        DeEmphasis::Off,
        0,
    )
    .expect("demodulator");
    demod
        .set_noise_reduction(NoiseReduction::new(reduce, 18).expect("amount"))
        .expect("noise reduction");
    let mut audio = Vec::new();
    for block in &blocks {
        demod.process(block, &mut audio);
    }
    audio
}

#[test]
fn noise_reduction_quietens_narrow_fm_between_syllables() {
    let (plain, reduced) = (keyed_narrow_fm(false), keyed_narrow_fm(true));
    let late = 960;
    let on = 17 * 9_600 + 3_000..18 * 9_600 - 3_000;
    let off = 18 * 9_600 + 4_000..19 * 9_600 - 1_000;
    let kept =
        level(&reduced[on.start + late..on.end + late], 1_000.0) / level(&plain[on], 1_000.0);
    let quieter =
        20.0 * (rms(&plain[off.clone()]) / rms(&reduced[off.start + late..off.end + late])).log10();
    println!("tone scaled by {kept}, gap down {quieter:.1} dB");
    assert!((0.8..1.2).contains(&kept), "the tone was scaled by {kept}");
    assert!(quieter > 9.0, "the gap went down only {quieter:.1} dB");
}

/// Narrow FM at 2.048 MS/s with a spike of ignition-like noise every few thousand samples, if
/// `spikes`, demodulated with the blanker on or off.
fn narrow_fm_with_spikes(spikes: bool, blank: bool) -> Vec<f32> {
    let case = Case::narrow(2_048_000, ChannelWidth::NARROW_12_5_KHZ);
    let mut blocks = read_blocks(&mut open(case, 0), 30);
    add_noise(&mut blocks, 0.001);
    if spikes {
        for (at, sample) in blocks.iter_mut().flatten().enumerate() {
            // Eight samples, 4 microseconds, at thirty times the carrier, every 2.5 ms.
            if at % 5_120 < 8 {
                *sample = Complex32::new(30.0, 20.0);
            }
        }
    }
    let mut demod = case.demodulator();
    demod.set_noise_blanking(NoiseBlanking::new(blank, 5).expect("number"));
    let mut audio = Vec::new();
    for block in &blocks {
        demod.process(block, &mut audio);
    }
    audio
}

/// The root mean square of the difference between two runs, after they have settled.
fn difference(a: &[f32], b: &[f32]) -> f64 {
    let (a, b) = (settled(a), settled(b));
    let sum: f64 = a.iter().zip(b).map(|(a, b)| f64::from(a - b).powi(2)).sum();
    (sum / a.len().min(b.len()) as f64).sqrt()
}

#[test]
fn the_noise_blanker_removes_ignition_clicks_from_narrow_fm_audio() {
    let spoiled = difference(
        &narrow_fm_with_spikes(true, false),
        &narrow_fm_with_spikes(false, false),
    );
    let cured = difference(
        &narrow_fm_with_spikes(true, true),
        &narrow_fm_with_spikes(false, true),
    );
    assert!(spoiled > 0.05, "the clicks did little harm: {spoiled}");
    assert!(
        cured < spoiled / 4.0,
        "clicks left {cured} of {spoiled} in the audio"
    );
}

#[test]
fn the_noise_blanker_leaves_a_clean_station_as_it_is() {
    let off = narrow_fm_with_spikes(false, false);
    let on = narrow_fm_with_spikes(false, true);
    // It is a few microseconds late, which moves the tone a little; the tone is the same size.
    let size = |audio: &[f32]| level(settled(audio), 1_000.0);
    assert!((size(&on) - size(&off)).abs() < 0.01 * size(&off));
}
