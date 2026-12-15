# GUI Plan — RustySDR

**Status:** source of truth for the GUI framework decision and waterfall-rendering feasibility.
**Last updated:** 2026-11-29.

This document is the source of truth for which GUI framework RustySDR uses and how the waterfall is
rendered. **When the framework choice changes, this document changes.** It is linked from
[`ARCH_PLAN.md`](./ARCH_PLAN.md) (§7 / §10), [`LOGGING_PLAN.md`](./LOGGING_PLAN.md) (§10), and
[`CLAUDE.md`](./../CLAUDE.md) (§6 / §12). No GUI dependencies may be added to `Cargo.toml` until the
framework, backend, and license decisions in this document are settled.

---

## 1. Purpose and scope

This document covers two tightly-coupled decisions for the RustySDR GUI:

1. **Which GUI framework** RustySDR uses, with a thorough evaluation of every realistic candidate
   for the project's target hardware. The evaluation explains *why* the chosen framework is
   recommended, not just *what* is recommended.
2. **How the waterfall (scrolling spectrogram) is rendered** — feasibility, the recommended
   approach, honest performance expectations per hardware tier, and the fallback plan if the chosen
   framework cannot do it well.

What this document is *not*:

- It is not the DSP pipeline plan (see [`ARCH_PLAN.md`](./ARCH_PLAN.md)).
- It is not the logging plan (see [`LOGGING_PLAN.md`](./LOGGING_PLAN.md)).
- It is not the audio plan (see [`AUDIO_PLAN.md`](./AUDIO_PLAN.md)).
- It does not own the project's overall license — that is decided in `CLAUDE.md` §13.1
  (**GPL-3.0-only**). It does record the slint dual-license analysis and which of slint's three
  license paths we take (§7), since that is what makes the GUI choice viable.

This document is **comprehensive by design**. When a new team member (or an LLM) needs to understand
why RustySDR picked its GUI framework, what the trade-offs were, and what the waterfall is expected to
cost on each target, this is the single place to look.

---

## 2. Target hardware recap

The target hardware is defined in [`ARCH_PLAN.md`](./ARCH_PLAN.md) §1 ("Portability first"). This
section restates it from the GUI perspective and spells out what each tier can and cannot do.

### 2.1 Old Intel HD Graphics 2000/3000 (Sandy Bridge / Ivy Bridge, ~2011)

**Minimum spec (2026-11-30):** the oldest desktop target is now a 2010 first-generation Core i laptop
(Arrandale, e.g. i5-520M, Ironlake graphics), and newer, including the chips below. Ironlake is
reported to offer OpenGL 2.1 / GLES 2.0 under Mesa (not verified), no Windows 10 Intel driver was
found, and the processor has SSE4.2 but no AVX. See [DSP_ARCH_DECISIONS.md](./DSP_ARCH_DECISIONS.md#hardware-floor).
The comparison and performance tables in this document were assessed against HD 2000/3000. The
software renderer remains the baseline; GPU rendering on Ironlake is untested and deferred.

HD 2000/3000 are integrated GPUs built into 2nd-generation (Sandy Bridge)
Core i3/i5/i7 and some Pentium/Celeron chips.

| Capability | Sandy Bridge (HD 2000/2000/3000) | Ivy Bridge (HD 2500/3000/4000) |
|---|---|---|
| DirectX | DX10.1 | DX11 (no DX12) |
| OpenGL (Intel driver, Windows) | OpenGL 3.1 max (varies with driver age/OS) | OpenGL 3.3 max (varies) |
| OpenGL (Linux, Mesa i915 gallium) | OpenGL 3.1, GLSL; GLES 2.0/3.0 via Mesa GLES backends | OpenGL 3.3, GLSL; GLES 2.0/3.0 |
| Vulkan | **No** — Intel Vulkan starts at Broadwell (Gen8) | **No** |
| Compute (OpenCL) | Limited / driver-dependent | Limited / driver-dependent |
| Shader model | Shader Model 4.1 (Sandy) / 5.0 (Ivy) | Shader Model 5.0 |

**What this means for a GUI:**

- **No Vulkan, no DX12.** Any framework whose primary or default GPU path is Vulkan or DX12 will
  fail here. wgpu's Windows backends are DX12 + Vulkan — both absent. wgpu's GL backend wants GL
  3.3+ (Sandy Bridge has 3.1 — fails; Ivy Bridge 3.3 — marginal, and Intel's Windows GL driver
  is unreliable). wgpu has **no automatic software fallback** — only a `noop` test backend that
  renders nothing.
- **OpenGL 3.1/3.3 is available but limited.** A framework whose GPU path is OpenGL (not necessarily
  3.3+, but something lower like GLES 2.0) can work here on Linux via Mesa. On Windows, the
  situation is more fragile — OpenGL via the Intel driver varies.
- **The CPU is the real constraint.** Old Core i3/i5/i7 (1st/2nd gen) are dual/quad-core at ~2.0–3.0
  GHz with limited IPC by modern standards. An old laptop may also have limited RAM (4–8 GB) and a
  slow HDD. "Low-end" in practice means: CPU-bound for anything that touches pixels a lot, limited
  GPU that cannot run modern APIs, and enough RAM for the app but not for heavy compositing of many
  layers.
- **"Low-end" in practice:** CPU-bound rendering, limited and unreliable GPU (old Intel drivers,
  no modern API), possibly limited RAM, possibly a slow disk. The app must not assume a fast GPU or
  a modern CPU.

### 2.2 Raspberry Pi (3 / 4 / 5)

The Pi is the project's primary ARM/embedded target. All Pi models use a Broadcom VideoCore GPU,
not a standard desktop OpenGL/Vulkan GPU.

| Model | GPU | Mesa driver | OpenGL | Vulkan | Notes |
|---|---|---|---|---|---|
| Pi 3 | VideoCore IV (vc4) | `vc4` | OpenGL ES 2.0 / 3.0 (via Mesa vc4) | No | Single-core-limited (Cortex-A53); software renderer or GLES, expect lower performance |
| Pi 4 | VideoCore VI (v3d) | `v3d` | OpenGL ES 2.0 / 3.0 (via Mesa v3d) | Vulkan 1.2 (V3DV) | Quad-core Cortex-A72; GLES is the natural path; Vulkan exists but wgpu hard-fails (see below) |
| Pi 5 | VideoCore VII (v3d) | `v3d` | OpenGL ES 2.0 / 3.0 (via Mesa v3d) | Vulkan 1.2 (V3DV) | Quad-core Cortex-A76; same wgpu limits problem as Pi 4 |

**The wgpu problem on Pi 4/5** (from the DSP+GPU compute research, referenced in
[`ARCH_PLAN.md`](./ARCH_PLAN.md) §4.4): wgpu's default WebGPU limits include
`max_inter_stage_shader_variables = 16`, but the V3D GPU (Pi 4/5) only supports 15. wgpu also has
`max_texture_dimension_2d = 8192`, but V3D's GL limit is 4096 and its Vulkan limit is 7680. wgpu
**hard-fails** on Pi 4/5 because of these mismatches. This is not configurable in the easy path — it
is a fundamental mismatch between wgpu's assumed limits and the V3D hardware limits.

**What this means for a GUI on Pi:**

- **Desktop OpenGL 3.3+ is questionable** on Pi — the native path is OpenGL ES 2.0/3.0 via Mesa
  vc4/v3d. A framework that runs on GLES 2.0 has a natural Pi path. A framework that requires
  desktop GL 3.3+ (wgpu's GL min) is a poor fit.
- **Vulkan exists on Pi 4/5 (V3DV) but wgpu cannot use it** due to the limit mismatches above. So
  Vulkan on Pi is not a viable wgpu path today.
- **The CPU is the constraint** for anything CPU-bound, especially on Pi 3 (single-core-limited
  Cortex-A53). Pi 4/5 are much better but still lower IPC than a modern x86 desktop.
- **Windowing on Linux (Pi OS Bookworm):** Wayland is default (labwc / wlroots). Weston with
  `rpi-backend` runs directly via Dispmanx/EGL/GLES. XWayland provides X11 compat. KMS/DRM + EGL
  is the lowest-level kiosk path. Any winit-based framework gets Wayland/X11 automatically — the
  windowing layer is not the bottleneck, the GPU backend is.

### 2.3 Modern desktop (Vulkan / DX12 / Metal / OpenGL 4.x)

This is the easy case for almost every framework. Any modern GPU (Intel HD 4000+, AMD GCN+, NVIDIA
Kepler+) supports Vulkan and/or DX12 and/or Metal (macOS) and/or OpenGL 4.x. wgpu, egui-wgpu,
iced-wgpu, and slint's femtovg/skia backends all work here. The constraint is not the GPU — it's
that the app must also run on the old hardware above.

### 2.4 Implications for the framework choice

The framework choice is constrained by the union of all three tiers:

| Requirement | Why it constrains the choice |
|---|---|
| **Must run on 2010 Core i (Ironlake) and newer, incl. HD 2000/3000** | No Vulkan, no DX12, GL 3.1/3.3 max and unreliable on Windows. wgpu (DX12/Vulkan/GL 3.3 default) fails or is marginal. A framework with a genuine CPU software renderer, or one whose GPU path is GLES 2.0, wins. |
| **Must run on Pi 4/5** | wgpu hard-fails (limit mismatches). A framework whose GPU path is GLES 2.0 via Mesa vc4/v3d, or that has a genuine CPU fallback, wins. |
| **Should run on Pi 3 / older Pi** | Weaker CPU; software renderer or lightweight GLES. A framework with a proven low-resource CPU path wins. |
| **Graceful software fallback** | On old Intel Windows (where femtovg may be unverified) and on older Pi, the app should still render — via a CPU software renderer. A framework that *has* a real software fallback wins. A framework that only has a `noop` fallback or "works on glow if you enable it" loses. |
| **Windows + Linux (Wayland/X11)** | All major Rust GUI frameworks use winit, so windowing is not the differentiator. The differentiator is the GPU backend and the software fallback. |
| **Low memory footprint desirable** | On old hardware with limited RAM, a framework that is lightweight helps. slint has a proven 264 KB RAM software demo on Pi Pico; this is a strong signal. |

**Bottom line:** the framework must either (a) have a genuine CPU software renderer as a real default
path, and/or (b) have a GPU path that runs on GLES 2.0 (low GPU barrier), and/or (c) have an
uncontroversial Windows+Linux story. The framework must *not* require Vulkan/DX12/desktop-GL-3.3+ as
its only path, and must *not* hard-fail on Pi 4/5.

---

## 3. GUI requirements

### 3.1 Must-have

- **Spectrum scope** — real-time FFT magnitude plot (frequency vs. magnitude, dB). Updated at ~30 Hz
  from the DSP spectrum sink. The tuned frequency / cursor position visible. This is a 2D line/area
  plot — much cheaper than the waterfall.
- **Waterfall** — scrolling spectrogram: a 2D image where the horizontal axis is frequency, the
  vertical axis is time (newest at bottom or top), and each row is an FFT magnitude slice. New slices
  arrive continuously (~30 Hz) and push older slices up. This is the most graphically intensive part
  of the UI. See §8 for the full feasibility analysis.
- **Demodulator controls:**
  - Frequency entry (numeric, with a sensible input method — text field, spinbox, or both).
  - Gain control — slider (with value readback).
  - Demod mode selection — a selector (dropdown, radio group, or segmented button) for AM/FM/SSB/CW
    and any modes added later.
  - Filter cutoff controls — sliders or numeric entry for low/high cutoff when a filter is in use.
  - Any future demod-side controls (noise blanker/reduction, AGC, etc.) — the framework must be able
    to host them; exact set TBD.
- **Receiver state display:**
  - Active device name / identifier.
  - Sample rate.
  - Tuned frequency.
  - Gain (current value).
  - Demod mode (current).
  - Lock status (if the device/front-end reports it).
  - XRUN count (audio underrun counter — ties to `AUDIO_PLAN.md`).
  - Buffer fill (audio ring buffer fill level — ties to `AUDIO_PLAN.md`).
  - FFT size / window info (from the spectrum sink).
- **Primary visualization layout:** a large spectrum/waterfall area, controls around it, status bar
  or status row. A spectrum plot above the waterfall, sharing one frequency axis, is the primary view.
  See §9.

### 3.2 Nice-to-have / optional (for the first version)

- **Secondary receiver / dual-VFO panel** — a second set of controls + a second waterfall/spectrum if
  the architecture supports a second demodulator and a second spectrum sink. The architecture (per
  `ARCH_PLAN.md` §6) supports multiple consumers, so this is feasible but not a first-version
  requirement. If implemented, it doubles the waterfall rendering cost — design for one waterfall
  first.
- **Recorder controls** — start/stop, format selection (if the recorder feature is implemented; ties
  to `AUDIO_PLAN.md` §8.1 and `ARCH_PLAN.md` §6). Optional.
- **Settings / logs panel** — application settings (persisted config: device, frequency, gain, mode,
  sample rate, window layout) and a log viewer or log-verbosity toggle. Ties to `LOGGING_PLAN.md` §8
  (runtime verbosity via `reload::Layer`) and `ARCH_PLAN.md` §9 (persistent config). The verbosity
  toggle is a concrete requirement; a full log viewer is optional.
- **Fullscreen / kiosk mode** — for a dedicated SDR appliance or a presentation setup. Window
  geometry, decorations, keyboard focus. See §6.4.
- **Keyboard shortcuts** — for common actions (tune up/down, gain up/down, switch demod mode, toggle
  verbose logging). Nice for power users and for kiosk mode without a mouse.

### 3.3 Interaction requirements

- **Responsive to user input.** Controls should feel responsive; the UI should not freeze while DSP
  runs. The message-channel architecture (per `ARCH_PLAN.md` §7) is designed for this: the GUI sends
  commands down a `flume` channel, the engine applies them on its iteration, the GUI reads snapshots
  and events back. The GUI never blocks on DSP.
- **Smooth rendering at the target refresh rate on target hardware.** On modern hardware: 30 Hz
  waterfall is comfortable. On target low-end hardware: whatever the hardware can sustain, with
  graceful degradation (lower resolution, lower refresh). The waterfall is the rate-limiting element;
  everything else is cheap.
- **Does not freeze the DSP.** The GUI thread must not block the DSP thread. The architecture enforces
  this (GUI reads atomics + events; never waits on DSP). The framework should not introduce its own
  blocking that cascades into the DSP.
- **Does not leak memory over long sessions.** SDR apps run for hours/days. The framework must not
  leak textures, buffers, or widget state over time. This is a real risk with GPU backends that cache
  textures (e.g., a waterfall texture uploaded every frame must not accumulate undeleted GPU resources).
- **Works in windowed and (optionally) fullscreen/kiosk mode.** Window management: normal windowed,
  maximize, and fullscreen (borderless) if desired. slint's window customization should cover this.

### 3.4 Non-requirements (for now — noted only)

- **Mobile / touch.** Not a target. Touch widgets are not required. If touch support happens to fall
  out of the chosen framework, fine, but it is not a design goal.
- **Remote / web.** RustySDR is a native desktop app. A web/remote client (OpenWebRX-style) is not a
  goal for the first version. The message-channel architecture (per `ARCH_PLAN.md` §12.9) is designed
  so that a future remote deployment could swap `flume` for WebSocket/TCP — but that is a
  future-proofing note, not a current goal. The GUI framework choice does not need to consider web
  deployment.
- **Multi-window OS-native embedding.** The app is a single top-level window for now. If detachable
  OS-level windows (like nrsc5-studio-dockable) are ever wanted, verify the framework supports it;
  not a first-version requirement.

---

## 4. GUI framework evaluation

For each framework, this section covers: what it is, its rendering approach, its performance
characteristics on low-end hardware, its license, its maturity/stability, its platform story
(Windows + Linux Wayland/X11), its widget richness for this app's needs, its Rust integration quality,
its ecosystem/tooling, its risks, and a verdict.

### 4.1 slint (1.19.x) — **Primary recommendation**

**What it is:**
slint is a declarative GUI toolkit for Rust, C++, and JavaScript. The UI is described in a
declarative markup language (`.slint` files) with an optional `.slint` expression language for
logic; Rust code connects to the UI via a generated API from the `.slint` compiler. It ships with
its own renderers: a femtovg-based GPU renderer (OpenGL ES 2.0; with an optional `renderer-femtovg-wgpu`
path that reaches Metal/Vulkan/DX12 via wgpu) and a skia-based renderer (OpenGL/Vulkan/software),
plus a **first-class CPU software renderer** that runs without any GPU.

Key URLs:
- Main site / docs: https://slint.dev
- Rust crate docs: https://docs.rs/slint
- GitHub: https://github.com/slint-ui/slint
- Supported boards (incl. Pi 4, Pi Pico): https://slint.dev/supported-boards
- Pricing / licensing: https://slint.dev/pricing
- Embedded / platform guide: https://docs.slint.dev/latest/docs/slint/guide/platforms/embedded/

**Rendering approach:**

slint has multiple backends:
- **Software renderer (CPU):** a genuine CPU software renderer — the default fallback and, in the
  embedded/limited-hardware case, the primary path. It renders entirely on the CPU with no GPU
  dependency. Proven on Pi Pico with 264 KB RAM (SPI framebuffer) — this is a strong, concrete
  signal that the software path is real and light.
- **femtovg (GPU, OpenGL ES 2.0):** a GPU path via femtovg, which renders via OpenGL ES 2.0. This
  is the low-GPU-barrier GPU path: GLES 2.0 runs on old Intel Linux via Mesa GLES, on Pi 4/5 via
  Mesa vc4/v3d GLES, and on modern desktop GPUs. The optional `renderer-femtovg-wgpu` path reaches
  Metal/Vulkan/DX12 on modern hardware via wgpu.
- **skia (GPU or software):** an optional skia backend (OpenGL/Vulkan/software) — available but not
  the primary path for this project.

**Performance on low-end hardware:**

- **Software renderer:** runs on everything — old Intel HD 2000/3000, Pi, headless, no-GPU. The cost
  is CPU × resolution × refresh, as with any CPU renderer. The Pi Pico demo (264 KB RAM) proves the
  software path is lightweight in absolute terms. For a desktop SDR waterfall at modest resolution and
  refresh, the software path is feasible but bounded — see §8 for realistic numbers.
- **femtovg / GLES 2.0:** on capable hardware, the GPU handles the rendering, which is dramatically
  cheaper for large frequently-redrawn regions (the waterfall). On old Intel Linux (Mesa GLES) and Pi
  4/5 (vc4/v3d GLES), this is the smooth path. On old Intel Windows, femtovg's OpenGL/EGL story is
  **unverified** — see §6 and §8.

**License:**
slint is dual-licensed (as of 1.19.x):
- **GPLv3** — for open-source use on any platform, including embedded. If RustySDR uses GPLv3 slint
  and is distributed, RustySDR is GPLv3.
- **Royalty-free license** — for closed-source desktop/mobile/web applications. Free of charge, but
  requires attribution (an AboutSlint widget or badge). Closed-source is fine on desktop.
- **Commercial / paid license** — for closed-source embedded products.

Your own code can stay under a permissive license (MIT/Apache-2.0); forks choose their own slint
license. This is the **single most important open decision** before coding the GUI. See §7.

**Maturity / stability:**
slint is at 1.x (1.19.1) — a stable API, lowest breaking-change risk among the three main contenders
(slint, egui, iced). This is a meaningful advantage for a project that wants to avoid re-implementing
the GUI due to a framework breakage.

**Platform story:**
- Windows: yes.
- Linux: Wayland and X11 (via winit).
- macOS: yes.
- Embedded: yes — explicit Pi 4 support, Pi Pico demo, and a general embedded platform abstraction.
- WebAssembly: yes.

**Widget richness for this app's needs:**

slint ships substantial standard widgets: sliders, text input/entry, buttons, checkboxes, radio
groups, lists/tables, spinboxes, native menus, dialogs, and a layout system (rows, columns, spacers,
groups, etc.). It supports user-defined components and a custom-control / custom-rendering path for
 drawing pixels (canvas / `CustomComponent` / image elements).

For this app:
- Frequency entry, gain sliders, demod mode selection, filter cutoffs — covered by standard widgets.
- Spectrum scope + waterfall — need custom rendering (image element + a separate line plot, or canvas). This
  is the part to verify: does slint's custom-drawing story actually deliver a smooth scrolling
  waterfall? See §8.
- Menus / dialogs — covered.
- Docking / resizable panels — if desired, verify slint supports it; a simpler fixed layout is a
  fine starting point.

**Rust integration quality:**
First-class. The `slint` Rust crate compiles `.slint` files at build time into Rust code, generating
strong types from the `.slint` UI (components, properties, callbacks). The Rust side interacts with
the UI via the generated API (set properties, handle callbacks). A live-reload workflow exists for
development (edit `.slint`, see changes without a full rebuild — exact ergonomics depend on the
project setup).

**Ecosystem / tooling:**
- `.slint` language is documented and has tooling (the `slint` CLI, live-preview tools).
- Declarative UI with a separate logic layer is well-suited to this app's pattern (state in Rust,
  UI in `.slint`, bridged via generated API).
- The ecosystem is smaller than egui/iced's but growing; the 1.x stability helps.

**Risks:**
1. **Dual licensing** — must resolve the license question (§7) before coding. This is the big one.
2. **Custom-drawing ergonomics for the waterfall** — slint's custom rendering (image element, canvas,
   `CustomComponent`) should be able to do a scrolling waterfall, but the ergonomics and performance
   must be verified with a prototype on target hardware before committing. This is the single most
   likely technical reason to switch to egui. See §8.
