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
| 7b tuning: station and centre boxes, step list, keyboard and scroll wheel | Built. Tried by the user: "it works fine". |
| 7c mode, gain, volume, squelch | Built. **Not yet tried by the user.** |
| 7d spectrum and waterfall | Not started |
| 7e settings panel | Not started |

## First: get the user's result for 7c

Decision BA: stop after each part for the user to try it. Do not start 7d before asking how 7c went.

```bash
cargo run --release -- --tune 102.3
```

- Change mode, width and de-emphasis while listening. Is the short gap acceptable?
- Switch automatic gain off and move the gain slider; try both other switches.
- Volume and Mute.
- Watch the signal level on a station and on an empty frequency, then set the squelch between.
  Do this with a fixed gain.
- Use only the keyboard.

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
- Commands not handled yet (sample rate, frame rate) have an explicit arm that logs
  `command_not_available`. Move each one out of it as it is built. There is no catch-all.
- Answer every command with a `State`: the window counts answers to know when it may rewrite its
  controls (`Shown::awaiting`).
- **Do not rewrite a control the user is using.** `Shown` in `window.rs` writes text boxes and
  lists only when the value changes, and rewrites a submitted box only when the answer arrives.
  Sliders, lists and checkboxes are left alone while an answer is awaited. Step buttons or sliders that send several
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

Built; see "Step 7c as built" in `DSP_ARCH_DECISIONS.md`. The config's -60 dB squelch default has
never been tuned on a real receiver; do not change it without numbers from the user.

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
  answer. Record the answers in `DSP_ARCH_DECISIONS.md` (next letters: BO onwards).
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
