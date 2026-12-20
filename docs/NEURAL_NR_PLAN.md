# Neural noise reduction (DPDFNet) — plan

Status: **phase 0 (the spike) is done; nothing is built in the repo yet.** Written 2026-12-20 from
research by subagents. Items marked *unverified* below were checked in the spike where §7 says so.

The goal: a second noise-reduction method, DPDFNet, chosen from a dropdown next to the existing
spectral reducer, so that a machine too slow for it keeps using the built-in one.

## 1. What DPDFNet is, for this project

- DeepFilterNet2 with dual-path RNN blocks (arXiv 2512.16420), by Ceva. Code and, per the model
  card, weights are **Apache-2.0**, which a GPL-3.0-only project may include.
- Works at 16 kHz (also 8 kHz and 48 kHz variants), 20 ms window, 10 ms hop, causal. About 2.5 M
  parameters; `dpdfnet2` is 9.7 MB as ONNX and about 1.35 GMACs (per second of audio, unit
  unverified). The cheaper `baseline` is 8.3 MB and 0.36 GMACs.
- Published quality is the authors' own, on speech in household noise. **Nobody has published
  results on NFM hiss, AM or SSB.** Whether it beats the spectral reducer on radio audio is only
  known by trying it.
- No CPU timing exists anywhere: its authors only give figures for their own NPU.

## 2. Decisions this plan makes

| # | Decision | Why |
|---|---|---|
| D1 | Run the ONNX model with **`tract`** (pure Rust); fall back to `ort` only if tract cannot run the graph or is too slow. | No native library to ship, build offline, or fit to a 2010 CPU without AVX. `ort` is still a release candidate and its prebuilt library may assume AVX (*unverified*). tract is what DeepFilterNet's own Rust runtime uses (real-time factor 0.19 on an i5-8250U, from its paper). |
| D2 | Port only the **causal streaming** path of DPDFNet: Vorbis window `sin(π/2·sin²(π(n+½)/N))`, n_fft 320, hop 160, no centring, inverse FFT then the same window, overlap-add with no extra gain. | The offline path pads and centres; the streaming one does not. |
| D3 | Read the model's **metadata** (`state_size`, `erb_norm_init`, `spec_norm_init`, sample rate, FFT size) at load, never hard-code it. | The initial state values are model-specific. |
| D4 | **The app downloads the model itself, when it is needed and the user agrees** (changed 2026-12-20; phase 3b). Choosing Neural with the file missing asks "Download the model (9.7 MB, from huggingface.co)?"; nothing is fetched without a yes. The file goes in `<config dir>/models/`; placing it there by hand still works, and a message names the file and URL if the download is declined or fails. | The user wants it automatic. Asking first keeps the app from making network requests unannounced; the cost is an HTTP and TLS dependency (R7), kept in the binary and behind its own feature `model_download`. |
| D5 | The method is a **per-mode setting next to the amount**: `NoiseReduction { on, method, db }`. The slider means "up to N dB" for both methods (for DPDFNet, as its `attn_limit_db`: the output is the enhanced audio blended with the original so noise is never turned down by more than N dB). | One slider, same meaning, whichever method. |
| D6 | The neural code lives behind a **Cargo feature `neural_nr`**, on by default. Without it the dropdown shows only the built-in method. | Lets a slim build drop tract. |
| D7 | Start with **one model, `dpdfnet2` at 16 kHz**. Variants (baseline, 8 kHz, 48 kHz) are a table of file names to add later. | Smallest first step; the table makes more cheap. |
| D8 | Latency is reported as measured, to within one hop (10 ms). | The squelch and SSB gain only need that much; see risk R4. |

## 3. Design

### 3.1 Where it plugs in

`NoiseReducer` already implements `Denoiser`. A new `NeuralDenoiser` implements it too, and
`demod/reduction.rs` (the one place that names a method) picks between them from a `NoiseMethod`
enum. Nothing in `chain.rs` or `ssb.rs` changes except that building a reducer can now fail.

