//! The spectrum plot and the waterfall, drawn into pixel buffers. Plain Rust, so it is tested
//! without a window.

use std::collections::VecDeque;

use messages::{FrameRate, Frequency, SampleRate, SpectrumFrame};
use slint::{Rgb8Pixel, SharedPixelBuffer};

use crate::canvas::{Canvas, Look};

/// The largest picture drawn, in pixels each way; far beyond any screen it is made for.
pub(crate) const MAX_PIXELS: usize = 4_096;
/// Waterfall rows kept at least, when the config asks for a continuous one.
const CONTINUOUS_ROWS: u32 = 256;

/// The automatic range starts this far under the noise floor and is this tall.
const BELOW_FLOOR_DB: f32 = 5.0;
const AUTO_RANGE_DB: f32 = 60.0;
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

const COLOR_MAPS: [ColorMap; 4] = [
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
    map: usize,
    colors: Vec<Rgb8Pixel>,
    new_rows_only: bool,
    /// The automatic floor in whole steps, used when only new rows are coloured.
    held_floor: Option<f32>,
    /// Every row ever taken, and every time the history was thrown away: how the canvas knows
    /// what has changed.
    rows_added: u64,
    cleared: u64,
    /// The waterfall kept between updates, when only new rows are coloured.
    canvas: Canvas,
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
            map,
            colors: table(map),
            new_rows_only: options.new_rows_only,
            held_floor: None,
            rows_added: 0,
            cleared: 0,
            canvas: Canvas::default(),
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
            (floor.unwrap_or(FIRST_FLOOR_DB), AUTO_RANGE_DB)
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
    }

    /// The waterfall as a picture of this size, newest row at the top: all of it coloured, or
    /// only what is new, as chosen.
    pub(crate) fn waterfall(
        &mut self,
        width: usize,
        height: usize,
    ) -> SharedPixelBuffer<Rgb8Pixel> {
        if !self.new_rows_only {
            let mut buffer = SharedPixelBuffer::new(width as u32, height as u32);
            self.draw_waterfall(buffer.make_mut_slice(), width);
            return buffer;
        }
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
        canvas.update(
            (width, height),
            look,
            self.rows_added,
            |index, out| match history.get_mut(index) {
                Some(row) => paint_row(row, (floor, range), colors, out),
                None => out.fill(BACKGROUND),
            },
        )
    }

    /// Draw the waterfall into `width` pixels a row, one row for each frame, newest at the top.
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
mod tests {
    use messages::SampleRate;

    use super::*;

    fn frame(center_hz: u64, bins_db: Vec<f32>) -> SpectrumFrame {
        SpectrumFrame {
            center: Frequency::from_hz(center_hz).expect("frequency"),
            span: SampleRate::from_hz(2_048_000).expect("rate"),
            bins_db,
        }
    }

    /// Noise at -80 dB with a station at `bin` of 2,048.
    fn station(bin: usize) -> Vec<f32> {
        let mut bins = vec![-80.0; 2_048];
        bins[bin] = -20.0;
        bins
    }

    fn options(averaging: u32) -> DisplayOptions {
        DisplayOptions {
            averaging,
            history_rows: 16,
            ..DisplayOptions::default()
        }
    }

    const COLUMNS: usize = 640;
    const PLOT_ROWS: usize = 160;

    fn waterfall(spectrum: &mut Spectrum) -> Vec<Rgb8Pixel> {
        let mut pixels = vec![Rgb8Pixel::default(); COLUMNS * 16];
        spectrum.draw_waterfall(&mut pixels, COLUMNS);
        pixels
    }

    #[test]
    fn a_narrow_station_shows_in_the_right_column_of_both_pictures() {
        let mut spectrum = Spectrum::new(&options(1));
        spectrum.add(&frame(100_000_000, station(1_536)));
        let column = 1_536 * COLUMNS / 2_048;

        let mut plot = vec![Rgb8Pixel::default(); COLUMNS * PLOT_ROWS];
        spectrum.draw_plot(&mut plot, COLUMNS);
        // The station reaches two thirds of the way up: -20 dB on a scale from -85 up 60.
        let top_of = |x: usize| (0..PLOT_ROWS).find(|y| plot[y * COLUMNS + x] != BACKGROUND);
        assert_eq!(top_of(column), Some(0));
        assert!(top_of(10).expect("noise") > PLOT_ROWS * 3 / 4);

        let rows = waterfall(&mut spectrum);
        assert_eq!(rows[column], *spectrum.colors.last().expect("colors"));
        assert_ne!(rows[10], rows[column]);
        // Only one row so far.
        assert_eq!(rows[COLUMNS + column], BACKGROUND);
    }

