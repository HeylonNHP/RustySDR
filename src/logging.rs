//! Logging: a rolling NDJSON file, a quiet terminal, and a level that can change at run time.
//!
//! The design is in `docs/LOGGING_PLAN.md`; the answers that settle its open questions are in
//! `docs/MVP_PLAN.md`, step 3b.
//!
//! - The file `<log dir>/rustysdr.<hour>.ndjson` always gets JSON, one object per line, with the
//!   session's `trace_id` on every line written inside the session span. It keeps the newest
//!   [`LOG_FILES_KEPT`] hourly files.
//! - The terminal gets human-readable lines at WARN and above unless a level is asked for.
//! - The file's level can be raised to at least DEBUG and put back while the program runs. `SIGUSR1` does
//!   that on Unix; on Windows the window's verbosity control will (docs/DSP_ARCH_DECISIONS.md, step 7e).

use std::hash::{BuildHasher, Hasher, RandomState};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::{Context, Result, bail};
use tracing::Span;
use tracing::level_filters::{LevelFilter, STATIC_MAX_LEVEL};
use tracing_appender::non_blocking::WorkerGuard;
use tracing_appender::rolling::{RollingFileAppender, Rotation};
use tracing_error::{ErrorLayer, SpanTrace};
use tracing_subscriber::{EnvFilter, Layer, fmt, prelude::*, reload};

/// Hourly files kept before the oldest is deleted: about two days.
const LOG_FILES_KEPT: usize = 48;
const FILE_PREFIX: &str = "rustysdr";
const FILE_SUFFIX: &str = "ndjson";
/// The file's level when none is asked for.
const FILE_DEFAULT: &str = "info";
/// The terminal's level when none is asked for.
const STDERR_DEFAULT: &str = "warn";
/// The file's level while verbose logging is on.
const VERBOSE: &str = "debug";

type ReloadFilter = Box<dyn Fn(EnvFilter) -> Result<(), reload::Error> + Send + Sync>;

/// What the verbosity toggle needs; shared with the signal thread.
struct Inner {
    /// Swaps the file's filter. `None` when there is no log file.
    reload: Option<ReloadFilter>,
    /// The file's level when verbose logging is off.
    baseline: String,
    verbose: AtomicBool,
    trace_id: String,
}

/// Keeps the log file's writer thread alive. Dropping it flushes what is buffered.
pub(crate) struct Logging {
    inner: Arc<Inner>,
    _guard: Option<WorkerGuard>,
}

/// Switches verbose logging while the program runs.
#[derive(Clone)]
pub(crate) struct Toggle(Arc<Inner>);

impl Toggle {
    pub(crate) fn is_on(&self) -> bool {
        self.0.verbose.load(Ordering::Relaxed)
    }

    pub(crate) fn set(&self, on: bool) -> Result<()> {
        self.0.set_verbose(on)
    }

    /// Whether this build compiles debug lines out, so that verbose adds little.
    pub(crate) fn limited() -> bool {
        STATIC_MAX_LEVEL < tracing::Level::DEBUG
    }
}

/// A subscriber that is built but not yet installed.
struct Built {
    subscriber: Box<dyn tracing::Subscriber + Send + Sync>,
    logging: Logging,
    /// Why there is no log file, if there is none.
    file_error: Option<anyhow::Error>,
}

impl Logging {
    /// Install the subscriber for the whole process.
    ///
    /// `level` is a `--log-level` value (an `EnvFilter` directive). It wins over `RUST_LOG`, and
    /// sets both the file and the terminal. A log file that cannot be opened is reported and the
    /// program carries on with the terminal only.
    pub(crate) fn init(log_dir: &Path, level: Option<&str>) -> Result<Self> {
        let Built {
            subscriber,
            logging,
            file_error,
        } = build(log_dir, level)?;
        tracing::subscriber::set_global_default(subscriber)
            .context("installing the log subscriber")?;
        if let Some(error) = file_error {
            tracing::warn!(
                event = "log_file_unavailable",
                log_dir = %log_dir.display(),
                error = %format!("{error:#}"),
                "logging to the terminal only",
            );
        }
        Ok(logging)
    }

    /// The root span of the run. Every thread should enter it so its lines carry the `trace_id`.
    pub(crate) fn session_span(&self) -> Span {
        tracing::info_span!(
            "session",
            trace_id = %self.inner.trace_id,
            version = env!("CARGO_PKG_VERSION"),
        )
    }

    /// The switch for the window to use.
    pub(crate) fn toggle(&self) -> Toggle {
        Toggle(Arc::clone(&self.inner))
    }

    /// On Unix, let `SIGUSR1` flip verbose logging, as the window's switch does.
    #[cfg(unix)]
    pub(crate) fn spawn_signal_toggle(&self, session: &Span) -> Result<()> {
        use signal_hook::consts::SIGUSR1;
        use signal_hook::iterator::Signals;

        let mut signals = Signals::new([SIGUSR1]).context("listening for SIGUSR1")?;
        let inner = Arc::clone(&self.inner);
        let session = session.clone();
        std::thread::Builder::new()
            .name("log-signal".into())
            .spawn(move || {
                let _entered = session.enter();
                for _ in signals.forever() {
                    let on = !inner.verbose.load(Ordering::Relaxed);
                    if let Err(error) = inner.set_verbose(on) {
                        tracing::warn!(
                            event = "log_verbosity_change_failed",
                            error = %format!("{error:#}"),
                            "could not change the log level",
                        );
                    }
                }
            })
            .context("starting the SIGUSR1 thread")?;
        Ok(())
    }
}

