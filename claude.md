# Claude Guide — RustySDR

Instructions for AI coding agents (Claude Code, etc.) and humans working in this repo.
Follow these to keep the code idiomatic, well-structured, and consistent. Read them
before writing or changing Rust, and apply the spirit (not just the letter) of each rule.

---

## 1. Project Overview

**RustySDR** is a **software-defined radio (SDR)** application in Rust with a **graphical
user interface (GUI)**. It is a **binary crate** (see `src/main.rs`), not a library.

Domain goals (typical for an SDR app — adjust as the design matures):
- Capture / stream samples from an SDR device (e.g. RTL-SDR, HackRF, Airspy) via a crate
  like `sdr` / `rust-sdr` / a native binding.
- DSP pipeline: FFT, spectrum / waterfall / demod visualization, frequency tuning.
- A live, responsive GUI to control frequency, gain, demodulator, and view spectra.
- Keep the DSP / capture logic **decoupled from the GUI** so it stays testable.

Current state: minimal scaffold — `src/main.rs` prints "Hello, world!", no dependencies,
edition `2024`. Grow it incrementally; don't rip out working code without reason.

**Guiding principle:** idiomatic Rust, small focused modules, pure/testable core, GUI as a
thin layer over it. Prefer the boring, familiar solution over a clever one.

---

## 2. Build, Test, Lint, Run

Always know these before and after changing code:

```bash
cargo build                 # compile (debug)
cargo run                   # run the app
cargo build --release       # optimized build
cargo test                  # unit + integration tests
cargo test --release        # release-mode tests
cargo clippy --all-targets -- -D warnings   # lint: treat warnings as errors
cargo fmt                   # format (rustfmt, default style)
cargo doc --open            # build rustdoc
cargo fmt --check           # CI-style format check
cargo build --workspace     # if/when we become a workspace
```

**Gate before handing back code** (do this every time):
1. `cargo fmt` — code is formatted.
2. `cargo clippy --all-targets -- -D warnings` — no clippy warnings.
3. `cargo test` — all tests pass.
4. `cargo build --release` — compiles cleanly.

If `cargo clippy` or `cargo fmt` edit files, re-run `cargo test` to confirm nothing broke.

---

## 3. Language & Style (Idiomatic Rust)

Follow the default Rust style ([Rust Style Guide][3], basis of `rustfmt`). Key rules:

- **Formatting:** 4-space indent, max line width **100 chars**, trailing commas in
  multi-line lists, block-style indentation, no trailing whitespace. Run `cargo fmt` — don't
  hand-format.
- **Borrow over clone.** Accept `&str` not `String`, `&[T]` not `&Vec<T>` / `Vec<T>` when only
  reading. Clone deliberately, by reflex only when cheap and simple.
- **Prefer iterators / combinators** (`map`, `filter`, `sum`, `fold`, `collect`) over manual
  index loops. Chain `.iter()` and adapter methods instead of `while`/`for` with counters.
- **Prefer the `?` operator and `Result`** over `.unwrap()` / `.expect()` in library/logic code.
  Use `unwrap`/`expect` only where failure truly means a programming bug (e.g. reading a
  constant you control). In the GUI's thin top-level, `.expect("…")` with a clear message is OK.
- **`match` exhaustively.** Handle every enum variant; add a `_ =>` / `unreachable!()` /
  `unimplemented!()` when a case is impossible, with a comment explaining why. Never leave a
  dangling `if let` where `match` is clearer.
- **Derive standard traits** when sensible: `#[derive(Debug, Clone, PartialEq, Eq, Hash)]` and,
  for numbers, `PartialOrd/Ord`. Implement `Default` explicitly rather than `#[derive(Default)]`
  when the derived value is wrong (e.g. `0` is not a valid default).
- **Small functions, one responsibility.** Extract logic into named functions; keep `main()`
  as a thin top-level orchestrator that calls `run()` and handles the final `Result`.
- **`let … else`** for early returns on failures (stable since Rust 1.65).
- **Newtypes / value types** for domain quantities (e.g. `Hz`, `Frequency`) to avoid mixing up
  units and to get free trait impls — rather than `u32`/`f64` everywhere.
- **Naming:** `snake_case` for items/functions, `UpperCamelCase` for types/traits,
  `SCREAMING_SNAKE_CASE` for constants, `camelCase` for field names (per RFC 430 / style guide).

