# Logging Plan — RustySDR

This document exclusively tracks the logging subsystem: chosen crate stack, output
configuration, schema, dynamic verbosity, performance strategy for the SDR hot path, and
open questions. It is a sibling of [`GUI_PLAN.md`](./GUI_PLAN.md) and complements
[`CLAUDE.md`](./../CLAUDE.md); none of these decisions are implemented in code yet — they are
decisions to resolve and then implement.

**Status:** research complete. **Intended crate stack decided** — `tracing` + `tracing-subscriber`
with JSON output (flattened), `tracing-appender` for non-blocking rolling files, `reload::Layer`
for runtime verbosity, `miette` + `tracing-error` for enriched error reports. **Partly in
`Cargo.toml` now** — `tracing` and `tracing-subscriber` are dependencies, and the binary has a
basic stderr subscriber; `tracing-appender`, `reload::Layer`, `miette` and `tracing-error` are
not. The primary driver of the logging design is a specific, unusual
goal: **the logs must be rich enough that an LLM, given them later, can reconstruct what
happened and reason about a hard-to-fix bug (logic, DSP, rendering, async, etc.).** That
shapes every choice below.

---

## 1. Goal — logs that an LLM can use to debug

This is not just "we want logs." The requirement is:

- **Structured, machine-readable output (NDJSON).** Free-text, multi-line, inconsistent formats
  are hard for an LLM to parse reliably. One JSON object per line, with stable field names, is
  the best LLM-consumable format. Stable field-name consistency across the whole project is the
  single most important LLM-friendliness rule — `trace_id` in one module, `correlation_id` in
  another, `session_id` in a third means the LLM has to guess, and gets it wrong.
- **Correlation across the whole chain.** The app has a capture thread, a DSP thread, a GUI
  thread, and possibly async tasks. Without correlation, the LLM sees a flat stream from unrelated
  threads and cannot reconstruct causality. A single `trace_id` generated at the session entry and
  propagated to every thread/task + a parent→child span hierarchy is the solution. OpenTelemetry's
  log data model formally includes `TraceId` and `SpanId` in every `LogRecord` for exactly this
  reason — so our logging should follow the same shape.
- **Context, not just event name.** When the LLM reads an event, it should not need to ask "what
  was the state?" The state should be in the event. That means: what operation, with what parameters
  (sample rate, frequency, buffer size, FFT params, gain, GPU backend, viewport size, frame count),
  which device / buffer / frame (the join keys that let the LLM match "the buffer that was captured"
  → "the FFT that consumed it" → "the frame rendered from it"), what was the previous error if
  relevant, and timing (monotonic + wall timestamps, duration).
- **Errors must be LLM-debuggable, not just a string.** A bare `"Underrun"` is useless. The LLM
  needs: error kind (stable enum, not prose), error message, source/cause chain, backtrace, span
  context at the error site, and operation context. The combination of `miette` (structured
  diagnostic + source location + backtrace + optional graphical report) + `tracing-error`
  (`SpanTrace::capture()` at error sites, `ErrorLayer` in the subscriber) gives this — richer than
  `anyhow` alone, more structured than `anyhow`, more debuggable than a bare string.
- **What not to log.** Raw sample buffers (RF/audio), raw GPU framebuffers/textures, PII, secrets,
  large binary blobs. For high-volume data: log aggregates (counts, sizes, min/max/mean/RMS/power,
  detected-signal booleans, rates), not individual items. If a specific buffer is anomalous, log its
  stats + index + timestamp + a hash/fingerprint — not the raw samples. If "first N samples" is
  genuinely needed for a suspicious buffer, log them with an explicit cap (e.g., 16) and document
  the cap clearly.

**The practical takeaway:** structure the logs so an LLM can (a) filter by `trace_id` to see one
session end-to-end, (b) see the full span hierarchy per event, (c) see domain-specific parameters as
structured fields, (d) see errors with kind + source chain + backtrace + span context, and (e) never
be confronted with multi-gigabyte raw sample dumps. NDJSON with flattened top-level fields, stable
field names, and a documented schema is the design target.

---

## 2. Chosen crate stack (what is in use is listed under "As built" at the end)

