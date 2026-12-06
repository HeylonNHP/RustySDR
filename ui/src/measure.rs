//! Counts the pictures given to the window, and times a measured run (`--measure`).
//!
//! The software renderer cannot say when a frame reaches the screen, so what is counted is the
//! spectrum and waterfall pictures handed to the window (answer CO).

use std::time::{Duration, Instant};

use messages::Counts;

/// How long after the first picture the measuring starts, so that starting up is left out.
const SETTLE: Duration = Duration::from_secs(5);
/// How long to wait for a first picture before giving up.
const PATIENCE: Duration = Duration::from_secs(20);
const SECOND: Duration = Duration::from_secs(1);

/// The processor time the program has used so far, where the system can say.
pub type CpuClock = Box<dyn FnMut() -> Option<Duration>>;

/// A run to be measured. The window closes when it is over.
pub struct Measure {
    pub length: Duration,
    pub cpu: CpuClock,
}

impl std::fmt::Debug for Measure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Measure")
            .field("length", &self.length)
            .finish_non_exhaustive()
    }
}

/// How the waterfall was drawn during a run.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Drawing {
    #[default]
    Everything,
    NewRows,
    /// Changed while measuring, so the figures are of both.
    Mixed,
}

/// What a measured run found.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Report {
    /// Whether the run lasted as long as was asked.
    pub complete: bool,
    /// How long was measured.
    pub measured: Duration,
    pub cpu: Option<Duration>,
    pub pictures: u64,
    /// Pictures a second in the slowest of the seconds.
    pub lowest_per_second: f64,
    /// The most seconds on end with at least five pictures in each.
    pub longest_at_five: u32,
    /// The time to make and hand over one picture.
    pub draw_mean: Duration,
    pub draw_max: Duration,
    /// The engine's totals when measuring began and ended.
    pub begin: Counts,
    pub end: Counts,
    /// The window's size in logical pixels, and whether it was maximized.
    pub window: (u32, u32),
    pub maximized: bool,
    pub drawing: Drawing,
    /// The last problem the engine reported.
    pub error: Option<String>,
}

#[derive(Debug, Clone, Copy)]
enum Stage {
    /// Not measuring.
    Idle,
    Waiting(Instant),
    Settling(Instant),
    Measuring {
        since: Instant,
        cpu: Option<Duration>,
    },
    Done,
}

/// The pictures of the second being counted.
#[derive(Debug, Clone, Copy)]
struct Bucket {
    since: Instant,
    pictures: u32,
    draw_max: Duration,
}

impl Bucket {
    fn new(since: Instant) -> Self {
        Self {
            since,
            pictures: 0,
            draw_max: Duration::ZERO,
        }
    }
}

#[derive(Debug)]
pub(crate) struct Meter {
    run: Option<Measure>,
    stage: Stage,
    bucket: Bucket,
    counts: Counts,
    report: Report,
    draw_total: Duration,
    seconds_at_five: u32,
    seconds: u32,
    new_rows_only: bool,
}

impl Meter {
    pub(crate) fn new(now: Instant) -> Self {
        Self {
            run: None,
            stage: Stage::Idle,
            bucket: Bucket::new(now),
            counts: Counts::default(),
            report: Report::default(),
            draw_total: Duration::ZERO,
            seconds_at_five: 0,
            seconds: 0,
            new_rows_only: false,
        }
    }

    pub(crate) fn measure(&mut self, run: Measure, now: Instant) {
        self.run = Some(run);
        self.stage = Stage::Waiting(now);
    }

    /// A picture was made at `now`, taking `draw`.
    pub(crate) fn picture(&mut self, now: Instant, draw: Duration) {
        self.bucket.pictures += 1;
        self.bucket.draw_max = self.bucket.draw_max.max(draw);
        match self.stage {
            Stage::Waiting(_) => self.stage = Stage::Settling(now),
            Stage::Measuring { .. } => {
                self.report.pictures += 1;
                self.report.draw_max = self.report.draw_max.max(draw);
                self.draw_total += draw;
            },
            _ => {},
        }
    }