**Read:** [Rust Style Guide][3], [Rust API Guidelines][9], [rust-unofficial patterns][4].

---

## 4. Error Handling

- **Library / core logic:** return `Result<T, E>` with a domain-specific error type.
- Use **`thiserror`** to define crate-local error enums (cheap, focused):
  ```rust
  use thiserror::Error;
  #[derive(Debug, Error)]
  pub enum SdrError {
      #[error("failed to open device: {0}")]
      Device(String),
      #[error("capture error: {0}")]
      Capture(#[from] std::io::Error),
  }
  pub type Result<T> = std::result::Result<T, SdrError>;
  ```
- Use **`anyhow`** at the application/top-level boundary where you don't need structured errors
  (e.g. `main`, config loading), with `.context("…")` / `.with_context()` to add location.
- Propagate with `?`. Add context so error chains tell a story (source → step → meaning).
- **Panicking:** only where recovery is impossible and it signals a bug. Document `# Panics` and
  `# Errors` / `# Safety` on public items ([M-CANONICAL-DOCS][2]).

**Read:** [sabaoon best practices][1], [rust-unofficial idioms][4].

---

## 5. Project Structure

Prefer focused modules over one big `main.rs`. Suggested layout (adapt as needed):

```
src/
├── main.rs            # thin: build App, run, map Result -> exit/logging
├── app.rs             # App state, top-level run() loop / wiring
├── error.rs           # SdrError / Result, thiserror types
├── config.rs          # CLI args, settings persistence
├── device/            # SDR hardware abstraction
│   └── mod.rs
├── dsp/               # pure, testable DSP (FFT, filters, decimation)
│   └── mod.rs
├── gui/               # GUI layer (framework-specific)
│   └── mod.rs
└── (unit tests alongside each module: `#[cfg(test)] mod tests`)
```

- Each module gets its own file (or `module/mod.rs` directory) — no 1000-line files.
- Keep **pure DSP/device code in a `lib`/crate or plain modules with no GUI dependency** so tests
  don't need a window. Consider a `src/lib.rs` + thin `main.rs` re-export so integration tests can
  import the core without launching the GUI.
- Use `pub use` to re-export a clean public surface; avoid `pub mod` leaking internals.
- Prefer `examples/` over copy-pasting runnable snippets into README/tests.

---

## 6. GUI Guidance

The GUI is the most likely source of non-idiomatic code here — keep it thin over a testable core.
GUI plans, framework candidates, dependencies, and the SDR projects we're studying are tracked in
a dedicated doc: [`gui_plan.md`](./gui_plan.md). Read it before touching GUI code.

### Choosing a framework (decision pending)

The Rust GUI ecosystem is not yet 1.0-stable; `egui`/`iced` are still `0.x` and ship frequent
small breaking changes [5][6][32][33][36][37][39]. Pick **one** and stay consistent (none is mature
enough to be a safe default).

- **`egui` + `eframe`** (latest ~0.37 / eframe 0.37) [34][36]: immediate mode, pure Rust, renders to a
  canvas via wgpu (default) or glow [34][36]. The UI function reruns every frame from live state —
  no callbacks/handles to keep in sync. Best for tools/prototypes and apps where shipping fast and
  integrating into an existing render loop matters more than a polished native look; AccessKit a11y
  available; WASM target possible via eframe [34][36]. egui is not a framework — it's a library you
  call into [36]. Caveat: egui "interfaces are still in flux" and new releases have breaking changes [36].
- **`iced`** (0.14.0, released 2025-12-07) [32][33][35][37]: Elm-style declarative/reactive
  (state → messages → view → update); wgpu (default) / tiny-skia software fallback [32][33][37][38].
  Good for predictable state flow and first-class async actions, but still "experimental" with docs
  sparse relative to API breadth [32][37][39][41]. Used by COSMIC desktop and a growing set of Rust apps [37].
- **`slint`** (1.19.0 / 1.19.1) [42][43][44][48][50][51][52]: declarative DSL (`.slint` markup) + Rust
  logic; stable 1.x API (no breaking changes between minor releases) — the most mature option here [50][52].
  skia / femtovg / software renderers [42][44]. Good for a polished cross-platform app with declarative
  UI separated from business logic [44][47]. Watch the license: GPLv3, or royalty-free (desktop/mobile/web,
  free but requires attribution), or paid (embedded) [42][43][50][53]. Slint editions (1.19) let you opt
  into improvements while keeping existing code working [46].
- **`gpui`** (0.2.x, pre-1.0) [40]: Zed's hybrid immediate+retained GPU-accelerated framework (Metal/
  Vulkan/DX); high performance and modern DX, but still pre-1.0 and tied to Zed's evolution — use with
  caution for a standalone app today [40].
- **`tray-icon`** (0.27) [45]: supplementary system-tray support (not a full GUI) — useful later if we
  want minimize-to-tray / status / quick actions. Not a replacement for the main GUI [45].

**Decision criteria:**

- **Fast to ship / tools-like / easiest integration:** lean toward **egui + eframe** [34][36].
- **Predictable state flow / Elm-like discipline / async actions:** lean toward **iced** [32][37][39].
- **Stable API / polished cross-platform / declarative UI separated from logic:** lean toward **slint** —
  first verify the license fits the intended distribution [42][43][50][53].
- **Tray support (later):** **tray-icon** [45].

**Milestone decision:** commit to one framework before adding GUI code. Document the decision in
[`gui_plan.md`](./gui_plan.md) and update `Cargo.toml` + this doc accordingly. Until then, keep the GUI
module as a placeholder naming the candidate and the reason. Run `cargo test` after any GUI-related
change; if adding/updating GUI deps, re-check `cargo build --release` (claude.md §2).

**Pattern (works for any of the above):**

```text
┌──────────────┐   messages/events   ┌──────────────┐
│  GUI layer   │ ◀────────────────── │  App state   │
│  (framework) │   ────────────────▶ │  (plain Rust │
└──────────────┘                     │   struct)    │
         │                           └──────┬───────┘
         │ calls                        updates / calls
         ▼                                  ▼
