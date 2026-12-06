use super::*;

/// One channel sample to one audio sample, so places are easy to reason about.
const RATE: u32 = 8_000;
const HOLD: f64 = 0.25;
const WINDOW: f64 = 0.004;
const MARGIN: f64 = 0.003;

fn samples(seconds: f64) -> usize {
    (seconds * f64::from(RATE)).round() as usize
}

/// Run the gate over a signal that is present where `present` says, with the audio all ones, in
/// pieces of `piece` samples. What comes out is what the gate let through.
fn run(present: &[(f64, f64)], seconds: f64, piece: usize) -> Vec<f32> {
    let mut gate = ZeroTailGate::new(f64::from(RATE), RATE, HOLD, WINDOW, MARGIN);
    gate.set(Squelch::from_db(-20.0));
    let channel: Vec<Complex32> = (0..samples(seconds))
        .map(|n| {
            let on = present
                .iter()
                .any(|&(from, to)| n >= samples(from) && n < samples(to));
            Complex32::new(if on { 1.0 } else { 0.001 }, 0.0)
        })
        .collect();
    let mut out = Vec::new();
    for block in channel.chunks(piece) {
        let mut audio = vec![1.0_f32; block.len()];
        gate.process(block, &mut audio);
        out.extend_from_slice(&audio);
    }
    out
}

/// The stretches that are not silent, in seconds of the input's own time.
fn heard(out: &[f32]) -> Vec<(f64, f64)> {
    let delay = delay_seconds();
    let at = |n: usize| n as f64 / f64::from(RATE) - delay;
    let mut found = Vec::new();
    let mut from = None;
    for (n, &sample) in out.iter().chain([&0.0]).enumerate() {
        match (sample != 0.0, from) {
            (true, None) => from = Some(n),
            (false, Some(start)) => {
                found.push((at(start), at(n)));
                from = None;
            },
            _ => {},
        }
    }
    found
}

fn delay_seconds() -> f64 {
    ZeroTailGate::new(f64::from(RATE), RATE, HOLD, WINDOW, MARGIN).delay as f64 / f64::from(RATE)
}

/// How long the start of a transmission is left silent.
const ONSET: f64 = 0.020;

fn close_to(a: f64, b: f64) -> bool {
    (a - b).abs() < 0.0005
}

#[test]
fn the_audio_is_late_by_the_hold_and_a_little() {
    assert!(delay_seconds() > HOLD && delay_seconds() < HOLD + 0.02);
}

#[test]
fn it_is_cut_just_before_the_signal_was_lost_and_starts_after_the_onset_click() {
    let found = heard(&run(&[(0.5, 1.0)], 2.0, 128));
    assert_eq!(found.len(), 1, "{found:?}");
    let (from, to) = found[0];
    assert!(close_to(from, 0.5 + ONSET), "{from}");
    // The window it was last in and the margin.
    assert!(close_to(to, 1.0 - WINDOW - MARGIN), "{to}");
}

#[test]
fn a_dropout_shorter_than_the_hold_is_played_through() {
    let found = heard(&run(&[(0.5, 1.0), (1.2, 1.5)], 2.5, 128));
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(
        close_to(found[0].0, 0.5 + ONSET) && close_to(found[0].1, 1.493),
        "{found:?}"
    );
    // Right up to the hold time itself.
    let found = heard(&run(&[(0.5, 1.0), (1.248, 1.5)], 2.5, 128));
    assert_eq!(found.len(), 1, "{found:?}");
}

#[test]
fn a_longer_dropout_closes_where_the_signal_was_lost() {
    let found = heard(&run(&[(0.5, 1.0), (1.3, 1.5)], 2.5, 128));
    assert_eq!(found.len(), 2, "{found:?}");
    assert!(close_to(found[0].1, 0.993), "{found:?}");
    assert!(close_to(found[1].0, 1.3 + ONSET), "{found:?}");
}

#[test]
fn a_burst_shorter_than_the_margin_alone_is_silent_but_one_in_a_dropout_holds_it_open() {
    assert_eq!(heard(&run(&[(0.5, 0.504)], 1.5, 128)), []);
    // Answer DG: anything above the threshold counts as the signal coming back.
    let found = heard(&run(&[(0.5, 1.0), (1.2, 1.204), (1.4, 1.6)], 2.5, 128));
    assert_eq!(found.len(), 1, "{found:?}");
}

#[test]
fn the_size_of_the_pieces_makes_no_difference() {
    let present = [(0.2, 0.6), (0.7, 0.9), (1.5, 1.8)];
    let whole = run(&present, 2.5, samples(2.5));
    for piece in [1, 17, 128, 4_000] {
        assert_eq!(heard(&run(&present, 2.5, piece)), heard(&whole), "{piece}");
    }
}

#[test]
fn off_passes_the_audio_at_once_and_on_again_starts_closed() {
    let mut gate = ZeroTailGate::new(f64::from(RATE), RATE, HOLD, WINDOW, MARGIN);
    let strong = vec![Complex32::new(1.0, 0.0); samples(1.0)];
    let mut audio = vec![0.5; strong.len()];
    gate.process(&strong, &mut audio);
    assert!(audio.iter().all(|&s| s.to_bits() == 0.5_f32.to_bits()));

    gate.set(Squelch::from_db(-20.0));
    gate.process(&strong, &mut audio);
    assert!(audio[..gate.delay].iter().all(|&s| s.abs() <= 0.0));
    assert!(gate.is_open());

    // Flushed, nothing from before comes out.
    gate.flush();
    let weak = vec![Complex32::new(0.001, 0.0); samples(1.0)];
    audio.fill(0.5);
    gate.process(&weak, &mut audio);
    assert!(audio.iter().all(|&s| s.abs() <= 0.0));
    assert!(!gate.is_open());
}

#[test]
fn the_first_milliseconds_of_a_transmission_are_silent_and_it_then_fades_in() {
    let out = run(&[(0.5, 1.0)], 2.0, 128);
    let at = |seconds: f64| out[((seconds + delay_seconds()) * f64::from(RATE)) as usize].abs();
    assert_eq!(at(0.505), 0.0);
    assert_eq!(at(0.519), 0.0);
    // Fading in over 8 ms, and then passing it all.
    assert!(at(0.524) > 0.2 && at(0.524) < 0.9, "{}", at(0.524));
    assert!(at(0.535) > 0.99);
}