3. **Widget richness for the full app** — verify slint covers frequency entry, gain sliders, demod
   selection, menus, and docking/panels (if desired). A fixed layout is a fine fallback, but verify
   the full set is available.
4. **femtovg on old-Intel-Windows** — unverified. Treat the software renderer as the baseline for the
   waterfall on old-Intel-Windows until tested.

**Verdict:** **Keep as primary.** slint is the only candidate that simultaneously gives a genuine
CPU software renderer as a default backend, a low-GPU-barrier GPU path (femtovg/GLES 2.0), explicit
Pi support with a proven low-RAM software demo, and a stable 1.x API. The licensing question must be
resolved first; the waterfall ergonomics must be verified with a prototype.

---

### 4.2 egui + eframe + egui_glow — **Runner-up / backup**

**What it is:**
egui is an immediate-mode GUI library in pure Rust. eframe is the frame/renderer wrapper that
integrates egui with a windowing backend (winit) and a rendering backend (wgpu by default, or glow
for OpenGL). egui_glow is the OpenGL (2.1+) rendering backend via the `glow` crate. egui's own
drawing is done via `epaint`, egui's retained-mode-on-top-of-immediate-mode 2D painter, which can
render to any backend that provides a target.

Key URLs:
- egui: https://github.com/emilk/egui
- eframe: https://docs.rs/eframe
- egui_glow: part of the egui ecosystem (OpenGL backend)

**Rendering approach:**

- **egui-wgpu (default):** egui renders via wgpu — Vulkan/Metal/DX12/DX11 (via ANGLE)/OpenGL/GLES.
  This is the default and the most capable path on modern hardware, but it has the same wgpu problems
  on old Intel (DX12/Vulkan/GL 3.3 default fails or is marginal) and on Pi 4/5 (hard-fails — see
  §2.2 and https://github.com/emilk/egui/issues/8651).
- **egui_glow:** an OpenGL (2.1+) backend via `glow`. This is the low-GPU-barrier path on old Intel
  (Intel GL 3.1/3.3 should satisfy OpenGL 2.1+) and a plausible Pi path (GLES via glow on Mesa? —
  unverified). But: there is **no automatic wgpu → glow fallback**. The app must explicitly select the
  glow backend, and if glow fails, egui has no software fallback.

**Performance on low-end hardware:**

- **egui + wgpu:** fails on the target hardware (old Intel Windows: no DX12/Vulkan, GL 3.1 < 3.3;
  Pi 4/5: wgpu hard-fails). Not viable as the primary path.
- **egui + glow:** plausible on old Intel (OpenGL 2.1+ met), unverified on Pi. **But egui has no real
  software renderer.** If the glow backend fails (e.g., no OpenGL context available on a Pi with no
  GPU, or on a headless system), egui cannot render. This is a fundamental gap compared to slint's
  genuine software fallback.

**License:** MIT — no restrictions. This is egui's main advantage over slint's dual license.

**Maturity / stability:** egui is at ~0.37 — it has a long track record and is widely used, but it is
still 0.x with the possibility of breaking changes between versions. This is a meaningful risk for a
project that wants to avoid GUI re-implementation.

**Platform story:** Windows + Linux (Wayland/X11 via winit) + macOS. Solid for desktop. No strong
embedded/Pi story — there are reports of wgpu failing on Pi 4/5 and little evidence of a well-trodden
egui-on-Pi path.

**Widget richness for this app's needs:**

egui has a decent widget set: sliders, text input, buttons, checkboxes, radio groups, plots (via the
egui plot API — useful for the spectrum scope), panels/windows (egui draws its own windows/panels,
not OS-native), and native OS menus via eframe. There is no built-in docking like Dear ImGui's docking
without extra work, but egui's immediate-mode nature means custom layouts are straightforward.

For this app:
- Demodulator controls — covered.
- Spectrum scope — egui's plot API or custom `epaint` drawing works well.
- Waterfall — egui's `epaint` can render a waterfall as a texture (upload pixel data to an egui
  texture, draw it as a mesh/image). This is the strong point: egui's custom rendering is genuinely
  good and is the reason egui is the runner-up if slint's waterfall ergonomics fail.
- Menus — covered via eframe native menus.

**Rust integration quality:** Pure Rust, immediate-mode. egui owns the render loop — the app drives
the loop and calls egui's frame function each frame. This is fine for this app but means more manual
work for the message-channel architecture (the app owns the loop; the GUI reads from the channel each
frame).

**Risks:**
1. **0.x stability** — breaking changes possible.
2. **No real software fallback** — if the backend (wgpu or glow) fails, egui cannot render. On old
   Intel Windows (femtovg unverified, glow plausible but unverified) and on Pi without a working
   GLES context, this is a gap.
3. **Pi story is weak** — wgpu hard-fails on Pi 4/5; glow fallback untested. There is no strong
   embedded/Pi success story for egui.
4. **Immediate-mode render loop** — the app owns the loop; more manual work to integrate with the
   message-channel architecture, but manageable.

**Verdict:** **Keep as runner-up.** egui + eframe + egui_glow is a solid backup if slint's license
or waterfall ergonomics turn out to be deal-breakers. Its MIT license and strong `epaint` custom
rendering make it the best fallback for custom rendering (waterfall as a texture). The weaknesses —
no software fallback, weak Pi story, 0.x stability — are acceptable for the primary desktop + old-Intel
target as a backup, but disqualify it as the primary for a project that explicitly targets old hardware
+ Pi + graceful software fallback.

---

### 4.3 iced — **Not recommended as primary**

**What it is:**
iced is an Elm-architecture, reactive GUI library in pure Rust. It uses a declarative widget tree and
a separate renderer backend. The default backend is iced-wgpu (which uses wgpu). Alternative backends
exist: `iced_tiny_skia` (a CPU software renderer, a subset of Skia with ARM NEON SIMD), and historically
a GL backend.

Key URLs:
- Main site: https://iced.rs
- Book: https://book.iced.rs
- Crate docs: https://docs.rs/iced
- GitHub: https://github.com/iced-rs/iced

**Rendering approach:**

- **iced-wgpu (default):** same wgpu limitations as egui-wgpu — Vulkan/Metal/DX12/DX11/OpenGL/GLES.
  Fails on old Intel Windows (DX12/Vulkan absent, GL 3.1 < 3.3) and hard-fails on Pi 4/5 (same
  hardcoded-limits problem — see https://github.com/iced-rs/iced/issues/2552, where `Surface::configure`
  panics at 4K on Pi 5).
- **iced_tiny_skia (CPU):** a first-class CPU software renderer (`ICED_BACKEND=tiny-skia`, or disable
  default features and enable `tiny-skia` + windowing only). This is the software path. It is
  genuinely available as a first-class option. However, it has a performance story: tiny-skia is
  reported as 100–300% slower than Skia on ARM (per the iced research), and there is a known dense-text
  `clip_mask.clear()` memset perf issue (https://github.com/iced-rs/iced/issues/3368) that can pin
  the render thread at 100% CPU at 1080p in text-heavy UIs.

**Performance on low-end hardware:**

- **GPU (iced-wgpu):** fails on target hardware (same as egui). Not viable.
- **CPU (tiny-skia):** runs on old Intel and Pi, but the CPU cost is high — 100–300% slower than
  Skia on ARM, and the dense-text memset issue is a real risk for a spectrum/waterfall UI that has
  lots of text labels. For this app, tiny-skia's perf at the resolutions and refresh rates needed is
  questionable.

**License:** MIT — no restrictions.

**Maturity / stability:** 0.14 (as of 2025-12-07), described as "experimental software," 0.x
stability. Lower maturity than slint's 1.x.

**Platform story:** Windows + Linux (Wayland/X11 via winit) + macOS + Web (WASM). Solid desktop story
in principle. The wgpu-default problem undermines it for this project's hardware.

**Widget richness for this app's needs:**

iced has a decent widget set: slices, text input, buttons, SVG (via the `svg` module), and custom
widgets via the `View` trait + the renderer. The widget set is adequate for the app's controls. The
custom rendering path (for the waterfall) is less direct than egui's `epaint` or slint's image/canvas
— you build a custom widget that renders via the backend.

**Rust integration quality:** Pure Rust, Elm architecture (Model/Update/View). Reactive and clean.
Well-suited to a state-driven app. The architecture is a good fit in principle.

**Risks:**
1. **wgpu-default is a non-starter** for the target hardware. To use iced on old Intel / Pi, you must
   force a non-wgpu backend (tiny-skia or GL) and verify it works on all targets. This is extra risk
   and extra verification work for every target.
2. **tiny-skia perf** — 100–300% slower than Skia on ARM + the dense-text memset issue. For a
   spectrum/waterfall UI with lots of labels, this is a real concern.
3. **0.x / "experimental software"** — breaking changes, lower maturity than slint.
4. **Same Pi 4/5 wgpu-hard-failure** as egui (https://github.com/iced-rs/iced/issues/2552).
5. **No documented Pi success** — only the #2552 failure report.

**Verdict:** **Drop as primary.** iced's wgpu-default fails on the target hardware (confirmed for
HD 4400/DX11.1-only in https://github.com/iced-rs/iced/issues/955, and the same class of problem for
HD 2000/3000). Using iced would require forcing a non-wgpu backend and verifying it on all targets,
which is extra risk. tiny-skia's CPU perf (100–300% slower on ARM + the memset issue) is a concern
for a spectrum/waterfall UI. iced is MIT and has a clean Elm architecture, but the hardware-fit
problems are too significant for this project's explicit low-end/Pi targets. Not recommended as primary.

---

### 4.4 Makepad — **Not recommended as primary; note as interesting option**

**What it is:**
Makepad is a self-contained, cross-platform GUI system written in Rust, with its own renderer
(Makepad Renderer) and its own declarative language (the Makepad Language — a DSL). It is designed
with low-end and embedded use in mind. It aims to be a complete, self-contained GUI stack.

**Rendering approach:**
Makepad Renderer is a GPU renderer with a fallback. The Makepad Language describes the UI declaratively.
The renderer is Makepad's own — not wgpu, not femtovg — which is both a strength (no wgpu limits
problem) and a risk (a smaller, less-tested renderer).