┌─────────────────────┐            ┌─────────────────────┐
│  device / dsp /      │            │  device / dsp /      │
│  services (pure)     │◀─────────▶│  services (pure)     │
└─────────────────────┘   calls    └─────────────────────┘
```

- **State = plain Rust struct(s)** (not owned by the GUI toolkit). The GUI renders from / mutates
  this state. This keeps state testable without a window.
- **Model side effects as messages** (e.g. `Message::Tune(Hz)`, `Message::Sample(Vec<c_float>)`).
  The `update`/handler converts a message into a state change or a background task.
- **Do heavy DSP / FFT off the render loop.** For live audio-rate data, compute in a background
  task/thread and hand results to the UI via a channel or an atomically-swapped buffer; redraw only
  when new data arrives.
- **Keep the GUI framework behind a `gui/` module** so the core doesn't import it.
- **Accessibility / input**: note per-framework caveats (e.g. egui lacks some a11y; WebView
  frameworks get it for free) — pick accordingly ([Rust GUI Landscape][6]).

---

## 7. Concurrency & Async

- SDR capture is high-throughput: use threads/channels (e.g. `std::sync::mpsc` or `crossbeam`) to move
  samples from a capture thread to DSP to GUI. Prefer channels over shared mutable state.
- Shared state across threads: `Arc<Mutex<T>>` / `Arc<RwLock<T>>`; keep critical sections small.
- If using async (e.g. `tokio`) for I/O, keep `Send` bounds explicit and understand yield points.
- Don't block the GUI's event/render loop on long work — offload it.

---

## 8. Dependencies

- Edit `Cargo.toml` deliberately. Set `edition = "2024"` (already set) and document why each dep exists.
- Prefer small, well-maintained crates; prefer pure-Rust where it avoids native build headaches.
- Keep the GUI framework and DSP helpers separate from the core so the core builds with zero deps.
- Prefer `pub use` re-exports to present a clean API surface; avoid broad `pub mod` leakage.

---

## 9. Testing

- **Unit tests** inline via `#[cfg(test)] mod tests` next to each module — test pure functions (FFT
  sanity, filter coefficients, frequency math, parsing) directly.
- **Integration tests** in `tests/` exercise the public API of the core crate.
- Prefer **property-based tests** (`proptest`) for algorithms with invariants.
- GUI logic that's modeled as state + pure `update(msg)` can be tested without a real window.
- Aim for fast, deterministic unit tests; keep heavier/real-hardware tests behind a feature flag.

---

## 10. Documentation & Comments

