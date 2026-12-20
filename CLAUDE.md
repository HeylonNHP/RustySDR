# Claude Code Instructions — RustySDR

Instructions for Claude Code (and the human dev) working in this repo. This is the
day-to-day reference: how to build/test/lint, where code goes, how to write idiomatic
Rust *for this project*, how the GUI/DSP/logging/errors actually work, and what to avoid.

Read the plan docs when a decision matters. They live in `docs/` at the repo root:
- [`ARCH_PLAN.md`](./docs/ARCH_PLAN.md) — architecture, crate boundaries, DSP pipeline, device layer, fan-out, audio.
- [`GUI_PLAN.md`](./docs/GUI_PLAN.md) — GUI framework (slint decided), backends, waterfall sketch, open questions.
- [`LOGGING_PLAN.md`](./docs/LOGGING_PLAN.md) — tracing stack, NDJSON schema, per-subsystem levels, hot-path rules.
- [`AUDIO_PLAN.md`](./docs/AUDIO_PLAN.md) — audio subsystem spec (cpal + ringbuf + rubato + cpal threading model + gating).
- [`TOOLING_PLAN.md`](./docs/TOOLING_PLAN.md) — proposed linters, gates, and repo hygiene (proposal; not yet applied).
- [`CONFIG_ARCH_DECISIONS.md`](./docs/CONFIG_ARCH_DECISIONS.md) — settled decisions: config, presets, sessions, persistence.
- [`DSP_ARCH_DECISIONS.md`](./docs/DSP_ARCH_DECISIONS.md) — settled decisions: threading, buffering, VFOs, minimum spec, MVP scope.
- [`MVP_PLAN.md`](./docs/MVP_PLAN.md) — draft build order for the first working version.
- [`PRODUCT_SCOPE.md`](./docs/PRODUCT_SCOPE.md) — product scope, supported-platform intent, first-run path, proposed acceptance criteria.
- [`HANDOFF.md`](./docs/HANDOFF.md) — what is done, what is next, and setup on a new machine. Start here.
- [`BUILD.md`](./docs/BUILD.md) — how to build on each platform, including the Windows radio setup.
- [`GPU_RESEARCH.md`](./docs/GPU_RESEARCH.md) — research on GPU drawing for old hardware; nothing built.
- [`SUPPORT_RECORD.md`](./docs/SUPPORT_RECORD.md) — what has been measured on which machine, and how to measure one.
- [`FEATURE_GAPS.md`](./docs/FEATURE_GAPS.md) — what SDR#, SDR++, GQRX, SDRangel, HDSDR and SDRuno have that this does not; a survey, not a plan.
- [`NOISE_REDUCTION_RESEARCH.md`](./docs/NOISE_REDUCTION_RESEARCH.md) — research on noise reduction for NFM, AM and SSB; the spectral reducer is built, the rest is not.
- [`NEURAL_NR_PLAN.md`](./docs/NEURAL_NR_PLAN.md) — the neural noise-reduction method (DPDFNet): decisions, phases, what is built.
- [`THIRD_PARTY.md`](./docs/THIRD_PARTY.md) — material used that is not a Rust dependency (the neural model and its Apache-2.0 notice).

This file is the coding-conventions and workflow layer on top of those. When a plan doc says
"decide X," this file says "until decided, do Y." When a plan doc has decided something, this file
treats it as settled and tells you how to implement it.

---

## 1. Project Overview

**RustySDR** is a software-defined radio (SDR) receiver in Rust with a GUI. It captures IQ samples
from an SDR device, runs a CPU DSP pipeline (FFT → spectrum/waterfall + demodulation), and renders
the result in a cross-platform GUI. It targets **Windows + Linux (Wayland/X11)** and is explicitly
designed to run on **low-end/old hardware**. The minimum spec is a Raspberry Pi 4 (vc4/v3d Mesa,
GLES 2.0/3.0) and a 2010 first-generation Core i laptop (Arrandale, e.g. i5-520M, Ironlake graphics:
SSE4.2 but no AVX, no Vulkan, no DX12). Newer hardware, including Intel HD 2000/3000 and Pi 5, is
also targeted. See `docs/DSP_ARCH_DECISIONS.md`.

**Architecture (settled in `docs/ARCH_PLAN.md`):** single-process, RustIQ-style Cargo workspace with clean
crate boundaries. The flow is:

```
SDR device (RTL-SDR first, HackRF/SoapySDR later)
  → Radio trait (engine/)
  → DSP pipeline: FFT (realfft/rustfft) + windowing → spectrum bins + waterfall rows
                     → demodulator (AM/FM/SSB/CW) → audio samples
                     → rubato SRC (DSP thread) → ringbuf (DSP→audio)
  → fan-out consumers: spectrum sink, waterfall sink, demodulator, optional recorder, audio output
  → GUI (slint, ui/): receives typed events over a flume channel; never blocks on DSP
  → Audio output (cpal, gated): pops from ringbuf in the cpal callback, never does DSP/SRC
```

**CPU DSP, GPU render.** GPU compute is *not* used — it fails on the target hardware. The GUI
framework handles render (GPU where available via femtovg/GLES 2.0, software fallback on weak
hardware). The DSP is pure CPU.

**Workspace layout (settled in `docs/ARCH_PLAN.md` §3):**

```
RustySDR/
├── Cargo.toml                     # workspace manifest
├── CLAUDE.md                      # this file
├── README.md                      # project overview, build instructions, license summary
├── docs/                          # design/plan documents (not compiled, not shipped)
│   ├── GUI_PLAN.md                # GUI framework decision (slint) + backends + waterfall
│   ├── LOGGING_PLAN.md            # tracing stack + NDJSON schema + hot-path rules
│   ├── ARCH_PLAN.md               # architecture, crate boundaries, DSP, device, fan-out, audio
│   ├── AUDIO_PLAN.md              # audio subsystem spec
│   └── TOOLING_PLAN.md            # proposed linters, gates, and repo hygiene
├── messages/                      # shared protocol crate: Command, Event, State, domain types
│   └── Cargo.toml
├── engine/                        # DSP + device + audio + scheduler
│   └── Cargo.toml
├── ui/                            # slint GUI + message channel consumer + log verbosity toggle
│   └── Cargo.toml
├── settings/                      # config files: loading, saving, migration (used by the binary only)
│   └── Cargo.toml
├── tests/                         # tests that run the program itself
└── src/
    └── main.rs                    # binary: wires settings + engine + ui + logging + channel
```

**The enforcement rule:** `messages/`, `engine/`, `ui/` and `settings/` are separate crates in the
workspace. `engine` and `ui` both depend on `messages`. `engine` and `ui` **never depend on each
other**, and neither depends on `settings`; only the binary does. The workspace manifests declare this
and CI checks it.

**The other plan docs and what they own:**
- `docs/GUI_PLAN.md` — GUI framework is **slint (1.19.x), decided.** Software renderer as the guaranteed
  baseline; femtovg (GLES 2.0) as the GPU path for old-Intel Linux (Mesa) and Pi 4/5 (vc4/v3d).
  License path is **decided: GPLv3** (see §13.1).
- `docs/LOGGING_PLAN.md` — **tracing + tracing-subscriber (JSON, flattened) + tracing-appender
  (non-blocking rolling) + reload::Layer (runtime verbosity) + miette + tracing-error** is the
  stack, and it is built (MVP step 3b, `src/logging.rs`): a rolling NDJSON file in
  `<config dir>/logs/`, a quiet stderr, `trace_id` on every line inside the session span, and a
  runtime verbosity toggle. The field names the code actually writes differ from the plan in a few
  places; see `docs/LOGGING_PLAN.md` "As built". See §10 for the rules to follow.
- `docs/ARCH_PLAN.md` — the architecture decisions above. §12 lists the questions (decided: DSP
  threading, FFT placement, fan-out; open: device scope, recorder scope, digital modes, slint widget
  richness, config format, remote/web). See §13 here.
- `docs/AUDIO_PLAN.md` — the audio spec that expands `docs/ARCH_PLAN.md` §8: cpal + ringbuf::HeapRb<f32> +
  rubato SRC (DSP thread, not audio callback) + hound for WAV debug output + gating (Cargo feature
  `audio_output` + demod-mode gate).