**Performance on low-end hardware:**
Makepad is *designed* for low-end and embedded — that is a genuine strength. The own renderer can run
on limited hardware. However, the concrete performance picture on old Intel HD 2000/3000 and on Pi is
not well-documented in the public research.

**License:** MIT — no restrictions (note: verify current license at https://github.com/makepad/makepad).

**Maturity / stability:** Pre-alpha / very early. The project is niche, with a small community and
less maturity than slint or egui. The Makepad Language is a DSL — a learning curve and a smaller
ecosystem. Long-term viability questions (will the project be maintained? will the DSL stabilize?).

**Platform story:** Windows + Linux + macOS + embedded targets (designed for it). The windowing story
is via Makepad's own platform abstraction.

**Widget richness:** Makepad ships its own widget set in the Makepad Language. Riches are adequate in
principle; the exact widget set and its ergonomics for this app are not well-documented in the
public research.

**Risks:**
1. **Very early / niche** — small community, less mature, long-term viability questions.
2. **Makepad Language is a DSL** — learning curve, smaller ecosystem, less transferable knowledge.
3. **Renderer is Makepad's own** — not as battle-tested as femtovg or wgpu; the concrete perf on
   old Intel / Pi is not well-documented.
4. **No strong Pi story / no proven low-RAM demo** comparable to slint's Pi Pico demo.

**Verdict:** **Drop as primary; note as an interesting option if slint fails.** Makepad's low-end /
embedded design intent is a genuine strength and aligns with this project's goals. But the early /
niche status, the DSL learning curve, and the long-term viability questions make it a risky primary
choice. If slint fails (license or waterfall ergonomics) and egui is also unacceptable (e.g., because
the software-fallback / Pi story is critical), Makepad is worth a serious second look. Not recommended
as primary for now.

---

### 4.5 gpui — **Not recommended as primary**

**What it is:**
gpui is an immediate-mode-ish, GPU-focused GUI toolkit by Persona (associated with other GPU-focused
work). It is modern and GPU-native.

Key URL: https://docs.rs/gpui

**Rendering approach:**
GPU-focused. gpui's rendering is GPU-oriented; the exact backend story (whether there is a software
fallback, what GPU API it uses) is less clear from the public research than slint's or egui's.

**Performance on low-end hardware:**
GPU-focused toolkits tend to assume a usable GPU. For old Intel HD 2000/3000 (no Vulkan, no DX12,
GL 3.1/3.3) and for Pi (wgpu-limits problems), a GPU-focused toolkit without a strong software fallback
is a poor fit. The public research did not find a strong gpui-on-Pi or gpui-on-old-Intel story.

**License:** Check current license at https://docs.rs/gpui — verify.

**Maturity / stability:** Early / 0.x. Smaller ecosystem. Less maturity than slint / egui.

**Platform story:** Likely Windows + Linux + macOS (typical for a Rust GPU GUI), but the concrete
Wayland/X11 story and the Pi story are not well-documented.

**Widget richness:** Likely adequate (immediate-mode-ish toolkits usually are), but not verified for
this app's specific needs.

**Risks:**
1. **Early / 0.x** — breaking changes, smaller ecosystem.
2. **GPU-focused** — may not have a strong software fallback for old Intel / Pi without OpenGL/Vulkan.
3. **No strong Pi story** — not found in the public research.
4. **Smaller ecosystem** — less community support, less documentation, less battle-testing.

**Verdict:** **Drop as primary.** gpui's GPU-focused, early, smaller-ecosystem profile makes it a poor
fit for a project whose explicit goal is old-hardware + Pi + graceful software fallback. Not
recommended as primary.

---

### 4.6 Tauri — **Not recommended as primary for the low-end target; note as a modern-hardware variant option**

**What it is:**
Tauri is a web-based app framework: a Rust backend + a system-webview frontend (HTML/CSS/JS). The
UI is web tech; the rendering is the browser's (the system webview).