impl Inner {
    /// Put the file's level back to the baseline, or up to [`VERBOSE`].
    fn set_verbose(&self, on: bool) -> Result<()> {
        let Some(reload) = &self.reload else {
            bail!("there is no log file to change the level of");
        };
        let directive = if on {
            verbose_directive(&self.baseline)
        } else {
            self.baseline.clone()
        };
        let directive = directive.as_str();
        let filter = EnvFilter::try_new(directive)
            .with_context(|| format!("the log level \"{directive}\""))?;
        // Log the change at INFO on whichever side keeps it visible: after the switch to verbose,
        // before the switch back to a baseline that might be stricter than INFO.
        let announce = || {
            tracing::info!(
                event = "log_verbosity_changed",
                verbose = on,
                directive,
                static_max_level = %STATIC_MAX_LEVEL,
                "log verbosity changed",
            );
        };
        if on {
            reload(filter).context("changing the log level")?;
            announce();
        } else {
            announce();
            reload(filter).context("changing the log level")?;
        }
        self.verbose.store(on, Ordering::Relaxed);
        Ok(())
    }
}

/// The filter for verbose mode: [`VERBOSE`] for everything, but whatever `baseline` already
/// traces stays traced.
fn verbose_directive(baseline: &str) -> String {
    let mut all = VERBOSE;
    let mut traced = Vec::new();
    for part in baseline.split(',').map(str::trim) {
        if matches!(part.parse(), Ok(LevelFilter::TRACE)) {
            all = "trace";
            continue;
        }
        let traces = match part.rsplit_once('=') {
            Some((_, level)) => level.is_empty() || matches!(level.parse(), Ok(LevelFilter::TRACE)),
            // A target or span named without a level is traced. A level on its own is not.
            None => !part.is_empty() && part.parse::<LevelFilter>().is_err(),
        };
        if traces {
            traced.push(part);
        }
    }
    std::iter::once(all)
        .chain(traced)
        .collect::<Vec<_>>()
        .join(",")
}

/// Log a fatal error with the fields `docs/LOGGING_PLAN.md` section 5 asks for, and the span trace.
pub(crate) fn report_fatal(error: &anyhow::Error) {
    let sources = error
        .chain()
        .skip(1)
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join(" <- ");
    tracing::error!(
        event = "fatal_error",
        error.kind = "StartupFailure",
        error.message = %error,
        error.source = %sources,
        error.backtrace = %error.backtrace(),
        error.span_trace = %SpanTrace::capture(),
        "the program stopped",
    );
}

/// Render a fatal error for the user on the terminal.
pub(crate) fn render_fatal(error: &anyhow::Error) -> String {
    format!("{:?}", miette::Report::msg(format!("{error:#}")))
}

fn build(log_dir: &Path, level: Option<&str>) -> Result<Built> {
    let requested = level
        .map(str::to_owned)
        .or_else(|| std::env::var("RUST_LOG").ok().filter(|v| !v.is_empty()));
    let file_directive = requested.clone().unwrap_or_else(|| FILE_DEFAULT.into());
    let stderr_directive = requested.unwrap_or_else(|| STDERR_DEFAULT.into());
    let file_filter = EnvFilter::try_new(&file_directive)
        .with_context(|| format!("the log level \"{file_directive}\""))?;
    let stderr_filter = EnvFilter::try_new(&stderr_directive)
        .with_context(|| format!("the log level \"{stderr_directive}\""))?;

    let (file_layer, reload_filter, guard, file_error) = match open_appender(log_dir) {
        Ok(appender) => {
            let (writer, guard) = tracing_appender::non_blocking(appender);
            let (filter, handle) = reload::Layer::new(file_filter);
            let layer = fmt::layer()
                .json()
                .flatten_event(true)
                .with_current_span(true)
                .with_span_list(false)
                .with_target(true)
                .with_file(true)
                .with_line_number(true)
                .with_thread_names(true)
                .with_writer(writer)
                .with_filter(filter);
            let reload_filter: ReloadFilter = Box::new(move |filter| handle.reload(filter));
            (Some(layer), Some(reload_filter), Some(guard), None)
        },
        Err(error) => (None, None, None, Some(error)),
    };
    let stderr_layer = fmt::layer()
        .with_writer(std::io::stderr)
        .with_ansi(false)
        .with_filter(stderr_filter);

    let subscriber = tracing_subscriber::registry()
        .with(ErrorLayer::default())
        .with(file_layer)
        .with(stderr_layer);
    Ok(Built {
        subscriber: Box::new(subscriber),
        logging: Logging {
            inner: Arc::new(Inner {
                reload: reload_filter,
                baseline: file_directive,
                verbose: AtomicBool::new(false),
                trace_id: new_trace_id(),
            }),
            _guard: guard,
        },
        file_error,
    })
}

fn open_appender(log_dir: &Path) -> Result<RollingFileAppender> {
    std::fs::create_dir_all(log_dir)
        .with_context(|| format!("creating the log folder {}", log_dir.display()))?;
    RollingFileAppender::builder()
        .rotation(Rotation::HOURLY)
        .filename_prefix(FILE_PREFIX)
        .filename_suffix(FILE_SUFFIX)
        .max_log_files(LOG_FILES_KEPT)
        .build(log_dir)
        .with_context(|| format!("opening a log file in {}", log_dir.display()))
}

/// A random 128-bit identifier as 32 hex digits. `RandomState` is seeded by the operating system,
/// so no random-number crate is needed for a value that only has to be unique.
fn new_trace_id() -> String {
    let random = RandomState::new();
    let high = random.build_hasher().finish();
    let mut hasher = random.build_hasher();
    hasher.write_u64(high);
    let low = hasher.finish();
    format!("{high:016x}{low:016x}")
}

#[cfg(test)]
mod tests;
