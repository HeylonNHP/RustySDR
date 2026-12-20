# DSP pipeline, threading, buffering and MVP scope — decisions

Durable record of the answers to the DSP architecture questions (2026-11-30). Numbering follows the
questions as asked. Build order: [MVP_PLAN.md](MVP_PLAN.md). Related: [ARCH_TODO.md §4](ARCH_TODO.md#4-dsp-pipeline-model--inline-vs-per-channel-plugin-static-vs-dynamic).

## MVP scope (alpha or pre-alpha)

- A basic working GUI.
- Connected to an SDR (RTL-SDR).
- Receive FM (broadcast and/or other) and hear it.
- Tune.
- Set basic RTL-SDR settings such as gain.

Keyboard use follows the ordinary desktop-form style: navigate between controls and type.

Anything below tagged **Later** must be allowed for in the architecture but is not built for the MVP.

## Decisions

| # | Question | Answer | What it means | Scope |
|---|---|---|---|---|
| 1 | How wide a slice of spectrum? | Architect the program well, but it only needs to start with an RTL-SDR. | Design for about 2–2.4 MS/s. Keep the device layer open to other, faster radios without building for them. | MVP |
| 2 | Weakest machine that must run smoothly? | Raspberry Pi 4, and a 2010 first-generation Core i laptop (for example i5-520M). Anything slower is probably unreasonable. | These are the machines to measure on. See "Hardware floor" below. | MVP |
| 3 | Two frequencies at once? | Multiple VFOs are wanted and must be considered in the architecture. One VFO for the MVP. | A VFO's demodulator chain is an instance, not a singleton. Commands and events can say which VFO they mean. | MVP: one. Several: **Later** |
| 4 | What matters most when the computer can't keep up? | Sound and recording above all else. | The display degrades first. Neither audio nor recording may be made to wait for the display. A slow disk must not stall audio. | Audio: MVP. Recording: **Later** |
| 5 | How lively is the waterfall? | User-adjustable for weak machines. Default 30 fps. Saved as a config setting. | Confirms the existing `fft_rate = 30` key as user-adjustable and persisted. No second key is needed. | MVP: set in the settings panel (H) |
| 6 | One processing thread or several? | If several threads help low-end multi-core devices, that should be the goal. | The pipeline stages must be able to run on separate threads. | Design: MVP |
| 7 | When to split? | Let the user choose in the UI settings panel, default 1. Later: whichever is best. | See "Threading" below. | Setting: **Later** |
| 8 | How does each consumer get its own copy? | "Research what other SDR programs do." | **Confirmed:** one sample ring per consumer, as recommended from research; capture copies each block into every ring. See "Fan-out" below. | MVP |
| 9 | A consumer falls behind? | Audio over display. Use a buffer for incoming information from the SDR. | Incoming samples are buffered. The display takes the latest data and drops the rest. | MVP |
| 10 | Spectrum calculated separately from audio? | Yes, as it may improve performance. | The spectrum is its own consumer. Changing the display does not change the audio path. | Design: MVP |
| 11 | Add or remove consumers while running? | Recordings must start and stop without interfering with listening. | Consumers are added and removed between blocks, by message, without stopping the stream. | Design: MVP. Recording: **Later** |
| 12 | Brief gap on mode or sample-rate change? | Yes. | The processing chain may be rebuilt on these changes. | MVP |

**Limits of "never":** buffers are finite, so no design can promise zero loss on an overloaded
machine. Any lost samples must be detected, counted, logged and shown to the user.

## Hardware floor

The intended minimum spec is a Raspberry Pi 4 and a 2010 first-generation Core i mobile (Arrandale,
Ironlake graphics). Confirmed.

The graphics questions below (Linux GPU rendering, Windows software rendering) are deferred until
they come up.

- **Processor:** SSE4.1 and SSE4.2 but no AVX. `rustfft` can use SSE4.1. Builds must not assume AVX.
- **Linux graphics:** Mesa's `crocus` driver, about OpenGL 2.1 / GLES 2.0. The slint femtovg renderer
  might work; untested.
- **Windows graphics:** no Intel driver for Windows 10 was found for this generation. Plan on the
  software renderer. The adjustable frame rate (decision 5) matters most here.
- **Raspberry Pi:** use a 64-bit OS so `rustfft` can use NEON.

## Threading

Accepted. Fixed roles, not scaled by core count:

- device capture;
- one demodulation worker;
- a separate spectrum worker, fed by its own buffer that may drop data, so a slow FFT cannot delay
  audio;
- later, a disk writer for recording;
- plus the audio callback and GUI threads.

The requested thread setting (default 1) is kept for later, as the number of demodulation workers
that VFOs are spread across. With one VFO it would do nothing. One demodulation worker is expected
to be enough for wide FM, but that is an estimate, not a measurement.

## Fan-out

Confirmed:

- One single-producer, single-consumer ring of samples per consumer (`ringbuf`, already planned;
  `rtrb` is an alternative).
- Copying costs about 19.2 MB/s per consumer at 2.4 MS/s with 32-bit float complex samples,
  estimated at under 1% of a Pi 4 core.
- Consumers are added or removed by message, applied between blocks. A removed ring is freed outside
  the capture callback.
- Not recommended: one buffer with many readers (the slowest reader holds up the writer) or pooled
  shared blocks (little saving, and the pool can run out).

## Multiple VFOs

Decided; `CONFIG_ARCH_DECISIONS.md` Decisions 9, 11, 13 and 20 are amended to match. One device at a
time; one VFO in the MVP; several VFOs later, all inside that device's captured
bandwidth.

- **Device settings** (center frequency, sample rate, gain, PPM) are kept apart from **VFO
  settings** (frequency, mode, bandwidth, squelch, volume). A VFO's offset is its frequency minus
  the center.
- Commands, events and state carry a `VfoId` from the start, with one "active VFO". **MVP.**
- Bookmarks stay one global list, recalled into the active VFO.
- A preset describes one VFO. Its gain (Decision 9) affects the whole device, so it should be
  optional.
- Remote control stays single-user; commands go to the active VFO unless one is named.
- Which VFOs exist is live state and is not saved (Decision 7).
- Tuned outside the captured bandwidth (decided 2026-12-04, for one VFO): see "Step 7b
  decisions". With several VFOs it is still to decide.

## Suggested, not yet confirmed

These come from the research.

- **Capture:** the device callback writes into preallocated buffers and never blocks or allocates. It
  may do a few operations per sample (the byte-to-float conversion, and the optional DC blocker in
  [Front-end corrections](#front-end-corrections-2026-12-02)); it does no filtering, FFT or
  resampling.
- **Overflow:** audio and recording consumers count and mark any gap. The recorder gets its own
  disk-writer thread and a larger queue.
- **Tuning and gain:** apply live, with no rebuild. Discard stale samples after retuning if needed.
- **Sample-rate change:** keep the audio stream open and output silence during the rebuild.

## Research: what other SDR programs do

Gathered by a subagent from project sources through a summarising fetch tool. **Not independently
checked**; verify before relying on a detail.

- All the programs examined buffer samples from the device.
- They differ when a consumer is slow: GNU Radio (gqrx) and SDR++ make the producer wait, while
  SDRangel and CubicSDR drop data at certain queues.
- Mode or sample-rate changes generally interrupt something. SDRangel is less clear: adding channels
  does not stop acquisition, and mode-switch continuity was not verified.
- Gain is applied live. Retuning is generally live, though CubicSDR discards stale samples.
- gqrx appears to pause processing to start a recording, which decision 11 rules out here.

Sources: [librtlsdr](https://github.com/osmocom/rtl-sdr/blob/master/src/librtlsdr.c),
[SDR++ splitter](https://github.com/AlexandreRouma/SDRPlusPlus/blob/master/core/src/dsp/routing/splitter.h),
[gqrx receiver](https://github.com/gqrx-sdr/gqrx/blob/master/src/applications/gqrx/receiver.cpp),
[SDRangel sample FIFO](https://github.com/f4exb/sdrangel/blob/master/sdrbase/dsp/samplesinkfifo.cpp),
[CubicSDR post thread](https://github.com/cjcliffe/CubicSDR/blob/master/src/sdr/SDRPostThread.cpp),
[ringbuf](https://docs.rs/ringbuf/latest/ringbuf/).

### Fan-out, threads and hardware

Same caveat: a subagent's summaries, **not independently checked**.

- SDR++ copies into a stream per consumer; GNU Radio uses one buffer with many read positions;
  SDRangel channels copy into their own queues; CubicSDR queues the same pooled block to each
  demodulator.
- GNU Radio and SDR++ run a thread per block; SDRangel a thread per device and per channel. No
  thread-count setting was seen in the files read.
- The processor listing came from an Intel staging host. The Windows OpenGL level rests on a
  third-party report, and the Linux level on a wiki.

Sources: [SDR++ splitter](https://github.com/AlexandreRouma/SDRPlusPlus/blob/master/core/src/dsp/routing/splitter.h),
[GNU Radio buffer](https://github.com/gnuradio/gnuradio/blob/main/gnuradio-runtime/lib/buffer_double_mapped.cc),
[SDRangel engine](https://github.com/f4exb/sdrangel/blob/master/sdrbase/dsp/dspdevicesourceengine.cpp),
[CubicSDR post thread](https://github.com/cjcliffe/CubicSDR/blob/master/src/sdr/SDRPostThread.cpp),
[rustfft](https://docs.rs/rustfft/latest/rustfft/),
[Intel graphics support](https://www.intel.com/content/www/us/en/support/articles/000005526/graphics.html),
[Intel community thread](https://community.intel.com/t5/Graphics/intel-hd-graphics-1st-generetion-support-for-windows-10/m-p/413079),
[Mesa 22.0 notes](https://docs.mesa3d.org/relnotes/22.0.0.html),
[Gentoo Intel wiki](https://wiki.gentoo.org/wiki/Intel),
[slint renderers](https://docs.slint.dev/latest/docs/slint/guide/backends-and-renderers/backends_and_renderers/).

## Reconciliation with other documents

Reconciled 2026-11-30. The "Said" column records what each document said before.

| Document | Said | Now |
|---|---|---|
| `ARCH_PLAN.md` §6 | Consumers share a ring buffer | One ring per consumer |
| `ARCH_PLAN.md` §12.1, `CLAUDE.md` §7.2 and §13.2 | One DSP thread; split only after profiling | Separate demodulation and spectrum workers |
| `ARCH_PLAN.md` §12.3, `CLAUDE.md` §13.4 | Spectrum placement and rate open | Separate consumer; adjustable, default 30 |
| `CLAUDE.md` §1, `GUI_PLAN.md` §6 | Oldest Intel target is Sandy/Ivy Bridge (HD 2000/3000) | Floor is older: 2010 Arrandale |

## MVP feature decisions

| | Question | Answer | What it means |
|---|---|---|---|
| A | Broadcast FM, narrow FM, or both? | Both. | Wide and narrow FM demodulators. |
| B | De-emphasis? | User-configurable. | The existing `de_emphasis` key; also exposed to the user. |
| C | Stereo or RDS? | Not yet. | Mono audio, no RDS. |
| D | Spectrum and waterfall? Click-to-tune? | Both displays. Click-to-tune later (built since: BU). The user must be able to tune now by adjusting the center frequency, or where the VFO sits on the spectrum/waterfall. | Show the VFO's position on both displays. Center frequency and VFO frequency are both adjustable. |
| E | Gain and other device settings? | Gain slider and automatic gain checkboxes. Something like SDR++'s IQ correction may be needed; to be seen. | Read as tuner AGC and RTL AGC checkboxes. IQ correction is not in scope yet. |
| F | Which RTL-SDR driver? | Use the installed one if possible. | Link to the system `librtlsdr` through a binding. See "RTL-SDR driver". |
| G | Single radio: use automatically? | Yes. | Picker only when several are found. |
| I | How does tuning work? | Typed frequency, and up/down steps with a selectable step size. The mouse scroll wheel should also step. | Keyboard and scroll wheel both drive the same step. |
| J | Audio controls? | Volume and mute, system default output. Keep it basic. | No output device picker in the MVP. |

## RTL-SDR driver

Use the system's `librtlsdr` rather than implementing a driver. Checked on the development machine
(2026-11-30): `rtl-sdr` 2.0.3 is installed with its header, pkg-config file, udev rules and kernel
module blacklist.

- License: the library's source headers say GPL version 2 or any later version, which works with
  this project's GPL-3.0-only. The Arch package metadata says `GPL-2.0-only`; the headers differ.
- Built 2026-11-30: our own declarations of the dozen calls used, in
  `engine/src/device/rtlsdr/ffi.rs`, behind engine's `rtlsdr` feature.
- `rtlsdr_mt` was tried and dropped. It streamed correctly, but it can only switch the tuner AGC and
  RTL AGC together (answer E needs them separate), and it writes through a shared reference in its
  read callback.
- Tested on a Nooelec NESDR SMArt v5 (R820T): 29 gain steps, about 2.047 MS/s at a requested
  2.048, and a clear error when another program holds the radio.
- Retuning, gain changes and stopping from another thread while streaming work.
- Unplugging the radio while it streams ends the stream with a clear error (library code -1), with
  no hang or crash. The `cb transfer status: 5` lines at that point come from `librtlsdr`.
- Windows: the setup is written up in [BUILD.md](BUILD.md). The library comes from the RTL-SDR
  Blog's prebuilt Windows binaries, which are the only prebuilt option with an MSVC import
  library — the upstream Windows builds ship no `.lib`, so a Rust build cannot link against them.
  The radio needs the WinUSB driver, installed with Zadig.

## Last MVP answers

| | Question | Answer | What it means |
|---|---|---|---|
| H | Settings panel for the frame rate? | Add one. | The MVP has a settings panel where the frame rate can be changed. It is saved to the config (`fft_rate`). |
| K | Squelch for narrow FM? | Not yet. | Narrow FM plays continuously, including noise between transmissions. |
| L | Frequency (PPM) correction? | Not needed yet. | No control in the MVP. It remains a device setting when added. |

No MVP questions are open.

## Step 4 parameters (2026-12-02)

The filter and rate parameters the FM demodulation step needs. Asked and answered one at a time;
the answers are recorded here so the code can be written against them.

The first table is what was decided. "What follows from the answers" lists consequences of those
answers. The last subsection is reasoning that came out of working the numbers through — it is
**not decided** and is there to be checked, not to be relied on.

| # | Question | Answer | What it means |
|---|---|---|---|
| M | How is the decimation filter built? | Hand-rolled FIR. Refined 2026-12-02: direct polyphase decimating FIR for the stages that run at the capture rate, and rustfft's overlap-add for the channel filter at the IF rate (see AQ). | No dependency beyond rustfft, which the spectrum step needs anyway. The overlap-add filter lives in `engine/src/dsp/fir.rs`. The FFT plan is per filter length, so it is re-planned when the filter changes. |
| N | Which narrowband FM channel widths? | 12.5 kHz and 25 kHz, plus a width the user specifies themselves. | The two presets cover the common cases; the custom value covers anything else without a new build. |
| O | Is the receive filter width separate from the channel width? | No. It is locked to the selected channel width, and that width is shown as a label. | A custom width is a channel width too, and appears as its own label. There is no second control to keep in step with the first. |
| P | Deviation for a custom channel width? | Derived: peak deviation = channel width / 5. | 12.5 kHz → ±2.5 kHz, 25 kHz → ±5 kHz, a custom 20 kHz → ±4 kHz. One rule for every width. |
| Q | Wideband FM peak deviation? | ±75 kHz. | The broadcast standard, carrying up to 15 kHz of audio. |
| R | De-emphasis values? | Off, 50 µs and 75 µs only. | Matches the `DeEmphasis` enum already in `messages::domain`. |
| S | Where does de-emphasis go? | After the rate has been reduced, at 48 kHz. | The de-emphasis filter's response depends on the sample rate it is designed for. |
| AQ | Which filter form at the capture rate? (2026-12-02) | A direct polyphase decimating FIR, not block-FFT filtering. | A block-FFT filter at 2.048 MS/s computes outputs that decimation then discards; the estimate (not measured) is many times the cost on the 2010 laptop. This is why M was refined: overlap-add stays for the channel filter, where the rate is low. |
| AR | How is the last step to 48 kHz done? (2026-12-02) | A hand-rolled polyphase rational resampler; no `rubato` in step 4. | Matches "needs only rustfft" in the handoff and covers any ratio (128/3 from 2.048 MS/s, 50 from 2.4 MS/s). `rubato` stays decided for step 5's device-rate conversion. |

Answers N and O are read together as one control, confirmed on 2026-12-02: the user picks a channel
width from 12.5 kHz, 25 kHz or a value they type, the receive filter width follows that choice,
and the chosen width is what the UI shows. There is no separate filter-width control. Letting the
user set their own channel width is the expected behaviour for an SDR program.

### Rates

- **R_demod = 48 kHz.** The demodulators' output audio rate. Carries wideband FM's 15 kHz of
  audio with headroom, and it is the rate most audio devices prefer, so the final resample to the
  device is often 1:1. `AUDIO_PLAN.md` §7.2 notes that a demodulator *may* produce at a
  mode-appropriate lower rate (8 kHz for CW, say). That was not asked and is not settled here: for
  the MVP the only modes are wideband and narrowband FM, both of which run at 48 kHz. If a later
  mode wants a lower rate, the resampler in the audio path already bridges the gap.
- **Capture rate: 2.048 MS/s, with 2.4 MS/s also supported.** 2.048 MS/s is the default and the
  rate the radio has already been measured at. 2.4 MS/s is offered alongside it, but stays best
  effort until it has been through the sustained-capture validation
  [PRODUCT_SCOPE.md](PRODUCT_SCOPE.md) asks for.

### What follows from the answers

These are consequences of the answers above, not separate decisions.

- The decimation filter is ours, not a crate's. `engine/src/dsp/fir.rs` holds a pre-planned FFT,
  the coefficients and the overlap state. The FFT plan is per filter length, so it is re-planned
  when the filter changes.
- The samples are complex IQ, so the filter needs two real transforms, one for the in-phase arm and
  one for the quadrature arm.
- The selected channel width is a typed value, not a bare number: `messages` gains a channel-width
  type and the command that sets it, so the engine and the UI agree on what 12.5 kHz means. Built:
  `messages::ChannelWidth` and `Command::SetChannelWidth`.
- **Config change.** The existing `demod.default_bandwidth = 200_000` currently reads as a filter
  bandwidth. Under these answers it means the *channel width*, which is about 200 kHz for wideband
  FM and 12.5 kHz or 25 kHz for narrowband FM. The key keeps its name and its wideband default,
  but its meaning spans both modes, and the narrowband widths need a way to be expressed in the
  config and in the UI. Not written yet: `ChannelWidth` is not in the config.

### Derived while writing this up — not decided

These came out of working the numbers through. They are the author's reasoning, not answers, and
they should be checked before the code is written against them.

- **The rate between the capture rate and the 48 kHz output must be high enough to resolve the
  channel spacing**, or a neighbouring channel folds back before the filter can reject it. For
  wideband FM that means the rate after the first decimation cannot go below about 400 kS/s (twice
  the 200 kHz channel spacing); 512 kS/s from 2.048 MS/s, a factor of 4, would work. At 512 kS/s
  the Nyquist is 256 kHz, so the wanted signal (about ±90 kHz for ±75 kHz deviation plus 15 kHz of
  audio) and a neighbouring channel 200 kHz away are both still below Nyquist and the filter can
  reject the neighbour rather than fold it on top. For narrowband FM at 12.5 kHz or 25 kHz the
  spacing is much easier to resolve.
- **The step down to 48 kHz is a rational resample, not an integer decimation.** 2.048 MS/s does
  not divide by 48 kHz (42.67), and neither does 512 kS/s (10.67) or 64 kS/s (1.33). Whatever
  integer decimation the chain uses, the last step is a rational resample — 64 kS/s to 48 kHz is
  4:3 — and `rubato`'s fixed-ratio resampler handles it. Step 4 should not assume an integer
  division by 48 kHz anywhere.
- **A single decimation stage to the narrowband rate is unlikely to be enough.** A 12.5 kHz or
  25 kHz channel filter run at 2.048 MS/s needs a transition band of a few kHz against a Nyquist
  of about 1 MHz, which is a long filter. Cascaded stages — a wide filter while the rate is still
  high, then the narrow filter at a low rate — are the usual answer. The stage count and the
  intermediate rates are an implementation choice for step 4, not a decision recorded here.
- The discriminator output still occupies the full deviation bandwidth — for wideband FM that is
  ±(75 + 15) kHz around the centre — so it has to be low-passed to audio bandwidth before the rate
  is reduced to 48 kHz. Whether that low-pass is a further integer decimation or part of the
  resample to 48 kHz is an implementation choice inside step 4.

## Step 4 as built (2026-12-03)

The chain is in `engine/src/dsp/` (the blocks), `engine/src/demod/` (the FM demodulator and its
worker) and `engine/src/frontend.rs` (the DC blocker). These are the choices the code made that
the answers above left open; none was asked, so they are open to change.

**The chain**, per channel: mixer to the VFO offset, direct decimating FIR, overlap-add channel
filter, discriminator, polyphase resample to 48 kHz, de-emphasis.

| Choice | Value | Why |
|---|---|---|
| Intermediate rate | The capture rate divided by the largest whole number that divides it exactly and keeps the rate at or above the larger of 2.5 channel widths and 48 kHz. | The rate is a whole number of hertz, so the resample to 48 kHz is a ratio of integers. At 2.048 MS/s: wide FM 512 kS/s, 25 kHz 64 kS/s (4/3 to 48 kHz), 12.5 kHz 51.2 kS/s. At 2.4 MS/s: wide FM 600 kS/s, narrow FM exactly 48 kS/s. |
| Capture-rate filter | Passes half the channel width; stops from the intermediate rate less half the channel. 60 dB. | Rejects what would fold into the channel. |
| Channel filter | Passes the full channel width, 60 dB down a further 0.15 channel widths beyond it. | At 0.25 a 12.5 kHz receiver was captured by a neighbour 20 dB stronger; at 0.15 it holds to about 26 dB (25 kHz holds to about 36 dB). Measured against the synthetic source. |
| Audio bandwidth | Passes wide FM to 15 kHz and narrow FM to 0.3 of the channel width, at most 15 kHz. Stops (60 dB down) from 18.5 kHz for wide FM, and from 1.3 times the pass edge for narrow FM, at most 18.5 kHz. | 3.75 kHz passes at 12.5 kHz, 7.5 kHz at 25 kHz. Stopping short of 19 kHz removes the stereo pilot. An earlier version stopped at half the audio rate, which left the pilot only 4 dB down and passed noise out to 14 kHz in narrow FM. |
| Audio level | 1.0 is a swing of the full peak deviation. | So a test can check the deviation scale. |
| Channel width limits | 1 kHz to 500 kHz (`messages::ChannelWidth`). A rate below 2.5 channel widths, or an offset that puts the channel outside the captured band, is an error. | |
| DC blocker | A leaky integrator: the step is `1 - exp(-2 pi 30 / rate)`. -3 dB at 30 Hz, 5 ms to settle. Starts from the first block's average when switched on. | Answer Z. |

**Measured, on the development PC only** (an i9-14900HX, release build, which says nothing about
the Pi or the old laptop): the whole chain with the DC blocker uses 1.8 to 3.9% of one core at
2.048 and 2.4 MS/s (wide FM the most). The decimating FIR is not tuned; step 8 measures the real targets.

**Behaviour to know about**

- An FM discriminator follows the strongest signal in its channel however weak, and with no
  signal it outputs noise at about full scale. There is no squelch. Step 5 must guard the volume.
- A neighbouring channel much stronger than the wanted one captures the receiver; the limits are
  in the table above.
- The mixer renews its phasor from an exact `f64` phase at each block, so it does not drift.

**Tests** run end to end against the synthetic source: the tone's frequency and level for both
modes, three widths and both capture rates; the deviation scale; VFO offsets and a change of
offset while running; de-emphasis against the transfer function; a neighbour on both sides; a DC
spike that hides the tone without the blocker; and the worker with a real-time source, a full
audio ring and live changes.

**Still open from step 4**

- The string-to-enum bridge from `settings` to `messages`, and what the config's `bandwidth` and
  `filter` keys mean now that the receive filter is the channel width.
- The engine scheduler that runs the capture thread, front end, fan-out and worker together; the
  tests do it by hand.
- The squelch default in the config (`-60 dB`) belongs to a feature the MVP does not have.

## Step 5 decisions (2026-12-03)

| | Question | Answer |
|---|---|---|
| AS | Where does the capture, front end, fan-out, demodulator and audio wiring live before the GUI? | A runner in the engine crate, started from the binary with a command-line option (for example `--listen <frequency>`). The GUI reuses the same runner later. |
| AT | Squelch | A simple squelch in step 5, so an empty channel is silent. Its level comes from the config's existing squelch key (-60 dB). |
| AU | Output device | The operating system's default only. A device picker comes with the GUI. |
| AV | A "demodulate to a WAV file" example first | Skipped; step 5 plays live. |

*AS is superseded: see "Terminal interface removed". The runner stayed; `--listen` did not.*

## Step 5 as built (2026-12-03)

Code: `engine/src/audio/` (the callback logic and, behind `audio_output`, the `cpal` device),
`engine/src/runner.rs` (`Session`), `engine/src/demod/squelch.rs`, and `src/listen.rs` (`--listen`).

| Choice | Value | Why |
|---|---|---|
| Resampling to the device rate | The existing polyphase resampler, inside the demodulator: it resamples from the intermediate rate straight to the sound device's rate. **`rubato` is not used.** | A second resampler after the 48 kHz one would cost a stage and some quality; ours already handles any ratio with an interpolation factor up to 1024 (44.1, 48, 96 kHz and so on), in arbitrary block sizes. This departs from `AUDIO_PLAN.md` section 2. Rates with a larger factor are refused with an error. |
| Device rate | 48 kHz if the default output offers it (preferring `f32`, then fewer channels), otherwise the device's own default. | Part A of the audio plan. |
| Volume | Gain is the volume squared, smoothed over 10 ms. Mute fades the same way. | A straight line is too steep at the quiet end; a step would click. |
| Cushion | Playing waits for 60 ms of queued audio at the start and again after running dry. | The demodulator delivers audio in 16 ms bursts; without the cushion each late burst was an underrun (3 in 3 seconds became 0). |
| Underruns | One per callback that found the ring short, after the first audio. Counted in the callback, reported by another thread (first five as warnings, then every 50th). | Nothing in the callback logs or allocates. |
| Squelch | Power of the channel-filtered samples per block, in dB below full scale; 2 dB hysteresis, a 50 ms hold, 5 ms fades. Off unless set. | Answer AT. |
| Radio centre | An eighth of the sample rate below the station. | Keeps the station clear of the receiver's DC spike. |
| Volume at `--listen` | 0.3 unless `--volume` is given. The config's `default_volume` (0.8) is not used yet. | An empty channel is loud until the squelch is tuned on a real receiver. |

**Tried:** real FM on an RTL-SDR, 2026-12-03: a mono station and a stereo transmitter with a pilot
tone sounded clean at 49.6 dB gain; a third station was rougher, probably reception.

**Not yet done:** the squelch threshold has not been tuned against a real receiver's noise floor; the
config's `audio_output_device` is not read (answer AU: system default only).

## Step 6 decisions (2026-12-03)

| | Question | Answer |
|---|---|---|
| AW | How is the spectrum seen before the GUI? | A simple view in the terminal, as an option on `--listen`, updating a few times a second, besides the automated tests. |
| AX | What is one spectrum frame made from? | The average of the FFTs of the samples since the last frame, up to a fixed limit so slow machines cope. |
| AY | Smoothing across frames and peak hold? | Later, with the GUI. Step 6 produces plain frames; the config's `spectrum_averaging` and `peak_hold` are not read yet. |
| AZ | A signal level readout while listening? | Yes, in step 6: the channel's level in dB on the status line, to set the squelch from. |

*AW is superseded: see "Terminal interface removed".*

## Step 6 as built (2026-12-03)

Code: `engine/src/spectrum/` (windows, the frame builder, the worker), `engine/src/runner.rs`, and
`src/spectrum_view.rs` for the terminal view.

| Choice | Value | Why |
|---|---|---|
| Frame | FFT size, window and frame rate from the config (2048, Hann, 30). Bins in dB, lowest frequency first, the radio's centre in the middle. `messages::SpectrumFrame` carries the centre and span it covers. | So a frame says what it covers. The worker takes the centre when it starts: there is no retune method yet, and retuning through `Session::radio()` would leave the frames labelled with the old centre. Step 7 must update it. |
| Pacing | By counting samples, carrying the fraction. | Follows the signal, and tests are exact. |
| Averaging (answer AX) | At most 8 segments per frame, spread evenly through it, averaged in linear power. | Bounds the work: at 2048 points and 30 frames a second, 240 FFTs a second. **Only about a quarter of the samples are transformed** at the defaults (20% at 2.4 MS/s), so short bursts between segments are not seen. Covering all would take about 34 segments a frame; the cap can be raised once step 8 has measured the weak machines. |
| Scale | 0 dB is a full-scale complex tone on a bin. | **Not the squelch's scale:** the channel level is the power of the whole channel. Set `--squelch` from the level readout, never from spectrum bins. |
| Falling behind | Its own fan-out consumer; samples it loses and frames nobody takes are counted apart from the audio's. | Decision AM: only the demodulator and audio must lose nothing. |
| FFT planner | Not shared with the demodulator. | Each plans once when built; sharing saves nothing measurable. This closes the open question in `CLAUDE.md` section 13.4. |
| Terminal view (answer AW) | 60 columns, each the strongest of its bins; the scale starts at the median column and covers 50 dB; `^` marks the station. Redrawn about 4 times a second, only on a terminal. | A stand-in until the interface. |

**Done when** ("a test tone lands in the right bin; slowing this worker causes no underruns"): both
are tests (`engine/tests/spectrum_worker.rs`). Not yet looked at on a real radio, and its processor
cost is not measured on the target machines (step 8).

**Left for step 7:** smoothing across frames and peak hold (answer AY), colour map, zoom.

## Step 7 decisions (2026-12-03)

| | Question | Answer |
|---|---|---|
| BA | How is step 7 paced? | Stop after each part (7a to 7e): build it, commit it, and the user tries it before the next one starts. |
| BB | Does it start receiving when opened? | No. It waits for Start, even with a single radio. |
| BC | Squelch in the window? | Yes: on/off and a slider, with the channel level shown beside it. This extends the MVP list, which left squelch out. |
| BD | Smoothing and peak hold? | Smoothing only, from the config's `spectrum_averaging`. Peak hold comes later. |

## Step 7a as built (2026-12-03)

Code: `engine/src/controller.rs`, `ui/src/` (`app.slint`, `view_model.rs`, `window.rs`) and
`src/gui.rs`.

| Choice | Value | Why |
|---|---|---|
| Shape | The controller thread owns the running session and the sound output, and takes `messages::Command`s. The window sends commands and shows events. The binary connects them and the real hardware. | `ui` and `engine` never depend on each other; the controller is tested with a fake radio and no sound card. |
| Opening the window | Running the program with no `--probe-radio` opens it. `--no-window` loads the config and exits (used by tests). | |
| Station | `--tune MHZ`, else 100.0 MHz. | Kept as a start option after 7b. The tuned frequency was not saved then; it is since answers CL and CM. |
| Starting values | Mode, de-emphasis, sample rate, DC block and volume from the config; tuner automatic gain; squelch off. | Squelch waits for the level readout (7c). The config's `default_volume` (0.8) is louder than `--listen`'s 0.3. |
| Radios | One is chosen without asking; several need a choice. "Look again" rescans. No made-up station is used when none is found. | Answer G; `PRODUCT_SCOPE.md`. |
| Keyboard | Start takes the keyboard when it becomes usable; Tab moves between controls. Tested with simulated keys. | |
| Duplicate crate versions | The clippy lint is off (user's choice); `cargo deny` still warns. | `slint`'s tree has about twenty duplicates. |
| Window size and place | Not saved yet. | Moved to 7e, with saving the config without damaging it. |
| Toolkit features | `std`, `compat-1-2`, `backend-winit`, `renderer-software`. | Software renderer first. No `accessibility` feature, so screen readers do not see the window; to be weighed later. |

**Not yet checked:** a person using the window with a radio.

## Step 7b decisions (2026-12-04)

| | Question | Answer |
|---|---|---|
| BE | When the station is tuned, what does the radio's centre do? | It stays until needed. If the station would leave the captured range, the centre jumps so the new station fits. The centre can also be set by hand. |
| BF | The centre is moved so far that the station would fall outside? | The station comes along: it changes to the nearest frequency still inside. |
| BG | Which step size to start on? | By mode: 100 kHz for wide FM, 12.5 kHz for narrow FM. The list is 1, 5, 10, 12.5, 25, 50, 100 and 200 kHz. |
| BH | Where does the scroll wheel step? | Over the frequency boxes only. The spectrum may join in at 7d. |

This settles, for one VFO, the question of tuning outside the captured bandwidth.

## Step 7b as built (2026-12-04)

Code: `engine/src/tuning.rs` (the rules), `Session::retune`, `engine/src/controller.rs`, and `ui/`.

| Choice | Value | Why |
|---|---|---|
| Usable band | The whole channel must lie within 40% of the sample rate of the centre (80% in all): ±719 kHz for the station at 2.048 MS/s and 200 kHz wide. | The receiver's filters roll off at the edges. |
| After a jump | The station is an eighth of the sample rate above the centre. | As `--listen`: clear of the DC spike. |
| DC spike | Tuning by hand can put the station on the centre, where the receiver's spike is. Nothing moves it away; `dc_block` in the config removes the spike. | Moving the centre then would not be "stays until needed". |
| Retune glitch | Samples already on their way when the centre moves are not discarded. | Very short; revisit if it is audible. |
| Stepping | Adds the step to the current frequency; no snapping to a grid. Sent as a relative command, so quick steps are not lost. | |
| Stopped | Tuning works, and applies at the next Start. | |
| Refused tuning | The old frequencies stay and the radio's refusal is shown. No band limit is imposed. | `PRODUCT_SCOPE.md`: the radio decides its range. |
| Boxes | MHz with three to six decimals; a decimal comma is accepted; leaving a box without Enter puts the real value back. | |
| Step choice | Follows the mode until the user picks one, then stays. Not saved. | |

**Tried** by the user (2026-12-05): "It works fine". **Not yet checked:** how far out of range the
RTL-SDR accepts a frequency before refusing (it may report "PLL not locked" and carry on).

## Step 7c decisions (2026-12-05)

| | Question | Answer |
|---|---|---|
| BI | The station can sit on the receiver's DC spike when tuned by hand. Move the centre then? | No. The centre stays as built (BE); `dc_block` removes the spike. |
| BJ | The gain slider before the first Start, when the radio's steps are unknown? | Greyed out. |
| BK | Starting gain? | The tuner's automatic gain, as before. |
| BL | Starting volume? | The config's `default_volume` (0.8), as before. |
| BM | A "remove DC spike" control in the window? | Yes, a checkbox. |
| BN | The channel width control? | Narrow FM: 12.5 or 25 kHz, or typed. Wide FM: fixed at 200 kHz. |

## Step 7c as built (2026-12-05)

Code: `engine/src/controller.rs`, `Session::{set_channel, set_gain, set_rtl_agc}` in
`engine/src/runner.rs`, `ui/src/view_model/controls.rs`, `ui/src/window.rs` and `app.slint`.

| Choice | Value | Why |
|---|---|---|
| First manual gain | The middle of the radio's steps, when automatic gain is switched off and none has been chosen. | The same as the radio is given when opened. The config's `device_gain_dB` is still unused. |
| Gain after Stop | The slider keeps the last radio's steps and stays usable; choosing another radio greys it again. | BJ speaks of the first Start only. |
| Squelch while off | The slider is greyed and keeps its place. It starts at the config's `default_squelch` (-60 dB). | The engine keeps the threshold. |
| Level | Shown while receiving, whether the squelch is on or not, ten times a second. | BC. |
| Narrow width | Switching back to narrow FM returns to the last narrow width (12.5 kHz at first). | |
| Typed width | 3 to 500 kHz; a width that cannot be built at the sample rate is refused. | The protocol allows from 1 kHz; see below. |
| Mode change | The centre moves only if the wider channel no longer fits (BE). A short gap in the sound. De-emphasis is left as it is. | |
| Switches | RTL automatic gain and the DC checkbox are not saved. | Only the frame rate is saved (7e). |
| Slider steps by keyboard | Gain one radio step, volume 5%, squelch 1 dB. | |
| While a change is in flight | The controls keep what the user did until the engine has answered. | Otherwise a dragged slider is pulled back. |

**Why 3 kHz:** at 2.048 MS/s the filters hand over audio in bursts of 136 ms at 1 kHz wide, 68 ms
at 2 kHz and 32 ms at 3 kHz. The sound output starts with 60 ms in reserve (`PREBUFFER_S`), so
the narrowest two ran short. Counted over 30 minutes at 3, 12.5, 25 and 200 kHz, the amount of
audio stays within one burst of what it should be: no drift. `--listen --width` still accepts less.

**Tried** by the user with a NESDR SMArt v5 (2026-12-05): dragging the gain slider made the sound
choppy, as every position passed was written to the radio. See BO and BP.

| | Question | Answer |
|---|---|---|
| BO | When does the radio change gain while the slider is dragged? | It follows the drag, but only the newest position is written, at most about ten times a second. |
| BP | The volume and squelch sliders too? | No. They stay instant. |

As built: the controller keeps the newest gain and writes it at most every 100 ms. A step the
radio already has is not written. While the gain stays manual only the step is written; before,
each change first put the previous step back.

The user then reported the slider working well, and 7c is taken as done.

## Step 7d decisions (2026-12-05)

| | Question | Answer |
|---|---|---|
| BQ | The centre moves. What happens to the old waterfall rows? | They are left as they are. |
| BR | Brightness and range? | A checkbox for automatic, which follows the noise floor. With it off, sliders set them. |
| BS | Does the scroll wheel over the spectrum and waterfall tune the station? | Yes, by the chosen step. |
| BT | Waterfall colours? | A choice of colour maps. |

## Step 7d as built (2026-12-05)

Code: `ui/src/spectrum.rs` (drawing, plain Rust), `ui/src/window.rs` and `app.slint`;
`FrameQueue` in `engine/src/runner.rs` carries the frames.

| Choice | Value | Why |
|---|---|---|
| Frames' path | A queue of two, oldest thrown away, from the spectrum worker to the window. Not `Event`s. | The event channel is unbounded and the controller only wakes ten times a second. |
| Drawing | Both pictures are pixel buffers the size of their place on screen, one pixel to a screen pixel. | Needs no extra `slint` feature. At first they were 640 wide and stretched, which looked blocky in a large window. |
| Redraw | When frames arrive, at the config's frame rate. | |
| Narrow signals | Each column shows the strongest of its bins. | |
| Smoothing | The plot only, an average with weight 1/`spectrum_averaging`; it starts again when the centre moves. Waterfall rows are unsmoothed. | BD. |
| Automatic range | From 5 dB under the middle value of the plot, 60 dB tall, following slowly. One scale for both pictures. | BR. |
| Sliders | Floor -140 to 0 dB and range 10 to 120 dB, starting where the automatic scale was. Since 2026-12-13, asked for by the user: they stand upright with the "Auto" box in a strip at the right of the pictures, as in SDR++, which stays when the panel is hidden. To keep the strip narrow its names read from the bottom up; they are pictures (`ui/assets/`, Noto Sans), as the software renderer cannot turn text. While automatic is on they are greyed and follow the scale. | BR. |
| Colour maps | Blue to yellow (first), Heat, Grey, Green, Red, amber, green, Viridis, Turbo, Amber, Night red, Molten. The config's `color_map` picks one by name; `default` or an unknown name gives the first. | BT. |
| Marker | A line at the station and the channel shaded, through both pictures, placed from the tuning rather than the frame. | Moves as soon as the station does. |
| Stop and Start | The pictures stay after Stop and are cleared at Start. | |
| Saved | None of the range or colour choices. | Only the frame rate is saved (7e). |
| Config keys | `show_waterfall` is honoured. `fft_height`, `peak_hold` and `zoom_model` are not used. | Peak hold is later (BD). |
| Window | Now 700 by 740, at least 560 by 640. | Room for the pictures. |

**Tried** by the user with a radio (2026-12-05): "mostly fine"; the waterfall looked blocky when
maximised, and click-to-tune was wanted.

| | Question | Answer |
|---|---|---|
| BU | Where does a click on the pictures tune to? | The multiple of the chosen step nearest the click. |
| BV | Which pictures respond? | The plot and the waterfall. |
| BW | What does a taller waterfall do? | One row per screen pixel, so more history. The config's `waterfall_history` is the least kept. |

Click-to-tune was outside the MVP until this. A click near either edge of the band moves the
centre, by the same rule as typing a frequency (BE). A history shorter than the window is only as
long as has been gathered since Start. Shrinking the window loses no history; a new Start does.

**Measured:** drawing both pictures and the window took 1.2 ms a frame at 700 by 740 and 5.3 ms
at 1920 by 1030 (16% of one core at 30 frames a second), release build, off screen, on an
i9-14900HX. Seen by the user on a real display: a release build is smooth when maximised, a debug
build lags. Processor use is not measured, nor anything on the target machines (step 8).

## Front-end corrections (2026-12-02)

Closes [ARCH_TODO.md §17](ARCH_TODO.md#17-front-end-corrections-and-where-they-sit). Asked and
answered one at a time.

| # | Question | Answer | What it means |
|---|---|---|---|
| T | Where does DC offset removal run? | At capture, before the fan-out. | One blocker on the raw stream; the spectrum and every demodulator see the same corrected samples. The other receivers surveyed do the same (survey not independently checked). |
| U | What does "capture never blocks" allow? | Never blocks, never allocates, a few operations per sample. | The capture thread already converts bytes to floats per sample, so strictly "copy-only" was never true. No filtering, FFT or resampling there. |
| V | On or off by default? | Off, with a user switch. | Raw samples stay untouched unless the user opts in. |
| W | IQ imbalance correction? | Deferred. | The front-end stage leaves a place for it; nothing is built. |
| X | Test fixture? | The synthetic source gains optional DC offset, IQ gain error, IQ phase error and frequency error, all defaulting to zero, during step 4. | Existing tests are unchanged. Corrections can be tested against known ground truth without hardware. |
| Y | A future IQ recorder? | Noted only. | A recorder must be fed from before the blocker, as gqrx does. Nothing is built now. |
| Z | How is the blocker's pole chosen? | Derived from the sample rate, holding a fixed notch of about 30 Hz (−3 dB). | Cutoff ≈ (1 − α) · rate / 2π, so α ≈ 0.9999 at 2.048 MS/s. The notch stays the same width if the rate changes. |

### What follows from the answers

- A small front-end stage (a single-pole DC blocker with a couple of floats of state) runs on the
  capture thread after the byte-to-float conversion and before `Fanout::copy_block`.
- The switch is a runtime setting applied between blocks, like consumer changes in the fan-out.
  It needs a typed setting in `messages` and a config key; neither is written yet.
- The pole must be recomputed when the sample rate changes.
- Frequency (PPM) error stays a device setting on `Radio`, still deferred (answer L above).

### Not decided

- Whether the notch width should become a user setting. It is fixed for now.
- Where the DC blocker sits relative to a future offset-tuning or direct-sampling setting
  (see [ARCH_TODO.md §18](ARCH_TODO.md#18-the-device-capability-model)).

## Device capabilities (2026-12-02)

Closes [ARCH_TODO.md §18](ARCH_TODO.md#18-the-device-capability-model). Asked and answered one at a
time.

Two helper agents read `librtlsdr`, gr-osmosdr, gqrx and SDR++ on 2026-12-02 (shallow clones,
source read, nothing built or run; line numbers were not rechecked). Findings that shaped the
answers:

- `librtlsdr` has **no** query for the tunable frequency range or the valid sample rates, in
  osmocom or the RTL-SDR Blog fork. It reports the tuner type, the gain steps, the current
  frequency and rate, and the direct-sampling and offset-tuning state. The rate limits (225001 to
  300000 Hz and 900001 to 3200000 Hz) are only in a header comment; `rtlsdr_set_center_freq` has no
  range check, and an out-of-range result depends on the tuner.
- gr-osmosdr (so gqrx) looks the frequency range up from a hardcoded table keyed on tuner type;
  SDR++'s RTL-SDR module reports and enforces none. Sample-rate menus are hardcoded in both, and
  they differ from each other.
- SDR++ exposes direct sampling, offset tuning, bias tee and PPM; gqrx reaches the first three only
  through device-string options.

| # | Question | Answer | What it means |
|---|---|---|---|
| AA | How does a backend report what it can do? | One `capabilities()` call on `Radio`. | One consistent snapshot; a new field later does not change the trait. |
| AB | Where does the type live? | A new `DeviceCapabilities` in `messages`, separate from `DeviceInfo`, sent as an event after a device opens. | The tuner type can only be read after opening, and listing must not open every radio. |
| AC | Frequency ranges for RTL-SDR? | None reported yet. | The type can carry ranges (empty for RTL-SDR); a failing tune is reported to the user. This departs from [PRODUCT_SCOPE.md §3.1](PRODUCT_SCOPE.md#31-rtl-sdr-and-frequency-coverage), which asks for an advisory profile where ranges cannot be queried; revisit when tuner coverage is tested. |
| AD | Sample rates? | The accepted ranges plus a suggested list. | Ranges are the `librtlsdr` limits. The list starts with 2.048 MS/s as the default and marks 2.4 MS/s and above as unverified ([PRODUCT_SCOPE.md §3.2](PRODUCT_SCOPE.md#32-rf-sample-rates)). |
| AE | Direct sampling, offset tuning, bias tee? | Support flags only. | Setters on `Radio` come when a step needs them. |
| AF | PPM? | A `set_ppm` setter on `Radio`, added with the feature; a supports-PPM flag now. | `rtlsdr_set_freq_correction` fixes both tuner and sample clock, so it is a device setting (still deferred, answer L). |
| AG | What else does it carry? | The tuner type (an enum with an Unknown value) and the gain steps. | `gains()` moves into the capabilities value; the gain setters stay. No transmit flag (receive-only). |
| AH | What do the synthetic and file sources report? | Minimal real-looking values: tuner Unknown, no ranges, the opened rate as the only accepted rate, no gains, all flags false. | The UI and tests use the same path as a real radio. The file source's fixed rate also fits the missing-header rate problem in [ARCH_TODO.md §19](ARCH_TODO.md#19-a-measurement-procedure-for-the-acceptance-criteria). |

### What follows from the answers

- `Radio` gains `capabilities()`; `gains()` goes. This breaks the three existing backends once,
  while there are only three.
- `messages` gains `DeviceCapabilities`, a tuner-type enum, a sample-rate range type and an event
  that carries them. None is written yet.
- Nothing in the trait grows for direct sampling, offset tuning, bias tee or PPM until a step needs it.

### Not decided

- The exact suggested sample-rate list.
- Whether an advisory per-tuner frequency table is added once tuner coverage has been tested.
- How the engine tells the user that a tune failed, since `librtlsdr` gives no reliable signal.

## Measurement procedure (2026-12-02)

Closes [ARCH_TODO.md §19](ARCH_TODO.md#19-a-measurement-procedure-for-the-acceptance-criteria) for
the MVP. Asked and answered one at a time. The criteria themselves (A1 to A10) are in
[PRODUCT_SCOPE.md §5](PRODUCT_SCOPE.md); this section says how each is measured.

| # | Question | Answer | What it means |
|---|---|---|---|
| AI | Which machines are the reference configurations? | All three: the development PC, a Raspberry Pi 4 and the 2010 Core i laptop, as separate rows. | Each row records the exact OS release, architecture, graphics session and renderer, receiver and driver, and audio device. A claim never carries over from one row to another. |
| AJ | What is the RF fixture for A4? | None for the MVP. A4 is deferred and reported as unverified. | Demodulation correctness is covered by known-IQ tests (A7). A4 needs a signal generator or second SDR in a conducted setup; revisit when one exists. |
| AK | How is processor use measured? | Process CPU time over a fixed run, read from the OS. | Run 60 s of live capture, demodulation and spectrum, and report CPU time as a share of one core and of all cores. The same method on every machine. |
| AL | How is the frame rate counted? | Frames the GUI actually presents. | One INFO log per frame (count, duration, dropped), as in `LOGGING_PLAN.md`. A2 passes if at least 5 per second hold for 10 consecutive seconds with no frozen UI. The renderer and display size are recorded. |
| AM | How are lost samples counted? | The fan-out totals plus the radio's own count where the library reports one, logged when the run ends. | A run passes only if the demodulation and audio consumers lost nothing. The spectrum consumer is allowed to drop. |
| AN | How is audio checked (A5)? | The device and audio API are recorded per machine, and the user confirms audibility by ear. | Exact host API, device name and rate; 5 s of playback with the underrun count read from the log. |
| AO | What does a failed check mean? | It blocks that machine's support claim only. | The failure is recorded as a known limitation. A failure of A7 (demodulation correctness) or A8 (recovery behaviour) blocks the release on every machine. |
| AP | How do replay fixtures carry their rate? | A sidecar metadata file next to each recording. | A small TOML file with rate, centre frequency, sample format and notes. The file source refuses to open a recording without one, so a wrong rate cannot happen silently. The raw file stays plain 8-bit IQ, so other tools still read it. |

### What follows from the answers

- The file source needs a sidecar reader and a refusal path. Its sample-rate parameter goes. The
  sidecar's field names are not written yet.
- The GUI needs the per-frame INFO log from step 7d, and the engine needs a run-end summary of
  fan-out losses. Neither exists yet.
- Step 8 is a recorded run per machine, with the figures above written into the support record
  ([PRODUCT_SCOPE.md §2](PRODUCT_SCOPE.md#2-operating-system-and-architecture-support-contract)).

### Not decided

- The exact length of the repeat set and the number of runs per machine.
- How the support record is stored (a file in `docs/`, or a release note).
- A4, A3 and A6 procedures; they wait on a fixture, the scanner and the first-run flow.

### Side panel (2026-12-05)

Asked for by the user after trying 7d: the pictures on the right and the settings in a dockable
panel on the left, as other SDR programs do.

| | Question | Answer |
|---|---|---|
| BX | `slint` has no docking. What does "dockable" include? | Hide and show, drag its edge to resize, and swap it to the right side. No floating window. |
| BY | Where do the frequencies, step and Start/Stop go? | A bar along the top, in sight when the panel is hidden. |
| BZ | Is the panel split into sections? | Yes, ones that fold. |
| CA | Are its width, side, hidden state and folded sections remembered? | Yes, built with the saving in 7e. |

**As built**, choices made without asking:

- Sections: Radio (device, gain, AGC, DC spike), Receiver (mode, de-emphasis, width, squelch,
  level), Audio (volume, mute) and Display (range, colors, side).
- The side is changed by a "Panel on the right" box in Display.
- The panel starts 300 pixels wide and can be 260 to 520, always leaving 400 for the pictures.
- Its edge is dragged, or reached with Tab and moved with Left and Right.
- The panel scrolls when it does not fit, and scrolls to a control that is given the keyboard.
- The window now prefers 1100 by 700 and is at least 820 by 480.

The panel is our own layout, not a docking library, so there is no new dependency.
`MainWindow.layout-changed` reports what 7e will need to save.

### Step 7e decisions (2026-12-05)

| | Question | Answer |
|---|---|---|
| CB | How is the frame rate chosen? | A short list that can also be typed into, or else a number box with up and down. `slint` has no list to type into, so it is a number box. |
| CC | Besides frame rate, window size and panel layout, are the display settings saved? | Yes: color map, automatic range, floor and range. |
| CD | When is the config written? | As things change, editing only the lines concerned. |
| CE | The verbose logging switch? | Now, in a small Diagnostics section. Never saved. |

**Frame rate as built**, choices made without asking: 5 to 60 can be chosen (a config value
outside that is used until changed); the box is our own with − and + buttons, because `slint`'s
`SpinBox` takes the scroll wheel even without the keyboard, and so would change while the panel
was being scrolled. Up and Down also step it.

**Saving as built**, choices made without asking:

- The window reports which setting changed; a thread in the binary writes it, as
  [CONFIG_ARCH_DECISIONS.md](CONFIG_ARCH_DECISIONS.md#saving-from-the-settings-panel) describes.
  It writes half a second after the changes stop, and at once on closing.
- Only the lines concerned change; comments and unknown keys stay. A failure is shown in the
  window.
- The window's size and whether it is maximized are saved once they have held still. Its position
  is not: Wayland gives programs no way to read or set it, and without a list of screens it could
  not be checked elsewhere.
- A maximized window keeps the size it had before, to return to.
- The floor and range are saved only while the scale is manual.
- Mode, gain, volume, squelch and the station are still not saved.

**Verbose logging as built:** a box in a Diagnostics section, which folds like the others. While
it is on, "Verbose logging is on" shows under the top bar, even with the panel hidden. It follows
`SIGUSR1` too. A release build compiles `debug` lines out (`release_max_level_info`), so there the
switch adds little, and the panel says so. A debug build writes them.

**Not yet checked:** a person using any of 7e, in particular whether the window comes back the
same size and maximized on a real desktop. The tests use an off-screen window.

### Sample rate and tuner filter (2026-12-05)

Asked for by the user: control of the RTL-SDR's bandwidth. The radio had been at the config's
2.048 MS/s, with the R820T tuner's filter following the sample rate.

| | Question | Answer |
|---|---|---|
| CF | Which is controlled? | Both the sample rate and the tuner's filter. |
| CG | Which sample rates? | "Up to 3.2, and 0.25 too": 0.25, 1.024, 1.536, 1.92, 2.048, 2.4, 2.56, 2.88, 3.2 MS/s. A short gap on changing is accepted. |
| CH | How is the filter chosen? | Automatic, or one of the tuner's real widths no wider than needed for the rate. The center moves as needed to keep the station inside it. |
| CI | Saved? | Both. |
| CJ | Wide FM at 0.25 MS/s, which is too slow for it? | "Still attempt to decode, just within the bounds of the sample rate." |
| CK | Show lost samples? | Yes, a note while it is happening. |

**Engine as built**, choices made without asking:

- A channel is received as wide as asked, up to four fifths of the sample rate. Where the filter
  has less room to fall off than usual, it falls off more steeply: wide FM at 0.25 MS/s keeps its
  200 kHz (changed after the user asked why it was 192 kHz). The station then sits on the center.
- A wide channel at a rate below two and a half of its width is no longer refused, at any rate.
- Samples are handed over about 16 ms at a time at low rates; a full block at 0.25 MS/s would hold
  131 ms, longer than the audio is queued ahead.
- The filter widths are offered only for R820T and R828D tuners. 6, 7 and 8 MHz are left out.
  Automatic at 2.56 MS/s and above still lets the library pick 6 MHz, as before.

**Controller and saving as built**, choices made without asking:

- A new sample rate while receiving stops and reopens the radio. If the radio will not use it, the
  old rate comes back and receiving carries on.
- A new rate places the station afresh. A filter wider than a lower rate allows goes back to
  automatic. A new filter moves the center only if the station would be outside it.
- Lost samples: the samples arriving are counted against the clock over two seconds (more than 2%
  short counts), besides those the demodulator could not take. The first second after a start is not
  judged. Smaller losses than 2% inside the radio or USB are not noticed.
- Saved as `device.sample_rate` and `device.tuner_bandwidth` (0 for automatic).

**Window as built**, choices made without asking:

- "Sample rate" and "Tuner filter" are in the Radio section, under "Look again". A config rate that
  is not one of the offered ones is listed with them.
- The filter widths are known once the radio has been started; before that the list holds only
  Automatic and any saved width.
- Both are saved when the engine reports them changed, so a refused rate is not saved.
- The waterfall and averaged spectrum start afresh when the sample rate changes.
- The lost-samples note is in red in the line under the top bar.

Tried by the user at 0.25 MS/s with wide FM, before the change to 200 kHz: "It sounds perfectly
fine." After the change to 200 kHz: "Yep still sounds good." The rest is not yet reported.

### Saving what was tuned (2026-12-05)

Asked for by the user: "I would like the center frequency and station frequency saved too." This
overturns part of decision 7 in
[`CONFIG_ARCH_DECISIONS.md`](CONFIG_ARCH_DECISIONS.md#session-restore-model).

| | Question | Answer |
|---|---|---|
| CL | Besides the frequencies, what is saved? | Everything tuned: mode and width, gain, automatic gain, volume, mute, squelch. |
| CM | `--tune` or the saved frequency? | `--tune` wins, and becomes the saved one once something changes. |

**As built**, choices made without asking:

- Kept in `config.toml`, in a `[session]` table the program writes, not in a separate state file.
  The `[demod]` and `[device]` values stay as the starting values when nothing is saved.
- De-emphasis, RTL automatic gain and Remove DC spike are saved too.
- Everything is saved together whenever the receiver reports any of it changed.
- With `--tune` the saved center is ignored as well. A saved center that no longer holds the
  station (the rate or filter was edited) is replaced.
- A saved value that is missing, of the wrong type or out of range is ignored on its own.
- A saved mute is kept: the program then opens silent.

After this was built the user said: "I'm satisfied so far."

## Step 8 decisions (2026-12-05)

Asked before building what the user runs on the target machines.

| | Question | Answer |
|---|---|---|
| CN | How does a measurement run work? | `--measure 60`: opens the window, starts the radio, measures 60 seconds, prints a summary and quits. |
| CO | The software renderer cannot report frames reaching the screen. What is counted instead of answer AL's presented frames? | Spectrum and waterfall pictures handed to the window, logged once a second (not once a frame). It may read high if the screen skips some, so the user also says whether it looked smooth. |
| CP | Where are results kept? | [SUPPORT_RECORD.md](SUPPORT_RECORD.md), one row for each machine. |
| CQ | Screen readers do not work (`slint`'s `accessibility` feature is off). | Left off for now; something for later. |

### Step 8 measuring, as built

Built and tried only on the development machine, with a 10-second muted run. **No target machine
has been measured.** Runs made since are in [SUPPORT_RECORD.md](SUPPORT_RECORD.md).

Choices made without asking:

- Measuring starts 5 seconds after the first picture, so that starting up is left out. It gives up
  if no picture comes in 20 seconds, or the receiver reports a problem before one does.
- The receiver and window are as they were left. A run saves settings as any other run does.
- Processor use is read from `/proc/self/stat`, so it is measured on Linux only. On Windows the
  rest of the summary works and that line says it was not measured.
- The summary also gives the time to make and hand over a picture (mean and worst), to judge
  whether [MVP_PLAN.md](MVP_PLAN.md) steps 9 and 10 are needed. It does not include `slint`
  drawing the window.
- Lost samples: the demodulator's and the dropped audio count against a run; the spectrum's do
  not. Samples lost between the radio and the program are not reported by the library, so the
  share that arrived is compared with the clock, and under 98% counts as lost. A sound gap while
  measuring also counts against the run.
- The program does not force the settings for a run, because it would then save them over the
  user's. [SUPPORT_RECORD.md](SUPPORT_RECORD.md) says what to set.
- Every normal run now logs `run_totals` at Stop, and a `frames` line for each second with
  pictures.
- The summary cannot know the screen's size, the USB port or the radio's board revision; the user
  adds those.

## Step 9 decisions (2026-12-05)

Asked for by the user: colour only the new waterfall row, with a checkbox in the Display section
to choose between that and redrawing everything.

| | Question | Answer |
|---|---|---|
| CR | The automatic range creeps on almost every update, which would recolour everything each time. What happens while the box is ticked? | The scale moves in whole 1 dB steps. Unticked it creeps as before. |
| CS | Ticked or unticked to begin with? | Unticked. |
| CT | What does it say? | "Colour only new rows", with a tooltip describing what it does. |

### Step 9 as built

- `ui/src/canvas.rs` keeps the waterfall between updates: it moves the rows that still hold down
  and asks for only the new ones. `ui/src/spectrum.rs` colours a row in one function that both ways
  use. A test compares the two, pixel for pixel, through new rows, resizes and every setting.
- Everything an old row's colour depends on is in one value (`Look`): colour map, floor, range
  and how often the history was thrown away. A change in it, or in the size, recolours all.
  **Anything new that affects the colours must be added there.**
- The plot is still drawn in full, and `slint` still draws the whole window. The plot and the
  waterfall, in both ways of drawing it, take turns between two buffers in `Canvas` (`update` keeps
  one picture between updates, `redraw` draws one in full), so no picture buffer is made per draw.
- Saved as `[spectrum] waterfall_new_rows_only`; a config without it means unticked.

Choices made without asking:

- Two picture buffers take turns, so the one on screen is never written (writing it would make
  `slint` copy all of it). That costs the memory of one more waterfall, and of one more plot. It
  must be two, not one reused: `slint` tells a new picture from the old by where its pixels are,
  so a picture written in place and handed over again would never be redrawn.
- A held floor moves when the followed one is 1 dB or more from it, and then to the nearest dB.
- The plot and the scale's labels use the held floor too, so the pictures share one scale.
- The tooltip appears on mouse hover only; keyboard users do not see it.
- The checkbox does something only while the waterfall is shown; it is not greyed out otherwise.
- `--measure` says which way the waterfall was drawn, or "mixed" if it changed during the run.
- The label is spelt "Colour", as given; the list beside it still says "Colors".

Tried on the development PC only, **with the built-in synthetic radio put in by temporary code**
(no radio was connected), muted, 1280x720, one 15-second run each way:

| | Everything | Only new rows |
|---|---|---|
| Making a picture, mean / worst | 2.3 / 5.5 ms | 0.7 / 1.3 ms |
| Processor use, one core | 23.8% | 18.2% |

No hidden copy of the buffers was seen. These figures are not comparable with runs on a real
radio.


## Delay decisions (2026-12-05)

The user asked to choose the length of the capture buffer in the Radio section, "say perhaps ...
1 second", with `rtl_tcp` servers in mind for later (not part of this).

| | Question | Answer |
|---|---|---|
| CU | Spare room for when the computer stalls, a delay that fills before playing, or both? | A delay now. |
| CV | Which choices? | None, 0.1, 0.25, 0.5, 1 and 2 s. |
| CW | The sound only, or the spectrum and waterfall too? | Both. |
| CX | What happens to what waits when the radio's centre moves? | Empty it and fill again. |

## Delay as built (2026-12-05)

- A "Delay" list under "Tuner filter", saved as `[device] capture_delay_ms` (0 is none). The
  config accepts 50 to 5000 ms; a length that is not in the list is listed with it.
- With a delay, the capture thread puts blocks in one ring (`engine/src/delay.rs`) and a pacer
  thread lets them into the fan-out at the sample rate by the computer's clock. So the sound and
  the pictures are late together, and everything after the fan-out is as before.
- With none there is no such ring or thread: the receiver runs as it did before.
- A ring that only gave back what it had as soon as it had it would protect nothing, which is why
  the blocks are paced.
- A radio's clock differs slightly from the computer's, so the pace is nudged, by a tenth of a
  percent at most, to hold the delay's length.
- A gap in supply shorter than the delay is not heard. A longer one empties it, and it fills
  again before anything comes out; each time is logged (`delay_ran_dry`).

Choices made without asking:

- The first entry says "None", not "Automatic": nothing adapts.
- Changing the delay restarts the receiver, with a short silence.
- Choosing a delay means silence and still pictures for that long at each Start, and after each
  move of the centre. Tuning within the captured band, mode, squelch and volume act at once.
  Gain, tuner filter and DC spike removal changes are heard and seen late by the delay. The
  spectrum's VFO marker moves at once, ahead of the sound.
- `--listen` (the command line) takes no delay.
- The ring has room for the delay, plus a quarter of it or half a second (the larger), plus four
  blocks. At 2 s and 3.2 MS/s that is about 65 MB, more than the 20 to 26 MB the choices
  question mentioned for 1 s. It is allocated at Start.
- A pacer that wakes late makes up what it missed, at no more than 1.5 times the radio's rate.
- After the whole computer stalls, the delay may be left longer or shorter than chosen. It
  returns at the nudged pace, which takes at least a thousand times as long as the difference.
- Samples that find the ring full are counted with the demodulator's lost samples.
- The pacer looks every 4 ms and lets out at most three blocks at a time.
- `--measure` prints the delay.

Tried with the synthetic radio only (no radio was connected), release build, 2.4 MS/s, wide FM,
spectrum on, 20 s each with none, 0.1 s and 2 s: first sound after the delay, nothing lost, no
refills, no audio dropped. Riding out real gaps cannot be shown until there is a source that has
them, such as `rtl_tcp`.

## AM, SSB and tone decisions (2026-12-06)

The user asked for AM and SSB in the same list as the two FM modes, "high quality demodulation",
and a tone control with a checkbox, its setting kept for each mode. Open-source receivers and the
literature were surveyed first; no code was copied from them.

| | Question | Answer |
|---|---|---|
| CY | What will be listened to? | AM broadcast, shortwave and ham HF, airband, VHF/UHF SSB. Mostly airband. HF with the Blog V4 dongle is deferred. |
| CZ | What kind of tone control? | One dial, cut or boost. |
| DA | Where does it go? | In the receiver controls (the user wrote "radio section"; the mode list is in Receiver). |
| DB | Which AM detector? | Both envelope and synchronous, with a switch. |
| DC | The AM width to start with? | 10 kHz. |
| DD | How is SSB's level held? | A list: Fast, Medium, Slow. |

## One receive chain, and the limit after the volume (2026-12-06)

- `engine/src/demod/chain.rs` is the chain for every mode; each mode's detector is its own file.
- The audio output now limits after the volume, not before, so that turning the volume down
  also brings back audio that peaks above full scale.

## AM as built (2026-12-06)

- Modes list: AM. "AM detector": Envelope, Synchronous, Sync upper side, Sync lower side.
  The synchronous ones show whether they are locked, and how far off the carrier is, after the
  signal level.
- Widths 6, 8, 10, 12, 16 and 20 kHz, or typed; remembered. The audio reaches half the width.
- Saved as `[session] am_width_hz` and `am_detector`.

Choices made without asking:

- The level is set by the carrier: it is averaged over 100 ms, and picked up in 10 ms when a
  transmission starts. Full modulation comes out at half of full scale. A 20 Hz high-pass
  removes the carrier itself.
- Synchronous detection follows a carrier up to 2 kHz off; a large error can take seconds to
  pull in. Unlocked, it falls back to envelope detection over 10 ms.
- Sync on one side: that side from the carrier to half the width, with a 300 Hz transition.
- The channel filter falls off over 15% of the width, as in FM.
- No filter handles more than 30 ms at once (this also affects very narrow typed FM widths).
- Default step 25 kHz (there is no 8.33 kHz step). Typed widths from 3 kHz.
- De-emphasis does not apply to AM and is not shown.
- No noise blanker, notch filter or frequency correction.
- If the typed centre equals the station, the capture's DC spike removal takes the carrier away.
- `--listen --mode am` was added; the synthetic station is FM only.

Changed after the user tried it (2026-12-06): "AM detector" and "SSB levelling" are shown only
in the modes they belong to, not greyed out in the others.

The user then asked the same for "De-emphasis" (now shown in the FM modes only), and for wide FM's
width to be changeable (replacing the fixed width of answer BN): 100, 120, 150, 180, 200 (default)
and 250 kHz, or typed from 80 to 500 kHz, remembered as `[session] wide_width_hz`. The deviation
and audio filter stay as before, so only what the channel filter lets through changes. The list
and the limits were chosen without asking.

## Tone control as built (2026-12-06)

- A "Tone control" checkbox and a slider, -12 to +12 dB in 1 dB steps, labelled with the amount.
- One setting for each mode, saved as `[session] tone_fm_w`, `tone_fm_n`, `tone_am`,
  `tone_usb` and `tone_lsb`.
- A high shelf (`engine/src/dsp/tone.rs`), the last stage of the chain. Unticked, the audio is
  bit for bit what it was without the control.
- It cannot bring back what a narrow channel filter has removed: for brighter AM, widen the
  channel as well.

Choices made without asking:

- Half way up at 2.5 kHz in wide FM and AM, and 1.5 kHz in narrow FM and SSB; a gentle slope
  (shelf slope 0.5).
- Unticked and at 0 dB to start with; the slider is greyed out while unticked.
- Moves of the slider are eased over 20 ms and the checkbox cross-fades over 10 ms.
- It comes after the squelch, and before the volume.
- A boost can push loud audio into the limit; turning the volume down cures it.

## SSB as built (2026-12-06)

- Modes list: USB and LSB. The station frequency is the dial frequency (where the carrier
  would be). "SSB levelling": Fast, Medium, Slow.
- Widths 1.8, 2.4, 2.7 (default), 3.3 and 4 kHz, or typed from 1 to 10 kHz. The width is the
  audio's, from 150 Hz up. USB and LSB share it. Saved as `ssb_width_hz` and `ssb_agc`.
- The receiver tunes to the middle of the sideband, filters it (300 Hz transition, 80 dB) and
  moves it back (`engine/src/demod/ssb.rs`). A test requires 60 dB rejection of the other
  sideband from 300 Hz out.
- The automatic gain sees 8 ms ahead, comes down in 2 ms, and recovers in 50 ms (Fast), 250 ms
  (Medium) or 500 ms after waiting 1 s (Slow). It amplifies up to 80 dB.

Choices made without asking:

- Medium to start with. The strongest audio is held at half of full scale.
- New steps of 10, 100 and 500 Hz; SSB's default step is 100 Hz. There is no fine-tune
  (clarifier) control beyond the steps.
- The spectrum marker covers the side of the dial frequency that is received.
- Within 150 Hz of the dial on the other side, signals are only partly removed.
- With no signal, the gain raises the band's noise to full level. The squelch is the remedy.
- Changing the levelling speed rebuilds the demodulator, with a short gap.
- Where the centre goes, and the check that the channel fits the captured band, treat the
  channel as the width centred on the dial. SSB reaches a few kHz further on one side, into
  the unused tenth at the band's edge.
- `--listen --mode usb` and `lsb` were added.

AM, SSB and the tone control are tested on made-up signals only. None had been tried on a real
radio when this was written.

## HF with the current dongles (researched 2026-12-06, deferred)

Nothing here was built or tried on a radio; it is from documentation and source.

- **RTL-SDR Blog V4:** needs osmocom `librtlsdr` 2.0.0 or later (the V4 Lite 2.0.3), or the
  `rtlsdrblog` fork. Setting a centre below 28.8 MHz switches its upconverter in by itself, so
  the real frequency is passed and direct sampling must not be used. The vendor's lower limit is
  500 kHz; exactly 28.8 MHz is to be avoided. The app has no lower limit of its own, so typing a
  medium-wave frequency may simply work.
- Library versions: Arch 2.0.3; Ubuntu 24.04 2.0.1; Debian trixie and Raspberry Pi OS trixie
  2.0.2; Debian and Raspberry Pi OS bookworm 0.6.0, which does not support the V4.
- **Nooelec NESDR SMArt v5:** below 24 MHz needs `rtlsdr_set_direct_sampling(2)` (the Q branch)
  and 0 otherwise, with gain and filter applied again on leaving. Tuner gain and filter do
  nothing in direct sampling. Signals alias about 14.4 MHz.
- In the `rtlsdrblog` fork, `rtlsdr_set_offset_tuning` on these tuners switches the bias tee:
  never call it.

## Zero-tail squelch decisions (2026-12-06)

Asked for by the user: an optional squelch, for every mode, that closes the moment the signal
is lost, with no burst of static at all, but plays through a dropout the signal returns from
within a set time (about 0.25 s, adjustable). The audio being late by that much is accepted.

| | Question | Answer |
|---|---|---|
| DE | How is the hold time chosen? | A list (0.1, 0.25, 0.5, 1, 2 s), or typed. |
| DF | One setting, or one for each mode? | For each mode. 0.25 s, but 1 s in USB and LSB. |
| DG | Are very short bursts above the threshold ignored? | No: anything above it opens the squelch or keeps it open. |
| DH | Where do the controls go? | Under the squelch slider, shown only while Squelch is ticked. |

## Zero-tail squelch as built (2026-12-06)

- A "No squelch tail" checkbox, and while it is ticked a "Hold s" and a "Margin ms" list and
  box. Saved as `[session] tail_fm_w`,
  `tail_fm_n`, `tail_am`, `tail_usb` and `tail_lsb`. Hold times from 0.05 to 5 s.
- `engine/src/demod/tail.rs` is the last stage of the chain. It measures the channel's power in
  windows, delays the audio, and lets through each transmission from its first window to a
  little before its last. Everywhere else the audio is exactly zero. Unticked, or with Squelch
  off, there is no delay and the squelch is as it was.
- Tests run the whole demodulator in all five modes on made-up signals: from the time the
  signal stops there is not one non-zero sample, with the threshold high or about 10 dB above
  the noise. Not tried on a real radio.

Choices made without asking:

- Windows of 2 ms (wide FM), 4 ms (narrow FM and AM) and 10 ms (SSB). The cut is from the
  start of the last such window, less the margin. With the usual margins, about 3 to 5 ms of
  the end of a transmission is lost in wide FM, 2 to 6 ms in narrow FM and AM, and up to 12 ms
  in SSB.
- 2 ms fades, which end before the cut.
- The threshold is the slider's own, without the ordinary squelch's 2 dB margin and 50 ms wait.
  The short windows vary more than the level shown, so the threshold may need to be a little
  higher. With it too close to the noise, noise keeps opening the squelch (answer DG).
- The audio is late by the hold time and about 10 to 40 ms more. The spectrum, waterfall and
  signal level are not delayed, so they run ahead of the sound.
- "Muted by squelch" follows what is being heard, not what is being received.
- Tuning, changing mode or width, and moving the centre drop the waiting audio and start again
  from silence. So does ticking the box or changing the hold time.
- Changes to tone, de-emphasis and the squelch threshold are heard late by the delay; volume
  and mute act at once.
- `--listen` has no zero tail.

### The margin (added the same day)

Asked for by the user: the safety margin as a setting, shown, like the hold time, only while
"No squelch tail" is ticked. Choices made without asking:

- 0, 1, 3, 5, 10 or 20 ms, or typed in whole milliseconds up to 100. Kept for each mode, saved
  as `margin_ms`. It starts at 3 ms, and 10 ms in USB and LSB, as the fixed values were.
- A longer margin cuts that much more and makes the audio that much later. A transmission
  shorter than about a level window and the margin together may not be heard.
- Measured on made-up signals with no margin, over 14 stop times: nothing got through in wide
  FM; sound ran past the stop by up to 0.7 ms in narrow FM, 1.1 ms in AM and 8.5 ms in SSB.

## Audio cut decisions (2026-12-06)

Asked for by the user: two checkboxes in the receiver section, "High-pass 300 Hz" to remove the
sub-tones used with FM (and sometimes other modes), and "Low-pass 3 kHz" as a treble hiss cut,
for every mode.

| | Question | Answer |
|---|---|---|
| DI | One setting, or one for each mode? | For each mode. |
| DJ | How steep? | Both 24 dB per octave was chosen, but see DL. |
| DK | Where in the audio path? | After de-emphasis, before the tone control. |
| DL | Plain 24 dB/octave high-pass, or a sharp one? | Sharp, near 260 Hz. A plain one is only 14 dB down at 203.5 Hz and 7 dB at 254 Hz, so most sub-tones would only be reduced. |

## Audio cuts as built (2026-12-06)

- `engine/src/dsp/speech_cut.rs`. The high-pass is a 7th-order Chebyshev type II: at least 30 dB
  down at and below 254.1 Hz (the highest standard sub-tone), 3 dB down at 300 Hz, within about
  0.2 dB of flat from 350 Hz. The low-pass is a 4th-order Butterworth, 3 dB down at 3 kHz and 24
  dB down at 6 kHz. The tests check these at 8, 44.1 and 48 kHz.
- Switching is cross-faded over 10 ms; off, the audio is bit-exact. Saved as `[session] cut_fm_w`,
  `cut_fm_n`, `cut_am`, `cut_usb` and `cut_lsb`.
- The cuts sit before the squelch, so nothing rings after it closes, and the zero tail is still
  the last stage, so closed is still exactly zero (tested in all five modes with both on).

Choices made without asking:

- The cutoffs are fixed; there is no setting for them.
- The high-pass rings for a few milliseconds after a sudden change in the audio, as any sharp
  filter does. It has no effect on the squelch or the level display, which are measured before.
- In SSB the audio is already limited to its own passband, so the low-pass mostly affects
  the 3.3 and 4 kHz widths.

## Stereo FM decisions (2026-12-06)

Asked for by the user: listen to FM broadcast stations in stereo, with a quality algorithm that
works in a fringe reception area and still performs well on a good signal. A dropdown, shown only
in wide FM, with mono, stereo and auto; auto works like a car radio, going back to mono when the
signal is too weak for good audio. Researched with subagents (the papers and patents they found,
SDR++, GNU Radio and SDRangel; no code copied).

| | Question | Answer |
|---|---|---|
| DM | How should Auto move between stereo and mono? | A gradual blend, treble first, not a switch. |
| DN | Extra help for weak signals? | A click suppressor (on the multiplex, always on in wide FM). The separate treble roll-off was not ticked; see below. |
| DO | Adjustable thresholds? | A slider in the window, shown only while Auto is chosen. |
| DP | Show what is being decoded? | Yes, next to the signal level. |

## Stereo FM as built (2026-12-06)

- **Audio path.** The ring and the sound device now carry left and right. Mono modes put the same
  sample in both. See `AUDIO_PLAN.md` section 7.5.
- **The decoder** (`engine/src/demod/stereo.rs`), fed from the discriminator's multiplex:
  1. Down to the nearest rate that fits 120 kHz (128 kHz from the usual 512 kHz, 120 kHz from 600 kHz),
     with everything above the rate minus 54 kHz rejected (74 kHz at 128 kHz), so the strong noise there does not
     fold into the difference band.
  2. A band-pass of about 230 taps (233 at 128 kHz) on the 19 kHz pilot and a second-order loop (20 Hz noise bandwidth,
     damping 0.707) that follows it. The signal is delayed by the band-pass's own delay, so the
     38 kHz carrier is in step with it.
  3. Sum and difference go through the same 15 kHz filter, so they stay in step, to the audio rate.
     The difference is corrected for the discriminator's small loss at 38 kHz.
  4. The pilot's signal-to-noise ratio is measured against what is left of it once the locked
     pilot is subtracted, so the programme's loudness does not matter. It is converted to a
     carrier-to-noise ratio: the offset (-9.3 dB) was found with made-up stations of known
     ratio (`engine/tests/stereo.rs`, the ignored `measure_` test prints the figures).
  5. Auto: the difference is fully used at the slider's value (default 22 dB), and not at all
     6 dB below it. The treble (above 3 kHz) of the difference goes to mono 3 dB sooner than the
     rest. This is how I read answers DM and DN together. It goes toward mono in 25 ms and back in
     25 ms too (the user tried it in place of the first choice of 0.5 s and kept it). Stereo: the full difference whenever the pilot is locked. Without a locked pilot the two
     channels are exactly the same.
- **Click suppressor** (`engine/src/demod/fm.rs`): a multiplex sample beyond 1.7 times the
  75 kHz swing (a station can send about 1.33) is replaced by the last good one, with two more after
  it. Anything within the station's own swing is untouched. Wide FM only, in mono too; on to
  begin with, with a checkbox (answer DQ). Narrow FM was tried and left out, see answer DR.
- The lock decision and blend target are made once for each block of audio, not for each sample,
  so the block size changes the output by a little (about 0.010 on a signal of 0.5, -34 dB, in a
  test, with the 25 ms fade; 0.003 with the first 0.5 s one), and never by a step. Doing it for each sample is left until it matters.
- **A new station starts as mono**: tuning to another channel resets the pilot's lock and the blend.
- The window shows "stereo", "mono" or "stereo NN%" after the signal level.
- Saved as `[session] stereo` and `stereo_threshold_db`, once for all, not for each mode.

### Click suppressor checkbox, and narrow FM (2026-12-06)

| | Question | Answer |
|---|---|---|
| DQ | A checkbox to turn the click suppressor on or off? | Yes, shown only in wide FM. It is on to begin with, as it was. It acts at once, with no gap. |
| DR | Use the suppressor in narrow FM too, with its own threshold? | Yes. (A weak narrow FM signal makes the same clicks. AM and SSB have no discriminator, so no such clicks; their impulse noise would need a noise blanker, which was offered and not asked for.) |

As built: the checkbox is shown in wide FM only, one setting saved as `[session] click_suppressor`.

**DR was tried and not kept.** Narrow FM got the suppressor with a threshold at the channel edge
(2.5 times the nominal deviation), and `engine/tests/fm.rs`, "a stronger station one channel away
does not drown the wanted one", failed: the wanted tone fell to 0.82 of its level. Raising the
threshold to 4 and 6 did not cure it (0.79 and 0.86); only 10 and above passed. The reason is the
detector's range. The discriminator's output cannot exceed half the intermediate rate over the
deviation: about 6 at 25 kHz channels and about 10 at 12.5 kHz. A click uses all of that range, and
so do the spikes that a strong neighbouring station leaves in the output. In wide FM the range
is far larger than the 1.7 threshold (the most it can output is about 3.4 at 512 kHz, a station never goes beyond
1.33), but in narrow FM no threshold separates the two. A threshold that passes the neighbour
test (10 or more) would catch no clicks at 25 kHz at all. Narrow FM would need a different method
that looks at the shape of the click, not its size; that has not been designed.

AM and SSB have no discriminator, so no such clicks; their impulse noise would need a noise
blanker, which was offered and not asked for.

## Recording decisions (2026-12-06)

Asked for by the user: a new panel in the side panel for recording the audio into a file, with
sample rate choices, a stereo switch, a "skip silence" switch (pause while nothing gets through the
squelch), and FLAC as well as WAV if there is a way to do it.

FLAC is possible: `flac-codec` 1.3.3 writes it as a stream, in pure Rust (MIT or Apache-2.0, minimum
Rust 1.88, no `unsafe`, four small dependencies). `flacenc` (Apache-2.0, pure Rust) and `libflac-rs`
were the alternatives; `flac-codec` was chosen for its streaming writer. WAV is written by `hound`
(Apache-2.0; not updated since 2023, but the format is fixed). File names use `jiff` for the local time (MIT or Unlicense). `chrono` was tried first, and
`cargo deny` flagged it as unmaintained (RUSTSEC-2026-0543).

| | Question | Answer |
|---|---|---|
| DS | Where are recordings saved and how named? | A folder box (starting as a `Recordings` folder in the config directory) and automatic names: local date, time and frequency, like `2026-12-06_14-03-22_102.300MHz.flac`. |
| DT | Which audio goes into the file? | After the tone control and the audio cuts, ignoring the volume slider and mute. |
| DU | How does "skip silence" behave? | One file, paused while the squelch is shut and carrying on in the same file, so the gaps are cut out. With the squelch off it never pauses. A short lead-in is kept. |
| DV | Which rates and bit depth? | 8, 16, 22.05, 44.1 and 48 kHz; 16 bits; FLAC or WAV. |

### Recording as built, part 1: the recorder (2026-12-06)

`engine/src/recorder/`: the tap the demodulation worker feeds, and the thread that writes. Connected
to the worker and the window in part 2 below.

- The worker copies each block of audio, before the volume (which is applied in the sound card's
  callback), into its own ring. The recorder thread reads it, mixes down if stereo is off
  ((left + right) / 2), resamples with our polyphase resampler (nothing above 0.9 of the lower
  rate's half is kept; tested that a 6 kHz tone recorded at 8 kHz disappears, not folds to 2 kHz),
  converts to 16 bits and writes. No file work happens on the demodulation thread. If the recorder
  falls behind, the audio that does not fit is dropped and counted; playback is untouched.
- Skip silence: while the squelch is shut the audio is not recorded, except the last 100 ms
  before it opened (the lead-in) and, after it shuts, the zero tail's delay plus 300 ms. The squelch
  is read once for each block.
- WAV headers are made valid every 5 s of audio, so a crash leaves a playable file. A WAV file is
  stopped at 4,000,000,000 bytes (about 6 hours of 48 kHz stereo) with a message to use FLAC.
- Files are never overwritten (`create_new`; a number is added if the name exists). A missing
  folder is made. A write error (full disk) ends the recording, closes the file and is reported.
- Too-loud audio is cut at 16 bits and counted. One is 32,768: the same scale as playback.
- FLAC uses the encoder's fast channel correlation. In a release build on the development machine,
  60 s of stereo 48 kHz took 0.34 s to encode (about 0.6 % of one core); WAV with resampling 0.16 s.
  Not measured on the Pi or the 2010 laptop.

### Recording as built, part 2: the sidebar panel (2026-12-06)

A "Recording" section in the side panel, between Audio and Display: Folder box (Enter to accept),
Format (FLAC or WAV), Sample rate (8, 16, 22.05, 44.1, 48 kHz), Stereo and Skip silence boxes, a
Record / Stop button and a line of status. Commands `SetRecording`, `SetRecordingFolder`,
`StartRecording`, `StopRecording`; the controller sends `Event::Recording` each watch tick (the last
one has `ended` set), and `StateSnapshot.recording` carries the settings, folder and whether it is
active. The settings are saved in `[recording]` of `config.toml` (`format`, `sample_rate`, `stereo`,
`skip_silence`, `folder`).

Choices made without asking:

- The default folder is `recordings` inside the config directory (not "Recordings"). A relative
  folder typed in the panel is made absolute (from the directory the program was started in) before
  it is used and saved, so the next start uses the same place; a relative folder written by hand in
  the config file is relative to the config directory. The folder is made if missing, when
  recording starts.
- One file for each Record press. The Record button works only while the receiver is running.
  Stopping the receiver, or changing the sample rate or the capture delay (which restart it), ends
  the recording and closes the file; a mode or channel change does not.
- Format, rate, folder and Stereo are disabled while recording; Skip silence can be changed live.
- Lead-in 100 ms, tail = zero-tail delay + 300 ms, WAV checkpoint every 5 s, WAV limit 4 GB, FLAC
  fast channel correlation, 16-bit scale 32,768, file times from `jiff` (`chrono` is rejected by
  the advisory RUSTSEC-2026-0543).
- A recorder error (full disk, folder not usable) stops the recording, closes the file and says so
  in the status line and as an error message.
- `template`, `min_duration` and `seq_width` in the config's `[recording]` are not used.

Tested with made-up audio only: not yet by ear on a real radio, and CPU use on the Pi or the 2010
laptop is not measured.

### The click at the start of a transmission (2026-12-06)

The user's recording of narrow FM at 469.65 MHz (zero tail on, squelch -26 dB) had a loud click at
the start of every transmission. Looked at in the file: silence (exact zeros), then a burst peaking
at 3 to 6 ms after the audio begins, reaching or near full scale (about ten times the speech that
follows), dying away to the normal level in about 25 ms. It was in the audio the receiver made, not
made by the recorder: the demodulator and the filters after it respond to the carrier appearing,
and both squelches passed it (the zero tail's fade was 2 ms, the ordinary squelch's 5 ms).

Fix, for both squelches: the first 20 ms of a transmission are silent, and the audio then fades
in over 8 ms (zero tail) or 5 ms (ordinary squelch). The ordinary squelch does it only when it
opens from fully shut, so a dip inside a transmission does not cut speech. The cost is the first
20 ms or so of the first syllable. The 20 ms was read from one recording at 8 kHz: it has not been
heard on the receiver, and may need to be shorter or longer. The same click is in what is heard
live, not only what is recorded.

### FLAC compression slider (2026-12-06)

Asked for by the user: a slider in the Recording section for the FLAC compression level, shown
only while the format is FLAC. Built without questions; the choices:

- Levels 0 to 8, as the `flac` program's `-0` to `-8` (0 quickest and largest, 8 slowest and
  smallest). Default 5, which is what the recorder used before (the encoder's own defaults with
  the quick channel search), so existing recordings do not change. Saved as `flac_level` in
  `[recording]`.
- Each level sets the block size, mid/side coding, residual partition order and LPC order as in
  the `flac` table (`engine/src/recorder/sink.rs`, `flac_options`). The encoder library has no
  levels of its own. Only level 8 does the exhaustive channel search, which costs a lot and
  gains little on speech.
- The sound is identical at every level (tested: all nine levels decode to the same samples). On
  3 s of noisy 8 kHz tone the files were 41.9 kB at 0 to 2, 37.4 kB at 3, 37.1 kB at 4 to 6 and
  37.0 kB at 7 and 8; real speech will differ. CPU use per level has not been measured, nor on the
  Pi or the 2010 laptop.
- Disabled while recording, like the other format settings.

## Scanner decisions (2026-12-06)

Asked for by the user: a scanner that controls the receiver's VFO, with its options in a new window
(too many for the side panel) and two modes: a frequency range (watch the spectrum between two
frequencies, follow the step size, go to a frequency strong enough to open the squelch) and a
channel list. It was planned from a look at SDR++, SDR#, SDRangel, gqrx tools, hardware scanners and
`rtl_power`, and at the code.

| | Question | Answer |
|---|---|---|
| DW | How is a signal found? | In two stages. The user sets a threshold on the spectrum (like SDR++) and peaks above it are candidates. The VFO then moves to a candidate; if the squelch does not open, the scanner moves on. |
| DX | A range wider than the radio's view? | The scanner hops the centre frequency by itself. |
| DY | Holding and resuming? | Hold while the squelch is open; after it closes wait a delay the user sets, then go on. |
| DZ | Where does the channel list live? | In the scanner window, in a file of its own. CSV import and export are in the first version; lockout, direction, a Hold button and per-channel mode are not. |
| EA | Where does the step come from? | The main window's step when the scan starts. |
| EB | Tuning by hand while scanning? | It stops the scan, and the VFO stays where it is. |
| EC | Recording while scanning? | Unchanged: one file. |
| ED | Ignored zones near the centre spike and band edges? | None. A false trigger is dropped when the squelch does not open. |
| EE | How long does it go on? | Until stopped. |
| EF | Very many steps? | No cap; the scanner window shows the number of steps in a pass. |
| EG | The main window while scanning? | A "Scanning" note, and the tuning boxes locked. |
| EH | The VFO between hits? | It does nothing, so it is never tuned to an empty frequency. It moves only briefly to confirm a candidate (the squelch cannot be asked any other way), and stays on a hit. Stopping leaves it on the last frequency. |
| EI | Defaults? | Reasonable values the user can change: threshold -60 dB (a guess, to be checked on a real noise floor), 10 ms settle, 2 s resume delay, no maximum hold. |

Known limit, accepted for the first version: the spectrum transforms only about a quarter of the
samples (at most 8 FFTs a frame), so a short burst can fall between frames and be missed.

### Scanner as built (2026-12-06)

The plan was written first and then deleted, its decisions being the table above. Built in three parts: the engine, the window, and
saving. Choices made without asking:

- **Where the logic is.** The decisions are a plain state machine in `engine/src/scanner/` that is
  given the time, the newest spectrum frame and the receiver's level and returns actions, so it is
  tested without a radio. `engine/src/controller/scanner.rs` carries the actions out, on a 25 ms
  tick of its own (the usual watch is 100 ms). Commands `StartScan(ScanSetup)` and `StopScan`; the
  scanner reports `Event::Scan` only when its phase changes (looking, holding a frequency,
  waiting out the resume delay, stopped, and why).
- **Frames.** The spectrum queue keeps a second copy of each frame for the scanner, so neither it
  nor the window takes frames from the other. The scanner needs the spectrum on and the squelch
  on, and the capture delay off (the delay would make the level it reads old); it says so in
  words if one is missing.
- **Silence.** Between hits the sound is silenced (as if muted, and the user's own mute is kept),
  and unsilenced while a signal is held. The recorder is untouched.
- **Looking.** A frame counts only if made at the radio's present centre, after the settle time,
  and the first one after a hop is dropped. A target is a peak if the strongest bin within half a
  step (half the channel width in channel mode) of it reaches the threshold. A candidate that does
  not open the squelch is left alone for 3 s (otherwise a constant carrier would be rechecked at
  every frame). The VFO is moved to a candidate, and the level is read after the settle time plus
  40 ms (one block of the demodulator) and compared with the squelch's threshold.
- **Hops.** The next centre is put half the usable reach above the first target out of view, which
  is also where the VFO is parked, so the offset is always valid. Channels are scanned in
  ascending order, duplicates dropped.
- **What ends a scan:** any command that moves the VFO or the centre, changes the sample rate,
  tuner filter, capture delay, mode or width, switches the squelch off, or stops the receiver.
  Stopping on request leaves the VFO where it is (answer EH).
- **The window.** `ScannerWindow` in `app.slint`, opened from a "Scanner…" button above the
  Recording section. Its state is in `ui/src/view_model/scanner.rs`. While a scan runs the main
  window's station and centre boxes, steps and click-to-tune do nothing, and its status line says
  "Scanning". The step is the main window's at the moment Start is pressed. The number of steps in
  a pass is shown (answer EF).
- **Channel list.** Add by typing MHz; click an entry to tick or untick it; ✕ removes. Import and
  export by typing a file path (no file dialog). CSV columns `Freq (Hz),Enable,Notes`, as in
  SDRangel; a first line that is not a number is a header, and a file of only frequencies works.
- **Saving.** `[scanner]` in `config.toml` holds the boxes as typed; the list is
  `scanner_channels.csv` in the config directory, written by the same settings thread.
- **Not tried.** None of this has been tried with a radio. The default threshold of -60 dB on the
  spectrum's scale is a guess. The window's layout has not been looked at: the window test
  platform cannot open a second window. A frame rate of 10 or less makes scanning slow, as the
  scanner sees at most one frame per frame period. The spectrum looks at only about a quarter of
  the samples (EI).

### Excluded frequencies (2026-12-11)

Asked for by the user, and kept simple on purpose: a list of frequencies the scan never stops on,
which the user can add to, change and remove from, saved like the other scanner settings. This
replaces the "lockout" left out in answer DZ.

- **Where it is checked.** `ScanSetup` carries the list. The scanner skips a target when it picks a
  candidate (`candidate()` in `engine/src/scanner/mod.rs`, beside the 3 s rejection), so an
  excluded frequency is never tuned to or held. Hops and the targets' numbering are untouched.
- **What matches.** A target matches an excluded frequency if it is the same or nearer than half
  the width searched around it (half a step in range mode, half the channel width in channel
  mode). Strictly nearer, so one exactly halfway between two steps takes neither.
- **The window.** A section of its own under the range or channel list, shown in both modes. Type
  MHz and press Add or Enter. Click an entry to put it in the box, then press Change. × removes. (The window's font has no ✕, so the button shows blank; the
  channel list's ✕ buttons may be blank too.)
  The list is kept in order without repeats.
- **Saving.** `excluded_hz` in `[scanner]`, a list of whole hertz. A zero in it is dropped.
- **Not done.** No import or export, notes or ranges. The "steps in a pass" count still includes
  excluded steps. A strong excluded signal wide enough to reach the next step's search can still
  make that step a candidate. It is then held only if the squelch opens there.

### Saved channel lists (2026-12-15)

Asked for by the user: save the scanner's channel list under a name and load it again from a
dropdown, and ship some lists with the program.

- **Where.** One CSV file a list, in `channel_lists/` in the config directory, in the same format as
  Import and Export. The code is `settings/src/channel_lists.rs`; the window gets it as
  `ui::ChannelLists` (closures, like `Verbose`) so `ui` still never touches the config directory.
- **Built in.** Compiled in from `settings/channel_lists/*.csv`, listed first as "(built in)", and
  cannot be replaced or deleted. A user file with the same name is ignored. The first is
  "Australian UHF CB".
- **Names.** Checked like preset names (`PresetName`), so a name cannot leave the folder.
- **The window.** In channel mode: a dropdown with Load and Delete, and a name box with Save. Load
  replaces the list; it is not undone, but the list above is kept for next time as before.
- **Australian UHF CB.** All 80 channels, 476.425 to 477.4125 MHz: channels 1 to 40 on 25 kHz steps from
  476.425, 41 to 80 offset by 12.5 kHz. Channels 61 to 63 are reserved by the licence (no
  transmitting) but are kept, as the scanner only receives. Repeater pairs, the emergency channels (5 and 35), the calling channel (11) and
  channels 22 and 23 (telemetry and telecommand only) are noted. The frequencies were read from
  Wikipedia and a retailer's table, which agree; the ACMA class licence itself was not read, so
  check it before treating the list as authoritative. A 2025 instrument is said to restrict
  channel 5 (476.525 MHz); that was not checked either.

### Radio front-end settings (2026-12-07)

The radio's frequency correction (ppm), direct sampling (off, I or Q branch), offset tuning and
bias tee are in the Radio section of the panel. They are one `Hardware` value in `messages`, saved
in `[session]` as `ppm`, `direct_sampling`, `offset_tuning` and `bias_tee`, and written to the
radio at every Start, before the centre is tuned (the library applies the first three when it
tunes). Changing one while receiving tunes the same centre again.

- A radio that has none of them (a recording, the synthetic source) ignores the setting. **Offset
  tuning is the exception:** a radio that cannot (the R820T and R828D, which is most dongles)
  refuses it, the user is told, and the box goes back off.
- Tried on an RTL-SDR Blog V4 (R828D) with `engine/tests/rtlsdr_hardware.rs`
  (`cargo test -p engine --features rtlsdr --test rtlsdr_hardware -- --ignored --test-threads=1`).
  A correction of +60 ppm at 98 MHz moved the received spectrum 164 bins of 36.6 Hz, where 161
  were expected. Direct sampling and the bias tee were accepted, and samples kept coming; the
  bias tee's power could not be measured without a load. Offset tuning was refused, as said.
- **Not checked:** what direct sampling shows on a dongle without the Blog V4's own upconverter,
  and the display's frequency scale while it is on.

### Dragging the split between spectrum and waterfall (2026-12-07)

The strip with the frequency axis, between the spectrum and the waterfall, is a handle: the
pointer becomes a vertical resize arrow over it and a drag moves the split. The spectrum takes
15% to 85% of the height, and the share is saved as `[ui] plot_percent` (default 33, which is the
old fixed third) when the button is let go. The panel's edge is dragged the same way. A click on
the strip does not tune.

### FFT size setting (2026-12-09)

Asked for by the user: the number of bins in the spectrum and waterfall can be changed in the
window, for a finer picture. Choices made without asking:

- **Where.** An "FFT size" list in the Display section, above Frames/s. It offers 256, 512, 1024,
  2048, 4096, 8192, 16384 and 32768 bins. The config and the engine accept any power of two from
  64 to 65536 (`messages::FftSize`); a size outside the list is shown in it too, in its place.
- **How.** `Command::SetFftSize`, with the size in the state snapshot like the frame rate. A
  running spectrum worker builds a new analyser (a new FFT plan, window and buffers) between
  blocks; the frame being gathered is lost. A size the analyser refuses is logged and the old one
  kept. The next Start uses the size chosen. The audio is not touched.
- **Saved** as `spectrum.fft_size` in `config.toml` when changed, and checked on load with the
  same limits.
- **Effects, not measured:** at most 8 FFTs are made for each frame, so the work grows with the
  size, about in proportion. Each doubling lowers the noise in a bin by about 3 dB, so the
  automatic scale moves, and the scanner's level (on the spectrum's scale) may need adjusting for
  noise but not for narrow signals. At a low sample rate with a large size, one frame needs more
  samples than a frame period holds, and the frame rate falls below the setting. Old waterfall
  rows keep their old resolution and scroll away, as when the centre moves (answer BQ).
- **Not checked:** the processor use of 16384 and 32768 bins on the Pi 4 and the 2010 laptop.

## Terminal interface removed (2026-12-10)

The window does everything the stand-ins did, so `--listen`, its terminal spectrum
(`--spectrum`) and `--seconds` are gone, with `src/listen.rs` and `src/spectrum_view.rs`. Earlier
sections that mention them describe the program as it was.

| Choice | Value | Why |
|---|---|---|
| Command line | `--start`, `--scan`, `--record` and `--synthetic`, and the old listening options (`--mode`, `--width`, `--de-emphasis`, `--squelch`, `--volume`, `--gain`, `--dc-block`) now set up the window (`src/options.rs`). | The program can still be started ready to work. |
| When scan and record are sent | By the window, once, when the receiver first reports running (`ui/src/startup.rs`, `ViewModel::take_after_start`). A start that fails drops them. | They need a running receiver, and starting by hand later should not record unasked. |
| The scan | What the scanner window was left with; its window is opened. The step is the mode's usual one, as it is not saved. | |
| Ctrl-C and `SIGTERM` (Unix) | Close the window as by hand; a second Ctrl-C ends the program at once. | `--listen` stopped cleanly, and a recording must be finished. |
| `--probe-radio`, `--measure` | Kept. | Radio setup and step 8 use them. |

## Noise blanker (2026-12-20)

An impulse blanker for ignition, power-line and switching-supply clicks, which the spectral
reducer cannot catch. Code in `engine/src/dsp/blanker.rs`. The shape follows WDSP's `nob.c` and
CuteSDR's `CNoiseProc`, which were read through summaries only and written afresh, not copied.

| Choice | Value | Why |
|---|---|---|
| Place in the chain | On the radio's samples at the capture rate, first in `Demodulator::process`, before the mixer and every filter | A filter spreads a click into a thud; at the 48 kHz channel rate one sample is 21 µs, as long as a whole click. Mixing leaves power alone, so it need not come first. |
| Not a `Denoiser` | A separate block on complex samples | `Denoiser` works in place on demodulated audio. |
| Detection | A sample whose power is over a set multiple of a 5 ms running average, the average fed no more than that multiple, and nothing judged for the first 5 ms | A spike hardly moves the average, a station keying up lifts it within about a millisecond (tested), and start-up does not blank everything. Bad samples are zeroed first. |
| Action | The gain falls in a straight line over 10 µs, is nothing from 5 µs before the spike to 20 µs after the last one, and rises again; the samples are held back by the 15 µs that takes | Zero gain with no ramp is a click of its own, and in FM a gap of nothing makes the discriminator click. Where nothing triggers the output is the input, exactly, 15 µs late; no squelch delay is needed. |
| Control | A tick box and a slider, "Over N × usual" in amplitude, 2 to 20, 5 to begin with; off to begin with; one setting for every mode, wide FM included (`[session] nb`) | Ignition does not depend on the mode, and wide FM's own click suppressor works on its audio. Switching it on allocates a few dozen samples between blocks; the number changes with no gap. |
| Cost | 10 s of 2.048 MS/s took 147 ms in a release build on the i9-14900HX (about 1.5% of one core), measured with a temporary test that was not kept. Pi 4 and the 2010 Core i: not measured | |
| Test | Narrow FM with 4 µs spikes every 2.5 ms at 30 times the carrier: the audio's error against the clean run fell from 0.204 to 0.0015 | |
| Not shown | The waterfall and spectrum do not show the blanking: the spectrum worker has its own ring | |

Not built: an audio-stage blanker, linear-prediction fill, a threshold that follows the noise.
The default of 5 is from CuteSDR's 4 and has not been tuned on real ignition noise.

## Noise reduction (2026-12-13)

The "Standard" level of [NOISE_REDUCTION_RESEARCH.md](NOISE_REDUCTION_RESEARCH.md), asked for by
the user: our own spectral reducer (`engine/src/dsp/noise_reduction.rs`), for NFM, AM and SSB.

| Choice | Value | Why |
|---|---|---|
| Method | SPP-MMSE noise estimate, decision-directed signal-to-noise ratio, log-spectral amplitude gain, and WDSP's averaging of the gains against musical noise | The parts of WDSP's "NR2", written from the published formulas. The averaging is from `emnr.c` (GPL-2.0-or-later) and is credited in the file. |
| Frames | The next power of two above 20 ms (21 ms at 48 kHz), four overlapping, at the channel's working rate | Needs no resampling and does not depend on the sound device's rate. |
| Place in the chain | FM and AM: straight after detection, before the resampler, de-emphasis, cuts and tone. SSB: before its gain. (The research proposed `post.rs`.) | One place for every mode, and the gates behind it need no change but the delay below. |
| A sudden fall in noise | When a frame holds under a quarter of the power the noise is thought to have, the estimate is scaled down with it at once | FM and AM roar when there is no carrier. Without this, quiet speech after a silence came out 4.6 to 8 dB down. |
| Control | A tick box and a "Up to N dB" slider, 6 to 24, 12 to begin with; hidden in wide FM; off to begin with; each mode keeps its own (`[session] nr_fm_n`, `nr_am`, `nr_usb`, `nr_lsb`) | The limit on attenuation is the control over how natural it sounds. |
| Switching | On or off builds a new chain (a short gap); the amount changes without one | As the other settings that allocate. |
| SSB | The reducer runs before the automatic gain, and each sample's gain waits for it | Behind the gain, the noise floor rises and falls and cannot be estimated. The gain is still set from the signal as received. |
| Squelch | The channel samples the gates judge are delayed to match the audio. The level shown, and the open or closed state the scanner reads, are not | Otherwise the end of every transmission is clipped; and a scanner reads the level 10 ms after moving. |
| Recordings | Take the audio as heard, noise-reduced | They are taken after the chain. |
| Method | A "Method" list under the tick box, per mode like the rest (`[session] nr_*` gain `method`, "spectral" or "neural"; a file without it is spectral). Changing it builds a new chain, as switching on does. A method that cannot be built is refused, with the reason in the banner, and the old one stays, whether the receiver is running or not; a saved one that cannot be built at start-up falls back to spectral. The neural method (DPDFNet through `tract`, `docs/NEURAL_NR_PLAN.md`) needs `<config dir>/models/dpdfnet2.onnx`, runs at 16 kHz behind the channel's audio and adds about 60 ms | The dropdown and its error path were built first, so that a new method is only a new `Denoiser`. |
| Interface | The chain holds a `Box<dyn Denoiser>` (`engine/src/dsp/denoiser.rs`), not the spectral reducer; `demod/reduction.rs` is the one place that names a method. `denoiser/tests.rs` has a contract test (length, block-size independence, latency, bad samples) that a new method adds one line to | So another method (a blanker, a neural model) is a new module and one construction site. Choosing a method in the settings, protocol and window is not built: with one method there is nothing to choose. |

Measured with speech from ALSA's speaker-test recordings and added white noise, at 48 kHz, with a
temporary test that was not kept. Segmental SNR over the speech, before and after:

| Input SNR | Full band, 12 dB | Full band, 24 dB | 300–2700 Hz, 12 dB | 300–2700 Hz, 24 dB |
|---|---|---|---|---|
| 0 dB | −3.5 → 3.1 | → 5.5 | −4.9 → −0.3 | → 1.8 |
| 10 dB | 5.0 → 12.9 | → 14.6 | 2.7 → 6.8 | → 7.2 |
| 20 dB | 14.9 → 21.1 | → 21.9 | 12.5 → 13.9 | → 13.7 |

Speech with no noise added came out with its error 30 to 31 dB down. Sixty seconds of audio took
99 ms on an i9-14900HX, under 0.2% of one core. These are the reducer alone, not a receive chain.
In tests of the whole chain with made-up signals, the gaps between keyed tones went down about
18 dB in narrow FM and more than 9 dB in SSB.

**Not checked:** how it sounds on real stations; FM noise (only white noise was used for the
figures); processor use on the Pi 4 and the 2010 laptop (`--measure`). The research suggested
freezing the estimate while the squelch is closed; following sudden falls does that job, with the
squelch on or off.