| Concern | Crate | Why |
|---|---|---|
| **Instrumentation API** (spans, events, structured fields, async-aware) | `tracing` + `tracing-attributes` | Spans give causal hierarchy; structured fields give the LLM named parameters; async-aware spans track across `await` (the standard for Rust). `#[instrument]` with `skip_all` avoids expensive arg capture on hot functions. |
| **Subscriber / composable layers** | `tracing-subscriber` (0.3) with `env-filter`, `fmt`, `json`, `ansi`, `registry`, `chrono`, `smallvec` | Compose layers: JSON (production) + human-readable (dev) + `RUST_LOG`/custom-env filtering. JSON with `flatten_event(true)` makes event fields top-level — easier for an LLM to query than nested `$.fields.*`. Avoid `span_list(true)`/`current_span(true)` unless needed (cheaper without). |
| **File + rolling + non-blocking** | `tracing-appender` (0.2) | Non-blocking, off-thread writer protects the SDR capture thread from disk stalls (a real risk on a Pi SD card or old laptop drive). Rolling hourly files keep long sessions manageable. Must keep the `WorkerGuard` alive. |
| **Runtime dynamic verbosity** | `tracing-subscriber::reload::Layer` | Wrap a `LevelFilter` or `EnvFilter` and `reload_handle.modify(...)` from a GUI hotkey / signal / IPC — bump per-module verbosity for a failing session without restarting. Adds a small overhead; worth it for the "capture a failing session" goal. If runtime toggling is not wanted, `EnvFilter` directly has lower overhead. |
| **Error reporting with span context + backtrace** | `miette` + `tracing-error` | `miette` gives structured diagnostics (source location, backtrace, optional graphical report); `tracing-error` captures `SpanTrace` at error sites and `ErrorLayer` enables it. Combined: an LLM-capable error report with message + source + backtrace + span context. `thiserror` for defining own error enums with source chains. |
| **Compile-time pruning** | `tracing` features `release_max_level_info` (or `release_max_level_warn`) | In release builds targeting Pi / old Intel HD: zero cost for `debug!`/`trace!` — compiled out entirely, not just filtered. Ensures the capture/DSP hot loop has no logging code unless a verbose build is explicitly used to debug a failure. |
| **Inter-event timing (lightweight telemetry, optional)** | `tracing-timing` | Histograms of time between pairs of events (e.g., render-frame latency). Lightweight, plugs into `tracing` without per-event overhead. Useful for render-frame / DSP-stage latency distributions if needed. |
| **Sampling (not a crate — hand-rolled)** | Custom `Layer` with an atomic counter, or code-level "every Nth buffer" | No published `tracing-skip`/`tracing-sample` crate found in research — these may be niche/unpublished/misremembered. For extreme hot paths (SDR capture at millions of samples/sec), implement sampling in code: every Nth buffer, first N buffers of a session, or statistical summaries only. |

---

## 3. Output modes — dev vs. production vs. LLM

| Mode | Audience | Format | Config |
|---|---|---|---|
| **Development (human)** | The developer at the terminal | Pretty / Compact human-readable fmt layer | `fmt::layer().pretty()` + per-module `RUST_LOG` / env filter; e.g. `my_sdr::dsp=trace,my_sdr=debug` |
| **Production / failing-session (LLM + log aggregation)** | The LLM (and any log aggregator) | NDJSON, one object per line, `flatten_event(true)`, no span list (or minimal), non-blocking rolling file + optional stdout | `fmt::layer().json().flatten_event(true).with_current_span(false).with_span_list(false).with_writer(non_blocking.with_max_level(...))` |
| **Capturing a failing session** | LLM, with maximum context | As production JSON, but runtime filter bumped to DEBUG/TRACE for the relevant subsystem only (`my_sdr::dsp=trace,my_sdr::capture=debug,my_sdr=info`) | `reload_handle.modify(...)` via a GUI hotkey / signal / IPC |

**Why JSON in production:** it's universally parseable, supports nesting, an LLM can split on newlines reliably, and an LLM can directly query top-level fields (`$.peak_bin`, `$.trace_id`, `$.error.kind`) without nested traversal. NDJSON also keeps individual log files parseable (not one giant un-splittable JSON blob). `flatten_event(true)` is the right call here even though it adds top-level keys — the LLM-parsing simplicity wins.

---

## 4. Standard event schema (document once; enforce in code review)

A consistent schema is the foundation of LLM-debuggability. The fields below are the intended
shape. Not every field is required at every level, but the *names and meanings* must be stable
across the whole project. Put this in a shared document (e.g., a `schemas/` markdown or a
`logging_schema.md`) and enforce it in review.

### Core metadata (on every event)