**Current implementation state:** the crates exist. `settings` loads and saves the config, `messages`
has the domain and protocol types, and the binary parses `--config-dir`, loads the config and logs
startup. `engine` has the signal sources (`engine/src/device/`: synthetic, file and RTL-SDR),
`--probe-radio <seconds>` checks a real radio, and `engine/src/fanout/` fans the sample stream out to
one ring per consumer. `engine/src/dsp/` has the signal blocks (mixer, decimating FIR, overlap-add FIR with `rustfft`, resampler, DC blocker, de-emphasis), `engine/src/demod/` the demodulators (one chain in `chain.rs`; FM, AM and SSB detectors in `fm.rs`, `am.rs` and `ssb.rs`; the squelch) and their worker thread, with a tone control in `engine/src/dsp/tone.rs` spectral noise reduction (NFM, AM, SSB) in `engine/src/dsp/noise_reduction.rs`, a zero-tail squelch in `engine/src/demod/tail.rs` the high-pass and low-pass audio cuts in `engine/src/dsp/speech_cut.rs` and the wide-FM stereo decoder in `engine/src/demod/stereo.rs`, the impulse noise blanker on the radio's samples in `engine/src/dsp/blanker.rs`, noise reduction behind the `Denoiser` trait in `engine/src/dsp/denoiser.rs` (the neural method, DPDFNet run with `tract`, is in `engine/src/dsp/neural.rs` and `neural/`; it rests while the squelch is closed; the binary offers to download its model, `src/models.rs`; the settled design is in `docs/NEURAL_NR_PLAN.md`), and `engine/src/frontend.rs` the switchable DC blocker and `engine/src/delay.rs` an optional delay ahead of the fan-out. `engine/src/audio/` plays the audio through `cpal`, `engine/src/runner.rs` runs the whole receive chain. Audio resampling uses our own polyphase resampler, not `rubato`. `engine/src/spectrum/` makes spectrum frames on their own worker. `engine/src/controller.rs` carries out the interface's commands, and `ui` has a first window (steps 7a to 7e: device picker, Start/Stop, errors, tuning, mode, gain, volume, squelch, spectrum and waterfall, sample rate and tuner filter, and a side panel). Display settings, panel layout, window size, sample rate, tuner filter and how the receiver was left (`[session]`) are saved by a thread in the binary (`src/saver.rs`) through `settings::store`. `engine/src/recorder/` records the demodulated audio to FLAC or WAV (tap on the demodulation thread, own writer thread; started from `engine/src/controller/recording.rs` and the side panel's Recording section).
The waterfall can colour only its new rows (`ui/src/canvas.rs`, step 9).
The command line sets up the window (`src/options.rs`: `--start`, `--scan`, `--record`, `--tune`, `--mode` and others; `ui/src/startup.rs`). There is no terminal interface.
A scanner (`engine/src/scanner/` decides, `engine/src/controller/scanner.rs` acts, its window is `ScannerWindow` in `ui/src/app.slint`; decisions and build notes under "Scanner decisions" in `docs/DSP_ARCH_DECISIONS.md`) steps the VFO through a range or a channel list.
`--measure <seconds>` (`src/measure.rs`, `ui/src/measure.rs`) measures a run for step 8.
See `docs/MVP_PLAN.md` for the build order.
Grow incrementally; don't rip out working code without reason.

---

## 2. How to Work in This Repo / Dev Loop

### The commands

```bash
# Fast feedback — does it compile? (debug, no optimizations)
cargo check

# Does it compile and run? (debug)
cargo build
cargo run

# Optimized build — what you'd ship (and what you must smoke-test on target hardware)
cargo build --release

# Maximum-speed build — peak performance on the machine doing the build only.
# Do not ship to older hardware: -C target-cpu=native (from .cargo/config.toml) can
# raise an illegal-instruction error on CPUs that lack the enabled features.
cargo build --profile maxspeed

# Tests
cargo test                  # unit + integration, debug
cargo test --release        # release-mode tests (catches UB that only shows up optimized)

# Lint + format (these are gates — see below)
cargo clippy --all-targets -- -D warnings   # treat all clippy warnings as errors
cargo fmt                                   # format everything
cargo fmt --check                           # CI-style: fail if anything is unformatted
```

These link against `librtlsdr` (the `rtlsdr` feature, on by default). Where it isn't installed,
add `--no-default-features`.

`--all-targets` matters: it covers lib targets, bins, examples, and tests — not just the main crate.
`-D warnings` means clippy warnings are *errors* — a clean clippy run is required, not optional.

### What "done" means

A task is done when **all five** of these pass:

1. `cargo fmt` has been run (or `cargo fmt --check` passes) — code is formatted.
2. `cargo clippy --all-targets -- -D warnings` passes with zero warnings.
3. `cargo test` passes — all tests green.
4. `cargo build --release` compiles cleanly.
5. `cargo deny check` passes — all four checks (licenses, bans, advisories, sources).

Do them in this order: format first (cheap, fast), then clippy (catches the idioms), then test
(catches logic), then release build (catches anything debug hides), then deny last (it needs the
resolved dependency graph, which the build already produced). If clippy or fmt edit files,
re-run `cargo test` to confirm nothing broke.

**Gate 5 needs `cargo-deny` installed** (`cargo install cargo-deny`). It is not part of the
Rust toolchain, so it is the one gate that may be unavailable locally; CI runs it on every push.

### When to run which command

| Situation | Run |
|---|---|
| Starting a session, after pulling | `cargo check` (fastest smoke) |
| Writing code, iterating | `cargo check` frequently; `cargo build` before running |
| About to hand back code / finish a task | The five-gate sequence above |
| After touching `.slint` files | `cargo build` (slint compiles .slint at build time; check for UI compile errors in the build output) |
| Adding or updating a dependency | `cargo build --release` (dependency resolution + full build) + `cargo test` + `cargo deny check` |
| Before committing | The five-gate sequence; `cargo fmt --check` in CI |
| Changing DSP or hot-path code | `cargo test --release` in addition to debug tests (optimization can expose UB) |
| Benchmarking or measuring peak speed | `cargo run --profile maxspeed -- --measure 60` (build host only; see portability note above) |

### Iterating on the GUI (slint)

The GUI is slint. `.slint` files are the UI; Rust is the logic + message channel. They are coupled
at build time: slint compiles `.slint` into Rust code that `ui/` imports. So:

- **Editing a `.slint` file:** save it, then `cargo build` (or `cargo check`) to catch UI compile
  errors. slint's build script emits Rust code; syntax/type errors in `.slint` show up as Rust
  compile errors in the build output, not as a separate step.
- **Editing Rust GUI logic in `ui/`:** normal Rust dev loop (`cargo check`, `cargo run`).
- **Hot reload:** slint has a `slint-viewer`/live-preview tooling story; investigate whether it fits
  this project's build before relying on it. Don't assume hot reload works without checking.
- **Don't put business logic in `.slint` callbacks.** Callbacks should forward to the message channel
  (commands down) or update local UI state from snapshots/events (events up). The DSP, device, and
  demodulation logic stays in `engine/`, testable without a window. See §6.

### Workspace-wide vs crate-specific

Because this is a workspace, `cargo check` at the repo root checks all crates. When working in one
crate, you can scope down: `cargo check -p messages`, `cargo check -p engine`, `cargo check -p ui`.
Use the scoped form when you're iterating in one crate and want faster feedback; use the root form
before handing back code to make sure you didn't break a boundary.

### The config files in this repo

These live at the repo root and apply to the whole workspace. `docs/TOOLING_PLAN.md` is the
rationale for each one — read it before changing any of them.

| File | What it controls |
|---|---|
| `rust-toolchain.toml` | The pinned compiler version and the components (rustfmt, clippy). Pinned to `1.100.1` — deliberately ahead of the `1.95.0` MSRV in `Cargo.toml`, which CI checks separately. |
| `Cargo.toml` `[lints.*]` | The lint policy: `rust`, `rustdoc`, and `clippy` groups, plus the explicit `allow` list for noisy pedantic lints. Package-level today; moves to `[workspace.lints]` when the crates land. |
| `rustfmt.toml` | Formatting. Stable options only — a nightly-only option is silently ignored by the stable gate. |
| `clippy.toml` | Clippy thresholds (`msrv`, complexity, size limits) and `disallowed-methods`. Clippy rejects unknown keys, so this file is validated on every run. |
| `deny.toml` | The cargo-deny allow-list and check configuration. Run `cargo deny check` (no argument = all four checks). |
| `.gitattributes` | `* text=auto` keeps the git index LF while leaving the Windows working tree CRLF. **Do not add `eol=lf`** — it flips the working tree and churns every file. |
| `.editorconfig` | Editor defaults only (rustfmt ignores it). `end_of_line` is deliberately unset. |
| `typos.toml` / `lychee.toml` | Spelling and link/anchor checking for the docs. |
| `.github/workflows/ci.yml` | The CI gates. See §12.1. |

**Two rules that matter when editing these:**

- **`rust-toolchain.toml` must not request components that aren't already installed on a
  contributor's machine.** Requesting a missing component makes rustup reinstall the toolchain,
  which fails messily on a partially-installed one. `llvm-tools-preview` is deliberately absent —
  only `cargo-llvm-cov` needs it, and CI requests it directly.
- **A specific lint name beats a lint group.** The `allow` entries in `[lints.clippy]` win over the
  `pedantic` group automatically; they don't need `priority`. The `priority = -1` on the groups
  exists only to order the groups against each other.

---

## 3. Idiomatic Rust — Concrete, Project-Specific

This is not a generic Rust style essay. These are the rules that apply *in this codebase*, with the
why tied to the project's constraints (target hardware, real-time audio, LLM-debuggable logs, clean
crate boundaries).

### 3.1 Error handling: `?` everywhere, the right error types in the right places

**`messages/`** defines the *protocol* types (Command, Event, State, domain types). It may also
define shared error types if a domain error needs to cross the channel boundary. **Don't** put
`thiserror` error enums in `messages/` just because — only if they're part of the engine↔UI contract.

**`engine/`** uses **`thiserror`** for domain errors: device errors, DSP errors, capture errors,
audio errors. These should carry useful context for the LLM when reading logs (error kind + message +
what was being attempted). Define a focused enum per subsystem, not one giant `EngineError`:

```rust
// engine/src/device/mod.rs (example — adjust to actual module structure)
use thiserror::Error;

#[derive(Debug, Error)]
pub enum DeviceError {
    #[error("failed to open {device}: {source}")]
    Open {
        device: String,
        #[source]
        source: std::io::Error,
    },
    #[error("capture underrun on {device}: {samples_dropped} samples dropped, buffer index {buffer_index}")]
    Underrun {
        device: String,
        samples_dropped: u64,
        buffer_index: u64,
    },
    #[error("device {device} disconnected during capture")]
    Disconnected { device: String },
}
```

**`ui/`** and **`src/main.rs`** use **`anyhow`** for app-glue error handling where you don't need
structured domain errors — config load failures, startup errors, channel creation failures. Add
`.context("...")` so the error chain tells a story.

```rust
// src/main.rs (example)
use anyhow::{Context, Result};

fn main() -> Result<()> {
    // ...
    let channel = flume::channel::<messages::Command>(config.channel_capacity)
        .context("failed to create command channel")?;
    // ...
}
```

**`?` is the default.** Use it to propagate. Only use `.unwrap()`/`.expect()` where failure is
genuinely a bug (e.g., a constant you control, an invariant you've verified). In library/engine code,
avoid unwrap entirely. In `main`/`app` glue, `.expect("clear message")` is acceptable for things that
should never fail in normal operation (e.g., a hardcoded config path that should exist), but still be
deliberate about it — a panic in `main` at startup is fine; a panic in the audio callback or on a
recoverable device error is not. See §4 and §14.

**Don't log and return the same error redundantly.** If you're returning a structured error up the
stack, that's the error path. Logging it *as well* at every layer creates duplicate noise in the logs
without adding information. Log at the point where the error is handled (converted to a user-facing
message, escalated to the GUI, or becomes fatal), not at every propagation step. See §4.3.

### 3.2 Strong types for domain concepts — not raw numbers

The whole point of `messages/` is that the engine↔UI contract uses *typed domain values*, not
free-text or raw `f64`/`u32`. Define them once, use them everywhere:

```rust
// messages/src/lib.rs (example — put domain types here)
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Frequency {
    pub hz: u64,
}

impl Frequency {
    pub fn mhz(mhz: f64) -> Option<Self> {
        // validate range; reject impossible values early
        let hz = (mhz * 1e6) as u64;
        if hz > 0 && hz <= 2_500_000_000 { // example bound
            Some(Self { hz })
        } else {
            None
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SampleRate {
    pub hz: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Gain {
    pub db: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DemodMode {
    Am,
    FmNarrow,
    FmWide,
    SsbUpper,
    SsbLower,
    Cw,
    // digital modes: leave a variant or a separate enum for later — see ARCH_PLAN.md §12.6
}
```

**Why:** these types prevent mixing up units (Hz vs MHz vs kHz), make the logging schema's field
names stable and typed (`frequency_hz` as a value, not a string), and give the LLM something
meaningful to group by. A `DemodMode` enum is also what lets you use `match` exhaustively instead of
stringly-typed dispatch. See §3.5.

**Prefer structs with meaningful fields over dicts/JSON-in-code.** If you find yourself writing
`serde_json::Value` or `HashMap<String, String>` to pass around a frequency and a gain, stop — that's
a sign you should define a type. The logging schema relies on typed fields; JSON-in-code breaks that.

### 3.3 Borrow over clone; avoid allocations in hot paths

- **Accept `&str` not `String`, `&[T]` not `&Vec<T>`** when you're only reading. Pass strings as
  `&str` down the stack; own `String` only at the boundary where you need ownership (e.g., storing a
  device name in config).
- **Avoid `.clone()` in hot paths.** The DSP loop, the capture loop, and the audio callback are hot.
  Clone a small enum or a `Copy` type freely; don't clone a `Vec<f32>` of spectrum bins on every
  buffer. Pass references or use atomics/snapshots for the GUI handoff. See §6 and §7.
- **FFT is pre-planned.** Plan once at startup (or when FFT size changes), reuse via `Arc<dyn Fft>`.
  Don't re-plan per buffer. This is settled in `docs/ARCH_PLAN.md` §4.1.
- **Ring buffers are pre-allocated.** `ringbuf::HeapRb` is created at startup with a fixed capacity.
  The audio callback never allocates. See `docs/AUDIO_PLAN.md` §8.3 and §8.2.
- **SRC buffers are pre-allocated.** rubato's `process_into_buffer` writes into a pre-allocated buffer;
  allocate it once, reuse. See `docs/ARCH_PLAN.md` §4.2.

### 3.4 `#[derive(...)]` — useful, not reflexive

Derive what's free and correct:

- **`Debug`** — derive on *everything* it's free on. It's required for `tracing`'s `?` (debug
  formatting) on hot paths to be safe (since you should only log scalars, the `Debug` impl of a small
  type is fine), and it's essential for LLM-debuggable error reports. See `docs/LOGGING_PLAN.md` §7.1.
