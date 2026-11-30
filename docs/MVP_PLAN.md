# MVP build plan

Draft, 2026-11-30. How to get from the current code (a config library and a hello-world binary) to
the first working version. The decisions it builds on are in
[DSP_ARCH_DECISIONS.md](DSP_ARCH_DECISIONS.md) and
[CONFIG_ARCH_DECISIONS.md](CONFIG_ARCH_DECISIONS.md).

## What the MVP does

An RTL-SDR, found automatically (a picker if there are several). Wide and narrow FM with
user-set de-emphasis, mono. Typed frequency, up/down steps with a selectable step size by keyboard
and scroll wheel, adjustable center and VFO frequencies. Spectrum and waterfall with the VFO marked.
Gain slider, tuner AGC and RTL AGC checkboxes. Volume and mute on the system default output.
A settings panel for the frame rate, saved to the config. Keyboard navigation like an ordinary
desktop form.

**Not in the MVP:** squelch, PPM correction, stereo, RDS, click-to-tune, recording, IQ correction,
audio output picker, multiple VFOs, the demodulation thread setting, bias tee.

## Before step 1

| Item | Detail | Suggestion |
|---|---|---|
| Minimum Rust version | Raised from 1.85 to 1.95, because `slint` 1.19.1 needs 1.95 and `rubato` 5.1.0 needs 1.87 (per crates.io). | Done. Not yet built with a 1.95 toolchain. |
| Where config lives | Open in [ARCH_TODO.md §1](ARCH_TODO.md#1-configuration-presets-sessions-persistence). It is currently a library in the root package. | Shared config types in `messages`; file loading and saving in the binary. |
| CI | A step-level `permissions` block, the likely cause of the workflow failing before any job ran, has been moved to the job. Not yet confirmed by a run. | Confirm it runs, and fix what it reports, so each step below is actually checked. |

## Steps

Each step ends with something that can be checked. "Radio" says whether an RTL-SDR must be plugged
in. None was detected on the development machine when this was written.

Every step also passes the gates in `CLAUDE.md` §2.

### 1. Workspace and protocol

- Create the `messages`, `engine` and `ui` crates; move lint settings to `[workspace.lints]`.
- In `messages`: `Frequency`, `SampleRate`, `Gain`, `DemodMode` (wide FM, narrow FM), `DeEmphasis`,
  `VfoId`, `Command`, `Event`, state snapshot.
- Device settings and VFO settings are separate types, with one active VFO.
- Basic `tracing` setup in the binary.

**Done when:** the workspace builds and `engine` and `ui` do not depend on each other. Radio: no.

### 2. Signal sources

- A `Radio` trait in `engine`.
- A synthetic source (known FM tone) and a file source behind the same trait.
- An RTL-SDR source using the installed `librtlsdr`. Try `rtlsdr_mt` first; write our own few calls
  if it does not work.
- Use the only radio found; return a list when there are several.
- Gain steps, tuner AGC, RTL AGC, center frequency, sample rate 2.048 MS/s.
- A lost or busy device is an error shown to the user, not a crash.

**Risks:** the binding is old and untried here. `rtlsdr_sys` finds the library through pkg-config,
so Windows needs separate work. `deny.toml` allows `GPL-2.0-or-later`; whether `cargo deny` accepts
the crate's older `GPL-2.0+` label is unchecked.

**Done when:** tests read the synthetic source, and a small command-line run reports samples
arriving at the expected rate from the dongle. Radio: yes, for the second part.

### 3. Fan-out

- Capture copies each block into one ring per consumer and never blocks.
- Consumers are added and removed between blocks, by message.
- Lost samples are counted and logged for each ring.

**Done when:** a test shows a stalled consumer does not affect another, and a consumer can be added
and removed while samples flow. Radio: no.

### 4. FM demodulation

- Demodulation worker: shift to the VFO offset, filter and decimate, discriminate, de-emphasis.
- Wide and narrow bandwidths; de-emphasis off, 50 µs or 75 µs.
- The chain may be rebuilt, with a short gap, on a mode or sample-rate change.
- Retuning and gain changes apply live.

**Done when:** tests recover a synthetic tone at the right frequency in both modes, including with a
nonzero VFO offset. Radio: no.

### 5. Audio output

- Resample with `rubato`, then a ring into a `cpal` callback that only copies.
- Volume and mute; default output device; silence and an underrun count when the ring is empty.

**Done when:** a temporary command-line run plays a real FM station cleanly. Radio: yes. This is the
first time you hear something.

### 6. Spectrum

- Separate worker on its own ring, which may drop data.
- FFT at the configured frame rate; emits one row per frame.

**Done when:** a test puts a tone in the expected bin, and slowing this worker on purpose causes no
audio underruns. Radio: no.

### 7. GUI

Software renderer first; GPU rendering is left for later.

- 7a. Window, start/stop, device picker, errors shown in plain words.
- 7b. Frequency entry, step size, up/down by keyboard and scroll wheel, center and VFO controls.
- 7c. Mode, de-emphasis, gain slider, AGC checkboxes, volume, mute.
- 7d. Spectrum and waterfall with the VFO marker.
- 7e. Settings panel with the frame rate.

**Save the frame rate without damaging the file.** The current `save_config` rewrites all of
`config.toml` and drops its comments. Edit the one key in place with `toml_edit` instead.

Window geometry is saved and validated, as already decided.

**Done when:** every control works by keyboard alone, and tuning, gain and mode changes are heard.
Radio: yes.

### 8. Target hardware

Run a release build on the development machine, a Raspberry Pi 4 (64-bit OS) and the 2010 Core i
laptop: start, tune, listen in both modes, watch the waterfall, check underrun counts in the log.
Measure processor use, and find a frame rate each machine can sustain. Radio: yes.

Do an early build on the Pi and the laptop after step 5, so a performance problem shows up before
the GUI is built around it.

## Known config problems to clear along the way

- A config from a newer version has its version number overwritten.
- First load runs migration twice.
- `--config-dir` is not read.

## Deferred past the MVP

The full NDJSON logging and runtime verbosity setup in [LOGGING_PLAN.md](LOGGING_PLAN.md)
(suggested; step 1 adds only basic logging), Windows packaging, GPU rendering, and everything listed
under "Not in the MVP".