| Field | Type | Meaning |
|---|---|---|
| `timestamp_wall` | ISO 8601 UTC string, e.g. `"2026-11-29T21:15:03.123Z"` | Wall clock for human reasoning about before/after. Always UTC, always ISO 8601. |
| `timestamp_monotonic_ns` | integer (nanoseconds since process start) | Precise ordering and duration without wall-clock discontinuities (NTP steps). |
| `level` | enum string: `ERROR`/`WARN`/`INFO`/`DEBUG`/`TRACE` | Severity — the LLM weights these immediately. |
| `target` | string, e.g. `"sdr::dsp::fft"` or `crate::module::function` | Which crate/module emitted the event; essential for correlating with source code and for `EnvFilter` per-target granularity. |
| `file` | string, optional | Source file. |
| `line` | integer, optional | Source line. Together with `file`, an exact anchor into the codebase. |
| `thread` | string, e.g. `"sdr-capture-3"` or thread ID | OS thread — critical for GUI-vs-DSP-vs-capture disambiguation. |
| `task_id` | string, optional | Async task identifier (Tokio/task spawn id) if applicable. |
| `process_id` | integer | For multi-process scenarios. |
| `host` / `instance_id` | string | Which machine. |
| `service` / `app_name` | string, e.g. `"sdr-dashboard"` | What service emitted this. |
| `version` | string | Binary version/build — bugs may be version-specific. |
| `environment` | string: `"dev"`/`"staging"`/`"production"` | Context for the LLM. |

### Correlation context (on every event, propagated)

| Field | Type | Meaning |
|---|---|---|
| `trace_id` | string (UUID or prefixed hex) | Top-level session identifier. Generated at the session entry point. Every event in the same session shares this. This is the LLM's primary filter key. |
| `span_id` | string | The current span within the trace — a scoped operation (e.g., "FFT of buffer 42"). |
| `parent_span_id` | string, optional | Explicit parent link for clarity. |

### Event-specific fields

| Field | Type | Meaning |
|---|---|---|
| `event` | stable string name, e.g. `"fft_completed"`, `"buffer_underrun"`, `"render_frame"` | Not a prose sentence — a stable identifier the LLM can group by across sessions. |
| `summary` | string, optional | A concise human-readable one-liner giving the LLM a quick gist without parsing all fields (the "elevator pitch" of the event). |
| `operation` | string, optional | What was being attempted, e.g. `"demodulate_fm"`. |
| `duration_ms` / `duration_ns` | number, optional | How long the operation took. |
| `input` | object, optional | Key inputs to the operation (not raw buffers — see §6). E.g. `{ "sample_rate_hz": 2048000, "frequency_hz": 145.5e6, "buffer_size": 4096 }`. |
| `output` | object, optional | Results, e.g. `{ "peak_bin": 102, "peak_power_db": -12.3, "detected_signal": true }`. |
| `error` | object, optional | Structured error (see §5). Never a bare string. |

### Domain-specific identifiers (SDR / DSP / rendering) — put in a `domain` object or as top-level fields when relevant

| Field | Example | Meaning |
|---|---|---|
| `device_id` | `"rtl-sdr-001"` | Which hardware device. |
| `vfo_id` / `channel_id` | `"vfo_2"` | Which frequency channel / VFO. |
| `frequency_hz` | `145500000` | Tuned frequency — critical for RF debugging. |
| `sample_rate_hz` | `2048000` | Sample rate — FFT and filter behaviour depend on this. |
| `buffer_size_samples` | `4096` | Buffer size; underruns/overs often relate to this. |
| `buffer_index` / `frame_number` | `42` | Which buffer/frame — the join keys across capture→DSP→render. |
| `fft_size` | `1024` | FFT size. |
| `fft_window` | `"blackman_harris"` | Window function — affects spectral leakage. |
| `fft_overlap` | `0.5` | Overlap factor. |
| `gain_db` / `agc_gain` | `18.3` | Receiver gain; signal levels depend on it. |
| `gpu_backend` | `"vulkan"`/`"opengl"`/`"software"` | Which graphics backend — rendering bugs can be backend-specific. |
| `render_frame_count` | `12345` | Monotonic render frame counter — gaps = dropped frames. |
| `viewport_size` | `{ "w": 1920, "h": 1080 }` | Window size — rendering bugs can depend on dimensions. |
| `gl_error` / `vulkan_error` | `{ "code": 0x05, "message": "Out of memory" }` | Captured API errors. |
| `memory_usage_mb` | `342` | Heap/allocation pressure — relevant for leaks. |
| `cpu_usage_percent` | `78` | Sample for profiling context. |
| `samples_processed_total` | `123456789` | Monotonic counter — helps the LLM estimate how much data has flowed. |

### NDJSON examples

