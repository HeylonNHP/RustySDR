# Step 7 (the window): what is left

Written 2026-12-04 so the work can continue on another PC. [HANDOFF.md](HANDOFF.md) covers the
setup, [MVP_PLAN.md](MVP_PLAN.md) the build order, and
[DSP_ARCH_DECISIONS.md](DSP_ARCH_DECISIONS.md) every decision so far ("Step 7 decisions" onwards).

**On Windows:** set up the radio library as in [BUILD.md](BUILD.md#windows) first. The window and
the sound output have not been tried there, and the gate script at the end needs Git Bash.

In this file, **Decided** means the user has answered. **Proposed** is an implementation idea that
nobody has approved or tried. **Ask** is a question to put to the user before that part starts.

## Where it stands

| Part | State |
|---|---|
| 7a window, device picker, Start/Stop, errors | Built. Tried by the user: "looks and runs fine". |
| 7b tuning: station and centre boxes, step list, keyboard and scroll wheel | Built. **Not yet tried by the user.** |
| 7c mode, gain, volume, squelch | Not started |
| 7d spectrum and waterfall | Not started |
| 7e settings panel | Not started |

## First: get the user's result for 7b

Decision BA: stop after each part for the user to try it. Do not start 7c before asking how 7b went.

```bash
cargo run --release -- --tune 102.3
```

Checks:

- Click into a box with the mouse, type a frequency, press Enter. The old value should not flash.
- Scroll over a box: scrolling away from you should go up.
- Step past the edge of the captured band: Center should jump. Move Center far: Station follows.
- Stop, retune, Start: it starts where it was left.
- While playing, enter `2000`. What do the window and the terminal say? It is unknown whether the
  RTL-SDR refuses an out-of-range frequency or only prints `PLL not locked` and carries on.
- Use only the keyboard, including the step list.

**Ask (DC spike):** with the centre staying put, tuning near it puts the receiver's spike inside
the station (starting at 102.3 MHz the centre is 102.044, so 102.1 and 102.0 are affected).
`dc_block = true` under `[device]` in `config.toml` removes it. Keep it so (suggested), or make the
centre jump whenever the spike would fall inside the channel (a change to `engine/src/tuning.rs`)?

## How the pieces fit

```text
ui/src/app.slint      shows properties, raises callbacks
ui/src/window.rs      Link: callbacks -> ViewModel -> Command; events -> ViewModel -> window
ui/src/view_model.rs  all window logic, plain Rust, tested without a window
        | messages::Command (flume)              ^ messages::Event (flume)
engine/src/controller.rs  thread owning the Session and the sound; Backend trait for hardware
engine/src/runner.rs      Session: capture -> front end -> fan-out -> demodulator / spectrum
engine/src/tuning.rs      where the centre goes
src/gui.rs                real hardware Backend, starting values from the config, runs both
```

Things to keep when adding controls:

- A new control follows one path: `.slint` callback, `Link` in `window.rs`, a `ViewModel` method
  returning a `Command`, an arm in `Controller::handle`, a new `State` back.
- Commands not handled yet have an explicit arm that logs `command_not_available`. Move each one
  out of it as it is built. There is no catch-all.
- **Do not rewrite a control the user is using.** `Shown` in `window.rs` writes text boxes and
  lists only when the value changes, and rewrites a submitted box only when the answer arrives.
  Sliders will need the same care while being dragged. Step buttons or sliders that send several
  changes quickly should not compute from a value the window has not received yet (see the relative
  `StepVfoFrequency` command).
- The controller owns the live values, in `Defaults` (`listen`, `volume`, `muted`, `frame_rate`),
  so changes made while stopped apply at the next Start.
- The window's tests draw off-screen with `MinimalSoftwareWindow` and send simulated keys and
  scrolling. The platform can be set only once per test process, so there is **one** such test;
  extend it. `engine/tests/controller.rs` has a fake radio and sound card.
- To see the layout without a display, temporarily add an ignored test that renders the window
  into a pixel buffer and writes an image file, then remove it.

## 7c: mode, de-emphasis, gain, AGC, volume, mute, squelch

**Decided:** wide and narrow FM; de-emphasis off, 50 µs, 75 µs; narrow width 12.5 or 25 kHz or the
user's own (answers N and O in the step 4 parameters); gain slider with separate tuner AGC and RTL
AGC checkboxes (E); volume and mute on the default output (J); squelch on/off and a slider with the
channel level beside it (BC).

### Engine work

| Command | What is there | What is missing |
|---|---|---|
| `SetDeEmphasis` | `Session::set_de_emphasis` | The controller arm |
| `SetSquelch` | `Session::set_squelch`, `Squelch::from_db(-120..=0)` | The controller arm |
| `SetVolume`, `SetMuted` | `audio::AudioControl::{set_volume, set_muted}` | The controller's `Sound` trait has only `underruns()`: add the two setters and implement them in `src/gui.rs` and the test fake |
| `SetGain`, `SetTunerAgc`, `SetRtlAgc` | `Radio::{gains, set_gain, set_tuner_agc, set_rtl_agc}` through `Session::radio()` | Controller arms; keeping `listen.gain` current so Start reapplies it; an RTL AGC field to remember (it is not in `ListenSettings`) |
| `SetMode`, `SetChannelWidth` | `DemodWorker::reconfigure(DemodSettings)` (short audio gap, allowed) | A `Session` method that uses it |
| `SetDcBlock` | `Session::set_dc_block` | The controller arm, if it gets a control |

Details that are easy to miss:

- **A wider channel can stop fitting.** On a mode or width change, run
  `tuning::tune_station` with the new width, and move the centre if it says so. `Session::retune`
  checks the offset against the *current* width, so one `Session` method that takes mode, width,
  centre and station together is probably cleanest (proposed).
- **`send_state` has placeholders:** `rtl_agc: false` is hard-coded, and `gain` and `tuner_agc`
  come from `listen.gain` (`None` means tuner AGC).
- **Gain steps** are known only once the radio is open. `Event::GainSteps` exists and nothing sends
  it; send it after Start, and handle it in `ViewModel::apply` (ignored today). The RTL-SDR picks
  the nearest step to what is asked.
- **Sources without gain control** return `DeviceError::Unsupported`; the runner treats that as
  success (`allow_unsupported`). Do the same for live changes.
- **The channel level has no event.** `Session::status()` has `level_db` and `squelch_open`.
  Proposed: a new `Event::Level { db, squelch_open }` sent from `Controller::watch` (every 100 ms),
  not inside `State`.
- **The level is not the spectrum's scale,** and it moves with the gain. Under the tuner's
  automatic gain it is not stable, so a squelch set then will not hold. The config's -60 dB default
  has never been tuned on a real receiver; do not change it without numbers from the user.
- Volume gain is volume squared. The window starts at the config's `default_volume` (0.8), much
  louder than `--listen`'s 0.3.
- The step list already follows the mode (100 kHz wide, 12.5 kHz narrow) until the user picks one.

### Ask before 7c (suggested answer first)

1. Gain before the first Start, when the steps are unknown: greyed out (suggested), or remember the
   last radio's steps?
2. Starting gain: tuner automatic as now (suggested), or the config's `device_gain_dB` (20.0, not
   used by anything today)? Note the user's clean results were at a fixed 49.6.
