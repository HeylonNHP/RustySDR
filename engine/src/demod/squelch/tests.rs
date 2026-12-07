use super::*;

const RATE: u32 = 48_000;

fn is_one(sample: f32) -> bool {
    (sample - 1.0).abs() < 1e-6
}

fn level(db: f32) -> Vec<Complex32> {
    vec![Complex32::new(10.0_f32.powf(db / 20.0), 0.0); 1_000]
}

fn gate(threshold_db: f32) -> SquelchGate {
    let mut gate = SquelchGate::new(RATE);
    gate.set(Squelch::from_db(threshold_db));
    gate
}

/// One block of constant audio through the gate.
fn run(gate: &mut SquelchGate, channel_db: f32, samples: usize) -> Vec<f32> {
    let mut audio = vec![1.0_f32; samples];
    gate.process(&level(channel_db), &mut audio);
    audio
}

#[test]
fn off_passes_everything() {
    let mut gate = SquelchGate::new(RATE);
    assert!(run(&mut gate, -100.0, 480).iter().all(|s| is_one(*s)));
}

#[test]
fn a_signal_above_the_threshold_passes_and_one_below_is_muted() {
    let mut gate = gate(-50.0);
    assert!(run(&mut gate, -40.0, 4_800).iter().all(|s| is_one(*s)));
    // Below for longer than the hold time: closes, and settles to silence.
    let muted = run(&mut gate, -70.0, 9_600);
    assert!(!gate.is_open());
    assert!(muted[9_000..].iter().all(|s| s.abs() < 1e-6));
}

#[test]
fn it_starts_open_so_the_first_audio_is_not_lost_then_closes_on_an_empty_channel() {
    let mut gate = gate(-50.0);
    assert!(gate.is_open());
    run(&mut gate, -80.0, 9_600);
    assert!(!gate.is_open());
}

#[test]
fn a_short_dip_is_ridden_out_by_the_hold_time() {
    let mut gate = gate(-50.0);
    // 10 ms below, shorter than the 50 ms hold.
    let audio = run(&mut gate, -70.0, 480);
    assert!(gate.is_open());
    assert!(audio.iter().all(|s| is_one(*s)));
}

#[test]
fn a_level_within_the_hysteresis_band_does_not_close_it() {
    let mut gate = gate(-50.0);
    // 1 dB under the threshold, for a long time.
    run(&mut gate, -51.0, 48_000);
    assert!(gate.is_open());
}

#[test]
fn opening_and_closing_fade_over_a_few_milliseconds_not_a_step() {
    let mut gate = gate(-50.0);
    run(&mut gate, -80.0, 9_600);
    let audio = run(&mut gate, -30.0, 1_440);
    assert!(gate.is_open());
    assert!(audio[0] < 0.1, "starts near silence: {}", audio[0]);
    // Silent for the first 20 ms, which hold the click of the carrier arriving, then 5 ms in.
    assert!(audio[..960].iter().all(|s| *s == 0.0));
    assert!(
        audio[960 + 241] > 0.99,
        "fully open 5 ms later: {}",
        audio[1_201]
    );
    // Smooth: no step larger than the fade slope.
    let biggest = audio
        .windows(2)
        .map(|w| w[1] - w[0])
        .fold(0.0_f32, f32::max);
    assert!(biggest < 0.01, "step of {biggest}");
}

#[test]
fn turning_it_off_reopens_at_once() {
    let mut gate = gate(-50.0);
    run(&mut gate, -80.0, 9_600);
    assert!(!gate.is_open());
    gate.set(None);
    assert!(gate.is_open());
}

#[test]
fn the_level_is_measured_with_the_squelch_off_and_kept_over_an_empty_block() {
    let mut gate = SquelchGate::new(RATE);
    assert_eq!(gate.level_db(), None);
    run(&mut gate, -33.0, 480);
    let seen = gate.level_db().expect("a level");
    assert!((seen + 33.0).abs() < 0.01, "{seen}");
    gate.process(&[], &mut []);
    assert_eq!(gate.level_db(), Some(seen));
}

#[test]
fn dips_below_the_closing_level_do_not_add_up_across_readings_near_the_threshold() {
    let mut gate = gate(-50.0);
    run(&mut gate, -40.0, 480);
    // Three short dips (1,200 samples each, 3,600 in all, over the 2,400 hold), with a reading
    // just under the threshold between them: the time below never reaches the hold in one go.
    for _ in 0..3 {
        run(&mut gate, -70.0, 1_200);
        run(&mut gate, -51.0, 480);
    }
    assert!(gate.is_open());
}
