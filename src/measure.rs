//! A measured run's record: processor time and the setup it ran on, printed for
//! `docs/SUPPORT_RECORD.md`. How each figure is taken is in `docs/DSP_ARCH_DECISIONS.md`,
//! "Measurement procedure" and "Step 8 decisions".

use std::fmt::Write as _;
use std::fs;
use std::time::Duration;

use anyhow::{Result, bail};
use engine::controller::Defaults;
use messages::DemodMode;

/// Linux reports process times to programs in hundredths of a second on every architecture.
const TICKS_PER_SECOND: u64 = 100;
/// The share of the radio's samples that must arrive: the same line the window's warning uses.
const ARRIVED_ENOUGH: f64 = 0.98;

/// The radio and sound output that were opened.
#[derive(Debug, Default)]
pub(crate) struct Opened {
    pub(crate) radio: Option<String>,
    pub(crate) tuner: Option<&'static str>,
    pub(crate) audio: Option<String>,
}

/// How the receiver was set for the run.
#[derive(Debug)]
pub(crate) struct Receiver {
    sample_rate_hz: u32,
    filter_hz: Option<u32>,
    delay_ms: Option<u32>,
    mode: DemodMode,
    frequency_hz: u64,
    frames_per_second: u32,
    waterfall: bool,
}

impl Receiver {
    pub(crate) fn of(defaults: &Defaults, waterfall: bool) -> Self {
        let listen = &defaults.listen;
        Self {
            sample_rate_hz: listen.sample_rate.hz(),
            filter_hz: listen.filter.map(messages::TunerBandwidth::hz),
            delay_ms: listen.delay.map(messages::CaptureDelay::ms),
            mode: listen.mode,
            frequency_hz: listen.frequency.hz(),
            frames_per_second: defaults.frame_rate.per_second(),
            waterfall,
        }
    }
}

/// The processor time all the program's threads have used, from `/proc`.
pub(crate) fn cpu_time() -> Option<Duration> {
    cpu_time_in(&fs::read_to_string("/proc/self/stat").ok()?)
}

fn cpu_time_in(stat: &str) -> Option<Duration> {
    // The program's name is in brackets and may hold spaces, so count from after it.
    let (_, rest) = stat.rsplit_once(')')?;
    let mut fields = rest.split_whitespace().skip(11);
    let user: u64 = fields.next()?.parse().ok()?;
    let system: u64 = fields.next()?.parse().ok()?;
    Some(Duration::from_millis(
        (user + system) * 1_000 / TICKS_PER_SECOND,
    ))
}

/// The line of a file that starts with `key`, without the key, separator and quotes.
fn field(path: &str, key: &str) -> Option<String> {
    let text = fs::read_to_string(path).ok()?;
    let line = text.lines().find(|line| line.starts_with(key))?;
    let value = line[key.len()..].trim_start_matches([' ', '\t', ':', '=']);
    Some(value.trim_matches('"').to_owned())
}

fn text(path: &str) -> Option<String> {
    let text = fs::read_to_string(path).ok()?;
    Some(text.trim_matches(['\0', '\n', ' ']).to_owned())
}

/// The machine, as far as it can say for itself.
fn machine() -> String {
    let unknown = || "unknown".to_owned();
    let os = field("/etc/os-release", "PRETTY_NAME").unwrap_or_else(|| std::env::consts::OS.into());
    let kernel = text("/proc/sys/kernel/osrelease").unwrap_or_else(unknown);
    // A Raspberry Pi names its board here, and has no "model name" for its processor.
    let board = text("/proc/device-tree/model");
    let processor = field("/proc/cpuinfo", "model name")
        .or(board)
        .unwrap_or_else(unknown);
    let session = std::env::var("XDG_SESSION_TYPE").unwrap_or_else(|_| unknown());
    format!(
        "{os}, kernel {kernel}, {}\nProcessor: {processor}, {} threads\nGraphics session: {session}",
        std::env::consts::ARCH,
        cores(),
    )
}

fn cores() -> usize {
    std::thread::available_parallelism().map_or(1, std::num::NonZero::get)
}

