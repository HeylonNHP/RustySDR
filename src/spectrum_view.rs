//! A rough spectrum drawn as one line of block characters, for `--listen --spectrum`. A stand-in
//! until the interface exists.
// Without sound output there is no --listen to draw it.
#![cfg_attr(not(feature = "audio_output"), allow(dead_code))]

/// Characters from nothing to full.
const LEVELS: [char; 9] = [' ', '▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];
/// The range drawn, in dB, from a little under the noise floor.
const RANGE_DB: f32 = 50.0;
/// How far under the noise floor the bottom of the range sits.
const BELOW_FLOOR_DB: f32 = 3.0;

/// Draw `bins_db` as `columns` characters. Each column takes the strongest of its bins, so a
/// narrow station is not averaged away, and the scale starts at the typical column, which is
/// the noise floor.
pub(crate) fn draw(bins_db: &[f32], columns: usize) -> String {
    if bins_db.is_empty() || columns == 0 {
        return String::new();
    }
    let peaks: Vec<f32> = (0..columns)
        .map(|column| {
            let start = column * bins_db.len() / columns;
            let end = ((column + 1) * bins_db.len() / columns).max(start + 1);
            bins_db[start..end.min(bins_db.len())]
                .iter()
                .copied()
                .fold(f32::NEG_INFINITY, f32::max)
        })
        .collect();
    let mut sorted = peaks.clone();
    sorted.sort_by(f32::total_cmp);
    let bottom = sorted[sorted.len() / 2] - BELOW_FLOOR_DB;
    peaks
        .iter()
        .map(|db| {
            let height = ((db - bottom) / RANGE_DB).clamp(0.0, 1.0);
            LEVELS[(height * (LEVELS.len() - 1) as f32).round() as usize]
        })
        .collect()
}

/// A line with `^` under the column of a frequency `offset_hz` from the middle of a spectrum
/// `span_hz` wide, with the frequencies at the ends.
pub(crate) fn axis(center_hz: u64, span_hz: u32, offset_hz: i64, columns: usize) -> String {
    let mhz = |hz: f64| hz / 1e6;
    let half = f64::from(span_hz) / 2.0;
    let fraction = 0.5 + offset_hz as f64 / f64::from(span_hz);
    let marker = ((fraction * columns as f64) as usize).min(columns.saturating_sub(1));
    let mut line = vec![' '; columns];
    if let Some(slot) = line.get_mut(marker) {
        *slot = '^';
    }
    format!(
        "{}\n{:.3} MHz{:>width$.3} MHz",
        line.into_iter().collect::<String>(),
        mhz(center_hz as f64 - half),
        mhz(center_hz as f64 + half),
        width = columns.saturating_sub(12),
    )
}

#[cfg(test)]
mod tests {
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
}
