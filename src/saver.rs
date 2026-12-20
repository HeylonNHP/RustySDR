//! Writes the settings the window reports into the config, on a thread of its own.
//!
//! Dragging a slider or an edge reports many values. They are gathered until the changes stop for
//! a moment, and only the newest of each is written.

use std::mem::discriminant;
use std::path::PathBuf;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use flume::{Receiver, RecvTimeoutError, Sender};
use messages::{
    CaptureDelay, DemodMode, DeviceSettings, Event, NoiseMethod, TunerBandwidth, VfoSettings,
};
use settings::SessionConfig;
use settings::store::{Setting, save_settings};
use settings::{
    SavedCut, SavedNoiseBlanking, SavedNoiseMethod, SavedNoiseReduction, SavedTail, SavedTone,
};
use ui::Saved;

use crate::names::{
    agc_speed_name, am_detector_name, de_emphasis_name, direct_sampling_name, mode_name,
    recording_format_name, stereo_name,
};

/// How long without a change before writing.
const QUIET: Duration = Duration::from_millis(500);
/// The longest a change waits, however busy it is. A scan that retunes every few milliseconds
/// never goes quiet, and its settings would otherwise be written only when it ended.
const LONGEST_WAIT: Duration = Duration::from_secs(5);

/// The writer thread. Dropping it without [`finish`](Self::finish) may lose the last changes.
pub(crate) struct Saver {
    thread: JoinHandle<()>,
    stop: Sender<()>,
}

impl Saver {
    /// Start writing what arrives on `changes` into the config in `dir`. A failure is logged
    /// and sent to `events` for the user to see.
    pub(crate) fn spawn(
        dir: PathBuf,
        changes: Receiver<Saved>,
        events: Sender<Event>,
    ) -> std::io::Result<Self> {
        let (stop, stopped) = flume::bounded(1);
        let span = tracing::Span::current();
        let thread = std::thread::Builder::new()
            .name("settings".into())
            .spawn(move || {
                let _entered = span.enter();
                run(&changes, &stopped, |waiting| {
                    if let Err(error) = save_settings(&dir, waiting) {
                        tracing::error!(event = "config_save_failed", %error);
                        // The window may already be closed.
                        let _ = events.send(Event::Error(format!(
                            "Could not save the settings: {error}."
                        )));
                    } else {
                        tracing::info!(event = "config_saved", settings = ?waiting);
                    }
                });
            })?;
        Ok(Self { thread, stop })
    }

    /// Write what is still waiting and end the thread.
    pub(crate) fn finish(self) {
        let _ = self.stop.send(());
        if self.thread.join().is_err() {
            tracing::error!(event = "settings_writer_panicked", "settings may be lost");
        }
    }
}

fn run(changes: &Receiver<Saved>, stopped: &Receiver<()>, mut write: impl FnMut(&[Setting])) {
    let mut waiting: Vec<Setting> = Vec::new();
    // Once asked to end it stays asked: the question is only in the channel once.
    let mut finishing = false;
    // When the oldest change now waiting arrived.
    let mut since: Option<Instant> = None;
    loop {
        finishing |= !matches!(stopped.try_recv(), Err(flume::TryRecvError::Empty));
        match changes.recv_timeout(QUIET) {
            Ok(change) => {
                keep(&mut waiting, setting(change));
                let first = *since.get_or_insert_with(Instant::now);
                if first.elapsed() >= LONGEST_WAIT {
                    write(&waiting);
                    waiting.clear();
                    since = None;
                }
            },
            Err(error) => {
                if !waiting.is_empty() {
                    write(&waiting);
                    waiting.clear();
                }
                since = None;
                // Asked to end before this last, empty wait; or nothing more can arrive.
                if finishing || error == RecvTimeoutError::Disconnected {
                    return;
                }
            },
        }
    }
}

