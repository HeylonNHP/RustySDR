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
| 7c mode, gain, volume, squelch | Built and tried. The gain slider was fixed (BO) and now works well. |
| 7d spectrum and waterfall, with full resolution and click-to-tune (BU to BW) | Built and tried. |
| Side panel (BX to CA) | Built and in use. |
| 7e frame rate, saved settings, verbose logging (CB to CE) | Built. The user: "The saved settings return." |
| Sample rate and tuner filter (CF to CK), asked for after 7e | Built. Wide FM at 0.25 MS/s tried: "Yep still sounds good." |
| Saving what was tuned (CL and CM) | Built. |

On 2026-12-05, after the last of these, the user said: "I'm satisfied so far."

## Not yet reported back

None of these blocks other work; ask when it is convenient.

```bash
cargo run --release
```

It opens as it was left. Add `-- --tune 102.3` only to start somewhere else.

- Do 2.56, 2.88 and 3.2 MS/s show the "samples are being lost" note?
- With the 0.35 MHz tuner filter, is its patch of noise centred on the picture?
- Does a comment added to `config.toml` survive changing a setting?
- With verbose logging on, is there a log file in `<config dir>/logs/`?
- Processor use, small and maximized: now taken by `--measure`, see
  [SUPPORT_RECORD.md](SUPPORT_RECORD.md).
- Can everything be done by keyboard alone?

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
- Every command has its own arm in `Controller::handle`; there is no catch-all.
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
- To see the layout without a display, temporarily add an ignored test to
  `ui/src/window/tests.rs` that renders the window into a pixel buffer and writes an image file,
  then remove it. It needs a run of its own, because of the platform.

## 7c: mode, de-emphasis, gain, AGC, volume, mute, squelch

Built; see "Step 7c as built" in `DSP_ARCH_DECISIONS.md`. The config's -60 dB squelch default has
never been tuned on a real receiver; do not change it without numbers from the user.

## 7d: spectrum and waterfall

Built; see "Step 7d as built" in `DSP_ARCH_DECISIONS.md`. Only about a quarter of the samples are
transformed (at most 8 FFTs a frame), so short bursts can be missed; raising that waits for step 8
measurements.

## 7e: frame rate, saved settings, verbose logging

Built; see "Step 7e decisions" and what follows it in `DSP_ARCH_DECISIONS.md`. Left over:

- Other config faults listed in [HANDOFF.md](HANDOFF.md) "Also outstanding": one value of the
  wrong type still stops the whole config loading, and the settings now written are more of them.
- The window's position is not saved, and `validate_geometry` is not used.
- Check how the window opens on the 2010 laptop's screen (step 8).
- Drawing the pictures costs more the larger the window. The fixes wait for step 8 to show a need:
  see "Later: drawing performance" in [MVP_PLAN.md](MVP_PLAN.md). Run release builds when judging
  speed; a debug build lags when maximised.

## Step 7 is done when

Every control works by keyboard alone, and tuning, gain and mode changes are heard (`MVP_PLAN.md`).
Screen readers are not supported: `slint`'s `accessibility` feature is off. The user chose on
2026-12-05 to leave it off for now (answer CQ). The keyboard check is not yet reported back.

## Working agreement

- Before a part, ask its questions in one batch: short, plain English, each with a suggested
  answer. Record the answers in `DSP_ARCH_DECISIONS.md` (next letters: DM onwards).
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
