use super::*;
use crate::spectrum::BACKGROUND;

fn texts(lines: &[Line]) -> Vec<&str> {
    lines.iter().map(|line| line.text.as_str()).collect()
}

#[test]
fn the_step_is_one_two_or_five_times_a_power_of_ten_with_room_for_labels() {
    // 2.048 MHz over 1000 pixels: at most sixteen lines, so at least 128 kHz apart.
    assert_eq!(frequency_step(2_048_000, 1_000), 200_000);
    // Narrower on screen, wider apart.
    assert_eq!(frequency_step(2_048_000, 400), 500_000);
    assert_eq!(frequency_step(250_000, 1_000), 20_000);
    assert_eq!(frequency_step(3_200_000, 1_000), 200_000);
    // A tiny picture still gets a step, and a huge span a round one.
    assert_eq!(frequency_step(2_048_000, 0), 2_000_000);
    assert_eq!(frequency_step(u32::MAX, 1), 5_000_000_000);
}

#[test]
fn labels_have_as_many_decimals_as_the_step_needs() {
    assert_eq!(format_mhz(477_000_000, 1_000_000), "477");
    assert_eq!(format_mhz(477_200_000, 200_000), "477.2");
    assert_eq!(format_mhz(477_250_000, 50_000), "477.25");
    assert_eq!(format_mhz(477_002_000, 2_000), "477.002");
    assert_eq!(format_mhz(98_100_000, 500_000), "98.1");
}

#[test]
fn frequency_lines_fall_on_round_frequencies_inside_the_band() {
    // 475.976 to 478.024 MHz over 1000 pixels.
    let lines = frequency_lines(477_000_000, 2_048_000, 1_000);
    assert_eq!(
        texts(&lines),
        [
            "476.0", "476.2", "476.4", "476.6", "476.8", "477.0", "477.2", "477.4", "477.6",
            "477.8", "478.0"
        ]
    );
    // 24 kHz in from the left of 2.048 MHz.
    assert_eq!(lines[0].pixel, 11);
    assert!((lines[0].pos - 24.0 / 2_048.0).abs() < 1e-6);
    // The middle is the middle.
    assert_eq!(lines[5].pixel, 500);
    assert!(lines.iter().all(|line| line.pixel < 1_000));
}

#[test]
fn the_ends_of_the_band_are_not_marked_even_when_they_are_round() {
    // The band starts exactly on 476.000 MHz.
    let lines = frequency_lines(477_024_000, 2_048_000, 1_000);
    assert_eq!(lines[0].text, "476.2");
    assert!(lines.iter().all(|line| line.pos > 0.0 && line.pos < 1.0));
    assert_eq!(frequency_lines(477_000_000, 0, 1_000), []);
    assert_eq!(frequency_lines(477_000_000, 2_048_000, 0), []);
}

#[test]
fn level_lines_are_every_ten_decibels_highest_first() {
    // From -85 up 60 dB, over 161 rows.
    let lines = level_lines(-85.0, 60.0, 161);
    assert_eq!(
        texts(&lines),
        ["-30 dB", "-40 dB", "-50 dB", "-60 dB", "-70 dB", "-80 dB"]
    );
    // -30 dB is 55 of 60 dB up.
    assert_eq!(lines[0].pixel, 13);
    assert_eq!(lines[5].pixel, 147);
    assert!(lines.windows(2).all(|pair| pair[0].pixel < pair[1].pixel));
    assert!(lines.iter().all(|line| line.pos > 0.0 && line.pos < 1.0));
}

#[test]
fn level_lines_include_zero_and_negative_multiples_correctly() {
    let lines = level_lines(-35.0, 50.0, 200);
    assert_eq!(
        texts(&lines),
        ["10 dB", "0 dB", "-10 dB", "-20 dB", "-30 dB"]
    );
    // A line exactly on an edge of the scale is not drawn.
    assert_eq!(
        texts(&level_lines(-40.0, 40.0, 200)),
        ["-10 dB", "-20 dB", "-30 dB"]
    );
}

#[test]
fn level_lines_spread_out_when_the_plot_is_short() {
    // Ten decibels would be under 14 pixels here.
    assert_eq!(texts(&level_lines(-85.0, 60.0, 40)), ["-50 dB"]);
    assert_eq!(level_lines(-85.0, 60.0, 0), []);
    assert_eq!(level_lines(-85.0, 0.0, 100), []);
}

#[test]
fn drawing_lightens_the_lines_once_and_leaves_the_trace_alone() {
    let (width, height) = (20, 10);
    let mut pixels = vec![BACKGROUND; width * height];
    pixels[3 * width + 12] = LINE;
    let grid = Grid {
        columns: vec![Line {
            pixel: 5,
            pos: 0.25,
            text: String::new(),
        }],
        rows: vec![Line {
            pixel: 3,
            pos: 0.35,
            text: String::new(),
        }],
    };
    grid.draw(&mut pixels, width);

    let mut lighter = BACKGROUND;
    lighten(&mut lighter);
    assert_ne!(lighter, BACKGROUND);
    assert_eq!(pixels[3 * width], lighter);
    assert_eq!(pixels[7 * width + 5], lighter);
    // Where they cross it is lightened once, not twice.
    assert_eq!(pixels[3 * width + 5], lighter);
    // The trace is as it was, and so is everything else.
    assert_eq!(pixels[3 * width + 12], LINE);
    assert_eq!(pixels[0], BACKGROUND);
    assert_eq!(pixels[9 * width + 19], BACKGROUND);
}

#[test]
fn drawing_stays_inside_the_picture() {
    let mut pixels = vec![BACKGROUND; 4 * 4];
    let outside = |pixel| Line {
        pixel,
        pos: 0.0,
        text: String::new(),
    };
    Grid {
        columns: vec![outside(4), outside(99)],
        rows: vec![outside(4), outside(99)],
    }
    .draw(&mut pixels, 4);
    assert!(pixels.iter().all(|pixel| *pixel == BACKGROUND));
    Grid::default().draw(&mut [], 0);
}
