# RustySDR

A software-defined radio (SDR) receiver written in Rust, with a cross-platform GUI.

RustySDR captures IQ samples from an SDR device, runs a CPU DSP pipeline (FFT →
spectrum/waterfall + demodulation), and renders the result in a GUI. It targets **Windows and
Linux (Wayland/X11)** and is explicitly designed to run on **low-end and old hardware**:
2010 first-generation Core i laptops (Arrandale, Ironlake graphics: SSE4.2 but no AVX, no
Vulkan, no DX12) and newer, including Intel HD 2000/3000, and Raspberry Pi 4/5 (vc4/v3d Mesa,
GLES 2.0/3.0, Vulkan 1.2 on Pi 5).

## Status

Early development. A first version receives wide and narrow FM, AM and SSB from an RTL-SDR, with a
window showing the spectrum and waterfall (AM and SSB are not yet tried on a radio). It has been tried on one Linux development PC; Windows, the
Raspberry Pi and the 2010 laptop are not yet confirmed. [`HANDOFF.md`](./docs/HANDOFF.md) says
where the work is up to.

| Document | Contents |
|---|---|
| [`PRODUCT_SCOPE.md`](./docs/PRODUCT_SCOPE.md) | Product scope, supported-platform intent, first-run path, and proposed acceptance criteria |
| [`ARCH_PLAN.md`](./docs/ARCH_PLAN.md) | Architecture, crate boundaries, DSP pipeline, device layer, fan-out, audio |
| [`GUI_PLAN.md`](./docs/GUI_PLAN.md) | GUI framework (slint), backends, waterfall feasibility, licensing decision |
| [`LOGGING_PLAN.md`](./docs/LOGGING_PLAN.md) | tracing stack, NDJSON schema, per-subsystem levels, hot-path rules |
| [`AUDIO_PLAN.md`](./docs/AUDIO_PLAN.md) | Audio subsystem: cpal + ringbuf + rubato, threading model, gating |
| [`TOOLING_PLAN.md`](./docs/TOOLING_PLAN.md) | Proposed linters, quality gates, and repo hygiene (proposal; not yet applied) |
| [`CONFIG_ARCH_DECISIONS.md`](./docs/CONFIG_ARCH_DECISIONS.md) | Settled decisions: config, presets, sessions, persistence |
| [`DSP_ARCH_DECISIONS.md`](./docs/DSP_ARCH_DECISIONS.md) | Settled decisions: threading, buffering, VFOs, minimum spec, MVP scope |
| [`HANDOFF.md`](./docs/HANDOFF.md) | Where the work is up to, and setup on a new machine |
| [`MVP_PLAN.md`](./docs/MVP_PLAN.md) | Draft build order for the first working version |
| [`STEP7_PLAN.md`](./docs/STEP7_PLAN.md) | The window: what is built and the detail for what is left |
| [`BUILD.md`](./docs/BUILD.md) | Build instructions, per platform |
| [`CLAUDE.md`](./CLAUDE.md) | Coding conventions, build/test/lint gate, dependency policy, anti-patterns |

## Configuration

Settings are read from `config.toml` in the platform's config directory, which is created on first
run. To use another directory, pass `--config-dir <path>` or set `RUSTYSDR_CONFIG_DIR`.

The window writes what you change back into that file, keeping your comments: the display and
panel layout, the window size, the sample rate, tuner filter and delay, and, in `[session]`, how the
receiver was left. Delete `[session]` to go back to the starting values.

## License

RustySDR is licensed under the **GNU General Public License, version 3 only**
(`GPL-3.0-only`). See [`LICENSE`](./LICENSE) for the full text.

This is a deliberate choice, not a default. The GUI is built with
[slint](https://slint.dev), which is offered under three licenses — GPLv3, a royalty-free
desktop-with-attribution license for closed-source desktop apps, and a paid license for
closed-source embedded products. RustySDR is open source and distributed as a whole, so it
takes slint's **GPLv3** option. The full reasoning, including the dependency-compatibility
audit, is in [`docs/GUI_PLAN.md` §7](./docs/GUI_PLAN.md).

The practical consequences:

- **The distributed binary is GPLv3.** It links slint under its GPLv3 option, so the combined
  work is GPLv3 as a whole. Anyone redistributing a RustySDR binary must also offer its
  corresponding source under GPLv3.
- **Every dependency must be GPLv3-compatible.** All crates in the planned dependency set
  are permissively licensed (MIT / Apache-2.0 / BSD / ISC / Zlib / Unicode-3.0), which
  combines cleanly into a GPLv3 work. The system C libraries used at runtime (ALSA,
  PulseAudio, PipeWire, JACK, librtlsdr, libhackrf, SoapySDR) are likewise GPLv3-compatible.
- **This is enforced mechanically, not by convention.** [`deny.toml`](./deny.toml) configures
  `cargo deny` with an allow-list of GPLv3-compatible licenses; `cargo deny check`
  fails if a dependency ever arrives with a license that would make the combined work
  non-GPLv3 (for example `GPL-2.0-only`, `AGPL-3.0-only`, or any proprietary license).

### Checking the dependency licenses

```bash
cargo install cargo-deny          # once
cargo deny check                  # licenses + bans + advisories + sources
```

`cargo deny check` runs all four checks configured in [`deny.toml`](./deny.toml) —
licenses, bans, advisories, and sources. It is part of the pre-commit gate (see
`CLAUDE.md` §2). Run it whenever a dependency is added or updated.

## Building

Full instructions, including getting `librtlsdr` and its driver set up on Windows, are in
[`docs/BUILD.md`](./docs/BUILD.md).

Radio support links against `librtlsdr`, so install it first: `rtl-sdr` on Arch,
`librtlsdr-dev` on Debian, Ubuntu and Raspberry Pi OS. To build without radio support, add
`--no-default-features`.

On Linux the window also needs the fontconfig development files (`libfontconfig1-dev`, or
`fontconfig` on Arch).

To open the window:

```bash
cargo run --release
```

It waits for Start, and opens as it was left; `--tune MHZ` starts on another station instead.

- **Tune** by typing a frequency, with Up, Down or the scroll wheel over a frequency box, or by
  clicking on the spectrum or waterfall.
- **The side panel** sets the radio (sample rate, tuner filter, an optional delay, gain, DC spike removal), the
  receiver (wide FM, narrow FM, AM, USB or LSB; channel width, tone control, AM detector, SSB
  levelling, de-emphasis, squelch with an optional zero tail), the volume, the display and
  verbose logging.
- A red note under the top bar says when samples are being lost.

`--measure 60` runs the receiver for a minute and prints how the machine coped; see
[`SUPPORT_RECORD.md`](./docs/SUPPORT_RECORD.md).

To check that your radio delivers samples:

```bash
cargo run --release -- --probe-radio 5
```

To hear a station (Enter stops it; sound output needs the ALSA headers on Linux):

```bash
cargo run --release -- --listen 100.1
```

`--synthetic` plays a made-up 1 kHz station instead of using a radio, which checks the sound
output without one. `--spectrum` adds a rough spectrum with the station marked, and the status line shows the
channel's level, which is the number `--squelch` is compared with. `--help` lists the other
options (mode, width, squelch, volume, gain).

```bash
cargo check
cargo build --release
cargo test
```

`slint` compiles `.slint` UI files to Rust at build time, so UI errors surface as ordinary
Rust compile errors in the build output.

## Contributing

Contributions are accepted under the same terms — the GNU General Public License, version 3
only. By submitting a contribution you agree to license it under GPL-3.0-only.