### 3.2 `NeuralDenoiser` (new, `engine/src/dsp/neural/`)

```
audio at the channel's rate (32 / 51.2 / 64 kHz)        ← Denoiser::process, any block size
  → resample to 16 kHz                                  (our Resampler; ratio e.g. 16:5 for 51.2 kHz)
  → frame: 320 samples, hop 160, Vorbis window, rfft    (rustfft/realfft, planned once)
  → model: spec [1,1,161,2] + state → spec_e + state'   (tract; state carried between frames)
  → irfft, window, overlap-add
  → blend with the original by the "up to N dB" limit
  → resample back to the channel's rate
  → output queue, so exactly as many samples come out as went in
```

- A small `FrameModel` trait (`fn run(&mut self, spec: &[f32], out: &mut [f32])`) sits between
  the signal path and tract. The STFT, overlap-add, resampling and blending are tested with a
  fake model (identity, mute) and need no model file; only one ignored test needs the real file.
- Everything is allocated when built. tract's per-frame allocations, if any, are measured in the
  spike and, if present, documented as a real constraint (CLAUDE.md §7.4).
- Bad samples are zeroed first, as the spectral reducer does.
- Model load and graph optimisation happen when the chain is built (the worker's `reconfigure`,
  like switching noise reduction on today: a short gap), never on the audio path.

### 3.3 Settings and the dropdown (the CLAUDE.md §6.6 path)

- `messages`: `NoiseMethod { Spectral (default), Neural }`; `NoiseReduction::new(on, method, db)`.
- `settings`: `SavedNoiseReduction` gains `method` with `#[serde(default)]`, so existing
  `nr_*` entries without it still load (`lenient` is per field, so a *required* new field would
  silently drop the whole old value — the trap to avoid). Written as `"spectral"` / `"neural"`.
- `engine`: `Command::SetNoiseReduction` already carries the whole value. `DemodWorker`
  reconfigures when `on` **or `method`** changes (today only `on`); the amount alone changes
  without a gap, as now. `Demodulator::set_noise_reduction` and `Reduction::new` return
  `Result`; a failure (model missing, unreadable, wrong shape) is a `DemodError` that reaches the
  window as `Event::Error`, and the controller keeps the previous setting (`apply_noise_reduction`
  already returns false and reports).
- `ui`: a `ComboBox` "Method" under the Noise reduction box (hidden in wide FM, like the box),
  with `method-index` and `choose-noise-method`, following the AM detector's pattern and its
  `awaiting` guard. The window test gets one more control name.
- Wide FM still has no noise reduction.

### 3.4 Where the model lives and how it is credited

- `<config dir>/models/dpdfnet2.onnx` (the folder pattern `channel_lists/` already uses; follows
  `--config-dir`). The error message names the file and
  `https://huggingface.co/Ceva-IP/DPDFNet/resolve/main/onnx/dpdfnet2.onnx`.
- Not bundled: 10 MB per model, and a binary that carries weights must carry their notice. Fetched on request by phase 3b.
- Add the Apache-2.0 notice for DPDFNet to the docs (`docs/THIRD_PARTY.md`, or `README.md`).

## 4. Phases

Every phase ends the same way: the five gates of CLAUDE.md §2 pass, the docs it touches are
updated (§11.3), and it is **one commit**, so any phase can be reverted alone. A phase is not
started until the one before it is committed. Phases 1 to 3b build the feature; 4 and 5 are
decided by measurements only the user can take.

| Phase | What it delivers | Depends on |
|---|---|---|
| 0 | The spike | — |
| 1 | The method setting and dropdown, with the built-in method only | — |
| 2 | The neural reducer's signal path, tested with a fake model | 1 |
| 3 | The real model in `tract`, behind the feature | 2 |
| 3b | Automatic download of the model, with a yes from the user | 3 |
| 4 | Proof on real audio, and the measurements on slow machines | 3 |
| 5 | The safety net: a guard, then optionally its own thread | 4 |
| 6 | Notices, tooltips and the final docs | 3 |

