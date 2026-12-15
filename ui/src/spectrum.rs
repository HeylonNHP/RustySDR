//! The spectrum plot and the waterfall, drawn into pixel buffers. Plain Rust, so it is tested
//! without a window.

use std::collections::VecDeque;

use messages::{FrameRate, Frequency, SampleRate, SpectrumFrame};
use slint::{Rgb8Pixel, SharedPixelBuffer};

use crate::canvas::{Canvas, Look};

mod grid;

pub(crate) use grid::{Grid, Line};

/// The largest picture drawn, in pixels each way; far beyond any screen it is made for.
pub(crate) const MAX_PIXELS: usize = 4_096;
/// Waterfall rows kept at least, when the config asks for a continuous one.
const CONTINUOUS_ROWS: u32 = 256;

/// The automatic range starts this far under the noise floor and is this tall.
const BELOW_FLOOR_DB: f32 = 5.0;
const AUTO_RANGE_DB: f32 = 60.0;
/// The limits of the automatic scale's height.
pub(crate) const AUTO_HEIGHT_DB: (f32, f32) = (10.0, 120.0);
/// How much of the way the automatic floor moves to a new frame's, so it does not flicker.
const FLOOR_FOLLOWS: f32 = 0.05;
/// When only new rows are coloured, how far the floor must have moved before the scale does
/// (answer CR). Any movement colours the whole waterfall again.
const FLOOR_STEP_DB: f32 = 1.0;
/// The floor used before there has been a frame.
const FIRST_FLOOR_DB: f32 = -90.0;

/// The limits of the two sliders.
pub(crate) const FLOOR_DB: (f32, f32) = (-140.0, 0.0);
pub(crate) const RANGE_DB: (f32, f32) = (10.0, 120.0);

const BACKGROUND: Rgb8Pixel = Rgb8Pixel::new(8, 10, 24);
const FILL: Rgb8Pixel = Rgb8Pixel::new(30, 70, 120);
const LINE: Rgb8Pixel = Rgb8Pixel::new(140, 205, 255);

/// A colour map: its name and the colours it passes through, evenly spaced from quiet to strong.
type ColorMap = (&'static str, &'static [(u8, u8, u8)]);

const COLOR_MAPS: [ColorMap; 10] = [
    (
        "Blue to yellow",
        &[
            (8, 10, 40),
            (20, 40, 130),
            (20, 120, 170),
            (110, 200, 120),
            (250, 230, 50),
        ],
    ),
    (
        "Heat",
        &[
            (0, 0, 0),
            (130, 0, 0),
            (240, 90, 0),
            (255, 220, 0),
            (255, 255, 255),
        ],
    ),
    ("Grey", &[(0, 0, 0), (255, 255, 255)]),
    (
        "Green",
        &[(0, 0, 0), (0, 110, 40), (60, 230, 90), (220, 255, 220)],
    ),
    // Like a traffic light: weak is red, medium amber, strong green.
    (
        "Red, amber, green",
        &[
            (70, 0, 0),
            (220, 30, 20),
            (255, 170, 0),
            (140, 190, 20),
            (40, 200, 60),
        ],
    ),
    // The lightness rises evenly with the signal, so a weak signal cannot be
    // mistaken for a strong one. Safe for colour-blind eyes and for printing
    // in grey.
    (
        "Viridis",
        &[
            (68, 1, 84),
            (59, 82, 139),
            (33, 145, 140),
            (92, 200, 99),
            (253, 231, 37),
        ],
    ),
    // The bright rainbow the newer SDR programs use.
    (
        "Turbo",
        &[
            (48, 18, 59),
            (70, 107, 227),
            (40, 188, 235),
            (164, 252, 60),
            (245, 105, 24),
            (122, 4, 3),
        ],
    ),
    // An amber phosphor tube: one hue, and gentle on the eyes at night.
    (
        "Amber",
        &[
            (13, 7, 0),
            (74, 47, 8),
            (141, 91, 16),
            (205, 136, 23),
            (255, 174, 30),
            (255, 208, 82),
        ],
    ),
    // Aviation red: light near 700 nm leaves night vision alone.
    (
        "Night red",
        &[
            (26, 0, 0),
            (74, 8, 0),
            (140, 16, 0),
            (200, 30, 0),
            (255, 58, 26),
            (255, 144, 96),
            (255, 192, 160),
        ],
    ),
    // Hot metal cooling: the ramp runs from hot to cold, so the strongest
    // signal is the coolest colour. The waterfall reads like an ember fading
    // rather than a fire growing.
    (
        "Molten",
        &[
            (189, 0, 0),
            (231, 0, 0),
            (255, 32, 0),
            (255, 130, 16),
            (255, 243, 0),
            (255, 255, 189),
            (123, 186, 255),
            (16, 93, 222),
            (0, 0, 132),
        ],
    ),
];

