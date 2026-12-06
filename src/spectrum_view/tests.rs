use super::*;

#[test]
fn a_single_strong_bin_shows_in_its_column_and_the_floor_is_blank_or_low() {
    let mut bins = vec![-80.0_f32; 1_024];
    // A narrow station in the third quarter.
    bins[700] = -20.0;
    let drawn: Vec<char> = draw(&bins, 64).chars().collect();
    assert_eq!(drawn.len(), 64);
    assert_eq!(drawn[700 * 64 / 1_024], '█');
    let others = drawn.iter().filter(|c| **c == '█').count();
    assert_eq!(others, 1);
    assert!(drawn[0] == ' ' || drawn[0] == '▁');
}

#[test]
fn odd_sizes_do_not_fail() {
    assert_eq!(draw(&[], 10), "");
    assert_eq!(draw(&[-10.0], 0), "");
    assert_eq!(draw(&[-10.0, -20.0, -30.0], 10).chars().count(), 10);
}

#[test]
fn the_marker_is_where_the_station_is() {
    // An eighth of the span above the middle is five eighths along.
    let text = axis(99_844_000, 2_048_000, 256_000, 64);
    let first = text.lines().next().expect("marker line");
    assert_eq!(first.find('^'), Some(40));
    assert!(text.contains("98.820 MHz"), "{text}");
    assert!(text.contains("100.868 MHz"), "{text}");
}
