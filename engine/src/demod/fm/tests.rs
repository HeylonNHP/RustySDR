use super::*;

#[test]
fn everything_a_station_could_send_is_left_exactly_as_it_was() {
    let mut suppressor = ClickSuppressor::new();
    // Full swing and a little over, as a modulated multiplex can be.
    let original: Vec<f32> = (0..2_000)
        .map(|n| 1.4 * (n as f32 * 0.37).sin() + 0.2 * (n as f32 * 1.9).cos())
        .map(|x| x.clamp(-1.65, 1.65))
        .collect();
    let mut patched = original.clone();
    suppressor.process(&mut patched);
    assert!(
        original
            .iter()
            .zip(&patched)
            .all(|(a, b)| a.to_bits() == b.to_bits())
    );
}

#[test]
fn a_click_is_replaced_by_the_last_good_sample_and_the_signal_goes_on() {
    let mut suppressor = ClickSuppressor::new();
    let mut signal = vec![0.1, 0.2, 0.3, 0.4, 6.8, -5.0, 0.5, 0.6, 0.7, 0.8, 0.9];
    suppressor.process(&mut signal);
    // The click, and then the two samples after the last of its two bad ones, are held.
    assert_eq!(
        signal,
        [0.1, 0.2, 0.3, 0.4, 0.4, 0.4, 0.4, 0.4, 0.7, 0.8, 0.9]
    );
}

#[test]
fn the_pieces_it_is_fed_in_make_no_difference() {
    let signal: Vec<f32> = (0..500)
        .map(|n| {
            if n % 97 == 0 {
                7.0
            } else {
                (n as f32 * 0.1).sin()
            }
        })
        .collect();
    let mut whole = signal.clone();
    ClickSuppressor::new().process(&mut whole);
    let mut pieces = signal;
    let mut suppressor = ClickSuppressor::new();
    for piece in pieces.chunks_mut(7) {
        suppressor.process(piece);
    }
    assert_eq!(whole, pieces);
}