/// The record as text.
fn render(report: &ui::Report, opened: &Opened, receiver: &Receiver, machine: &str) -> String {
    let seconds = report.measured.as_secs_f64();
    let (begin, end) = (report.begin, report.end);
    let demod_lost = end.demod_lost.saturating_sub(begin.demod_lost);
    let audio_dropped = end.audio_dropped.saturating_sub(begin.audio_dropped);
    let counted = end
        .since_start
        .saturating_sub(begin.since_start)
        .as_secs_f64();
    let expected = f64::from(receiver.sample_rate_hz) * counted;
    let arrived = if expected > 0.0 {
        end.captured.saturating_sub(begin.captured) as f64 / expected
    } else {
        0.0
    };
    let cpu = report.cpu.map_or_else(
        || "not measured on this system".to_owned(),
        |used| {
            let one = used.as_secs_f64() / seconds * 100.0;
            format!(
                "{one:.1}% of one core, {:.1}% of all {}",
                one / cores() as f64,
                cores()
            )
        },
    );
    // A gap in a settled run means the audio was not made in time.
    let gaps = end.underruns.saturating_sub(begin.underruns);
    let nothing_lost =
        demod_lost == 0 && audio_dropped == 0 && gaps == 0 && arrived >= ARRIVED_ENOUGH;
    let mut out = String::new();
    let mut line = |text: String| {
        // Writing to a `String` cannot fail.
        let _ = writeln!(out, "{text}");
    };
    line(format!(
        "RustySDR {} measurement",
        env!("CARGO_PKG_VERSION")
    ));
    if cfg!(debug_assertions) {
        line("DEBUG BUILD: these figures do not count. Use cargo run --release.".to_owned());
    }
    line(machine.to_owned());
    line(format!(
        "Renderer: slint software; window {}x{}{}",
        report.window.0,
        report.window.1,
        if report.maximized { ", maximized" } else { "" }
    ));
    line(format!(
        "Radio: {}, tuner {}",
        opened.radio.as_deref().unwrap_or("unknown"),
        opened.tuner.unwrap_or("unknown")
    ));
    line(format!(
        "Sound: {}",
        opened.audio.as_deref().unwrap_or("unknown")
    ));
    line(format!(
        "Receiver: {:.3} MHz, {} S/s, filter {}, {:?}, {} frames/s asked, waterfall {}",
        receiver.frequency_hz as f64 / 1e6,
        receiver.sample_rate_hz,
        receiver
            .filter_hz
            .map_or_else(|| "auto".to_owned(), |hz| format!("{hz} Hz")),
        receiver.mode,
        receiver.frames_per_second,
        if receiver.waterfall {
            "shown"
        } else {
            "hidden"
        },
    ));
    line(format!(
        "Waterfall drawing: {}",
        match report.drawing {
            ui::Drawing::Everything => "everything at each update",
            ui::Drawing::NewRows => "only new rows coloured",
            ui::Drawing::Mixed => "mixed (changed during the run)",
        }
    ));
    line(format!(
        "Delay: {}",
        receiver
            .delay_ms
            .map_or_else(|| "none".to_owned(), |ms| format!("{ms} ms"))
    ));
    line(format!("Measured for {seconds:.1} s"));
    line(format!("Processor use: {cpu}"));
    line(format!(
        "Pictures: {:.1} a second, slowest second {:.1}, longest stretch at 5 or more {} s",
        report.pictures as f64 / seconds,
        report.lowest_per_second,
        report.longest_at_five
    ));
    line(format!(
        "Drawing one: mean {:.1} ms, worst {:.1} ms",
        report.draw_mean.as_secs_f64() * 1e3,
        report.draw_max.as_secs_f64() * 1e3
    ));
    line(format!(
        "Radio samples arriving: {:.1}% of the rate",
        arrived * 100.0
    ));
    line(format!(
        "Lost by the demodulator: {demod_lost}; audio dropped: {audio_dropped}; lost by the \
         spectrum (allowed): {}",
        end.spectrum_lost.saturating_sub(begin.spectrum_lost)
    ));
    line(format!(
        "Sound gaps: {gaps} while measuring, {} since Start",
        end.underruns
    ));
    line(format!(
        "Nothing lost on the way to the sound: {}",
        if nothing_lost { "yes" } else { "NO" }
    ));
    if let Some(error) = &report.error {
        line(format!("The receiver reported: {error}"));
    }
    out
}

/// Print and log a finished run.
///
/// # Errors
///
/// Returns an error if the run did not last as long as asked.
pub(crate) fn report(report: &ui::Report, opened: &Opened, receiver: &Receiver) -> Result<()> {
    if !report.complete {
        let why = report.error.clone().unwrap_or_else(|| {
            "No complete run: the window was closed early, or no spectrum arrived.".to_owned()
        });
        bail!("nothing was measured. {why}");
    }
    let record = render(report, opened, receiver, &machine());
    tracing::info!(event = "measurement", %record, "measured run");
    println!("\n{record}\nAlso say: did it look smooth, and did it sound clean?");
    Ok(())
}

#[cfg(test)]
mod tests {
    use messages::Counts;

    use super::*;

    #[test]
    fn processor_time_is_read_past_a_name_with_spaces_and_brackets() {
        let stat = "12 (a b) c) S 1 2 3 4 5 6 7 8 9 10 250 50 0 0 20 0";
        assert_eq!(cpu_time_in(stat), Some(Duration::from_secs(3)));
        assert_eq!(cpu_time_in("nonsense"), None);
    }

    #[test]
    fn the_record_judges_losses_and_gives_processor_use() {
        let receiver = Receiver {
            sample_rate_hz: 1_000,
            filter_hz: None,
            delay_ms: None,
            mode: DemodMode::FmWide,
            frequency_hz: 100_000_000,
            frames_per_second: 30,
            waterfall: true,
        };
        let counts = |seconds: u64, captured| Counts {
            since_start: Duration::from_secs(seconds),
            captured,
            ..Counts::default()
        };
        let mut report = ui::Report {
            complete: true,
            measured: Duration::from_secs(10),
            cpu: Some(Duration::from_secs(5)),
            pictures: 300,
            begin: counts(5, 5_000),
            end: counts(15, 15_000),
            ..ui::Report::default()
        };
        let good = render(&report, &Opened::default(), &receiver, "a machine");
        assert!(good.contains("50.0% of one core"), "{good}");
        assert!(good.contains("30.0 a second"), "{good}");
        assert!(good.contains("everything at each update"), "{good}");
        assert!(good.contains("Delay: none"), "{good}");
        assert!(good.contains("sound: yes"), "{good}");

        // A tenth of the samples never came from the radio.
        report.end.captured = 14_000;
        let short = render(&report, &Opened::default(), &receiver, "a machine");
        assert!(short.contains("90.0% of the rate"), "{short}");
        assert!(short.contains("sound: NO"), "{short}");

        // Everything arrived, but the sound ran out once.
        report.end.captured = 15_000;
        report.end.underruns = 1;
        let gappy = render(&report, &Opened::default(), &receiver, "a machine");
        assert!(gappy.contains("sound: NO"), "{gappy}");
    }
}