### Phase 0 — spike. Done (§7).

### Phase 1 — method setting and dropdown (built-in method only). Done.

The whole control path (CLAUDE.md §6.6) with nothing neural in it, so that every later phase is
only a new `Denoiser`.

1. `messages`: `NoiseMethod { Spectral, Neural }` (`Spectral` the default);
   `NoiseReduction::new(on, method, db)` and a `method()` getter.
2. `settings`: `SavedNoiseReduction.method` with `#[serde(default)]`; the writer in `store.rs`;
   `src/saver.rs` and `src/gui.rs` carry it. A test loads an old `nr_*` entry without `method`.
3. `engine`: `Reduction::new` and `Demodulator::set_noise_reduction` return `Result`; a new
   `DemodError` variant for a reducer that cannot be built; `DemodWorker` reconfigures when `on`
   **or `method`** changes; the controller keeps the old setting and reports on failure (the
   existing `apply_noise_reduction` path). `Neural` returns "model not found" for now, which
   exercises the whole error path.
4. `ui`: the Method `ComboBox`, `method-index` and `choose-noise-method`, hidden in wide FM; one
   more name in the window test's list; a view-model test.
5. Update every test that calls `NoiseReduction::new`.

*Done when:* the dropdown changes the method per mode and survives a restart; choosing Neural
shows the banner and leaves the old method running; old config files load; the gates pass.

### Phase 2 — the neural reducer's signal path (no model, no new dependency). Done.

Everything around the model, tested without it.

1. `engine/src/dsp/neural/`: a `FrameModel` trait (one 161-bin spectrum and the state in, the
   enhanced spectrum out) and `NeuralDenoiser<M: FrameModel>`.
2. The streaming STFT of D2: Vorbis window, 320 / 160, planned once; the inverse and
   overlap-add; every buffer allocated when built.
3. The resampling wrapper (channel rate to 16 kHz and back, from `dsp/resample.rs`) and an
   output queue so exactly as many samples come out as went in; `latency()` is the sum.
4. The attenuation-limit blend that gives the "up to N dB" slider its meaning.
5. Tests with fake models: an identity model gives back the input, delayed (perfect
   reconstruction); a muting model gives silence; block-size independence; bad samples; and the
   `Denoiser` contract test (`dsp/denoiser/tests.rs`) gets one more line.

*Done when:* the contract test passes for the neural wrapper with the identity model at the
channel rates 32, 51.2 and 64 kHz, and nothing allocates after construction.

### Phase 3 — the real model, in `tract`. Done.

Built as planned, with these differences: `tract-onnx` 0.23.12 (MSRV 1.91, `cargo deny` passes); the
models folder reaches the demodulator as a small `Copy` `ModelFolder` in `ListenSettings` and
`DemodSettings` (the binary leaks the folder name once); the model's own delay is 640 samples
(40 ms), measured against the Python reference, so the neural path is about 60 ms plus the
resamplers behind the spectral one's 20 ms; the real-model tests run only when
`RUSTYSDR_TEST_MODELS` names a folder with `dpdfnet2.onnx` (the reference numbers are in
`engine/tests/data/dpdfnet2_reference.txt`). The folder is not created yet: phase 3b does that.

1. Add `tract-onnx` as an optional dependency of `engine` behind the feature `neural_nr`
   (default on; passed through from the root `Cargo.toml`); check its `rust-version` against
   1.95 and run `cargo deny check` (R6). Without the feature, `Neural` reports that the build
   lacks it.
2. `TractModel: FrameModel`: load `<config dir>/models/dpdfnet2.onnx`, read the metadata (D3),
   build the initial state, run frame by frame, carry the state. Wrong shapes, a missing key, a
   missing file all become `DemodError`s whose messages name the file and the download URL.
3. Pass the models folder from the binary to the engine (`src/gui.rs`), the way the channel-list
   folder is passed; create it on first use.