/// How the interface's pictures are set up, from the config.
#[derive(Debug, Clone, PartialEq)]
pub struct DisplayOptions {
    /// Frames the plot is smoothed over; 0 or 1 is none.
    pub averaging: u32,
    /// Waterfall rows kept at least, even if the window shows fewer; 0 is continuous. A window
    /// that shows more keeps more.
    pub history_rows: u32,
    /// The colour map's name; an unknown one gives the first.
    pub color_map: String,
    /// Whether the dB scale follows the noise; if not, it is `floor_db` and `range_db`.
    pub automatic_range: bool,
    pub floor_db: f32,
    pub range_db: f32,
    /// How tall the automatic scale is.
    pub auto_range_db: f32,
    pub show_waterfall: bool,
    /// Colour only the new waterfall rows, not the whole picture at each update.
    pub new_rows_only: bool,
    /// How often frames are made.
    pub frame_rate: FrameRate,
}

#[cfg(test)]
impl Default for DisplayOptions {
    fn default() -> Self {
        Self {
            averaging: 5,
            history_rows: 200,
            color_map: "default".to_owned(),
            automatic_range: true,
            floor_db: -90.0,
            range_db: 60.0,
            auto_range_db: 60.0,
            show_waterfall: true,
            new_rows_only: false,
            frame_rate: FrameRate::new(30).expect("fps"),
        }
    }
}

/// One row of the waterfall.
#[derive(Debug, Default)]
struct Row {
    bins: Vec<f32>,
    /// `bins` at the width last drawn, kept so that drawing need not work it out each time.
    columns: Vec<f32>,
}

/// What the pictures are made from, and how.
#[derive(Debug)]
pub(crate) struct Spectrum {
    averaging: u32,
    /// Waterfall rows kept at least, and the most the window has shown since the last start.
    least_rows: usize,
    shown_rows: usize,
    /// The smoothed power of each bin, and the centre it was gathered at.
    smoothed: Vec<f32>,
    center: Option<Frequency>,
    /// The width in frequency of the rows kept.
    span: Option<SampleRate>,
    /// Waterfall rows, newest first.
    history: VecDeque<Row>,
    automatic: bool,
    /// The automatic floor, once there has been a frame.
    followed_floor: Option<f32>,
    /// The sliders' floor and range, used while not automatic.
    floor: f32,
    range: f32,
    /// How tall the automatic scale is.
    auto_range: f32,
    map: usize,
    colors: Vec<Rgb8Pixel>,
    new_rows_only: bool,
    /// The automatic floor in whole steps, used when only new rows are coloured.
    held_floor: Option<f32>,
    /// Every row ever taken, and every time the history was thrown away: how the canvas knows
    /// what has changed.
    rows_added: u64,
    cleared: u64,
    /// The waterfall's two buffers: kept between updates when only new rows are coloured, and
    /// otherwise taking turns to be drawn in full.
    canvas: Canvas,
    /// The plot's two buffers, which take turns.
    plot: Canvas,
}

