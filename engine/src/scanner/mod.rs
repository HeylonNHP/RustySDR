//! The scanner's decisions (answers DW to EI in `docs/DSP_ARCH_DECISIONS.md`).
//!
//! It looks at spectrum frames for peaks above the user's threshold, moves the VFO to a
//! candidate, and holds there if the squelch opens. It is plain logic: the caller gives it the
//! time, the latest frame and the receiver's level, and carries out the [`Action`]s it returns.
//! So it needs no radio and no sleeping to test.
//!
//! Between candidates the VFO does nothing and the sound is silenced; the VFO moves only to
//! check a candidate, or to a point on the way when the radio's centre hops.

use std::ops::Range;
use std::time::{Duration, Instant};

use messages::{Frequency, ScanMode, ScanPhase, ScanSetup, ScanTiming, SpectrumFrame};

/// How long after moving the VFO to a candidate the receiver's level is read, on top of the
/// settle time the user sets: the demodulator works in blocks.
const CHECK_BLOCK: Duration = Duration::from_millis(40);
/// How long a candidate that did not open the squelch is left alone. Without it a constant
/// carrier or a spike would be checked again at every frame.
const REJECT_FOR: Duration = Duration::from_secs(3);

/// What the caller must do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    /// Move the radio's centre, with the VFO at `station`, which is inside the new view.
    Hop {
        center: Frequency,
        station: Frequency,
    },
    /// Move the VFO within the view. The centre stays.
    Station(Frequency),
    /// Silence the sound (true) or let it play as the user has set it (false).
    Silence(bool),
    /// The scanner has changed what it is doing.
    Phase(ScanPhase),
}

/// What the scanner is told on each tick.
#[derive(Debug, Clone, Copy)]
pub struct Inputs<'a> {
    pub now: Instant,
    /// A spectrum frame that arrived since the last tick, if one did.
    pub frame: Option<&'a SpectrumFrame>,
    /// The channel's level on the squelch's scale, once measured.
    pub level_db: Option<f32>,
    /// Whether the squelch is passing audio.
    pub squelch_open: bool,
    /// Where the squelch opens.
    pub squelch_db: f32,
}

/// The frequencies of one pass, in rising order.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Targets {
    Range { from: u64, step: u64, len: usize },
    List(Vec<u64>),
}

impl Targets {
    fn new(setup: &ScanSetup) -> Option<Self> {
        let len = usize::try_from(setup.steps()?).ok()?;
        Some(match &setup.mode {
            ScanMode::Range { from, .. } => Self::Range {
                from: from.hz(),
                step: u64::from(setup.step_hz),
                len,
            },
            ScanMode::Channels(channels) => {
                let mut list: Vec<u64> = channels.iter().map(|f| f.hz()).collect();
                list.sort_unstable();
                list.dedup();
                Self::List(list)
            },
        })
    }

    fn len(&self) -> usize {
        match self {
            Self::Range { len, .. } => *len,
            Self::List(list) => list.len(),
        }
    }

    fn at(&self, index: usize) -> u64 {
        match self {
            Self::Range { from, step, .. } => from + step * index as u64,
            Self::List(list) => list[index],
        }
    }

    /// The first index at or above `hz`; `len` if there is none.
    fn first_from(&self, hz: u64) -> usize {
        match self {
            Self::Range { from, step, len } => {
                let index = hz.saturating_sub(*from).div_ceil(*step);
                usize::try_from(index).map_or(*len, |index| index.min(*len))
            },
            Self::List(list) => list.partition_point(|&f| f < hz),
        }
    }