4. One real-model test, ignored unless the file is present, that checks the output against the
   spike's onnxruntime numbers (the 1e-7 match) on a short fixed clip.
5. CI: a test-matrix row for the feature, and one without it.

*Done when:* picking Neural in the dropdown with the file in place gives audio through the
real chain; without the file, a clear message; the gates pass with and without the feature.

### Phase 3b — automatic download of the model. Done.

As built: the question and progress bar sit inline under the Method list (not a pop-up), a yes
starts `src/models.rs` on its own thread, and when the file has arrived the choice that asked for
it is made again. The engine says `Event::ModelNeeded` when the file is simply missing (other
refusals are still banners); progress comes back as `Event::ModelDownload`. TLS is `rustls` with
the `ring` provider and the system certificate store (`aws-lc-rs` and `webpki-roots` were refused:
a C toolchain, and a licence outside `deny.toml`). A saved Neural choice whose file has gone
still falls back to Spectral quietly at start-up; the offer comes when it is picked again. The
real download was run once (`cargo test -p RustySDR -- --ignored real_download`) and matched the
checksum; it is untested on Windows and macOS.

1. **When:** the user picks Neural and `<config dir>/models/dpdfnet2.onnx` is missing, or is
   there but fails its checksum. The refusal from phase 1 becomes a question in the window:
   "Neural noise reduction needs a 9.7 MB model file from huggingface.co. Download it now?"
   with Download and Cancel. A saved Neural choice at start-up whose file is gone still falls
   back to Spectral, with the same offer; nothing is fetched without a yes.
2. **How:** a `model_download` module in the binary (`src/models.rs`, beside `saver.rs`, so
   `engine` and `ui` stay free of network code and file access). It runs on its own thread,
   never the window's, the demodulation's or the capture's. The window sends a new command
   (`Command::DownloadModel`), and gets events back: progress in bytes, then done or failed
   with a reason. The window shows a progress bar and a Cancel button.
3. **What it checks:** the URL is fixed in the code (not read from the config or the network);
   HTTPS only; the size is capped just above the expected 10,178,747 bytes; the SHA-256
   (`4f0ee289…4dc94c`) must match before the file is used. The bytes go to a `.part` file in the
   same folder and are renamed into place only when the checksum passes, so a half file is
   never loaded. A mismatch deletes the part file and reports "the downloaded file was not the
   expected model".
4. **Dependency:** a small blocking HTTPS client (candidate: `ureq` with rustls) and `sha2`, in
   the binary only, behind the Cargo feature `model_download` (default on). Checked first for
   licence (`cargo deny`), MSRV 1.95 and tree size (R7). Without the feature the message
   from phase 3 (file name and URL) stays.
5. **Tests:** against a local test server on 127.0.0.1 (the URL is a parameter for tests only):
   a good file, a wrong checksum, a file too large, a dropped connection and a cancel. None of
   them touches the real network.
6. Offline use is unchanged: with the file in place nothing ever connects.

*Done when:* on a machine without the file, picking Neural, saying yes and waiting gives
working Neural audio with no manual step; saying no changes nothing; the gates pass with and
without `model_download`.

### Phase 4 — real audio, and the slow machines

1. A comparison test on real narrow FM with hiss and on speech (as the spectral reducer's was
   measured): segmental signal-to-noise for both methods, recorded in `DSP_ARCH_DECISIONS.md`.
2. The user listens on real stations and says which method wins on which mode (R3).
3. The user runs `--measure` for each method on the Pi 4 and the 2010 laptop and sends the
   numbers (R2); they go in `SUPPORT_RECORD.md`.

*Done when:* the decisions doc says, with numbers, where Neural helps and where it does not, and
which machines can run it. If it cannot run on any target machine, stop and say so before 5.

### Phase 4b — rest while nobody is listening. Done (asked by the user, 2026-12-20).