impl Spectrum {
    pub(crate) fn new(options: &DisplayOptions) -> Self {
        let rows = match options.history_rows {
            0 => CONTINUOUS_ROWS,
            rows => rows.clamp(16, 2_048),
        };
        let map = COLOR_MAPS
            .iter()
            .position(|(name, _)| name.eq_ignore_ascii_case(&options.color_map))
            .unwrap_or_else(|| {
                if !options.color_map.eq_ignore_ascii_case("default") {
                    tracing::warn!(
                        event = "unknown_color_map",
                        color_map = %options.color_map,
                        "using the first one"
                    );
                }
                0
            });
        // A level that is not a number is left at its usual value.
        let level = |db: f32, usual: f32, (least, most): (f32, f32)| {
            if db.is_finite() {
                db.clamp(least, most)
            } else {
                usual
            }
        };
        Self {
            averaging: options.averaging.max(1),
            least_rows: rows as usize,
            shown_rows: 0,
            smoothed: Vec::new(),
            center: None,
            span: None,
            history: VecDeque::new(),
            automatic: options.automatic_range,
            followed_floor: None,
            floor: level(options.floor_db, FIRST_FLOOR_DB, FLOOR_DB),
            range: level(options.range_db, AUTO_RANGE_DB, RANGE_DB),
            auto_range: level(options.auto_range_db, AUTO_RANGE_DB, AUTO_HEIGHT_DB),
            map,
            colors: table(map),
            new_rows_only: options.new_rows_only,
            held_floor: None,
            rows_added: 0,
            cleared: 0,
            canvas: Canvas::default(),
            plot: Canvas::default(),
        }
    }

    /// The number of waterfall rows kept: one for each the window has shown, and no fewer than
    /// the config asks (answer BW). Shrinking or minimising the window loses none.
    fn kept_rows(&self) -> usize {
        self.least_rows.max(self.shown_rows)
    }

    /// Take a frame: one more waterfall row, and the plot moves towards it.
    pub(crate) fn add(&mut self, frame: &SpectrumFrame) {
        let bins = &frame.bins_db;
        if bins.is_empty() {
            return;
        }
        // Rows of another width would be drawn at the wrong frequencies.
        if self.span != Some(frame.span) {
            self.clear();
            self.span = Some(frame.span);
        }
        // After a move the old average would linger as a ghost, so it starts again.
        if self.center != Some(frame.center) || self.smoothed.len() != bins.len() {
            self.center = Some(frame.center);
            self.smoothed.clone_from(bins);
        } else {
            let weight = 1.0 / self.averaging as f32;
            for (average, &db) in self.smoothed.iter_mut().zip(bins) {
                *average += (db - *average) * weight;
            }
        }

        // Old rows stay as they are when the centre moves (answer BQ).
        let mut row = if self.history.len() >= self.kept_rows() {
            self.history.pop_back().unwrap_or_default()
        } else {
            Row::default()
        };
        row.bins.clone_from(bins);
        row.columns.clear();
        self.history.push_front(row);
        self.rows_added += 1;

        let mut sorted = self.smoothed.clone();
        sorted.sort_by(f32::total_cmp);
        let floor = sorted[sorted.len() / 2] - BELOW_FLOOR_DB;
        // A silent source gives minus infinity, which must not stick.
        if floor.is_finite() {
            let followed = self.followed_floor.map_or(floor, |followed| {
                followed + (floor - followed) * FLOOR_FOLLOWS
            });
            self.followed_floor = Some(followed);
            if self
                .held_floor
                .is_none_or(|held| (followed - held).abs() >= FLOOR_STEP_DB)
            {
                self.held_floor = Some(followed.round());
            }
        }
    }

    /// Forget everything gathered, for a new start.
    pub(crate) fn clear(&mut self) {
        self.smoothed.clear();
        self.center = None;
        self.history.clear();
        self.shown_rows = 0;
        self.followed_floor = None;
        self.held_floor = None;
        self.cleared += 1;
    }

    pub(crate) fn new_rows_only(&self) -> bool {
        self.new_rows_only
    }

    pub(crate) fn set_new_rows_only(&mut self, on: bool) {
        self.new_rows_only = on;
        // Whichever way, what was kept is stale or no longer wanted.
        self.canvas = Canvas::default();
    }