    #[test]
    fn newest_rows_are_at_the_top_old_ones_stay_put_and_the_oldest_leave() {
        let mut spectrum = Spectrum::new(&options(1));
        spectrum.add(&frame(100_000_000, station(512)));
        // The centre moves: the old row is not shifted.
        spectrum.add(&frame(100_500_000, station(1_536)));
        let rows = waterfall(&mut spectrum);
        let strong = *spectrum.colors.last().expect("colors");
        assert_eq!(rows[1_536 * COLUMNS / 2_048], strong);
        assert_eq!(rows[COLUMNS + 512 * COLUMNS / 2_048], strong);

        for _ in 0..40 {
            spectrum.add(&frame(100_500_000, station(1_536)));
        }
        assert_eq!(spectrum.history.len(), 16);
        spectrum.clear();
        assert!(waterfall(&mut spectrum).iter().all(|p| *p == BACKGROUND));
    }

    #[test]
    fn the_plot_is_smoothed_but_starts_again_when_the_centre_moves() {
        let mut spectrum = Spectrum::new(&options(5));
        spectrum.add(&frame(100_000_000, vec![-80.0; 8]));
        spectrum.add(&frame(100_000_000, vec![-30.0; 8]));
        assert!((spectrum.smoothed[0] + 70.0).abs() < 1e-3);
        spectrum.add(&frame(101_000_000, vec![-30.0; 8]));
        assert_eq!(spectrum.smoothed[0], -30.0);
    }

    #[test]
    fn the_automatic_scale_follows_the_noise_slowly_and_hands_over_to_the_sliders() {
        let mut spectrum = Spectrum::new(&options(1));
        assert_eq!(spectrum.levels(), (FIRST_FLOOR_DB, 60.0));
        spectrum.add(&frame(100_000_000, station(100)));
        assert_eq!(spectrum.levels(), (-85.0, 60.0));
        spectrum.add(&frame(100_000_000, vec![-60.0; 2_048]));
        assert!((spectrum.levels().0 + 84.0).abs() < 1e-3);
        // Silence does not break it.
        spectrum.add(&frame(100_000_000, vec![f32::NEG_INFINITY; 2_048]));
        assert!(spectrum.levels().0.is_finite());

        spectrum.set_automatic(false);
        assert_eq!(spectrum.levels(), (-84.0, 60.0));
        spectrum.set_floor(-500.0);
        spectrum.set_range(1.0);
        assert_eq!(spectrum.levels(), (-140.0, 10.0));
        spectrum.set_automatic(true);
        assert!(spectrum.levels().0 > -90.0);
    }

    #[test]
    fn the_color_map_comes_from_the_config_or_is_the_first() {
        let named = |color_map: &str| {
            Spectrum::new(&DisplayOptions {
                color_map: color_map.to_owned(),
                ..DisplayOptions::default()
            })
            .color_map()
        };
        assert_eq!(named("default"), 0);
        assert_eq!(named("grey"), 2);
        assert_eq!(named("nonsense"), 0);
        let mut spectrum = Spectrum::new(&options(1));
        spectrum.choose_color_map(2);
        assert_eq!(spectrum.colors[0], Rgb8Pixel::new(0, 0, 0));
        assert_eq!(spectrum.colors[255], Rgb8Pixel::new(255, 255, 255));
        spectrum.choose_color_map(99);
        assert_eq!(spectrum.color_map(), 2);
    }

    #[test]
    fn rows_of_another_sample_rate_are_not_kept() {
        let mut spectrum = Spectrum::new(&options(1));
        spectrum.add(&frame(100_000_000, station(1_000)));
        spectrum.add(&frame(101_000_000, station(1_000)));
        assert_eq!(spectrum.history.len(), 2, "a move keeps them");
        let narrower = SpectrumFrame {
            span: SampleRate::from_hz(250_000).expect("rate"),
            ..frame(101_000_000, station(1_000))
        };
        spectrum.add(&narrower);
        assert_eq!(spectrum.history.len(), 1);
    }