- Public items get `///` doc comments with canonical sections where relevant:
  `# Examples`, `# Errors`, `# Panics`, `# Safety` ([M-CANONICAL-DOCS][2]).
- First doc sentence ≤ 15 words and skimmable ([M-FIRST-DOC-SENTENCE][2]).
- Line comments (`//`) explain *why* for non-obvious logic (DSP tricks, performance notes, `SAFETY:`
  for `unsafe`). Keep them concise.
- Prefer a `README.md` with build/run/test instructions and architecture notes.

---

## 11. Before You Finish

- [ ] `cargo fmt` applied.
- [ ] `cargo clippy --all-targets -- -D warnings` clean.
- [ ] `cargo test` passes.
- [ ] `cargo build --release` compiles.
- [ ] New module has a file (or `mod.rs`) and the tree stays shallow.
- [ ] GUI state lives in plain Rust structs; heavy work is off the render loop.
- [ ] Public functions have docs; error types are meaningful.

---

## 12. Reference Projects (Open-Source SDR GUI Apps)

Study these while designing RustySDR. Many are C++/Python/Web; the Rust-native ones are
especially useful as direct comparisons for architecture and GUI-framework choice.

### Rust-native SDR GUIs (closest parallels)

| Project | URL | Language | GUI | Notes |
|---------|-----|----------|-----|-------|
| **SDRoxide** | https://github.com/dividebysandwich/sdroxide | Rust | wgpu (GPU-based UI) | Full SDR transceiver: GPU panadapter, dual VFOs, neural noise reduction (DeepFilterNet3/RNNoise), FT8/JS8/Winlink, satellite Doppler tracking, 3D space-weather globe, web client. A strong example of a serious Rust-native SDR app. |
| **RustIQ** | https://github.com/B1tWhys/RustIQ | Rust | egui | Cross-platform SDR receiver with waterfall, built on `rustradio`; GQRX-like; RTL-SDR support planned. Directly comparable if picking egui. |
| **gui_sdr_gps_sim** | https://github.com/okiedocus/gui_sdr_gps_sim | Rust | egui / eframe | GNSS signal simulator transmitting GPS L1 C/A, BeiDou B1C, Galileo E1 via HackRF; route creation, sky plot, map tracking. Good example of egui for a narrow SDR-adjacent tool. |
| **nrsc5-studio-dockable** | https://github.com/ferrellsl/nrsc5-studio-dockable | Rust | egui | HD Radio reception/decoded/visualization with RTL-SDR/SDRplay/HackRF; wraps `nrsc5` decoder; dockable, detachable OS-level windows. |
| **hdfm** | https://github.com/KYDronePilot/hdfm | Rust | native Rust GUI (framework unspecified) | Live weather/traffic/artist/station metadata from HD Radio (NRSC-5) stations via RTL-SDR; car-stereo-styled UI. |
| **sdrtop** | https://github.com/musithang/sdrtop | Rust | TUI (ratatui) | Terminal SDR hardware monitor: live spectrum, waterfall, bench-style instruments (S-meter, frequency readouts), config presets/themes; verified on HackRF One and RTL-SDR, SoapySDR backend in beta. Shows terminal-based SDR monitoring is viable; useful if building a CLI companion. |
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
| **SDR++** | https://github.com/AlexandreRouma/SDRPlusPlus | C++ | Dear ImGui | Cross-platform, bloat-free SDR receiver; multi-VFO, SIMD DSP, plugin architecture; supports RTL-SDR, Airspy, HackRF, SDRplay, LimeSDR, BladeRF, PlutoSDR via SoapySDR or dedicated modules. ~6.6k stars. A strong reference for modular architecture and ImGui usage in an SDR app. |
| **CubicSDR** | https://github.com/cjcliffe/CubicSDR | C++ | wxWidgets | Cross-platform SDR; multi-VFO, spectrum + waterfall, AM/FM/CW/SSB demod; hardware via SoapySDR modules; direct sampling for RTL-SDR. ~2.3k stars. |
| **sdrangel** | https://github.com/f4exb/sdrangel | C++ | Qt5 / OpenGL | SDR Rx/Tx frontend + signal analyzer; Airspy, BladeRF, HackRF, LimeSDR, PlutoSDR, RTL-SDR, SDRplay, FunCube; digital modes (DMR, D-Star, M17, P25, NXDN); server mode with REST API and AI/MCP server support. ~4.2k stars. |
| **GQRX** | https://github.com/gqrx-sdr/gqrx | C++ | Qt 5/6 | SDR receiver powered by GNU Radio + Qt; RTL-SDR, Airspy, HackRF, BladeRF, USRP, SDRplay; AM/SSB/CW/FM-N/FM-W (incl. NOAA APT), FFT plot + waterfall, remote control, UDP streaming. ~3.7k stars. The RustIQ project explicitly cites GQRX as a model. |
| **GNU Radio + GRC + gr-qtgui** | https://github.com/gnuradio/gnuradio (main); https://github.com/gnuradio/gnuradio-companion (GRC) | Python (GRC) + C++ (gr-qtgui) | Qt (via gr-qtgui) | Visual flowgraph editor (GRC) and QT-based graphical sinks (time, freq, waterfall, constellation, eye, histogram) for flowgraphs via gr-qtgui. Not a turnkey receiver, but an excellent reference for an SDR *DSP pipeline* architecture, block design, and GUI sinks. RTL-SDR sink is available as `gr-osmosdr` plugin. |

