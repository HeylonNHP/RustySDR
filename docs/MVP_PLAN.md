# MVP build plan

Draft, 2026-11-30. How to get from the code as it stood then (a config library and a hello-world
binary) to the first working version; steps 1, 2, 3, 3b, 4, 5 and 6 are built since. The decisions it builds on
are in [DSP_ARCH_DECISIONS.md](DSP_ARCH_DECISIONS.md) and
[CONFIG_ARCH_DECISIONS.md](CONFIG_ARCH_DECISIONS.md).

## What the MVP does

An RTL-SDR, found automatically (a picker if there are several). Wide and narrow FM with
user-set de-emphasis, mono. Typed frequency, up/down steps with a selectable step size by keyboard
and scroll wheel, adjustable center and VFO frequencies. Spectrum and waterfall with the VFO marked.
Gain slider, tuner AGC and RTL AGC checkboxes. Volume and mute on the system default output.
A settings panel for the frame rate, saved to the config. Keyboard navigation like an ordinary
desktop form.

**Not in the MVP** (squelch has since been added, answer BC in the decision record; AM, SSB and a tone control too, answers CY to DD; stereo FM too, answers DM to DP; audio recording too, answers DS to DV): PPM correction, RDS, IQ correction,
audio output picker, multiple VFOs, the demodulation thread setting, bias tee.

## Before step 1