    #[test]
    fn a_larger_picture_is_sharper_and_keeps_more_rows() {
        let mut spectrum = Spectrum::new(&options(1));
        // Two stations three bins apart: one column at 640 wide, two at 2,048.
        let mut bins = station(1_000);
        bins[1_003] = -20.0;
        spectrum.add(&frame(100_000_000, bins));
        let strong = *spectrum.colors.last().expect("colors");
        let lit = |pixels: &[Rgb8Pixel]| pixels.iter().filter(|p| **p == strong).count();
        let mut small = vec![Rgb8Pixel::default(); 640 * 10];
        spectrum.draw_waterfall(&mut small, 640);
        let mut large = vec![Rgb8Pixel::default(); 2_048 * 100];
        spectrum.draw_waterfall(&mut large, 2_048);
        assert_eq!(lit(&large[..2_048]), 2);
        assert!(lit(&small[..640]) >= 1);

        // The config asks for 16 rows at least; this window shows 100, so 100 are kept.
        for _ in 0..200 {
            spectrum.add(&frame(100_000_000, station(1_000)));
        }
        assert_eq!(spectrum.history.len(), 100);
        // A smaller window loses none; a new start forgets how large it was.
        spectrum.draw_waterfall(&mut small, 640);
        spectrum.add(&frame(100_000_000, station(1_000)));
        assert_eq!(spectrum.history.len(), 100);
        spectrum.clear();
        for _ in 0..40 {
            spectrum.add(&frame(100_000_000, station(1_000)));
        }
        assert_eq!(spectrum.history.len(), 16);

        // Nothing to draw into does no harm.
        spectrum.draw_waterfall(&mut [], 0);
        spectrum.draw_plot(&mut [], 0);
        spectrum.draw_plot(&mut [], 640);
    }

    #[test]
    fn fewer_bins_than_columns_still_fill_the_width() {
        let mut out = Vec::new();
        columns(&[1.0, 2.0], COLUMNS, &mut out);
        assert_eq!(out.len(), COLUMNS);
        assert_eq!((out[0], out[COLUMNS - 1]), (1.0, 2.0));
    }

    /// Two spectrums fed alike: one's waterfall is kept and added to, the other's is drawn in
    /// full each time. Two, so that the full drawing cannot do any of the keeping's work.
    struct Pair {
        kept: Spectrum,
        full: Spectrum,
    }

    impl Pair {
        fn new() -> Self {
            let options = DisplayOptions {
                new_rows_only: true,
                ..options(1)
            };
            Self {
                kept: Spectrum::new(&options),
                full: Spectrum::new(&options),
            }
        }

        fn both(&mut self, change: impl Fn(&mut Spectrum)) {
            change(&mut self.kept);
            change(&mut self.full);
        }

        fn add(&mut self, frames: usize, bin: &mut usize) {
            for _ in 0..frames {
                *bin = (*bin + 97) % 2_048;
                let frame = frame(100_000_000, station(*bin));
                self.both(|spectrum| spectrum.add(&frame));
            }
        }

        /// Compare the two at this size, and say how many rows the kept one coloured.
        fn check(&mut self, width: usize, height: usize, after: &str) -> usize {
            let kept = self.kept.waterfall(width, height);
            let mut full = vec![Rgb8Pixel::default(); width * height];
            self.full.draw_waterfall(&mut full, width);
            assert!(kept.as_slice() == full, "they differ after {after}");
            self.kept.canvas.rows_painted
        }
    }