    /// The indices of the targets from `low` to `high` hertz.
    fn within(&self, low: u64, high: u64) -> Range<usize> {
        let start = self.first_from(low);
        let end = self.first_from(high.saturating_add(1)).max(start);
        start..end
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    /// Waiting out a retune, then looking at frames. The first frame after `ready_at` is
    /// dropped when `skip` is set, as it may have been made before the retune took effect.
    Looking {
        ready_at: Instant,
        skip: bool,
    },
    /// The VFO is on a candidate; the level is read at `read_at`.
    Checking {
        read_at: Instant,
        index: usize,
    },
    Holding {
        index: usize,
        since: Instant,
    },
    Waiting {
        index: usize,
        since: Instant,
        until: Instant,
    },
}

#[derive(Debug)]
pub struct Scanner {
    targets: Targets,
    /// How far either side of a target the spectrum is searched for a peak.
    half_hz: u64,
    /// How far from the centre a target is inside the view.
    reach_hz: u64,
    threshold_db: f32,
    timing: ScanTiming,
    center: Frequency,
    state: State,
    /// Where the next look starts, so a pass goes on past the last hit.
    resume_from: usize,
    rejected: Vec<(usize, Instant)>,
    /// The user's excluded frequencies, in hertz.
    excluded: Vec<u64>,
}

impl Scanner {
    /// `reach_hz` is how far from the radio's centre a station can be tuned. `channel_hz` is the
    /// width of the channel being received. `center` is where the radio is now. `None` if the
    /// setup cannot be scanned.
    pub fn new(
        setup: &ScanSetup,
        reach_hz: u64,
        channel_hz: u32,
        center: Frequency,
        now: Instant,
        actions: &mut Vec<Action>,
    ) -> Option<Self> {
        let targets = Targets::new(setup)?;
        let half_hz = match setup.mode {
            ScanMode::Range { .. } => u64::from(setup.step_hz) / 2,
            ScanMode::Channels(_) => u64::from(channel_hz) / 2,
        };
        actions.push(Action::Silence(true));
        actions.push(Action::Phase(ScanPhase::Looking));
        Some(Self {
            targets,
            half_hz,
            reach_hz,
            threshold_db: setup.threshold.db(),
            timing: setup.timing,
            center,
            state: State::Looking {
                ready_at: now,
                skip: false,
            },
            resume_from: 0,
            rejected: Vec::new(),
            excluded: setup.excluded.iter().map(|f| f.hz()).collect(),
        })
    }

    /// Whether the target at `hz` is one the user excluded: the same frequency, or nearer to one
    /// than the half-width searched around it. Strictly nearer, so an excluded frequency exactly
    /// between two steps does not take both.
    fn excluded(&self, hz: u64) -> bool {
        self.excluded.iter().any(|&excluded| {
            let distance = hz.abs_diff(excluded);
            distance == 0 || distance < self.half_hz
        })
    }

    pub fn tick(&mut self, input: Inputs<'_>, actions: &mut Vec<Action>) {
        match self.state {
            State::Looking { ready_at, skip } => self.look(input, ready_at, skip, actions),
            State::Checking { read_at, index } => self.check(input, read_at, index, actions),
            State::Holding { index, since } => self.hold(input, index, since, actions),
            State::Waiting {
                index,
                since,
                until,
            } => self.wait(input, index, since, until, actions),
        }
    }

    fn frequency(&self, index: usize) -> Frequency {
        Frequency::from_hz(self.targets.at(index)).expect("a scanned frequency is above zero")
    }

    fn reject(&mut self, index: usize, now: Instant) {
        self.rejected.retain(|&(_, until)| until > now);
        self.rejected.push((index, now + REJECT_FOR));
        self.resume_from = index + 1;
        self.state = State::Looking {
            ready_at: now,
            skip: false,
        };
    }

    fn look(
        &mut self,
        input: Inputs<'_>,
        ready_at: Instant,
        skip: bool,
        actions: &mut Vec<Action>,
    ) {
        let Some(frame) = input.frame else { return };
        // A frame made at another centre, or before the radio had settled, says nothing.
        if input.now < ready_at || frame.center != self.center {
            return;
        }
        if skip {
            self.state = State::Looking {
                ready_at,
                skip: false,
            };
            return;
        }
        let center = self.center.hz();
        let run = self.targets.within(
            center.saturating_sub(self.reach_hz),
            center.saturating_add(self.reach_hz),
        );
        self.rejected.retain(|&(_, until)| until > input.now);
        if let Some(index) = self.candidate(frame, &run) {
            let station = self.frequency(index);
            actions.push(Action::Station(station));
            self.state = State::Checking {
                read_at: input.now
                    + Duration::from_millis(u64::from(self.timing.settle_ms()))
                    + CHECK_BLOCK,
                index,
            };
        } else if run.len() < self.targets.len() {
            let next = if run.is_empty() {
                self.targets.first_from(center) % self.targets.len()
            } else {
                run.end % self.targets.len()
            };
            let station = self.frequency(next);
            let new_center =
                Frequency::from_hz(station.hz() + self.reach_hz / 2).expect("above zero");
            actions.push(Action::Hop {
                center: new_center,
                station,
            });
            self.center = new_center;
            self.resume_from = next;
            self.state = State::Looking {
                ready_at: input.now + Duration::from_millis(u64::from(self.timing.settle_ms())),
                skip: true,
            };
        }
    }

