# Audio Subsystem Design — RustySDR

**Status:** design complete — implementation-ready. Companion to [`ARCH_PLAN.md`](./ARCH_PLAN.md) §8 (which this document expands into a full specification) and [`CLAUDE.md`](./../CLAUDE.md) (coding conventions). Counties decisions made in this document override any conflicting preliminary notes in `ARCH_PLAN.md` §8.

---

## 1. Audio Output Library Choice

### Decision: **`cpal`** — with `rodio` for file playback only, never for live SDR output.

`cpal` is the cross-platform, low-level audio I/O crate from the RustAudio org. It is the Rust analog of RtAudio/PortAudio (which many C/C++ SDR apps use) but written in idiomatic Rust.

Selected because:

- Single API covering all three target platforms (`WASAPI/ASIO` on Windows, `ALSA/PipeWire/PulseAudio/JACK` on Linux, `CoreAudio` on macOS) — no per-platform code paths [cpal github](https://github.com/RustAudio/cpal), [cpal crate docs](https://docs.rs/crate/cpal/latest).
- Explicit control of the real-time path: buffer size, sample format, stream config, error callback — exactly what an SDR app needs [cpal docs.rs](https://docs.rs/cpal/latest/cpal/).
- `f32` sample format supported natively, matching our internal DSP sample type [cpal docs.rs](https://docs.rs/cpal/latest/cpal/).
- Real-time priority features (`realtime`/`realtime-dbus` on Linux, ASIO on Windows) for reducing xrun risk when available [cpal github](https://github.com/RustAudio/cpal), [cpal crate docs](https://docs.rs/crate/cpal/latest).

Not selected (and why):

- **RtAudio C++ bindings (`rtaudio-sys`):** would work (CubicSDR/SDR++ use RtAudio), but it's an FFI layer with unsafe bindings; we'd lose the pure-Rust benefit and cpal already provides the same cross-platform abstraction. RtAudio's automatic format/channel compensation is nice but cpal's explicit control is preferable for an app that wants to own its pipeline. [RtAudio home](https://caml.music.mcgill.ca/~gary/rtaudio/), [RtAudio class ref](https://caml.music.mcgill.ca/~gary/rtaudio/classRtAudio.html).
- **PortAudio bindings:** SDR# uses PortAudio, but that's a C# app with no native audio API; Rust has cpal. Less actively maintained than cpal. [portaudio faq](https://portaudio.com/faq.html).
- **Native platform APIs directly (WASAPI alone, ALSA alone, CoreAudio alone):** would require three separate implementations with three separate build-dependency sets — defeats "portability first". cpal already wraps them correctly.
- **rodio:** playback-oriented `Sink`/`Source` API on top of cpal + Symphonia (MP3/FLAC/WAV/Vorbis/MP4). Not suitable for continuous live SDR output; only for "play a recording file" feature. [rodio docs.rs](https://docs.rs/rodio/latest/rodio/), [rodio package](https://openapps.pro/packages/rodio).

#### cpal capabilities we will use

| Capability | Use |
|---|---|
| Device enumeration (hosts, devices, metadata, supported configs) | Audio device-selection UI, host info display. [cpal docs.rs](https://docs.rs/cpal/latest/cpal/) |
| `OutputStreamBuilder` / `OutputStream` (format, rate, channels, buffer size, host API) | Build the live audio stream. [cpal docs.rs](https://docs.rs/cpal/latest/cpal/) |
| Data callback (`&mut [f32]` to fill) | The real-time pop-from-ring-buffer + copy path. [cpal docs.rs](https://docs.rs/cpal/latest/cpal/) |
| Error callback (`StreamError`) | Log at ERROR; handle device disconnect, `RealtimeDenied`. [cpal docs.rs](https://docs.rs/cpal/latest/cpal/) |
| Host API selection (`host_from_id`) | WASAPI default on Windows; ASIO optional; ALSA default on Linux; PipeWire optional; CoreAudio on macOS. [cpal github](https://github.com/RustAudio/cpal), [cpal crate docs](https://docs.rs/crate/cpal/latest) |
| Buffer size control (frames) | Latency tuning UI. [cpal docs.rs](https://docs.rs/cpal/latest/cpal/) |
| Real-time priority (`realtime`/`realtime-dbus`) | Reduce xrun risk when available. [cpal github](https://github.com/RustAudio/cpal), [cpal crate docs](https://docs.rs/crate/cpal/latest) |

#### cpal limitations we work around

1. **No sample-rate conversion.** cpal opens a stream at the requested rate; if the device doesn't support it, the open fails. We always run SRC in the DSP thread and feed the ring buffer at the device's native rate. Never ask cpal to resample. [cpal github](https://github.com/RustAudio/cpal)
2. **Linux build requires ALSA dev files even for non-ALSA backends.** `libasound2-dev` (or equivalent) is a hard build dependency on Linux even when using JACK/PipeWire/PulseAudio. [cpal github](https://github.com/RustAudio/cpal) We gate audio behind a Cargo feature so headless/Pi builds can omit it.
3. **ASIO build is complex.** Requires ASIO SDK, LLVM/Clang (for bindgen), setting `CPAL_ASIO_DIR`, and enabling the `asio` feature. [destenson/RustAudio--cpal](https://github.com/destenson/RustAudio--cpal) We make ASIO an *optional* low-latency path, document the setup, and don't default to it.
4. **No built-in mixing/effects/codecs.** cpal is pure I/O. Mixing multiple demodulators, volume, and any processing is our responsibility — which is fine; we want explicit control.
5. **ALSA legacy blocking API.** On older platforms that only expose blocking ALSA, cpal creates a thread per stream internally to provide non-blocking behavior. [cpal docs.rs](https://docs.rs/cpal/latest/cpal/) Not a concern on modern Linux/Pi, but worth knowing for xrun diagnosis.

---

## 2. Sample Rate Strategy

> **As built (2026-12-03):** the conversion to the device's rate is done by the demodulator's own
> polyphase resampler, not `rubato`; see [DSP_ARCH_DECISIONS.md](DSP_ARCH_DECISIONS.md), "Step 5 as
> built". The text below is the original plan.

### Decision: **target 48 kHz as the standard demod output rate; resample to the device's native rate via `rubato` in the DSP thread; prefer matching the device rate to eliminate SRC, but always have SRC as a fallback.**

This combines:

- GQRX's pragmatic "fix everything at 48 kHz and resample the input" [gqrx design](https://www.gqrx.dk/doc/gqrx-design) [gqrx issue #615](https://github.com/gqrx-sdr/gqrx/issues/615),
- CubicSDR's per-device rate matching [audio-subsystem.md](https://github.com/cjcliffe/CubicSDR/blob/master/docs/design/audio-subsystem.md),
- SDRangel's default 48 kHz baseband rate for AM/NFM/SSB [sdrangel audio.md](https://github.com/f4exb/sdrangel/blob/master/sdrgui/audio.md),
- and avoids CubicSDR's "drop until match" anti-pattern (which is a fallback for their architecture, not a general solution).

#### Why 48 kHz?

- Default audio rate for GQRX, SDRangel, and most consumer audio hardware. [gqrx issue #615](https://github.com/gqrx-sdr/gqrx/issues/615) [sdrangel audio.md](https://github.com/f4exb/sdrangel/blob/master/sdrgui/audio.md)
- 48 kHz captures the full audio bandwidth of most SDR demodulators (AM/FM/SSB audio is well under 20 kHz; even wide FM is under 15 kHz audio). It is a clean multiple of common DSP rates.
- 44.1 kHz (CD rate) is the other common device rate; 48 → 44.1 is a standard SRC ratio that `rubato`'s FFT resampler handles well.
- The demodulator's output rate should be independent of the device rate so the DSP pipeline is deterministic and testable.

#### Two-part strategy

**Part A — Prefer matching the device rate (no SRC needed).**

When the user selects an audio device, query its supported sample rates. If the device natively supports 48 kHz (or the demod's output rate), configure the cpal stream at that rate and bypass SRC entirely. Lowest-latency, highest-quality path: the demod produces at 48 kHz, the ring buffer is filled at 48 kHz, the cpal callback consumes at 48 kHz. No resampling, no quality loss, no CPU cost.

Many modern devices (especially on Windows WASAPI and Linux PipeWire/ALSA) support 48 kHz natively. On devices that only support 44.1 kHz, or 48 kHz *and* 44.1 kHz, or a limited set, we fall through to Part B.

**Part B — Resample from demod rate to device rate via `rubato` (always available).**

When the device's native rate doesn't match the demod output rate, the DSP thread runs an SRC stage:

```
demod output: f32 samples at R_demod (e.g. 48000 Hz)
    → rubato resampler (DSP thread)
    → f32 samples at R_device (e.g. 44100 Hz)
    → push to ringbuf::HeapRb<f32>  (DSP→ audio callback consumes at R_device)
```

The ring buffer is *always* filled at the **device's** rate, so the cpal callback never needs to know about SRC. The callback's job is unchanged regardless of whether SRC is active.

**Which `rubato` algorithm to use:**

| Scenario | Algorithm | Why |
|----------|-----------|-----|
| Fixed ratio (most common: 48000 → 44100, or 48000 → device-native) | `rubato` fixed-ratio FFT resampler (`Resampler::new_fir` with the `Fft` variant), or `process_all_into_buffer` path | FFT-based, fixed ratio, high quality, fast. Uses `realfft` under the hood. [rubato docs.rs](https://docs.rs/rubato/latest/rubato/), [rubato github](https://github.com/HEnquist/rubato), [rubato crate docs](https://docs.rs/crate/rubato/latest) |
| Variable ratio / clock drift (device clock differs from demod clock over time, gradual buffer drift) | `rubato::Async::new_sinc` (band-limited sinc, best quality) or `Async::new_poly` (polynomial, fast, no anti-aliasing) | Async resampler supports variable ratio per chunk, useful for tracking a slowly drifting device clock. `new_sinc` for quality; `new_poly` for speed when anti-aliasing isn't critical. [rubato docs.rs](https://docs.rs/rubato/latest/rubato/), [rubato crate docs](https://docs.rs/crate/rubato/latest) |
| Last-resort / extreme CPU constraint (Pi Zero-class hardware) | linear interpolation (rubato's `Async::new_poly` with order 1, or hand-rolled) | Fast but introduces imaging/aliasing. Only if profiling shows FFT resampler is too expensive. Not the default. |

**Defaults:** start with the fixed-ratio FFT resampler at a reasonable quality setting. For 48→44.1 kHz, this is more than adequate. Profile on Pi 4; if it's too heavy, drop to polyphase or linear.

**SRC placement 원칙이 명확해야 함:** SRC runs **in the DSP thread**, never in the audio callback. The audio callback must only pop from the ring buffer. [cpal github](https://github.com/RustAudio/cpal) confirms cpal does no SRC and warns that running a mismatched rate through PipeWire's internal resample can glitch.

#### Handling the device rate query

When a device is selected:

1. Query `device.supported_input_configs()` / `supported_output_configs()` (cpal) to get the range of supported rates and formats. [cpal docs.rs](https://docs.rs/cpal/latest/cpal/)
2. Pick the closest supported rate to our target (48 kHz). If 48 kHz is supported, use it (Part A, no SRC). Otherwise pick the closest and enable SRC (Part B).
3. If the device supports multiple rates and the user wants to switch, re-open the stream at the new rate (cpal stream reconfiguration or tear-down + re-create).
4. Log the chosen rate, whether SRC is active, and the SRC ratio at INFO on stream setup. (See audio logging in logging_plan and arch_plan §8.4.)

#### Edge cases

- **Device at 44.1 kHz, demod at 48 kHz:** SRC active, ratio = 44100/48000 = 0.91875. FFT resampler handles this cleanly.
- **Device at 48 kHz, demod at 48 kHz:** no SRC. Lowest latency.
- **Device at 96 kHz:** unusual for SDR audio (wasteful), but if the user wants it, demod at 48 kHz → SRC up to 96 kHz. Or offer a setting to run the demod at 96 kHz if the DSP can handle it (doubles DSP audio rate cost). Default: don't do this; keep demod at 48 kHz.
- **Device doesn't support any reasonable rate:** log WARN, fall back to the closest available, inform the user in the UI.

#### What about the RF sample rate (device sample rate)?

The RF sample rate (e.g. 2.4 MS/s for RTL-SDR) is a separate concern handled by the device layer and the DSP pipeline's decimation/channelization. The audio sample rate is downstream of demodulation. The demodulator's audio output rate is what we're discussing here. The ARCH_PLAN.md §4.2 SRC (rubato) is the same crate; the audio SRC is a second instance or a shared resampler depending on whether the ratios coincide. Start with a dedicated audio SRC instance for clarity; share later if profiling shows benefit.

---

## 3. Threading Model

### Decision: **three distinct execution contexts — DSP thread, audio callback thread (cpal-owned), GUI thread — communicating via a lock-free ring buffer (DSP → audio) and atomics/events (audio → GUI). Multi-demodulator support uses a CubicSDR-inspired controller/bound pattern.**

This is the threading model outlined in `ARCH_PLAN.md` §8.3, expanded with the multi-demodulator pattern and the full buffer-management story.

#### 3.1 Context map

```
Thread 1 — Main / GUI thread (slint event loop)
    · owns the slint UI
    · reads atomics: audio_buffer_fill, audio_xrun_count
    · receives events over flume channel: stream_state changes, audio level meters (optional)
    · sends commands over flume channel: tune, gain, mode, audio device, volume, buffer size
    · NEVER blocks on DSP or audio

Thread 2 — DSP engine thread (user-created, engine-owned)
    · owns the IQ capture → FFT → demodulator pipeline
    · runs SRC (rubato) in the DSP thread, after demod, before the ring buffer
    · pushes demodulated+resampled audio into ringbuf::HeapRb<f32> producer end
    · may run multiple demodulators (see §3.4)
    · priority: normal, or boosted if profiling shows starvation
    · NEVER blocks waiting for the audio callback

Thread 3 — Audio callback thread (cpal-owned, real-time)
    · cpal calls the data_fn repeatedly
    · pops from ringbuf::HeapRb<f32> consumer end into &mut [f32]
    · on empty: fill remainder with silence, increment xrun_count, log WARN
    · NEVER allocates, NEVER does SRC, NEVER does DSP, NEVER blocks
    · periodically snapshots ring buffer fill → atomic for GUI/logging
```

#### 3.2 The ring buffer — DSP → audio

**Type:** `ringbuf::HeapRb<f32>` (lock-free, heap-allocated, single-producer/single-consumer). Used by the cpal+rubato community example. [ringbuf](https://crates.io/crates/ringbuf) [cpal+rubato community example](https://users.rust-lang.org/t/decode-a-audio-file-that-cpal-can-consume-properly/110792)

**Why f32?** cpal supports `f32` natively, our internal DSP uses `f32`, and we convert to `i16` only at the final output stage if the device requires it (cpal handles format conversion internally for some backends, but we prefer to feed `f32` and let cpal handle the device-specific conversion, or convert ourselves for devices that need `i16`). Storing `f32` in the ring buffer keeps the DSP→audio path homogeneous.

**Size:** configurable, power-of-two preferred for clean wrapping. Defaults per target:

| Target | Default buffer size (frames) | Latency at 48 kHz | Rationale |
|--------|------|------|------|
| Modern desktop (AVX FFT, plenty of CPU) | 1024 | ~21 ms | Tight latency, low xrun risk with fast DSP |
| Low-end desktop / laptop | 2048 | ~43 ms | Comfortable cushion |
| Raspberry Pi 4 / 5 | 4096 | ~85 ms | CPU is the bottleneck; larger buffer absorbs DSP stalls |
| Raspberry Pi (older / Zero-class) | 4096–8192 | ~85–170 ms | Even more cushion; audio latency is less critical than avoiding xruns on weak silicon |
| Windows ASIO (low-latency path) | 256–512 | ~5–11 ms | ASIO's whole point; only if the user has ASIO hardware and wants it |

These are starting defaults; the user can adjust via the latency/buffer-size setting (see §6).

**Producer (DSP thread) behavior:**
- Push demodulated+resampled samples in chunks (e.g. per demod buffer, which might be 1024–4096 samples).
- If the ring is full: drop the excess, log at DEBUG with the drop count. **Never block the DSP thread** waiting for the audio callback. The DSP thread has higher-priority work (FFT, demod) and must not stall on audio.
- If the ring is consistently full (DSP overproducing or buffer too large): log at DEBUG, maybe reduce the demod output rate or increase the device buffer size.

**Consumer (audio callback) behavior:**
- Pop up to the available count into `&mut [f32]`.
- If fewer than the frame count are available (ring emptied mid-call): fill the remainder with `0.0` (silence, not a loud pop — pure silence is simpler and standard, though a very low noise floor of e.g. `0.0001` is arguably better to avoid a "click" when silence resumes; choose silence for simplicity). Increment `xrun_count`. Log first few at WARN, persistent at INFO with buffer fill.
- Copy into the output buffer. Return. That's it.

**Pre-buffering before starting the stream:** Before calling `stream.play()`, fill the ring buffer to ~150 ms of audio (CubicSDR's pre-buffer value [audio-subsystem.md](https://github.com/cjcliffe/CubicSDR/blob/master/docs/design/audio-subsystem.md)). This absorbs the initial scheduling latency before the first callback fires. On Linux with `SCHED_FIFO` (if we use realtime-dbus), this is especially important.

#### 3.3 Audio callback — strict rules (enforced in code review)

These are the rules from `ARCH_PLAN.md` §8.3, made concrete:

1. **Only pop from the ring buffer and copy samples.** No DSP, no SRC, no allocation, no file I/O, no channel sends, no mutex locks (other than the ring buffer's internal lock-free ops).
2. **On empty, fill with silence.** `0.0`. Never leave garbage, never repeat the last sample (causes a "stuck" sound), never panic.
3. **Increment `xrun_count` (AtomicU32).** Primary metric for audio health. The GUI displays it; the logging subsystem emits it.
4. **Snapshot buffer fill periodically.** Every N callbacks (e.g. every 64 frames, or every second callback), read the ring buffer's current fill level and store it in an `AtomicU32` or similar. The GUI can poll this for a buffer-fill meter; the logging subsystem can emit it at DEBUG/TRACE.
5. **No panics.** The audio callback must not panic. If a panic occurs in the callback, cpal may catch it (depending on the backend) but the stream is effectively dead. Use `catch_unwind` if there's any uncertain code, but ideally the callback is so simple that panics are impossible.

#### 3.4 Multi-demodulator audio — CubicSDR controller/bound pattern

CubicSDR's architecture document describes a clean pattern for multiple demodulators sharing one audio device [audio-subsystem.md](https://github.com/cjcliffe/CubicSDR/blob/master/docs/design/audio-subsystem.md):

- **One AudioThread per physical output device** acts as the "controller" — it owns the cpal stream and the real-time `audioCallback`.
- **One AudioThread per demodulator** acts as a "bound" thread — it pushes audio packets to a queue that the controller consumes.
- The controller's `audioCallback` mixes audio from all bound threads in real-time.

For RustySDR, we adapt this as follows:

```
Each demodulator (AM, FM, SSB, etc.) produces f32 samples at R_demod.
    → each demodulator has its own ring buffer (or a shared one with per-stream IDs)
    → a "mixer" stage (in the DSP thread, or in the audio callback if mixing is cheap) combines them
    → the combined stream goes into the single cpal ring buffer (DSP→audio)
```

**Simplicity-first approach for v1:** start with one demodulator → one ring buffer → one cpal stream. If we add a second receiver (dual VFO), each demodulator gets its own ring buffer, and a mixer combines them (with per-demodulator gain/mute/solo controls) before the cpal stream. The mixer runs in the DSP thread, not the audio callback, to keep the callback simple. The CubicSDR controller/bound pattern is the target architecture for multi-VFO; we don't need it for single-VFO v1.

**Per-demodulator gain/mute:** each demodulator's contribution to the mix has a gain (0.0 = muted). This is a simple multiply in the mixer. The GUI controls these per-demodulator gains. Same pattern CubicSDR uses for per-demodulator gain and mute/solo [audio-subsystem.md](https://github.com/cjcliffe/CubicSDR/blob/master/docs/design/audio-subsystem.md).

**Why not mix in the audio callback?** Mixing N demodulators in the real-time callback adds N multiplies per sample, which is cheap for N=2 but complicates the callback and makes the real-time path depend on the number of active demodulators. Better to mix in the DSP thread and feed a single combined stream to the ring buffer. The tradeoff is that the DSP thread does the mixing work, but the DSP thread is not on the strict real-time critical path in the same way the audio callback is. Keep the audio callback as simple as possible.

#### 3.5 GUI → audio communication (control)

All audio configuration changes come from the GUI as typed commands over the `flume` channel (per `ARCH_PLAN.md` §7.2):

| Command | Effect |
|---|---|
| `AudioDeviceSelect(DeviceId)` | Re-open the cpal stream on the new device (query its rates, pick closest to 48 kHz, enable/disable SRC, start stream) |
| `AudioVolume(f32)` | Set the master output gain (applied in DSP thread before the ring buffer, or in the mixer for multi-demod) |
| `AudioBufferSize(u32)` | Re-open the cpal stream with the new buffer size (frames) |
| `AudioLatencyPreset(LatencyPreset)` | Map to a buffer size (e.g. `Low` → 1024, `Normal` → 2048, `High` → 4096) and re-open |
| `AudioMute(bool)` | Master mute — set a master gain to 0.0 or 1.0; in the callback, the samples are already multiplied by the gain before being pushed (or the gain is applied in the DSP thread) |
| `AudioRecordingToggle` | Start/stop WAV recording (see §7) |

These commands are picked up by the engine on its next iteration (atomic/mutex snapshot of the command queue, per `ARCH_PLAN.md` §7.2). Stream re-opening is an async operation from the engine's perspective — don't do it in the GUI thread.

#### 3.6 Audio → GUI communication (status)

The audio subsystem reports status to the GUI via:

- **Atoms (polled by GUI, never blocking):**
  - `AUDIO_BUFFER_FILL`: `AtomicU32` — current ring buffer fill in frames (or percentage). GUI shows a buffer-fill meter.
  - `AUDIO_XRUN_COUNT`: `AtomicU32` — incremented on each xrun. GUI shows the count (resets on stream re-open or manually).
  - `AUDIO_STREAM_ACTIVE`: `AtomicBool` — whether the cpal stream is currently playing.
- **Events over the flume channel:**
  - `AudioStreamEvent { device_name, sample_rate, format, buffer_size_frames, src_active, src_ratio, realtime_achieved }` — emitted on stream setup (INFO-level equivalent in the UI).
  - `AudioErrorEvent { error }` — emitted on `StreamError` from cpal's `err_fn`.
  - `AudioLevelEvent { rms, peak }` — optional periodic audio level (RMS/peak in f32 domain) for an S-meter or level meter in the GUI. Computed in the DSP thread from the demodulated samples before they enter the ring buffer (cheap: a running RMS/Peak accumulator). Not in the audio callback.

---

## 4. Platform-Specific Considerations

### 4.1 Windows

#### Default backend: WASAPI (shared mode)

cpal's default Windows backend is WASAPI. [cpal github](https://github.com/RustAudio/cpal) This is the right default for RustySDR:

- Works out of the box — no additional SDK, driver, or configuration needed.
- Shared mode mixes with other apps, so the user can have RustySDR playing while other audio apps run. This is the expected behavior for a general-purpose SDR app.
- Latency is reasonable: ~10–30 ms of mixer latency on top of hardware latency in shared mode. [audiolatencytest.org](https://audiolatencytest.org/guides/windows-asio-vs-wasapi-latency/) For SDR listening (not pro-audio recording or live TX), this is perfectly acceptable.

**WASAPI exclusive mode** is available via cpal's stream configuration (requesting exclusive mode). Exclusive mode bypasses the mixer, gives bit-perfect output, and can achieve ~2–5 ms latency class with small buffers. [audiolatencytest.org](https://audiolatencytest.org/guides/windows-asio-vs-wasapi-latency/) [NAudio WasapiOut](https://github.com/naudio/NAudio/blob/main/Docs/WasapiOut.md) For RustySDR, exclusive mode is an *option* for users who want the lowest possible latency, but it blocks other apps from the device — not ideal as a default. Offer it as a checkbox in the audio settings: "Exclusive mode (lower latency, blocks other apps)".

#### ASIO — optional low-latency path

ASIO (Steinberg's Audio Stream Input/Output) bypasses the Windows audio stack entirely and gives direct hardware access via the sound card's native ASIO driver. [destenson/RustAudio--cpal](https://github.com/destenson/RustAudio--cpal) [audiolatencytest.org](https://audiolatencytest.org/guides/windows-asio-vs-wasapi-latency/)

- **Native ASIO drivers** (Focusrite, RME, MOTU, Steinberg, and many pro audio interfaces) are the gold standard: ~1.3 ms at 64 samples/48 kHz. [audiolatencytest.org](https://audiolatencytest.org/guides/windows-asio-vs-wasapi-latency/)
- **ASIO4ALL** is a generic wrapper over WDM/KS for devices without native ASIO. Useful fallback, but stability depends on the underlying driver. [audiolatencytest.org](https://audiolatencytest.org/guides/windows-asio-vs-wasapi-latency/)

**For RustySDR:** ASIO is beneficial when the user needs the lowest possible latency or when WASAPI shared mode is causing issues (a common SDR# complaint [Reddit r/RTLSDR](https://www.reddit.com/r/RTLSDR/comments/s78izs/no_sound_on_rtlsdr/?rdt=53735)). We offer ASIO as an *optional* backend, not the default.

**Implementation requirements for ASIO in cpal:**
- Enable the `asio` feature in cpal's `Cargo.toml`: `cpal = { version = "...", features = ["asio"] }`
- Download the ASIO SDK (Steinberg's SDK, or the ASIO4ALL SDK for ASIO4ALL support) and place it in a known directory.
- Set the `CPAL_ASIO_DIR` environment variable to point to the SDK directory before building.
- LLVM/Clang must be available for bindgen (cpal uses bindgen to generate the ASIO bindings). [destenson/RustAudio--cpal](https://github.com/destenson/RustAudio--cpal)
- Select the ASIO host via `cpal::host_from_id(cpal::HostId::Asio)` when building the stream.

**User-facing:** in the audio settings, list the available hosts (WASAPI, ASIO if built with the feature). If ASIO is selected but the build doesn't include the `asio` feature, show a message explaining how to enable it (or just hide the ASIO option if the feature is off). Don't require ASIO for normal use.

**Known issue to document:** SDR# users have reported no audio until switching to an ASIO input device [Reddit r/RTLSDR](https://www.reddit.com/r/RTLSDR/comments/s78izs/no_sound_on_rtlsdr/?rdt=53735) — a driver/configuration issue. If RustySDR users report similar, the troubleshooting steps are: check the selected output device, try WASAPI shared → exclusive → ASIO, check that the device isn't muted in Windows, check sample rate matching.

#### Virtual Audio Cable output on Windows

Many SDR users pipe audio to external decoders (WSJT-X, MultiPSK, DSD) via **Virtual Audio Cable (VAC)** or **VB-Audio Cable** [rtl-sdr.com tag cubicsdr](https://www.rtl-sdr.com/tag/cubicsdr/). These create loopback devices that appear as sound cards.

- cpal enumerates these as normal output devices. The user selects "VAC Input" or "Cable Input" in the device dropdown.
- We don't need to do anything special — cpal treats them as regular devices. Just document that VAC/VB-Audio Cable works and show them in the device list.
- **WASAPI loopback capture:** Windows also has a WASAPI loopback mode that captures the system's output mix. This is an *input* feature (for monitoring), not directly relevant to output, but worth knowing if we add an "audio input for monitoring" feature later.

#### 32-bit vs 64-bit plugin mismatch (SDR# specific, but note for context)

SDR# users have had audio/plugin failures when using the 64-bit version of SDR# with 32-bit plugins [YouTube](https://www.youtube.com/watch?v=E15w8qeDcvI). This is an SDR#-specific issue (C# plugins, not relevant to RustySDR), but it's a reminder that bitness mismatches cause audio failures. For RustySDR, we're a single native binary — no plugin architecture to worry about.

---

### 4.2 Linux

#### Default backend: ALSA

cpal's default Linux backend is ALSA. [cpal github](https://github.com/RustAudio/cpal) This is the right default:

- ALSA is the kernel-level audio API + userspace library (`libasound`). It gives direct hardware access with the lowest possible latency on Linux.
- It works on all Linux targets including Raspberry Pi (the `snd_bcm2835` / `snd_rpi_*` kernel driver exposes the built-in audio via ALSA).
- Build dependency: `libasound2-dev` (or `alsa-lib-devel`) is required even if you only use JACK/PipeWire/PulseAudio backends. [cpal github](https://github.com/RustAudio/cpal) We document this in the build instructions.

**Limitation of ALSA:** it's a raw API — no software mixing, no network streaming, typically one app at a time. For a desktop Linux user running a desktop environment, ALSA alone means RustySDR would block other apps from the audio device. This is why most desktop Linux users are on a sound server (PulseAudio or PipeWire) that provides mixing.

#### PipeWire — recommended for desktop Linux

PipeWire is the modern replacement for PulseAudio + JACK, and is increasingly the default on Linux desktops (Fedora, Ubuntu, Arch, etc.). [cpal crate docs](https://docs.rs/crate/cpal/latest)

- cpal has an optional PipeWire backend: requires `libpipewire-0.3-dev`, minimum PipeWire 0.3.53. [cpal crate docs](https://docs.rs/crate/cpal/latest)
- PipeWire provides both desktop integration (mixing, network streaming, per-app volume) and low-latency capability (it handles pro-audio routing like JACK).
- **For SDR on Linux:** PipeWire is increasingly the best choice — it gives desktop integration *and* low-latency capability. If the user is on a PipeWire system, using the PipeWire backend avoids the "one app at a time" ALSA limitation while keeping latency reasonable.
- **Important cpal note:** if the stream's sample rate doesn't match PipeWire's clock rate, PipeWire will resample internally, which can cause audible glitches/underruns without an xrun being reported — especially at small buffers. [cpal github](https://github.com/RustAudio/cpal) The fix: match the stream rate to PipeWire's clock rate. We handle this by querying the device's supported rates and picking the closest to 48 kHz (our SRC strategy handles any residual mismatch).

**Recommendation:** detect whether PipeWire is available (cpal's device enumeration will show PipeWire devices if the backend is enabled) and prefer it on desktop Linux. Offer ALSA as a fallback for users who want raw hardware access or are on a system without PipeWire.

#### PulseAudio — legacy, but still common

- cpal optional backend: requires `libpulse-dev`. [cpal github](https://github.com/RustAudio/cpal)
- Historically the default on most Linux desktops; still common on older systems and some distributions.
- Adds a scheduling layer that can buffer; latency is higher than raw ALSA but generally acceptable for SDR listening.
- SDRangel explicitly supports PulseAudio virtual devices (null sinks) for virtual audio cables [sdrangel audio.md](https://github.com/f4exb/sdrangel/blob/master/sdrgui/audio.md).
- GQRX can use PulseAudio as its audio output [gqrx github](https://github.com/gqrx-sdr/gqrx).

**Recommendation:** PulseAudio works, but it's the "legacy" choice now that PipeWire is the future. Support it for compatibility, but don't prefer it over PipeWire on systems that have both. The user can select the backend if needed.

#### JACK — pro-audio, optional

- cpal optional backend on Linux, macOS, Windows. Requires `libjack-jackd2-dev`. [cpal github](https://github.com/RustAudio/cpal)
- Professional audio server for low-latency routing between apps.
- Overkill for typical SDR listening; useful for studio-grade SDR setups where audio is routed to multiple processing apps (e.g. SDR → JACK → DSP → recorder).
- **Recommendation:** support it as an option for advanced users, but don't make it a primary path. If a user has JACK running, cpal will enumerate JACK devices and they can select them.

---

### 4.3 Raspberry Pi

#### Audio backend: ALSA direct (no sound server)

The Pi's built-in audio uses the `snd_bcm2835` (or `snd_rpi_*`) kernel driver, accessible via ALSA as a regular sound card (`aplay`, `arecord`). [cpal github](https://github.com/RustAudio/cpal)

- **This is the recommended path on Pi.** ALSA direct gives the lowest latency and no sound server overhead.
- cpal's ALSA backend works directly on the Pi. No PulseAudio or PipeWire needed.
- If the user wants virtual audio cables on Pi (e.g. for multi-demodulator setups like the CubicSDR on Pi4 VAC discussion [RadioReference forum](https://forums.radioreference.com/threads/need-12-vacs-for-cubicsdr-on-pi4-ie-creating-more-than-one-also-snd-aloop-audio-help.428662/)), use the `snd-aloop` kernel module for virtual loopback ALSA devices. [RadioReference forum](https://forums.radioreference.com/threads/need-12-vacs-for-cubicsdr-on-pi4-ie-creating-more-than-one-also-snd-aloop-audio-help.428662/)

**Why not PulseAudio on Pi?** PulseAudio can run on Pi but adds overhead; it's not typically installed by default on minimal Pi OS. For SDR, the CPU is the bottleneck (FFT, demodulation), not audio — adding a sound server on top of ALSA is unnecessary overhead. [gqrx streaming audio over UDP](https://www.gqrx.dk/doc/streaming-audio-over-udp) [Rigflow server on Pi/ARM](https://www.rtl-sdr.com/rigflow-a-networked-hf-sdr-transceiver-app-in-rust-with-real-time-dsp-over-udp/)

**Why not PipeWire on Pi?** PipeWire can run on Pi but is heavier than ALSA. For a headless/Pi SDR app, ALSA direct is the standard approach. If the user is running a desktop Pi (with a display and desktop environment), PipeWire may already be present and can be used, but ALSA is still the simpler, lower-overhead path.

#### CPU is the bottleneck, not audio

On the Pi, the DSP chain (FFT, demodulation) is the constraint, not audio output. This has implications for the audio architecture:

- **Use a larger ring buffer on Pi.** 4096 frames (~85 ms at 48 kHz) or more. This absorbs DSP stalls when the Pi's CPU is busy with the FFT/demod chain.
- **Use the Power-of-two buffer sizes.** ALSA and cpal prefer power-of-two buffer sizes; they align with ALSA's period/buffer semantics.
- **Priority boosting may help.** The `realtime-dbus` feature (rtkit via D-Bus) can boost the DSP thread's priority on Linux, reducing the chance that the GUI or other processes starve the DSP thread. [cpal github](https://github.com/RustAudio/cpal) This requires `CAP_SYS_NICE` / root / `rtprio` limit configuration. Document it as an optional setup for Pi users who experience xruns.
- **Keep demodulation and spectrum on separate workers.** Decided in [DSP_ARCH_DECISIONS.md](./DSP_ARCH_DECISIONS.md#threading), so a slow FFT can't starve the audio pipeline. Whether one demodulation worker is enough on a Pi 4 still needs measuring.

#### Pi audio latency — what to expect

- ALSA direct on Pi: latency is hardware-limited (the PCM DMA period size). With a reasonable buffer (e.g. 2 periods of 1024 frames at 48 kHz), latency is ~40–50 ms. This is fine for SDR listening.
- The bigger concern is **xruns** (buffer underruns) when the DSP can't keep up. The larger ring buffer + priority boosting + buffer-size tuning address this.
- GQRX runs on Pi (blogged with Airspy HF+) [gqrx streaming audio over UDP](https://www.gqrx.dk/doc/streaming-audio-over-udp) — proof that SDR audio on Pi is viable.
- Rigflow's server runs on Pi/ARM [RTL-SDR article](https://www.rtl-sdr.com/rigflow-a-networked-hf-sdr-transceiver-app-in-rust-with-real-time-dsp-over-udp/) — another data point.

---

## 5. Audio Quality Considerations

### 5.1 Internal sample format: `f32` throughout, convert to `i16` only at the final output stage if needed

All studied SDR apps use 32-bit float for internal audio processing, converting to 16-bit integer only at the final output stage (CubicSDR's WAV writer scales float→int16 [audio-subsystem.md](https://github.com/cjcliffe/CubicSDR/blob/master/docs/design/audio-subsystem.md)). cpal supports `f32` natively. [cpal docs.rs](https://docs.rs/cpal/latest/cpal/)

- **Why f32?** Headroom. SDR demodulated audio can have dynamic range spikes (e.g. a strong signal suddenly appearing). `f32` gives us ~1500 dB of dynamic range to absorb overshoot without clipping. `i16` gives us ~96 dB — enough for final output, but not enough for intermediate processing where gain staging matters.
- **Where we convert to i16:** if the audio device requires `i16` (some ALSA devices, some WASAPI configurations), we convert in the DSP thread before pushing to the ring buffer, or let cpal handle the conversion (cpal can open a stream in `i16` format and we feed `i16`). Prefer to keep `f32` in the ring buffer and convert at the ring buffer's producer side if the device needs `i16` — this keeps the ring buffer homogeneous and the conversion in the DSP thread (not the callback). Actually, the simpler approach: **open the cpal stream in `f32` format** whenever the device supports it (most do), and let cpal handle the device-specific conversion internally if needed. If the device only supports `i16`, open the stream in `i16` and convert in the DSP thread before pushing. Document both paths.

### 5.2 Anti-alias filtering

**Primary anti-alias filter: the demodulator's own receive filter.**

When we demodulate, the demodulator's receive filter (the bandpass/decimation filter that selects the channel of interest) is the primary anti-alias filter. It removes out-of-band energy before demodulation. This is the standard SDR approach and is sufficient for most cases.

**Secondary anti-alias filter: the SRC's anti-alias filter.**

When we downsample from the demod output rate to a lower device rate (e.g. 48 kHz → 44.1 kHz is upsampling, not downsampling, so anti-alias is less critical; but 48 kHz → 32 kHz or lower would be downsampling), the SRC must apply an anti-alias filter to prevent imaging. `rubato`'s FFT resampler and `Async::new_sinc` both include proper anti-alias filtering (that's the point of using them over linear interpolation). [rubato docs.rs](https://docs.rs/rubato/latest/rubato/), [rubato crate docs](https://docs.rs/crate/rubato/latest) Linear interpolation (`Async::new_poly` with a low-order polynomial, or hand-rolled) does *not* include anti-aliasing — use it only when quality doesn't matter (e.g. extreme CPU constraint) and the rate ratio is near-1:1.

**When downsampling is aggressive (e.g. 48 kHz → 8 kHz for a narrowband mode):**
- The demodulator's output rate for that mode might already be 8 kHz (e.g. for CW or narrowband SSB, the audio bandwidth is very small). In that case, the demodulator itself produces at 8 kHz, and we feed 8 kHz to the device (if the device supports it) or resample 8 kHz → device rate.
- If the demodulator produces at 48 kHz and we want to downsample to 8 kHz for a narrowband mode, the SRC's anti-alias filter must be aggressive (sharp cutoff at 4 kHz, the Nyquist of 8 kHz). `rubato`'s FFT resampler with a high quality setting handles this. Alternatively, run the demodulator at 8 kHz for that mode — better to match the rate to the mode's bandwidth.

### 5.3 Sample rate conversion quality — what to use when

| Quality level | Algorithm | CPU cost | When to use |
|---|---|---|---|
| **High** | `rubato` fixed-ratio FFT resampler, or `Async::new_sinc` (band-limited sinc, variable ratio) | Moderate (FFT cost) | Default for all fixed-ratio conversions. Best quality. The common 48→44.1 kHz case is handled with negligible artifacts. |
| **Medium** | `rubato` resampler with a polyphase FIR (custom setup, or `Async::new_poly` with a higher-order polynomial) | Low-moderate | When FFT resampler is too heavy on Pi and sinc is too heavy, but linear is too poor. Polyphase gives good quality with less FFT overhead. |
| **Low (last resort)** | Linear interpolation (`Async::new_poly` with order 1, or hand-rolled) | Very low | Only on extremely constrained hardware (Pi Zero-class) where any FFT is too much, and only for near-1:1 ratios where imaging is minimal. Document the quality tradeoff. |

**Default:** FFT resampler at reasonable quality. Profile on Pi 4; if it's too heavy, drop to polyphase. Linear is a last resort, not a default.

### 5.4 Output sample format and device format mismatch

When the device supports `f32` (most modern devices on WASAPI, PipeWire, CoreAudio), we open the cpal stream in `f32` and feed `f32` directly. No conversion.

When the device only supports `i16` (some ALSA devices, older hardware):
- We open the cpal stream in `i16`.
- In the DSP thread, after SRC, we convert `f32` → `i16` (clamp to [-1.0, 1.0], scale to i16 range, round).
- Push `i16` samples to the ring buffer (the ring buffer becomes `HeapRb<i16>` for that device).
- The audio callback pops `i16` and copies.

This is a per-device configuration decision made at stream setup time. The ring buffer type may need to be generic over the sample format, or we use `f32` always and convert in the callback (discouraged — conversion in the callback is extra work in the hot path). Better: **keep the ring buffer as `f32` and convert in the DSP thread before pushing**, with a separate `i16` ring buffer path for `i16`-only devices. Or, simplest: **open the stream in `f32` whenever possible** (cpal will handle the device conversion internally for backends that support it), and only fall back to `i16` ring buffer for devices that truly require it.

**Recommendation:** default to `f32` stream format. Query the device's supported formats; if `f32` is supported, use it. If not, fall back to `i16` and convert in the DSP thread. Document the fallback.

---

## 6. User-Facing Audio Options

These are the controls the GUI exposes to the user for audio configuration.

### 6.1 Audio device selection

- **Device list:** enumerated via cpal (`enumerate_devices()` or host-specific enumeration). Display friendly name (cpal provides a name; we can enhance with host info, e.g. "WASAPI: Realtek Audio"). [cpal docs.rs](https://docs.rs/cpal/latest/cpal/)
- **Host info:** show which host API each device belongs to (WASAPI, ASIO, ALSA, PipeWire, PulseAudio, CoreAudio). Useful for debugging.
- **Default device:** pre-select the system default output device on first run. Let the user change it.
- **Device properties:** show supported sample rates, channel count, format support (for advanced users / debugging).
- **Persistence:** remember the selected device across sessions (config file, per `ARCH_PLAN.md` §9).

### 6.2 Volume control

- **Master volume:** a single gain applied to the demodulated audio before it enters the ring buffer (in the DSP thread). Range: 0.0 (mute) to 1.0 (full), possibly extended to >1.0 for boost (with clipping warning). Implemented as a simple `sample * gain` multiply.
- **Per-demodulator gain (multi-VFO):** when multiple demodulators are active, each has its own gain (0.0–1.0) in the mixer. The GUI shows a gain control per demodulator. Mute = gain 0.0.
- **Why not in the audio callback?** Applying gain in the callback is cheap (one multiply per sample), but it couples the gain to the real-time path. Better to apply it in the DSP thread (before the ring buffer) so the callback stays simple. The tradeoff is that the gain change takes effect on the next DSP buffer, not instantly — acceptable for a volume slider.
- **Display:** show the current master volume as a percentage or dB. Show per-demodulator gain in the demodulator panel.

### 6.3 Latency / buffer size settings

- **Preset-based (recommended for most users):** three presets — `Low` / `Normal` / `High` latency — mapping to buffer sizes:
  - `Low`: 512–1024 frames (10–21 ms at 48 kHz). For modern desktops with fast DSP.
  - `Normal`: 1024–2048 frames (21–43 ms). Balanced default.
  - `High`: 2048–4096 frames (43–85 ms). For Pi / low-end hardware / unreliable CPU.
  - The exact frame count per preset can be tuned per platform (e.g. Pi gets a higher frame count for the same preset).
- **Manual (advanced):** direct frame-count input (e.g. 512, 1024, 2048, 4096, 8192). For users who want precise control.
- **What changing the buffer size does:** re-opens the cpal stream with the new buffer size. There may be a brief audio gap during re-opening. Document this.
- **Display:** show the current buffer size in frames and the corresponding latency in milliseconds (at the current sample rate). Show the device's min/max buffer size range as a reference.

### 6.4 Sample rate display

- **Device sample rate:** the rate the cpal stream is running at (the device's native rate or the closest supported rate). Show in Hz (e.g. "48000 Hz").
- **Demod sample rate:** the rate the demodulator is producing at (e.g. "48000 Hz" for AM/FM, possibly different for other modes).
- **SRC status:** "SRC: off" (device rate matches demod rate) or "SRC: 48000 → 44100 (ratio 0.9188)" (SRC active). Show the ratio when SRC is active.
- **Effective audio bandwidth:** derived from the demod rate and the demodulator's filter bandwidth. Informational.

### 6.5 Mute / solo

- **Master mute:** toggles master gain between 0.0 and the set volume. Instant (gain change in the DSP thread on the next buffer).
- **Per-demodulator mute/solo (multi-VFO):** each demodulator has a mute toggle and a solo toggle. Solo = all other demodulators muted. Implemented in the mixer.

### 6.6 Audio host / backend selection (advanced)

- **Host dropdown:** WASAPI / ASIO (Windows), ALSA / PipeWire / PulseAudio / JACK (Linux), CoreAudio (macOS). Default to the platform default (WASAPI on Windows, ALSA on Linux, CoreAudio on macOS).
- **ASIO note:** if ASIO is selected but the build doesn't include the `asio` feature, show an informative message. Don't crash.
- **Exclusive mode (Windows):** checkbox in the audio settings. Default off. When on, the WASAPI stream runs in exclusive mode (lower latency, blocks other apps). [NAudio WasapiOut](https://github.com/naudio/NAudio/blob/main/Docs/WasapiOut.md)

### 6.7 Input device selection (future / TX)

- For a transmit-capable SDR (future feature), the user needs to select an audio *input* device (microphone, line-in, or a virtual cable from a CAT rig / digital mode decoder). cpal supports input streams; the architecture should leave room for it. For now, document it as a future option and ensure the cpal stream setup code can handle input streams (not just output).

---

## 7. Optional Advanced Features

These are features beyond the basic "demod audio → device" path. Some are useful for v1; others are future.

### 7.1 Virtual audio cable output

**Windows:**
- Virtual Audio Cable (VAC) and VB-Audio Cable create loopback devices that appear as sound cards. cpal enumerates them normally. The user selects them in the device dropdown. [rtl-sdr.com tag cubicsdr](https://www.rtl-sdr.com/tag/cubicsdr/)
- No special code needed — cpal treats them as regular output devices.
- Document that VAC/VB-Audio Cable works for piping audio to external decoders (WSJT-X, MultiPSK, DSD).

**Linux:**
- `snd-aloop` kernel module provides virtual loopback ALSA devices. [RadioReference forum](https://forums.radioreference.com/threads/need-12-vacs-for-cubicsdr-on-pi4-ie-creating-more-than-one-also-snd-aloop-audio-help.428662/)
- PulseAudio null sinks: SDRangel uses these for virtual devices [sdrangel audio.md](https://github.com/f4exb/sdrangel/blob/master/sdrgui/audio.md). cpal's PulseAudio backend can open them.
- PipeWire virtual devices: PipeWire can create virtual devices and loopbacks. cpal's PipeWire backend can open them.
- No special code needed — these appear as regular devices to cpal. Document the setup (e.g. `sudo modprobe snd-aloop` for snd-aloop, or PulseAudio/PipeWire commands for null sinks).

**Pi:**
- `snd-aloop` is the standard approach for virtual cables on Pi. [RadioReference forum](https://forums.radioreference.com/threads/need-12-vacs-for-cubicsdr-on-pi4-ie-creating-more-than-one-also-snd-aloop-audio-help.428662/)
- Document it for Pi users who want multi-demodulator audio routing.

### 7.2 Network audio streaming (UDP / RTP)

SDRangel has the most sophisticated network audio streaming of any SDR app studied [sdrangel audio.md](https://github.com/f4exb/sdrangel/blob/master/sdrgui/audio.md):

- **UDP streaming:** audio copied to a UDP stream with configurable destination address/port.
- **Codecs:** L16 (16-bit linear), L8, PCMA (A-law), PCMU (μ-law), G722 (64 kbit/s), Opus (64 kbit/s constant).
- **Decimation factor:** sample rate can be decimated before sending.
- **RTP protocol:** optional RTP over UDP with SDP files, playable in VLC, MX Player, ffmpeg.
- **Default:** 127.0.0.1:9998, L16, 48 kHz, mono.

GQRX also has UDP audio streaming since v2.3: 48 kHz, 16-bit S16LE, mono [gqrx streaming audio over UDP](https://www.gqrx.dk/doc/streaming-audio-over-udp). Used to connect to external decoders (gr-satellites, multimon-ng, direwolf). [gqrx streaming audio over UDP](https://www.gqrx.dk/doc/streaming-audio-over-udp)

**For RustySDR (future, but design the hook):**

- Add an optional UDP streaming output that taps the demodulated audio (post-SRC, pre-ring-buffer, or post-ring-buffer) and sends it over UDP.
- Start with L16/48 kHz/mono for compatibility (matches GQRX's format). Add Opus for bandwidth-constrained links later.
- RTP/SDP for standards compliance if we want interoperability with VLC/ffmpeg.
- This is a separate output path from the local audio device — the local device is still the primary output; UDP streaming is an optional additional output.
- **Architecture hook:** the UDP streamer is another consumer of the demodulated audio, like the recorder (§7.3). It taps the same audio stream. The fan-out in ARCH_PLAN.md §6 supports this.

### 7.3 Audio recording

- **Demodulated audio recording (WAV):** using `hound` (mature, pure Rust WAV read/write). [hound docs.rs](https://docs.rs/hound/latest/hound/) [hound github](https://github.com/ruuda/hound)
  - Record the demodulated audio (post-SRC, at the device rate, `f32` scaled to `i16` for WAV).
  - Configurable: manual start/stop, time-limited (auto-stop after N minutes), or continuous with auto-splitting by time limit (SDRangel-style [sdrangel audio.md](https://github.com/f4exb/sdrangel/blob/master/sdrgui/audio.md)).
  - Timestamped filenames (e.g. `rustysdr_2026-01-15_143000.wav`).
  - The recording tap is a separate consumer of the demodulated audio, like the UDP streamer. It reads from the same audio stream (or from the ring buffer, or from a pre-ring-buffer tap). The ARCH_PLAN.md §6 fan-out supports multiple consumers.
  - **Recording queue:** a separate ring buffer or queue for the recorder, with more capacity than the playback queue (CubicSDR uses 1000-item recording queue vs 100-item playback queue [audio-subsystem.md](https://github.com/cjcliffe/CubicSDR/blob/master/docs/design/audio-subsystem.md)). This prevents recording from being affected by playback underruns.

- **IQ recording (RAW / SigMF):** optional, future. Record the raw IQ stream from the device. `hound` is WAV-only; for RAW IQ we write raw f32 or i16 samples to a file, optionally with a SigMF metadata file. [ARCH_PLAN.md §12](./ARCH_PLAN.md#12-open-questions-resolve-before-implementing) mentions this as an open question.

### 7.4 Audio input for transmit or CAT rigs (future)

- cpal supports input streams (`InputStreamBuilder`). For a transmit-capable SDR, we'd open an input stream from the selected input device (microphone, line-in, or a virtual cable from a CAT rig / digital mode decoder), run it through any input processing (AGC, filtering, modulation), and feed it to the transmitter.
- For now, this is future. The architecture should leave room: the cpal stream setup code should be able to handle input streams (not just output), and the ring buffer pattern should work for input (producer = cpal callback, consumer = DSP/modulation chain).
- **CAT rig audio:** some digital mode setups use audio from a CAT rig (e.g. a microcontroller that generates tones). This would come in via an input device or a virtual cable. The same input-stream architecture covers it.

### 7.5 Stereo / channel handling

- Most SDR demodulators produce mono audio. cpal handles mono streams fine.
- **As built (2026-12-06):** the audio ring carries frames of two samples, left then right; a mono mode puts the same sample in both. The sound device prefers a two-channel configuration and a one-channel one is played with the channels mixed. The worker pushes only whole frames, so a full ring can never swap the channels. Wide FM can decode stereo (`engine/src/demod/stereo.rs`).
- If a demodulator produces stereo (e.g. stereo FM with SCA, or dual-channel IQ demodulation), cpal supports multi-channel streams. The ring buffer would be `HeapRb<f32>` with interleaved channels, or separate ring buffers per channel.
- **RtAudio limitation to note:** "a one-channel stream is not automatically expanded to stereo" — the application must handle this itself [hysenlabs thestk-rtaudio](https://hysenlabs.com/projects/thestk-rtaudio). cpal likely has the same behavior. If we want to output mono to a stereo device, we need to duplicate the mono channel to both stereo channels (or let cpal handle it if it does). Test and document.

---

## 8. Integration Points

### 8.1 How audio output receives data from the DSP pipeline

```
[DSP thread]
  demodulator → samples at R_demod (f32)
    → rubato SRC → samples at R_device (f32)   [if SRC active]
    → apply master gain + per-demodulator gains (mixer, if multi-demod)
    → push to ringbuf::HeapRb<f32> producer end   [drops if full, logs DEBUG]
        ↕  lock-free ring buffer, fixed size
[Audio callback (cpal-owned)]
  pop from consumer end into &mut [f32]
    → if empty: silence + xrun_count + WARN log
    → copy to output
```

**The DSP thread's push operation (pseudo-code):**

```rust
// Not final API — illustrative
fn push_audio_samples(&self, samples: &[f32]) {
    let mut dropped = 0usize;
    for &s in samples {
        if self.audio_ring.try_push(s).is_err() {
            dropped += 1;
        }
    }
    if dropped > 0 {
        tracing::debug!("audio ring full: dropped {dropped} samples");
    }
}
```

The `try_push` is non-blocking. If the ring is full, we drop and log. We never block the DSP thread.

**SRC integration:** the SRC is a separate stage in the DSP thread. The demodulator produces at `R_demod`; the SRC consumes at `R_demod` and produces at `R_device`; the producer pushes at `R_device`. The SRC's output buffer is pre-allocated (reused across calls) to avoid allocation in the DSP thread.

### 8.2 How audio reports levels to the GUI

**Option A — RMS/Peak accumulator in the DSP thread (recommended):**

In the DSP thread, after demodulation (and optionally after SRC), maintain a running RMS and peak accumulator over the audio samples. Publish the current RMS and peak to atomics or emit an event over the flume channel at a low rate (e.g. 10–30 Hz). The GUI reads the atomics or receives the events and displays an S-meter / level meter.

This is cheap (a few multiplies and an atomic write per sample, or an aggregate per buffer) and doesn't touch the audio callback.

**Option B — buffer fill only (minimal):**

The GUI shows only the ring buffer fill level (how full the ring is) and the xrun count. No audio level meter. Simpler, but less informative.

**Recommendation:** Option A for the level meter (RMS + peak, 10–30 Hz update), plus the buffer fill and xrun count as separate indicators. The level meter is a standard SDR GUI element (S-meter).

### 8.3 How audio handles underruns (xruns) and overruns

**Underrun (audio callback can't get enough samples):**

- **Symptom:** the ring buffer is empty (or nearly empty) when the callback fires.
- **Action in callback:** fill the output buffer with silence (0.0), increment `xrun_count`, log at WARN (first few) / INFO (persistent).
- **Root cause analysis (logged):**
  - If the ring buffer fill is consistently low → the DSP thread isn't producing fast enough. Possible causes: DSP thread starved (GUI/other thread hogging CPU), FFT too large for the hardware, SRC too expensive, demodulator too complex.
  - Mitigation: increase ring buffer size, reduce FFT size / demod complexity, reduce demod output rate, boost DSP thread priority, reduce GUI CPU usage.
- **Persistent xruns:** log at ERROR if they persist for more than N consecutive callbacks, suggest the user increase the buffer size or check CPU usage.

**Overrun (DSP producing faster than the audio callback consumes):**

- **Symptom:** the ring buffer is consistently full.
- **Action at producer:** drop excess samples, log at DEBUG.
- **Root cause:** DSP overproducing (e.g. SRC producing more samples than expected, demodulator producing at a higher rate than the device rate), or the buffer is too large for the device rate.
- **Mitigation:** reduce the demod output rate, check SRC ratio, reduce buffer size.

**cpal stream errors:**

- `StreamError` from cpal's `err_fn` → log at ERROR, emit `AudioErrorEvent` to GUI. Common errors: device disconnected, `RealtimeDenied` (on Linux, the stream still works at default priority — log it and suggest joining the `audio` group or configuring `rtprio`).
- On `StreamError`, the stream is likely dead. The engine should attempt to re-open the stream (with user confirmation, or automatically with a brief silence period). Document the reconnect behavior.

### 8.4 Audio subsystem state machine

The audio subsystem has a simple state machine:

```
Closed (initial) → Configuring (query device, pick rate, set up SRC) → Ready (stream built, not playing) → Playing (stream.play(), callback active) → Playing (normal operation)
    ↕                                          ↕
  (error) → Closed                        (error) → Closed
```

- **Closed:** no stream, no ring buffer. On init or after error.
- **Configuring:** querying the device, picking the rate, setting up SRC, building the cpal stream. Brief state; not user-visible except as a brief silence.
- **Ready:** stream built, not yet playing. The ring buffer is being pre-filled.
- **Playing:** stream.play() called, callback active. Normal operation.
- **Error:** a `StreamError` or setup failure. Transition back to Closed. Log at ERROR.

The GUI reflects this state: "Audio: Playing" / "Audio: Stopped" / "Audio: Error". The `AUDIO_STREAM_ACTIVE` atomic indicates Playing vs not.

### 8.5 Data flow diagram

```
┌─────────────────────────────────────────────────────────────────────────┐
│                         Main / GUI thread                                │
│  slint UI  ◄── flume events ──►  engine                                 │
│     │                                                                    │
│     │  commands (AudioDeviceSelect, Volume, BufferSize, Mute, etc.)    │
│     │  ──────────────────────────────────────────────────────────────►  │
│     │                                                                    │
│     ├── reads atomics: buffer_fill, xrun_count, stream_active           │
│     ├── displays: device name, sample rate, SRC status, volume,         │
│     │              latency preset, buffer size, S-meter level            │
│     └── logging verbosity toggle ──► reload::Layer (app)                │
└───────────────┬───────────────────────────────────────┬──────────────────┘
                │                                       │
   ┌───────────▼───────────┐               ┌───────────▼───────────┐
   │   DSP engine thread    │               │  Audio callback thread │
   │   (engine-owned)       │               │  (cpal-owned,          │
   │                        │               │   real-time)           │
   │  ┌──────────────────┐  │               │  ┌──────────────────┐  │
   │  │ Demodulator      │  │               │  │ pop from         │  │
   │  │ (AM/FM/SSB/CW)   │──► f32 @ R_demod │  │ ringbuf<f32>     │  │
   │  └────────┬─────────┘  │               │  │ consumer end     │  │
   │           │             │               │  └────────┬─────────┘  │
   │  ┌────────▼─────────┐  │               │           │            │
   │  │ rubato SRC       │──► f32 @ R_device│           ▼            │
   │  │ (DSP thread)     │  │               │  ┌──────────────────┐  │
   │  └────────┬─────────┘  │               │  │ fill &mut [f32] │  │
   │           │             │               │  │ silence on empty│  │
   │  ┌────────▼─────────┐  │               │  │ + xrun_count    │  │
   │  │ master gain +    │──► f32 @ R_device│  │ + WARN/INFO log │  │
   │  │ per-demod gains  │  │               │  └──────────────────┘  │
   │  │ (mixer, if       │  │               │                        │
   │  │  multi-demod)    │  │               │  ┌──────────────────┐  │
   │  └────────┬─────────┘  │               │  │ snapshot buffer  │  │
   │           │             │               │  │ fill → atomic    │  │
   │  ┌────────▼─────────┐  │               │  └──────────────────┘  │
   │  │ ringbuf::        │──┼───────────────┼──┤ (GUI / logging) │  │
   │  │ HeapRb<f32>      │  │  lock-free   │  └──────────────────┘  │
   │  │ (DSP→audio)      │  │  ring buffer│                        │
   │  └──────────────────┘  │               │  NEVER: alloc, DSP,   │
   │                         │               │  SRC, block, panic    │
   │  Recorder (optional) ◄──┼── IQ or audio│                       │
   │  UDP streamer (optional)│  │  → file/UDP│                       │
   └─────────────────────────┘               └────────────────────────┘

Device / host API layer (cpal, engine/):
  ┌────────────────────────────────────────────────────────────┐
  │ Windows:  WASAPI (default, shared) → exclusive mode option │
  │           ASIO (optional, low-latency, needs asio feat)   │
  │ Linux:    ALSA (default) → PipeWire (desktop, preferred)  │
  │           PulseAudio (legacy compat) → JACK (pro, opt)    │
  │ macOS:    CoreAudio (default)                             │
  │ Pi:       ALSA direct (snd_bcm2835 / snd_rpi_*)           │
  │           snd-aloop for virtual cables                     │
  │ All: cpal abstracts the above into one API                │
  └────────────────────────────────────────────────────────────┘
```

### 8.6 Initialization sequence (audio on/off ramp)

**Starting audio (when the user switches to a demod mode that produces audio, or enables audio explicitly):**

1. GUI sends `AudioDeviceSelect` (or uses the persisted device) and the engine picks it up.
2. Engine queries the device: supported rates, formats, buffer size range. [cpal docs.rs](https://docs.rs/cpal/latest/cpal/)
3. Engine picks the closest rate to 48 kHz. If 48 kHz is supported, no SRC. Otherwise, enable SRC with the appropriate ratio.
4. Engine builds the cpal `OutputStream` with the chosen config (f32, rate, buffer size, host API). [cpal docs.rs](https://docs.rs/cpal/latest/cpal/)
5. Engine creates the `ringbuf::HeapRb<f32>` with the configured size. Sets up the producer and consumer ends.
6. Engine starts pre-buffering: the DSP thread begins producing audio and filling the ring buffer. The engine waits until the ring buffer has ~150 ms of audio (or a timeout).
7. Engine calls `stream.play()`. The audio callback begins firing.
8. Engine emits `AudioStreamEvent` to the GUI with device name, rate, format, buffer size, SRC status, realtime achieved.
9. GUI updates the audio panel: "Playing", device name, rate, etc.

**Stopping audio (when the user switches to spectrum-only mode, or mutes, or changes device):**

1. GUI sends the appropriate command.
2. Engine calls `stream.stop()` (or drops the stream). The callback stops firing.
3. Engine clears the ring buffer (or drops it).
4. Engine emits an event or updates the atomic to indicate "Stopped".
5. If the user changed the device or buffer size, the engine re-opens the stream with the new config (back to step 2).

**Error recovery:**

1. cpal `err_fn` fires with a `StreamError`.
2. Engine logs at ERROR, emits `AudioErrorEvent` to GUI.
3. Engine transitions to Closed state.
4. Engine attempts to re-open the stream (optionally after a brief delay, optionally with user confirmation). If re-open succeeds, transition back to Playing. If it fails, stay Closed and inform the user.

### 8.7 Configuration persistence

Per `ARCH_PLAN.md` §9, the persistent config stores:

- `audio_device_id` — the selected device (by ID or name; ID is more stable).
- `audio_host` — the selected host API (WASAPI, ALSA, PipeWire, etc.), if the user changed it from the default.
- `audio_volume` — master volume (0.0–1.0).
- `audio_mute` — mute state.
- `audio_latency_preset` — Low/Normal/High, or the manual buffer size in frames.
- `audio_exclusive_mode` — Windows exclusive mode on/off.
- `audio_src_quality` — SRC quality setting (e.g. "high" = FFT resampler, "medium" = polyphase, "low" = linear), if we expose it.

Loaded at startup, applied after the audio device is queried. Changes persisted on change or at shutdown.

---

## 9. Decisions Summary

| # | Decision | Rationale | References |
|---|---|---|---|
| 1 | **cpal** for audio I/O | Pure Rust, cross-platform, exposes buffer/device/format control, f32 native, mature. Better than rodio (playback-only), RtAudio bindings (FFI), native APIs (three implementations). | [cpal github](https://github.com/RustAudio/cpal) [cpal docs.rs](https://docs.rs/cpal/latest/cpal/) |
| 2 | **f32 internal, i16 only at final output if needed** | Headroom for DSP; matches all studied SDR apps. cpal supports f32 natively. | [audio-subsystem.md](https://github.com/cjcliffe/CubicSDR/blob/master/docs/design/audio-subsystem.md) |
| 3 | **Target 48 kHz demod rate** | Standard for GQRX, SDRangel, most hardware. Clean multiple for DSP. SRC handles 48→44.1 and other mismatches. | [gqrx issues #615](https://github.com/gqrx-sdr/gqrx/issues/615) [sdrangel audio.md](https://github.com/f4exb/sdrangel/blob/master/sdrgui/audio.md) |
| 4 | **SRC in DSP thread, not audio callback** | Audio callback must only pop-and-copy. SRC is CPU work. rubato's FFT resampler for fixed ratio (default), Async::new_sinc for variable/drift. | [cpal github](https://github.com/RustAudio/cpal) [rubato docs.rs](https://docs.rs/rubato/latest/rubato/), [rubato crate docs](https://docs.rs/crate/rubato/latest) |
| 5 | **Prefer matching device rate (no SRC); always have SRC as fallback** | Lowest latency + highest quality when rates match; SRC covers the rest. Query device supported rates, pick closest to 48 kHz. | [audio-subsystem.md](https://github.com/cjcliffe/CubicSDR/blob/master/docs/design/audio-subsystem.md) |
| 6 | **ringbuf::HeapRb<f32> for DSP→audio, lock-free, non-blocking push, silence-on-empty pop** | Standard pattern from cpal+rubato community examples. Drops on full (never block DSP), silence + xrun_count on empty. | [cpal+rubato example](https://users.rust-lang.org/t/decode-a-audio-file-that-cpal-can-consume-properly/110792) |
| 7 | **Windows: WASAPI shared default, exclusive optional, ASIO optional low-latency** | WASAPI works out of the box; exclusive for low latency; ASIO for pro-audio hardware. ASIO needs cargo feature + SDK + LLVM/Clang. | [cpal github](https://github.com/RustAudio/cpal) [destenson/RustAudio--cpal](https://github.com/destenson/RustAudio--cpal) [audiolatencytest.org](https://audiolatencytest.org/guides/windows-asio-vs-wasapi-latency/) |
| 8 | **Linux: ALSA default, PipeWire preferred on desktop, PulseAudio legacy, JACK optional** | ALSA is the base; PipeWire gives desktop integration + low latency; PulseAudio still works; JACK for pro setups. | [cpal github](https://github.com/RustAudio/cpal) [cpal crate docs](https://docs.rs/crate/cpal/latest) |
| 9 | **Pi: ALSA direct, no sound server, larger buffer (4096+ frames), CPU is the bottleneck** | ALSA direct is lowest overhead; snd-aloop for virtual cables; larger buffer absorbs DSP stalls; CPU is the constraint, not audio. | [RadioReference forum](https://forums.radioreference.com/threads/need-12-vacs-for-cubicsdr-on-pi4-ie-creating-more-than-one-also-snd-aloop-audio-help.428662/) |
| 10 | **Multi-demodulator: CubicSDR controller/bound pattern adapted — one cpal stream (controller), per-demod ring buffers + mixer in DSP thread** | Battle-tested pattern for multiple demodulators sharing one device. Start with single-demod v1; multi-demod later. | [audio-subsystem.md](https://github.com/cjcliffe/CubicSDR/blob/master/docs/design/audio-subsystem.md) |
| 11 | **Virtual audio cables: no special code — cpal enumerates them as regular devices. Document VAC/VB-Audio (Windows), snd-aloop/PulseAudio null sinks/PipeWire virtual (Linux), snd-aloop (Pi)** | They appear as normal devices to cpal. | [rtl-sdr.com tag cubicsdr](https://www.rtl-sdr.com/tag/cubicsdr/) [sdrangel audio.md](https://github.com/f4exb/sdrangel/blob/master/sdrgui/audio.md) |
| 12 | **UDP/RTP network streaming: future, design the hook as another consumer of the demodulated audio (like the recorder)** | SDRangel's UDP/RTP is the gold standard; GQRX's UDP is simpler. Start with L16/48 kHz/mono for compatibility. | [sdrangel audio.md](https://github.com/f4exb/sdrangel/blob/master/sdrgui/audio.md) [gqrx streaming audio over UDP](https://www.gqrx.dk/doc/streaming-audio-over-udp) |
| 13 | **Recording: hound for WAV, separate recording queue (larger than playback), timestamped filenames, auto-split by time** | CubicSDR's recording queue pattern (1000 items vs 100 for playback) prevents recording xruns from affecting playback. | [hound docs.rs](https://docs.rs/hound/latest/hound/) [audio-subsystem.md](https://github.com/cjcliffe/CubicSDR/blob/master/docs/design/audio-subsystem.md) |
| 14 | **User-facing options: device selection, volume, latency presets + manual buffer size, sample rate display, SRC status, mute/solo (multi-demod), host selection, exclusive mode (Windows)** | Cover the standard SDR audio settings. Latency presets map to buffer sizes tuned per platform. | [ARCH_PLAN.md §8](./ARCH_PLAN.md#8-audio-output-subsystem-cpal--ringbuf--rubato-gated) |
| 15 | **Audio levels to GUI: RMS/Peak accumulator in DSP thread, 10–30 Hz update, plus buffer fill and xrun count as separate indicators** | S-meter is standard; buffer fill and xrun count are the health indicators. | [ARCH_PLAN.md §7.1](./ARCH_PLAN.md#71-data-from-engine-to-gui) |
| 16 | **Audio gated behind Cargo feature + demod-mode gate** | Headless/Pi builds without audio hardware don't pull in cpal + ALSA dev deps. Spectrum-only mode doesn't open an audio stream. | [ARCH_PLAN.md §8.1](./ARCH_PLAN.md#81-gating) |

---

## 10. Implementation Notes & Next Steps

### Crate dependencies to add (engine/Cargo.toml, gated behind `audio_output` feature)

```toml
[features]
default = ["audio_output"]
audio_output = [
    "cpal",
    "rubato",
    "ringbuf",
    "hound",  # WAV recording
]

[dependencies]
cpal = { version = "0.18", default-features = false, features = ["std"] }  # audio_output feature adds ["asio"] on Windows if desired
rubato = "0.11"  # SRC, real-time-safe chunk processing
ringbuf = "0.6"  # lock-free ring buffer
hound = "3.5"    # WAV recording (optional, can be its own feature)
```

- `cpal` with `default-features = false` and `features = ["std"]` to avoid pulling in unnecessary features. Add `"asio"` on Windows if we want ASIO support (requires ASIO SDK + LLVM/Clang). Add `"cpal/pipewire"` on Linux if we want PipeWire support (requires `libpipewire-0.3-dev`).
- `rubato` 0.11+ for `process_into_buffer` into pre-allocated buffers (real-time-safe).
- `ringbuf` for the lock-free ring buffer.

### cpal feature flags to consider

| Feature | When to enable | Cost |
|---|---|---|
| `cpal/default` (WASAPI on Windows, ALSA on Linux, CoreAudio on macOS) | Always (when audio_output is on) | None extra |
| `cpal/asio` | Windows, if we want ASIO support | Needs ASIO SDK + LLVM/Clang + `CPAL_ASIO_DIR`; build complexity |
| `cpal/pipewire` | Linux desktop, if PipeWire is the target | Needs `libpipewire-0.3-dev`; PipeWire 0.3.53+ |
| `cpal/pulseaudio` | Linux, for PulseAudio compatibility | Needs `libpulse-dev` |
| `cpal/jack` | Linux/macOS/Windows, for JACK support | Needs `libjack-jackd2-dev` |
| `cpal/realtime` | Windows/Android, for real-time priority | None extra on those platforms |
| `cpal/realtime-dbus` | Linux, for rtkit via D-Bus | Needs D-Bus; `CAP_SYS_NICE`/root/rtprio for full effect |

**Recommendation:** start with `default` only. Add `pipewire` on Linux if we want PipeWire support from the start (recommended for desktop Linux). Add `asio` on Windows if we want ASIO support from the start (optional, document the setup). Add `realtime-dbus` on Linux if we want real-time priority boosting (optional, document the setup).

### Code structure (engine/audio/)

```
engine/
├── audio/
│   ├── mod.rs          # AudioSubsystem struct, public API (init, start, stop, set_device, set_volume, etc.)
│   ├── stream.rs       # cpal stream setup, config, host selection, error callback
│   ├── ring.rs         # ring buffer wrapper (HeapRb<f32>), producer/consumer ends, pre-buffering
│   ├── src.rs          # rubato SRC setup, fixed-ratio + async resampler, rate selection logic
│   ├── level.rs        # RMS/Peak accumulator for S-meter
│   ├── recording.rs    # WAV recording via hound (optional)
│   └── config.rs       # AudioConfig struct (device, host, volume, buffer size, latency preset, etc.)
├── mod.rs              # engine module root
└── ...
```

### Testing strategy

- **Unit tests:** test the SRC setup logic (rate selection, ratio calculation), the level accumulator (RMS/peak math), the ring buffer wrapper (push/pop/drop behavior). Pure functions, no hardware needed.
- **Integration tests:** with `audio_output` feature enabled, test the stream setup on the host machine (if a device is available). Use `cpal`'s test-friendly APIs or mock the device layer.
- **Hardware tests:** behind a feature flag, test on a real device (desktop Linux, Windows, Pi). Not required for CI, but useful for validation.
- **Xrun simulation:** in a test, feed the ring buffer slower than the callback consumes, verify silence + xrun_count. Feed faster, verify drop + DEBUG log.

### Open questions for implementation

1. **Exact buffer size per latency preset per platform.** Start with the defaults in §3.2; tune based on actual xrun experience on each platform.
2. **SRC quality slider.** Do we expose SRC quality (high/medium/low) to the user, or keep it fixed at "high" and only change it internally for extreme hardware? Start with fixed "high" (FFT resampler); add a slider if users on Pi report CPU issues.
3. **ASIO setup UX.** How do we make ASIO easy to set up for users? Document the ASIO SDK download + `CPAL_ASIO_DIR` + LLVM/Clang requirement clearly. Consider a pre-built ASIO-enabled Windows binary for users who want it.
4. **PipeWire detection.** Do we auto-detect PipeWire and prefer it on Linux desktop, or let the user select the host? Auto-detect is nicer; let the user override.
5. **Exclusive mode on Windows.** Default off; checkbox in audio settings. Test that it actually reduces latency and doesn't cause problems with other apps.
6. **Recording format.** WAV (16-bit PCM) via hound. mono or stereo? Start with mono (most SDR audio is mono). Add stereo if a demodulator produces stereo.
7. **UDP streaming format.** Start with L16/48 kHz/mono (GQRX-compatible). Add Opus and RTP/SDP later if there's demand.

---

## 11. Relationship to Other Plan Documents

| Document | Relationship |
|---|---|
| `ARCH_PLAN.md` (§8) | This document expands §8 from a brief outline into a full audio subsystem specification. All decisions here are consistent with or expand §8. The crate choices (cpal, rubato, ringbuf, hound), gating (Cargo feature + demod-mode gate), threading model (DSP thread, cpal callback, GUI thread), ring buffer (HeapRb<f32>), SRC placement (DSP thread), and xrun handling are all aligned. |
| `LOGGING_PLAN.md` | Audio events follow the logging schema: stream setup (INFO), xrun count (WARN/INFO), buffer fill snapshot (DEBUG/TRACE), sample-rate mismatch warning (WARN), SRC ratio changes (INFO/TRACE), stream errors (ERROR). Audio target = `"sdr::audio"`, domain fields include `audio_device_name`, `audio_sample_rate_hz`, `audio_format`, `audio_buffer_size_frames`, `audio_src_active`, `audio_src_ratio`, `audio_realtime_achieved`, `audio_xrun_count`, `audio_buffer_fill`. |
| `GUI_PLAN.md` | The GUI framework (slint) determines how the audio control panel is built (device dropdown, volume slider, latency presets, sample rate display, S-meter). The GUI reads atomics (buffer_fill, xrun_count, stream_active) and receives audio events over the flume channel. |
| `CLAUDE.md` | Coding conventions apply to audio code: `cargo fmt`, `cargo clippy --all-targets -- -D warnings`, `cargo test`; the "no allocation in audio callback" rule should be enforceable in review; "no `?large_struct` in trace/debug on hot paths" applies to the DSP thread's SRC stage; "log aggregates not raw buffers" applies to audio (we log xrun counts and buffer fill, never raw audio samples). |

---

## 12. Sources

- cpal — Cross-Platform Audio Library — https://github.com/RustAudio/cpal
- cpal — Docs.rs — https://docs.rs/cpal/latest/cpal/
- cpal 0.18.2 — Docs.rs (feature flags, platform table) — https://docs.rs/crate/cpal/latest
- CPAL - Cross-Platform Audio Library - GitHub (ASIO build info) — https://github.com/destenson/RustAudio--cpal
- CPAL - Cross-Platform Audio Library (DeepWiki) — https://deepwiki.com/RustAudio/cpal
- cpal — Rust (audioware docs) — https://cyb3rpsych0s1s.github.io/audioware/docs/doc/cpal/index.html
- cpal — Rust (singularity-rs mirror) — https://singularity-rs.github.io/singularity-rs/cpal/
- cpal Rust Crate Guide (generalistprogrammer) — https://generalistprogrammer.com/tutorials/cpal-rust-crate-guide
- Rodio: Rust Audio Playback and Recording Crate Library — https://docs.rs/rodio/latest/rodio/
- rodio package (openapps.pro) — https://openapps.pro/packages/rodio
- The cpal and rodio libraries (audio playback) — https://users.rust-lang.org/t/the-cpal-and-rodio-libraries-audio-playback/2973
- PortAudio FAQ — https://portaudio.com/faq.html
- RtAudio Home Page — https://caml.music.mcgill.ca/~gary/rtaudio/
- RtAudio Class Reference — https://caml.music.mcgill.ca/~gary/rtaudio/classRtAudio.html
- The Synthesis ToolKit in C++ (STK) / RtAudio — https://ccrma.stanford.edu/software/stk/classRtAudio.html
- WASAPI vs ASIO: Understanding Windows Audio Output Modes (Undisclosed Sounds) — https://undisclosedsounds.com/asio-vs-wasapi-vs-coreaudio/
- Windows Audio Latency: WASAPI Shared vs Exclusive vs ASIO / ASIO4ALL (audiolatencytest.org) — https://audiolatencytest.org/guides/windows-asio-vs-wasapi-latency/
- NAudio WasapiOut Docs — https://github.com/naudio/NAudio/blob/main/Docs/WasapiOut.md
- SDR# PortAudio wrapper (PortAudio.cs) — https://github.com/cgommel/sdrsharp/blob/master/Radio/PortAudio/PortAudio.cs
- No sound on RTL-SDR (SDR# ASIO issue, Reddit r/RTLSDR) — https://www.reddit.com/r/RTLSDR/comments/s78izs/no_sound_on_rtlsdr/?rdt=53735
- Tetra Decoding on Windows: Complete Workflow (SDR# 32/64-bit plugin mismatch, YouTube) — https://www.youtube.com/watch?v=E15w8qeDcvI
- SDR++ official site — https://www.sdrpp.org/
- GQRX design — https://www.gqrx.dk/doc/gqrx-design
- GQRX issue #615 (no audio sample rate selection) — https://github.com/gqrx-sdr/gqrx/issues/615
- GQRX issue #868 (higher sample rate for external apps) — https://github.com/gqrx-sdr/gqrx/issues/868
- GQRX streaming audio over UDP — https://www.gqrx.dk/doc/streaming-audio-over-udp
- GQRX GitHub — https://github.com/gqrx-sdr/gqrx
- sdrangel audio.md — https://github.com/f4exb/sdrangel/blob/master/sdrgui/audio.md
- sdrangel Audio management wiki — https://github.com/f4exb/sdrangel/wiki/Audio-management
- sdrangel Kali Linux tools — https://www.kali.org/tools/sdrangel/
- sdrangel review (Hysenlabs) — https://hysenlabs.com/projects/f4exb-sdrangel
- sdrangel Readme (audio devices with Qt, PulseAudio note) — https://repo.radio/VE7UWU/sdrangel/src/commit/a1fbc790bf6aecf4fc71e95524b2a606adf355c9/Readme.md
- CubicSDR audio-subsystem.md — https://github.com/cjcliffe/CubicSDR/blob/master/docs/design/audio-subsystem.md
- CubicSDR releases — https://github.com/cjcliffe/CubicSDR/releases
- CubicSDR Documentation (Read the Docs) — https://cubicsdr.readthedocs.io/en/stable/index.html
- CubicSDR Main Window (Read the Docs latest) — https://cubicsdr.readthedocs.io/en/latest/
- CubicSDR Supported Hardware (RTL-SDR blog tag) — https://www.rtl-sdr.com/tag/cubicsdr/
- CubicSDR issue #766 (audio output device on RPi, PulseAudio setup) — https://github.com/cjcliffe/CubicSDR/issues/766
- CubicSDR issue #1084177 (Debian bug: PipeWire + RTAudio 6.0 device enumeration) — https://bugs.debian.org/cgi-bin/bugreport.cgi?bug=1084177&pow_referer=https%3A%2F%2Fbugs.debian.org%2F
- CubicSDR issue #568 (no audio/sound) — https://github.com/cjcliffe/CubicSDR/issues/568
- CubicSDR issue #436 (no audio from SDR++, RtAudio) — https://github.com/AlexandreRouma/SDRPlusPlus/issues/436
- SDR++ issue #105 (no audio output, core dump, RtAudio) — https://github.com/AlexandreRouma/SDRPlusPlus/issues/105
- SDR-Radio.com Audio options (WASAPI, buffer thresholds, VAC) — https://www.sdr-radio.com/audio1
- Need 12 VACs for CubicSDR on Pi4 (RadioReference forum, snd-aloop) — https://forums.radioreference.com/threads/need-12-vacs-for-cubicsdr-on-pi4-ie-creating-more-than-one-also-snd-aloop-audio-help.428662/
- Hacker gadgets SDR no sound (uConsole, SDR++ PulseAudio sink) — https://forum.clockworkpi.com/t/hacker-gadgets-sdr-no-sound/23107
- cpal+rubato+symphonia streaming example (Rust users forum) — https://users.rust-lang.org/t/decode-a-audio-file-that-cpal-can-consume-properly/110792
- hound — Docs.rs — https://docs.rs/hound/latest/hound/
- hound GitHub — https://github.com/ruuda/hound
- rubato — Docs.rs — https://docs.rs/rubato/latest/rubato/
- rubato GitHub — https://github.com/HEnquist/rubato
- rubato crate docs (version table, features) — https://docs.rs/crate/rubato/latest
- rubato-resample skill (streaming pipeline, per-call input_frames_next) — https://skills.rest/skill/rubato-resample
- Rust cpal + dasp + channel = realtime audio processing (gist, cpal + hound + sinc resample) — https://gist.github.com/ayyybe/d696ead1b82d4de7ea5a8fe8e38fe93f
- Resample CPAL to 16 kHz (Stack Overflow) — https://stackoverflow.com/questions/78907669/resample-cpal-to-16-khz
- SDRangel: No Sound in Ubuntu 24.04 — https://sdrangel.org/forum/viewtopic.php?t=226
- SDRangel review (HYSENLABS) — https://hysenlabs.com/projects/f4exb-sdrangel
- SDRangel Quick start (Wiki) — https://github.com/f4exb/sdrangel/wiki/Quick-start
- SDRangel audio management (Wiki) — https://github.com/f4exb/sdrangel/wiki/Audio-management
- SDRangel forum: virtual audio / TCI — https://sdrangel.org/forum/viewtopic.php?t=138
- sdrangel Readme.md (audio devices with Qt, PulseAudio note, repo.radio mirror) — https://repo.radio/VE7UWU/sdrangel/src/commit/a1fbc790bf6aecf4fc71e95524b2a606adf355c9/Readme.md
- SDRangel Wiki Home — https://github.com/f4exb/sdrangel/wiki
- Rigflow: A Networked HF SDR Transceiver App in Rust with Real-Time DSP over UDP (RTL-SDR blog) — https://www.rtl-sdr.com/rigflow-a-networked-hf-sdr-transceiver-app-in-rust-with-real-time-dsp-over-udp/
- SDRoxide — Universal SDR transceiver, forged in Rust — https://sdroxide.com/
- SDRoxide GitHub — https://github.com/dividebysandwich/sdroxide
- SDRoxide review (DXZone) — https://www.dxzone.com/dx36989/sdroxide-universal-sdr-transceiver-client.html
- SDR# increase audio output latency? (Reddit r/RTLSDR) — https://www.reddit.com/r/RTLSDR/comments/188abhk/sdr_increase_audio_output_latency/?rdt=43174
- SDR# PortAudio.cs (github cgommel mirror) — https://github.com/cgommel/sdrsharp/blob/master/Radio/PortAudio/PortAudio.cs
- Virtual Audio connection between CubicSDR and Fldigi (Groups.io, Pi4 VAC) — https://groups.io/g/RaspberryPi-4-HamRadio/topic/virtual_audio_connection/72963495
- Getting Started with RTL-SDR and SDR-Sharp and CubicSDR (Adafruit learn guide) — https://learn.adafruit.com/getting-started-with-rtl-sdr-and-sdr-sharp/cubicsdr-fm-radio
- No audio with sdrangel v7 Alpha3 (RadioReference forums) — https://forums.radioreference.com/threads/no-audio-with-sdrangel-v7-alpha3.442498/
- No audio in SDRAngel (Reddit r/sdr) — https://www.reddit.com/r/sdr/comments/1cb7afu/no_audio_in_sdrangel/?rdt=38402
- SDRangel is not outputting any sound (Reddit r/RTLSDR) — https://www.reddit.com/r/RTLSDR/comments/o6nzf3/sdrangel_is_not_outputting_any_sound_the_speaker/?rdt=43841
- SDRangel troubles with audio input and file input (Groups.io) — https://groups.io/g/sdrangel/topic/sdrangel_troubles_with_audio/75168717
- sdrangel/audio.md at 40deb5dc7288d4489628816202402b637094ea3c (repo.radio mirror) — https://repo.radio/user/login?redirect_to=%2FVE7UWU%2Fsdrangel%2Fsrc%2Fcommit%2F40deb5dc7288d4489628816202402b637094ea3c%2Fsdrgui%2Faudio.md
- sdrangel Readme.md at a1fbc790bf6aecf4fc71e95524b2a606adf355c9 (repo.radio mirror) — https://repo.radio/user/login?redirect_to=%2FVE7UWU%2Fsdrangel%2Fsrc%2Fcommit%2Fa1fbc790bf6aecf4fc71e95524b2a606adf355c9%2FReadme.md
- sdrangel issue: No Sound in Ubuntu 24.04 (sdrangel.org forum) — https://sdrangel.org/forum/viewtopic.php?t=226
- sdrangel Quick start (Wiki) — https://github.com/f4exb/sdrangel/wiki/Quick-start
- sdrangel audio management (Wiki) — https://github.com/f4exb/sdrangel/wiki/Audio-management
- sdrangel home (Wiki) — https://github.com/f4exb/sdrangel/wiki
- sdrangel forum: virtual audio / TCI — https://sdrangel.org/forum/viewtopic.php?t=138
- hysenlabs thestk-rtaudio (RtAudio one-channel note) — https://hysenlabs.com/projects/thestk-rtaudio
- rubato: Async & Sync Audio Resampling Library in Rust (openapps.pro) — https://openapps.pro/packages/rubato
- Rubato Audio Resampling Library (DocSearch MCP) — https://docsearch.algolia.com/mcp/docs/repo/henquist/rubato
- Modify pitch and volume while a sound file is playing (Reddit r/rust, rubato realtime-safe) — https://www.reddit.com/r/rust/comments/t7y5tk/modify_pitch_and_volume_while_a_sound_file_is/?rdt=43172
- Rubato audio resampler 0.11 is realtime safe (Reddit r/rust) — https://www.reddit.com/r/rust/comments/taj2dk/rubato_audio_resampler_011_is_realtime_safe/?rdt=35301
- Resampler in rubato — Docs.rs (Resampler trait, process_into_buffer) — https://docs.rs/rubato/latest/rubato/trait.Resampler.html
- SDRangel audio.md (QSL mirror) — https://www.qsl.net/k/kb1uif/downloads/Software_for_Radios/Software_Programs_for_SDR_Radios_with_Docs_&_Links/1_SDR%20Programs/Sdrangel-master/SDRAngel/sdrgui/audio.md