Normal INFO event (FFT completed):
```json
{"timestamp_wall":"2026-11-29T21:15:03.123Z","timestamp_monotonic_ns":1827361234567890,"level":"INFO","target":"sdr::dsp::fft","file":"src/dsp/fft.rs","line":142,"thread":"dsp-worker-2","task_id":"tokio-task-42","process_id":12345,"host":"desktop-01","service":"sdr-dashboard","version":"2.3.1","environment":"production","trace_id":"a1b2c3d4-e5f6-7890-abcd-ef1234567890","span_id":"7890abcd","parent_span_id":"1234abcd","event":"fft_completed","summary":"FFT of buffer 42: peak at bin 102 (145.5 MHz), -12.3 dB","duration_ms":0.847,"domain":{"device_id":"rtlsdr-1","vfo_id":"vfo_2","frequency_hz":145500000,"sample_rate_hz":2048000,"buffer_index":42,"buffer_size_samples":4096,"fft_size":1024,"fft_window":"blackman_harris","fft_overlap":0.5},"input":{"buffer_index":42,"sample_count":4096},"output":{"peak_bin":102,"peak_frequency_hz":145500000,"peak_power_db":-12.3,"noise_floor_db":-48.7,"detected_signal":true,"signal_to_noise_db":36.4}}
```

ERROR event (underrun with full context):
```json
{"timestamp_wall":"2026-11-29T21:15:03.451Z","timestamp_monotonic_ns":1827361562345678,"level":"ERROR","target":"sdr::capture::device","file":"src/capture/device.rs","line":89,"thread":"capture-1","process_id":12345,"host":"desktop-01","service":"sdr-dashboard","version":"2.3.1","environment":"production","trace_id":"a1b2c3d4-e5f6-7890-abcd-ef1234567890","span_id":"abcd1234","parent_span_id":"1234abcd","event":"buffer_underrun","summary":"Underrun on rtlsdr-1: 1520 samples dropped, buffer index 43","duration_ms":0.0,"domain":{"device_id":"rtlsdr-1","buffer_index":43,"buffer_size_samples":4096,"sample_rate_hz":2048000,"frequency_hz":145500000,"gain_db":18.3},"error":{"kind":"BufferUnderrun","message":"Device buffer underrun: 1520 samples dropped","source":{"kind":"DeviceReadError","message":"librtlsdr read returned -1 (EAGAIN)","backtrace":[{"file":"src/capture/device.rs","line":87,"sym":"sdr::capture::device::read_buffer"},{"file":"src/capture/mod.rs","line":203,"sym":"sdr::capture::run"}]},"span_trace":[{"name":"session","fields":{"trace_id":"a1b2c3d4-...","device_id":"rtlsdr-1","frequency_hz":145500000}},{"name":"capture","fields":{"buffer_size_samples":4096}}],"context":{"samples_dropped":1520,"pending_buffer_count":3,"cpu_usage_percent":92,"memory_usage_mb":342}}}
```

---

## 5. Error reporting (LLM-debuggable)

A structured error object on the log event is what makes the LLM useful for debugging:

- **`error.kind`** — a stable enum/name (e.g. `"BufferUnderrun"`, `"DeviceReadError"`, `"DspPipelineFailure"`, `"RenderFrameDrop"`), not a free-text message. The LLM can group all `BufferUnderrun` events across sessions.
- **`error.message`** — human-readable detail.
- **`error.source`** — the cause chain. For an underrun caused by a librtlsdr error, the source should chain to that underlying error (kind + message + backtrace).
- **`error.backtrace`** — on panic or unrecoverable error, capture a backtrace via `std::backtrace::Backtrace::capture()` (requires debug info + `RUST_LIB_BACKTRACE`/runtime flag). Attach as an array of `{file, line, sym}` frames, not a raw multi-line string.
- **`error.span_trace`** — the spans active at the error site. `tracing-error`'s `SpanTrace::capture()` captures the current span stack; `ErrorLayer` in the subscriber enables this. Attach as an array of `{name, fields}`.
- **`error.context`** — what was being done, with what parameters (the current `domain` state at the error site, e.g. buffer size, sample rate, gain, pending buffer count, CPU/memory).

Recommended combo: `miette` (structured diagnostic + source location + backtrace + optional
graphical report) on `thiserror`-defined error types, plus `tracing-error` (`SpanTrace::capture()`
at key error sites, `ErrorLayer` in the subscriber). Optionally `color-eyre` as an alternative, but
`miette` is the richer/LLM-friendlier single report.

---

## 6. What NOT to log (performance + usability)

