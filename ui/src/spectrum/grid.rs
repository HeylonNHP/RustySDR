//! The spectrum's grid: a line every 10 dB, and lines at round frequencies for the width of the
//! band. Plain Rust, so it is tested without a window. The lines are drawn into the plot's own
//! picture (behind the trace), and the same lines give the labels the window writes beside them.

use slint::Rgb8Pixel;

use super::LINE;

/// The least gap, in pixels, between two lines of frequency: room for a label and some space.
const MIN_COLUMN_GAP_PX: usize = 60;
/// The least gap, in pixels, between two lines of level, before the lines are thinned out.
const MIN_ROW_GAP_PX: f32 = 14.0;
/// Decibels between lines, from the closest to the widest spacing used on a short plot.
const DB_STEPS: [i32; 4] = [10, 20, 50, 100];
/// How far a grid pixel is moved towards white, out of 256.
const GRID_SHARE: u16 = 40;

/// One line of the grid and the label that goes with it.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Line {
    /// The pixel column or row it is drawn in.
    pub pixel: usize,
    /// How far across (columns) or down (rows) the plot it is, from 0 to 1.
    pub pos: f32,
    pub text: String,
}

/// The grid for a picture of a given size.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Grid {
    /// Lines of frequency, left to right.
    pub columns: Vec<Line>,
    /// Lines of level, top to bottom.
    pub rows: Vec<Line>,
}

impl Grid {
    /// Lighten the grid's pixels, leaving the trace's own line as it is, so the trace is read
    /// first and the grid shows through the fill under it.
    pub(super) fn draw(&self, pixels: &mut [Rgb8Pixel], width: usize) {
        let height = pixels.len() / width.max(1);
        for row in &self.rows {
            if row.pixel < height {
                pixels[row.pixel * width..(row.pixel + 1) * width]
                    .iter_mut()
                    .for_each(lighten);
            }
        }
        for column in &self.columns {
            if column.pixel >= width {
                continue;
            }
            for y in (0..height).filter(|y| self.rows.iter().all(|row| row.pixel != *y)) {
                lighten(&mut pixels[y * width + column.pixel]);
            }
        }
    }
}

fn lighten(pixel: &mut Rgb8Pixel) {
    if *pixel == LINE {
        return;
    }
    let up = |c: u8| c + ((255 - u16::from(c)) * GRID_SHARE / 256) as u8;
    *pixel = Rgb8Pixel::new(up(pixel.r), up(pixel.g), up(pixel.b));
}

/// The distance between lines of frequency, in hertz: 1, 2 or 5 times a power of ten, the
/// smallest that leaves room for a label between lines across `width` pixels.
pub(super) fn frequency_step(span_hz: u32, width: usize) -> u64 {
    let lines = (width / MIN_COLUMN_GAP_PX).max(2) as f64;
    let least = f64::from(span_hz) / lines;
    let mut decade = 1_u64;
    while decade <= 10_000_000_000 {
        for part in [1, 2, 5] {
            if (decade * part) as f64 >= least {
                return decade * part;
            }
        }
        decade *= 10;
    }
    decade
}

/// A frequency in megahertz, with as many decimals as the step between lines needs.
pub(super) fn format_mhz(hz: u64, step: u64) -> String {
    let (mut decimals, mut scaled) = (0_usize, step);
    while scaled % 1_000_000 != 0 && decimals < 6 {
        scaled *= 10;
        decimals += 1;
    }
    format!("{:.decimals$}", hz as f64 / 1e6)
}

/// Lines at round frequencies inside the band, across `width` pixels. Each picture column
/// takes the share of the band that starts at its left edge, as the trace does.
pub(super) fn frequency_lines(center_hz: u64, span_hz: u32, width: usize) -> Vec<Line> {
    if width == 0 || span_hz == 0 {
        return Vec::new();
    }
    let step = frequency_step(span_hz, width);
    let span = u64::from(span_hz);
    let low = center_hz.saturating_sub(span / 2);
    let high = low + span;
    let mut lines = Vec::new();
    // The ends of the band are not marked: the first line is the first round frequency inside.
    let mut hz = (low / step + 1) * step;
    while hz < high {
        let pos = (hz - low) as f64 / span as f64;
        lines.push(Line {
            pixel: ((pos * width as f64) as usize).min(width - 1),
            pos: pos as f32,
            text: format_mhz(hz, step),
        });
        hz += step;
    }
    lines
}

/// Lines every 10 dB (more widely spaced on a short plot) between the bottom of the scale and
/// its top, in the rows the trace would put that level in.
pub(super) fn level_lines(floor: f32, range: f32, height: usize) -> Vec<Line> {
    if height == 0 || range <= 0.0 {
        return Vec::new();
    }
    let top = floor + range;
    let per_db = (height - 1) as f32 / range;
    let step = DB_STEPS
        .into_iter()
        .find(|step| *step as f32 * per_db >= MIN_ROW_GAP_PX)
        .unwrap_or(DB_STEPS[DB_STEPS.len() - 1]);
    let mut db = (floor / step as f32).floor() as i32 * step + step;
    let mut lines = Vec::new();
    while (db as f32) < top {
        let row = ((1.0 - (db as f32 - floor) / range) * (height - 1) as f32).round() as usize;
        lines.push(Line {
            pixel: row,
            pos: (row as f32 + 0.5) / height as f32,
            text: format!("{db} dB"),
        });
        db += step;
    }
    // Highest level first, which is the top row.
    lines.reverse();
    lines
}

#[cfg(test)]
mod tests;