    /// The first target in view, from where the last look ended, whose peak is over the
    /// threshold, which has not just been turned down and which the user has not excluded.
    fn candidate(&self, frame: &SpectrumFrame, run: &Range<usize>) -> Option<usize> {
        let count = run.len();
        let from = if run.contains(&self.resume_from) {
            self.resume_from - run.start
        } else {
            0
        };
        (0..count)
            .map(|k| run.start + (from + k) % count)
            .find(|&index| {
                !self.rejected.iter().any(|&(i, _)| i == index)
                    && !self.excluded(self.targets.at(index))
                    && peak_db(frame, self.targets.at(index), self.half_hz) >= self.threshold_db
            })
    }

    fn check(
        &mut self,
        input: Inputs<'_>,
        read_at: Instant,
        index: usize,
        actions: &mut Vec<Action>,
    ) {
        if input.now < read_at {
            return;
        }
        if input
            .level_db
            .is_some_and(|level| level >= input.squelch_db)
        {
            let frequency = self.frequency(index);
            actions.push(Action::Silence(false));
            actions.push(Action::Phase(ScanPhase::Holding(frequency)));
            self.state = State::Holding {
                index,
                since: input.now,
            };
        } else {
            self.reject(index, input.now);
        }
    }

    fn go_on(&mut self, index: usize, now: Instant, actions: &mut Vec<Action>) {
        actions.push(Action::Silence(true));
        actions.push(Action::Phase(ScanPhase::Looking));
        self.resume_from = index + 1;
        self.state = State::Looking {
            ready_at: now,
            skip: false,
        };
    }

    fn too_long(&self, since: Instant, now: Instant) -> bool {
        self.timing.max_hold_ms().is_some_and(|ms| {
            now.saturating_duration_since(since) >= Duration::from_millis(u64::from(ms))
        })
    }

    fn hold(&mut self, input: Inputs<'_>, index: usize, since: Instant, actions: &mut Vec<Action>) {
        if self.too_long(since, input.now) {
            self.rejected.push((index, input.now + REJECT_FOR));
            self.go_on(index, input.now, actions);
        } else if !input.squelch_open {
            actions.push(Action::Phase(ScanPhase::Waiting(self.frequency(index))));
            self.state = State::Waiting {
                index,
                since,
                until: input.now + Duration::from_millis(u64::from(self.timing.resume_ms())),
            };
        }
    }

    fn wait(
        &mut self,
        input: Inputs<'_>,
        index: usize,
        since: Instant,
        until: Instant,
        actions: &mut Vec<Action>,
    ) {
        if input.squelch_open && !self.too_long(since, input.now) {
            actions.push(Action::Phase(ScanPhase::Holding(self.frequency(index))));
            self.state = State::Holding { index, since };
        } else if input.now >= until || self.too_long(since, input.now) {
            self.go_on(index, input.now, actions);
        }
    }
}

/// The strongest bin within `half_hz` of `hz`, or negative infinity if the frame does not cover
/// it.
fn peak_db(frame: &SpectrumFrame, hz: u64, half_hz: u64) -> f32 {
    let bins = frame.bins_db.len();
    let span = u64::from(frame.span.hz());
    if bins == 0 || span == 0 {
        return f32::NEG_INFINITY;
    }
    let lowest = frame.center.hz().saturating_sub(span / 2);
    let bin = |hz: u64| -> Option<usize> {
        let offset = hz.checked_sub(lowest)?;
        let index = u128::from(offset) * bins as u128 / u128::from(span);
        usize::try_from(index).ok().filter(|&i| i < bins)
    };
    let first = bin(hz.saturating_sub(half_hz)).unwrap_or(0);
    let Some(last) = bin(hz.saturating_add(half_hz)).or_else(|| bin(hz).map(|_| bins - 1)) else {
        return f32::NEG_INFINITY;
    };
    if first > last {
        return f32::NEG_INFINITY;
    }
    frame.bins_db[first..=last]
        .iter()
        .copied()
        .fold(f32::NEG_INFINITY, f32::max)
}

#[cfg(test)]
mod tests;
