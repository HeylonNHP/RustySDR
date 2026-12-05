# Architecture Plan — RustySDR

This document exclusively tracks the application architecture: process topology, crate/workspace
layout, the DSP pipeline, the device layer, how the sample stream fans out to multiple consumers,
how the GUI consumes data, the audio output subsystem, state/config ownership, and where the
other plan docs fit. It is a sibling of [`GUI_PLAN.md`](./GUI_PLAN.md), [`LOGGING_PLAN.md`](./LOGGING_PLAN.md),
and complements [`CLAUDE.md`](./../CLAUDE.md). Some of these decisions are now implemented in code —
see [`HANDOFF.md`](./HANDOFF.md) for the current state — but the document still tracks the target
architecture rather than the code as it stands.

**Status:** research complete across three sub‑agents (DSP+GPU compute feasibility, real‑time audio
in Rust, and open‑SDR architecture patterns from SDR++, SDRoxide, GNU Radio, CubicSDR, sdrangel,
RustIQ, gui_sdr_gps_sim, nrsc5‑studio, sdrtop). **Architecture decided** — single‑process, modular
crate workspace (RustIQ‑style engine/UI/messages split), CPU DSP with `realfft`/`rustfft` + `rubato`
for SRC, `cpal` + `ringbuf` for audio, `tracing`‑structured logging with a typed message channel
between engine and GUI. **Being implemented in stages** — the workspace, the config layer, the
protocol types, signal sources, FM demodulation, audio output, spectrum and a first window exist;
see [HANDOFF.md](HANDOFF.md).
The primary driver is the same as
every other plan doc here: the app must be LLM‑debuggable, portable across the project's target
hardware (2010 first-generation Core i and newer, Raspberry Pi 4/5, modern desktop), and efficient on weak silicon.

---

## 1. Goal and guiding principles

- **Portability first.** The app must run on 2010 first-generation Core i laptops (Ironlake
  graphics, no AVX) and newer, including Intel HD 2000/3000 (no Vulkan, no DX12), Raspberry Pi 4/5 (V3D, wgpu hard‑failures), and modern desktop. Architecture must not
  depend on a feature that fails on any target unless it has a graceful, tested fallback.
