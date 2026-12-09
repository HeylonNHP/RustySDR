//! The spectrum worker: a thread that turns its own fan-out consumer into spectrum frames.
//!
//! It is separate from the demodulation worker so that a slow transform or a slow display can
//! never delay the audio. It is allowed to fall behind: the fan-out then drops samples for it
//! alone, and a frame nobody is ready to take is dropped too. Both are counted. See
//! `docs/DSP_ARCH_DECISIONS.md`, "Threading".

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::thread::JoinHandle;
use std::time::Duration;

use messages::{FrameRate, Frequency, SampleRate, SpectrumFrame};
use num_complex::Complex32;
use thiserror::Error;

use super::{SpectrumAnalyzer, SpectrumError, Window};
use crate::device::BLOCK_SAMPLES;
use crate::fanout::Consumer;

/// How long the worker sleeps when its consumer has nothing for it.
const IDLE: Duration = Duration::from_millis(1);

/// What the spectrum is made with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SpectrumSettings {
    pub fft_size: usize,
    pub window: Window,
    pub sample_rate: SampleRate,
    pub frame_rate: FrameRate,
    /// The radio's centre frequency, to label the frames.
    pub center: Frequency,
}

#[derive(Debug, Error)]
pub enum SpectrumWorkerError {
    #[error(transparent)]
    Spectrum(#[from] SpectrumError),
    #[error("could not start the spectrum thread")]
    Thread(#[source] std::io::Error),
}

/// What the worker has done so far.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SpectrumStats {
    /// Frames made and taken.
    pub frames: u64,
    /// Frames made that nobody was ready to take.
    pub frames_dropped: u64,
    /// Radio samples the fan-out dropped for this consumer. Allowed: only the display suffers.
    pub samples_lost: u64,
}

#[derive(Debug, Default)]
struct SharedStats {
    frames: AtomicU64,
    frames_dropped: AtomicU64,
    samples_lost: AtomicU64,
}

enum Control {
    FrameRate(FrameRate),
    FftSize(usize),
    Center(Frequency),
}

/// A running spectrum thread.
#[derive(Debug)]
pub struct SpectrumWorker {
    settings: SpectrumSettings,
    control: flume::Sender<Control>,
    stop: Arc<AtomicBool>,
    stats: Arc<SharedStats>,
    thread: Option<JoinHandle<()>>,
}

impl SpectrumWorker {
    /// Start a worker reading `consumer`. Each frame goes to `deliver`, which says whether it
    /// took it; it runs on the worker's thread, so it should not wait long.
    ///
    /// # Errors
    ///
    /// Returns [`SpectrumWorkerError`] for an unusable FFT size or a thread that cannot start.
    pub fn spawn(
        consumer: Consumer,
        settings: SpectrumSettings,
        deliver: impl FnMut(SpectrumFrame) -> bool + Send + 'static,
    ) -> Result<Self, SpectrumWorkerError> {
        let analyzer = SpectrumAnalyzer::new(
            settings.fft_size,
            settings.window,
            settings.sample_rate,
            settings.frame_rate,
        )?;
        let (control, commands) = flume::unbounded();
        let stop = Arc::new(AtomicBool::new(false));
        let stats = Arc::new(SharedStats::default());
        let thread = std::thread::Builder::new()
            .name("spectrum".into())
            .spawn({
                let stop = Arc::clone(&stop);
                let stats = Arc::clone(&stats);
                let span = tracing::Span::current();
                move || {
                    let _entered = span.enter();
                    run(
                        consumer, analyzer, settings, deliver, &commands, &stop, &stats,
                    );
                }
            })
            .map_err(SpectrumWorkerError::Thread)?;
        Ok(Self {
            settings,
            control,
            stop,
            stats,
            thread: Some(thread),
        })
    }

    pub fn settings(&self) -> SpectrumSettings {
        self.settings
    }

    pub fn set_frame_rate(&mut self, frame_rate: FrameRate) {
        self.settings.frame_rate = frame_rate;
        // The channel is only closed if the thread has died, which `stop` reports.
        let _ = self.control.send(Control::FrameRate(frame_rate));
    }

