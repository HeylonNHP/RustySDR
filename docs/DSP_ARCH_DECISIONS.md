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
- Still to decide later: what happens when a VFO is tuned outside the captured bandwidth.

## Suggested, not yet confirmed

These come from the research.

- **Capture:** the device callback only copies into preallocated buffers and never blocks.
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
| D | Spectrum and waterfall? Click-to-tune? | Both displays. Click-to-tune later. The user must be able to tune now by adjusting the center frequency, or where the VFO sits on the spectrum/waterfall. | Show the VFO's position on both displays. Center frequency and VFO frequency are both adjustable. |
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
