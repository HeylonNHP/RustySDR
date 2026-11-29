# GUI Plan — RustySDR

This document exclusively tracks the GUI subsystem: chosen framework, dependencies,
architecture, and the open-source projects we are studying. It is linked from
[`claude.md`](./claude.md) section 6 / 12.

**Status:** research complete, **framework decided — slint (primary)**, with a
**software-renderer-first deployment posture** and **femtovg (GLES 2.0) as the GPU path**.
A waterfall-implementing sketch is sketched below. Caveats and open questions are listed and
should be resolved before the first GUI code is written.

---

## 1. Decision (framework)

**We will use slint (1.19.x).** Rationale is in §5; the short version: slint is the only
candidate that simultaneously gives us (a) a **genuine CPU software renderer as a first-class,
default backend** (old Intel / Pi / headless — it will run anywhere), (b) a **low-GPU-barrier
GPU path (femtovg / OpenGL ES 2.0)** that fits old Intel Linux (via Mesa GLES) and the Pi
(via Mesa vc4/v3d GLES), (c) **explicit Pi 4 support + a proven Pi Pico (264 KB RAM) software
demo**, and (d) a **1.x stable API** (lowest breaking-change risk). The trade-off is licensing
(dual license — see §2 / §7).

**Runner-up (if slint's license or waterfall ergonomics turn out to be a deal-breaker):**
**egui + eframe** with the **egui_glow** backend for old-Intel desktop (immediate-mode, MIT
license, strong custom rendering via `epaint`). This is weaker on Pi and has no real software
fallback, so it's the backup plan, not the primary.

**Not recommended as primary:** iced (wgpu fails on old-Intel Windows confirmed; tiny-skia CPU
cost + a dense-text memset perf issue is a real risk for a spectrum/waterfall UI; same Pi 5
hardcoded-limits problem as egui; no Pi success stories; 0.x stability), Makepad (no software
renderer, DX11 excludes old Intel, no Pi story, pre-alpha), gpui (no Pi story, pre-1.0,
not low-end-oriented).

---

## 2. License (resolve before coding)

slint is dual-licensed ([slint README][1], [slint pricing][2]):

- **GPLv3** — for open-source use on any platform, including embedded.
- **Royalty-free License** — for closed-source desktop/mobile/web apps; free of charge but
  requires attribution (AboutSlint widget or badge on website).
- **Commercial license** — for closed-source embedded products.

Your own code can stay under a permissive license (MIT/Apache-2.0); forks choose their own
Slint license ([slint README][1]).

**Action:** decide the intended distribution model first. If OSS → GPLv3 is the relevant path.
If closed-source desktop → royalty-free license (with attribution) is the relevant path; confirm
terms at https://slint.dev/pricing. This decides whether slint is even usable as chosen.

---

## 3. Architecture (direction — unchanged from the earlier doc, repeated here for completeness)

- **GUI is a thin layer** over a plain-Rust app state / DSP / device core. The GUI
  framework lives behind `src/gui/` (or a similar module) so the core has **zero GUI
  dependency** and stays testable without a window.
- **State = plain Rust struct(s)**, owned by the app, not by the toolkit. The GUI renders
  from / mutates this state. Keeps state testable and avoids sync bugs between data and UI.
- **Model side effects as messages** (e.g. `Tune(Frequency)`, `Sample(Vec<Sample>)`). The
  `update`/`handler` converts a message into a state change or a background task.
- **Do heavy DSP / FFT off the render loop.** For live audio-rate data, compute in a
  background thread / async task and hand results to the UI via a channel or an
  atomically-swapped buffer; redraw only when new data arrives.
- Keep GUI/framework code and the DSP/device layer decoupled. Prefer pure functions in the
  core; keep framework-specific callbacks/messages at the boundary.

---

## 4. Design constraints (what "good" means for this project)

This is a **SDR spectrum / waterfall / demodulation viewer + control panel**. That drives
the framework choice as much as raw portability:

- **Real-time spectrum / waterfall:** needs frequent redraws of large areas (waterfall scroll,
  spectrum trace refresh). GPU-accelerated texture/line drawing is dramatically cheaper than
  CPU software rendering at 1080p+. Software rendering is acceptable at modest resolutions
  (e.g. 1024×768 or a smaller waterfall band) and lower refresh rates, but the CPU cost rises
  sharply at higher resolutions / frame rates.
- **Multiple controls** (frequency, gain, demodulator, bandwidth, BPF, etc.): standard
  widgets — sliders, knobs, menus, grid layout. Not a highly stylized "designer" UI, so widget
  richness matters more than custom branding.
- **Low-end / old hardware target:** usable on old integrated Intel GPUs (Sandy/Ivy Bridge era,
  ~2011+, HD 2000/3000) and on low-spec ARM boards (Raspberry Pi 2/3/4/5). Unusual — most Rust
  GUI frameworks are Desktop-first and assume a modern GPU. We explicitly want graceful software
  fallback when a GPU isn't viable, and to avoid backends that hard-fail on old hardware.
- **Windows + Linux** (Wayland preferred; X11 fallback desirable on Linux).
- **Pi / ARM desirable** (nice-to-have at first; not a hard gate for the first release, but
  should not be a dead end).

---

## 5. Why slint (the reasoning behind the decision)

**5.1 Hardware reality (why this is harder than x86 Desktop)**

- **Intel HD Graphics 2000/3000 (Sandy/Ivy Bridge, ~2011):**
  - Windows: DX10.1 (Sandy) or DX11 (Ivy) only — no DX12, no Vulkan; OpenGL 3.1 (Sandy) /
    3.3 (Ivy) via Intel's driver (varies with driver age/OS on Windows — verify at runtime with
    `glGetString(GL_VERSION)`).
  - Linux: Mesa `i915` gallium gives OpenGL 3.1 (Sandy) / 3.3 (Ivy) with GLSL; GLES 2.0/3.0
    via Mesa GLES backends. **No Vulkan** — Intel Vulkan starts at Broadwell (Gen8).
  - **Implication:** wgpu's GL backend wants GL 3.3+ (fails/marginal on Sandy; Ivy marginal on
    Windows due to Intel driver reliability), and wgpu's Windows backends are DX12 + Vulkan
    (both absent on Sandy). wgpu will likely **fail to find a usable adapter on Sandy Bridge
    Windows**; is marginal on Ivy Bridge Windows and on Sandy Bridge Linux (GL 3.1 < 3.3). There
    is **no automatic software fallback in wgpu** — only a `noop` test backend that renders
    nothing.
