# Where we are up to

Written 2026-12-01, updated 2026-12-05, for picking the work up on another PC. [MVP_PLAN.md](MVP_PLAN.md) has the full
detail of each step; this file says what is done, what is next and what to set up. Update it, or
delete it, as the work moves on.

**Step 7 (the window) is built.** The checks not yet reported back are under "Not yet tried" below.
How to add a control to the window is in [CLAUDE.md](../CLAUDE.md) §6.6.

## State

- All work since step 3 is on branch `docs/arch-todo-gaps`, not `master`. The user pushes; check
  the branch is up to date with GitHub before relying on another machine's copy. The CI results
  for this branch have not been checked from here.
- **MVP steps 1, 2, 3, 3b (logging), 4 (FM demodulation), 5 (audio) and 6 (spectrum) are built.** Played with the RTL-SDR on
  2026-12-03, all at volume 1: a mono station (94.3 MHz) and a low-power stereo transmitter with a
  pilot tone (106.6 MHz) sounded clean at `--gain 49.6`; 102.3 MHz was less clean on music, put
  down to spotty reception there (not confirmed). Not yet checked: automatic gain against fixed
  gain, squelch levels, long runs, Windows and the Pi.
- The program loads the config, logs a startup line and can check a radio. The window (steps 7a to 7e) controls the
  receiver (including the sample rate and tuner filter), shows the spectrum and waterfall, and
  opens as it was left. The user on 2026-12-05: "I'm satisfied so far." What has not been reported
  back is listed under "Trying step 7d and later" below.