3. Starting volume: the config's 0.8 as now, or lower it to 0.3 (suggested)?
4. A "remove DC spike" checkbox in the window: add it (suggested), or config only?
5. Channel width control: a list of 12.5 and 25 kHz plus a typed value for narrow, fixed 200 kHz
   for wide (suggested)?

## 7d: spectrum and waterfall

**Decided** (`GUI_PLAN.md` sections 8 and 9, answers D, BD): a spectrum plot about one third of the
height above a waterfall of two thirds, sharing one frequency axis; newest row at the top; a
vertical line at the tuned frequency through both, with the channel width shaded; smoothing from the
config's `spectrum_averaging` (5), peak hold later; software renderer first. Click-to-tune is not in
the MVP. `PRODUCT_SCOPE.md` A2 asks for at least 5 updates a second without a frozen window.

### What is there

- `engine::spectrum` makes `messages::SpectrumFrame { center, span, bins_db }`: lowest frequency
  first, 0 dB is a full-scale tone, FFT size, window and rate from the config.
- `Session::latest_spectrum()` returns the newest frame. `src/gui.rs` sets
  `ListenSettings.spectrum: None`; it must pass `SpectrumOptions` (see `spectrum_options` in
  `src/listen.rs`).
- Frames are relabelled after a retune. A frame gathered during the retune may mix old and new.
- `src/spectrum_view.rs` (the terminal view) takes the strongest bin per column, with the floor at
  the median less 3 dB and 50 dB of range.