/// Add a change, in place of an older one of the same setting.
fn keep(waiting: &mut Vec<Setting>, mut new: Setting) {
    match waiting
        .iter_mut()
        .find(|old| discriminant(*old) == discriminant(&new))
    {
        Some(old) => {
            // What the newer one does not know is not forgotten.
            if let (Setting::Session(old), Setting::Session(new)) = (&*old, &mut new) {
                new.wide_width_hz = new.wide_width_hz.or(old.wide_width_hz);
                new.narrow_width_hz = new.narrow_width_hz.or(old.narrow_width_hz);
                new.am_width_hz = new.am_width_hz.or(old.am_width_hz);
                new.tone_fm_w = new.tone_fm_w.or(old.tone_fm_w);
                new.tone_fm_n = new.tone_fm_n.or(old.tone_fm_n);
                new.tone_am = new.tone_am.or(old.tone_am);
                new.tone_usb = new.tone_usb.or(old.tone_usb);
                new.tone_lsb = new.tone_lsb.or(old.tone_lsb);
                new.nr_fm_n = new.nr_fm_n.or(old.nr_fm_n);
                new.nr_am = new.nr_am.or(old.nr_am);
                new.nr_usb = new.nr_usb.or(old.nr_usb);
                new.nr_lsb = new.nr_lsb.or(old.nr_lsb);
                new.cut_fm_w = new.cut_fm_w.or(old.cut_fm_w);
                new.cut_fm_n = new.cut_fm_n.or(old.cut_fm_n);
                new.cut_am = new.cut_am.or(old.cut_am);
                new.cut_usb = new.cut_usb.or(old.cut_usb);
                new.cut_lsb = new.cut_lsb.or(old.cut_lsb);
                new.tail_fm_w = new.tail_fm_w.or(old.tail_fm_w);
                new.tail_fm_n = new.tail_fm_n.or(old.tail_fm_n);
                new.tail_am = new.tail_am.or(old.tail_am);
                new.tail_usb = new.tail_usb.or(old.tail_usb);
                new.tail_lsb = new.tail_lsb.or(old.tail_lsb);
                new.ssb_width_hz = new.ssb_width_hz.or(old.ssb_width_hz);
                new.ssb_agc = new.ssb_agc.take().or_else(|| old.ssb_agc.clone());
                new.am_detector = new.am_detector.take().or_else(|| old.am_detector.clone());
                new.click_suppressor = new.click_suppressor.or(old.click_suppressor);
                new.nb = new.nb.or(old.nb);
                new.stereo = new.stereo.take().or_else(|| old.stereo.clone());
                new.stereo_threshold_db = new.stereo_threshold_db.or(old.stereo_threshold_db);
                new.gain_db = new.gain_db.or(old.gain_db);
            }
            *old = new;
        },
        None => waiting.push(new),
    }
}

fn setting(saved: Saved) -> Setting {
    match saved {
        Saved::FrameRate(rate) => Setting::FrameRate(rate.per_second()),
        Saved::FftSize(size) => Setting::FftSize(size.bins()),
        Saved::SampleRate(rate) => Setting::SampleRate(rate.hz()),
        Saved::CaptureDelay(delay) => Setting::CaptureDelayMs(delay.map_or(0, CaptureDelay::ms)),
        Saved::TunerBandwidth(width) => {
            Setting::TunerBandwidth(width.map_or(0, TunerBandwidth::hz))
        },
        Saved::ColorMap(name) => Setting::ColorMap(name.to_owned()),
        Saved::AutomaticRange(on) => Setting::AutomaticRange(on),
        Saved::NewRowsOnly(on) => Setting::NewRowsOnly(on),
        Saved::FloorDb(db) => Setting::FloorDb(f64::from(db.round())),
        Saved::RangeDb(db) => Setting::RangeDb(f64::from(db.round())),
        Saved::AutoRangeDb(db) => Setting::AutoRangeDb(f64::from(db.round())),
        Saved::WindowSize { width, height } => Setting::WindowSize { width, height },
        Saved::Maximized(on) => Setting::Maximized(on),
        Saved::PanelShown(on) => Setting::PanelShown(on),
        Saved::PanelOnRight(on) => Setting::PanelOnRight(on),
        Saved::PanelWidth(width) => Setting::PanelWidth(width),
        Saved::PlotPercent(percent) => Setting::PlotPercent(percent),
        Saved::RecordingFolder(folder) => {
            Setting::RecordingFolder(folder.to_string_lossy().into_owned())
        },
        Saved::RecordingFormat(format) => {
            Setting::RecordingFormat(recording_format_name(format).to_owned())
        },
        Saved::RecordingRate(rate) => Setting::RecordingRate(rate.hz()),
        Saved::RecordingStereo(on) => Setting::RecordingStereo(on),
        Saved::RecordingSkipSilence(on) => Setting::RecordingSkipSilence(on),
        Saved::RecordingFlacLevel(level) => Setting::RecordingFlacLevel(level.level()),
        Saved::FoldedSections(names) => {
            Setting::FoldedSections(names.into_iter().map(str::to_owned).collect())
        },
        Saved::Scanner(saved) => Setting::Scanner(Box::new(settings::ScannerConfig {
            range: saved.range,
            from: saved.from,
            to: saved.to,
            threshold_db: f64::from(saved.threshold_db),
            settle_ms: saved.settle_ms,
            resume_s: saved.resume_s,
            hold_s: saved.hold_s,
            excluded_hz: saved.excluded_hz,
        })),
        Saved::ScannerChannels(csv) => Setting::ScannerChannels(csv),
        Saved::Tuned { device, vfo } => Setting::Session(Box::new(session(device, vfo))),
    }
}