- **`Clone`** — derive where cloning is cheap and ownership semantics need it (e.g., snapshot types
  sent over the channel). Don't derive `Clone` on types that own large buffers — that masks an
  allocation problem.
- **`PartialEq` / `Eq` / `Hash`** — derive on domain types used as map keys or compared in tests
  (`Frequency`, `DemodMode`, `SampleRate`).
- **`Serialize` / `Deserialize`** — derive where the type crosses a serialization boundary (config
  file, log events). Don't derive it on internal engine state that's never serialized.

Don't over-derive. If a derived trait is wrong (e.g., `Default` gives a value that's not valid, like
`0 Hz` for a frequency), implement it explicitly instead:

```rust
// messages/src/lib.rs (example)
impl Default for Gain {
    fn default() -> Self {
        // 0 dB may not be valid for all devices; pick a documented default
        Self { db: 10.0 }
    }
}
```

### 3.5 Pattern matching for enums — `match` over `if let` chains

When you have a `DemodMode` or similar enum, use `match`:

```rust
// engine/src/demod/mod.rs (example)
match mode {
    DemodMode::Am => demod_am(iq_slice, out_slice),
    DemodMode::FmNarrow => demod_fm(iq_slice, out_slice, Bandwidth::Narrow),
    DemodMode::FmWide => demod_fm(iq_slice, out_slice, Bandwidth::Wide),
    DemodMode::SsbUpper => demod_ssb(iq_slice, out_slice, SsbSide::Upper),
    DemodMode::SsbLower => demod_ssb(iq_slice, out_slice, SsbSide::Lower),
    DemodMode::Cw => demod_cw(iq_slice, out_slice),
}
```

Not:

```rust
// bad: stringly-typed or if-let chain when match is clearer
if mode == "AM" { ... } else if mode == "FM" { ... }
```

If a case is impossible in context, use `_ => unreachable!("...")` or `_ => unimplemented!("...")`
with a comment explaining *why* it can't happen. Don't leave a `_ => {}` that silently ignores a
variant you haven't handled yet — that's a latent bug.

### 3.6 Iterator transformations over manual loops where readable

```rust
// good: intent is clear
let power_per_bin: Vec<f32> = fft_output
    .iter()
    .map(|c| c.norm_sqr())
    .collect();

// acceptable: manual loop when the iterator chain would be worse
let mut max = f32::NEG_INFINITY;
for &p in &power_per_bin {
    if p > max {
        max = p;
    }
}
```

Prefer iterators when they make the code clearer. Don't contort a complex loop into an unreadable
fold chain just to avoid a `for`. The goal is clarity, not purity.

### 3.7 No global mutable state — use the message channel / app state

This project has a message channel (`flume`) between engine and UI, and app state owned by the engine.
Don't reach for `lazy_static!`, `std::sync::Mutex<T>` singletons, or `static mut` to share state
across crates. Pass commands over the channel; the engine owns the live config and applies them on its
next iteration (atomic/mutex snapshot of the command queue, per `docs/ARCH_PLAN.md` §7.2). The GUI reads
atomics for simple metadata (buffer fill, xrun count) and receives events — never blocks on DSP.

If you feel the need for a global, ask: "should this be in the engine's state, passed explicitly, or
sent over the channel?" The answer is usually one of those.

### 3.8 `const` / `STATIC` for compile-time constants

For values known at compile time — default FFT size, common sample rates, default buffer sizes,
timeout durations:

```rust
// engine/src/dsp/mod.rs (example)
pub const DEFAULT_FFT_SIZE: usize = 1024;
pub const DEFAULT_SAMPLE_RATE_HZ: u32 = 2_048_000;
pub const COMMON_SAMPLE_RATES: &[u32] = &[2_048_000, 2_500_000, 4_096_000];
pub const AUDIO_BUFFER_SIZE_FRAMES: usize = 2048; // ~46 ms at 44.1 kHz
```

Use `const` for values. Use `static` only for genuinely process-global data (rare — prefer passing
state explicitly). Don't use `lazy_static`/`once_cell`/`OnceLock` for things that should be passed as
constructor arguments to avoid hidden initialization order.

### 3.9 YAGNI — don't over-engineer

This project's constraints (old hardware, LLM-debuggable logs, single-process RustIQ-style workspace)
are specific and real. But don't build for a future that isn't committed yet:

- Don't build a full DSP graph/tee: the fan-out is one ring buffer per consumer
  (`docs/ARCH_PLAN.md` §6).
- Don't add plugin loading before contributors need it (it's noted as a future possibility, not a goal).
- Don't build digital mode decoders before they're in scope (leave a hook, not an implementation).
- Don't add config persistence before the config format/location is decided (see §13).

The architecture deliberately leaves room (typed channel, `Radio` trait, fan-out point) for these
things later. That's different from building them now.

---

## 4. Error Handling Conventions

This project's error handling is shaped by two things: the logs must be LLM-debuggable (`docs/LOGGING_PLAN.md`),
and the audio callback / device layer must not panic on recoverable errors (`docs/AUDIO_PLAN.md` §8.3).

### 4.1 Structured errors with context (thiserror in engine)

In `engine/`, define domain errors with `thiserror`. Each variant should carry enough context that,
when it appears in a log event, the LLM can tell what was being attempted and with what parameters:

```rust
#[derive(Debug, Error)]
pub enum DspError {
    #[error("FFT of buffer {buffer_index} produced NaN/Inf — input may be degenerate")]
    FftNan {
        buffer_index: u64,
        #[source]
        source: std::num::FpErrorKind, // or whatever the real source is
    },
    #[error("demodulation of buffer {buffer_index} at {frequency_hz} Hz converged to silence — possible no-signal")]
    DemodSilence {
        buffer_index: u64,
        frequency_hz: u64,
    },
}
```

The `#[source]` field chains to the underlying cause. The `#[error("...")]` message is the
human-readable summary. Together they're the structured error the logging schema's `error` object
wants (kind + message + source chain), per `docs/LOGGING_PLAN.md` §5.

### 4.2 Operational errors vs bugs — treat them differently

| | Operational error | Bug |
|---|---|---|
| **What it is** | Expected failure the app can reason about: device disconnected, capture underrun, parse error, stream error from cpal | Logic error, invariant violated, NaN from a bad algorithm, unwrap on something that should be valid |
| **How to handle** | Return a structured error up the stack; the engine decides whether to recover (reopen device, continue with silence), report to GUI, or escalate | Panic with context *or* return a structured error up to main — but don't silently continue in a degraded state that masks the bug |
| **Where it surfaces** | In the logs as a typed event with `level` WARN or ERROR, `error.kind` set, domain fields present | In the logs as ERROR with backtrace + span context (if unrecoverable) or as a test failure |
| **Audio callback / device layer** | **Never panic here on a recoverable error.** Underrun → silence + xrun_count + WARN log (per `docs/AUDIO_PLAN.md` §8.3). Device disconnect → structured error, recovery path. | If a bug reaches the audio callback (e.g., a NaN sample), the callback should handle it safely (silence, log) rather than panic and kill the stream |

**Operational errors are recoverable and should have clear messages.** A device disconnect is not a
crash — it's an event. The engine logs it, reports it to the GUI, and either retries or waits for user
action. See `docs/AUDIO_PLAN.md` §8.3 (xrun handling, `cpal` error callback) and `docs/ARCH_PLAN.md` §5 (device
layer).

**Bugs should panic with context or return a structured error up to main.** A panic in the DSP thread
with a clear message + backtrace is acceptable (it's a bug, and the session is compromised). A panic in
`main` at startup is acceptable. A panic that kills the audio stream because the audio callback hit an
unexpected state is *not* acceptable — handle it safely in the callback and log the condition. See §14.

### 4.3 Log at the right level, don't double-log

Per `docs/LOGGING_PLAN.md` §9, each subsystem has its log levels. Use them:

- **ERROR** — something is wrong and the app can't proceed normally in that subsystem (device
  disconnect, stream error, pipeline failure). Include `error.kind`, `error.message`, source chain,
  and span context.
- **WARN** — something is degraded but recoverable (underrun recovered with silence, buffer near
  overflow, rate mismatch, persistent near-empty ring). First few underruns at WARN; persistent at INFO
  with buffer fill.
- **INFO** — normal operational events the LLM should see: session start/stop, FFT/DEMOD summary per
  buffer (peak bin, power dB, detected signal), stream setup, config load/save, startup (version,
  backend, language), shutdown.
- **DEBUG** — per-buffer stats (min/max/mean/power), underrun details, per-stage intermediate values
  when debugging a specific algorithm. Only when runtime level ≥ DEBUG and not compiled out.
- **TRACE** — per-iteration detail, compiled out in release (`release_max_level_info` on `tracing`).

**Don't log and return the same error redundantly.** If a function returns a `Result` and the caller
propagates it with `?`, don't also `error!()` at the call site unless you're adding context the error
type doesn't carry. Log at the point where the error is *handled* — converted to a user-facing message,
reported to the GUI, or becomes fatal. See §3.1.

### 4.4 User-facing error reporting in the UI