### Problems to solve

- **The frames cannot go through the controller's loop as it is.** It wakes every 100 ms, so that
  would cap the display at 10 a second. The event channel is also unbounded, so a stalled window
  would pile up frames. Proposed: a separate bounded channel for frames, dropping the oldest, given
  to the window by the binary; `start_spectrum` in `runner.rs` already does that drop-oldest trick.
- **Drawing the trace.** The software renderer needs `slint`'s `software-renderer-path` feature to
  draw `Path` elements (check this in the 1.19.1 sources). Proposed: draw both the plot and the
  waterfall into pixel buffers (`SharedPixelBuffer<Rgb8Pixel>`, `Image::from_rgb8`), which needs
  no feature and is testable as plain Rust.
- **Cost is unmeasured.** Redraw only when a frame arrives. `spectrum_averaging` has no defined
  meaning in code yet; proposed: exponential averaging of dB values with weight 1/N.
- Only about a quarter of the samples are transformed (at most 8 FFTs a frame), so short bursts can
  be missed. Raising that waits for step 8 measurements.
- Other config keys for this part: `waterfall_history` (200 rows; the config comment says 0 means
  continuous), `color_map`, `fft_height`, `zoom_model`, `peak_hold`, and `[ui] show_waterfall`.
- Update `GUI_PLAN.md` if the drawing differs from its section 8.

### Ask before 7d

1. After the centre moves, shift the old waterfall rows to keep signals lined up (suggested), clear
   them, or leave them as they are?
2. Brightness and range: follow the noise floor automatically (suggested), or two sliders?
3. Should the scroll wheel over the spectrum tune the station (left open by answer BH)?
4. Colours: one fixed dark-blue-to-yellow map first (suggested), or a choice?

## 7e: settings panel

**Decided:** a settings panel that changes the frame rate and saves it to the config as `fft_rate`
(answer H). Window geometry is saved and validated (moved here from 7a).

- **Do not use `settings::save_config` for this.** It rewrites all of `config.toml`, losing
  comments and unknown keys. Edit the one key with `toml_edit` (`MVP_PLAN.md`). Proposed: also
  write to a temporary file and rename it over the old one.
- **Who saves:** only the binary may use the `settings` crate. Proposed: a method on the
  controller's `Backend` trait, implemented in `src/gui.rs`, so the fake can test it.
- `SpectrumWorker::set_frame_rate` exists; `Session` needs a method that calls it.
  `Command::SetFrameRate` is waiting in the not-available arm. Limit the choices to something
  sensible, such as 5 to 60.
- **Geometry:** `[ui] geometry` and `maximized`, with `settings::geometry::validate_geometry`.
  Wayland does not let a program read or set its window's position, so only the size can be kept
  there. Check what `slint` offers for listing screens.
- A new dependency needs the checks in `CLAUDE.md` section 8.
- Other config faults listed in [HANDOFF.md](HANDOFF.md) "Also outstanding" matter once saving is
  used.

### Ask before 7e

1. Frame rate choices: a list such as 10, 20, 30, 60 (suggested), or any number?
2. The verbose-logging toggle in the window is owed (`CLAUDE.md` section 10.6; `MVP_PLAN.md` 3b
   waits for the window, and Windows has no other way). Put it in this panel (suggested)? It needs
   a public way into `src/logging.rs` (`set_verbose` is private) passed to the window as a callback
   or handled like the frame rate. `Inner::set_verbose` and the fields it reads are now marked
   `dead_code` off Unix, so this work will remove those allowances.

## Step 7 is done when

Every control works by keyboard alone, and tuning, gain and mode changes are heard (`MVP_PLAN.md`).
Screen readers are not supported: `slint`'s `accessibility` feature is off, which is worth raising
with the user before calling the step finished.

## Working agreement

- Before a part, ask its questions in one batch: short, plain English, each with a suggested
  answer. Record the answers in `DSP_ARCH_DECISIONS.md` (next letters: BI onwards).
- Commit each tested piece without asking. **Never push without being asked.**
- Record each part as built in `DSP_ARCH_DECISIONS.md`, listing choices made without asking, and
  tell the user those choices.
- Stop after each part for the user to try it.
- Do not commit `.mcp.json`.
- Run every gate before each commit, and read the output before committing. The script used so
  far lived outside the repository; recreate it, run it from the repository root:

```bash
#!/bin/bash
# Stop and say so at the first failure.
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