    /// How the waterfall is drawn from now on.
    pub(crate) fn new_rows_only(&mut self, on: bool) {
        if matches!(self.stage, Stage::Measuring { .. }) && on != self.new_rows_only {
            self.report.drawing = Drawing::Mixed;
        }
        self.new_rows_only = on;
    }

    fn drawing(&self) -> Drawing {
        if self.new_rows_only {
            Drawing::NewRows
        } else {
            Drawing::Everything
        }
    }

    pub(crate) fn counts(&mut self, counts: Counts) {
        self.counts = counts;
    }

    pub(crate) fn error(&mut self, message: &str) {
        self.report.error = Some(message.to_owned());
    }

    pub(crate) fn window(&mut self, size: (u32, u32), maximized: bool) {
        self.report.window = size;
        self.report.maximized = maximized;
    }

    /// Look at the clock. Returns true once, when a measured run is over and the window should
    /// close.
    pub(crate) fn poll(&mut self, now: Instant) -> bool {
        match self.stage {
            Stage::Idle | Stage::Done => {
                self.second(now);
                false
            },
            Stage::Waiting(since) => {
                self.second(now);
                // A start that failed will not produce pictures later.
                let over = self.report.error.is_some() || now - since >= PATIENCE;
                if over {
                    self.stage = Stage::Done;
                }
                over
            },
            Stage::Settling(since) => {
                self.second(now);
                if now - since >= SETTLE {
                    let cpu = self.run.as_mut().and_then(|run| (run.cpu)());
                    self.stage = Stage::Measuring { since: now, cpu };
                    self.bucket = Bucket::new(now);
                    self.report.begin = self.counts;
                    self.report.drawing = self.drawing();
                }
                false
            },
            Stage::Measuring { since, cpu } => {
                self.second(now);
                let Some(run) = self.run.as_mut() else {
                    return false;
                };
                if now - since < run.length {
                    return false;
                }
                self.report.cpu = (run.cpu)()
                    .zip(cpu)
                    .map(|(after, before)| after.saturating_sub(before));
                self.report.measured = now - since;
                self.report.end = self.counts;
                self.report.complete = true;
                self.stage = Stage::Done;
                true
            },
        }
    }

    /// Close the second being counted, if it is over.
    fn second(&mut self, now: Instant) {
        let elapsed = now.saturating_duration_since(self.bucket.since);
        if elapsed < SECOND {
            return;
        }
        let Bucket {
            pictures, draw_max, ..
        } = self.bucket;
        // A window that froze makes one long "second", which this rate shows.
        let rate = f64::from(pictures) / elapsed.as_secs_f64();
        if pictures > 0 {
            tracing::info!(
                event = "frames",
                pictures,
                duration_ms = elapsed.as_millis() as u64,
                draw_max_us = draw_max.as_micros() as u64,
                "pictures given to the window",
            );
        }
        if matches!(self.stage, Stage::Measuring { .. }) {
            if self.seconds == 0 || rate < self.report.lowest_per_second {
                self.report.lowest_per_second = rate;
            }
            self.seconds += 1;
            // Rounded, so that a second cut a little long does not fail on exactly five.
            self.seconds_at_five = if rate.round() >= 5.0 {
                self.seconds_at_five + 1
            } else {
                0
            };
            self.report.longest_at_five = self.report.longest_at_five.max(self.seconds_at_five);
        }
        self.bucket = Bucket::new(now);
    }

    /// What a measured run found, if one was asked for. One cut short is not complete.
    pub(crate) fn report(&mut self) -> Option<Report> {
        self.run.as_ref()?;
        let mut report = self.report.clone();
        if report.pictures > 0 {
            report.draw_mean = self.draw_total / u32::try_from(report.pictures).unwrap_or(u32::MAX);
        }
        Some(report)
    }
}

#[cfg(test)]
mod tests;
