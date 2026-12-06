use super::*;

const RATE: f64 = 48_000.0;

fn sine(hz: f64, len: usize) -> Vec<f32> {
    (0..len)
        .map(|n| (0.25 * (TAU * hz * n as f64 / RATE).sin()) as f32)
        .collect()
}

/// The gain at `hz`, in dB, with the control at `db`.
fn gain_db(db: f32, hz: f64) -> f64 {
    let mut tone = ToneFilter::new(RATE, 2_500.0);
    tone.set(true, db);
    let mut audio = sine(hz, 48_000);
    tone.process(&mut audio);
    let power = |samples: &[f32]| samples.iter().map(|s| f64::from(*s).powi(2)).sum::<f64>();
    10.0 * (power(&audio[24_000..]) / power(&sine(hz, 48_000)[24_000..])).log10()
}

#[test]
fn it_raises_or_lowers_the_high_notes_and_leaves_the_low_ones() {
    // Worked out from the cookbook formulae for +12 dB at 2.5 kHz.
    let expected = [
        (300.0, 0.22),
        (1_000.0, 1.95),
        (2_500.0, 6.00),
        (5_000.0, 9.37),
        (9_000.0, 11.12),
        (15_000.0, 11.81),
    ];
    for (hz, db) in expected {
        assert!((gain_db(12.0, hz) - db).abs() < 0.1, "{hz} up");
        assert!((gain_db(-12.0, hz) + db).abs() < 0.1, "{hz} down");
        assert!(gain_db(0.0, hz).abs() < 0.001, "{hz} level");
    }
}

fn bits(audio: &[f32]) -> Vec<u32> {
    audio.iter().map(|s| s.to_bits()).collect()
}

#[test]
fn off_it_does_not_touch_a_single_bit() {
    let input = sine(3_000.0, 4_800);
    let mut tone = ToneFilter::new(RATE, 2_500.0);
    tone.set(false, 12.0);
    let mut audio = input.clone();
    tone.process(&mut audio);
    assert_eq!(bits(&audio), bits(&input));

    // And again after having been on, once the fade is over.
    tone.set(true, 12.0);
    tone.process(&mut audio);
    tone.set(false, 12.0);
    tone.process(&mut sine(3_000.0, 960));
    let mut audio = input.clone();
    tone.process(&mut audio);
    assert_eq!(bits(&audio), bits(&input));
}

#[test]
fn switching_and_turning_do_not_click() {
    let mut tone = ToneFilter::new(RATE, 2_500.0);
    let mut audio = sine(1_000.0, 48_000);
    let changes = [(true, 12.0), (true, -12.0), (false, -12.0), (true, 6.0)];
    for (part, piece) in audio.chunks_mut(12_000).enumerate() {
        let (on, db) = changes[part];
        tone.set(on, db);
        tone.process(piece);
    }
    // A 1 kHz tone of this size, boosted at most 12 dB, moves this far between samples.
    let most = 0.25 * 10.0_f32.powf(1.95 / 20.0) * (TAU * 1_000.0 / RATE) as f32;
    // Where the biggest step is, leaving out the very start: a tone that begins out of
    // silence is itself a corner.
    let biggest = audio[480..]
        .windows(2)
        .map(|pair| (pair[1] - pair[0]).abs())
        .fold(0.0, f32::max);
    assert!(biggest < most * 1.2, "{biggest} against {most}");
}

#[test]
fn the_size_of_the_pieces_makes_no_difference() {
    let run = |piece: usize| {
        let mut tone = ToneFilter::new(RATE, 2_500.0);
        tone.set(true, 9.0);
        let mut audio = sine(4_000.0, 3_200);
        for chunk in audio.chunks_mut(piece) {
            tone.process(chunk);
        }
        audio
    };
    assert_eq!(bits(&run(3_200)), bits(&run(64)));
    assert_eq!(bits(&run(3_200)), bits(&run(7)));
}