| Crate | Has |
|---|---|
| `messages` | Checked value types, commands, events, state snapshot |
| `engine` | `device/`: the `Radio` and `SampleStream` traits; synthetic, file and RTL-SDR sources. `fanout/`: one ring per consumer of the sample stream. `dsp/`: the signal blocks. `demod/`: the FM, AM and SSB demodulators and their worker thread. `frontend.rs`: the switchable DC blocker. `delay.rs`: the optional paced delay ahead of the fan-out. `audio/`, `spectrum/`, `runner.rs` (the receive chain), `tuning.rs`, `controller.rs` (carries out the window's commands) |
| `settings` | Config loading, saving, migration (used by the program only) |
| `ui` | The window: `app.slint`, its view model, and the link to the message channels |
| root (`src/logging.rs`) | The NDJSON file, quiet terminal and the verbosity toggle; see [LOGGING_PLAN.md](LOGGING_PLAN.md) "As built" |
| root (`src/`) | `main.rs`; `gui.rs` (opens the window); `options.rs` (the command line's window options); `names.rs` (the config's names for settings); `probe.rs` for `--probe-radio` |

**Neural noise reduction (branch `neural-noise-reduction`, built and tried).** A second method
beside Spectral, chosen by the Method dropdown under Noise reduction: DPDFNet, run with `tract`,
its 9.7 MB model downloaded on request. Phases 1 to 3b and 4b are done; it sounds good on real
stations and does not run on a Raspberry Pi 4 but does on the 2010 laptop. It rests while the squelch
is closed. Plan, decisions and what is left: [NEURAL_NR_PLAN.md](NEURAL_NR_PLAN.md) (left: the
measured Neural-against-Spectral comparison, and a guard that puts a too-slow computer back on
Spectral). Notice: [THIRD_PARTY.md](THIRD_PARTY.md). Not tried: the download prompt in the real
window, and the download on Windows and macOS.

## Setting up the other PC

1. Install `rustup`. The compiler version comes from `rust-toolchain.toml` on first build.
2. Install the RTL-SDR library: `rtl-sdr` on Arch; `librtlsdr-dev` (and `rtl-sdr` for its tools) on
   Debian, Ubuntu or Raspberry Pi OS. [BUILD.md](BUILD.md) has the full instructions for each
   platform. On Windows the short version is that the radio needs the WinUSB driver, and the
   library needs to be on the linker's search path.
3. Clone, switch to the working branch and check:

```bash
git clone https://github.com/HeylonNHP/RustySDR.git
cd RustySDR
git switch docs/arch-todo-gaps
```

```bash
cargo test
```

4. With the radio plugged in:

```bash
cargo run --release -- --probe-radio 5
```

```bash
cargo test -p engine --features rtlsdr -- --ignored --test-threads=1
```

"No permission" means the udev rules are missing; "in use" can mean the kernel's TV-tuner driver
(`dvb_usb_rtl28xxu`) has claimed the radio and needs blacklisting.

Later steps need more system packages: ALSA development files for step 5 (`alsa-lib` on Arch,
`libasound2-dev` on Debian), and fontconfig's for step 7
(`fontconfig`, or `libfontconfig1-dev`).

Config lives outside the repository (`~/.config/RustySDR/` on Linux), so it does not travel with it.

For the gates, also `cargo install cargo-deny typos-cli lychee`.

## Remaining steps

| Step | Build | Done when | Radio |
|---|---|---|---|
| 7. GUI | 7a to 7e built, and sample rate and tuner filter controls, saving of what was tuned; some checks not yet reported | Everything works by keyboard; changes are heard | Yes |
| 8. Target hardware | `--measure` built; one run on the 2010 laptop recorded; this PC's is a 10-second check; the Pi 4B has only an informal `htop` look ("seems to run fine", about 1 core of 4 busy), no `--measure` run ([SUPPORT_RECORD.md](SUPPORT_RECORD.md)) | Processor use and a sustainable frame rate measured on each | Yes |

**Do an early build on the Pi and the old laptop after step 5**, before the GUI is built.

### Trying steps 5 and 6

- `cargo run --release -- --tune 100.1 --start` plays a station from the radio; add `--synthetic`
  for a made-up 1 kHz tone with no radio.
- With a radio: tune to a strong local station, then try `--squelch off` and a squelch around
  `-40` to see where an empty channel closes. The config's `-60 dB` default may never close on a
  real receiver; it was not tuned against one. The window's level readout is on the squelch's
  scale; the spectrum's dB values are not.
- `cargo test -p engine --test audio_device -- --ignored --nocapture` plays a tone on the default
  sound device.
- The pieces: `engine::runner::Session` runs the chain; `engine::audio` plays the ring;
  `engine::controller` drives them from the window's `messages::Command`s.
- The default sample rate for the weakest targets is a question for step 8.

### Trying step 7a

- `cargo run --release` opens the window as it was left (`-- --tune 102.3` starts elsewhere). Press Start, listen, press Stop.
- Worth trying: unplug the radio while it plays; press Look again with no radio; start while
  another program holds the radio; close the window while it plays; use only the keyboard.
- The volume starts at the config's `default_volume`.

### Trying step 7b

- Type a frequency in the Station box and press Enter; step with Up, Down or the wheel.
- Step past the edge of the captured band and watch the Center box jump; move the Center far
  and watch the station follow.

### Trying step 7d and later

`cargo run --release` opens the window as it was left (`-- --tune 102.3` starts elsewhere).

- Do 2.56, 2.88 and 3.2 MS/s show the "samples are being lost" note?
- With the 0.35 MHz tuner filter, is its patch of noise centred on the picture?
- Does a comment added to `config.toml` survive changing a setting?
- With verbose logging on, is there a log file in `<config dir>/logs/`?
- Can everything be done by keyboard alone? (This is also what makes step 7 done; screen readers
  are not supported, as `slint`'s `accessibility` feature is off, answer CQ.)
- The window's position is not saved, and `validate_geometry` is not used.
- How does the window open on the 2010 laptop's screen?

- Windows CI builds with `--no-default-features`, so it never compiles the sound output.
  Enable `audio_output` for that matrix entry, in `ci.yml` and the copy in `TOOLING_PLAN.md`.

### Doing step 8

Follow [SUPPORT_RECORD.md](SUPPORT_RECORD.md) on each machine, with
[BUILD.md](BUILD.md#linux) to build it. Push the branch first, so the other machines can get it.

**Next (as of 2026-12-05):** the user means to set up the Pi on 2026-12-06. The 2010 laptop still
needs its maximized run, screen size and USB port, and the development PC its 60-second runs.
Suggested while that happens, not yet agreed: the config fixes below, which need no hardware.
GPU drawing has been researched ([GPU_RESEARCH.md](GPU_RESEARCH.md)); its questions are unanswered.
Step 9, "Colour only new rows" (a checkbox under Display), is built and waits to be tried.

A delay of up to 2 s ("Delay", in the radio controls) was added at the user's request and waits
to be tried; no radio was connected when it was built. The user wants to connect to `rtl_tcp`
servers later, which is what the delay is for. That is not started or planned in detail.

AM, SSB (USB and LSB) and a tone control for each mode were added on 2026-12-06 at the user's
request (answers CY to DD) and wait to be tried; they are tested on made-up signals only. HF with
the Blog V4 dongle is deferred; what was found about it is at the end of
[DSP_ARCH_DECISIONS.md](DSP_ARCH_DECISIONS.md).

Stereo FM decoding (answers DM to DP, 2026-12-06) waits to be tried on a real station,
including a fringe one; so do the audio cuts and the zero tail.

A zero-tail squelch ("No squelch tail", answers DE to DH) was added on 2026-12-06 and waits to
be tried on a real radio.

The audio recorder (answers DS to DV, 2026-12-06; the Recording section of the side panel) waits
to be tried by ear on a real station: Record, skip silence with the squelch set, and a FLAC and a
WAV file opened in a player. CPU use of the recorder on the Pi and the 2010 laptop is not measured.

## Also outstanding

**Config fixes** ([CONFIG_ARCH_DECISIONS.md §16](CONFIG_ARCH_DECISIONS.md#16-where-the-config-code-lives-decided-2026-11-30)).
The four found in review were fixed on 2026-12-08 (preset names, a missing `[meta]`, one bad value
stopping the load, and the first run writing the commented example). Still open: an empty
`RUSTYSDR_CONFIG_DIR` is not treated as unset, document migration, and moving the geometry check
to `ui`.

**Other loose ends**

- Replayed recordings need a small companion file giving their sample rate (answer AP); not built.
- The work is not merged into `master`.

**Not yet tried**

- Whether the two auto-gain switches have a visible effect on the signal.
- A `--measure` run on the Raspberry Pi. It has been run there and looked fine in `htop` (2026-12-18), but nothing was measured, and the renderer, sound and mode were not recorded. The old laptop has one measured run.

**Speed-dependent tests.** Two tests in `engine/tests/runner.rs` failed in debug on the slower
Windows PC. Reproduced on Linux with a contended core and changed on 2026-12-04: "the demodulator
loses no samples" and "enough audio within 2 seconds" are now required only in release builds.
**CI runs tests in debug only, so it no longer checks either**; `cargo test --release` in the
gates does. Not yet rerun on the Windows PC.

## Things that will catch you out

- One build warning is expected: `package.homepage` in `Cargo.toml` is redundant.
- Duplicate crate versions are allowed since `slint` was added.
- [TOOLING_PLAN.md](TOOLING_PLAN.md) holds a copy of the CI workflow. Change both together.
- Before calling a change done, run the gates in [CLAUDE.md](../CLAUDE.md) §2, and also clippy
  and test with `--no-default-features`. The script is at the end of this file.
- CI results for this branch have not been seen: the repository is private and `gh` is not
  installed on the first PC. Check the Actions page before assuming they passed.
- Clippy only sees the Windows failures if it runs on Windows. CI lints on `ubuntu-latest`, so
  anything that only breaks there — a `cfg(unix)` path, or code that is dead without a Unix
  caller — is not caught by CI. Run the gates on Windows too.

## How we have been working

- Decisions are asked as short plain-English questions with a suggested answer, limited to what the
  MVP needs, and the answers are recorded in `docs/`.
- Each tested piece is committed without asking. Nothing is pushed unless the user asks.
- Notes Claude Code saved on the first PC do not travel; this file and `docs/` are the record.

## The gate script

Run from the repository root, in Git Bash. It stops at the first failure. It needs
`cargo install cargo-deny typos-cli lychee`.

```bash
#!/bin/bash
run() { echo ">> $*"; "$@" > /tmp/gate.out 2>&1 || { tail -40 /tmp/gate.out; echo "GATE FAILED: $*"; exit 1; }; }
run cargo fmt --check
run cargo clippy --all-targets -- -D warnings
run cargo test
run cargo test --release
run cargo build --release
run cargo clippy --all-targets --no-default-features -- -D warnings
run cargo test --no-default-features
run cargo deny check
run typos CLAUDE.md README.md docs/ src/ tests/ messages/ engine/ ui/ settings/ Cargo.toml deny.toml
run lychee --offline --include-fragments CLAUDE.md README.md "docs/*.md"
echo "ALL GATES GREEN"
```