    /// The bottom of the scale and its height, in decibels.
    pub(crate) fn levels(&self) -> (f32, f32) {
        if self.automatic {
            let floor = if self.new_rows_only {
                self.held_floor
            } else {
                self.followed_floor
            };
            (floor.unwrap_or(FIRST_FLOOR_DB), self.auto_range)
        } else {
            (self.floor, self.range)
        }
    }

    pub(crate) fn automatic(&self) -> bool {
        self.automatic
    }

    /// Turning automatic off leaves the sliders where the scale was, so nothing jumps.
    pub(crate) fn set_automatic(&mut self, automatic: bool) {
        if !automatic && self.automatic {
            let (floor, range) = self.levels();
            self.floor = floor.round().clamp(FLOOR_DB.0, FLOOR_DB.1);
            self.range = range;
        }
        self.automatic = automatic;
    }

    pub(crate) fn set_floor(&mut self, db: f32) {
        self.floor = db.clamp(FLOOR_DB.0, FLOOR_DB.1);
    }

    pub(crate) fn set_range(&mut self, db: f32) {
        self.range = db.clamp(RANGE_DB.0, RANGE_DB.1);
    }

    /// How tall the automatic scale is.
    pub(crate) fn auto_range(&self) -> f32 {
        self.auto_range
    }

    pub(crate) fn set_auto_range(&mut self, db: f32) {
        self.auto_range = db.clamp(AUTO_HEIGHT_DB.0, AUTO_HEIGHT_DB.1);
    }

    pub(crate) fn color_map_names() -> impl Iterator<Item = &'static str> {
        COLOR_MAPS.iter().map(|(name, _)| *name)
    }

    pub(crate) fn color_map(&self) -> usize {
        self.map
    }

    pub(crate) fn choose_color_map(&mut self, index: usize) {
        if index < COLOR_MAPS.len() {
            self.map = index;
            self.colors = table(index);
        }
    }

    /// How far up the scale a power is, from 0 to 1.
    fn height(&self, db: f32) -> f32 {
        let (floor, range) = self.levels();
        ((db - floor) / range).clamp(0.0, 1.0)
    }

    /// Draw the plot into `width` pixels a row, top row first.
    pub(crate) fn draw_plot(&self, pixels: &mut [Rgb8Pixel], width: usize) {
        pixels.fill(BACKGROUND);
        let height = pixels.len() / width.max(1);
        if self.smoothed.is_empty() || width == 0 || height == 0 {
            return;
        }
        let mut values = Vec::new();
        columns(&self.smoothed, width, &mut values);
        let mut previous = None;
        for (x, &db) in values.iter().enumerate() {
            let top = ((1.0 - self.height(db)) * (height - 1) as f32).round() as usize;
            for y in top + 1..height {
                pixels[y * width + x] = FILL;
            }
            // Join up with the column before, so a steep edge is still a line.
            let from = previous.unwrap_or(top);
            for y in from.min(top)..=from.max(top) {
                pixels[y * width + x] = LINE;
            }
            previous = Some(top);
        }
        // Over the trace's fill, but not its line, so the lines can be read against the fill.
        self.grid(width, height).draw(pixels, width);
    }

    /// The grid's lines for a plot of this size: every 10 dB, and round frequencies across the
    /// band the last frame covered.
    pub(crate) fn grid(&self, width: usize, height: usize) -> Grid {
        let (floor, range) = self.levels();
        let columns = match (self.center, self.span) {
            (Some(center), Some(span)) => grid::frequency_lines(center.hz(), span.hz(), width),
            _ => Vec::new(),
        };
        Grid {
            columns,
            rows: grid::level_lines(floor, range, height),
        }
    }

    /// The plot as a picture of this size. The window still holds the one it is showing, so
    /// the picture is drawn into the other of two buffers, which was let go of when the window
    /// took the newer one.
    pub(crate) fn plot(&mut self, width: usize, height: usize) -> SharedPixelBuffer<Rgb8Pixel> {
        // Taken out while it is drawn into, as the drawing reads the rest of `self`.
        let mut buffers = std::mem::take(&mut self.plot);
        let picture = buffers.redraw((width, height), |pixels| self.draw_plot(pixels, width));
        self.plot = buffers;
        picture
    }

    /// The waterfall as a picture of this size, newest row at the top: all of it coloured, or
    /// only what is new, as chosen. Either way the picture is in one of two buffers that take
    /// turns, and none is made for it.
    pub(crate) fn waterfall(
        &mut self,
        width: usize,
        height: usize,
    ) -> SharedPixelBuffer<Rgb8Pixel> {
        self.keep_rows_for(height);
        let (floor, range) = self.levels();
        let look = Look {
            map: self.map,
            floor: floor.to_bits(),
            range: range.to_bits(),
            cleared: self.cleared,
        };
        let Self {
            canvas,
            history,
            colors,
            ..
        } = self;
        let paint = |index: usize, out: &mut [Rgb8Pixel]| match history.get_mut(index) {
            Some(row) => paint_row(row, (floor, range), colors, out),
            None => out.fill(BACKGROUND),
        };
        if self.new_rows_only {
            canvas.update((width, height), look, self.rows_added, paint)
        } else {
            let mut paint = paint;
            canvas.redraw((width, height), |pixels| {
                if width > 0 {
                    for (index, out) in pixels.chunks_exact_mut(width).enumerate() {
                        paint(index, out);
                    }
                }
            })
        }
    }

    /// Draw the waterfall into `width` pixels a row, one row for each frame, newest at the top.
    /// Colours every row afresh with no buffers kept, so tests use it as the plain reference
    /// that [`Self::waterfall`] must match.
    #[cfg(test)]
    fn draw_waterfall(&mut self, pixels: &mut [Rgb8Pixel], width: usize) {
        pixels.fill(BACKGROUND);
        if width == 0 {
            return;
        }
        self.keep_rows_for(pixels.len() / width);
        let levels = self.levels();
        for (row, out) in self.history.iter_mut().zip(pixels.chunks_exact_mut(width)) {
            paint_row(row, levels, &self.colors, out);
        }
    }

    /// The window shows this many rows, so at least this many are kept.
    fn keep_rows_for(&mut self, height: usize) {
        self.shown_rows = self.shown_rows.max(height.min(MAX_PIXELS));
    }
}