- **Raspberry Pi (ARM, Broadcom VideoCore VC4/VC5):** the Pi's GPU is **not** a standard desktop
  OpenGL/Vulkan GPU. Open-source Mesa `vc4` (Pi 0–3) / `v3d` (Pi 4–5) drivers expose **OpenGL
  ES 2.0/3.0** (Pi 0–3) and **Vulkan 1.2** (Pi 5, V3DV) to userspace. Desktop OpenGL 3.3+ is
  questionable on Pi; **GLES is the natural path**.
- **Windowing on Linux:** Wayland is default on Raspberry Pi OS Bookworm (Labwc / wlroots based)
  and well-supported on ARM; Weston with a dedicated `rpi-backend` runs directly via
  Dispmanx/EGL/GLES; XWayland provides X11 compat; KMS/DRM + EGL is the lowest-level kiosk path.
  Any winit-based framework (egui, iced, slint, Makepad) gets Wayland/X11 automatically.
  **The windowing layer is NOT the bottleneck — the GPU backend is.**

**5.2 Framework comparison (one-glance, then deep dives)**

| Candidate | Latest (late 2026) | Mode | GPU backends | Software backend? | License | Old-Intel viability | Pi viability | Maturity |
|-----------|-------------------|------|-------------|-------------------|---------|---------------------|--------------|----------|
| **slint** (chosen) | 1.19.0 / 1.19.1 | Declarative DSL (`.slint` markup) + Rust logic | femtovg (OpenGL ES 2.0; plus `renderer-femtovg-wgpu` → Metal/Vulkan/DX3D), skia (opengl/vulkan/software) | **Yes — first-class & default** (CPU, no GPU, "no additional dependencies"; proven on Pi Pico, 264 KB RAM) | GPLv3 **or** royalty-free (desktop/mobile/web) **or** paid (embedded) | **Software: excellent** (always works); **femtovg (GLES 2.0): good** — lower bar than wgpu's GL 3.3, Sandy Bridge GL 3.1 is backward-compatible with GLES 2.0 shader semantics → femtovg should run via Mesa GLES on Linux; on Windows femtovg needs OpenGL/EGL, Intel GL 3.1/3.3 should satisfy this (ANGLE may be involved) — **not specifically tested on HD 2000/3000**, but the bar is meaningfully lower than wgpu | **Best story:** explicit Pi 4 support + hardware partner; femtovg uses the Pi's Mesa vc4/v3d GLES drivers — the natural GPU path; software renderer is proven fallback (Pi Pico, 264 KB RAM); **no Pi 4/5-specific wgpu-limits bugs** (slint doesn't take wgpu's default-limits path) | **1.x stable** (1.19.1) — lowest breaking-change risk |
| **egui + eframe** (runner-up) | egui ~0.37 / eframe 0.37 | Immediate | egui-wgpu (Vulkan/Metal/DX12/DX11+ANGLE/GL/GLES), egui_glow (OpenGL 2.1+) | **No true software**; glow is the low-bar GPU path | MIT | **GPU: poor-moderate**; wgpu fails on Sandy Bridge Windows; glow plausible on old Intel Win/Linux (meets Intel GL 3.1/3.3); **no auto wgpu→glow fallback** — must enable `glow` feature + select renderer | **Poor today:** egui-wgpu **hard-fails on Pi 4/5** (hardcoded `max_inter_stage_shader_variables` 16 > V3D's 15; also `max_texture_dimension_2d` 8192 > 4096 GL / 7680 Vulkan); glow fallback "works" per one report but **untested** on Pi | 0.x-style stability, breaking changes between versions |
| **iced** (not recommended) | 0.14.0 (2025-12-07) | Elm-style reactive | iced-wgpu (same wgpu set), iced_tiny_skia (CPU, Skia subset, ARM NEON SIMD) | **Yes — tiny-skia is first-class** (`ICED_BACKEND=tiny-skia`, or disable default features and enable `tiny-skia` + windowing only) | MIT | **GPU: poor** (same wgpu failure as egui on Sandy Bridge Windows; **confirmed broken** for HD 4400 / DX11.1-only in [iced issue #955](https://github.com/iced-rs/iced/issues/955)); **software: good but CPU-cost caveat** — tiny-skia is 100–300% slower than Skia on ARM, and a known dense-text `clip_mask.clear()` memset perf issue ([iced issue #3368](https://github.com/iced-rs/iced/issues/3368)) can pin render thread at 100% CPU at 1080p in text-heavy UIs | **Weak:** iced-wgpu has **same Pi 5 hardcoded-limits problem** as egui ([#2552](https://github.com/iced-rs/iced/issues/2552), `Surface::configure` panics at 4K); tiny-skia would work on Pi 5 CPU but Pi 3/4 single-core struggles; **no documented Pi success** (only the #2552 failure) | 0.14, "experimental software", 0.x stability |

Deep dives and references are in the earlier version of this doc (now folded into the decision
history, §8); the above table is the operative comparison.

**5.3 Why slint wins the waterfall specifically**

- A waterfall is a **large 2D region redrawn frequently** — the thing GPU texture work is good at
  and CPU rasterizing is bad at at high res/high refresh. slint's **femtovg (GLES 2.0)** is
  exactly the cheap-op black-box for that (texture upload + blit), and it's the low-bar GPU path
  that runs on old Intel Linux (Mesa GLES) and Pi (vc4/v3d GLES) without wgpu's GL 3.3 / DX12 /
  Vulkan requirements or its high hardcoded limits that break egui/iced on Pi 4/5.
- slint's **software renderer is the safe fallback** for the waterfall on old-Intel-Windows
  (femtovg unverified there) and on older Pi (Pi 2/3/Zero where femtovg may be heavy) — it will
  run, but at a **performance ceiling set by CPU × resolution × refresh**. That means: software
  is the "it will run" posture, and you keep the waterfall resolution/refresh conservative on the
  CPU path (or prefer the GPU path where available).
- slint has a **canvas/custom-control path** for custom 2D painting ([slint docs: custom
  controls][3]), so a waterfall implemented as a pixel buffer → image (GPU texture / CPU pixel
  buffer) plus a spectrum-trace overlay is feasible; confirm the custom-drawing ergonomics are
  adequate for the waterfall before locking in (see §7).

**5.4 Why not egui as primary (even though its custom rendering is strong)**

- egui's `epaint` is genuinely strong for custom 2D drawing (used by RustIQ / gui_sdr_gps_sim
  [slint §8][4]), and egui_glow gives a real old-Intel-GUI path on Windows. So egui is a real
  runner-up **if the waterfall ergonomics or MIT license matter more than the CPU fallback / Pi
  story**. But egui has **no real software renderer** (only glow as a low-bar GPU path, no auto
  wgpu→glow fallback), **fails hard on Pi 4/5 today** (wgpu hardcoded limits), and is 0.x
  stability. For a project whose explicit goal includes old-hardware + Pi + graceful software
  fallback, those are disqualifying relative to slint. Keep egui as the backup if slint's license
  or waterfall ergonomics turn out wrong.

---

## 6. Backend-selection & deployment (for slint)

**Default deployment posture: software renderer as the guaranteed-working baseline; femtovg (GLES
2.0) as the GPU path for targets known to support GLES 2.0.**

| Scenario | Backend | How to configure | Notes |
|---|---|---|---|
| **Baseline / guaranteed to run** (old Intel, Pi, headless, no-GPU) | **software** (slint default-capable) | `renderer-software` feature; `SLINT_BACKEND=software` | Pure CPU, no GPU dependency — waterfall runs but keep res/refresh conservative on weak silicon |
| **Linux old Intel (Sandy/Ivy Bridge)** | **femtovg** (GLES 2.0) via Mesa, fallback software | default femtovg; `SLINT_BACKEND=femtovg` or software | Mesa `i915` provides GLES 2.0 on Sandy/Ivy Bridge; femtovg's bar is below wgpu's GL 3.3 — this is the plausible fast GPU path on Linux old Intel |
| **Raspberry Pi 4/5 (ARM + vc4/v3d)** | **femtovg** (GLES 2.0) for Pi 4/5; software for Pi 2/3/Zero | `renderer-femtovg`; `SLINT_BACKEND=femtovg` (Pi 4/5) or `software` (older Pi) | Pi's Mesa vc4/v3d GLES stack is the target femtovg was built for; no wgpu-limits bugs; proven Pi Pico software demo |
| **Raspberry Pi 2/3/Zero (older ARM)** | **software** (femtovg may be heavy for Cortex-A7/A5) | `renderer-software` | Older Pi CPUs scarce; software is the safe path |
| **Windows old Intel (HD 2000/3000)** | **software** (verified); **femtovg if tested** | `SLINT_BACKEND=software`, or `femtovg` after testing | Femtovg-on-old-Intel-Windows is **unverified** (no GitHub issue/test report found) — treat software as the baseline there until tested; femtovg plausible (Intel GL 3.1/3.3) but not proven |
| **Windows/Linux modern desktop** | femtovg (GLES 2.0) / or egui-wgpu if we ever keep an egui comparison window | default femtovg | GPU path fine; no old-hardware stress |
| **Headless / offscreen / CI (no GPU or no display)** | **slint software** (framebuffer model) or wgpu windowless (with llvmpipe / v3d GL) | slint software; or wgpu `WGPU_BACKEND=gl` / `vulkan` with llvmpipe | slint's embedded/platform abstraction is naturally headless-friendly; wgpu windowless works but egui/iced don't have well-trodden headless-on-Pi stories |
| **Low-end x86 with spectrum/waterfall at 1080p+** | GPU if available (femtovg), software as fallback | plan GPU path; benchmark software at target res | GPU texture/line drawing is far cheaper for frequent large redraws; software may be acceptable at 1024×768 / lower refresh |

**"What to do first" sequence:** pick slint (with license resolved) → start with the **software
renderer as the guaranteed-working baseline** (old Intel + Pi + headless all covered) → add **femtovg
as the GPU path** for Linux old Intel (Mesa GLES) and Pi 4/5 (vc4/v3d GLES), keeping software as the
documented fallback → **test on real old-Intel + real Pi hardware early** (the femtovg-on-old-Intel-
Windows claim is unverified; the egui-wgpu-on-Pi failure is real — don't assume, verify) → keep
`src/gui/` as a single-framework (slint) module so the core stays decoupled.

---

## 7. Waterfall implementation sketch + open questions

**Observed from the research:** there's no existing slint SDR waterfall benchmark, so the
performance picture below is an inference from slint's rendering model + the general waterfall
problem + what we know about femtovg/GLES and slint's software renderer. It's a sketch, not a
measured result.

**Implementation shape (recommended first attempt):**

1. Keep a **circular buffer of FFT frames** (each frame = one waterfall row, or one column,
   depending on scroll direction) → a 2D pixel buffer representing the waterfall image.
2. Render the waterfall as a slint **`Image`** from that pixel buffer:
   - On **femtovg (GPU)**: slint uploads the image as a texture and blits it — the cheap pattern
     for a frequently-redrawn large region.
   - On **software (CPU)**: slint rasterizes the image to a pixel buffer on the CPU — fine at
     modest size/refresh, expensive at high res/high refresh on weak silicon.
3. Overlay the **spectrum trace** as a line/polyline/chart widget on top.
4. **Only redraw when new data arrives** (don't poll the render loop for the waterfall); drive
   the waterfall from the DSP samples handed over by the background capture/DSP path.

**Why this shape:** it maps cleanly to both backends and is the efficient GPU pattern. Avoid
per-pixel/per-row redraw of the whole region each frame — that's the thing that turns a waterfall
into a CPU bottleneck.

**Performance expectations (honest):**
- **GPU (femtovg) on GLES 2.0-capable hardware** (Linux old Intel via Mesa GLES; Pi 4/5 via
  vc4/v3d GLES; modern desktop GPU): the waterfall should be comfortable at typical SDR resolutions
  and refresh rates. This is the path we want to default to where available.
- **CPU (software) path:** doable, but its ceiling is CPU × resolution × refresh. Expect it to be
  fine at **modest resolution/refresh** (e.g. a waterfall band around 1024×300–768, modest per-
  frame refresh) on a Pi 4/5 or a decent old Core i; on a Pi 3/Zero or a 1st-gen Core i at 1080p
  it will likely be the budget-constrained path. The Pi Pico (264 KB RAM, SPI framebuffer) demo
  proves the software path is lightweight in absolute terms, but it is **not** the same class of
  workload as a full desktop SDR waterfall — so treat it as "software will run, but measure" rather
  than "software will be smooth at any res/refresh."
- **Windows old Intel:** GPU path (femtovg) **unverified** for the waterfall; treat software as the
  waterfall's fallback there until tested, and cap res/refresh if software isn't smooth enough.

**Open questions before coding the waterfall (resolve these first):**
- **Confirm slint's custom-drawing ergonomics are adequate** for a scrolling waterfall + live
  spectrum trace (canvas / custom-control path, [slint docs: custom controls][3]). If slint's
  custom-drawing story is too weak for a smooth waterfall, that's a real deal-breaker vs egui's
  `epaint` — and worth resolving with a small slint prototype of the waterfall *before* committing
  the framework. (This is the single most likely technical reason to switch away from slint.)
- **License decision for slint** (§2) — decides whether slint is usable as chosen.
- **Test the actual waterfall on real old-Intel + real Pi hardware** with the res/refresh you
  actually want — that data kills the guesswork about whether femtovg is smooth there and whether
  the software fallback is acceptable. Don't assume; measure.
- **Widget richness:** confirm slint's std-widgets + custom controls cover frequency entry, gain
  sliders, demodulator selection, menus, docking/panels if desired.
- **Wayland/kiosk on Linux/Pi:** winit handles Wayland/X11 at runtime for slint, so no framework
  choice forces a windowing system — but if we want a kiosk/app that goes straight to DRM/KMS or
  Weston/Cage on Pi, confirm slint's platform integration supports that path.
- **Old-Intel-Windows femtovg:** plan to test, or treat software as the baseline.

---

## 8. Decision history (what we considered and why we chose slint)

- **(2026-11-29, initial):** doc created. Framework undecided. Architecture direction set (thin GUI
  layer, state = plain Rust structs, messages for side effects, FFT off render loop). No GUI deps in
  `Cargo.toml`. Open SDR projects listed (from claude.md §12).
- **(2026-11-29, deep research — low-end / old-GPU / Pi / ARM):** three parallel research passes —
  (1) low-end/old-GPU performance across every framework's backends, (2) Raspberry Pi / ARM reality
  (vc4/v3d Mesa, GLES, no desktop GL/Vulkan, egui-wgpu Pi 4/5 hard-fail [#8651](https://github.com/emilk/egui/issues/8651), pdfcraft glow fallback,
  Pi 5 iced-wgpu limits [#2552](https://github.com/iced-rs/iced/issues/2552), slint Pi 4 support + Pi Pico 264 KB demo), (3) Intel HD 2000/3000 GPU/driver realities (Sandy DX10.1 / Ivy DX11; GL 3.1/3.3; **no Vulkan**; wgpu GL 3.3+ min fails/marginal; wgpu no auto software fallback). **Result: slint chosen as primary** (software-first, femtovg/GLES 2.0 GPU path, explicit Pi 4 support, 1.x stable, lowest resource footprint, proves a real CPU-software fallback), with egui+eframe+glow as the MIT-licensed immediate-mode runner-up (strong custom rendering, but no real software fallback, fails hard on Pi 4/5, 0.x stability). Added backend-selection decision matrix and waterfall sketch + open questions above. Flagged **old-Intel-Windows-femtovg verification** and **slint waterfall custom-drawing ergonomics** as the key open items.

---

## 9. Open SDR GUI projects to study (from claude.md §12 — unchanged)

The Rust-native SDR GUIs remain the most directly comparable; study the one closest to the
framework we pick (slint or egui for the Rust-native ones; SDR++ ImGui / GQRX Qt / sdrangel Qt
for the C++ ones).

### Rust-native SDR GUIs (closest parallels)

| Project | URL | Language | GUI | Notes |
|---------|-----|----------|-----|-------|
| **SDRoxide** | https://github.com/dividebysandwich/sdroxide | Rust | wgpu (GPU-based UI) | Full SDR transceiver: GPU panadapter, dual VFOs, neural noise reduction (DeepFilterNet3/RNNoise), FT8/JS8/Winlink, satellite Doppler tracking, 3D space-weather globe, web client. A strong example of a serious Rust-native SDR app — useful for GPU-accelerated spectrum/waterfall patterns, but note it relies on wgpu (which has the Pi 4/5 and old-Intel hardness flagged above). |
| **RustIQ** | https://github.com/B1tWhys/RustIQ | Rust | egui | Cross-platform SDR receiver with waterfall, built on `rustradio`; GQRX-like; RTL-SDR support planned. Directly comparable if picking egui. |
| **gui_sdr_gps_sim** | https://github.com/okiedocus/gui_sdr_gps_sim | Rust | egui / eframe | GNSS signal simulator transmitting GPS L1 C/A, BeiDou B1C, Galileo E1 via HackRF; route creation, sky plot, map tracking. Good example of egui for a narrow SDR-adjacent tool. |
| **nrsc5-studio-dockable** | https://github.com/ferrellsl/nrsc5-studio-dockable | Rust | egui | HD Radio reception/decoded/visualization with RTL-SDR/SDRplay/HackRF; wraps `nrsc5` decoder; dockable, detachable OS-level windows. |
| **hdfm** | https://github.com/KYDronePilot/hdfm | Rust | native Rust GUI (framework unspecified) | Live weather/traffic/artist/station metadata from HD Radio (NRSC-5) stations via RTL-SDR; car-stereo-styled UI. |
| **sdrtop** | https://github.com/musithang/sdrtop | Rust | TUI (ratatui) | Terminal SDR hardware monitor: live spectrum, waterfall, bench-style instruments (S-meter, frequency readouts), config presets/themes; verified on HackRF One and RTL-SDR, SoapySDR backend in beta. Shows terminal-based SDR monitoring is viable; useful if a CLI companion is ever wanted. |
| **FutureSDR** | https://github.com/futuresdr/futuresdr | Rust | web GUIs + REST API | Experimental async SDR runtime/framework akin to GNU Radio; stream/message blocks, flowgraphs, Vulkan GPU acceleration, WASM/web and embedded targets. Reference for an SDR *framework* / DSP pipeline architecture (not a receiver app). |

### Rust SDR frameworks / libraries (backend, no GUI)

| Project | URL | Notes |
|---------|-----|-------|
| **rtl-sdr-rs** | https://github.com/ccostes/rtl-sdr-rs | Rust RTL-SDR library: async streaming, live control handle, device enumeration, native USB driver. |
| **rs-rtl** | https://docs.rs/rs-rtl | Pure-Rust RTL-SDR driver via `nusb`; multi-transfer streaming, R820T/R828D tuner support, Blog V4, zero `libusb` dependency. |
| **rustradio** (ThomasHabets) | https://github.com/ThomasHabets/rustradio | GNU Radio-inspired SDR framework; blocks connected by streams, optional async graphs, RtlSdrSource/SoapySDR/UHD blocks. |
| **RustRadio** (awelkie) | https://github.com/awelkie/rustradio | SDR/signal-processing framework with iterator-based processing blocks; blocks usable standalone. |

### Established C++ SDR host/GUI applications

| Project | URL | Language | GUI | Notes |
|---------|-----|----------|-----|-------|
| **SDR++** | https://github.com/AlexandreRouma/SDRPlusPlus | C++ | Dear ImGui | Cross-platform, bloat-free SDR receiver; multi-VFO, SIMD DSP, plugin architecture; supports RTL-SDR, Airspy, HackRF, SDRplay, LimeSDR, BladeRF, PlutoSDR via SoapySDR or dedicated modules. ~6.6k stars. Strong reference for modular architecture and ImGui usage in an SDR app. |
| **CubicSDR** | https://github.com/cjcliffe/CubicSDR | C++ | wxWidgets | Cross-platform SDR; multi-VFO, spectrum + waterfall, AM/FM/CW/SSB demod; hardware via SoapySDR modules; direct sampling for RTL-SDR. ~2.3k stars. |
| **sdrangel** | https://github.com/f4exb/sdrangel | C++ | Qt5 / OpenGL | SDR Rx/Tx frontend + signal analyzer; Airspy, BladeRF, HackRF, LimeSDR, PlutoSDR, RTL-SDR, SDRplay, FunCube; digital modes (DMR, D-Star, M17, P25, NXDN); server mode with REST API and AI/MCP server support. ~4.2k stars. |
| **GQRX** | https://github.com/gqrx-sdr/gqrx | C++ | Qt 5/6 | SDR receiver powered by GNU Radio + Qt; RTL-SDR, Airspy, HackRF, BladeRF, USRP, SDRplay; AM/SSB/CW/FM-N/FM-W (incl. NOAA APT), FFT plot + waterfall, remote control, UDP streaming. ~3.7k stars. RustIQ explicitly cites GQRX as a model. |
| **GNU Radio + GRC + gr-qtgui** | https://github.com/gnuradio/gnuradio (main); https://github.com/gnuradio/gnuradio-companion (GRC) | Python (GRC) + C++ (gr-qtgui) | Qt (via gr-qtgui) | Visual flowgraph editor (GRC) and QT-based graphical sinks (time, freq, waterfall, constellation, eye, histogram) for flowgraphs via gr-qtgui. Not a turnkey receiver, but an excellent reference for an SDR *DSP pipeline* architecture, block design, and GUI sinks. RTL-SDR sink available as `gr-osmosdr` plugin. |

### Python / Web-based SDR apps

| Project | URL | Language | GUI | Notes |
|---------|-----|----------|-----|-------|
| **OpenWebRX** | https://github.com/jketterl/openwebrx | Python (server) + HTML/JS | Web (Canvas, WebSocket, Web Audio) | Multi-user web-based SDR receiver; RTL-SDR, SDRplay, Airspy, HackRF, LimeSDR, PlutoSDR; wide demodulator set. |
| **OpenWebRX+** | https://github.com/luarvique/openwebrx | Python + web | Web | Extended OpenWebRX: noise reduction, scanner, built-in decoders (FAX, SSTV, AIS, ADS-B, ACARS, VDL2, HFDL, POCSAG, RDS, CW, RTTY, SITOR-B), chat, MP3 recorder, maps, HTTPS. |
| **QSpectrumAnalyzer** | https://github.com/xmikos/qspectrumanalyzer | Python | PyQtGraph (PyQt/PySide) | Spectrum analyzer GUI for multiple SDR backends (soapy_power, rtl_power, hackrf_sweep, rx_power); near real-time continuous measurement, waterfall, export. Useful reference for a *dedicated spectrum analyzer* UI. |
| **PySDR** (777arc) | https://github.com/777arc/PySDR | Python | PyQt (example) | Open-source SDR/DSP textbook with Python examples; Chapter 23 builds a real-time PyQt/PyQtGraph spectrum analyzer (time/freq/waterfall) for PlutoSDR/USRP/simulation. Good reference for DSP + visualization patterns. |

### Notes when using these as references

- **Adapt, don't copy:** architectures and DSP blocks translate across languages; Studio/GUI code does not.
- **GUI-framework choice:** Rust-native SDR GUIs cluster on **egui** (RustIQ, gui_sdr_gps_sim, nrsc5-studio-dockable) and **wgpu** (SDRoxide). Study the one closest to your chosen framework — for us that's slint, so the wgpu-based SDRoxide is most useful for **GPU-accelerated spectrum/waterfall patterns** (with the caveat that wgpu has the Pi 4/5 and old-Intel hardness we flagged), while the egui ones are the closest analogs if we ever fall back to egui.
- **DSP pipeline patterns:** FutureSDR, GNU Radio, and `rustradio` show block-graph / stream-processing idioms worth borrowing for the DSP/device layer, even if you never use their GUIs.
- **SDR++'s Dear ImGui + plugin architecture** is a well-regarded reference for a fast, modular cross-platform SDR host (useful for the modular/plugin thinking, even though we're using slint).
- **Web SDR (OpenWebRX family)** shows a server/backend + browser client split that may be useful if we want remote/mobile access later.
- **Star counts** are approximate as of late 2026; check the repos directly for current activity.
- **Terminal companion:** **sdrtop** (ratatui) is a reminder that a terminal UI can be a lower-cost complementary view (S-meter, frequency readouts, spectrum) alongside the main slint GUI — worth revisiting if we ever want a CLI companion.

---

*Linked from [`claude.md`](./claude.md).*