After testing on the Pi 4 (cannot run it) and the 2010 laptop (can), the user saw the model use
the CPU with the squelch closed. The reducer ran ahead of the squelch and the squelch only muted
its output.

*As built:* `Denoiser::set_resting(bool)` (default: nothing). `Reduction::observe`, called by
`Demodulator::process` before the detector, takes the level of the newest channel samples and
counts samples quiet: below the squelch threshold with the squelch closed. After 0.5 s
(`REST_AFTER_S`) it tells the reducer to rest; a loud block, an open squelch or the squelch being
off wakes it at once. The level is of the newest samples, not the held-back ones the squelch
judges, so the model is awake a whole reducer delay (about 60 ms) before a signal's audio reaches
the squelch. While resting, `FrameEngine` passes each frame through without running the model, so
every queue and delay keeps its timing and the audio is exactly what an identity model gives; on
waking, `FrameModel::reset` puts the ONNX state back to the file's start-of-stream state (what
phase 3 validated), not the state of a signal long gone. The spectral reducer does not rest: it
costs little, and resetting it would make it learn the start of a transmission as noise. Tests:
`engine/src/demod/reduction/tests.rs`, two in `neural/tests.rs` (fake models), and a real-model
one in `engine/tests/neural_model.rs` (resting is over four times cheaper; speech after waking
is cleaned as well). Not measured: the saving on the Pi 4 and the 2010 laptop.

### Phase 5 — the safety net (only what phase 4's numbers justify)

- **5a, the guard.** If the model cannot keep up (rolling real-time factor over about 0.9 for a
  couple of seconds), report "Neural noise reduction is too slow on this computer" and put that
  mode back on Spectral, rather than let the ring overflow and drop samples.
- **5b, its own thread** (asked by the user, 2026-12-20). A decorator, `ThreadedDenoiser<D>`,
  that implements `Denoiser` by running an inner `Denoiser` on its own thread (the trait
  already requires `Send` for this). The demodulation thread pushes samples into a ring and pops
  finished ones from another. Its latency is the inner latency plus a fixed depth (about 20 ms);
  if the model thread is late the demodulation thread never waits: it plays the original audio,
  delayed to match, and counts the miss. Repeated misses feed 5a. Built only if phase 4 shows
  the plain version does not fit on a machine with an idle core: on a two-core laptop already
  running capture, demodulation, spectrum, the window and the sound callback, another busy
  thread may gain little. A lighter model variant (`baseline`, about a quarter of the cost, D7)
  is the cheaper alternative and is tried first.

### Phase 6 — notices and final docs. Done.

The Apache-2.0 notice for DPDFNet (`docs/THIRD_PARTY.md` or the README), tooltips on the
dropdown that say honestly what Neural is and costs, `BUILD.md` (the model's place and URL),
`CLAUDE.md`'s implementation-state paragraph, `HANDOFF.md`, and `FEATURE_GAPS.md` (the DeepFilterNet
"Voice" entry). Can be done right after phase 3.