    #[test]
    fn colouring_only_new_rows_gives_the_same_picture_as_colouring_all() {
        let mut pair = Pair::new();
        let bin = &mut 0;
        assert_eq!(pair.check(64, 8, "nothing at all"), 8);
        // The first frame moves the automatic scale, so everything is coloured.
        pair.add(1, bin);
        assert_eq!(pair.check(64, 8, "the first frame"), 8);

        // From then on only what is new, while the history fills and wraps round.
        for (step, frames) in [1, 2, 0, 3, 1, 5, 4, 2, 6, 1].into_iter().enumerate() {
            pair.add(frames, bin);
            assert_eq!(pair.check(64, 8, &format!("step {step}")), frames);
        }
        // More new rows than the picture holds.
        pair.add(20, bin);
        assert_eq!(pair.check(64, 8, "many frames"), 8);

        // A new size, wider, taller than the history, and one row high.
        for (width, height) in [(80, 8), (80, 12), (80, 40), (12, 8), (64, 1)] {
            pair.add(1, bin);
            assert_eq!(pair.check(width, height, "a resize"), height);
            pair.add(1, bin);
            assert_eq!(pair.check(width, height, "a row after a resize"), 1);
        }
        pair.check(64, 8, "back to size");

        // A moved centre and a different number of bins leave old rows as they are.
        let moved = frame(101_000_000, station(300));
        pair.both(|spectrum| spectrum.add(&moved));
        assert_eq!(pair.check(64, 8, "a moved centre"), 1);
        // The same noise, or the scale would move too.
        let mut half = vec![-80.0; 1_024];
        half[700] = -30.0;
        let fewer = frame(101_000_000, half);
        pair.both(|spectrum| spectrum.add(&fewer));
        assert_eq!(pair.check(64, 8, "fewer bins"), 1);

        // Colours and scale.
        pair.both(|spectrum| spectrum.choose_color_map(2));
        assert_eq!(pair.check(64, 8, "another color map"), 8);
        pair.both(|spectrum| spectrum.set_automatic(false));
        pair.check(64, 8, "the range by hand");
        pair.both(|spectrum| spectrum.set_floor(-110.0));
        assert_eq!(pair.check(64, 8, "the floor moved"), 8);
        pair.both(|spectrum| spectrum.set_range(40.0));
        assert_eq!(pair.check(64, 8, "the range moved"), 8);
        pair.add(2, bin);
        assert_eq!(pair.check(64, 8, "rows on a fixed scale"), 2);
        pair.both(|spectrum| spectrum.set_automatic(true));
        pair.check(64, 8, "automatic again");

        // Thrown away: by a new start, and by another span.
        pair.both(Spectrum::clear);
        assert_eq!(pair.check(64, 8, "a clear"), 8);
        pair.add(3, bin);
        pair.check(64, 8, "rows after a clear");
        let wider = SpectrumFrame {
            span: SampleRate::from_hz(2_400_000).expect("rate"),
            ..frame(100_000_000, station(900))
        };
        pair.both(|spectrum| spectrum.add(&wider));
        assert_eq!(pair.check(64, 8, "another span"), 8);

        // Switched off and on again.
        pair.kept.set_new_rows_only(false);
        pair.add(1, bin);
        pair.kept.set_new_rows_only(true);
        assert_eq!(pair.check(64, 8, "switched off and on"), 8);
    }

    #[test]
    fn the_held_floor_moves_only_in_whole_steps_and_only_for_new_rows() {
        let held = DisplayOptions {
            new_rows_only: true,
            ..options(1)
        };
        let mut spectrum = Spectrum::new(&held);
        let noise = |db: f32| frame(100_000_000, vec![db; 2_048]);
        spectrum.add(&noise(-80.0));
        assert_eq!(spectrum.levels().0, -85.0);
        // The followed floor creeps to -84.05, the scale waits.
        spectrum.add(&noise(-61.0));
        assert_eq!(spectrum.levels().0, -85.0);
        assert_eq!(spectrum.waterfall(64, 8).width(), 64);
        spectrum.add(&noise(-80.0));
        spectrum.waterfall(64, 8);
        assert_eq!(spectrum.canvas.rows_painted, 1, "creeping repaints nothing");
        // A whole step.
        spectrum.add(&noise(-50.0));
        assert_eq!(spectrum.levels().0, -83.0);
        spectrum.waterfall(64, 8);
        assert_eq!(spectrum.canvas.rows_painted, 8);

        // Without the option, the scale is the followed floor itself.
        spectrum.set_new_rows_only(false);
        let floor = spectrum.levels().0;
        assert!((floor - floor.round()).abs() > 0.01, "{floor}");
    }

    #[test]
    fn a_picture_let_go_of_is_written_again_without_being_copied() {
        let mut spectrum = Spectrum::new(&DisplayOptions {
            new_rows_only: true,
            automatic_range: false,
            ..options(1)
        });
        let mut shown = Vec::new();
        // As the window does: hold the newest picture until the next one arrives.
        let mut held = None;
        for n in 0..6 {
            spectrum.add(&frame(100_000_000, station(n * 100)));
            let picture = spectrum.waterfall(64, 8);
            shown.push(picture.as_slice().as_ptr());
            held = Some(picture);
        }
        assert!(held.is_some());
        // Two buffers, taking turns.
        assert_ne!(shown[0], shown[1]);
        for (n, &pointer) in shown.iter().enumerate() {
            assert_eq!(pointer, shown[n % 2], "picture {n}");
        }
    }
}