/// The receiver's settings as the config holds them.
fn session(device: DeviceSettings, vfo: VfoSettings) -> SessionConfig {
    // Only the current mode's is known; the others stay as the file has them.
    let tone_if = |mode| {
        (vfo.mode == mode).then(|| SavedTone {
            on: vfo.tone.on,
            db: i64::from(vfo.tone.db()),
        })
    };
    let nr_if = |mode| {
        (vfo.mode == mode).then(|| SavedNoiseReduction {
            on: vfo.noise_reduction.on,
            db: i64::from(vfo.noise_reduction.db()),
            method: match vfo.noise_reduction.method() {
                NoiseMethod::Spectral => SavedNoiseMethod::Spectral,
                NoiseMethod::Neural => SavedNoiseMethod::Neural,
            },
        })
    };
    let cut_if = |mode| {
        (vfo.mode == mode).then_some(SavedCut {
            high_pass: vfo.cut.high_pass,
            low_pass: vfo.cut.low_pass,
        })
    };
    let tail_if = |mode| {
        (vfo.mode == mode).then(|| SavedTail {
            on: vfo.zero_tail.on,
            hold_ms: i64::from(vfo.zero_tail.hold_ms()),
            margin_ms: Some(i64::from(vfo.zero_tail.margin_ms())),
        })
    };
    // Two or three places are plenty, and keep the file readable.
    let tidy = |value: f32, scale: f64| (f64::from(value) * scale).round() / scale;
    SessionConfig {
        frequency_hz: Some(vfo.frequency.hz()),
        center_hz: Some(device.center.hz()),
        mode: Some(mode_name(vfo.mode).to_owned()),
        wide_width_hz: (vfo.mode == DemodMode::FmWide).then(|| vfo.channel_width.hz()),
        narrow_width_hz: (vfo.mode == DemodMode::FmNarrow).then(|| vfo.channel_width.hz()),
        am_width_hz: (vfo.mode == DemodMode::Am).then(|| vfo.channel_width.hz()),
        am_detector: Some(am_detector_name(vfo.am_detector).to_owned()),
        stereo: Some(stereo_name(vfo.stereo).to_owned()),
        stereo_threshold_db: Some(i64::from(vfo.stereo_threshold.db())),
        click_suppressor: Some(vfo.click_suppressor),
        nb: Some(SavedNoiseBlanking {
            on: vfo.noise_blanking.on,
            times: i64::from(vfo.noise_blanking.times()),
        }),
        tone_fm_w: tone_if(DemodMode::FmWide),
        tone_fm_n: tone_if(DemodMode::FmNarrow),
        tone_am: tone_if(DemodMode::Am),
        tone_usb: tone_if(DemodMode::SsbUpper),
        tone_lsb: tone_if(DemodMode::SsbLower),
        nr_fm_n: nr_if(DemodMode::FmNarrow),
        nr_am: nr_if(DemodMode::Am),
        nr_usb: nr_if(DemodMode::SsbUpper),
        nr_lsb: nr_if(DemodMode::SsbLower),
        cut_fm_w: cut_if(DemodMode::FmWide),
        cut_fm_n: cut_if(DemodMode::FmNarrow),
        cut_am: cut_if(DemodMode::Am),
        cut_usb: cut_if(DemodMode::SsbUpper),
        cut_lsb: cut_if(DemodMode::SsbLower),
        tail_fm_w: tail_if(DemodMode::FmWide),
        tail_fm_n: tail_if(DemodMode::FmNarrow),
        tail_am: tail_if(DemodMode::Am),
        tail_usb: tail_if(DemodMode::SsbUpper),
        tail_lsb: tail_if(DemodMode::SsbLower),
        ssb_width_hz: vfo.mode.is_ssb().then(|| vfo.channel_width.hz()),
        ssb_agc: Some(agc_speed_name(vfo.agc_speed).to_owned()),
        de_emphasis: Some(de_emphasis_name(vfo.de_emphasis).to_owned()),
        gain_db: device.gain.map(|gain| (gain.db() * 10.0).round() / 10.0),
        tuner_agc: Some(device.tuner_agc),
        rtl_agc: Some(device.rtl_agc),
        dc_block: Some(device.dc_block),
        ppm: Some(i64::from(device.hardware.correction.ppm())),
        direct_sampling: Some(direct_sampling_name(device.hardware.direct_sampling).to_owned()),
        offset_tuning: Some(device.hardware.offset_tuning),
        bias_tee: Some(device.hardware.bias_tee),
        squelch_on: Some(vfo.squelch.is_some()),
        squelch_db: Some(tidy(vfo.squelch_threshold.db(), 10.0)),
        volume: Some(tidy(vfo.volume.level(), 1_000.0)),
        muted: Some(vfo.muted),
    }
}

#[cfg(test)]
mod tests;