For errors that reach the user (device can't be opened, config can't be loaded, stream won't start),
use **`miette`** (with `tracing-error` for span context, per `docs/LOGGING_PLAN.md` §2/§5) to produce a
structured diagnostic — not a bare string in a label. The GUI should show something the user can act on
(device not found, check USB; rate mismatch, try a different buffer size) with the option to see more
detail. Don't dump a raw error chain into the UI unconditionally — summarize at the top, offer detail
on demand.

### 4.5 Never silently swallow errors

Every error path either: propagates (returns `Result`), handles (recovers with a clear action),
logs (at the right level with context), or escalates to the user. An `ok()`, `.unwrap()` on a `Result`
that's actually expected to fail sometimes, or a `match` with an empty `_ => {}` arm — all of these
are bugs. If an error genuinely can't happen, document why in a comment and use `unreachable!()` or
`expect("explain why")`, not silence.

---

## 5. Project Structure — Where Things Go

This is the workspace from `docs/ARCH_PLAN.md` §3, made concrete. When you add code, put it where it
belongs. Don't put engine code in `ui/`, don't put UI code in `engine/`, don't put protocol types in
either.

### 5.1 `messages/` — the shared protocol

Everything that crosses the engine↔UI boundary lives here. Both `engine` and `ui` depend on this
crate; neither depends on the other.

**What belongs here:**

- **Commands** (GUI → engine): `Command` enum — `Tune(Frequency)`, `SetSampleRate(SampleRate)`,
  `SetGain(Gain)`, `SetDemodMode(DemodMode)`, `Start`, `Stop`, `SetFilter { cutoff: ... }`, etc.
  Each variant carries a typed domain value, not a string or raw number.
- **Events** (engine → GUI): `Event` enum — `SpectrumUpdate(Vec<f32>)`, `WaterfallRow(Vec<f32>)`,
  `StateUpdate(StateSnapshot)`, `DeviceEvent(DeviceEvent)`, `AudioStatus(AudioStatus)`,
  `ErrorEvent(engine::Error)`. Events carry snapshots/aggregates, not raw buffers.
- **State snapshot** — `StateSnapshot` struct: current frequency, sample rate, gain, demod mode,
  device status, lock state, audio status (level, buffer fill, xrun count), etc. The GUI reads this;
  it's the typed view of engine state.
- **Domain types** — `Frequency`, `SampleRate`, `Gain`, `DemodMode`, `DeviceId`, `VfoId`,
  `ChannelConfig`, `FilterParams`, `Bandwidth`, `SsbSide`, etc. Defined once, used everywhere.
- Not config file types: the file format lives in `settings/`. `messages/` has the checked values
  the rest of the app uses, with no serde or TOML.

**What does NOT belong here:** DSP logic, device drivers, audio code, GUI code, logging instrumentation.
`messages/` is types only.

### 5.1a `settings/` — configuration files

The file format and key spellings, loading, saving, migration and choice of config directory. Only the
binary depends on it. `engine/` and `ui/` receive typed values and never read or write files. See
`docs/CONFIG_ARCH_DECISIONS.md` §16.

### 5.2 `engine/` — DSP + device + audio + scheduler

The real-time work. Depends on `messages` for events it emits and commands it receives. Owns:

- **Device layer** — `Radio` trait + native drivers (RTL-SDR first) + SoapySDR fallback. See
  `docs/ARCH_PLAN.md` §5. Where a new device backend goes: `engine/src/device/<backend>.rs`, implementing
  the `Radio` trait. The trait is in `engine/src/device/mod.rs` (or a `trait.rs`).
- **DSP pipeline** — FFT (realfft/rustfft), windowing, spectrum computation, waterfall row
  generation. Where new DSP code goes: `engine/src/dsp/<module>.rs` (e.g., `fft.rs`, `window.rs`,
  `spectrum.rs`, `waterfall.rs`).
- **Demodulators** — each demodulator is a stage in `engine/src/demod/`. Where a new demodulator goes:
  `engine/src/demod/<name>.rs` (e.g., `am.rs`, `fm.rs`, `ssb.rs`, `cw.rs`), with a shared interface
  (trait or enum dispatch) in `engine/src/demod/mod.rs`. The `DemodMode` enum variant is in
  `messages/`. See the concrete example in §5.4.
- **Audio output** — cpal stream setup + ringbuf + rubato SRC + audio callback. Where audio code goes:
  `engine/src/audio/mod.rs` (and sub-modules as needed). Follow `docs/AUDIO_PLAN.md` for the threading
  model and callback rules.
- **Scheduler / engine loop** — the DSP thread's main loop: pull from device ring buffer, run FFT,
  run demod, run SRC, push to audio ring buffer, emit events. Where it goes: `engine/src/engine/mod.rs`
  (or `scheduler.rs`).
- **Fan-out** — the point where the IQ stream splits to spectrum sink, waterfall sink, demodulator(s),
  recorder, audio. Where it goes: `engine/src/fanout/mod.rs` (or inline in the engine loop until the
  implementation is decided — see §13).
- **Recorder** (optional) — IQ recording (RAW/SigMF) + demodulated audio recording (WAV/hound). Where
  it goes: `engine/src/recorder/mod.rs`. Gated behind a feature or demod-mode gate.

### 5.3 `ui/` — slint GUI + message channel consumer + log verbosity toggle

Depends on `messages` for commands and events. Owns:

- **slint UI** — `.slint` files (UI markup) + generated Rust code + the slint component tree. Where
  GUI code goes: `ui/src/` with `.slint` files alongside or in `ui/resources/`. The `.slint` files are
  the UI; Rust is the logic. See §6.
- **Message channel consumer** — the `flume` receiver that consumes `Event`s from the engine and
  updates UI state / triggers redraws. Where it goes: `ui/src/channel.rs` (or `message_consumer.rs`).
- **Log verbosity toggle** — the `reload::Layer` handle + the GUI hotkey/signal that calls
  `reload_handle.modify(...)`. Where it goes: `ui/src/verbosity.rs` (or part of the channel consumer).
  This is a GUI feature per `docs/LOGGING_PLAN.md` §8. The toggle itself is logged.
- **App state** — the UI-side state struct that the slint components render from (snapshot of engine
  state + local UI state). Where it goes: `ui/src/state.rs`. This is plain Rust, not owned by slint.

### 5.4 `src/main.rs` — wiring + logging subscriber init + channel creation + startup

The binary. It:

1. Initializes the logging subscriber (per `docs/LOGGING_PLAN.md` §8 — JSON layer + non-blocking appender +
   reload::Layer + root session span with `trace_id`).
2. Creates the `flume` channel (commands + events, typed from `messages/`).
3. Starts the engine (DSP thread, device, audio) — passing it the command channel sender and event
   channel receiver as needed.
4. Starts the UI (slint app) — passing it the command channel receiver and event channel sender.
5. Runs — keeps the `WorkerGuard` alive, handles fatal errors with `anyhow`/`miette`.

`main.rs` is thin. It wires; it doesn't own DSP logic, device logic, or GUI logic.

### 5.5 Concrete examples: where does new code go?

**Adding a new demodulator (e.g., a CW decoder):**

1. Add a variant to `DemodMode` in `messages/src/lib.rs` (e.g., `DemodMode::Cw` or
   `DemodMode::FsK` — see §13.6 about leaving room for digital modes).
2. Create `engine/src/demod/cw.rs` with the demodulator implementation — a function or struct that
   consumes IQ and produces audio samples at `R_demod`.
3. Wire it into the demod dispatch in `engine/src/demod/mod.rs` (add a `match` arm).
4. Add a test in `engine/tests/demod/cw.rs` (or `engine/src/demod/tests.rs`) with a synthetic tone —
   known input, known output. See §9.
5. Update the demodulator documentation / README if the demod mode is user-facing.

**Adding a new device backend (e.g., HackRF):**

1. Create `engine/src/device/hackrf.rs` implementing the `Radio` trait.
2. The `Radio` trait is in `engine/src/device/mod.rs` (or `trait.rs`). Keep the trait stable — new
   backends implement it, they don't change it.
3. Register the backend in device enumeration (wherever that lives — `engine/src/device/mod.rs` or a
   discovery module).
4. Add a test with a simulator/loopback, not real hardware, in CI. See §9.

**Adding a new log event type:**

1. Add the event to the appropriate `Event` variant in `messages/src/lib.rs` (if it crosses the
   channel) *or* instrument the subsystem directly with `tracing` (if it's internal to engine/ui).
2. Use the stable field names from `docs/LOGGING_PLAN.md` §4 (e.g., `frequency_hz`, `sample_rate_hz`,
   `buffer_index`, `fft_size`, `gpu_backend`). Don't invent new field names without checking the schema.
3. Log at the level from `docs/LOGGING_PLAN.md` §9 for that subsystem.
4. If the event carries a domain value, make sure it's typed (from `messages/`), not a string.

**Adding a new domain type (e.g., `Bandwidth`):**

1. Put it in `messages/src/lib.rs` with `#[derive(Debug, Clone, Copy, PartialEq, Eq)]` (and `Hash`
   if it'll be a map key).
2. Use it in `Command`/`Event`/`State` variants in `messages/` where relevant.
3. Use it in `engine/` for the actual demod/filter logic.
4. Don't duplicate it across crates — `messages/` is the single source of truth for domain types.

**Adding a new command or event:**

1. Add a variant to `Command` or `Event` in `messages/src/lib.rs`.
2. Handle the command in the engine's command-processing loop (`engine/`).
3. Emit the event from the engine where the condition occurs (`engine/`).
4. Consume the event in the UI's message channel consumer (`ui/`) and update UI state / trigger redraw.
5. Don't put the command handling logic in the GUI — the GUI sends the command; the engine applies it.

### 5.6 Testing tree

- **Unit tests** live in their own file, never in the code's: `foo.rs` ends with
  `#[cfg(test)] mod tests;` and the tests are in `foo/tests.rs` (for `mod.rs`, `lib.rs` and
  `main.rs`, in `tests.rs` beside it). The module is still a child, so `use super::*;` reaches
  private items. `tests/project_layout.rs` fails on an inline test module.
- **Integration tests** in `engine/tests/` (or `messages/tests/`, `ui/tests/`) exercising the public
  API. If the workspace has a `tests/` directory at the root, use it for cross-crate integration tests.
- **GUI tests** — prefer integration-style tests over unit testing `.slint`; test the channel/state
  machine in `ui/tests/`. See §9.

Don't put tests inside `messages/` for engine logic, or inside `ui/` for DSP logic. Tests live with the
code they test, or in a `tests/` dir at the crate root.

---

## 6. GUI Work — Follow `docs/GUI_PLAN.md`

`docs/GUI_PLAN.md` is the GUI decision doc. It is **not** a vague "decide later" — slint is the decided
framework, the backends are decided, and the waterfall sketch is there. Read it before touching GUI
code. This section is the parts of `docs/GUI_PLAN.md` that most affect day-to-day coding.

### 6.1 slint is the framework — use it, don't second-guess it in code

slint 1.19.x. Declarative `.slint` markup + Rust logic. The `.slint` files are the UI; Rust is the
logic + message channel. The GUI is a thin layer over a plain-Rust app state / DSP / device core. The
GUI framework lives behind `ui/` so `engine/` and `messages/` have zero GUI dependency.

**State = plain Rust struct(s)** owned by the app, not by slint. The GUI renders from / mutates this
state. This keeps state testable without a window and avoids sync bugs between data and UI.

**Model side effects as messages** (commands down, events up). The `update`/handler converts a message
into a state change or a channel send. Don't put business logic in `.slint` callbacks beyond forwarding
to the channel.

```
GUI thread (slint)          message channel (flume)           DSP engine thread
───────────────             ────────────────                  ────────────────
  .slint UI  ───────────────►  commands down  ──────────────►  engine applies
     ▲                       ◄────────────  events up  ────────  (spectrum, waterfall,
     │                         (typed from messages/)            state, status, audio metadata)
     │                                                            
     └── reads atomics: buffer_fill, xrun_count (audio)
     └── log verbosity toggle ──► reload::Layer (app)
```

### 6.2 Backend selection — software as baseline, femtovg as GPU path

Per `docs/GUI_PLAN.md` §6:

| Scenario | Backend |
|---|---|
| Baseline / guaranteed to run (old Intel, Pi, headless) | **software** — `renderer-software` feature, `SLINT_BACKEND=software` |
| Linux 2010 Core i (Ironlake) | **software**; femtovg untested, deferred |
| Linux old Intel (Sandy/Ivy Bridge) | **femtovg** (GLES 2.0) via Mesa, fallback software — `SLINT_BACKEND=femtovg` |
| Raspberry Pi 4/5 | **femtovg** (GLES 2.0) via vc4/v3d — `renderer-femtovg`, `SLINT_BACKEND=femtovg` |
| Raspberry Pi 2/3/Zero | **software** (femtovg may be heavy for Cortex-A7/A5) |
| Windows 2010 Core i (Ironlake) | **software** (no Windows 10 Intel graphics driver found) |
| Windows old Intel (HD 2000/3000) | **software** as baseline (femtovg unverified on old-Intel-Windows — treat as untested until you test it) |
| Modern desktop | femtovg (GLES 2.0) |
| Headless / CI / offscreen | slint software (framebuffer model) |

**Default deployment posture:** software renderer as the guaranteed-working baseline; add femtovg as
the GPU path for Linux old Intel (Mesa GLES) and Pi 4/5 (vc4/v3d GLES), keeping software as the
documented fallback. Test on real old-Intel + real Pi hardware early — don't assume femtovg is smooth
there, and don't assume the software fallback is acceptable at the res/refresh you want.

### 6.3 GUI performance — profile first, don't re-render the whole waterfall on every pixel

The waterfall is the performance-sensitive part. Per `docs/GUI_PLAN.md` §7:

1. Keep a **circular buffer of FFT frames** (each frame = one waterfall row/column depending on scroll
   direction) → a 2D pixel buffer representing the waterfall image.
2. Render the waterfall as a slint `Image` from that pixel buffer:
   - On **femtovg (GPU)**: slint uploads the image as a texture and blits it — the cheap pattern.
   - On **software (CPU)**: slint rasterizes the image to a pixel buffer on the CPU — fine at modest
     size/refresh, expensive at high res/high refresh on weak silicon.
3. Overlay the **spectrum trace** as a line/polyline/chart widget on top.
4. **Only redraw when new data arrives.** Don't poll the render loop for the waterfall. Drive the
   waterfall from the DSP samples handed over by the background DSP path.

**Performance expectation (honest, from `docs/GUI_PLAN.md` §7):**
- **GPU (femtovg) on GLES 2.0-capable hardware:** comfortable at typical SDR resolutions and refresh
  rates. This is the path to default where available.
- **CPU (software) path:** doable, ceiling is CPU × resolution × refresh. Fine at modest
  resolution/refresh (e.g., waterfall band ~1024×300–768, modest per-frame refresh) on a Pi 4/5 or a
  decent old Core i; on a Pi 3/Zero or a 1st-gen Core i at 1080p it'll be the budget-constrained path.
- **Windows old Intel:** GPU path (femtovg) unverified for the waterfall; treat software as the fallback
  there until tested, and cap res/refresh if software isn't smooth enough.

**If working on GUI performance, profile first.** Don't add perf hacks that hurt readability without
measured benefit. On the CPU path, the things that actually matter: the waterfall resolution, the
refresh rate, and how often the pixel buffer is rebuilt. On the GPU path, texture upload frequency and
blit cost. Measure on the target hardware before optimizing.

### 6.4 Don't add a GUI dep until the framework + backend config is committed

This is already done for the GUI framework (slint decided). But the principle still applies: don't add
*additional* GUI deps (a charting crate, a custom widget library, a third-party slider) until the
framework + backend config is committed *and* you've confirmed slint's widget richness covers what you
need. The open question in `docs/GUI_PLAN.md` §7 / `docs/ARCH_PLAN.md` §12.7 is whether slint's std widgets +
custom controls cover frequency entry, gain sliders, demodulator selection, menus, and docking/resizable
panels. Resolve that before adding GUI deps that work around a perceived gap.

### 6.5 `.slint` files — practical notes

- `.slint` files are compiled by slint's build script into Rust code. Syntax/type errors in `.slint`
  show up as Rust compile errors. `cargo build` is the compile step for them.
- The generated code is Rust — you can trace through it if needed, but prefer working at the `.slint`
  + slint component API level.
- Properties/state that cross to the engine should be typed (`messages::Frequency`, etc.), not
  strings. The `messages/` types are the contract.
- Callbacks in `.slint` should forward to the channel consumer, not do DSP. If a callback needs to
  compute something, compute it in `ui/` Rust code (from snapshot state) or ask the engine via command
  and wait for the event.

### 6.6 Adding a control to the window

A new control follows one path: a `.slint` callback, the `Link` in `ui/src/window.rs`, a `ViewModel`
method returning a `Command`, an arm in `Controller::handle` (no catch-all), and a `State` back.

- Answer every command with a `State`: the window counts answers to know when it may rewrite its
  controls (`Shown::awaiting`).
- **Do not rewrite a control the user is using.** `Shown` writes text boxes and lists only when the
  value changes, and rewrites a submitted box only when the answer arrives. Sliders, lists and
  checkboxes are left alone while an answer is awaited. Step buttons or sliders that send several
  changes quickly must not compute from a value the window has not received yet (see the relative
  `StepVfoFrequency` command).
- The controller owns the live values (`Defaults`), so changes made while stopped apply at the next
  Start.
- The window test draws off-screen with `MinimalSoftwareWindow` and sends simulated keys and
  scrolling. The platform can be set once per test process, so there is **one** such test; extend
  it. It cannot open a second window, so the scanner window is tried by hand. To see a layout
  without a display, temporarily add an ignored test that renders into a pixel buffer and writes an
  image, then remove it. `engine/tests/controller.rs` has a fake radio and sound card.

---

## 7. DSP / Performance / Threading — Follow `docs/ARCH_PLAN.md` and `docs/LOGGING_PLAN.md`

### 7.1 CPU DSP with realfft/rustfft + rubato, not GPU compute

This is settled in `docs/ARCH_PLAN.md` §4 and §2. The prior DSP+GPU compute research concluded GPU compute
for DSP fails on Intel HD 2000/3000 and is uncertain on Pi 4/5. CPU FFT via `realfft`/`rustfft` + SIMD
(AVX/NEON) is portable and fast enough for typical SDR bandwidths. Use:

- **`realfft`** + **`rustfft`** for FFT. `realfft` (wraps `rustfft`, ~2× on long even-length real
  FFTs) for real baseband; `rustfft::FftPlanner` directly for complex IQ. Plan once, reuse via
  `Arc<dyn Fft>`, drop the planner after planning.
- **`rubato`** for SRC. Pure Rust, real-time-safe chunk processing (`process_into_buffer` into
  pre-allocated buffers since v0.11). `Fft` resampler for the common fixed-ratio case; `Async::new_sinc`
  or `Async::new_poly` for variable ratio / clock drift.
- **Hand-rolled FIR via rustfft (overlap-add / FFT-based fast convolution)** for narrowband decimation,
  or CuteDSP/signal_processing if they mature. The Rust DSP ecosystem is weak in general-purpose FIR/IIR
  crates at production maturity; don't add an immature FIR crate just to avoid writing a convolution.
- **Filtering scope:** decimation filter for channelizing (selecting the demod passband), simple RF
  front-end filtering if needed. Not a general filter library.

**Don't add DSP deps until the DSP stack is committed** (realfft/rustfft, rubato). They're decided in
`docs/ARCH_PLAN.md`; `rustfft` is in `Cargo.toml`, `realfft` and `rubato` are not yet. Per `CLAUDE.md` §8, the same discipline applies to DSP deps
as to GUI deps.

### 7.2 Separate demodulation and spectrum workers

Per `docs/DSP_ARCH_DECISIONS.md`: device capture, one demodulation worker and a separate spectrum
worker, so a slow FFT can't delay audio. Later, a disk writer for recording. The roles are fixed, not
scaled by core count. A setting for the number of demodulation workers (default 1) comes with multiple
VFOs. Audio and recording take priority over the display; any lost samples are counted and logged.

### 7.3 Ring buffers between stages — lock-free, non-blocking

Per `docs/ARCH_PLAN.md` §6 and `docs/AUDIO_PLAN.md` §8.3:

- **Device → consumer ring buffers:** one fixed-size single-producer, single-consumer ring per
  consumer (`ringbuf::HeapRb` or similar). Capture copies each block into every ring and never blocks.
  The spectrum ring may drop data. Consumers are added and removed between blocks, by message.
- **DSP → audio ring buffer:** fixed size (`ringbuf::HeapRb<f32>`), DSP thread pushes, audio callback
  pops. Size tuned per target (larger on Pi / old Intel HD, smaller on modern desktop).
- **DSP → GUI event channel:** `flume` channel, typed events. The GUI reads snapshots/events, never
  blocks on DSP.
- **Double buffering for waterfall:** DSP writes a new row, GUI reads the previous row. Avoids locking
  the render path.

**Audio callback rules (strict, from `docs/AUDIO_PLAN.md` §8.3):**
- Only pop from the ring buffer and copy samples into `&mut [f32]`.
- On empty: fill remainder with silence (or a very low noise floor — not a loud pop), increment
  `xrun_count`, log at WARN (first few) / INFO (if persistent).
- Never do DSP, SRC, allocation, or blocking waits in the callback.
- Pre-allocate everything (ring buffer, SRC output buffers, etc.) at startup.

### 7.4 Don't allocate in the hot path

- FFT is pre-planned (plan once, reuse). Don't re-plan per buffer.
- Ring buffers are pre-allocated at startup.
- SRC buffers are pre-allocated and reused (rubato `process_into_buffer` into a pre-allocated buffer).
- The audio callback allocates nothing.
- The DSP loop should allocate nothing on the steady path. If you find an allocation in the DSP loop,
  ask whether it can be pre-allocated or moved out of the loop. If it can't, that's a real constraint
  to document — not something to ignore.

### 7.5 Profile before optimizing; don't guess

Per `docs/ARCH_PLAN.md` §1 (portability first) and the general principle: don't add perf hacks that hurt
readability without measured benefit. On the target hardware (Pi, old Intel HD), measure before you
optimize. The things that matter on weak hardware: FFT size, demod complexity, ring buffer sizes, SRC
ratio, waterfall resolution/refresh. Optimize the ones profiling shows are bottlenecks. Don't optimize
the ones you guess are bottlenecks.

### 7.6 Simulator / debug mode for testing DSP without hardware

Per `docs/ARCH_PLAN.md` §12 and `docs/AUDIO_PLAN.md`: have a way to test the DSP pipeline without real hardware.
Write to file, loopback, synthetic signal generator — whatever fits. This is essential for CI (no real
hardware in CI) and for testing demodulators with known inputs. The debug WAV output path (via `hound`)
is one option; a synthetic IQ generator is another. Don't require real hardware to test the DSP.

---

## 8. Dependencies — When and How

### 8.1 The discipline

Don't add deps lightly. The project has a specific set of constraints (target hardware, LLM-debuggable
logs, real-time audio, clean crate boundaries) and a specific set of settled decisions (slint for GUI,
realfft/rustfft + rubato for DSP, cpal + ringbuf + rubato for audio, tracing stack for logging). Adding
a dep that contradicts or duplicates those needs a reason.

Per `docs/ARCH_PLAN.md` §14 / `CLAUDE.md` general principle: **don't add a dep before the decision it
depends on is committed.** The DSP/audio crates are decided in the plan docs; `rustfft` is in, the rest
are not yet. Add them once the plan docs are committed as the source of truth, not before.
(`tracing` and `tracing-subscriber` are the logging deps that are already in; see
`docs/LOGGING_PLAN.md` for what is still outstanding. `ringbuf` and `flume` are in for the fan-out.)

### 8.2 For new deps: check before adding

Before adding any dependency, check:

1. **License** — must be GPLv3-compatible. The project is **GPL-3.0-only** (§13.1); slint is taken
   under its GPLv3 option. Verify with `cargo deny check` (`deny.toml` holds the allow-list);
   the crate must not introduce a GPL-2.0-only, AGPL-only, or proprietary license.
2. **Maintenance** — recent releases, active issues, responsive maintainers. A crate with no release in
   2+ years or a stalled issue tracker is a risk.
3. **API ergonomics** — does it fit the project's patterns (typed domain values, structured errors,
   `tracing` instrumentation)? A crate that forces you to use stringly-typed APIs or global state is a
   poor fit.
4. **Pure Rust vs C bridge** — prefer pure-Rust unless a C bridge is unavoidable and well-bounded. For
   device libraries (e.g., a native SDR driver), isolate the C/FFI behind a small module with a Rusty
   interface, not scattered across the codebase. See §8.4.
5. **Transitive deps** — prefer crates that don't pull in heavy transitive deps. A DSP crate that pulls
   in a windowing toolkit is wrong; a GUI crate that pulls in a DSP library is wrong.
6. **MSRV vs our MSRV** — check the crate's MSRV against the project's MSRV (set in `Cargo.toml`). If
   the project targets old hardware, the MSRV matters for the toolchain as well as the crates.

### 8.3 Document the dependency decision

When you add a dep, document the decision briefly in the PR/commit message: what the dep is for, why it
was chosen over alternatives, what the license is, and what the MSRV implications are. This is
especially important for the settled deps (slint, realfft/rustfft, rubato, cpal, ringbuf, hound,
tracing stack) — the commit that adds each should carry the rationale so the decision is traceable.

### 8.4 C deps / FFI — isolate behind a small Rusty interface

For device libraries that require C bindings (e.g., a native SDR driver that wraps a C library), keep
the FFI isolated in one module with a Rusty interface (the `Radio` trait, or a device-specific struct
that implements it). Don't let `unsafe` FFI calls scatter across the engine. The device layer in
`engine/src/device/` is the natural place. The `Radio` trait is the boundary — backends implement it,
they don't leak FFI through it.

### 8.5 Removing deps is fine — don't accumulate

If a dep is no longer used, remove it. If a dep was added speculatively and the decision changed, remove
it. Don't accumulate unused deps "just in case." The workspace manifest should reflect what's actually
used.

---

## 9. Testing

### 9.1 What to test and how

| What | How | Why |
|---|---|---|
| **DSP: FFT** | Unit test with known input → known output (e.g., a pure tone at a known frequency → peak at the expected bin; a DC signal → bin 0; a window's sum property). Test realfft and rustfft paths separately if both are used. | FFT correctness is foundational; a wrong FFT breaks spectrum + waterfall + demod. |
| **DSP: demodulators** | Test each demodulator with synthetic signals: tone (AM), FM sweep (FM), carrier + modulation (SSB), CW tone. Known input → known audio output (or known demodulated metric). | Demodulators are the part users hear; getting them wrong is visible and hard to debug without a test. |
| **DSP: SRC** | Test rubato resampler with known input at `R_demod` → expected output at `R_device`. Test fixed-ratio and variable-ratio paths. | SRC in the audio path must be correct or audio is pitch-shifted / glitchy. |
| **Device backends** | Test with a simulator / loopback, not real hardware, in CI. Mock the `Radio` trait or use a simulated device that produces known IQ. | CI has no real hardware; real hardware tests are flaky and not portable. |
| **Message protocol** | Test commands → events in isolation: send a `Tune` command, verify the engine emits the expected `StateUpdate` event; send a `Start` command, verify the engine emits the expected `DeviceEvent`. | The channel is the engine↔UI contract; testing it catches protocol bugs before the GUI depends on them. |
| **Error paths** | Test device disconnect, underrun, parse error: verify the engine logs the right event at the right level, emits the right error event to the GUI, and either recovers or escalates as expected. | Error handling is LLM-debuggable only if it's tested; a broken error path produces broken logs. |
| **GUI: channel / state machine** | Integration-style tests over the channel: send commands, receive events, verify the UI state updates correctly. Test the log verbosity toggle (reload::Layer) separately. | The `.slint` files are hard to unit-test; test the logic around them instead. |
| **Audio: ring buffer / callback** | Test the ring buffer push/pop behavior, the silence-on-empty behavior, the xrun count increment, the buffer fill snapshot. Mock the cpal callback. | The audio callback is the strictest hot path; test its rules directly. |
| **Config load/save** | Test config serialization/deserialization with known config; test that loading a config produces the expected state; test that saving preserves the state. | Config persistence is user-visible and must round-trip correctly. |

### 9.2 DSP tests with synthetic signals — concrete pattern

```rust
// engine/tests/demod/am.rs (example)
use engine::demod::am::demod_am;
use num_complex::Complex32;

fn test_demod_am_carrier_only() {
    // A pure carrier at the center frequency → demodulated AM should be a DC-level audio signal
    let sample_rate = 2_048_000;
    let freq = 1_000_000; // 1 MHz carrier, 1 kHz offset from a 999 kHz IF, etc. — pick something testable
    let iq: Vec<Complex32> = (0..4096)
        .map(|n| {
            let phase = 2.0 * std::f32::consts::PI * freq as f32 * n as f32 / sample_rate as f32;
            Complex32::new(phase.cos(), phase.sin())
        })
        .collect();
    let audio = demod_am(&iq, sample_rate);
    // Expected: audio is essentially constant (DC), within a small tolerance
    let max_amplitude = audio.iter().map(|s| s.abs()).max_by(|a, b| a.partial_cmp(b).unwrap()).unwrap();
    assert!(max_amplitude < 1e-3, "AM demod of pure carrier should be ~DC, got {max_amplitude}");
}
```

Use `propertree` / `proptest` for property-based tests where sensible (e.g., FFT invertibility,
demodulator invariance to phase, SRC round-trip). Property-based testing is welcome for DSP where it
adds coverage of the important/dangerous logic.

### 9.3 CI: no real hardware required

CI should run `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test`, and
`cargo build` (debug + release). Tests must not require real hardware. Device backend tests use a
simulator/loopback. DSP tests use synthetic signals. GUI tests use the channel/state machine. If a test
needs a real device, it's not a CI test — it's a manual smoke test on target hardware.

### 9.4 Coverage is a guide, not a goal

Cover the important/dangerous logic: FFT correctness, demodulator correctness, SRC correctness, error
paths (device disconnect, underrun, parse error), message protocol (commands → events), audio callback
rules (silence-on-empty, xrun count, no allocation). Don't chase a coverage percentage for its own sake.
A 100%-covered trivial getter is less valuable than a tested demodulator edge case.

---

## 10. Logging — Follow `docs/LOGGING_PLAN.md`

`docs/LOGGING_PLAN.md` is the logging decision doc. The stack (tracing + tracing-subscriber JSON +
tracing-appender + reload::Layer + miette + tracing-error) is decided; the schema is decided; the
per-subsystem levels are decided. This section is the coding rules that follow from it. Once the stack is
in `Cargo.toml`, these rules are enforceable in review.

### 10.1 Use `tracing`, not the `log` crate

The chosen stack is `tracing` + `tracing-attributes` + `tracing-subscriber` + `tracing-appender` +
`reload::Layer` + `miette` + `tracing-error`. Instrument with `tracing` spans and events, not `log`-
crate macros. The `tracing` spans give the causal hierarchy the LLM needs for correlation.

### 10.2 Structured events with the schema in `docs/LOGGING_PLAN.md` §4

Use the stable field names. The single most important LLM-friendliness rule: **consistent field names
across the whole project.** `trace_id` in one module, `correlation_id` in another, `session_id` in a
third means the LLM has to guess. Use the schema:

| Field | Use |
|---|---|
| `timestamp_wall` | ISO 8601 UTC — set by the subscriber (chrono feature), not manually. |
| `timestamp_monotonic_ns` | Set by the subscriber. |
| `level` | Set by the macro (`info!`, `warn!`, etc.). |
| `target` | The crate/module path — `tracing` sets this from the module; use it. |
| `file` / `line` | Set by the subscriber (`with_file`, `with_line_number`). |
| `thread` | Set by the subscriber. |
| `trace_id` | Propagated from the root session span — set at session entry, inherited by child spans. |
| `span_id` / `parent_span_id` | Set by the subscriber from the span hierarchy. |
| `event` | A stable string name — `event = "fft_completed"`, not a prose sentence. |
| `summary` | A concise one-liner — the "elevator pitch" of the event. |
| `domain.*` / top-level domain fields | `frequency_hz`, `sample_rate_hz`, `buffer_index`, `fft_size`, `fft_window`, `fft_overlap`, `gain_db`, `device_id`, `vfo_id`, `gpu_backend`, `render_frame_count`, `viewport_size`, etc. — the SDR/DSP/rendering fields from `docs/LOGGING_PLAN.md` §4. |
| `error` | Structured error object (kind + message + source + backtrace + span_trace + context) — never a bare string. |

Add domain-specific fields as top-level fields when relevant (the schema allows this), or in a `domain`
object. Don't invent new field names without checking the schema.

### 10.3 The hot-path logging rules (this is the part that kills the app if you get it wrong)

Per `docs/LOGGING_PLAN.md` §7, these are the rules for the capture/DSP/audio hot path:

1. **Use `#[tracing::instrument(skip_all, name = "...")]` on hot functions** to avoid recording all
   arguments. Then emit only the scalars you care about: `tracing::debug!(buffer_index = self.index,
   fft_size = buffer.len())`. For the hottest functions, skip `#[instrument]` entirely and emit one
   summary `info!`/`debug!` per buffer.
2. **Use `release_max_level_info` (or `release_max_level_warn`) in release builds.** This compiles out
   `debug!`/`trace!` entirely — zero code, zero cost. On the Pi and old Intel HD in release, the
   capture loop has no logging code at all unless you explicitly build a verbose binary to debug a
   specific failure. This is the strongest guarantee and the right default for low-end hardware.
3. **Never use `?large_struct` or `%complex_display` in `trace!`/`debug!` on the capture/DSP hot path.**
   Only pass scalars as fields. The `Debug`/`Display` impl runs unconditionally at the call site even
   when the level is disabled — that's the critical gotcha. Reserve `?`/`%` for `info!`/`warn!`/`error!`
   outside the hot loop, or wrap in an explicit `if tracing::enabled!(Level::DEBUG)` guard.
4. **Log per-buffer summaries at INFO, per-buffer stats at DEBUG (only when runtime level ≥ DEBUG and
   not compiled out), sampled detail at TRACE (compiled out in release).** Never per-sample. Never log
   raw buffers.
5. **Use `if tracing::enabled!(Level::DEBUG)` to guard any moderately expensive per-buffer computation
   that exists only for logging.** E.g., computing a spectral peak for logging purposes — guard it so it
   only runs when DEBUG is enabled.
6. **File output: `tracing-appender::non_blocking` + rolling hourly files.** Keeps the capture thread
   from blocking on disk I/O. Keep the `WorkerGuard` alive (don't drop it early, or buffered logs are
   lost).
7. **For render performance, log one INFO per frame** with frame count, duration, dropped bool, GPU
   backend, viewport size. Not per-pixel or per-draw-call.

### 10.4 Never log raw sample buffers or raw GPU framebuffers

Per `docs/LOGGING_PLAN.md` §6: raw RF/audio samples (millions/sec → gigabytes/min) and raw GPU
framebuffers/textures (same) are never logged. For high-volume data, log aggregates: counts, sizes,
min/max/mean/RMS/power in dB, detected-signal booleans, rates. If a specific buffer is anomalous, log
its stats + index + timestamp + a hash/fingerprint — not the raw samples. If "first N samples" is
genuinely needed for a suspicious buffer, log them with an explicit cap (e.g., 16) and document the cap.

This rule applies in `engine/` (capture, DSP, demod, audio), in `ui/` (GPU render), and anywhere else
samples or framebuffers flow.

### 10.5 Per-subsystem log levels (from `docs/LOGGING_PLAN.md` §9)

| Subsystem | ERROR | WARN | INFO | DEBUG | TRACE |
|---|---|---|---|---|---|
| **Capture thread (hot)** | device disconnect, read error, fatal underrun | underrun (recovered), buffer near overflow | session start/stop, buffer summary (count, size, rate), every N buffers a detailed summary, device connected/disconnected | per-buffer stats (min/max/mean/power), underrun details | sampled per-buffer detail — compiled out in release |
| **DSP thread** | pipeline failure, NaN/Inf | algorithm convergence failure, filter overflow | FFT/DEMOD/decode summary per buffer (peak bin, power dB, detected signal bool), decode result | per-stage intermediate values (only when debugging a specific algorithm) | per-iteration detail — compiled out in release |
| **GUI thread (slint)** | GUI init failure | render frame drop + reason, GPU backend fallback activated | render frame (frame count, duration ms, dropped bool, GPU backend), window events, device events, user command + result | user interaction details, layout recalc | rarely needed; GUI is not the hot path |
| **App level** | fatal errors (with full span context + backtrace) | degraded mode (e.g., software renderer fallback on old Intel HD) | startup (version, backend, language, config source), shutdown | — | — |

Log at the level the subsystem table says. Don't log everything at INFO (floods the LLM) or everything
at TRACE (compiled out anyway in release, but wasteful in debug builds). Don't log DSP per-buffer detail
at INFO in release if the capture rate is high — the per-event JSON cost matters on weak hardware
(`docs/LOGGING_PLAN.md` §10.5 question 5).

### 10.6 Dynamic verbosity — `reload::Layer` for capturing a failing session

Per `docs/LOGGING_PLAN.md` §8, the GUI hotkey / signal / IPC calls `reload_handle.modify(...)` to bump
per-module verbosity for a failing session without restarting. The toggle itself is logged. This is a GUI
feature (`ui/` owns the `reload_handle` and the hotkey). Don't recompile to get verbose logs — use the
runtime toggle. Show a visible indicator ("Verbose logging ON") so the user/tester knows to reproduce the
bug now.

### 10.7 Log errors with kind + message + source chain + backtrace + span context, not a string

Per `docs/LOGGING_PLAN.md` §5: when an error is logged, the `error` object should carry `kind` (stable enum,
not prose), `message` (human-readable), `source` (cause chain), `backtrace` (array of `{file, line, sym}`
frames, captured via `std::backtrace::Backtrace::capture()` on panic/unrecoverable error), `span_trace`
(the spans active at the error site, via `tracing-error`'s `SpanTrace::capture()` + `ErrorLayer`), and
`context` (what was being done, with what parameters). Use `miette` + `tracing-error` for this. The
`thiserror`-defined error types carry the `kind` and `message`; `tracing-error` adds the `span_trace`.

### 10.8 Log config load/save, startup, shutdown

Per `docs/LOGGING_PLAN.md` and `docs/ARCH_PLAN.md` §9: log at app-level INFO on startup (version, backend, language,
config source), on config load/save, and on shutdown. The session `trace_id` is generated at session entry
and propagated to all threads via the root span + the message channel. Log the `trace_id` at session entry
so the LLM can filter by it.

---

## 11. Documentation

### 11.1 Doc comments on public APIs

Public items get `///` doc comments. Use the canonical sections where relevant: `# Examples`, `# Errors`,
`# Panics`, `# Safety` (`docs/LOGGING_PLAN.md` cites the Microsoft Rust Guidelines canonical docs pattern).
First doc sentence ≤ 15 words and skimmable. For DSP functions, the `# Errors` and `# Panics` sections
matter — the LLM reads them when reconstructing what happened.

```rust
/// Compute the power spectrum from a real FFT output.
///
/// # Errors
///
/// Returns an error if the FFT output contains NaN/Inf (which indicates a degenerate
/// input or a bug in the FFT plan).
///
/// # Panics
///
/// Panics if `buffer` is not the expected FFT size — this is a programming error, not
/// a runtime condition.
```

### 11.2 README

The README should explain: what the app is, what hardware it supports (Windows + Linux Wayland/X11;
2010 first-generation Core i and newer, including Intel HD 2000/3000; Raspberry Pi 4/5; modern desktop), how to build (`cargo build`, `cargo run`,
`cargo build --release`), and where the plan docs are (`docs/GUI_PLAN.md`, `docs/LOGGING_PLAN.md`, `docs/ARCH_PLAN.md`,
`docs/AUDIO_PLAN.md`, `CLAUDE.md`). Keep it current.

### 11.3 Plan docs are the source of truth — keep them updated

When a decision is made that changes a plan doc, update the plan doc and note it in the commit message.
The plan docs are the source of truth for decisions — don't let code drift from them without updating the
doc. If you implement something that contradicts `docs/ARCH_PLAN.md`, `docs/GUI_PLAN.md`, or `docs/LOGGING_PLAN.md`,
either update the plan doc to match the code (with a commit explaining why) or change the code to match
the plan doc (with a commit explaining why the plan doc is right). Don't leave a mismatch.

Specifically: `CLAUDE.md`, `docs/GUI_PLAN.md`, `docs/LOGGING_PLAN.md`, `docs/ARCH_PLAN.md`, and `docs/AUDIO_PLAN.md` should
all agree. When they don't, the plan doc is wrong or the code is wrong — fix one of them and document the
choice.

---

## 12. Testing / CI / Releases

### 12.1 CI

CI is defined in `.github/workflows/ci.yml`. It runs three jobs:

**`lint` (ubuntu-latest)** — the fast gate, and the `test` job depends on it:

1. `cargo fmt --all -- --check` — fail if unformatted.
2. `cargo clippy --workspace --all-targets -- -D warnings` — fail on any clippy warning.
3. A dependency-graph check that `engine` never gains an edge on `ui` — Cargo permits a
   *dev-dependency* cycle, so the crate boundary needs an explicit check, not just the manifest.
4. `cargo deny check` — licenses, bans, advisories, and sources (all four; no argument means all).
5. `typos` — spelling in the docs and source.
6. `lychee --offline --include-fragments` — local link and `#anchor` checking. Only lychee validates
   cross-file anchors, so it covers the links into `ARCH_PLAN.md`.

**`test` (windows-latest + ubuntu-latest)** — the matrix, `fail-fast: false` so one OS does not hide
the other's result:

1. `cargo test --workspace --all-targets` — fail on any test failure.
2. `cargo test --workspace --doc` — `--all-targets` skips doctests.
3. `cargo build --workspace --release` — optimized compile check.

**`msrv` (ubuntu-latest)** — `cargo build --workspace --all-targets` with the
`rust-version` toolchain (1.95.0). The pinned toolchain is deliberately newer, so this is
the only thing that catches a change that breaks the MSRV — e.g. using an API stabilized
after it. Keep this version in step with the `rust-version` field in `Cargo.toml`.

**`secrets` (ubuntu-latest)** — `gitleaks` over the full history.

If the workspace has multiple crates, all of the above run at the workspace level (`--workspace`
covers them; plain `cargo test` would only cover the root crate). Scoped `-p` runs are for local
iteration, not CI.

**Release artifacts:** `ubuntu-latest` is currently Ubuntu 26.04, which raises the glibc floor. If CI
ever produces distributable binaries, pin `ubuntu-24.04` or build in a container so they still run
on a Raspberry Pi with an older glibc.

### 12.2 Target hardware smoke tests

On target hardware (the minimum spec: Pi 4 and a 2010 first-generation Core i; also Pi 5 and Intel HD
2000/3000), run release builds and basic smoke tests:

- Start the app.
- Tune to a frequency.
- Run a demodulator (AM or FM).
- Render the waterfall.
- Check that the audio output works (if a demodulator that produces audio is selected).
- Check that the logs are produced and structured (NDJSON, `trace_id` present).

These are manual or automated smoke tests on real hardware — not CI. CI has no real hardware. But a
release that fails on the target hardware is a release that shouldn't ship. Don't ship a release that
fails on the target hardware (2010 Core i, old Intel HD, Pi).

### 12.3 Releases

- **Version in `Cargo.toml`** (`version = "X.Y.Z"`). Bump it for each release.
- **Changelog** — note what changed, what hardware was tested on, and any known issues.
- **Build for Windows + Linux** — both targets are first-class. Test on both where possible.
- **Test on target hardware where possible** — 2010 first-generation Core i, old Intel HD, Pi 4/5. If you can't test on a target,
  at least smoke-test the relevant backend (software renderer for old Intel/Pi; femtovg for Pi 4/5).
- **Don't ship a release that fails on the target hardware.** If the 2010 Core i, old Intel HD or Pi can't run it, the
  release isn't ready for those targets.

---

## 13. Open Questions / Decisions to Make

These are the open questions from `docs/ARCH_PLAN.md` §12, `docs/GUI_PLAN.md`, and `docs/LOGGING_PLAN.md` §10,
gathered in one place. They're visible so they don't get buried. For each, state the current leaning
if any.

### 13.1 slint license decision

**Status: decided.** RustySDR is open-source and distributed as a whole, so it takes slint's
**GPLv3** option and the project license is **GPL-3.0-only** (see `docs/GUI_PLAN.md` §7).

- **Project license:** `GPL-3.0-only`, declared in `Cargo.toml` (`license = "GPL-3.0-only"`), with the
  full canonical text in `LICENSE`.
- **slint path:** the GPLv3 option. This is why the app can be GPLv3 rather than closed-source — the
  royalty-free desktop-with-attribution and paid-embedded paths are not used.
- **Dependency rule:** every dependency must be GPLv3-compatible. `deny.toml` enforces this via
  `cargo deny check`; the planned set was audited and passes (all crates permissively
  licensed — MIT / Apache-2.0 / BSD / ISC / Zlib / Unicode-3.0 — plus slint under GPLv3).
- **Practical effect:** the distributed binary is GPLv3. Anyone redistributing it must also offer
  the corresponding source under GPLv3.

### 13.2 Number of DSP threads

**Status: decided.** Fixed roles: capture, one demodulation worker, a separate spectrum worker, and
later a recorder disk writer. A user setting for the number of demodulation workers (default 1) comes
with multiple VFOs. See `docs/DSP_ARCH_DECISIONS.md`.

### 13.3 Initial device support scope

**Status: open, but RTL-SDR-first is settled.** RTL-SDR is the primary focus — it's the only hardware
currently owned, so the RTL-SDR native driver is the concrete first target and the thing the build must
support. HackRF and SoapySDR are recorded as secondary/future targets and should be considered for
implementation if feasible alongside the RTL-SDR path, but must not block the RTL-SDR-first build.

- **Leaning:** RTL-SDR first. Implement the `Radio` trait and device plumbing so additional SDRs are easy
  to add later (per `docs/ARCH_PLAN.md` §5 — don't overfit to one kit of hardware). HackRF + SoapySDR as
  secondary if feasible, but not blocking.

### 13.4 Spectrum/waterfall FFT placement

**Status: decided** (`docs/DSP_ARCH_DECISIONS.md`): a separate consumer on its own worker,
user-adjustable rate, default 30. The spectrum does not share an FFT planner with the demodulator:
each plans once when it is built (see "Step 6 as built").

### 13.5 Fan-out implementation

**Status: decided.** One single-producer, single-consumer ring buffer per consumer; capture copies each
block into every ring. A single shared ring can't serve several readers with `ringbuf`. See
`docs/DSP_ARCH_DECISIONS.md` and `docs/ARCH_PLAN.md` §6.

### 13.6 Recorder scope

**Status: audio recording decided and built** (answers DS to DV in `docs/DSP_ARCH_DECISIONS.md`: FLAC or
WAV, 8 to 48 kHz, stereo and skip-silence options, a panel in the sidebar). **IQ recording is still open.**
The text below is the earlier discussion of both. Per
`docs/ARCH_PLAN.md` §12.5 and `docs/AUDIO_PLAN.md`: decide file formats, naming, trigger (manual / time / event),
and whether it's a first-class feature or a debug path.

- **Leaning:** demodulated audio recording (WAV via `hound`) as a debug path first; IQ recording (RAW /
  SigMF) as a separate optional feature if there's demand. Not a first-class feature for the first version
  unless there's a clear use case.

### 13.7 Digital modes

**Status: out of scope for a first version, but leave room.** Per `docs/ARCH_PLAN.md` §12.6: if FT8/JS8/etc.
is a target, the architecture should leave room (a consumer that taps the IQ stream and runs its own
processing). Don't design the DSP pipeline to preclude it, but don't build it yet.

- **Leaning:** leave a `DemodMode` variant or a separate enum for digital modes; don't implement any
  digital mode decoder in the first version. The fan-out point in `docs/ARCH_PLAN.md` §6 supports a digital
  mode consumer tapping the IQ stream.

### 13.8 slint widget richness for panels

**Status: decided for the panel; menus are untried.** slint's std widgets cover frequency entry,
sliders and demodulator selection. It has no docking, so the side panel (hide, resize, either side,
folding sections) is our own layout in `ui/src/app.slint`. Floating windows are not planned. See
"Side panel" in `docs/DSP_ARCH_DECISIONS.md` (answers BX to CA).

### 13.9 Config file format and location

**Status: decided** (`docs/CONFIG_ARCH_DECISIONS.md` §1–§3, §12, §16). TOML, one monolithic
`config.toml` for the main config, with presets, bookmarks and band plans as separate files. The
config directory is OS-conformant by default — Linux `~/.config/RustySDR/` (XDG), Windows
`%APPDATA%\RustySDR\`, macOS `~/Library/Application Support/RustySDR/` — and can be overridden with
`--config-dir <path>` or `RUSTYSDR_CONFIG_DIR` for a portable directory. The code lives in the
`settings` crate, which only the binary depends on; `engine` and `ui` never touch files.

Single settings are saved without disturbing the rest of the file (`settings::store` edits them
with `toml_edit`, keeping comments and unknown keys), and a `[session]` value of the wrong type
costs only itself. Loading (`settings/src/load.rs`) gives the same tolerance to the whole file: a
value of the wrong type or out of range takes its default and becomes a warning the binary logs,
and a file that cannot be parsed gives every default and is left alone.

### 13.10 Remote/web deployment

**Status: noted, not a goal.** Per `docs/ARCH_PLAN.md` §12.9: the RustIQ-style channel design (typed
commands/events over `flume`) enables swapping flume for WebSocket later. Decide whether this is a real
goal now (affects whether the channel is designed for transport-agnostic swaps) or a just-in-case note.

- **Leaning:** a note, not a goal. The channel is typed and unidirectional (commands down, events up),
  which is the shape that makes a future transport swap straightforward. Don't design the channel for
  WebSocket swaps now; don't block on it.

### 13.11 Logging stack — release vs debug subscriber and trace_id propagation

**Status: open, per `docs/LOGGING_PLAN.md` §10.** The crate stack is decided; the exact defaults (production
binary uses JSON file output with `release_max_level_info`; dev builds use pretty fmt + verbose per-module
filter) and the `trace_id` propagation mechanism (spans only vs spans + `thread_local` fallback) are not
fully decided. Also open: JSON verbosity on low-end hardware (is INFO-level structured JSON acceptable on
the Pi / old Intel HD at the intended capture rate?), log rotation/retention policy, releasing a verbose
build for debugging, and the GUI hotkey UX for verbose mode.

- **Leaning:** production binary = JSON file output + non-blocking appender + `release_max_level_info`;
  dev build = pretty fmt + `RUST_LOG`-style per-module filter. `trace_id` propagated via the root session
  span + child spans (the `tracing` span hierarchy handles this if spans are entered correctly on each
  thread). Runtime verbosity toggle via `reload::Layer` + GUI hotkey.

---

## 14. Anti-Patterns to Avoid in This Codebase

These are the specific things that cause problems in this project. They're not generic Rust anti-patterns
— they're tied to the target hardware, the real-time audio path, the LLM-debuggable logs, and the clean
crate boundaries.

### 14.1 Raw sample buffers in logs

**Never log raw RF/audio samples or raw GPU framebuffers.** Millions of samples/sec → gigabytes/min.
The LLM can't inspect 10 GB of floats. Log aggregates (counts, sizes, min/max/mean/RMS/power in dB,
detected-signal booleans, rates). If a specific buffer is anomalous, log its stats + index + timestamp +
a hash/fingerprint, not the samples. If "first N samples" is genuinely needed, log them with an explicit
cap (e.g., 16) and document the cap.

This applies in `engine/` (capture, DSP, demod, audio), in `ui/` (GPU render), and anywhere samples or
framebuffers flow.

### 14.2 `?large_struct` in `trace!`/`debug!` on hot paths

The `Debug`/`Display` impl runs unconditionally at the call site even when the level is disabled
(`docs/LOGGING_PLAN.md` §7.1). On the capture/DSP loop, never pass `?huge_sample_buffer` or
`%complex_display` — those run and allocate even when trace/debug is off. Only pass scalars. Reserve
`?`/`%` for `info!`/`warn!`/`error!` outside the hot loop, or wrap in an `if tracing::enabled!(Level::DEBUG)`
guard.

### 14.3 Allocating in the audio callback or DSP hot path

The audio callback must only pop from the ring buffer and copy samples (`docs/AUDIO_PLAN.md` §8.3). It must
not allocate, do SRC, do DSP, or block. The DSP loop should allocate nothing on the steady path (FFT is
pre-planned, ring buffers are pre-allocated, SRC buffers are pre-allocated). If you find an allocation in
the DSP loop or the audio callback, fix it or document it as a real constraint.

### 14.4 Blocking the GUI thread on DSP

The GUI reads snapshots (atomics for simple state like buffer fill level, xrun count) and receives events
(spectrum, waterfall rows) over the `flume` channel — never blocks waiting for DSP (`docs/ARCH_PLAN.md` §7.1).
Don't add a synchronous call from the GUI to the DSP thread. Don't make the GUI wait on a lock held by the
DSP thread.

### 14.5 Blocking the DSP thread on the audio callback

The audio callback is owned by `cpal` and runs in real-time priority. The DSP thread pushes to the ring
buffer and never waits for the audio callback. Don't make the DSP thread block on the audio callback or on
a lock the audio callback holds.

### 14.6 Global mutable state

Don't use `lazy_static!`, `std::sync::Mutex<T>` singletons, or `static mut` to share state across crates.
Use the message channel (`flume`) for commands/events, and app state owned by the engine. Pass state
explicitly. If you feel the need for a global, ask whether it belongs in the engine's state, passed as a
constructor argument, or sent over the channel.

### 14.7 Over-engineering / YAGNI violations

Don't build for a future that isn't committed yet: don't build a full DSP graph/tee (the fan-out is one ring
per consumer); don't add plugin loading before contributors need it; don't build digital mode decoders before
they're in scope; don't add config persistence before the config format/location is decided; don't add GUI
deps before the framework + backend config is committed; don't add DSP deps before the DSP stack is
committed. The architecture leaves room (typed channel, `Radio` trait, fan-out point) — use that, don't
pre-build.

### 14.8 Adding deps before decisions are committed

Per §8: don't add a dep before the decision it depends on is committed. The DSP/audio crates
are decided in the plan docs, and only `rustfft` is in `Cargo.toml` so far — add the others once the plan docs are committed as
the source of truth. (The slint license question is resolved — GPLv3, §13.1 — so slint itself is no
longer blocked; what remains is the backend configuration in `docs/GUI_PLAN.md` §6. `ringbuf` and
`flume` are in, for the fan-out.)

### 14.9 Drifting code from plan docs without updating the doc

Per §11.3: when code contradicts a plan doc, either update the plan doc (with a commit explaining why) or
change the code (with a commit explaining why the plan doc is right). Don't leave a mismatch. The plan docs
are the source of truth for decisions — if they're wrong, fix them; if the code is wrong, fix the code.

### 14.10 Logging errors as bare strings

Per §4.3 and `docs/LOGGING_PLAN.md` §5: errors in the logs should carry `kind` (stable enum), `message`,
`source` chain, `backtrace`, `span_trace`, and `context` — not a bare string. `"Underrun"` is useless to
the LLM. A structured error object with `error.kind = "BufferUnderrun"`, `error.message = "Device buffer
underrun: 1520 samples dropped"`, `error.source = { kind: "DeviceReadError", ... }`, and the span context
is what makes the LLM useful for debugging.

### 14.11 Panicking in the audio callback or on device errors that should be recoverable

Per §4.2 and `docs/AUDIO_PLAN.md` §8.3: the audio callback must not panic. Underrun → silence + xrun_count +
WARN log. Device disconnect → structured error, recovery path. A panic in the audio callback kills the
stream and the app's audio — handle it safely and log the condition. Similarly, a device error that should
be recoverable (reconnect, retry, wait for user action) should not panic — return a structured error and
let the engine decide the recovery.

---

*Companion to [`ARCH_PLAN.md`](./docs/ARCH_PLAN.md), [`GUI_PLAN.md`](./docs/GUI_PLAN.md),
[`LOGGING_PLAN.md`](./docs/LOGGING_PLAN.md), [`AUDIO_PLAN.md`](./docs/AUDIO_PLAN.md), and
[`TOOLING_PLAN.md`](./docs/TOOLING_PLAN.md), plus the decision records
[`CONFIG_ARCH_DECISIONS.md`](./docs/CONFIG_ARCH_DECISIONS.md) and
[`DSP_ARCH_DECISIONS.md`](./docs/DSP_ARCH_DECISIONS.md). This file is the
coding-conventions and workflow layer on top of those.*