    /// Make the spectrum with a different number of bins from now on. The frame being gathered
    /// is lost. A size the analyser cannot use is logged, and the old one kept.
    pub fn set_fft_size(&mut self, fft_size: usize) {
        self.settings.fft_size = fft_size;
        let _ = self.control.send(Control::FftSize(fft_size));
    }

    /// The radio has been retuned: label the frames from now on with `center`. A frame being
    /// gathered at that moment may mix the old and new signals.
    pub fn set_center(&mut self, center: Frequency) {
        self.settings.center = center;
        let _ = self.control.send(Control::Center(center));
    }

    pub fn stats(&self) -> SpectrumStats {
        SpectrumStats {
            frames: self.stats.frames.load(Ordering::Relaxed),
            frames_dropped: self.stats.frames_dropped.load(Ordering::Relaxed),
            samples_lost: self.stats.samples_lost.load(Ordering::Relaxed),
        }
    }

    /// Stop the thread and wait for it. Returns what it did.
    pub fn stop(mut self) -> SpectrumStats {
        self.shut_down();
        self.stats()
    }

    fn shut_down(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take()
            && thread.join().is_err()
        {
            tracing::error!(
                event = "spectrum_worker_panicked",
                "the spectrum thread panicked"
            );
        }
    }
}

impl Drop for SpectrumWorker {
    fn drop(&mut self) {
        self.shut_down();
    }
}

fn run(
    mut consumer: Consumer,
    mut analyzer: SpectrumAnalyzer,
    settings: SpectrumSettings,
    mut deliver: impl FnMut(SpectrumFrame) -> bool,
    commands: &flume::Receiver<Control>,
    stop: &AtomicBool,
    stats: &SharedStats,
) {
    tracing::info!(
        event = "spectrum_worker_started",
        consumer_id = consumer.id().0,
        fft_size = settings.fft_size,
        frame_rate = settings.frame_rate.per_second(),
        "making the spectrum",
    );
    let mut input = vec![Complex32::default(); BLOCK_SAMPLES];
    let mut center = settings.center;
    let mut frame_rate = settings.frame_rate;
    while !stop.load(Ordering::Relaxed) {
        while let Ok(command) = commands.try_recv() {
            match command {
                Control::FrameRate(new) => {
                    frame_rate = new;
                    analyzer.set_frame_rate(settings.sample_rate, new);
                },
                Control::FftSize(size) => {
                    match SpectrumAnalyzer::new(
                        size,
                        settings.window,
                        settings.sample_rate,
                        frame_rate,
                    ) {
                        Ok(new) => {
                            analyzer = new;
                            tracing::info!(
                                event = "spectrum_fft_size_changed",
                                fft_size = size,
                                "the spectrum has a new FFT size"
                            );
                        },
                        Err(error) => tracing::warn!(
                            event = "spectrum_fft_size_refused",
                            fft_size = size,
                            %error,
                            "keeping the old FFT size"
                        ),
                    }
                },
                Control::Center(new) => center = new,
            }
        }
        stats
            .samples_lost
            .store(consumer.samples_lost(), Ordering::Relaxed);
        let read = consumer.read(&mut input);
        if read == 0 {
            std::thread::sleep(IDLE);
            continue;
        }
        analyzer.push(&input[..read], |bins| {
            let taken = deliver(SpectrumFrame {
                center,
                span: settings.sample_rate,
                bins_db: bins.to_vec(),
            });
            let counter = if taken {
                &stats.frames
            } else {
                &stats.frames_dropped
            };
            counter.fetch_add(1, Ordering::Relaxed);
        });
    }
    stats
        .samples_lost
        .store(consumer.samples_lost(), Ordering::Relaxed);
    tracing::info!(
        event = "spectrum_worker_stopped",
        frames = stats.frames.load(Ordering::Relaxed),
        frames_dropped = stats.frames_dropped.load(Ordering::Relaxed),
        samples_lost = stats.samples_lost.load(Ordering::Relaxed),
        "stopped",
    );
}