| Category | Why not | What to do instead |
|---|---|---|
| Raw sample buffers (RF/audio samples) | Millions of samples/sec → gigabytes/min; unusable size; LLM can't inspect 10 GB of floats. | Log aggregates: min, max, mean, RMS, peak bin, power in dB, sample count, buffer size. If a specific buffer is anomalous, log its stats + index + a hash/fingerprint, not the samples. |
| Raw GPU framebuffers / textures | Same as raw samples — too large. | Log GPU backend, shader compile status, draw-call counts, frame timing, GL/Vulkan error codes. |
| PII (emails, names, credit cards, identifying IPs) | Privacy/legal risk; clutters logs. | Log `user_id` (opaque token), not email. Hash emails if correlation is needed. Never log full credit-card numbers. |
| Secrets / credentials / API keys | Security risk — logs are often less-secured than the app. | Never log. For auth debugging, log `"auth_attempted": true` and the *result*, not the token. |
| Huge binary blobs (serialized state, images, large JSON) | Bloat; parsing cost. | Log size + a checksum/hash + the relevant extracted fields. |
| Multi-line stack traces as raw strings without structure | Hard for LLM to parse reliably. | Attach as an array of `{file, line, sym}` frames. |
| Per-sample log events in the capture loop | Will destroy throughput on any CPU, especially Pi / old Intel HD. | Per-buffer or per-frame summaries. Sampling only for rare per-sample diagnostics. |

**The "summarize, don't dump" rule:** for any high-volume data (samples, frames, FFT bins, packets), log aggregates, not individual items. Log counts, sizes, min/max/mean, rates, and — only when something is anomalous — the specific item that was anomalous with enough context to identify it (index, timestamp, key parameters).

---

## 7. Performance strategy for the SDR hot path

The app's capture/DSP thread is the place where logging can kill the app — on a Pi, on an old
Intel HD-era CPU, on any machine processing millions of samples/sec. The design must keep the hot
path cheap or eliminate it entirely.

### 7.1 The core cost model (what the research said)

- **The macro check itself is cheap.** `trace!`/`debug!`/`info!`/`warn!`/`error!` expand to a check against the active subscriber's `enabled()` *before* constructing any event. If the level is disabled (by compile-time feature flag or runtime filter), you get a load + compare + branch — roughly zero cost. This is why compile-time pruning works.
- **The expensive part is field evaluation, not the event construction.** `event!(Level::TRACE, greeting = ?my_struct)` expands to `event!(..., greeting = tracing::field::debug(&my_struct))` — the `Debug` impl runs *unconditionally* at the call site, even when the level is disabled. Same for `%` (Display). **This is the critical gotcha for the SDR hot path.** On the capture/DSP loop, never pass `?huge_sample_buffer` or `%complex_display` — those run and allocate even when trace/debug is off.
- **Scalar fields are cheap.** `buffer_index = 42`, `fft_size = 1024`, `sample_rate_hz = 2048000` — small values, no formatting, fine on hot paths.
- **The subscriber is where the real cost lives.** JSON serialization, `flatten_event(true)`, `with_file(true)`, `with_line_number(true)`, I/O, the rolling file, the non-blocking queue, the worker thread — these all cost per event. A Compact human-readable fmt layer to stdout is ~500–1000 ns/event on a modern CPU; filtered events (not reaching output) are ~50–100 ns; JSON to a file is ~1000–2000 ns on a modern CPU. On a Pi 3/4 or old Intel HD-era CPU, expect 2–5× higher. `with_current_span(false)` and `with_span_list(false)` reduce the JSON cost.

### 7.2 The action plan