**Rendering approach:**
The UI is rendered by the system webview (WebKitGTK on Linux, Edge WebView2 on Windows 10+, Safari
WebView on macOS). For a real-time waterfall, you would render via Canvas 2D or WebGL in the webview
and feed it pixel data from the Rust backend (via Tauri's IPC/events).

**Performance on low-end hardware:**
The rendering is the browser's — which can be heavy on old hardware, especially for a frequently-
redrawn large canvas (the waterfall). The webview itself is a substantial component. On old hardware:
- **Windows:** Edge WebView2 is Windows 10+. Old Intel HD targets may be Windows 7/8 — no WebView2.
- **Linux:** WebKitGTK version varies by distro; an old distro may have an old WebKitGTK that
  struggles.
- **Real-time waterfall:** a Canvas/WebGL waterfall in a webview works in principle, but adds the
  browser's overhead on top of the pixel data transfer.

**License:** Tauri has its own licensing — check current terms at https://tauri.app. Historically
MIT/Apache-2.0 for the core with some clauses; verify current state.

**Maturity / stability:** Mature and widely used for web-based desktop apps. Stable in its domain.

**Platform story:** Windows + Linux + macOS — via the system webview. The catch is that the webview
depends on the system's webview version, which varies on old hardware.

**Widget richness:** Web tech — unlimited in principle (HTML/CSS/JS). Building the SDR controls
(frequency entry, gain sliders, demod selection, menus) in web tech is straightforward. The waterfall
in Canvas/WebGL is doable.

**Rust integration quality:** Good — Tauri's Rust backend + IPC is well-documented. The app's Rust
core (DSP, device) would live in the Tauri backend.

**Risks:**
1. **Depends on the system webview version** — on old hardware, the webview may be old and struggle.
2. **Browser overhead** for a real-time waterfall — the webview is a substantial component; a
   frequently-redrawn large canvas adds the browser's compositing overhead.
3. **Windows 10+ for WebView2** — old Intel targets may be Windows 7/8, which lack WebView2.
4. **Not a fit for the low-end/old-hardware target** — the system-webview dependency and the browser
   overhead run against this project's explicit goals.

**Verdict:** **Drop as primary for the low-end target.** Tauri is a good option for a "nice UI on
modern hardware" variant — if the project ever wants a web-tech UI on modern hardware, Tauri is a
viable choice. But for the primary low-end/old-hardware target, the system-webview dependency and the
browser overhead make it a poor fit. Not recommended as primary.

---

### 4.7 Native-toolkit bindings (FLTK / GTK / Qt) — **Not recommended as primary; note FLTK as lightest native fallback**

**What they are:**
Native-toolkit bindings wrap an OS-native C/C++ GUI toolkit in Rust:
- **FLTK (`fltk-rs`):** bindings to FLTK, a lightweight cross-platform C++ GUI toolkit. FLTK is small,
  fast, and works on old hardware. The widget set is dated (FLTK's aesthetic and widget richness are
  from the 1990s/2000s) but functional.
- **GTK (`gtk4-rs`, `relm4`):** bindings to GTK4 (or GTK3). GTK is a full-featured native toolkit with
  a rich widget set, but it carries heavier dependencies ( GTK itself, and on Linux, the GTK stack).
- **Qt (`qt5.rs`, C++ bridge):** bindings to Qt5/Qt6 via a C++ bridge. Qt is the most full-featured
  of the three, with a rich widget set, docking, and a long history in SDR apps (GQRX, sdrangel).
  But it also carries the heaviest dependencies and the largest C/C++ bridge surface.

**Rendering approach:**
Native toolkits render via the OS's native UI system, which on Linux is typically GTK's own rendering
(Theme / GTK rendering, sometimes Cairo/GTK4's GSK), and on Windows is the Windows native rendering.
The rendering is not a GPU-texture-path toolkits like slint/femtovg or egui/epaint — it is the native
toolkit's rendering. This generally works on old hardware (native toolkits are designed for it), but
the rendering is not optimized for a frequently-redrawn large custom region (the waterfall) in the way
a GPU-texture path is. A waterfall in a native toolkit would typically be a custom drawing area (GTK
drawing area, Qt OpenGL/QPainter widget, FLTK custom widget) — doable, but the ergonomics and
perf are toolkit-specific.

**Performance on low-end hardware:**
- **FLTK:** lightweight and fast — designed for old hardware. A good fit for "runs on old hardware."
  But the widget set is dated and the Rust bindings are less idiomatic.
- **GTK/Qt:** heavier dependencies, heavier on old hardware. The native rendering works, but the
  toolkit overhead is more than a minimal Rust toolkit. For a spectrum/waterfall UI, the custom
  drawing area approach works but is toolkit-specific.

**License:**
- FLTK: LGPL / GPL (check exact terms for the Rust bindings).
- GTK: LGPL.
- Qt: GPL/LGPL for open source; commercial for closed-source (Qt's licensing is complex and version-
  dependent — verify current terms).

**Maturity / stability:** The underlying toolkits (FLTK, GTK, Qt) are mature. The Rust bindings vary:
`gtk4-rs` is relatively mature; `fltk-rs` is less idiomatic; Qt bindings carry a C++ bridge.

**Platform story:** Windows + Linux (native). Native look-and-feel is a plus. But the heaviness and
the C/C++ bridge surface are the downsides.

**Widget richness:**
- FLTK: dated but functional. Covers sliders, text entry, buttons, etc. Lacks modern niceties.
- GTK: rich widget set, covers the app's needs. Docking via GTK is possible but not as turnkey.
- Qt: rich widget set, docking (Qt's docking is well-known — used by GQRX, sdrangel), covers the
  app's needs fully.

**Rust integration quality:**
- FLTK: less idiomatic Rust bindings; the C++ nature shows through.
- GTK: `gtk4-rs` is decent; `relm4` adds an Elm-like reactive layer on top.
- Qt: C++ bridge — the Rust side is less seamless than a pure-Rust toolkit.

**Risks:**
1. **Heavier dependencies** — GTK/Qt pull in a lot; FLTK is lighter.
2. **More C/C++ bridge surface** — GTK/Qt especially; more ABI/dylib concerns, more build complexity.
3. **Heavier on old hardware** — more than a minimal Rust toolkit.
4. **For the waterfall:** a custom drawing area in a native toolkit is doable but toolkit-specific;
   the GPU-texture ergonomics of slint/femtovg or egui/epaint are more directly suited to a
  频繁-redrawn large region.
5. **Qt licensing** — GPL/LGPL/commercial complexity; for a closed-source app, Qt's commercial
   license may be needed.

**Verdict:** **Drop as primary for the low-end target.** Native-toolkit bindings carry heavier
dependencies, a larger C/C++ bridge surface, and more overhead on old hardware than a minimal Rust
toolkit. FLTK is the lightest native option and works on old hardware — it is the lightest native
fallback if everything else fails. But for this project, the trade-offs (deps, bridge surface, older
hardware perf, dated widget set for FLTK) weigh against them as the primary choice. Not recommended as
primary. Note FLTK as the lightest native fallback if all Rust-toolkit options fail.

---

## 4.8 Comparison summary

| Criterion | slint (1.19.x) | egui + eframe + egui_glow | iced (0.14) | Makepad | gpui | Tauri | FLTK / GTK / Qt |
|---|---|---|---|---|---|---|---|
| **Rendering approach** | Declarative `.slint`; own renderers: femtovg (GLES 2.0) + skia + **genuine CPU software renderer** | Immediate-mode; `epaint` + wgpu (default) or glow (GL 2.1+) | Elm-architecture reactive; iced-wgpu (default) or tiny-skia (CPU) | Own renderer (Makepad Renderer, GPU + fallback) + Makepad Language DSL | GPU-focused immediate-mode-ish | System webview (WebKitGTK/Edge WebView2/Safari) + Canvas/WebGL for waterfall | Native toolkit rendering (GTK GSK / Qt / FLTK) |
| **Genuine CPU software renderer?** | **Yes — first-class, default, proven (Pi Pico 264 KB)** | **No** — glow is a GPU path; no software fallback | **Yes — tiny-skia**, but 100–300% slower than Skia on ARM + dense-text memset perf issue | Yes (own renderer fallback), but less battle-tested | Unlikely / unclear | No (browser renders) | Varies (FLTK light; GTK/Qt heavier) |
| **Low-GPU-barrier GPU path** | **femtovg / GLES 2.0** — low bar; runs on old Intel Linux (Mesa GLES) + Pi (vc4/v3d GLES) + modern | glow (GL 2.1+) — low bar for old Intel; **but no auto wgpu→glow fallback**, must choose explicitly | iced-wgpu (same wgpu limits as egui) — fails on target; tiny-skia is the software path | Own renderer; designed for low-end; concrete story on old Intel/Pi less documented | GPU-focused; software fallback unclear | Browser's WebGL/Canvas — works but browser overhead | Native toolkit rendering — works on old hardware but not a GPU-texture path for the waterfall |
| **Old Intel HD 2000/3000 viability** | **Software: excellent (always). femtovg/GLES: good on Linux (Mesa GLES); unverified on Windows** | **GPU: poor-moderate** (wgpu fails; glow plausible but unverified); **no software fallback** | **GPU: poor** (wgpu fails; confirmed HD 4400/DX11.1-only broken, #955); **software: good but CPU-cost caveat** | Unverified concretely; designed for low-end | Unclear; GPU-focused risks | Webview on Win10+ only; old Intel targets may be Win7/8 — **poor fit** | FLTK: good (light, old-hardware-oriented). GTK/Qt: heavy but workable |
| **Pi (3/4/5) viability** | **Best story:** explicit Pi 4 support + Pi Pico 264 KB software demo; femtovg uses vc4/v3d GLES (natural path); **no wgpu-limits bugs**; software fallback proven | **Poor today:** egui-wgpu hard-fails on Pi 4/5 (#8651); glow fallback "works" per one report but **untested**; **no software fallback** | **Weak:** same Pi 5 wgpu-hard-failure (#2552); tiny-skia would work on CPU but Pi 3/4 single-core struggles; **no documented Pi success** | Unverified; designed for embedded but no proven Pi success | No strong Pi story found | WebKitGTK on Pi OS Bookworm — works in principle but browser overhead + old-WebKitGTK risk | FLTK: light, likely works. GTK/Qt: heavier; custom drawing area for waterfall |
| **License** | **Dual: GPLv3 (OSS) / royalty-free desktop-with-attribution (closed-source desktop) / paid (embedded)** | **MIT** — no restrictions | **MIT** — no restrictions | MIT (verify) | Check current | Tauri license (check current) | FLTK: LGPL/GPL; GTK: LGPL; Qt: GPL/LGPL/commercial (complex) |
| **Maturity / stability** | **1.x stable (1.19.1)** — lowest breaking-change risk | ~0.37 — long track record but 0.x, breaking changes possible | 0.14, "experimental software," 0.x | Pre-alpha / early / niche | Early / 0.x | Mature (its domain) | Toolkits mature; Rust bindings vary |
| **Windows + Linux (Wayland/X11)** | Yes (winit); Wayland + X11 on Linux; Windows; macOS; embedded; WASM | Yes (winit + eframe) | Yes (winit) | Yes (own platform abstraction) | Likely (check) | Yes, via system webview (version-dependent on old HW) | Yes (native) |
| **Widget richness for this app** | Substantial: sliders, text input, buttons, checkboxes, radio, lists, spinboxes, native menus, dialogs, user-defined components, **custom rendering (image/canvas/CustomComponent)** — verify full coverage | Decent: sliders, text input, buttons, plots (egui plot API — good for spectrum), panels/windows, native menus via eframe; no built-in docking (but immediate-mode = custom layouts easy); **strong custom rendering via epaint** | Decent: slices, text input, buttons, SVG, custom widget via View + renderer; adequate but custom-rendering path less direct than epaint | Own widget set in Makepad Language; adequate in principle; less documented | Likely adequate (immediate-mode-ish); not verified | Unlimited (web tech) — but browser overhead | FLTK: dated but functional. GTK: rich. Qt: rich + docking (used by GQRX/sdrangel) |
| **Custom rendering ergonomics (waterfall)** | Image element + separate line plot / canvas / CustomComponent — **should be able to do it, but verify with a prototype** (single biggest risk for slint choice) | **Strong:** egui texture API + epaint mesh/image — best fallback for custom rendering if slint fails | Custom widget via View + renderer — doable but less direct than epaint | Own renderer; doable in principle; less documented | GPU-focused; unclear ergonomics for this | Canvas/WebGL in webview — works but adds browser overhead | Custom drawing area per toolkit — doable but toolkit-specific; not a GPU-texture path |
| **Rust integration quality** | **First-class:** build-time `.slint` → Rust, strong generated types, live-reload for dev | Pure Rust, immediate-mode; app owns render loop (more manual for message-channel integration, but manageable) | Pure Rust, Elm architecture (Model/Update/View); clean and reactive | Makepad Language DSL + Rust; DSL is a learning curve | GPU-focused; Rust integration quality not well-documented | Good (Tauri backend + IPC) | Varies: fltk-rs less idiomatic; gtk4-rs decent (relm4 adds Elm-like); Qt C++ bridge less seamless |
| **Ecosystem / tooling** | Growing; `.slint` tooling + live preview; 1.x stability helps | Large + active (egui is widely used); strong immediate-mode community | Decent; Elm-architecture community | Small / niche; DSL limits transferability | Small | Large (web ecosystem) | FLTK: small. GTK: decent. Qt: large (but C++ bridge) |
| **Overall verdict** | **Primary recommendation** (license + waterfall ergonomics to verify first) | **Runner-up / backup** (best if slint license or waterfall ergonomics fail; weaker Pi + no software fallback) | **Not recommended as primary** (wgpu-default fails on target HW; tiny-skia perf concerns; 0.x; Pi hard-fail) | **Not recommended as primary; interesting fallback** (low-end design intent is a strength; early/niche, DSL, viability questions) | **Not recommended as primary** (early, GPU-focused, no strong software fallback, 0.x) | **Not recommended as primary for low-end target** (webview on old HW; browser overhead); **option for modern-hardware variant** | **Not recommended as primary** (heavier deps, C/C++ bridge, heavier on old HW); **FLTK is lightest native fallback if all else fails** |

---

## 5. Recommendation: slint (1.19.x) primary

### 5.1 Why slint

slint is the only candidate that simultaneously satisfies all of the project's hard constraints:

1. **Genuine CPU software renderer as a first-class, default backend.** This is the key advantage
   for the low-end target. The software renderer runs on old Intel HD 2000/3000, on Pi, on headless
   systems, and on any system without a usable GPU — without any GPU API dependency. This is the
   guarantee that the app *will run* on the weakest target. No other candidate among the serious ones
   offers a genuine software renderer that is both first-class and well-documented for low-end use
   (iced's tiny-skia is first-class but has a CPU-cost caveat; egui has no real software fallback;
   Makepad has a fallback but is less battle-tested; gpui's is unclear).

2. **Low-GPU-barrier GPU path via femtovg / OpenGL ES 2.0.** When a GPU is available and usable,
   slint's femtovg renderer gives smooth rendering via GLES 2.0 — the low-bar GPU path. GLES 2.0 runs
   on:
   - **Old Intel Linux** via Mesa `i915` gallium GLES (Sandy/Ivy Bridge have GLES 2.0/3.0 via Mesa).
   - **Pi 4/5** via Mesa `vc4`/`v3d` GLES — the Pi's natural GPU path, and notably *not* subject to
     wgpu's hardcoded limit mismatches (slint does not take wgpu's default-limits path).
   - **Modern desktop GPUs** — GLES 2.0 is widely supported, and the optional `renderer-femtovg-wgpu`
     path reaches Metal/Vulkan/DX12 on modern hardware if desired.
   This is the "smooth path" for the waterfall on capable hardware, and it avoids the wgpu failures
   that disqualify egui/iced on the target hardware.

3. **Explicit Raspberry Pi support with a proven low-RAM software demo.** slint lists Pi 4 among its
   supported boards (https://slint.dev/supported-boards) and has a proven software demo on the Pi Pico
   with 264 KB RAM. This is concrete evidence that slint's software path is real and light — not an
   assumption. It is a strong, specific signal that slint is a sensible choice for the Pi target.
   Importantly, slint has **no Pi 4/5-specific wgpu-limits bugs** (slint does not take wgpu's default-
   limits path), which is the specific failure that egui and iced hit on Pi 4/5.

4. **1.x stable API.** Among the three main contenders (slint, egui, iced), slint is the only one at
   1.x stable. This is the lowest breaking-change risk — the project is less likely to have to
   re-implement the GUI due to a framework breakage. For a project where the GUI is a significant
   investment, this matters.

5. **Good Rust integration.** The `slint` crate compiles `.slint` files at build time into Rust code,
   generating strong types (components, properties, callbacks) that the Rust side uses via the
   generated API. This is a clean, type-safe bridge between the UI and the Rust logic. The live-reload
   workflow for development (edit `.slint`, see changes) speeds up the UI iteration. The declarative
   `.slint` + Rust logic separation maps well to this app's pattern (state in Rust, UI in `.slint`,
   bridged via the generated API).

6. **Good widget set for this app.** slint ships substantial standard widgets: sliders, text input,
   buttons, checkboxes, radio groups, lists/tables, spinboxes, native menus, dialogs, and a layout
   system. These cover the app's demodulator controls (frequency entry, gain sliders, demod mode
   selection, filter cutoffs), menus, and dialogs. The custom rendering path (image element, canvas,
   `CustomComponent`) is the hook for the spectrum scope and waterfall. *(Verification pending: see
   §5.2 and §8.)*

7. **Directly serves the project's constraints.** old Intel HD 2000/3000 (OpenGL 3.1, no Vulkan),
   Pi, low-end hardware, real-time waterfall + spectrum — slint's software-first + femtovg/GLES 2.0
   + Pi support + 1.x stability + good Rust integration + substantial widgets directly address each of
   these. No other candidate addresses all of them at once.

### 5.2 Trade-offs and what must be verified

**Trade-off 1 — Dual licensing (the big one).**
slint's dual license (GPLv3 / royalty-free desktop-with-attribution / paid embedded) is the single
most important open decision before coding the GUI. See §7 for the full treatment. The practical
bottom line:
- If RustySDR is **open-source and distributed** → GPLv3 applies; RustySDR is GPLv3; all deps must be
  GPLv3-compatible.
- If RustySDR is **closed-source and a desktop app** → the royalty-free desktop-with-attribution license
  applies; no cost, just attribution; closed-source is fine.
- If RustySDR is **embedded (e.g., a Pi-based headless SDR appliance with a UI)** → the embedded paid
  license *may* apply; confirm with slint.

This must be resolved before any GUI code is written. If the license is a deal-breaker (neither GPLv3
nor the desktop attribution license works for the project's goals), the fallback is egui (MIT).

**Trade-off 2 — Widget richness for the full app must be verified.**
slint's standard widgets cover the app's core controls (frequency entry, gain sliders, demod mode
selection, filter cutoffs, menus, dialogs). But the full app may want docking/resizable panels (the
sdrangel / SDR++ model) — verify whether slint supports the desired panel/docking model. If it does
not, a simpler fixed layout is a fine starting point and a later addition. Do not let the lack of
docking block the first version; a fixed layout with a main spectrum/waterfall area, controls around it,
and a status bar is fully functional.

**Trade-off 3 — Custom-drawing ergonomics for the waterfall + live spectrum trace must be verified.**
This is the **single most likely technical reason to switch to egui.** slint's custom rendering path
(image element, canvas, `CustomComponent`) should be able to render a scrolling waterfall (pixel buffer
→ image → display) and a live spectrum trace (line/polygon in its own plot). But the ergonomics and the actual
performance on target hardware must be verified with a minimal waterfall prototype *before* committing
to slint for the long term. Build a minimal prototype (circular FFT buffer → slint Image → display) on
real target hardware and measure. If it is smooth enough, keep slint. If not, switch to egui. See §8
for the full feasibility analysis and the fallback plan.

### 5.3 Runner-up: egui + eframe + egui_glow

If slint's license or waterfall ergonomics turn out to be deal-breakers, the runner-up is
**egui + eframe + egui_glow:**

- **License: MIT** — no restrictions. This is egui's main advantage over slint's dual license.
- **Custom rendering: strong.** egui's `epaint` is genuinely strong for custom 2D drawing. A waterfall
  can be rendered as a texture (upload pixel data to an egui texture, draw it as a mesh/image). The
  spectrum scope can be a line plot via egui's plot API or custom `epaint` drawing. This is the best
  fallback for custom rendering if slint's ergonomics are inadequate.
- **Platform story: Windows + Linux + macOS** via eframe. Solid for the primary desktop + old-Intel
  target.
- **Widget set: covers the app's needs.** Sliders, text input, buttons, plots, panels, native menus
  via eframe. No built-in docking, but immediate-mode means custom layouts are straightforward.

**Why egui is the backup, not the primary:**
- **No real software fallback.** egui has no software renderer. If the backend (wgpu or glow) fails,
  egui cannot render. On old Intel Windows (femtovg unverified, glow plausible but unverified) and on
  Pi without a working GLES context, this is a fundamental gap compared to slint's genuine software
  fallback.
- **Weak Pi story.** egui-wgpu hard-fails on Pi 4/5 (https://github.com/emilk/egui/issues/8651).
  The glow fallback "works" per one report but is untested on Pi. There is no strong embedded/Pi
  success story for egui.
- **0.x stability.** Breaking changes possible.

For the primary desktop + old-Intel target, egui + glow is a solid backup. For a project that
explicitly targets old hardware + Pi + graceful software fallback, these weaknesses disqualify egui as
the primary — but they are acceptable for a backup if slint's license or waterfall ergonomics fail.

### 5.4 Not-recommended-as-primary summary

- **iced (0.14):** wgpu-default fails on target hardware (confirmed for HD 4400/DX11.1-only in
  https://github.com/iced-rs/iced/issues/955; same class of problem for HD 2000/3000). Using iced
  would require forcing a non-wgpu backend (tiny-skia or GL) and verifying it on all targets — extra
  risk and extra verification. tiny-skia's CPU perf (100–300% slower than Skia on ARM + the dense-text
  memset issue, https://github.com/iced-rs/iced/issues/3368) is a concern for a spectrum/waterfall UI
  with lots of labels. Same Pi 4/5 wgpu-hard-failure as egui (#2552). 0.x / "experimental software."
  **Not recommended as primary.** (iced's Elm architecture and MIT license are attractive in
  principle, but the hardware-fit problems are too significant.)

- **Makepad:** Low-end/embedded design intent is a genuine strength and aligns with this project's
  goals. But early/niche status, the Makepad Language DSL (learning curve, smaller ecosystem, less
  transferable knowledge), and long-term viability questions make it a risky primary choice. **Not
  recommended as primary; note as an interesting option if slint fails and egui is also unacceptable.**

- **gpui:** Early, GPU-focused, no strong software fallback for old Intel / Pi (GPU-focused toolkits
  tend to assume a usable GPU), 0.x, smaller ecosystem. **Not recommended as primary.**

- **Tauri:** System-webview dependency (version varies on old hardware; Edge WebView2 is Windows 10+
  only, old Intel targets may be Windows 7/8) + browser overhead for a real-time waterfall. **Not
  recommended as primary for the low-end target.** Note: Tauri is a viable option for a "nice UI on
  modern hardware" variant if the project ever wants a web-tech UI on modern hardware.

- **Native-toolkit bindings (FLTK / GTK / Qt):** Heavier dependencies, larger C/C++ bridge surface,
  heavier on old hardware than a minimal Rust toolkit. FLTK is the lightest native option and works on
  old hardware — it is the **lightest native fallback if everything else fails**. But for this project,
  the trade-offs (deps, bridge surface, older-hardware perf, dated widget set for FLTK, Qt licensing
  complexity) weigh against them as the primary choice. **Not recommended as primary.** Note FLTK as
  the lightest native fallback.

---

## 6. Backend / deployment strategy

### 6.1 Software renderer first, GPU second

**Default deployment posture: slint's software renderer (CPU) is the guaranteed-working baseline.**
It runs on all targets — old Intel HD 2000/3000, Pi, headless, no-GPU — without any GPU API
dependency. This is the safest path and the one that maximizes hardware coverage. Accept that on old
Intel and Pi, the UI will be CPU-rendered and should be designed to be lightweight: don't overdraw,
don't animate heavily, keep the UI simple, and keep the waterfall modest in resolution and refresh on
the CPU path.

**Why software-first:**
- It is the guarantee that the app *will run* on the weakest target. No other choice gives this
  guarantee across all targets.
- It is the fallback for the GPU path when the GPU path is unavailable or unverified (e.g., old-Intel-
  Windows, where femtovg is unverified).
- It is the path for headless / CI / offscreen use (e.g., a headless SDR appliance that renders to a
  framebuffer, or CI tests that run without a display).
- It keeps the initial implementation simple: start with the software renderer, verify the app works on
  all targets, then add the GPU path for targets that can use it.

### 6.2 GPU acceleration where available

On hardware with a usable GPU, enable slint's femtovg GPU backend for smoother rendering — especially
for the waterfall, which is the most graphically intensive part.

**femtovg on OpenGL ES 2.0 is the low-GPU-barrier path:**
- **Modern desktop:** femtovg via GLES 2.0 (or the `renderer-femtovg-wgpu` path for Metal/Vulkan/DX12
  if desired). GPU handles the rendering; the waterfall is smooth.
- **Linux 2010 Core i (Ironlake):** software renderer; femtovg untested, deferred. The hardware
  does offer what it asks for ([§6.7](#67-gpu-research-2026-12-05)).
- **Linux old Intel (Sandy/Ivy Bridge):** femtovg via Mesa GLES (the `crocus` driver, per
  [§6.7](#67-gpu-research-2026-12-05)) — this is the plausible fast GPU path on Linux old Intel. The
  bar is meaningfully lower than wgpu's GL 3.3 requirement.
- **Pi 4/5:** femtovg via Mesa `vc4`/`v3d` GLES — the Pi's natural GPU path. No wgpu-limits bugs.
  This is the smooth path for the waterfall on Pi 4/5.
- **Pi 2/3/Zero (older ARM):** the CPU is the constraint; software renderer or lightweight GLES, but
  expect lower performance. Software may be the safer choice on Pi 3/Zero.

### 6.3 femtovg on old-Intel-Windows is unverified

**Treat the software renderer as the baseline for the waterfall on old-Intel-Windows until tested.**
femtovg on Windows uses OpenGL/EGL. Intel HD 2000/3000 on Windows has OpenGL 3.1 (Sandy) / 3.3 (Ivy)
via the Intel driver — which *should* satisfy femtovg's GLES 2.0 requirements in principle (GLES 2.0
is a subset of desktop GL 3.1/3.3), but the actual path on Windows (ANGLE? direct OpenGL? EGL?) and
the Intel driver's reliability are not confirmed in the public research. No GitHub issue or test report
was found confirming femtovg works on old-Intel-Windows.

On 2010 Core i (Ironlake) no Windows 10 Intel driver was found, so plan on the software renderer.

**Plan:**
- Treat the software renderer as the baseline for the waterfall on old-Intel-Windows.
- Plan to test femtovg on real old-Intel-Windows hardware, or accept the software baseline if testing
  is not possible.
- If femtovg works on old-Intel-Windows, great — the waterfall is smoother. If not, the software
  renderer is the fallback, and the waterfall should be designed to run acceptably on the CPU path
  (modest resolution, modest refresh).

### 6.4 Backend selection / auto-detection

The app should detect GPU capabilities at startup and choose the backend automatically. Do not require
the user to configure this manually.

**Not built, and not automatic in `slint` on Linux:** see [§6.7](#67-gpu-research-2026-12-05).

**Proposed detection logic (to document + implement):**

1. **Try femtovg (GLES 2.0) first** — attempt to create a femtovg/GLES context. If it succeeds, use
   the GPU backend.
2. **If femtovg fails** (no GLES context, OpenGL not available, or the context creation fails), fall
   back to the **software renderer**.
3. **Never hard-fail** — the app must always render, even if only via software. The user should not see
   "no GPU available, app cannot start." The app should start with the software renderer and log that
   the GPU path was not available.

**Configuration:**
- The backend can be selected via an environment variable (e.g., `SLINT_BACKEND=software` or
  `SLINT_BACKEND=femtovg`) for testing and for users who want to force a specific backend. But the
  default should be auto-detection.
- On Linux, the Mesa GLES libraries must be available for the femtovg path. This is typically the case
  on Linux desktop and Pi OS (Mesa is installed), but on a minimal install it may not be. The auto-
  detection handles this: if Mesa GLES is not available, fall back to software.

**Document the detection logic in the code** (a comment or a small diagnostic log at startup: "GPU
backend: femtovg (GLES 2.0) / software (fallback)"). This feeds the `gpu_backend` field in the logging
schema (per `LOGGING_PLAN.md` §4, domain-specific fields).

### 6.5 Raspberry Pi specifics

- **Pi 4/5:** vc4/v3d GPUs that support OpenGL ES via Mesa. slint's femtovg should work via GLES on
  Pi 4/5. This is the smooth path for the waterfall on Pi 4/5.
- **Pi 3:** weaker — software renderer or GLES, but expect lower performance. The Pi 3's single-core-
  limited Cortex-A53 is the constraint for CPU work (pixel buffer prep). Test on real Pi hardware.
- **Pi 2 / Zero:** software renderer is the safe path. Expect low performance; design the UI to degrade
  gracefully (lower refresh, lower resolution).
- **Design for the Pi to be slower** — lower refresh targets, lighter UI, modest waterfall resolution.
  Do not promise 30 Hz at high resolution on a Pi. The waterfall on a Pi should be one waterfall, modest
  size, and the refresh rate should be whatever the hardware sustains.

### 6.6 Wayland / X11 / platform integration

slint supports Wayland and X11 on Linux (via winit). For a kiosk/fullscreen SDR app, consider:

- **Window geometry:** fullscreen (borderless) vs. windowed vs. maximized. slint's window
  customization should cover this. For a kiosk appliance, fullscreen with no decorations is the likely
  desire.
- **DPI scaling:** on HiDPI displays (modern laptops, Pi 4/5 with a high-DPI display), slint should
  handle DPI scaling. Verify it works well; if not, a manual scale factor is a fallback.
- **Keyboard focus:** for keyboard shortcuts and kiosk mode, keyboard focus must work. slint's focus
  model should cover this; verify.
- **Window decorations:** for a kiosk app, no decorations (borderless fullscreen). For a normal app,
  standard decorations. slint's window customization should cover both.
- **Wayland specifics:** slint uses winit, which handles Wayland at runtime. No framework choice forces
  a windowing system. If a specific Wayland compositor behavior is a problem (e.g., a kiosk compositor
  that behaves oddly), that is a compositor-specific issue, not a framework issue.

**DRM-KMS direct-to-display (headless SDR appliance):** if a headless SDR appliance ever wants to
render directly to a display via DRM-KMS (e.g., a Pi with a display and no windowing system), that is
a separate, later concern. slint's embedded platform abstraction may support it, but it is out of scope
for the first version. Note it as a future concern only.

### 6.7 GPU research (2026-12-05)

Asked for by the user. The detail is in [GPU_RESEARCH.md](GPU_RESEARCH.md). Nothing here has been
built or run. "Read" means read in `slint` 1.19.1's
source or a primary page by a research agent; "reported" means a search summary or a user's report;
"judgement" is ours.

**The 2010 laptop's graphics** (the user's `glxinfo`; this is the firm evidence): Intel Ironlake,
Mesa 25.2.8, accelerated, OpenGL 2.1 and OpenGL ES 2.0, GLSL ES 1.00.

**Renderers** (read):

- `renderer-femtovg` asks for OpenGL ES 2.0 and uses version 100 shaders, which that laptop
  offers. It is the one candidate.
- `renderer-femtovg-wgpu` in practice needs Vulkan on Linux (judgement), which Ironlake lacks.
- `renderer-skia` is heavier to build; without a prebuilt binary it needs LLVM.

**What would catch us out** (read unless marked):

- Compiling femtovg in beside the software renderer makes femtovg the default everywhere. Software
  would have to be chosen in code until femtovg has been measured.
- On Linux there is no fallback if the OpenGL context cannot be made: the event loop ends with an
  error, and some driver faults panic. Falling back means probing first or relaunching with
  `winit-software` (judgement).
- Mesa can silently draw in software (`llvmpipe`); `slint` does not check. We would have to read
  `GL_RENDERER` and switch away. Reported once on Ironlake after a Mesa update:
  [Launchpad 2120238](https://bugs.launchpad.net/ubuntu/+source/mesa/+bug/2120238).
- femtovg makes a new texture for every changed `from_rgb8` image, so switching renderer alone
  would upload both pictures whole, 30 times a second.
- Images larger than the GPU's texture limit draw black
  ([slint 11785](https://github.com/slint-ui/slint/issues/11785)). The limit is reported as 4096 on
  the Pi; our pictures are already capped at 4096 pixels a side.
- `--measure` prints "slint software" as fixed text.

**Design for real GPU drawing** (judgement, following what SDRangel and CubicSDR do):

1. Keep one waterfall texture of 8-bit levels (`LUMINANCE`) and upload only the new row with
   `glTexSubImage2D`; draw it as two quads split at the newest row.
2. Apply floor, range and colour map in the fragment shader with a 256-entry colour texture.
3. Reduce bins to pixels on the processor by taking the maximum, so narrow peaks survive.
4. Draw into a texture of our own and show it in `slint` with `BorrowedOpenGLTexture`, saving and
   restoring the OpenGL state. Text, axes and the marker stay in `slint`.
5. Keep the present drawing for the software renderer, which has no hook for any of this.

**Windows on Ironlake:** no Windows 10 graphics driver from Intel was found, and Microsoft's OpenGL
compatibility pack needs DirectX 12. ANGLE might work (judgement, untested). Plan on software.

Sources: [slint 1.19.1](https://github.com/slint-ui/slint/tree/v1.19.1),
[its OpenGL texture example](https://github.com/slint-ui/slint/tree/v1.19.1/examples/opengl_texture),
[SDRangel](https://github.com/f4exb/sdrangel),
[CubicSDR](https://github.com/cjcliffe/CubicSDR),
[Mesa's V3D page](https://docs.mesa3d.org/drivers/v3d.html).

---

## 7. Licensing decision — slint

**This decision has been made: open-source, GPLv3.** RustySDR is GPL-3.0-only and takes slint's
GPLv3 option. See §7.3 for the decision and the dependency-compatibility audit.

### 7.1 slint's licensing model (as of 1.19.x)

slint is dual-licensed (https://slint.dev, https://slint.dev/pricing, https://github.com/slint-ui/slint):

| License path | When it applies | Cost | Implication |
|---|---|---|---|
| **GPLv3** | Open-source use on any platform, including embedded | Free | If RustySDR uses GPLv3 slint and is distributed, RustySDR is GPLv3. All deps must be GPLv3-compatible (or GPLv3 themselves). Your own code can be under a permissive license, but the distributed work as a whole is GPLv3. |
| **Royalty-free desktop-with-attribution** | Closed-source desktop/mobile/web applications | Free ( Attribution required — AboutSlint widget or badge) | Closed-source is fine on desktop. No cost. Attribution required. |
| **Commercial / paid** | Closed-source embedded products | Paid (per slint pricing) | If RustySDR is a closed-source embedded product (e.g., a Pi-based headless SDR appliance sold as a product), this path may apply. Confirm with slint. |

Note: your own code can stay under a permissive license (MIT/Apache-2.0); forks choose their own
slint license (per the slint README). The license question is about which slint license applies to the
distributed work, not about what license your own code uses.

### 7.2 What this means for RustySDR

The choice of slint license path determines the project's overall license, not just the GUI:

- **If RustySDR is open-source and distributed** → the GPLv3 option applies. RustySDR is GPLv3. All
  deps must be compatible with GPLv3 (or be GPLv3 themselves). Most of the project's intended deps are
  compatible: `realfft`/`rustfft` (MIT/Apache-2.0), `rubato` (MIT/Apache-2.0), `cpal` (MIT/Apache-2.0),
  `ringbuf` (MIT/Apache-2.0), `tracing` (MIT/Apache-2.0), `flume` (Apache-2.0), `num-complex`
  (Apache-2.0 / UNLICENSE), `hound` (MIT), `thiserror` (MIT/Apache-2.0), `miette` (Apache-2.0). Verify
  each dep's license for GPLv3 compatibility before committing. *(Per `CLAUDE.md` dependency policy,
  verify all deps' licenses before adding them.)*

- **If RustySDR is closed-source and a desktop application** → the royalty-free desktop-with-attribution
  option applies. No cost, just attribution (an AboutSlint widget or a badge). Closed-source is fine on
  desktop. Other deps must be compatible with this use — most permissive-license deps are fine under the
  royalty-free desktop license (the attribution requirement is about slint, not about the other deps).

- **If RustySDR is embedded (e.g., a Pi-based headless SDR appliance with a UI, sold as a product)** →
  the embedded paid license *may* apply. Confirm with slint (https://slint.dev/pricing). If the
  appliance is open-source, the GPLv3 path applies instead. If it is closed-source and embedded, the
  paid license may be required.

### 7.3 The decision — **made: open-source, GPLv3**

**RustySDR is open-source and distributed as a whole → the GPLv3 path applies.** The project license
is **GPL-3.0-only**, declared in `Cargo.toml` with the full canonical text in `LICENSE`.

This decision affects the whole project's license, not just slint:
- **GPLv3** → the whole project is GPLv3; all deps must be GPLv3-compatible. ✅ **this is the path taken**
- **Closed-source desktop attribution** → slint is free with attribution; other deps must be compatible
  with that use (most permissive-license deps are fine); the project stays closed-source. *(not used)*
- **Embedded paid** → confirm with slint; may require a paid license. *(not used — the GPLv3 path
  covers open-source embedded use, which is the Pi-appliance case we care about)*

**What was done:**

1. **Distribution model decided:** open-source. `Cargo.toml` declares `license = "GPL-3.0-only"`; the
   canonical GPLv3 text is in `LICENSE`.
2. **Dependency compatibility verified.** The full planned dependency set was resolved with Cargo and
   audited with `cargo deny check` against `deny.toml`. Result: every crate in the tree is
   permissively licensed (MIT / Apache-2.0 / BSD-2/3-Clause / ISC / Zlib / 0BSD / Unlicense /
   Unicode-3.0 / CC0-1.0 / BSL-1.0), except slint and the `i-slint-*` crates, which we take under
   **GPL-3.0-only**. `GPL-2.0-only` is incompatible with GPLv3 and is not present. The audit passes
   both for the default feature set and for slint with *all* features enabled (skia, wgpu, qt,
   linuxkms backends), so no renderer choice can break the license.
3. **Runtime system libraries checked too** (linked at runtime, not vendored):

   | Library | License | GPLv3-compatible? |
   |---|---|---|
   | ALSA (`libasound`) | LGPL-2.1-or-later | Yes |
   | PulseAudio (`libpulse`) | LGPL-2.1-or-later | Yes |
   | PipeWire (`libpipewire`) | LGPL-2.1-or-later | Yes |
   | JACK (`libjack`) | LGPL-2.1-or-later | Yes |
   | librtlsdr | GPL-2.0-or-later | Yes (`-or-later` permits GPLv3) |
   | libhackrf | GPL-2.0-or-later | Yes (`-or-later` permits GPLv3) |
   | SoapySDR | BSL-1.0 | Yes (permissive) |
   | `soapysdr` crate | Apache-2.0 OR BSL-1.0 | Yes |

4. **Enforcement is mechanical, not by convention.** `deny.toml` configures `cargo deny` with an
   allow-list of GPLv3-compatible licenses; `cargo deny check` is part of the pre-commit gate
   (`CLAUDE.md` §2). A dependency that would break GPLv3 compatibility fails the check.
5. **The rest of the codebase was updated** to record the decision: `CLAUDE.md` §13.1, `GUI_PLAN.md` §7,
   `LOGGING_PLAN.md` §10, and `README.md`.

**Consequence to keep in mind:** the distributed binary is GPLv3, so anyone redistributing it must
also offer the corresponding source under GPLv3. That is the accepted cost of using slint's GPLv3
option, and it is the correct trade for an open-source SDR.

### 7.4 Alternative if the license is a deal-breaker

If neither GPLv3 nor the desktop attribution license works for the project's goals (e.g., the project
must be closed-source but the attribution requirement is unacceptable, or the project is embedded and
the paid license is not affordable — unlikely for a hobby project, but possible), the practical fallback
is **egui + eframe + egui_glow (MIT, no licensing restrictions).**

The trade-offs of switching to egui:
- **Weaker Pi story** — egui-wgpu hard-fails on Pi 4/5; glow fallback untested; no strong embedded/Pi
  story.
- **No software fallback** — if the glow backend fails, egui cannot render.
- **0.x stability** — breaking changes possible.
- **But:** for the primary desktop + old-Intel target, egui + glow is a solid path, and the MIT license
  removes the licensing constraint entirely.

A licensing deal-breaker justifies the switch to egui. The project's explicit low-end/Pi targets make
egui a weaker fit than slint in the hardware dimension, but if the license is the blocker, the
hardware-fit trade-off is acceptable — especially since the primary desktop + old-Intel target is still
well-served by egui + glow, and the Pi target can be a "best effort" under egui.

---

## 8. Waterfall rendering — feasibility and approach

**As built (2026-12-05):** the plot and the waterfall are both RGB pixel buffers drawn in plain
Rust (`ui/src/spectrum.rs`) and shown as `slint` images; see "Step 7d as built" in
[DSP_ARCH_DECISIONS.md](DSP_ARCH_DECISIONS.md). What follows is the planning that led there.

### 8.1 What a waterfall is

A waterfall is a scrolling spectrogram: a 2D image where:
- The **horizontal axis** is frequency (one column per frequency bin, or a decimated set of columns).
- The **vertical axis** is time (newest at the bottom or top; older slices scroll up or down).
- Each **row** (or column, depending on scroll direction) is a spectrum magnitude slice from an FFT.

New spectrum slices arrive continuously (e.g., every FFT frame, at ~30 Hz) and push older slices up,
creating the scrolling "waterfall" effect. The waterfall is the scrolling history of the spectrum — it
shows how the spectrum has evolved over time.

In this project, the waterfall is fed by the spectrum sink (per `ARCH_PLAN.md` §4.4 / §6): the FFT
produces `Vec<f32>` magnitude/power per bin, and the waterfall sink maintains a circular buffer of FFT
frames (rows). The GUI renders the latest row + the history.

### 8.2 Feasibility assessment

**Rendering a scrolling waterfall is feasible on the target hardware with slint, with the right
approach.** The waterfall is the most graphically intensive part of the UI; everything else (controls,
text, status) is cheap. The challenge is doing it smoothly at the target rate on low-end hardware
without burning CPU or GPU.

The approach must work on two very different backends:
- **GPU path (femtovg/GLES):** upload the pixel buffer as a GPU texture; the GPU handles the display.
  This is the smooth path on capable hardware.
- **CPU path (software renderer):** slint rasterizes the pixel buffer as a CPU image. This is fine at
  modest resolution and refresh, but bounded by CPU × resolution × refresh on weak hardware.

The CPU cost is dominated by two things:
1. **Preparing the pixel buffer** — taking the circular buffer of FFT frames and producing a pixel
   buffer (one row per FFT slice, one column per frequency bin, quantized for color mapping). This is
   a memcpy-like operation + a color mapping (palette lookup). Cheap relative to the FFT.
2. **Rendering the pixel buffer** — on the GPU path, the GPU handles this (cheap). On the CPU path,
   slint rasterizes the image to the framebuffer (CPU cost proportional to pixel count × refresh).

For a waterfall at, say, 800×400 pixels, 30 Hz:
- Pixel buffer: 800 × 400 = 320,000 pixels. RGBA = ~1.28 MB per frame. RGB8 = ~960 KB. A palette-
  indexed image (e.g., 8-bit indices into a color LUT) = ~320 KB per frame.
- At 30 Hz: ~40 MB/s of RGBA pixel buffer throughput, or ~28.8 MB/s of RGB8, or ~9.6 MB/s of indexed.
  This is feasible on an old Intel HD 2000/3000 CPU for a *single* waterfall, but tight if there are
  multiple waterfalls or higher resolution.

**The waterfall is feasible. The question is how smooth it is on each hardware tier, and what
resolution/refresh are realistic.** See §8.4 for honest performance expectations.

### 8.3 Recommended approach — texture-based rendering with slint

**Data flow:**

1. **Circular buffer of FFT frames (waterfall history) in CPU memory.** The spectrum sink produces
   `Vec<f32>` magnitude/power per bin per frame. The waterfall sink maintains a circular buffer of
   these frames in CPU memory. Size it to the desired visible history (e.g., 256–1024 rows, depending
   on target hardware and desired scroll duration). Each new FFT frame appends to the buffer (overwriting
   the oldest if full).

2. **Pixel buffer preparation.** Each new FFT frame (or every N frames, to throttle) is converted to a
   pixel buffer:
   - One row per FFT slice (or one column, depending on scroll direction).
   - One pixel column per frequency bin (or a decimated set, e.g., every 2nd or 4th bin, to reduce
     width if the FFT is large).
   - Quantized to 8-bit or 16-bit for color mapping.
   - Color-mapped via a palette (LUT) — see §8.3.4.

   The pixel buffer is a contiguous block of memory (e.g., `Vec<u8>` for RGB8, or `Vec<u16>` for a
   palette index, or `Vec<u32>` for RGBA). The preparation is: for each bin, look up the magnitude in
   the palette LUT, write the resulting color (or index) to the pixel buffer at the right row/column.

3. **Render the waterfall as a single image/texture in slint.**
   - Map the circular buffer to a pixel buffer.
   - Upload the pixel buffer to a slint `Image` element (or a canvas / `CustomComponent` that displays
     the image).
   - On each new frame (or every N frames), update the image. slint marks it dirty and re-renders.

4. **GPU path (femtovg/GLES):** slint uploads the pixel buffer as a GPU texture and blits it. The GPU
   handles the texture display; the CPU only prepares the pixel buffer (cheap). This is the smooth path.

5. **CPU/software path:** slint rasterizes the pixel buffer as a CPU image. This is fine at modest
   resolution and refresh, but bounded by CPU × resolution × refresh.

**Why this shape:**
- It maps cleanly to both backends.
- It is the efficient GPU pattern (texture upload + blit — the cheap pattern for a frequently-redrawn
  large region).
- It isolates the waterfall element so the rest of the UI is not redrawn unnecessarily. slint's
  retained-mode component tree should help here: updating one Image element should not redraw the entire
  UI. (Verify this behavior — if slint redraws the entire window on every waterfall update, the cost is
  higher; design accordingly.)

**Redraw strategy:**
- Don't redraw the entire waterfall UI on every frame if you don't have to.
- The cleanest approach: update the Image element's source pixel buffer and let slint mark it dirty.
- If slint's rendering is smart about partial updates (only re-rendering the dirty region), great. If
  not, the cost is the texture/image re-upload, which is the same as the pixel buffer preparation.
- Keep the waterfall element isolated (its own component) so the rest of the UI isn't redrawn
  unnecessarily.

**Spectrum scope (live FFT plot):**
- The spectrum scope is a simpler 2D line/area plot (magnitude vs. frequency) and is much cheaper than
  the waterfall — it is just a line plot updated at ~30 Hz.
- Render it as a slint custom drawing or a simple polygon/path. CPU cost is low. On any target hardware,
  a live spectrum scope at 30 Hz is feasible.
- The spectrum scope is a separate plot above the waterfall, sharing its frequency axis (see §9). It
  is a line with a filled area underneath, redrawn on its own, so a new row does not force the plot to
  redraw (and a new trace does not force the waterfall image to).

**Double-buffering for the waterfall:**
- The DSP writes a new row; the GUI reads the previous row. Avoids locking the render path.
- Per `ARCH_PLAN.md` §6: "Double buffering for waterfall: DSP writes a new row, GUI reads the previous
  row." The GUI reads a snapshot of the circular buffer (or the latest row + history) without blocking
  the DSP.

### 8.3.4 Color mapping

Map spectrum magnitude (dB) to a color via a palette. The palette is a lookup table (LUT) indexed by
the quantized magnitude.

- **Palette options:** a fixed set of presets, taken from what other SDR programs use — Blue to
  yellow (first, and what `default` means), Heat, Grey, Green, Red, amber, green, Viridis, Turbo,
  Amber, Night red, Molten. The config's `color_map` picks one by name; an unknown name falls back to
  the first. No custom palettes and no colour-map editor: the presets cover the range and keep the
  config simple.
- **Pre-compute the palette as a LUT.** Applying the palette to a pixel buffer is a simple lookup:
  for each bin, look up the magnitude in the LUT and write the resulting color. Cheap.
- **Quantization:** the FFT produces `f32` magnitude/power. Quantize to a range (e.g., 0–255 for an
  8-bit palette index, or 0–65535 for a 16-bit palette index). The quantization range should be
  configurable (e.g., a "range" or "gain" control for the waterfall display, like a spectrum scope's
  range control). The tuned frequency / peak should be visible relative to the range.

### 8.4 Honest performance expectations

These are *inferences* from slint's rendering model + the general waterfall problem + what is known
about femtovg/GLES and slint's software renderer. They are not measured results — the project must
measure on real hardware. Do not assume; measure.

| Hardware tier | Backend | Realistic waterfall target | Spectrum scope | Notes |
|---|---|---|---|---|
| **Modern desktop (GPU, femtovg)** | femtovg (GLES 2.0 or wgpu) | **800×400–1200×600 at 30 Hz comfortable.** 2 waterfalls is fine. | 30 Hz fine. | GPU handles rendering; CPU only prepares pixel buffers. The bottleneck is more likely the FFT/DSP than the rendering. UI responsive. |
| **Pi 4/5 (femtovg/GLES)** | femtovg via Mesa vc4/v3d GLES | **600×300–800×400 at 20–30 Hz achievable.** | 30 Hz fine. | Pi's CPU is the constraint for pixel buffer prep; the GPU handles display. Test on real hardware. Single waterfall, modest size. |
| **Pi 4/5 (software)** | slint software renderer | **600×300 at 10–20 Hz.** Degrade gracefully. | 30 Hz fine (line plot is cheap). | CPU-bound; the waterfall is the cost. Lower refresh / lower resolution on weaker hardware. |
| **Pi 3 (software/GLES)** | software or GLES | **Lower than Pi 4/5.** Expect worse — lower resolution, lower refresh. | 30 Hz fine (line plot is cheap, but CPU is constrained). | Pi 3's single-core-limited Cortex-A53 is the constraint. Design the UI to degrade gracefully. |
| **Old Intel HD 2000/3000 (software)** | slint software renderer | **600×300 at 15–25 Hz realistic.** One waterfall, modest size. Don't overpromise. | 30 Hz fine. | CPU-limited. An old Core i3/i5/i7 (1st/2nd gen) at ~2.0–3.0 GHz with limited IPC. A single waterfall at modest resolution is feasible; high resolution / high refresh is not. |
| **Old Intel HD 2000/3000 (femtovg, if it works)** | femtovg (if verified on Windows) | **Better than software, but unverified.** Treat software as baseline until tested. | 30 Hz fine. | femtovg on old-Intel-Windows is unverified. If it works, the waterfall is smoother. If not, software is the fallback. |

**Frame budget:**
- The GUI should not consume more than ~15–25% of CPU on modern hardware at idle (no waterfall update)
  and should stay within budget during waterfall updates on target hardware.
- If the waterfall pushes CPU to 100% on target hardware, it is too heavy — reduce resolution and/or
  refresh.
- The waterfall is the rate-limiting element; everything else (controls, text, status) is cheap and
  should not be the budget concern.

**What "smooth" means in practice on target hardware:**
- On modern hardware: 30 Hz waterfall at 800×400–1200×600 is smooth.
- On Pi 4/5 with femtovg: 20–30 Hz at 600×300–800×400 is achievable.
- On old Intel with software: 15–25 Hz at 600×300 is realistic. This may not look "smooth" by modern
  standards (30 Hz at high res), but it is functional and respects the hardware. The app should not
  promise more than the hardware can deliver.

**Design for graceful degradation:**
- On weak hardware, the waterfall should run at a lower resolution and/or lower refresh rather than
  burning CPU at 100%.
- The app can detect the backend (software vs. GPU) and adjust the waterfall resolution/refresh
  accordingly — e.g., use a higher resolution/refresh on GPU, a lower one on software. This is a
  reasonable adaptive behavior.
- The user should be able to override the resolution/refresh if desired (a setting), but the default
  should be adaptive.

### 8.5 If slint can't do the waterfall well — the "switch to egui" scenario

**If slint's custom rendering (CustomComponent / canvas / Image) can't do a smooth scrolling waterfall,
the fallback is egui + eframe + egui_glow.**

- **egui's epaint** can render a waterfall as a texture: upload pixel data to an egui texture, draw it
  as a mesh/image. egui's texture API + epaint mesh/image is the right pattern. egui is immediate-mode,
  so the app owns the render loop and can update the texture every frame. This is the best fallback for
  custom rendering — egui's epaint is genuinely strong here, and it is the reason egui is the runner-up.
- **The tradeoff:** egui has no software fallback (if the glow backend fails, egui cannot render), and
  the Pi story is weaker (wgpu hard-fails on Pi 4/5; glow untested). But for the primary desktop + old-
  Intel target, egui + glow is a solid backup.
- **If switching to egui,** the app's render loop + message-channel + custom rendering (epaint) need to
  be re-implemented. Keep the message-channel architecture backend-agnostic where possible to ease a
  switch. The DSP → waterfall-data path (circular buffer → pixel buffer) is backend-agnostic and can be
  reused; only the rendering (slint Image → egui texture) and the render loop change.

**Verify slint's waterfall capability before committing.** Build a minimal waterfall prototype in slint
(circular buffer → Image → display) on the target hardware and measure. If it is smooth enough, keep
slint. If not, switch to egui. This is the single most important technical verification before locking
in the framework. See §12 (open questions / risks).

### 8.6 Spectrum scope + waterfall together

The spectrum scope (live FFT line plot) and the waterfall (scrolling history) are related but separate:
- The **waterfall** is the history — a scrolling spectrogram of past FFT slices.
- The **spectrum scope** is the current slice — the latest FFT as a line/area plot.

They share the FFT data. **Decided 2026-12-02:** the spectrum scope is a separate plot above the
waterfall, on the same frequency axis, with a fixed split of about one third and two thirds. (The
earlier recommendation was an overlay on the waterfall; it was reversed because two widgets redraw
independently, which is cheaper on the software renderer, and the arrangement is the one the other
receivers use.) The user sees the current spectrum and the history at the same time, and a single
vertical line at the tuned frequency runs through both.

See §9 for the full visualization design.

---

## 9. Visualization design — what the GUI shows

### 9.1 Primary visualization — spectrum plot above a waterfall

The recommended primary visualization is:

- **Waterfall (scrolling spectrogram):** the main visual. Horizontal axis = frequency; vertical axis =
  time (newest at the top); each row = an FFT magnitude slice, color-mapped via a palette. The
  waterfall occupies the largest area of the window.
- **Spectrum plot (above the waterfall):** the latest FFT as a line with a filled area underneath, in
  its own widget about a third of the height. It shares the waterfall's frequency axis, so a signal
  lines up in both. The plot is the "live" part; the waterfall is the "history" part.
- **Frequency axis:** labeled frequency axis (e.g., MHz or kHz markers), with the tuned frequency
  indicated (a vertical line or marker at the tuned frequency). The frequency axis should be sensible for
  the current sample rate and FFT size (e.g., the displayed range covers the FFT's frequency range,
  centered on the tuned frequency or showing the full baseband).
- **Magnitude / color axis:** the palette encodes magnitude (dB). A legend or color bar is a nice touch
  but optional for the first version. The waterfall's display range (the dB range mapped to the palette)
  is a user-adjustable control (like a spectrum scope's range control).

**Scroll direction:** newest at the top (history moves down). Decided 2026-12-02; it sits directly
under the spectrum plot. The implementation is just the row order in the pixel buffer.

**The tuned frequency / cursor position visible:** one vertical line at the tuned frequency, running
through both the spectrum plot and the waterfall, with the filter width as a shaded band, so the user can see where the tuned frequency is relative to the displayed
spectrum. A cursor / crosshair on mouse hover is a nice touch (optional for the first version).

### 9.2 Demodulator controls

- **Frequency entry:** numeric entry (text field, spinbox, or both). The frequency is a typed domain
  value (`Frequency` from `messages/`, per `ARCH_PLAN.md` §3) — the GUI sends a `SetFrequency` command
  over the channel. The frequency entry should be sensible for the current band (e.g., a frequency
  editor that accepts MHz or kHz, with a sensible input method).
- **Gain control:** slider with value readback (e.g., a slider + a numeric readback of the current gain
  in dB). The gain is a typed domain value (`Gain` from `messages/`).
- **Demod mode selection:** a selector (dropdown, radio group, or segmented button) for AM/FM/SSB/CW
  and any modes added later. The demod mode is a typed domain value (`DemodMode` from `messages/`).
- **Filter cutoff controls:** sliders or numeric entry for low/high cutoff when a filter is in use. The
  filter cutoffs are typed domain values (`FilterCutoff` from `messages/`).
- **Future demod-side controls** (noise blanker/reduction, AGC, etc.): the framework must be able to
  host them; the exact set is TBD. slint's widget set should cover them (sliders, toggles, etc.).

### 9.3 Receiver state display

A status area (status bar or status row) showing:

- Active device name / identifier.
- Sample rate.
- Tuned frequency.
- Gain (current value).
- Demod mode (current).
- Lock status (if the device/front-end reports it).
- XRUN count (audio underrun counter — ties to `AUDIO_PLAN.md`).
- Buffer fill (audio ring buffer fill level — ties to `AUDIO_PLAN.md`).
- FFT size / window info (from the spectrum sink).

The state display is fed by state events over the message channel (per `ARCH_PLAN.md` §7.1) and by
polled atomics for simple metadata (buffer fill, xrun count). The GUI reads snapshots/events, never
blocks on DSP.

### 9.4 Optional panels

- **Secondary receiver / dual-VFO panel:** a second set of controls + a second waterfall/spectrum, if
  the architecture supports a second demodulator and a second spectrum sink (per `ARCH_PLAN.md` §6, the
  architecture supports multiple consumers). Optional for the first version. If implemented, it doubles
  the waterfall rendering cost — design for one waterfall first.
- **Recorder controls:** start/stop, format selection (if the recorder feature is implemented; ties to
  `AUDIO_PLAN.md` §8.1 and `ARCH_PLAN.md` §6). Optional.
- **Settings / logs panel:** application settings (persisted config: device, frequency, gain, mode,
  sample rate, window layout) and a log viewer or log-verbosity toggle. The verbosity toggle is a
  concrete requirement (ties to `LOGGING_PLAN.md` §8: runtime verbosity via `reload::Layer`). A full log
  viewer is optional. The settings panel should let the user persist/load the configuration (per
  `ARCH_PLAN.md` §9: persistent config saved at shutdown or on change, loaded at startup).

### 9.5 Layout

- **Main spectrum/waterfall area** (large) — the primary visualization.
- **Controls around it** — demodulator controls (frequency entry, gain slider, demod mode selector,
  filter cutoffs).
- **Status bar / status row** — receiver state display.
- slint's layout (rows, columns, spacers, groups, etc.) should handle this. A clean layout: a main
  area (waterfall + spectrum) in the center, controls on the side or bottom, status bar at the bottom or
  top.
- **If docking/panels are desired** (the sdrangel / SDR++ model), verify slint supports it; a simpler
  fixed layout is a fine starting point and a later addition. Do not let the lack of docking block the
  first version.

### 9.6 Spectrum plot details

- The spectrum plot is the latest FFT as a line with a filled area underneath, in its own widget above
  the waterfall.
- It is rendered as a slint custom drawing (a polyline/path plus one filled polygon on the same
  path). Drop the fill if the software renderer is slow.
- The plot shares the FFT data with the waterfall (the latest FFT slice is both the current trace and
  the latest waterfall row) and the same frequency axis.
- The plot's y-axis (magnitude, dB) uses the same range as the waterfall's palette, so the two are
  visually consistent. The display range (dB range) is one shared control and one config value.
- The tuned frequency is one vertical line through both widgets, with the filter width as a shaded
  band.

---

## 10. Implementation phases

### Phase 1 — slint scaffold + hello GUI

**Goal:** slint is set up in the `ui/` crate; a basic window renders; the message channel from engine
to GUI is wired; a minimal set of controls is functional.

**Tasks:**
- Resolve the slint license decision (§7) — **do this before or at the start of this phase.** The
  license decision determines whether slint is usable as chosen.
- Add slint to the `ui/` crate's `Cargo.toml` (with the chosen backend features: `renderer-software`
  for the baseline, `renderer-femtovg` for the GPU path). Per `CLAUDE.md` §8, do not add GUI deps until
  the framework + backend config is committed — this phase is where that commitment happens.
- Set up a basic slint window with a placeholder spectrum/waterfall area (static image or simple dynamic
  placeholder), the message channel from engine to GUI (commands down, events up via `flume`), and a
  minimal set of controls: frequency entry, gain slider, demod mode selector, wired to the channel.
- Get the plumbing working: a command from the GUI reaches the engine; an event from the engine reaches
  the GUI; the GUI updates state from events.
- Verify slint's widget set covers the minimal controls (frequency entry, gain slider, demod mode
  selection, menus). If docking/panels are desired, verify slint supports it; if not, use a simpler
  fixed layout to start.
- Verify slint's custom rendering path (image element / canvas / `CustomComponent`) is accessible and
  the ergonomics are workable. This is preparation for Phase 2.

**Exit criteria:** slint renders a basic window; the message channel is wired; a minimal set of controls
is functional; the license decision is resolved; the custom rendering path is accessible.

### Phase 2 — waterfall prototype + spectrum scope

**Goal:** a working waterfall (circular FFT buffer → slint Image → display) on real target hardware;
a working spectrum scope (live FFT line plot); the waterfall's smoothness is measured and the framework
decision is confirmed or revised.

**Tasks:**
- Implement the circular FFT buffer → slint Image waterfall:
  - Circular buffer of FFT frames in CPU memory (in the `ui/` crate or shared via the message channel).
  - Pixel buffer preparation: FFT frames → pixel buffer (one row per FFT slice, color-mapped via a
    palette LUT).
  - Upload the pixel buffer to a slint Image element (or canvas / `CustomComponent`).
  - Update the image on each new frame (or every N frames, to throttle).
  - Draw the current spectrum as a line with a filled area in its own plot above the waterfall.
- Implement the spectrum scope (live FFT line plot) as a separate plot above the waterfall. The spectrum
  scope is cheap; implement it in the same pass.
- Implement the palette / color mapping (a few presets: heat, grayscale, blue-orange; user-selectable).
- **Test on real target hardware:** old Intel HD 2000/3000 (software + femtovg if available), Pi 4/5
  (software + femtovg/GLES), and modern desktop (femtovg). Measure smoothness: resolution, refresh rate,
  CPU/GPU usage.
- **Decide: is slint's rendering adequate?** If yes (smooth enough on target hardware at the desired
  resolution/refresh), continue with slint. If no (not smooth enough, or the custom rendering ergonomics
  are inadequate), switch to egui. This is the key decision point.
- If switching to egui: re-implement the render loop + message-channel + custom rendering (epaint) in
  the `ui/` crate. Reuse the DSP → waterfall-data path (circular buffer → pixel buffer), which is
  backend-agnostic.

**Exit criteria:** a working waterfall + spectrum scope on real target hardware; measured smoothness;
the framework decision is confirmed (slint) or revised (egui). The waterfall's performance is documented
per hardware tier.

### Phase 3 — full controls + polish

**Goal:** the full set of controls, status display, optional panels, and a polished layout.

**Tasks:**
- Demodulator controls: gain, filter cutoffs, noise reduction (if implemented). Wire to the message
  channel.
- Status display: device name, sample rate, tuned frequency, gain, demod mode, lock status, xrun count,
  buffer fill, FFT size/window info. Feed from state events + polled atomics.
- Secondary receiver / dual-VFO panel (if dual VFO is implemented) — optional.
- Recorder controls (if the recorder feature is implemented) — optional.
- Settings / logs panel: persistent config (device, frequency, gain, mode, sample rate, window layout),
  log-verbosity toggle (ties to `LOGGING_PLAN.md` §8: `reload::Layer`), optional log viewer.
- Polish the layout: a clean main area (waterfall + spectrum) + controls + status bar. DPI scaling,
  window resize, keyboard shortcuts (tune up/down, gain up/down, switch demod mode, toggle verbose
  logging), window management (fullscreen/kiosk if desired).
- Verify slint's widget richness for the full app (all controls, menus, dialogs, optional panels). If
  docking/panels are desired and slint supports it, implement; otherwise, a fixed layout is fine.

**Exit criteria:** full controls functional; status display functional; optional panels implemented (if
in scope); layout polished; keyboard shortcuts; fullscreen/kiosk if desired; DPI scaling works.

### Phase 4 — optimization + hardening

**Goal:** profile on target hardware, optimize the waterfall, handle edge cases, and ensure long-session
stability.

**Tasks:**
- Profile on target hardware: measure CPU/GPU usage, waterfall smoothness, UI responsiveness.
- Optimize pixel buffer preparation: palette LUT (already cheap), indexed images (smaller buffer, cheaper
  upload), reduced resolution on weak hardware (adaptive resolution/refresh based on backend).
- Handle window resize: the waterfall image should resize with the window (or cap at a max resolution).
- Handle DPI scaling: verify the waterfall and UI scale correctly on HiDPI displays.
- Handle window minimize / background: don't burn CPU when the window is minimized or the app is in the
  background. The waterfall update should pause or throttle when the window is not visible.
- Long-session stability: no memory leaks (GPU textures, pixel buffers, widget state) over hours/days.
  Verify on target hardware with a long run.
- Error handling in the GUI: device disconnect, device re-connect, etc. The GUI should handle these
  gracefully (show a status message, allow re-connect, not crash).
- Document the measured performance per hardware tier (update §8.4 with real numbers).

**Exit criteria:** profiled on target hardware; waterfall optimized; edge cases handled; long-session
stability verified; performance documented per hardware tier.

---

## 11. Performance targets (realistic, by hardware)

These are the realistic targets per hardware tier. They are inferences from the rendering model and the
hardware constraints; they must be confirmed by measurement on real hardware. Do not assume; measure.

| Hardware tier | Backend | Waterfall target (resolution × refresh) | Spectrum scope | UI responsiveness | Notes |
|---|---|---|---|---|---|
| **Modern desktop (GPU, femtovg)** | femtovg (GLES 2.0 or wgpu) | **800×400–1200×600 at 30 Hz comfortable.** 2 waterfalls OK. | 30 Hz fine. | Responsive. | GPU handles rendering; CPU only prepares pixel buffers. Bottleneck is more likely FFT/DSP than rendering. |
| **Pi 4/5 (femtovg/GLES)** | femtovg via Mesa vc4/v3d GLES | **600×300–800×400 at 20–30 Hz achievable.** | 30 Hz fine. | Responsive. | Pi's CPU is the constraint for pixel buffer prep; GPU handles display. Test on real hardware. Single waterfall, modest size. |
| **Pi 4/5 (software)** | slint software renderer | **600×300 at 10–20 Hz.** Degrade gracefully. | 30 Hz fine. | Responsive (UI is cheap; waterfall is the cost). | CPU-bound. Lower refresh / lower resolution on weaker hardware. |
| **Pi 3 (software/GLES)** | software or GLES | **Lower than Pi 4/5.** Lower resolution, lower refresh. | 30 Hz fine (but CPU is constrained). | May be less responsive under load. | Pi 3's single-core-limited Cortex-A53 is the constraint. Design the UI to degrade gracefully. |
| **Old Intel HD 2000/3000 (software)** | slint software renderer | **600×300 at 15–25 Hz realistic.** One waterfall, modest size. | 30 Hz fine. | Responsive (UI is cheap; waterfall is the cost). | CPU-limited. Don't overpromise. A single waterfall at modest resolution is feasible; high resolution / high refresh is not. |
| **Old Intel HD 2000/3000 (femtovg, if it works)** | femtovg (if verified on Windows) | **Better than software, but unverified.** Treat software as baseline until tested. | 30 Hz fine. | Responsive. | femtovg on old-Intel-Windows is unverified. If it works, the waterfall is smoother. If not, software is the fallback. |

**Frame budget:**
- The GUI should not consume more than ~15–25% of CPU on modern hardware at idle (no waterfall update).
- During waterfall updates on target hardware, the GUI should stay within budget. If the waterfall pushes
  CPU to 100% on target hardware, it is too heavy — reduce resolution and/or refresh.
- The waterfall is the rate-limiting element; everything else (controls, text, status) is cheap.

**Adaptive behavior:**
- The app can detect the backend (software vs. GPU) and adjust the waterfall resolution/refresh
  accordingly — higher resolution/refresh on GPU, lower on software.
- The user can override the resolution/refresh if desired (a setting), but the default should be adaptive.
- On weak hardware, the waterfall runs at a lower resolution and/or lower refresh rather than burning CPU
  at 100%.

**Spectrum scope:** the spectrum scope (live FFT line plot) is cheap at 30 Hz on any target hardware. It
is not the budget concern. The waterfall is.

---

## 12. Open questions / risks / decisions

### 12.1 Decisions to make before coding

1. ~~**Slint license (§7).**~~ **RESOLVED — open-source, GPLv3.** RustySDR is GPL-3.0-only and takes
   slint's GPLv3 option; the dependency tree is audited and `cargo deny check` enforces it
   (`deny.toml`). See §7.3. slint remains the GUI choice and the egui fallback is not needed.

2. **Slint custom-drawing ergonomics for scrolling waterfall + live spectrum trace (§8.5).** Verify
   with a minimal waterfall prototype on target hardware before committing to slint for the long term.
   This is the **single biggest technical risk** for the slint recommendation. Build the prototype in
   Phase 2 and measure; if slint's rendering is not adequate, switch to egui.

3. **Slint widget richness for the full app (§5.2, §9.4).** Verify slint covers frequency entry, gain
   sliders, demod mode selection, menus, dialogs, and docking/panels (if desired). A fixed layout is a
   fine fallback if docking is not available, but verify the full set is available.

### 12.2 Risks to verify

4. **femtovg on old-Intel-Windows (§6.3, §8.4).** Unverified. Treat the software renderer as the
   baseline for the waterfall on old-Intel-Windows until tested. Plan to test on real old-Intel-Windows
   hardware, or accept the software baseline. If femtovg works, the waterfall is smoother; if not, the
   software renderer is the fallback.

5. **Real-world performance on actual old Intel + Pi hardware (§8.4, §11).** Must measure; do not
   assume. The performance expectations in §8.4 and §11 are inferences, not measured results. Build the
   waterfall prototype in Phase 2 and measure on real hardware. The numbers may be better or worse than
   the estimates.

6. **Wayland / kiosk / DRM-KMS platform integration (§6.6).** slint supports Wayland and X11 on Linux
   (via winit), so no framework choice forces a windowing system. For a kiosk/fullscreen SDR app, verify
   slint's window customization covers fullscreen, decorations, keyboard focus, and DPI scaling. DRM-KMS
   direct-to-display (headless SDR appliance) is a separate, later concern — out of scope for now.

7. **Dual waterfall / multi-VFO rendering (§9.4).** If the app ever has 2+ waterfalls, the perf budget
   tightens. Design for one waterfall first; note multi-waterfall as a future concern. The architecture
   (per `ARCH_PLAN.md` §6) supports multiple consumers, so a second waterfall is feasible, but it doubles
   the rendering cost — verify the hardware can sustain it before implementing.

### 12.3 Decisions deferred

8. ~~**Adaptive waterfall resolution/refresh.**~~ **SETTLED 2026-12-02:** the same defaults on every backend (256 rows, 30 per second, both user-adjustable); step 8's frame-rate measurements decide whether any backend gets lower defaults. Original text: The app can detect the backend (software vs. GPU) and adjust
   the waterfall resolution/refresh accordingly. This is a reasonable adaptive behavior, but the exact
   policy (which resolution/refresh per backend) should be decided after measuring on real hardware. For
   now: design the waterfall so the resolution/refresh are configurable, and set sensible defaults per
   backend.

9. ~~**Waterfall scroll direction.**~~ **SETTLED 2026-12-02:** newest at the top. Original text: Newest-at-bottom vs. newest-at-top. Aesthetic choice; pick one and be
   consistent. The implementation is the same (just the row order in the pixel buffer). Decide in Phase 1
   or 2.

10. ~~**Palette presets.**~~ **SETTLED 2026-12-02:** three presets, heat (default), grayscale and blue-orange; no custom palettes. **REVISED 2026-12-15:** ten presets — Blue to yellow (first, and what `default` means), Heat, Grey, Green, Red, amber, green, Viridis, Turbo, Amber, Night red, Molten — still no custom palettes and no colour-map editor. Original text: Which palettes to offer (heat, grayscale, blue-orange, etc.) and whether to let
    the user customize. Decide in Phase 2. A few presets + user-selectable is a nice feature; implement in
    Phase 2 or 3.

11. ~~**Spectrum scope as overlay vs. separate plot.**~~ **SETTLED 2026-12-02:** a separate plot above the waterfall, sharing its frequency axis (this reversed an earlier overlay recommendation, and §6, §8 and §9 were rewritten to match). Original text: The recommended primary visualization is the overlaid
    spectrum trace on the waterfall (§9.1, §9.6). Decide in Phase 2. A separate spectrum scope plot is
    also viable (spectrum scope above or beside the waterfall); implement whichever is chosen.

12. ~~**Config file format and location.**~~ **SETTLED.** TOML in an OS-conformant config directory;
    see [CONFIG_ARCH_DECISIONS.md](./CONFIG_ARCH_DECISIONS.md) §1–§3, §12 and §16, and `ARCH_PLAN.md`
    §12.8.

13. ~~**Remote/web deployment.**~~ **SETTLED as a note, not a goal** (`ARCH_PLAN.md` §12.9). The GUI
    framework choice does not need to consider web deployment.

---

## 13. References

Sources that informed this plan. URLs are the real, current URLs; do not use result_N placeholders.

### slint

- slint main site / docs: https://slint.dev
- slint Rust crate docs: https://docs.rs/slint
- slint GitHub: https://github.com/slint-ui/slint
- slint supported boards (incl. Pi 4, Pi Pico): https://slint.dev/supported-boards
- slint pricing / licensing: https://slint.dev/pricing
- slint embedded / platform guide: https://docs.slint.dev/latest/docs/slint/guide/platforms/embedded/
- slint custom controls / custom rendering docs: https://docs.slint.dev (custom controls / canvas /
  `CustomComponent` — verify the current URL for the custom-rendering docs)
- slint licensing (GPLv3 / royalty-free / commercial): https://github.com/slint-ui/slint (README) and
  https://slint.dev/pricing

### egui / eframe / egui_glow

- egui GitHub: https://github.com/emilk/egui
- eframe crate docs: https://docs.rs/eframe
- egui_glow: part of the egui ecosystem (OpenGL backend via `glow`); see https://github.com/emilk/egui
- egui-wgpu on Pi 4/5 hard-failure: https://github.com/emilk/egui/issues/8651

### iced

- iced main site: https://iced.rs
- iced book: https://book.iced.rs
- iced crate docs: https://docs.rs/iced
- iced GitHub: https://github.com/iced-rs/iced
- iced-wgpu on HD 4400 / DX11.1-only broken: https://github.com/iced-rs/iced/issues/955
- iced-wgpu on Pi 5 hard-failure (Surface::configure panics at 4K): https://github.com/iced-rs/iced/issues/2552
- iced tiny-skia dense-text memset perf issue: https://github.com/iced-rs/iced/issues/3368

### Makepad

- Makepad GitHub: https://github.com/makepad/makepad (verify current URL and license)

### gpui

- gpui crate docs: https://docs.rs/gpui (verify current URL and license)

### Tauri

- Tauri main site: https://tauri.app (verify current license)

### Native-toolkit bindings

- FLTK Rust bindings (`fltk-rs`): https://github.com/fltk-rs/fltk-rs (verify current license — FLTK is
  LGPL/GPL)
- GTK Rust bindings (`gtk4-rs`, `relm4`): https://github.com/gtk-rs/gtk4-rs (GTK is LGPL)
- Qt Rust bindings (`qt5.rs` / `qt6.rs`): verify current crate and license (Qt is GPL/LGPL/commercial)

### Intel HD 2000/3000 GPU / driver capabilities (OpenGL 3.1 max, no Vulkan, no DX12)

- Intel HD Graphics 2000/3000 (Sandy Bridge / Ivy Bridge) — DirectX 10.1 (Sandy) / 11 (Ivy), no DX12;
  OpenGL 3.1 (Sandy) / 3.3 (Ivy) via Intel's driver (Windows, varies with driver age/OS); no Vulkan
  (Intel Vulkan starts at Broadwell/Gen8). These capabilities are drawn from the DSP+GPU compute research
  referenced in [`ARCH_PLAN.md`](./ARCH_PLAN.md) §4.4 and the low-end/old-GPU research cited in the
  decision history of the earlier GUI_PLAN.md. Verify specific driver versions on real hardware; do not
  assume a specific GL version without testing.

### Other plan docs (this project)

- [`ARCH_PLAN.md`](./ARCH_PLAN.md) — architecture: process topology, crate layout, DSP pipeline, device
  layer, fan-out, GUI consumption of data, audio subsystem, state/config ownership.
- [`LOGGING_PLAN.md`](./LOGGING_PLAN.md) — logging stack (tracing + tracing-subscriber JSON + tracing-
  appender + reload::Layer + miette/tracing-error), event schema, per-subsystem log levels, dynamic
  verbosity.
- [`AUDIO_PLAN.md`](./AUDIO_PLAN.md) — audio subsystem (cpal + ringbuf + rubato, gated behind a Cargo
  feature + demod-mode gate, xrun handling).
- [`CLAUDE.md`](./../CLAUDE.md) — coding conventions, build/test/lint gates, dependency policy.

### Open SDR projects studied (from the earlier GUI_PLAN.md §9, unchanged)

These are the SDR GUIs and frameworks studied for patterns and comparison. They informed the widget-
richness and custom-rendering expectations, and the overall architecture patterns. They are not the basis
for the framework choice (the framework choice is based on the hardware-fit evaluation in §4), but they
are useful references for implementation patterns.

- **SDRoxide** (Rust, wgpu): https://github.com/dividebysandwich/sdroxide — GPU panadapter, dual VFOs,
  neural noise reduction, FT8/JS8/Winlink, satellite Doppler, 3D globe, web client. Useful for GPU-
  accelerated spectrum/waterfall patterns (with the caveat that wgpu has the Pi 4/5 and old-Intel
  hardness flagged in §2.2 and §4.2).
- **RustIQ** (Rust, egui): https://github.com/B1tWhys/RustIQ — cross-platform SDR receiver with
  waterfall, GQRX-like, RTL-SDR support planned. Directly comparable if picking egui. Architecture doc:
  https://github.com/B1tWhys/RustIQ/blob/main/docs/ARCHITECTURE.md
- **gui_sdr_gps_sim** (Rust, egui/eframe): https://github.com/okiedocus/gui_sdr_gps_sim — GNSS signal
  simulator via HackRF; egui for a narrow SDR-adjacent tool.
- **nrsc5-studio-dockable** (Rust, egui): https://github.com/ferrellsl/nrsc5-studio-dockable — HD Radio
  reception/decoded/visualization; dockable, detachable OS-level windows.
- **hdfm** (Rust, native Rust GUI): https://github.com/KYDronePilot/hdfm — live HD Radio metadata via
  RTL-SDR; car-stereo-styled UI.
- **sdrtop** (Rust, TUI/ratatui): https://github.com/musithang/sdrtop — terminal SDR hardware monitor;
  live spectrum, waterfall, bench-style instruments; verified on HackRF One and RTL-SDR, SoapySDR backend
  in beta.
- **FutureSDR** (Rust, web GUIs + REST API): https://github.com/futuresdr/futuresdr — experimental async
  SDR runtime/framework; stream/message blocks, flowgraphs, Vulkan GPU acceleration, WASM/web and
  embedded targets. Reference for an SDR framework / DSP pipeline architecture.
- **SDR++** (C++, Dear ImGui): https://github.com/AlexandreRouma/SDRPlusPlus — cross-platform, bloat-free
  SDR receiver; multi-VFO, SIMD DSP, plugin architecture; RTL-SDR, Airspy, HackRF, SDRplay, LimeSDR,
  BladeRF, PlutoSDR. ~6.6k stars. Strong reference for modular architecture and ImGui usage in an SDR app.
- **CubicSDR** (C++, wxWidgets): https://github.com/cjcliffe/CubicSDR — cross-platform SDR; multi-VFO,
  spectrum + waterfall, AM/FM/CW/SSB demod; SoapySDR modules; direct sampling for RTL-SDR. ~2.3k stars.
- **sdrangel** (C++, Qt5/OpenGL): https://github.com/f4exb/sdrangel — SDR Rx/Tx frontend + signal
  analyzer; Airspy, BladeRF, HackRF, LimeSDR, PlutoSDR, RTL-SDR, SDRplay, FunCube; digital modes (DMR,
  D-Star, M17, P25, NXDN); server mode with REST API. ~4.2k stars.
- **GQRX** (C++, Qt 5/6): https://github.com/gqrx-sdr/gqrx — SDR receiver powered by GNU Radio + Qt;
  RTL-SDR, Airspy, HackRF, BladeRF, USRP, SDRplay; AM/SSB/CW/FM-N/FM-W (incl. NOAA APT), FFT plot +
  waterfall, remote control, UDP streaming. ~3.7k stars. RustIQ explicitly cites GQRX as a model.
- **GNU Radio + GRC + gr-qtgui** (Python/C++): https://github.com/gnuradio/gnuradio (main);
  https://github.com/gnuradio/gnuradio-companion (GRC) — visual flowgraph editor (GRC) and Qt-based
  graphical sinks (time, freq, waterfall, constellation, eye, histogram) via gr-qtgui. Reference for an
  SDR DSP pipeline architecture, block design, and GUI sinks.
- **OpenWebRX** (Python + web): https://github.com/jketterl/openwebrx — multi-user web-based SDR
  receiver; RTL-SDR, SDRplay, Airspy, HackRF, LimeSDR, PlutoSDR; wide demodulator set.
- **OpenWebRX+** (Python + web): https://github.com/luarvique/openwebrx — extended OpenWebRX: noise
  reduction, scanner, built-in decoders, chat, MP3 recorder, maps, HTTPS.
- **QSpectrumAnalyzer** (Python, PyQtGraph): https://github.com/xmikos/qspectrumanalyzer — spectrum
  analyzer GUI for multiple SDR backends; near real-time continuous measurement, waterfall, export.
- **PySDR** (Python, PyQt): https://github.com/777arc/PySDR — open-source SDR/DSP textbook with Python
  examples; Chapter 23 builds a real-time PyQt/PyQtGraph spectrum analyzer for PlutoSDR/USRP/simulation.

### Rust SDR libraries / frameworks (backend, no GUI)

- **rtl-sdr-rs**: https://github.com/ccostes/rtl-sdr-rs — Rust RTL-SDR library; async streaming, live
  control handle, device enumeration, native USB driver.
- **rs-rtl**: https://docs.rs/rs-rtl — pure-Rust RTL-SDR driver via `nusb`; multi-transfer streaming,
  R820T/R828D tuner support, Blog V4, zero `libusb` dependency.
- **rustradio** (ThomasHabets): https://github.com/ThomasHabets/rustradio — GNU Radio-inspired SDR
  framework; blocks connected by streams, optional async graphs, RtlSdrSource/SoapySDR/UHD blocks.
- **RustRadio** (awelkie): https://github.com/awelkie/rustradio — SDR/signal-processing framework with
  iterator-based processing blocks.

### DSP / audio crates (intended deps, from ARCH_PLAN.md and AUDIO_PLAN.md)

- rustfft: https://docs.rs/rustfft/latest/rustfft/ , https://github.com/ejmahler/RustFFT
- realfft: https://docs.rs/realfft/latest/realfft/ , https://github.com/HEnquist/realfft
- rubato: https://docs.rs/rubato/latest/rubato/ , https://github.com/HEnquist/rubato
- cpal: https://github.com/RustAudio/cpal , https://docs.rs/cpal/latest/cpal/
- hound: https://docs.rs/hound/latest/hound/ , https://github.com/ruuda/hound
- ringbuf: https://docs.rs/ringbuf/latest/ringbuf/ (verify current crate)
- tracing: https://docs.rs/tracing/latest/tracing/ , https://github.com/tokio-rs/tracing
- tracing-subscriber: https://docs.rs/tracing-subscriber/latest/tracing_subscriber/
- tracing-appender: https://docs.rs/tracing-appender/latest/tracing_appender/
- tracing-error: https://docs.rs/tracing-error/latest/tracing_error/ (experimental — evaluate weight)
- miette: https://docs.rs/miette/latest/miette/
- thiserror: https://docs.rs/thiserror/latest/thiserror/
- flume: https://docs.rs/flume/latest/flume/ , https://github.com/zaskavor/flume (verify current crate)

---

*Source of truth for the GUI framework decision and waterfall-rendering feasibility. When the framework
choice changes, this document changes. Linked from [`ARCH_PLAN.md`](./ARCH_PLAN.md),
[`LOGGING_PLAN.md`](./LOGGING_PLAN.md), and [`CLAUDE.md`](./../CLAUDE.md).*