All settled: the minimum Rust version is 1.95, config lives in a `settings` crate
([CONFIG_ARCH_DECISIONS.md §16](CONFIG_ARCH_DECISIONS.md#16-where-the-config-code-lives-decided-2026-11-30)),
and CI passes on GitHub.

## Steps

Each step ends with something that can be checked. "Radio" says whether an RTL-SDR must be plugged
in. None was detected on the development machine when this was written.

Every step also passes the gates in `CLAUDE.md` §2.

### 1. Workspace and protocol

*Built 2026-11-30.*

- Create the `messages`, `engine`, `ui` and `settings` crates; move lint settings to `[workspace.lints]`.
- In `messages`: `Frequency`, `SampleRate`, `Gain`, `DemodMode` (wide FM, narrow FM), `DeEmphasis`,
  `VfoId`, `Command`, `Event`, state snapshot.
- Device settings and VFO settings are separate types, with one active VFO.
- Basic `tracing` setup in the binary.

**Done when:** the workspace builds and `engine` and `ui` do not depend on each other. Radio: no.

### 2. Signal sources

*Built and tested on hardware 2026-11-30, including unplugging the radio while streaming.*

- A `Radio` trait in `engine`.
- A synthetic source (known FM tone) and a file source behind the same trait.
- An RTL-SDR source using the installed `librtlsdr`. Try `rtlsdr_mt` first; write our own few calls
  if it does not work.
- Use the only radio found; return a list when there are several.
- Gain steps, tuner AGC, RTL AGC, center frequency, sample rate 2.048 MS/s.
- A lost or busy device is an error shown to the user, not a crash.

**Outcome:** the old binding could not control the two auto gains separately, so the engine declares
the library calls itself. CI installs `librtlsdr-dev` on Linux and builds without radio support on
Windows.

**Done when:** tests read the synthetic source, and a small command-line run reports samples
arriving at the expected rate from the dongle. Radio: yes, for the second part.

### 3. Fan-out

- Capture copies each block into one ring per consumer and never blocks.
- Consumers are added and removed between blocks, by message.
- Lost samples are counted and logged for each ring.

**Done when:** a test shows a stalled consumer does not affect another, and a consumer can be added
and removed while samples flow. Radio: no.

**Status: done.** `engine/src/fanout/`, tested in `engine/tests/fanout.rs`.

### 3b. Logging (pulled forward 2026-12-02)

*Built 2026-12-02.*

The full stack in [LOGGING_PLAN.md](LOGGING_PLAN.md), built before step 4 so DSP bring-up is
debuggable from the logs: the JSON layer with stable field names, a non-blocking rolling file, the
session `trace_id`, `release_max_level_info`, `miette` with `tracing-error`, and the runtime
verbosity toggle (`reload::Layer`). `--log-level` and `RUST_LOG` set the starting level; the
window's switch (added in 7e) and, on Unix, `SIGUSR1` flip verbose mode. Adding the
dependencies needs the usual licence check and rationale ([CLAUDE.md](../CLAUDE.md) §8.3).
Done when: a run writes NDJSON with `trace_id` on every line, and changing the level at run time
changes what is written.

### 4. FM demodulation

*Built 2026-12-03.* See [DSP_ARCH_DECISIONS.md](DSP_ARCH_DECISIONS.md), "Step 4 as built".

- Demodulation worker: shift to the VFO offset, filter and decimate, discriminate, de-emphasis.
- Wideband FM at ±75 kHz deviation; narrowband FM at a channel width of 12.5 kHz or 25 kHz, or one
  the user chooses, with the deviation derived as a fifth of the width. De-emphasis off, 50 µs or
  75 µs. The parameters are fixed in [DSP_ARCH_DECISIONS.md](DSP_ARCH_DECISIONS.md), "Step 4
  parameters".
- The chain may be rebuilt, with a short gap, on a mode or sample-rate change.
- Retuning and gain changes apply live.

**Done when:** tests recover a synthetic tone at the right frequency in both modes, including with a
nonzero VFO offset. Radio: no.

### 5. Audio output

*Built 2026-12-03, and played on real stations the same day.* See [DSP_ARCH_DECISIONS.md](DSP_ARCH_DECISIONS.md), "Step 5 as built".

- Resample with `rubato`, then a ring into a `cpal` callback that only copies.
- Volume and mute; default output device; silence and an underrun count when the ring is empty.

**Done when:** a temporary command-line run plays a real FM station cleanly. Radio: yes. This is the
first time you hear something.

### 6. Spectrum

*Built 2026-12-03.* See [DSP_ARCH_DECISIONS.md](DSP_ARCH_DECISIONS.md), "Step 6 as built".

- Separate worker on its own ring, which may drop data.
- FFT at the configured frame rate; emits one row per frame.

**Done when:** a test puts a tone in the expected bin, and slowing this worker on purpose causes no
audio underruns. Radio: no.

### 7. GUI

Software renderer first; GPU rendering is left for later.

- 7a. Window, start/stop, device picker, errors shown in plain words. *Built 2026-12-03.*
- 7b. Frequency entry, step size, up/down by keyboard and scroll wheel, center and VFO controls.
  *Built 2026-12-04.*
- 7c. Mode, de-emphasis, gain slider, AGC checkboxes, volume, mute, and squelch with the channel level. *Built 2026-12-05.*
- 7d. Spectrum and waterfall with the VFO marker. *Built 2026-12-05, with click-to-tune (answers BU and BV), which was outside the MVP.*
- A side panel for the controls, beside the pictures (answers BX to CA). *Built 2026-12-05.*
- 7e. Settings panel with the frame rate. *Built 2026-12-05: in the side panel, with the display
  settings, panel layout and window size saved too, and the verbose logging switch.*
- Beyond the MVP, asked for by the user and built 2026-12-05: sample rate and tuner filter controls
  (answers CF to CK), and saving how the receiver was left (CL and CM).

**Save the frame rate without damaging the file.** The current `save_config` rewrites all of
`config.toml` and drops its comments. Edit the one key in place with `toml_edit` instead.

Window geometry is saved and validated, as already decided.

**Done when:** every control works by keyboard alone, and tuning, gain and mode changes are heard.
Radio: yes.

### 8. Target hardware

Run a release build on the development machine, a Raspberry Pi 4 (64-bit OS) and the 2010 Core i
laptop: start, tune, listen in both modes, watch the waterfall, check underrun counts in the log.
Measure processor use, and find a frame rate each machine can sustain. Radio: yes.

*The measuring is built (2026-12-05): `--measure 60`, recorded in
[SUPPORT_RECORD.md](SUPPORT_RECORD.md). The 2010 laptop has one run recorded; the Pi has only an informal `htop` look (2026-12-18), no measured run.*

Do an early build on the Pi and the laptop after step 5, so a performance problem shows up before
the GUI is built around it.

## Later: drawing performance

Added 2026-12-05. On the development machine a release build is smooth when maximised (seen by the
user); a debug build lags. So neither step is needed yet. Do them only if step 8 shows the Pi or
the 2010 laptop cannot draw fast enough, measuring before and after.

Time for one frame, release build, off screen, i9-14900HX (30 frames a second allows 33 ms):

| Window | Colouring the pictures (ours) | `slint` drawing the window |
|---|---|---|
| 1111 by 700 | 1.3 ms | 1.1 ms |
| 1920 by 1030 | 3.7 ms | 1.9 ms |
| 2560 by 1390 | 7.2 ms | 3.4 ms |
| 3840 by 2100 | 17.7 ms | 8.5 ms |

Putting the pixels on a real screen is not included and has not been measured.

### 9. Colour only the new waterfall row

Every row is recoloured on every frame, though only one is new. Scroll the old pixels down and
colour the new row. Recolour everything only when the picture's size, the color map or the range
changes; with automatic range, only when it has moved noticeably. This helps with or without a GPU.

*Built 2026-12-05 at the user's request, as the "Colour only new rows" checkbox (answers CR to
CT), unticked to begin with. Not yet tried by the user or on the target machines.*

### 10. GPU rendering

Add `slint`'s `femtovg` renderer, keeping the software renderer as the fallback
([GUI_PLAN.md](GUI_PLAN.md) section 6 says which machines get which). It can speed up drawing the
window, not the colouring in step 9. Try it on the real machines before making it a default.

Steps 9 and 10 were researched on 2026-12-05 at the user's request; see
[GPU_RESEARCH.md](GPU_RESEARCH.md). Step 10 is not started.

## Deferred past the MVP

Windows packaging, GPU rendering, and everything listed
under "Not in the MVP".