- **CPU DSP, GPU render.** The prior DSP+GPU compute research concluded that GPU compute for DSP
  fails entirely on Intel HD 2000/3000 and is uncertain on Pi 4/5 (wgpu `max_inter_stage_shader_variables`
  16 > V3D's 15; `max_texture_dimension_2d` 8192 > 4096 GL / 7680 Vulkan). CPU FFT via `realfft`/`rustfft`
  + SIMD (AVX/NEON) is portable and fast enough for typical SDR bandwidths. GPU is reserved for the
  render path (waterfall, spectrum plot), where the GUI framework already operates on capable hardware
  and falls back to software on weak hardware (per `GUI_PLAN.md`).
- **Single process, clean crate boundaries.** Monolithic binary with internal module separation
  (RustIQ model: messages, engine, ui, binary). No dynamic plugin loading to start — it adds build
  complexity, ABI stability concerns, and debugging difficulty, and pays off only when external
  contributors need to add modules without recompiling. Multiple crates in a workspace, but one
  binary. Clean separation enables testability, future web/remote deployment via channel swaps, and
  GUI responsiveness.
- **LLM‑debuggable end‑to‑end.** The architecture must produce structured data that the logging
  subsystem (per `LOGGING_PLAN.md`) can emit as NDJSON events with correlation. Every major subsystem
  (capture, DSP, demod, audio, render, GUI) should be identifiable in the logs via `target`/module
  and `trace_id`, with domain‑specific fields (`frequency_hz`, `sample_rate_hz`, `buffer_index`,
  `fft_size`, `gpu_backend`, `render_frame_count`, etc.).
- **Real‑time audio is a real constraint.** The audio output path (cpal data callback) is a strict
  hot path. DSP must not run in the audio callback; SRC must not run in the audio callback; the audio
  callback must only pop from a pre‑filled ring buffer and copy samples. This is the lesson from
  `cpal`'s real‑time requirements and from the xrun literature.

---

## 2. Process topology

**Single process.** One OS process contains:

- **Main/GUI thread** — owns the GUI (slint), runs the event loop, renders. Lifetime: the app's life.
- **Device capture** — converts each block of IQ samples, optionally DC-blocks it, and copies it into one ring buffer per consumer. Never blocks or allocates. See [DSP_ARCH_DECISIONS.md](./DSP_ARCH_DECISIONS.md#front-end-corrections-2026-12-02).
- **Delay pacer** — only when the user sets a delay: releases captured blocks to the fan-out rings at the sample rate, that far behind. See [DSP_ARCH_DECISIONS.md](./DSP_ARCH_DECISIONS.md#delay-as-built-2026-12-05).
- **Demodulation worker** — one to start. Produces demodulated audio.
- **Spectrum worker** — separate, so a slow FFT can't delay audio. Its ring may drop data.
  A recorder disk writer comes later. See [DSP_ARCH_DECISIONS.md](./DSP_ARCH_DECISIONS.md).
- **Audio callback thread** — owned by `cpal`; calls the user's `data_fn`. Strictly pop‑from‑ring‑buffer‑and‑copy.
  Not a user‑created thread; `cpal` manages it.

No separate server process to start. The RustIQ‑style message channel (typed commands/events over
`flume` crossbeam‑channels) is designed so that, later, the engine could be split into a separate
process with the channels swapped for WebSocket/TCP — but that's a future‑proofing note, not a
current decision.

**Why not thread‑per‑block (GNU Radio classic model).** Thread‑per‑block doesn't scale well (thread
overhead, context switching) and adds threading complexity that's unnecessary for a first Rust SDR app.
A small number of DSP threads with ring buffers between stages is more predictable in Rust and easier
to reason about for an LLM debugging a hang or underrun.

---

## 3. Crate/workspace layout (intended — RustIQ model)

A Cargo workspace with clean boundaries. The enforcement rule: **engine and ui both depend on
messages, never on each other.** The workspace structure enforces this at compile time.

```
RustySDR/
├── Cargo.toml                        # workspace manifest
├── CLAUDE.md                         # coding conventions, gates (existing)
├── README.md                         # project overview, license summary (existing)
├── docs/                             # design/plan documents (not compiled, not shipped)
│   ├── GUI_PLAN.md                   # GUI framework decision (existing)
│   ├── LOGGING_PLAN.md               # logging stack + schema (existing)
│   ├── ARCH_PLAN.md                  # this file
│   ├── AUDIO_PLAN.md                 # audio subsystem spec (existing)
│   └── TOOLING_PLAN.md              # proposed linters, gates, repo hygiene
├── messages/
│   └── Cargo.toml                    # shared protocol: Command, Event, State types; domain types (Frequency, DemodMode, etc.)
├── engine/
│   └── Cargo.toml                    # DSP engine: device, FFT, demod, audio output, scheduler
├── ui/
│   └── Cargo.toml                    # GUI: slint app, message channel consumer, log verbosity toggle
├── settings/
│   └── Cargo.toml                    # config files: loading, saving, migration (binary only)
└── src/
    └── main.rs                       # binary: wires settings + engine + ui + logging + message channel
```

**What goes where:**

| Concern | Crate | Why |
|---|---|---|
| Shared types (commands, events, state, domain types like `Frequency`, `SampleRate`, `DemodMode`, `Gain`, `DeviceId`, etc.) | `messages/` | The contract between engine and UI. Both depend on it; neither depends on the other. Stable field names here feed the logging schema (e.g. `frequency_hz` as a typed value, not a free‑text string). |
| DSP pipeline, device layer, audio output, scheduler | `engine/` | The real‑time work. Depends on `messages` for events it emits. Owns the device trait, FFT plans, demodulators, ring buffer, SRC, audio stream. |
| GUI (slint app), message channel consumer, verbosity toggle, log viewer UI (optional) | `ui/` | Depends on `messages` for commands and events. Owns the slint UI and the `reload::Layer` handle for runtime verbosity. |
| Config files | `settings/` | Only the binary depends on it; `engine/` and `ui/` receive typed values. See [CONFIG_ARCH_DECISIONS.md](./CONFIG_ARCH_DECISIONS.md) §16. |
| Binary wiring | `src/main.rs` | Initializes the logging subscriber (per `LOGGING_PLAN.md`), creates the message channel, starts the engine and UI, runs. |

On a future split (engine as a separate process), `messages/` becomes the shared library and the
channels are replaced by a transport (WebSocket/TCP) without touching engine or ui internals. This
is why the channel is typed and unidirectional (commands down, events up).

---

## 4. DSP pipeline (CPU, portable)

The DSP pipeline is the core. It runs on CPU across all targets. The prior DSP+GPU compute research
is the basis for every choice here.

### 4.1 FFT

| Concern | Choice | Why |
|---|---|---|
| FFT library | `realfft` + `rustfft` | `realfft` (wraps `rustfft`, ~2× on long even‑length real FFTs) for real IQ samples; `rustfft::FftPlanner` directly for complex IQ. Plan once, reuse via `Arc<dyn Fft>`, drop the planner after planning. Both are mature, SIMD‑accelerated (AVX/NEON), plan‑reusing. [realfft docs.rs](https://docs.rs/realfft/latest/realfft/), [rustfft docs.rs](https://docs.rs/rustfft/latest/rustfft/), [realfft GitHub](https://github.com/HEnquist/realfft), [rustfft GitHub](https://github.com/ejmahler/RustFFT) |
| Planner reuse | One `RealFftPlanner` (or `FftPlanner`) per FFT size, kept for app lifetime | Caches twiddle factors; cheap to clone the resulting `Arc<dyn Fft>`. Plan at startup / when FFT size changes, not per‑buffer. |
| Spectrum computation | On CPU after FFT: magnitude/power per bin (`num_complex::Complex::norm_sqr()` or similar) | Cheap relative to the FFT; runs on all targets. The result (`Vec<f32>` of power‑per‑bin) is what feeds the spectrum plot and the waterfall row. |
| Real vs complex IQ | Real‑to‑complex forward for real baseband; complex‑to‑complex for complex IQ streams | Depends on the device front‑end. Most hobbyist SDRs (RTL‑SDR, HackRF) give complex IQ, so `rustfft` directly. Real baseband (some direct‑sampling) uses `realfft`. |

### 4.2 Sample‑rate conversion

| Concern | Choice | Why |
|---|---|---|
| SRC library | `rubato` | Pure Rust, real‑time‑safe chunk processing (`process_into_buffer` into pre‑allocated buffers since v0.11). `Fft` resampler (fixed ratio, FFT‑based, uses realfft under the hood, fast + high quality) for the common fixed‑ratio case; `Async::new_sinc` (band‑limited sinc, quality) or `Async::new_poly` (polynomial, fast, no anti‑aliasing) for variable ratio / clock drift. [rubato docs.rs](https://docs.rs/rubato/latest/rubato/), [rubato GitHub](https://github.com/HEnquist/rubato) |
| Where SRC runs | In the DSP thread, not the audio callback | The audio callback must only pop from the ring buffer. SRC is CPU work and belongs in DSP. [cpal README](https://github.com/RustAudio/cpal) confirms cpal does no SRC and that running a mismatched stream rate through PipeWire's internal resample can glitch. |
| Placement in pipeline | After demodulation, before the ring buffer: demod → samples at `R_demod` → SRC → samples at `R_device` → push to ring buffer | The ring buffer is filled at the device's native rate so the audio callback never needs to resample. |

### 4.3 Filtering (FIR/IIR)

| Concern | Choice | Why |
|---|---|---|
| Filtering | Hand‑rolled FIR via rustfft (overlap‑add / FFT‑based fast convolution) for narrowband decimation, or CuteDSP / signal_processing if they mature | The Rust DSP ecosystem is weak in general‑purpose FIR/IIR crates at production maturity. CuteDSP ([GitHub](https://github.com/CuteDSP/RSCuteDSP)) has biquads but is v0.0.2; signal_processing ([GitHub](https://github.com/sigurd4/signal_processing)) is scipy.signal‑like but early/documentation‑lacking. Hand‑rolled FIR convolution via rustfft is a common, reliable pattern and avoids immature deps. **Decided 2026-12-02:** hand‑rolled FIR. A direct polyphase decimating FIR for the stages at the capture rate (block‑FFT filtering there computes outputs that decimation discards), and rustfft overlap‑add for the channel filter at the lower intermediate rate. Built in `engine/src/dsp/` — see [DSP_ARCH_DECISIONS.md](DSP_ARCH_DECISIONS.md), "Step 4 parameters" (answers M, AQ, AR) and "Step 4 as built". |
| Scope | Decimation filter for channelizing (selecting the demod passband), simple RF front‑end filtering if needed | Dedicated to the demod use case; not a general filter library. |

### 4.4 Spectrum / waterfall (CPU → GPU render)

| Concern | Choice | Why |
|---|---|---|
| Spectrum FFT | Separate consumer of the IQ stream, on its own worker | Runs at its own update rate (user-adjustable, default 30 Hz) independent of the demodulator. Matches what nrsc5‑studio and SDRoxide do: a tap on the same I/Q stream that feeds the decoder, so "what you see is what the demod sees." [nrsc5‑studio](https://github.com/ferrellsl/nrsc5-studio-dockable), [SDRoxide](https://github.com/dividebysandwich/sdroxide) |
| Waterfall | Circular buffer of FFT frames (rows) → GUI render as scrolling spectrogram | Scrolling history of spectrum rows. The GUI renders the latest row + history. Double‑buffered: DSP writes the new row while the GUI reads the previous one. |
| Render upload | CPU‑produced spectrum bins / waterfall rows → GPU texture for rendering (GUI framework's GPU backend, or software fallback) | Matches SDRoxide (wgpu panadapter) and CubicSDR (OpenGL). GPU for render, CPU for DSP. On weak hardware, the GUI framework falls back to software (per `GUI_PLAN.md`). |

### 4.5 Demodulators

| Concern | Choice | Why |
|---|---|---|
| Demodulator model | Each demodulator is a stage that consumes IQ (or a decimated channelized stream) and produces audio samples at some rate | AM, FM (NFM/WFM with RDS if feasible), SSB (USB/LSB), CW, and later digital modes. Each implemented as a Rust module in `engine/`. |
| Audio output rate | Demod produces at `R_demod` = 48 kHz; SRC bridges to device rate | Fixed is simplest. 48 kHz carries wideband FM's 15 kHz of audio with headroom and is the rate most audio devices prefer. If the demod rate is tied to parameters, use rubato's async resampler. |

---

## 5. Device layer (radio trait + native drivers + SoapySDR fallback)

A common `Radio` trait in `engine/`, with native drivers for the most popular hobbyist devices and a
SoapySDR backend as a catch‑all. This is the SDRoxide model (many native backends sharing one
interface, not everything forced through SoapySDR) and is the most successful pattern observed.

| Concern | Choice | Why |
|---|---|---|
| Trait | Opening a source gives two halves: `Radio` (`set_center_frequency`, `set_sample_rate`, `gains`/`set_gain`, `set_tuner_agc`, `set_rtl_agc`) and `SampleStream` (a blocking `run` that hands blocks to a sink, plus a `StopHandle`). | The capture thread blocks in `run` while another thread changes settings. Typed values from `messages/` go through both, so they're structured for logging. |
| Native drivers | **RTL‑SDR first** (the system `librtlsdr`, through our own declarations in `engine/src/device/rtlsdr/ffi.rs`) — the primary focus since it is the only hardware currently owned. **HackRF (via `hackrf` crate or binding) and SoapySDR (`soapysdr` crate) as secondary / future** — record them as supported targets and implement if feasible alongside the RTL‑SDR path, but don't let them block the RTL‑SDR‑first build. | Design principle: don't overfit to one kit of hardware — build the `Radio` trait and driver plumbing so additional SDRs are easy to add later. SDRoxide's success with pure‑Rust native drivers is the proof that native is feasible and good; the extensibility here is the point. [SDRoxide](https://github.com/dividebysandwich/sdroxide) |
| SoapySDR fallback | `soapysdr` crate as one backend in the trait impl | Catches everything else (Airspy, SDRplay, LimeSDR, PlutoSDR via Soapy, etc.). Don't make SoapySDR the only path. [SDR++](https://github.com/AlexandreRouma/SDRPlusPlus), [CubicSDR](https://github.com/cjcliffe/CubicSDR), [sdrangel](https://github.com/f4exb/sdrangel) all use SoapySDR as one option. |
| Device discovery / config | Enumerate available radios (native + SoapySDR sources), let the user pick; persist device + config | Discovery is backend‑specific; the trait hides it behind a unified view. Config (frequency, gain, sample rate, device) persists and is logged at startup (per `LOGGING_PLAN.md` app‑level INFO). |
| Stream model | Ring buffer fed by a stream callback (or polling `read_iq`) — the IQ samples flow into the DSP pipeline | The critical real‑time path: device → (optional decimation) → DSP. The device thread / callback pushes to a ring buffer consumed by the DSP thread, mirroring the DSP‑→‑audio ring buffer pattern. |

**Why not thread‑per‑block and why not SoapySDR‑only.** Thread‑per‑block (GNU Radio classic) is the
canonical model but doesn't scale and adds complexity unnecessary here. SoapySDR‑only (the opposite
extreme) gives a worse experience for the most common devices and ties you to a C++ binding layer;
SDRoxide shows native drivers are feasible and better in Rust. The synthesis: a trait with native for
the popular stuff and SoapySDR as a catch‑all.
---

## 6. Sample‑stream fan‑out (one IQ stream → multiple consumers)

The I/Q stream from the device feeds a fan‑out point where multiple consumers attach:

| Consumer | What it does | Rate / independence |
|---|---|---|
| **Spectrum FFT sink** | Runs FFT on a tap of the I/Q stream, produces `Vec<f32>` magnitude/power per bin | Own update rate (e.g. 30 Hz), independent of demod. Consumes from the same IQ stream. |
| **Waterfall sink** | Circular buffer of FFT frames (rows) → GPU texture / software buffer for scrolling spectrogram | Same FFT as spectrum; history buffer is separate. Consumes spectrum rows. |
| **Demodulator(s)** | Channelize/decimate to its passband, demodulate, produce audio samples at `R_demod` | Real‑time; multiple demodulators can run (main + sub receiver) like SDRoxide. |
| **Recorder (optional)** | Writes IQ or demodulated audio to file (WAV/RAW/SigMF) | Continuous; optional. Uses `hound` for WAV if needed. |
| **Audio output subsystem** | Consumes demodulated audio via ring buffer → cpal stream → device | See §8. |

**How fan‑out is implemented.** One single‑producer, single‑consumer ring buffer per consumer; capture
copies each block into every ring. A single shared ring can't serve several readers with `ringbuf`, and
one buffer with many readers would let the slowest reader hold up the writer. Consumers are added and
removed between blocks, by message, without stopping the stream. See
[DSP_ARCH_DECISIONS.md](./DSP_ARCH_DECISIONS.md#fan-out).

**Buffering between stages.**

- **Device → consumer ring buffers:** one per consumer, fixed size, lock‑free if possible
  (`ringbuf::HeapRb` or similar), so the device callback / polling thread never blocks on a consumer. A switchable DC blocker
  runs on the capture thread before the copy, so every consumer sees the same samples.
- **Delay ring (optional):** with a delay set, capture fills this instead, and a pacer thread feeds the
  consumer rings from it.
- **DSP → audio ring buffer:** fixed size (`ringbuf::HeapRb<f32>`), DSP thread pushes, audio callback
  pops. Size tuned per target (larger on Pi / old Intel HD, smaller on modern desktop).
- **DSP → GUI event channel:** `flume` channel, typed events (spectrum data, waterfall rows, state
  updates, status). The GUI reads snapshots/events, never blocks on DSP.
- **Double buffering for waterfall:** DSP writes a new row, GUI reads the previous row. Avoids locking
  the render path.

---

## 7. GUI consumption of data (and control flow back to engine)

### 7.1 Data from engine to GUI

| Data | How it reaches the GUI | Log target / correlation |
|---|---|---|
| Spectrum bins (`Vec<f32>`) | Spectrum event over the message channel (RustIQ style: `SpectrumData(Vec<f32>)`) OR polled snapshot of the latest buffer | `target = "sdr::dsp::spectrum"`, `event = "spectrum_update"`, domain fields `fft_size`, `fft_window`, `fft_overlap`, `sample_rate_hz`, `frequency_hz`, `peak_bin`, `peak_power_db`, `noise_floor_db`, `buffer_index` |
| Waterfall rows | Waterfall event over the channel (or polled snapshot of the circular buffer) | `target = "sdr::dsp::waterfall"`, `event = "waterfall_row"`, domain fields `frame_number`, `buffer_index`, `fft_size`, `sample_rate_hz`, `frequency_hz`, `peak_bin`, `peak_power_db` |
| Demodulated audio | Not sent to GUI as data (audio goes to cpal, not the GUI); GUI may show audio level / buffer fill as metadata | Audio subsystem logs xrun count, buffer fill (per `LOGGING_PLAN.md` audio section); GUI reads those atomics |
| State / status | State events over the channel (device status, sample rate, gain, lock state, demod mode, errors) | `target = "sdr::engine"`, `event = "state_update"` / `"error"` / `"device_event"`, domain fields |

**Pattern:** typed events over a `flume` channel (commands down, events up), like RustIQ
([`ARCHITECTURE.md`](https://github.com/B1tWhys/RustIQ/blob/main/docs/ARCHITECTURE.md) — engine/UI
separation with `rustiq‑messages` as the shared protocol, `flume` channels, `StateSnapshot` + Events,
cpal in the frontend not the backend). This is the cleanest Rust SDR architecture pattern observed and
it enables future remote/web deployment by swapping the channel for a transport.

**Why not GUI reading DSP buffers directly with locks.** Blocking the GUI thread on DSP data is the
pitfall to avoid. GUI reads snapshots (atomics for simple state like buffer fill level, xrun count) and
receives events (spectrum, waterfall rows) — never blocks waiting for DSP.

### 7.2 Control from GUI to engine

| Control | How it reaches the engine | Log target / correlation |
|---|---|---|
| Frequency / sample rate / gain / mode / filter params | Command over the channel (typed, in `messages/`); engine picks up new config on next iteration (atomic / mutex snapshot) | `target = "sdr::engine"`, `event = "command"`, domain fields `frequency_hz`, `sample_rate_hz`, `gain_db`, `demod_mode`, `filter_cutoff` etc. |
| Verbosity toggle for logging | GUI hotkey / signal / IPC → `reload_handle.modify(...)` (per `LOGGING_PLAN.md` §8) | Logged as a `logging` event (toggle itself is logged) |

**Config ownership:** the engine owns the live config (frequency, gain, mode, filter, device). The GUI
sends commands; the engine applies them. The logging schema's domain fields (`frequency_hz`, `gain_db`,
etc.) are typed values from `messages/`, not free‑text, so they're stable and LLM‑queryable.

### 7.3 UI layout / panels (slint, per `GUI_PLAN.md`)

- Spectrum plot (GPU texture / software), waterfall (scrolling spectrogram), demodulator controls
  (frequency entry, gain sliders, demod mode selection, filter cutoffs), receiver state (device, lock,
  sample rate, gain, xrun count, buffer fill), optional secondary receiver / recorder panel, optional
  settings/logs panel (with a log viewer or verbosity toggle).
- Dockable / resizable panels (sdrangel model) if slint's widget richness covers it — open question in
  `GUI_PLAN.md` ("Confirm slint widget richness covers frequency entry, gain sliders, demodulator
  selection, menus, docking/panels if desired").

---

## 8. Audio output subsystem (cpal + ringbuf + rubato, gated)

Audio output is expected for an SDR app (the point of AM/FM/SSB is to hear it), but it's gated and
architected as a strict real‑time path.

### 8.1 Gating

| Gate | Why |
|---|---|
| Cargo feature `audio_output` (default: enabled) | So headless / low‑end builds without audio hardware don't pull in `cpal` + its ALSA/JACK/PipeWire dev dependencies on Linux (cpal README notes ALSA dev files are a hard build dependency on Linux even if you only use JACK/PipeWire/PulseAudio). |
| Demod‑mode gate | When the user is in "raw IQ / spectrum‑only" mode, no audio stream is opened. When they switch to a demodulator that produces audio (AM/FM/SSB), the audio subsystem initializes. Also lets you test the DSP pipeline without an audio device (write demodulated audio to a WAV file via `hound` as a debug path). |

### 8.2 Crates

| Concern | Choice | Why |
|---|---|---|
| Audio device I/O, callback, error handling | `cpal` | Low‑level, cross‑platform, mature. Exposes buffer size, real‑time priority (`realtime`/`realtime‑dbus` on Linux; ASIO on Windows), error callback. Direct control over the real‑time path. [cpal README](https://github.com/RustAudio/cpal), [cpal docs.rs](https://docs.rs/cpal/latest/cpal/) |
| Sample‑rate conversion | `rubato` | Pure Rust, real‑time‑safe chunk processing; `Fft` resampler for fixed ratio (common SDR case: demod 48 kHz → device 44.1 kHz or device‑native); `Async::new_sinc`/`Async::new_poly` for variable ratio / drift. SRC runs in DSP thread, feeds ring buffer at device rate. [rubato docs.rs](https://docs.rs/rubato/latest/rubato/), [rubato GitHub](https://github.com/HEnquist/rubato) |
| WAV recording (optional debug/output) | `hound` | Mature, pure Rust WAV read/write. [hound docs.rs](https://docs.rs/hound/latest/hound/), [hound GitHub](https://github.com/ruuda/hound) |
| Ring buffer (DSP → audio callback) | `ringbuf::HeapRb<f32>` (or `rtrb`) | Lock‑free ring buffer; used by the cpal+rubato+symphonia community example. DSP thread pushes, audio callback pops. [cpal+rubato+symphonia example](https://users.rust-lang.org/t/decode-a-audio-file-that-cpal-can-consume-properly/110792) |
| Audio decoding (only if the app plays audio files) | `symphonia` (via `rodio` or directly), not `minimp3` | Pure Rust, excellent MP3/FLAC/Vorbis/WAV, gapless. `minimp3` has known memory unsoundness and is not recommended for new projects. [symphonia GitHub](https://github.com/pdeljanov/Symphonia), [minimp3 docs.rs](https://docs.rs/minimp3/latest/minimp3/) |

### 8.3 Threading model

```
[Demodulator] → samples at R_demod (f32)
    → [rubato SRC in DSP thread] → samples at R_device (f32)
    → [push to ringbuf::HeapRb<f32> producer end]  (drops / logs if full)
        ↕ (ring buffer, fixed size, lock‑free)
    [cpal output stream data callback (cpal's audio thread)]
        → pop from consumer end into &mut [f32]
        → if ring empty: fill remainder with silence (0.0) or low noise floor, increment xrun_count, log WARN
        → periodically snapshot buffer fill for GUI / logging
        → never blocks, never allocates, never does SRC or DSP
```

**Audio callback rules (strict):**
- Only pop from the ring buffer and copy samples into `&mut [f32]`.
- On empty: fill remainder with silence (or a very low noise floor — not a loud pop), increment
  `xrun_count`, log at WARN (first few) / INFO (if persistent).
- Never do DSP, SRC, allocation, or blocking waits in the callback.
- Pre‑allocate everything (ring buffer, SRC output buffers, etc.) at startup.

**cpal stream config:**
- Query the device's default/native output config (rate, format `f32`, buffer size range).
- Prefer matching PipeWire's clock rate on PipeWire (cpal README: mismatched rate → PipeWire internal
  resample → audible glitches/underruns without an xrun reported, especially at small buffers); use the
  native `pipewire` cpal feature if on PipeWire.
- Pick a buffer size that's a comfortable cushion on the target: e.g. 2048–4096 frames (~46–93 ms at
  44.1 kHz) on low‑end (Pi / old Intel HD), 512–1024 on modern desktop with AVX‑accelerated FFT.
- Enable `realtime` or `realtime‑dbus` on Linux if available (needs `CAP_SYS_NICE`/root/`rtprio` limit);
  on Windows, WASAPI already gives reasonable priority; ASIO for low‑latency if drivers available.

**Xrun handling:**
- In the callback: empty ring → silence + xrun_count + WARN log.
- Persistent near‑empty ring: DSP can't keep up → WARN with buffer fill; possible causes: DSP thread
  starved (GUI/other thread hogging CPU), FFT too large for the hardware, SRC too expensive. Mitigation:
  increase ring buffer size, reduce FFT size / demod complexity, or downsample the demod audio rate
  before SRC.
- Persistent full ring: DSP overproducing or buffer too large → drop at producer side (log at DEBUG),
  don't block the DSP thread.
- `cpal` error callback: `StreamError` → log at ERROR (device disconnected, `RealtimeDenied`, etc.).
  `RealtimeDenied` on Linux → stream still works at default priority; log it and maybe suggest joining
  the `audio` group or configuring `rtprio`.
- PipeWire‑specific: if unexplained glitches, verify stream rate matches PipeWire clock rate; switch to
  native `pipewire` cpal feature; try a larger power‑of‑two buffer.

### 8.4 Audio subsystem logging (ties to `LOGGING_PLAN.md`)

The audio subsystem gets its own logged events, at the levels in `LOGGING_PLAN.md` §9 (INFO for stream
setup + per‑frame render‑adjacent metadata, WARN for xruns and mismatches, ERROR for stream errors):

- **Stream setup (INFO, once):** backend/host selected, device name, stream config (rate, format, buffer
  size), whether RT priority was achieved, SRC ratio.
- **Xrun count (WARN/INFO):** incremented each time the callback fills with silence; log first few at WARN,
  persistent at INFO with buffer fill.
- **Buffer fill snapshot (DEBUG/TRACE):** periodically how full the ring is; sustained low = xrun risk,
  sustained full = overproduction.
- **Sample‑rate mismatch warning (WARN, once at startup):** if requested stream rate differs from device
  preferred rate, or cpal/PipeWire warns.
- **SRC ratio changes (INFO/TRACE):** if async resampler ratio is updated (clock drift).
- **Stream errors (ERROR):** `StreamError` from cpal's `err_fn`.

---

## 9. State, config, and ownership

| State | Owner | Access |
|---|---|---|
| Live radio config (frequency, sample rate, gain, mode, filter, device) | Engine | GUI sends commands → engine applies on next iteration (atomic/mutex snapshot). |
| Persistent config (device, frequency, gain, mode, sample rate, window layout, log verbosity preference) | Engine / app | Saved to a config file (TOML/JSON) at shutdown or on change; loaded at startup; logged at app‑level INFO. |
| Session trace_id | App (at session entry) | Propagated to engine and GUI via the message channel + root span in the logging subscriber (`info_span!("session", trace_id = %session_id, ...)`, per `LOGGING_PLAN.md` §8). |
| Logging verbosity level | App (reload::Layer handle) | GUI hotkey / signal / IPC → `reload_handle.modify(...)`. |
| DSP state (FFT plans, demod state, ring buffers, SRC state) | Engine | Local to engine; not directly accessed by GUI. |

---

## 10. Where this fits with the other plan docs

| Doc | Relationship |
|---|---|
| `GUI_PLAN.md` | Determines the GUI framework (slint primary), GPU render path (femtovg / software fallback), waterfall render feasibility, widget richness questions. `ARCH_PLAN.md` §7 references slint and the render‑upload pattern. If the GUI framework changes, the GUI logging fields (`gpu_backend`, render events) may change. |
| `LOGGING_PLAN.md` | Determines the logging stack (tracing + tracing‑subscriber JSON + tracing‑appender non‑blocking + reload::Layer + miette/tracing‑error), the event schema (stable field names), per‑subsystem log levels, what‑not‑to‑log rules. `ARCH_PLAN.md` feeds domain‑specific fields into that schema (frequency, sample rate, buffer index, fft params, gpu_backend, render_frame_count, xrun_count, buffer_fill). The per‑subsystem log‑level table in `LOGGING_PLAN.md` §9 mirrors this architecture's subsystems (capture, DSP, GUI, audio, app). |
| `CLAUDE.md` | Coding conventions, build/test/lint gates, error‑handling policy (thiserror/anyhow), dependency policy. The engine/ui/messages crate boundaries, "no raw sample buffers in logs," "no `?large_struct` in trace/debug on hot paths," "use skip_all on instrument for hot functions," "log aggregates not raw buffers" — all of these should be enforceable in review via `CLAUDE.md` once the logging stack is decided. Consider adding logging‑specific conventions to `CLAUDE.md` once the logging stack is committed. |

---

## 11. Decisions made (in this doc)

1. **Single‑process, RustIQ‑style workspace** (`messages/`, `engine/`, `ui/`, `src/main.rs`) with
   engine and UI both depending on `messages` and never on each other. No dynamic plugins to start.
2. **CPU DSP** with `realfft`/`rustfft` for FFT, `rubato` for SRC, hand‑rolled FIR (or CuteDSP /
   signal_processing if they mature) for filtering. GPU compute for DSP is **not** used (fails on Intel
   HD 2000/3000, uncertain on Pi 4/5, adds complexity without guaranteed benefit). GPU is for render
   only, via the GUI framework, with software fallback on weak hardware.
3. **Device layer** = `Radio` trait + native drivers for RTL‑SDR / HackRF + SoapySDR as a catch‑all
   (SDRoxide model), not SoapySDR‑only and not thread‑per‑block.
4. **Fan‑out** = one IQ stream → spectrum FFT sink, waterfall sink (circular buffer of FFT rows),
   demodulator(s), optional recorder, audio output subsystem — each at its own rate, via one ring
   buffer per consumer + a typed event channel to the GUI.
5. **GUI consumes data** via typed events over a `flume` channel (spectrum data, waterfall rows, state,
   status) + polled/updated atomics for simple metadata (buffer fill, xrun count). GUI never blocks on
   DSP. Control flows back via typed commands over the same channel.
6. **Audio output** gated behind a Cargo feature + demod‑mode gate, using `cpal` + `ringbuf::HeapRb`
   + `rubato` SRC (in DSP thread, not the audio callback), with strict audio‑callback rules and xrun
   handling per §8.
7. **State/config ownership:** engine owns live config; app owns session `trace_id` and logging
   verbosity; GUI sends commands, engine applies them.

---

## 12. Open questions (resolve before implementing)

Item numbers are kept so references from other documents still resolve. Items marked *Settled* are
recorded in the decision documents and are not restated here.

1. **Number of DSP threads.** *Settled:* a demodulation worker and a separate spectrum worker. The
   setting for the number of demodulation workers (default 1) comes with multiple VFOs. See
   [DSP_ARCH_DECISIONS.md](./DSP_ARCH_DECISIONS.md#threading).
2. **Initial device support scope.** *Settled for the first version:* RTL‑SDR first, because it is the
   only hardware owned. *Still open:* whether HackRF and SoapySDR get built; they must not block the
   RTL‑SDR path. The `Radio` trait and driver plumbing (§5) are built so another radio is an addition,
   not a rewrite. See [DSP_ARCH_DECISIONS.md](./DSP_ARCH_DECISIONS.md#rtl-sdr-driver).
3. **Spectrum/waterfall FFT placement.** *Settled:* a separate consumer on its own worker; update rate
   user‑adjustable, default 30 Hz. *Still open:* whether it shares the FFT planner with the demod pipeline.
4. **Fan‑out implementation.** *Settled:* one ring buffer per consumer (§6).
5. **Recorder scope.** *Open.* IQ recording (RAW / SigMF) and demodulated audio recording (WAV) are both
   optional and **Later** ([DSP_ARCH_DECISIONS.md](./DSP_ARCH_DECISIONS.md)). Still to decide: file formats,
   naming, trigger (manual / time / event), and whether it is a first‑class feature or a debug path.
   [PRODUCT_SCOPE.md](./PRODUCT_SCOPE.md) §6 item 7 asks the same question from the product side.
6. **Digital modes.** *Out of scope for a first version.* Where they would plug in: a decoder that is one
   more consumer of the IQ stream (§6). Don‑t design the DSP pipeline to preclude it, and don‑t build it yet.
7. **slint widget richness for panels.** *Open.* Confirm slint covers frequency entry, gain sliders,
   demodulator selection, menus, and docking/resizable panels; otherwise fall back to a fixed layout.
   Tracked in [GUI_PLAN.md](./GUI_PLAN.md) §12.1.
8. **Config file format and location.** *Settled:* TOML, with the directory and file layout in
   [CONFIG_ARCH_DECISIONS.md](./CONFIG_ARCH_DECISIONS.md) §1‑§3, §12 and §16. What is left is
   implementation work, listed under "Also outstanding" in [HANDOFF.md](./HANDOFF.md).
9. **Remote/web deployment.** *Settled as a note, not a goal.* The typed channel keeps a future
   transport swap possible; nothing is built for it. The remote‑control boundary is in
   [CONFIG_ARCH_DECISIONS.md](./CONFIG_ARCH_DECISIONS.md) §9.

---

## 13. Architecture topology (conceptual)

```
┌─────────────────────────────────────────────────────────────────┐
│                         Main / GUI thread                        │
│  slint UI  ◄─── flume channel (events up) ────  engine          │
│     │                                                        │
│     │  commands down ───►  engine                             │
│     │                                                        │
│     └── logging verbosity toggle ──► reload::Layer (app)      │
│     └── reads atomics: buffer_fill, xrun_count (audio)        │
└───────────────┬───────────────────────────────────────┬──────────┘
                │                                       │
   ┌──────────▼──────────┐                   ┌─────────▼──────────┐
   │   DSP engine thread  │                   │  Audio callback     │
   │   (cpal does not own│                   │  (cpal-owned,       │
   │    this thread)     │                   │   real‑time)        │
   │                     │                   │                     │
   │  device_stream ──►  │                   │  pop from ringbuf   │
   │  ┌───────────────┐  │                   │  → &mut [f32]       │
   │  │ ringbuf (IQ)  │  │                   │  → silence on empty │
   │  │ (device→DSP)  │  │                   │    + xrun_count     │
   │  └───────┬───────┘  │                   │    + WARN log       │
   │          │          │                   │                     │
   │  ┌───────▼───────┐  │                   │  snapshot buffer    │
   │  │ FFT (realfft) │──┼── spectrum bins ──►│  fill → GUI / log  │
   │  │  + windowing  │  │  (Vec<f32>)       │                     │
   │  └───────┬───────┘  │                   └─────────────────────┘
   │          │          │
   │  ┌───────▼───────┐  │
   │  │ spectrum sink │──┼── waterfall rows ──► circular buf ──► GUI render
   │  │ (waterfall)   │  │    (f32 per bin,    (GPU texture or
   │  └───────┬───────┘  │     circular hist)   software fallback)
   │          │          │
   │  ┌───────▼───────┐  │
   │  │ demodulator   │──┼── audio samples (R_demod)
   │  │ (AM/FM/SSB)  │  │
   │  └───────┬───────┘  │
   │          │          │
   │  ┌───────▼───────┐  │
   │  │ rubato SRC    │──┼── audio samples (R_device)
   │  │ (DSP thread)  │  │
   │  └───────┬───────┘  │
   │          │          │
   │  ┌───────▼───────┐  │
   │  │ ringbuf<f32>  │──┼──► push (drops if full, logs DEBUG)
   │  │ (DSP→audio)   │  │
   │  └───────────────┘  │
   │                     │
   │  recorder (optional)◄── IQ or audio → file (WAV/RAW/SigMF)
   └─────────────────────┘

Device layer (Radio trait, engine/):
  ┌──────────────────────────────┐
  │ RTL‑SDR native (rtlsdr crate)│
  │ HackRF native (hackrf crate) │
  │ SoapySDR backend (soapysdr)  │  ← catch‑all
  │  all impl a common Radio trait
  └──────────────────────────────┘
```

The diagram is conceptual. The spectrum and demodulator paths are separate consumers, each with its own
ring buffer and worker (§2, §6), not stages in series.

---

## 14. Dependencies on other plan docs (resolve order)

1. **`GUI_PLAN.md` first or alongside.** The GUI framework choice (slint) and render path determine
   the render‑upload pattern (§6) and the GUI‑layer logging fields (§7, §8.4). If slint's widget
   richness doesn't cover panels, that's a `GUI_PLAN.md` decision that may affect §7.3.
2. **`LOGGING_PLAN.md` first or alongside.** The event schema and per‑subsystem log levels (§7, §8.4)
   depend on the domain‑specific fields this architecture produces. The logging stack (tracing +
   tracing‑subscriber JSON + tracing‑appender + reload::Layer + miette/tracing‑error) is the
   implementation target for the events this architecture emits.
3. **`CLAUDE.md` conventions.** The engine/ui/messages crate boundaries, "no raw sample buffers in logs,"
   "no `?large_struct` in trace/debug on hot paths," "use skip_all on instrument for hot functions,"
   "log aggregates not raw buffers" — add these to `CLAUDE.md` once the logging stack is committed, so
   they're enforceable in review.
4. **Crate dependencies not added yet.** `rustfft` and `tracing` are now in; the engine's `realfft`/`rubato`/`cpal`/`hound`
   etc. are not yet in `Cargo.toml`. Per `CLAUDE.md` §8, don't add GUI deps until the framework +
   backend config is committed; the same principle applies here — add DSP/audio/logging deps once the
   stack is committed, not before. (`ringbuf` and `flume` are now in `Cargo.toml`, for the fan-out.)

---

*Companion to [`CLAUDE.md`](./../CLAUDE.md), [`GUI_PLAN.md`](./GUI_PLAN.md), and [`LOGGING_PLAN.md`](./LOGGING_PLAN.md).*

---

## Sources

- Rust DSP + GPU compute feasibility (CPU FFT, real‑time audio, open‑SDR architecture patterns): derived from three sub‑agent research runs — `rust_dsp_gpu_compute`, `real_time_audio_rust`, `open_sdr_architecture_patterns`.
- Key URLs referenced in this document:
  - rustfft: [docs.rs/rustfft](https://docs.rs/rustfft/latest/rustfft/), [github.com/ejmahler/RustFFT](https://github.com/ejmahler/RustFFT)
  - realfft: [docs.rs/realfft](https://docs.rs/realfft/latest/realfft/), [github.com/HEnquist/realfft](https://github.com/HEnquist/realfft)
  - rubato: [docs.rs/rubato](https://docs.rs/rubato/latest/rubato/), [github.com/HEnquist/rubato](https://github.com/HEnquist/rubato)
  - cpal: [github.com/RustAudio/cpal](https://github.com/RustAudio/cpal), [docs.rs/cpal](https://docs.rs/cpal/latest/cpal/)
  - hound: [docs.rs/hound](https://docs.rs/hound/latest/hound/), [github.com/ruuda/hound](https://github.com/ruuda/hound)
  - symphonia: [github.com/pdeljanov/Symphonia](https://github.com/pdeljanov/Symphonia), [docs.rs/symphonia](https://docs.rs/symphonia/latest/symphonia/)
  - minimp3 (not recommended): [docs.rs/minimp3](https://docs.rs/minimp3/latest/minimp3/)
  - cpal+rubato+symphonia example: [users.rust-lang.org/t/decode-a-audio-file-that-cpal-can-consume-properly/110792](https://users.rust-lang.org/t/decode-a-audio-file-that-cpal-can-consume-properly/110792)
  - CuteDSP: [github.com/CuteDSP/RSCuteDSP](https://github.com/CuteDSP/RSCuteDSP)
  - signal_processing: [github.com/sigurd4/signal_processing](https://github.com/sigurd4/signal_processing)
  - SDR++: [github.com/AlexandreRouma/SDRPlusPlus](https://github.com/AlexandreRouma/SDRPlusPlus)
  - SDRoxide: [github.com/dividebysandwich/sdroxide](https://github.com/dividebysandwich/sdroxide)
  - GNU Radio: [github.com/gnuradio/gnuradio](https://github.com/gnuradio/gnuradio)
  - CubicSDR: [github.com/cjcliffe/CubicSDR](https://github.com/cjcliffe/CubicSDR)
  - sdrangel: [github.com/f4exb/sdrangel](https://github.com/f4exb/sdrangel), [wiki Quick-start](https://github.com/f4exb/sdrangel/wiki/Quick-start)
  - RustIQ: [github.com/B1tWhys/RustIQ](https://github.com/B1tWhys/RustIQ), [ARCHITECTURE.md](https://github.com/B1tWhys/RustIQ/blob/main/docs/ARCHITECTURE.md)
  - gui_sdr_gps_sim: [github.com/okiedocus/gui_sdr_gps_sim](https://github.com/okiedocus/gui_sdr_gps_sim)
  - nrsc5‑studio‑dockable: [github.com/ferrellsl/nrsc5-studio-dockable](https://github.com/ferrellsl/nrsc5-studio-dockable)
  - sdrtop: [github.com/musithang/sdrtop](https://github.com/musithang/sdrtop)
