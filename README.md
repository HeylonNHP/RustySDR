# RustySDR

A software-defined radio (SDR) receiver for RTL-SDR dongles, written in Rust. Plug in a dongle,
pick a station, and listen, with a live spectrum and waterfall to see what is on the air.

> **Early development.** RustySDR works, and it is used on a real radio, but it is not finished.
> Expect rough edges, missing features and changes between versions. See [Status](#status) for
> what has and has not been tried.

## What it does

- **Listens** to wide FM, narrow FM, AM and SSB (USB/LSB), with a choice of channel width,
  de-emphasis, a tone control, audio cuts, noise reduction for the narrow modes, a squelch (with an optional "no squelch tail"), and a
  stereo decoder for broadcast FM.
- **Shows** a spectrum and a scrolling waterfall. Click on either to tune, scroll to step, or type
  a frequency. Drag the strip between them to give either more room.
- **Scans** a range of frequencies or a list of channels, stopping on whatever opens the squelch.
  Channel lists import and export as CSV.
- **Records** the audio to FLAC or WAV, optionally skipping the silence.
- **Controls the radio:** sample rate, tuner filter, gain, frequency correction (ppm), direct
  sampling, bias tee and more, in a side panel whose sections fold away.
- **Remembers** how you left things, in a plain `config.toml` you can edit.
- **Runs on modest hardware.** The DSP is all on the CPU and the window can draw in software, so
  it is aimed at old laptops and the Raspberry Pi as well as new machines.

## Status

Early development. A first version receives wide and narrow FM, AM and SSB from an RTL-SDR, with a
window showing the spectrum and waterfall (AM and SSB are not yet tried on a radio). It has been
tried on one Linux development PC; Windows, the Raspberry Pi and the 2010 laptop are not yet
confirmed. [`HANDOFF.md`](./docs/HANDOFF.md) says where the work is up to, and
[`SUPPORT_RECORD.md`](./docs/SUPPORT_RECORD.md) lists what has been measured on which machine.

**Aimed at:** Windows and Linux (Wayland and X11), from 2010 first-generation Core i laptops and
the Raspberry Pi 4 and 5 up to current desktops. Only one RTL-SDR (tested with an RTL-SDR Blog V4)
has been used so far. Other radios are not supported yet.

## Getting started

You need an RTL-SDR dongle and an antenna. A radio is not required to try the program: see
"Without a radio" below.

1. **Install Rust** from [rustup.rs](https://rustup.rs). The project pins its compiler version, so
   the first build downloads the right one.
2. **Install `librtlsdr`**: `rtl-sdr` on Arch, `librtlsdr-dev` on Debian, Ubuntu and Raspberry Pi
   OS. On Linux the window also needs the fontconfig development files (`libfontconfig1-dev`, or
   `fontconfig` on Arch), and sound needs the ALSA headers (`libasound2-dev`, or `alsa-lib` on
   Arch). Windows needs a few more steps, in [`docs/BUILD.md`](./docs/BUILD.md).
3. **Build and run:**

   ```bash
   git clone https://github.com/HeylonNHP/RustySDR.git
   cd RustySDR
   cargo run --release
   ```

4. Pick your radio if more than one is plugged in, press **Start**, and type a frequency (for
   example `100.1` for an FM station).

On Linux you may need permission to use the USB radio; if the program says it has no permission,
see the notes in [`docs/BUILD.md`](./docs/BUILD.md#linux).

### Without a radio

```bash
cargo run --release --no-default-features
```

builds without the radio library. Add `-- --synthetic --start` to hear a made-up 1 kHz station and
check the sound.

## Using it

- **Tune** by typing a frequency, with Up, Down or the scroll wheel over a frequency box, or by
  clicking on the spectrum or waterfall.
- **The side panel** sets the radio, the receiver, the audio and recording, the display and
  verbose logging. Each section folds shut by clicking its heading. `Hide panel` clears the
  window for the pictures.
- **Scanner…** opens a window for scanning a range or a channel list. The scanner moves the VFO
  to peaks that rise above your threshold, then holds if the squelch opens.
- A red note under the top bar says when samples are being lost.

Useful command-line options (`--help` lists them all):

```bash
cargo run --release -- --tune 100.1            # start on another station
cargo run --release -- --tune 100.1 --start    # start receiving straight away
cargo run --release -- --scan --record         # start, scan, and record what is heard
cargo run --release -- --synthetic --start     # try it without a radio (a made-up station)
cargo run --release -- --probe-radio 5         # check that the radio delivers samples
cargo run --release -- --measure 60            # measure how the machine copes for a minute
```

`--start`, `--scan` and `--record` act as the window opens; `--scan` and `--record` start the
receiver first, and `--scan` uses the range or channel list the scanner window was left with, with
the usual tuning step for the mode. As with its button, the squelch must be on (add
`--squelch -40` if it was left off). `--tune`, `--mode`, `--width`, `--de-emphasis`, `--squelch`,
`--volume`, `--gain` and `--dc-block` replace what was saved, for that run; changing anything in
the window then saves the receiver as it is. If the receiver cannot start (no radio, or several
to choose from), nothing is scanned or recorded. Closing the window stops everything and finishes
a recording's file. On Linux, so does Ctrl-C.

## Configuration

Settings are read from `config.toml` in the platform's config directory (on Linux,
`~/.config/RustySDR/`; on Windows, `%APPDATA%\RustySDR\`), which is created on first run. To use
another directory, pass `--config-dir <path>` or set `RUSTYSDR_CONFIG_DIR`.

The window writes what you change back into that file, keeping your comments: the display and
panel layout, the window size, the sample rate, tuner filter and delay, and, in `[session]`, how the
receiver was left. Delete `[session]` to go back to the starting values. A commented example of
every setting is in [`examples_config/config.toml`](./examples_config/config.toml).

## Building and developing

Full build instructions per platform, including getting `librtlsdr` and its driver set up on
Windows, are in [`docs/BUILD.md`](./docs/BUILD.md). To build without radio support, add
`--no-default-features`.

```bash
cargo check
cargo build --release
cargo test
```

For maximum runtime speed on the build host only (do not ship to older hardware —
`-C target-cpu=native` from `.cargo/config.toml` can raise an illegal-instruction
error on CPUs that lack the enabled features):

```bash
cargo build --profile maxspeed
cargo run --profile maxspeed
```

`slint` compiles `.slint` UI files to Rust at build time, so UI errors surface as ordinary
Rust compile errors in the build output. [`CLAUDE.md`](./CLAUDE.md) holds the coding conventions
and the checks a change must pass (format, clippy, tests, release build, `cargo deny`).

### Documentation

| Document | Contents |
|---|---|
| [`HANDOFF.md`](./docs/HANDOFF.md) | Where the work is up to, and setup on a new machine |
| [`BUILD.md`](./docs/BUILD.md) | Build instructions, per platform |
| [`PRODUCT_SCOPE.md`](./docs/PRODUCT_SCOPE.md) | Product scope, supported-platform intent, first-run path, and proposed acceptance criteria |
| [`ARCH_PLAN.md`](./docs/ARCH_PLAN.md) | Architecture, crate boundaries, DSP pipeline, device layer, fan-out, audio |
| [`GUI_PLAN.md`](./docs/GUI_PLAN.md) | GUI framework (slint), backends, waterfall feasibility, licensing decision |
| [`LOGGING_PLAN.md`](./docs/LOGGING_PLAN.md) | tracing stack, NDJSON schema, per-subsystem levels, hot-path rules |
| [`AUDIO_PLAN.md`](./docs/AUDIO_PLAN.md) | Audio subsystem: cpal + ringbuf + rubato, threading model, gating |
| [`TOOLING_PLAN.md`](./docs/TOOLING_PLAN.md) | Proposed linters, quality gates, and repo hygiene (proposal; not yet applied) |
| [`CONFIG_ARCH_DECISIONS.md`](./docs/CONFIG_ARCH_DECISIONS.md) | Settled decisions: config, presets, sessions, persistence |
| [`DSP_ARCH_DECISIONS.md`](./docs/DSP_ARCH_DECISIONS.md) | Settled decisions: threading, buffering, VFOs, minimum spec, MVP scope |
| [`MVP_PLAN.md`](./docs/MVP_PLAN.md) | Draft build order for the first working version |
| [`SUPPORT_RECORD.md`](./docs/SUPPORT_RECORD.md) | What has been measured on which machine |
| [`FEATURE_GAPS.md`](./docs/FEATURE_GAPS.md) | What other SDR software has that this does not yet (a survey, not a plan) |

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

## Contributing

Contributions are accepted under the same terms — the GNU General Public License, version 3
only. By submitting a contribution you agree to license it under GPL-3.0-only.