/// Colour one row of the waterfall. Whatever else this comes to depend on must be in [`Look`].
fn paint_row(
    row: &mut Row,
    (floor, range): (f32, f32),
    colors: &[Rgb8Pixel],
    out: &mut [Rgb8Pixel],
) {
    if row.columns.len() != out.len() {
        columns(&row.bins, out.len(), &mut row.columns);
    }
    let last = colors.len() - 1;
    let scale = last as f32 / range;
    for (&db, pixel) in row.columns.iter().zip(out) {
        // The cast stops at 0 for anything below the scale.
        *pixel = colors[(((db - floor) * scale) as usize).min(last)];
    }
}

/// Reduce or stretch `bins` to `width` values, each the strongest of its bins, so a narrow
/// station is not averaged away.
fn columns(bins: &[f32], width: usize, out: &mut Vec<f32>) {
    out.clear();
    out.extend((0..width).map(|column| {
        let start = column * bins.len() / width;
        let end = ((column + 1) * bins.len() / width).max(start + 1);
        bins[start..end.min(bins.len())]
            .iter()
            .copied()
            .fold(f32::NEG_INFINITY, f32::max)
    }));
}

/// The 256 colours of a map, quiet first.
fn table(map: usize) -> Vec<Rgb8Pixel> {
    let stops = COLOR_MAPS[map].1;
    (0..256)
        .map(|n| {
            let at = n as f32 / 255.0 * (stops.len() - 1) as f32;
            let low = (at as usize).min(stops.len() - 2);
            let part = at - low as f32;
            let mix = |a: u8, b: u8| (f32::from(a) + (f32::from(b) - f32::from(a)) * part) as u8;
            let (a, b) = (stops[low], stops[low + 1]);
            Rgb8Pixel::new(mix(a.0, b.0), mix(a.1, b.1), mix(a.2, b.2))
        })
        .collect()
}

#[cfg(test)]
mod tests;