1. **Use `#[tracing::instrument(skip_all, name = "...")]` on hot functions** to avoid recording all arguments. Then manually emit only the scalars you care about: `tracing::debug!(buffer_index = self.index, fft_size = buffer.len())`. For the hottest functions, skip `#[instrument]` entirely and emit one summary `info!`/`debug!` per buffer.
2. **Use `release_max_level_info` (or `release_max_level_warn`) in release builds.** This compiles out `debug!`/`trace!` entirely — zero code, zero cost. On the Pi and old Intel HD in release, the capture loop has no logging code at all unless you explicitly build a verbose binary to debug a specific failure. This is the strongest guarantee and the right default for low-end hardware.
3. **Never use `?large_struct` or `%complex_display` in `trace!`/`debug!` on the capture/DSP hot path.** Only pass scalars as fields. Reserve `?`/`%` for `info!`/`warn!`/`error!` outside the hot loop, or wrap in an explicit `if tracing::enabled!(Level::DEBUG)` guard.
4. **Log per-buffer summaries at INFO, per-buffer stats at DEBUG (only when runtime level ≥ DEBUG and not compiled out), sampled detail at TRACE (compiled out in release).** Never per-sample. Never log raw buffers.
5. **Use `if tracing::enabled!(Level::DEBUG)` to guard any moderately expensive per-buffer computation that exists only for logging.** E.g., computing a spectral peak for logging purposes — guard it so it only runs when DEBUG is enabled.
6. **File output: `tracing-appender::non_blocking` + rolling hourly files.** This keeps the capture thread from blocking on disk I/O. Keep the `WorkerGuard` alive (don't drop it early, or buffered logs are lost). The channel-send to the background thread (~100–200 ns on a modern CPU) is much cheaper than blocking file I/O (~2000 ns), but on a truly hot path (per-sample) it's still too much — that's why step 4 (never per-sample) is the real protection.
7. **For render performance, log one INFO per frame** with frame count, duration, dropped bool, GPU backend, viewport size. The GUI render loop is not as hot as capture, but on a Pi / old Intel HD with a software renderer it still matters — keep it to one structured event per frame, not per-pixel or per-draw-call. For frame-time histograms, use `tracing-timing` or a once-per-second sliding-window summary, not per-frame stats on every frame.

### 7.3 Sampling for extreme hot paths

For SDR capture at millions of samples/sec, even per-buffer summaries can be too much if the buffers are tiny/frequent. Strategies:

- **Every Nth buffer** — log a detailed summary only when `buffer_index % N == 0`. Gives statistical coverage without spam.
- **First N buffers of a session** — log in detail for buffers 0..N, then switch to summaries. Good for reproducing a startup/tuning bug.
- **Per-session verbose flag** — `bool` on the session struct; when set, DSP code emits per-buffer detail at `debug!`. The LLM gets the detail only for the flagged session, without a global level change.
- **Statistical summaries only (default)** — min/max/mean/RMS/power-dB/count/detected-signal, never per-sample. Always safe.

No published `tracing-skip`/`tracing-sample` crate was found in research — these are either niche,
unpublished, or not real. Sampling is implemented in code (atomic counter in a custom `Layer`, or
code-level every-Nth-buffer logic).

### 7.4 Async / thread safety for logging

- **Non-blocking file writer** (`tracing-appender`) already offloads writes to a background thread — the capture thread never blocks on disk. This is the right default.
- **Span/context propagation across threads:** when spawning a new thread or Tokio task, the current `trace_id` must be captured and set in the new thread's context. A thread-local doesn't automatically cross a `std::thread::spawn` boundary. In `tracing`, the span hierarchy handles this if spans are entered correctly on the new thread; with plain correlation, pass the `trace_id` explicitly.
- **`#[instrument]` on async functions:** `tracing` + `tracing-futures` (or modern `tracing` with pinning) handles spans correctly across `await`. The `Span::enter` drop-guard danger (holding the guard across an `.await`) is avoided by using `.in_scope(|| { ... })` for synchronous work within a span, or `#[instrument]` on the async fn itself.
- For a GUI-app async path (device events, network, etc.): use spans + `#[instrument(skip_all)]` on the async functions, propagate the session `trace_id` into spawned tasks, and log at the appropriate level.

---

## 8. Configuration sketch (intended — Cargo.toml + subscriber init)

### Cargo.toml (intended dependencies)

```toml
[dependencies]
tracing = "0.1"
tracing-attributes = "0.1"
tracing-subscriber = { version = "0.3", features = [
    "env-filter", "fmt", "json", "ansi", "registry", "chrono", "smallvec"
] }
tracing-appender = "0.2"
# For errors: miette + tracing-error (experimental — evaluate weight in production)
tracing-error = "0.2"
miette = { version = "7", features = ["fancy"] }
thiserror = "1"
# Optional, if inter-event timing histograms are needed:
# tracing-timing = "0.1"
```

With `release_max_level_info` on `tracing` in release builds (so trace/debug are compiled out
entirely on low-end hardware):

```toml
[profile.release]
# tracing feature pruning handled via the tracing crate features, not here;
# ensure `release_max_level_info` (or `_warn`) is set in the tracing dependency.
```

(Actually set the feature on the `tracing` dependency: `tracing = { version = "0.1", default-features = false, features = ["std", "release_max_level_info"] }`.)

### Subscriber initialization (the original sketch; the code is `src/logging.rs`)

```rust
use tracing_subscriber::{filter, fmt, prelude::*, reload, util::SubscriberInitExt};

// Baseline filter (can be RUST_LOG, or a custom env var; per-module directives supported)
let filter = filter::EnvFilter::from_default_env()
    .add_directive(filter::LevelFilter::INFO.into());

// Wrap in `reload::Layer` for runtime verbosity toggling (GUI hotkey / signal / IPC)
let (filter, reload_handle) = reload::Layer::new(filter);

// Non-blocking rolling hourly file
let file_appender = tracing_appender::rolling::hourly("/var/log/sdr-app", "sdr.log");
let (non_blocking, guard) = tracing_appender::non_blocking(file_appender);

// Production JSON subscriber: flattened top-level fields, non-blocking file writer
tracing_subscriber::registry()
    .with(filter)
    .with(
        fmt::layer()
            .json()
            .flatten_event(true)
            .with_current_span(false)   // cheaper; LLM gets correlation from flattened fields
            .with_span_list(false)      // cheaper; omit full span hierarchy
            .with_writer(
                non_blocking
                    .with_max_level(filter::LevelFilter::INFO)
            ),
    )
    .init();

// Keep `guard` alive for the program's lifetime (store in a struct / static, don't drop early)
// e.g. std::mem::forget(guard) in main, or store in an App struct.

// Root session span at session entry (propagates trace_id to all child spans)
let session_span = info_span!(
    "session",
    trace_id = %session_id,           // e.g. UUID
    device_id = %device.id,
    frequency_hz = %tuning_freq,
    sample_rate_hz = %sample_rate,
);
let _guard = session_span.enter();
```

For dev (human-readable, per-module verbose):
```rust
tracing_subscriber::fmt()
    .pretty()
    .with_env_filter("my_sdr::dsp=trace,my_sdr=capture=debug,my_sdr=info")
    .init();
```

### Runtime verbosity toggle (intended mechanism)

A GUI hotkey (e.g. `Ctrl+Shift+D`), a signal, or an IPC/config change calls:
```rust
reload_handle.modify(|f| {
    *f = filter::EnvFilter::new("my_sdr::dsp=trace,my_sdr::capture=debug,my_sdr=info");
});
```
This bumps only the relevant subsystem to trace/debug without restarting and without flooding
everything. Show a visible indicator ("Verbose logging ON") so the user/tester knows to reproduce
the bug now.

---

## 9. Where to log — by subsystem and level

| Subsystem | ERROR | WARN | INFO | DEBUG | TRACE |
|---|---|---|---|---|---|
| **Capture thread (hot)** | device disconnect, read error, fatal underrun | underrun (recovered), buffer near overflow | session start/stop, buffer summary (count, size, rate), every N buffers a detailed summary, device connected/disconnected | per-buffer stats (min/max/mean/power), underrun details | sampled per-buffer detail — compiled out in release |
| **DSP thread** | pipeline failure, NaN/Inf | algorithm convergence failure, filter overflow | FFT/DEMOD/decode summary per buffer (peak bin, power dB, detected signal bool), decode result | per-stage intermediate values (only when debugging a specific algorithm) | per-iteration detail — compiled out in release |
| **GUI thread (slint)** | GUI init failure | render frame drop + reason, GPU backend fallback activated | render frame (frame count, duration ms, dropped bool, GPU backend), window events, device events, user command + result | user interaction details, layout recalc | rarely needed; GUI is not the hot path |
| **App level** | fatal errors (with full span context + backtrace) | degraded mode (e.g. software renderer fallback on old Intel HD) | startup (version, backend, language, config source), shutdown | — | — |

---

## 10. Open questions (resolve before implementing)

1. **License for slint** (GPLv3 vs royalty-free desktop-with-attribution vs paid embedded) — this affects whether slint is usable as the GUI framework. Resolve the intended distribution model first. (Listed here because it's the one decision that could change the whole GUI choice; the logging plan is independent of it, but the app's overall architecture depends on it.)
2. **Release vs. debug subscriber** — decide the exact default: production binary uses JSON file output with `release_max_level_info` (trace/debug compiled out); dev builds use pretty fmt + verbose per-module filter. Should the config be env-var-based (`RUST_LOG`) or a settings file? Both, probably: env var for CI/quick debug, settings file for persistent user preference.
3. **`trace_id` propagation mechanism** — how exactly to thread the `trace_id` across capture thread → DSP thread → GUI thread → async tasks. In `tracing`, the root session span + child spans handle this if spans are entered correctly on each thread. Need to decide: spans only, or spans + a `thread_local!`/`Context`-carried `trace_id` as a fallback for plain `log` calls from dependencies.
4. **Error reporting stack weight** — `tracing-error` is experimental. Evaluate whether `miette` alone (without `ErrorLayer`) plus manual `SpanTrace::capture()` at key error sites is enough, or whether the `ErrorLayer` overhead + experimental status is worth the automatic capture. Don't add `tracing-error` if it adds more weight than value for the app's error rates.
5. **JSON verbosity on low-end hardware** — on a Pi 3/4 or old Intel HD, even non-blocking JSON logging at INFO has a per-event cost (2–5× modern CPU figures). Decide: is INFO-level structured JSON acceptable on the target hardware at the intended capture rate, or do we need per-module filtering (e.g. capture thread at WARN only in production, DSP at INFO, GUI at INFO)? Benchmark on real target hardware if capture rate is high.
6. **Log rotation / retention policy** — hourly rolling files are fine for a single session, but for a long-running SDR app that runs days, decide: how many hours/days to keep, whether to compress old files, whether to rotate by size as well as time (`tracing-rolling-file` for Debian-style size+time rotation with max-file count).
7. **Releasing a verbose build for debugging** — when a session is failing and the user/tester can't trigger verbose mode in the running binary (or the bug was pre-release), can we ship/build a "verbose" variant with DEBUG/TRACE compiled in (no `release_max_level_info`), targeted at that specific failure? Decide the workflow.
8. **GUI hotkey for verbose mode** — what's the actual UX? A keyboard shortcut in the main window? A button in a settings/logs panel? A tray menu item? Decide the UX before wiring the `reload_handle` toggle.

---

## 11. Dependencies on other plan docs

- **`GUI_PLAN.md`** — the GUI framework choice (slint) determines the GUI-layer logging (render frame events, GPU backend field, window events, GUI-thread-vs-DSP-thread disambiguation). If the GUI framework changes, the GUI logging fields (especially `gpu_backend`) may change.
- **`CLAUDE.md`** — the build/test/lint gate and coding conventions apply to logging code too: `cargo fmt`, `cargo clippy --all-targets -- -D warnings`, `cargo test`, and the "no raw sample buffers in logs" rule should be enforceable in review. Consider adding logging-specific conventions to `CLAUDE.md` once the logging stack is decided (e.g., "never `?large_struct` in `trace!`/`debug!` on hot paths," "use `skip_all` on `#[instrument]` for hot functions," "log aggregates not raw buffers").


---

## As built (MVP step 3b, 2026-12-02)

The stack is in `src/logging.rs` (the binary owns it; `engine` and `ui` only call `tracing`).
Decisions made while building it, which close or narrow §10 questions 2, 6 and 8 for the MVP:

| Question | Answer |
|---|---|
| Where do the files go? | `<config dir>/logs/`, so `--config-dir` and `RUSTYSDR_CONFIG_DIR` move them too. If the folder cannot be created the program warns and carries on with the terminal only. |
| Files kept | The newest 48 hourly files (`rustysdr.<date-hour>.ndjson`), deleted by the appender. Not compressed. |
| Terminal | Human-readable, no colour, WARN and above. The file always gets JSON. |
| Level | `--log-level` (an `EnvFilter` directive) wins over `RUST_LOG`, and sets both outputs. Defaults: INFO for the file, WARN for the terminal. |
| Runtime toggle | Verbose mode sets the file to `debug` (keeping anything the starting level already traces) and back, and logs the change as `log_verbosity_changed`. The window's Diagnostics section switches it, as does `SIGUSR1` on Unix. A release build compiles `debug` out, so it adds little there. |
| Release builds | `tracing` has `release_max_level_info`, so `debug!` and `trace!` are compiled out. Verbose mode then changes nothing, and the toggle event says so (`static_max_level`). |
| Errors | A fatal startup error is logged as `fatal_error` with `error.kind`, `error.message`, `error.source`, `error.backtrace` and `error.span_trace`, then shown on the terminal through `miette`. |

**Field names as written** (the built-in JSON layer; differs from the §4 schema):

| §4 schema | Written as |
|---|---|
| `timestamp_wall` | `timestamp` (RFC 3339, UTC) |
| `timestamp_monotonic_ns` | not written |
| `summary` | `message` |
| `file`, `line` | `filename`, `line_number` |
| `thread` | `threadName` |
| `trace_id` | `span.trace_id`, on every line written inside the `session` span. A thread must enter the session span to carry it. |
| `error` object | flat keys `error.kind`, `error.message`, and so on |
| `service`, `host`, `environment` | not written; `span.version` is |

`event`, `level` and `target` and any domain fields are top-level, as in §4. Moving to the exact
§4 names needs a custom event formatter; do that if a consumer of the logs needs it.

**Dependency notes.** `tracing-subscriber` gains `env-filter` and `json`, and the binary gains
`tracing-appender`, `tracing-error`, `miette` (no default features: its `derive` feature pulls a
second `syn`, which the lint rules reject), and on Unix `signal-hook`. `serde_json` is a
dev-dependency for the tests. `tracing-timing` and `#[instrument]` are not used.

---

*Companion to [`CLAUDE.md`](./../CLAUDE.md) and [`GUI_PLAN.md`](./GUI_PLAN.md).*

**Added 2026-12-05 for step 8:** a `frames` line for each second in which pictures were given to
the window (`pictures`, `duration_ms`, `draw_max_us`), in place of one line a frame (answer CO);
`run_totals` at each Stop; and `measurement`, the whole summary of a `--measure` run.