*As built:* `docs/THIRD_PARTY.md` (new; the notice, with the licence text left to be copied from
Ceva's repository if the file is ever bundled, since nothing here ships it), a longer tooltip on the
Method dropdown, a "Neural noise reduction" section in `BUILD.md`, `CLAUDE.md` (implementation
state and the document list), `HANDOFF.md`, `FEATURE_GAPS.md`, and an unmeasured entry in
`SUPPORT_RECORD.md`. Not changed: the README's licence section, which still reads correctly.

## 5. Risks

| # | Risk | What we do |
|---|---|---|
| R1 | tract cannot run the graph (GRU, Einsum, grouped linear or the state handling are *unverified*). | Phase 0 gate; `ort` fallback; or stop and keep Spectral only. |
| R2 | Too slow on the Pi 4 or the 2010 laptop (about 100 model calls a second, 1.35 GMACs a second). | Measure in phase 0/4; the dropdown is the answer for slow machines; the guard. A `baseline` variant (0.36 GMACs) is the light option. |
| R3 | Poor on radio audio (it is trained on speech in household noise): treats weak SSB, CTCSS or static as speech or removes them. | Phase 3 on real recordings before calling it done. Label it honestly in the tooltip. |
| R4 | The model's internal look-ahead delays its output by an unknown number of frames, so `latency()` is only approximate. | Measure with a test signal; the squelch and SSB gain tolerate about one hop. Record the figure. |
| R5 | The initial state, normalisation or window differs from the Python reference in a way only a frame-by-frame comparison finds. | Phase 0 step 3. |
| R6 | A new dependency tree (tract) adds build time and MSRV or licence problems. | `cargo deny`; the `neural_nr` feature; check tract's `rust-version` against 1.95. |
| R7 | The download adds a TLS stack (the largest new dependency in the project), and a network request is a privacy surface. | A yes before every first fetch, a fixed URL, a checksum, its own feature, the code in the binary only, `cargo deny`; no telemetry and no retries in the background. |

## 6. What is still needed from the user

1. Go-ahead for phases 1 to 3, 3b and 6, and a yes or change on D1, D4, D6 and D7.
2. In phase 4: real recordings or listening on real stations, and `--measure` runs on the Pi 4
   and the 2010 laptop. Only the user can do these.
3. After phase 4: whether 5a (the guard) and 5b (its own thread) are wanted.

(The model download and the Python reference were done in phase 0; nothing else needs downloading
except `tract` and its dependencies from crates.io when phase 3 adds them, and the HTTP client and
`sha2` when phase 3b does.)

## 7. Phase 0 results (2026-12-20)

Done in a scratch project outside the repo, with `dpdfnet2.onnx` (10,178,747 bytes, sha256
`4f0ee289…4dc94c`, from `huggingface.co/Ceva-IP/DPDFNet`, `onnx/` folder).

- **tract 0.23.12 loads and runs the whole graph**: 472 nodes, opset 17, including 4 `GRU` and
  8 `LayerNormalization` operators. Load and optimise take about 0.12 s. R1 is cleared; `ort` is
  not needed.
- **Interface confirmed from the file's metadata**: inputs `spec` `[1,1,161,2]` and `state_in`
  `[45424]`, outputs `spec_e` and `state_out`; `n_fft` 320, `hop_length` 160, `window_type`
  vorbis, `erb_norm_state_size` 32, `spec_norm_state_size` 96, and the two init lists, which
  must be read from the metadata (D3).
- **Numerics**: a causal STFT → model → iSTFT pipeline written as in D2, run in tract, matches
  the same pipeline run in onnxruntime (Python) to 1.2e-7 on 38,560 samples of real speech in
  noise. The window, framing, state handling and overlap-add are therefore right (R5 cleared, as
  far as our own numpy port of the preprocessing goes; the `dpdfnet` package itself was not run).
- **Quality on real speech** (ALSA's `Front_Center.wav`, resampled to 16 kHz, white noise added),
  measured over the whole clip: signal-to-noise 4.2 dB → 16.9 dB and −5.9 dB → 11.7 dB. This is
  speech with white noise, *not radio audio*; R3 is still open. A synthetic harmonic buzz was
  removed entirely, so the model should not be tested on synthetic tones.
- **Delay**: 640 samples, **40 ms** at 16 kHz (a 20 ms window and two hops of look-ahead), plus
  the resamplers'. The spectral reducer's is about 21 ms. (R4: now known.)
- **Cost**: 1.06 to 1.27 ms per frame, single thread, release build, on the i9-14900HX; at 100
  frames a second that is a real-time factor of 0.11 to 0.13, about an eighth of one core. The
  Pi 4 and the 2010 Core i have **not** been measured; tract picks its kernels at run time, so a
  CPU without AVX will be slower than this by more than the clock speed suggests. R2 stays open.
- Python's `numpy`, `scipy` and `onnxruntime` were already installed; nothing was installed.