### Python / Web-based SDR apps

| Project | URL | Language | GUI | Notes |
|---------|-----|----------|-----|-------|
| **OpenWebRX** | https://github.com/jketterl/openwebrx | Python (server) + HTML/JS | Web (Canvas, WebSocket, Web Audio) | Multi-user web-based SDR receiver; RTL-SDR, SDRplay, Airspy, HackRF, LimeSDR, PlutoSDR; wide demodulator set. |
| **OpenWebRX+** | https://github.com/luarvique/openwebrx | Python + web | Web | Extended OpenWebRX: noise reduction, scanner, built-in decoders (FAX, SSTV, AIS, ADS-B, ACARS, VDL2, HFDL, POCSAG, RDS, CW, RTTY, SITOR-B), chat, MP3 recorder, maps, HTTPS. |
| **QSpectrumAnalyzer** | https://github.com/xmikos/qspectrumanalyzer | Python | PyQtGraph (PyQt/PySide) | Spectrum analyzer GUI for multiple SDR backends (soapy_power, rtl_power, hackrf_sweep, rx_power); near real-time continuous measurement, waterfall, export. Useful reference for a *dedicated spectrum analyzer* UI. |
| **PySDR** (777arc) | https://github.com/777arc/PySDR | Python | PyQt (example) | Open-source SDR/DSP textbook with Python examples; Chapter 23 builds a real-time PyQt/PyQtGraph spectrum analyzer (time/freq/waterfall) for PlutoSDR/USRP/simulation. Good reference for DSP + visualization patterns. |

### Notes when using these as references

- **Adapt, don't copy:** architectures and DSP blocks translate across languages; Studio/GUI code does not.
- **Framework decisions and dependency details** are tracked in [`gui_plan.md`](./gui_plan.md); study the referenced SDR projects there too.
- **GUI-framework choice:** Rust-native SDR GUIs cluster on **egui** (RustIQ, gui_sdr_gps_sim, nrsc5-studio-dockable) and **wgpu** (SDRoxide). Study the one closest to your chosen framework.
- **DSP pipeline patterns:** FutureSDR, GNU Radio, and `rustradio` show block-graph / stream-processing idioms worth borrowing for the DSP/device layer, even if you never use their GUIs.
- **SDR++'s Dear ImGui + plugin architecture** is a well-regarded reference for a fast, modular cross-platform SDR host.
- **Web SDR (OpenWebRX family)** shows a server/backend + browser client split that may be useful if you want remote/mobile access later.
- **Star counts** are approximate as of late 2026; check the repos directly for current activity.

---


---
### Sources

