# Where we are up to

Written 2026-12-01, for picking the work up on another PC. [MVP_PLAN.md](MVP_PLAN.md) has the full
detail of each step; this file says what is done, what is next and what to set up. Update it, or
delete it, as the work moves on.

## State

- Branch `master`. Step 3 (fan-out) is commit `5599113`; the build instructions are commit `1b096a7`.
  Both are pushed. The CI result for them is unverified — the repository is private, so the
  GitHub API reports nothing without a token.
- **MVP steps 1, 2 and 3 of 8 are done.**
- The program loads the config, logs a startup line and can check a radio. There is no audio or GUI
  yet.

| Crate | Has |
|---|---|
| `messages` | Checked value types, commands, events, state snapshot |
| `engine` | `device/`: the `Radio` and `SampleStream` traits; synthetic, file and RTL-SDR sources. `fanout/`: one ring per consumer of the sample stream |
| `settings` | Config loading, saving, migration (used by the program only) |
| `ui` | Empty |
| root (`src/`) | `main.rs`, and `probe.rs` for `--probe-radio` |

## Setting up the other PC

1. Install `rustup`. The compiler version comes from `rust-toolchain.toml` on first build.
2. Install the RTL-SDR library: `rtl-sdr` on Arch; `librtlsdr-dev` (and `rtl-sdr` for its tools) on
   Debian, Ubuntu or Raspberry Pi OS. [BUILD.md](BUILD.md) has the full instructions for each
   platform. On Windows the short version is that the radio needs the WinUSB driver, and the
   library needs to be on the linker's search path.
3. Clone and check:

```bash
git clone https://github.com/HeylonNHP/RustySDR.git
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
`libasound2-dev` on Debian), and `slint`'s window system libraries for step 7.

Config lives outside the repository (`~/.config/RustySDR/` on Linux), so it does not travel with it.

## Remaining steps

| Step | Build | Done when | Radio |
|---|---|---|---|
| 3b. Logging (before step 4) | The full [LOGGING_PLAN.md](LOGGING_PLAN.md) stack, pulled forward on 2026-12-02 | A run writes NDJSON with `trace_id`; the level changes at run time | No |
| **4. FM demodulation** (next) | Shift to the VFO offset, filter, decimate, discriminate, de-emphasis (off, 50, 75 µs); wide and narrow | Synthetic tones come back correctly in both modes, with a nonzero offset | No |
| 5. Audio output | `rubato` resampling, a `cpal` callback that only copies, volume, mute, underrun count | A real station plays cleanly | Yes |
| 6. Spectrum | Separate worker on a ring it may drop from; FFT at the configured frame rate | A test tone lands in the right bin; slowing this worker causes no underruns | No |
| 7. GUI | 7a window and device picker; 7b tuning; 7c mode, gain, volume; 7d spectrum and waterfall; 7e settings panel | Everything works by keyboard; changes are heard | Yes |
| 8. Target hardware | Release builds on this PC, a Raspberry Pi 4 and a 2010 Core i laptop | Processor use and a sustainable frame rate measured on each | Yes |

**Do an early build on the Pi and the old laptop after step 5**, before the GUI is built.

### Starting step 4

- Step 3 built the fan-out: `engine/src/fanout/`. `Fanout::create()` returns the capture side and
  the control side; the capture thread calls `Fanout::copy_block` with each block it receives, and
  the control side adds and removes consumers with `FanoutControl`.
- `SampleStream::run` hands the sink blocks of up to 32,768 complex samples on the capture thread.
  The sink must not block or allocate.
- The decided design is in [DSP_ARCH_DECISIONS.md](DSP_ARCH_DECISIONS.md#fan-out): `ringbuf`
  (`rtrb` is the alternative), a removed ring freed outside the capture path, and the spectrum ring
  allowed to drop data.
- The synthetic source (unpaced or real-time) is enough to test it.
- The fan-out has no `messages::Command` yet: which consumers exist is the engine scheduler's
  business for now. When the interface gains that control, the scheduler translates it. `Event::Losses`
  in `messages` already carries the `samples_lost` total the fan-out keeps.
- One rough edge to know about: a `remove_consumer` on its own leaves the ring allocated until the
  next `reap()` or the next add or remove. It is documented in the module.
- Step 4 is the first step that wants the DSP dependencies, and it needs only `rustfft` — the
  filter is ours, not a crate's. The filter approach and the rest of the step 4 parameters are
  decided; see [DSP_ARCH_DECISIONS.md](DSP_ARCH_DECISIONS.md), "Step 4 parameters", for the
  channel widths, the deviations, the de-emphasis values and the rates. Adding `rustfft` still
  means a licence check, `cargo deny`, and a commit message carrying the rationale (see
  [CLAUDE.md](../CLAUDE.md) §8.3).

## Also outstanding

**Config fixes** ([CONFIG_ARCH_DECISIONS.md §16](CONFIG_ARCH_DECISIONS.md#16-where-the-config-code-lives-decided-2026-11-30),
phases 2 to 4). None is urgent until presets or settings saving are used.

- A preset named `../config` would overwrite or delete `config.toml`.
- A file with no `[meta]` section is treated as the current version.
- One invalid value stops the whole config loading; there are no range checks.
- Saving drops comments and unknown keys and is not atomic. Step 7e needs this fixed.

**Not yet tried**

- Whether the two auto-gain switches have a visible effect on the signal.
- The radio on Windows. The setup is written up in [BUILD.md](BUILD.md) and the library links and
  loads there, but no radio was plugged into the Windows machine, so the WinUSB driver and the
  streaming have not been tried.
- Anything on the Raspberry Pi or the old laptop.

## Things that will catch you out

- Two build warnings are expected: `ui` does not use `messages` yet, and `package.homepage` in
  `Cargo.toml` is redundant.
- The lint rules reject two versions of one dependency. `tracing`'s `#[instrument]` is switched off
  for that reason. Adding `slint` will probably force the rule to be relaxed.
- [TOOLING_PLAN.md](TOOLING_PLAN.md) holds a copy of the CI workflow. Change both together.
- Before calling a change done, run the gates in [CLAUDE.md](../CLAUDE.md) §2. `cargo deny`,
  `typos` and `lychee` have only been run by CI.
- The CI result for the last two commits has not been seen. The repository is private, so the
  GitHub API reports nothing without a token, and `gh` is not installed here. Check the Actions
  page before assuming they passed.

## How we have been working

- Decisions are asked as short plain-English questions with a suggested answer, limited to what the
  MVP needs, and the answers are recorded in `docs/`.
- Work is committed and pushed when asked.
- Notes Claude Code saved on the first PC do not travel; this file and `docs/` are the record.
