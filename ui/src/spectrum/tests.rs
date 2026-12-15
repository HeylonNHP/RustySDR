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
    let top_of = |x: usize| (0..PLOT_ROWS).find(|y| plot[y * COLUMNS + x] == LINE);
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
fn the_automatic_scale_is_as_tall_as_chosen() {
    let mut spectrum = Spectrum::new(&DisplayOptions {
        auto_range_db: 30.0,
        ..DisplayOptions::default()
    });
    assert_eq!(spectrum.levels().1, 30.0);
    spectrum.set_auto_range(5.0);
    assert_eq!(spectrum.levels().1, 10.0);
    spectrum.set_auto_range(500.0);
    assert_eq!(spectrum.levels().1, 120.0);
    // Turning automatic off keeps the scale as it was.
    spectrum.set_auto_range(40.0);
    spectrum.set_automatic(false);
    assert_eq!(spectrum.levels().1, 40.0);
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
fn the_colour_maps_have_distinct_names_and_are_reachable_by_name() {
    let names: Vec<&str> = Spectrum::color_map_names().collect();
    let mut seen = std::collections::HashSet::new();
    for name in &names {
        assert!(seen.insert(*name), "two colour maps share the name {name}");
    }
    // The presets added on 2026-12-15, with the colour at each end of the ramp.
    let added = [
        ("Viridis", (68, 1, 84), (253, 231, 37)),
        ("Turbo", (48, 18, 59), (122, 4, 3)),
        ("Amber", (13, 7, 0), (255, 208, 82)),
        ("Night red", (26, 0, 0), (255, 192, 160)),
        ("Molten", (189, 0, 0), (0, 0, 132)),
    ];
    for (name, quiet, strong) in added {
        let Some(index) = names.iter().position(|n| n.eq_ignore_ascii_case(name)) else {
            panic!("{name} is not offered");
        };
        let spectrum = Spectrum::new(&DisplayOptions {
            color_map: name.to_owned(),
            ..DisplayOptions::default()
        });
        assert_eq!(spectrum.color_map(), index, "{name} is not the one chosen");
        assert_eq!(
            spectrum.colors[0],
            Rgb8Pixel::new(quiet.0, quiet.1, quiet.2),
            "{name} does not start at its quietest colour"
        );
        assert_eq!(
            spectrum.colors[255],
            Rgb8Pixel::new(strong.0, strong.1, strong.2),
            "{name} does not end at its strongest colour"
        );
    }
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

#[test]
fn colouring_every_row_reuses_two_buffers_and_matches_the_plain_drawing() {
    let mut spectrum = Spectrum::new(&DisplayOptions {
        new_rows_only: false,
        automatic_range: false,
        ..options(1)
    });
    let mut reference = Spectrum::new(&DisplayOptions {
        new_rows_only: false,
        automatic_range: false,
        ..options(1)
    });
    let mut shown = Vec::new();
    let mut held = None;
    for n in 0..6 {
        let frame = frame(100_000_000, station(n * 100));
        spectrum.add(&frame);
        reference.add(&frame);
        let picture = spectrum.waterfall(64, 8);
        let mut plain = vec![Rgb8Pixel::default(); 64 * 8];
        reference.draw_waterfall(&mut plain, 64);
        assert!(picture.as_slice() == plain, "picture {n} differs");
        assert_eq!(spectrum.canvas.rows_painted, 8);
        shown.push(picture.as_slice().as_ptr());
        held = Some(picture);
    }
    assert!(held.is_some());
    assert_ne!(shown[0], shown[1]);
    for (n, &pointer) in shown.iter().enumerate() {
        assert_eq!(pointer, shown[n % 2], "picture {n}");
    }
}

#[test]
fn the_plot_takes_turns_between_two_buffers_and_matches_the_plain_drawing() {
    let mut spectrum = Spectrum::new(&options(1));
    let mut shown = Vec::new();
    let mut held = None;
    for n in 0..6 {
        spectrum.add(&frame(100_000_000, station(n * 100)));
        let picture = spectrum.plot(COLUMNS, PLOT_ROWS);
        let mut plain = vec![Rgb8Pixel::default(); COLUMNS * PLOT_ROWS];
        spectrum.draw_plot(&mut plain, COLUMNS);
        assert!(picture.as_slice() == plain, "plot {n} differs");
        shown.push(picture.as_slice().as_ptr());
        held = Some(picture);
    }
    assert!(held.is_some());
    // The window tells a new picture from the old by where it is, so each must differ from the
    // one before.
    for pair in shown.windows(2) {
        assert_ne!(pair[0], pair[1]);
    }
    assert_eq!(shown[0], shown[2]);
}

#[test]
fn a_picture_the_window_still_holds_is_never_changed() {
    for new_rows_only in [false, true] {
        let mut spectrum = Spectrum::new(&DisplayOptions {
            new_rows_only,
            ..options(1)
        });
        spectrum.add(&frame(100_000_000, station(100)));
        // Both pictures held for good, as a window that is slow to let go would.
        let plot = spectrum.plot(64, 16);
        let waterfall = spectrum.waterfall(64, 8);
        let (plot_then, waterfall_then) = (plot.as_slice().to_vec(), waterfall.as_slice().to_vec());
        for n in 1..5 {
            spectrum.add(&frame(100_000_000, station(n * 300)));
            drop((spectrum.plot(64, 16), spectrum.waterfall(64, 8)));
        }
        assert!(
            plot.as_slice() == plot_then,
            "plot, new rows only {new_rows_only}"
        );
        assert!(
            waterfall.as_slice() == waterfall_then,
            "waterfall, new rows only {new_rows_only}"
        );
    }
}

#[test]
fn a_new_size_gives_a_picture_of_that_size() {
    let mut spectrum = Spectrum::new(&options(1));
    spectrum.add(&frame(100_000_000, station(100)));
    for (width, height) in [(64, 16), (80, 20), (64, 16), (1, 1), (0, 0)] {
        let plot = spectrum.plot(width, height);
        assert_eq!((plot.width(), plot.height()), (width as u32, height as u32));
        let waterfall = spectrum.waterfall(width, height);
        assert_eq!(
            (waterfall.width(), waterfall.height()),
            (width as u32, height as u32)
        );
    }
}