[1] Idiomatic Rust: Writing Safe and Performant Code — https://www.sabaoon.dev/blog/rust-best-practices
[2] Pragmatic Rust Guidelines — Documentation — https://microsoft.github.io/rust-guidelines/guidelines/docs/
[3] The Rust Style Guide — https://doc.rust-lang.org/beta/style-guide/index.html
[4] Idioms — Rust Design Patterns (unofficial) — https://rust-unofficial.github.io/patterns/idioms/
[5] Rust GUI Apps: Tauri, egui, Slint and Iced — https://rusttutorial.org/gui-apps/
[6] The Rust GUI Landscape in 2026: Picking Your Framework — https://wrenlearnsrust.com/posts/2026-03-11-rust-gui-landscape-2026.html
[7] Iced — A cross-platform GUI library for Rust — https://iced.rs/
[8] Introduction — iced book — https://book.iced.rs/
[9] Rust Coding Conventions and Learning Resources — https://buildsoftwaresystems.com/post/rust-coding-conventions-learning-resources/
[10] SDRoxide — https://github.com/dividebysandwich/sdroxide
[11] RustIQ — https://github.com/B1tWhys/RustIQ
[12] gui_sdr_gps_sim — https://github.com/okiedocus/gui_sdr_gps_sim
[13] nrsc5-studio-dockable — https://github.com/ferrellsl/nrsc5-studio-dockable
[14] hdfm — https://github.com/KYDronePilot/hdfm
[15] sdrtop — https://github.com/musithang/sdrtop
[16] FutureSDR — https://github.com/futuresdr/futuresdr
[17] rtl-sdr-rs — https://github.com/ccostes/rtl-sdr-rs
[18] rs-rtl — https://docs.rs/rs-rtl
[19] rustradio (ThomasHabets) — https://github.com/ThomasHabets/rustradio
[20] RustRadio (awelkie) — https://github.com/awelkie/rustradio
[21] SDR++ — https://github.com/AlexandreRouma/SDRPlusPlus
[22] CubicSDR — https://github.com/cjcliffe/CubicSDR
[23] sdrangel — https://github.com/f4exb/sdrangel
[24] GQRX — https://github.com/gqrx-sdr/gqrx
[25] GNU Radio — https://github.com/gnuradio/gnuradio
[26] GNU Radio Companion — https://github.com/gnuradio/gnuradio-companion
[27] gr-qtgui — https://github.com/gnuradio/gnuradio/tree/main/gr-qtgui
[28] OpenWebRX — https://github.com/jketterl/openwebrx
[29] OpenWebRX+ — https://github.com/luarvique/openwebrx
[30] QSpectrumAnalyzer — https://github.com/xmikos/qspectrumanalyzer
[31] PySDR — https://github.com/777arc/PySDR

[32] iced 0.14.0 - Docs.rs — https://docs.rs/crate/iced/latest
[33] iced 0.14.0 - Docs.rs (builds) — https://docs.rs/crate/iced/latest/builds
[34] iced 0.14.0 - Docs.rs (features) — https://docs.rs/crate/iced/latest/features
[35] iced_runtime 0.14.0 - Docs.rs — https://docs.rs/crate/iced_runtime/latest
[36] iced 0.14.0 - Docs.rs (CHANGELOG) — https://docs.rs/crate/iced/latest/source/CHANGELOG.md
[37] iced — A cross-platform GUI library for Rust — https://iced.rs/
[38] iced - Rust - Docs.rs — https://docs.rs/iced/latest/iced/
[39] GitHub - iced-rs/iced: A cross-platform GUI library for Rust — https://github.com/iced-rs/iced
[40] Iced 0.14 Released For Popular Rust Cross-Platform GUI Library — https://www.phoronix.com/news/Iced-0.14-Rust-GUI-LIbrary
[41] eframe - Rust - Docs.rs — https://docs.rs/eframe/latest/eframe/
[42] egui: an easy-to-use GUI in pure Rust — https://github.com/emilk/egui
[43] gpui - Rust - Docs.rs — https://docs.rs/gpui/latest/gpui/
[44] tray_icon - Rust - Docs.rs — https://docs.rs/tray-icon/latest/tray_icon/
[45] slint 1.19.0 - Docs.rs — https://docs.rs/crate/slint/latest
[46] crates.io: Rust Package Registry (slint) — https://crates.io/crates/slint
[47] Slint | Declarative GUI for Rust, C++, JavaScript & Python — https://slint.dev/
[48] slint - Rust - Docs.rs — https://docs.rs/slint/latest/slint/index.html
[49] Releases · slint-ui/slint · GitHub — https://github.com/slint-ui/slint/releases
[50] Slint 1.19 Released — Slint Blog — https://slint.dev/blog/slint-1.19-released
[51] GitHub - slint-ui/slint: Slint is an open-source declarative GUI toolkit — https://github.com/slint-ui/slint
[52] Slint | Declarative Rust GUI — https://slint.dev/declarative-rust-gui
[53] Pricing - slint.dev — https://slint.dev/pricing
