# Scanner: potential improvements

Written 2026-12-08. Ideas only: **nothing here is built, decided or measured.** The scanner as it
stands is described under "Scanner decisions" and "Scanner as built" in
[DSP_ARCH_DECISIONS.md](DSP_ARCH_DECISIONS.md). If one of these is taken up, ask the user first and
record the answers there.

## 1. Scan speed should not depend on the display's frames per second

### The problem

The scanner looks for signals in the spectrum frames, so its speed follows the Frames/s setting.

- `SpectrumAnalyzer` (`engine/src/spectrum/mod.rs`) makes one frame per display frame. Each frame
  averages up to 8 FFTs (`MAX_FFTS_PER_FRAME`) of 2048 samples (the default `fft_size`), spread
  evenly through the frame period.
- At 2.048 MS/s that is about 8 ms of real samples. At 10 frames/s the frame is 100 ms long, so
  about 92 ms of it is skipped samples and waiting.
- The scanner acts only when a frame has arrived (`engine/src/scanner/mod.rs`, "let Some(frame) =
  input.frame"). It ignores frames made at another centre or before the settle time, and drops the
  first frame after a hop. Each hop therefore costs the settle time plus one or two frame periods.
- At 10 frames/s that is roughly 100 to 200 ms a hop; at 30 frames/s, roughly 33 to 66 ms. These
  figures are worked out from the code, not timed.
- What does not depend on the frame rate: the scanner's own 25 ms tick, and the confirm step (the
  squelch level is read after the settle time plus 40 ms).

### Proposed: scan bursts

The scanner asks the spectrum worker for a **burst**: after a given number of samples (the settle
time), 8 back-to-back FFTs, sent to the scanner only and not to the display.

- Time for one look: 8 FFTs of 2048 samples is 16 384 samples, which is 8 ms at 2.048 MS/s, 16 ms
  at 1 MS/s and about 65 ms at 0.25 MS/s. It follows the sample rate, not the frame rate.
- A burst could use fewer FFTs (3 or 4) to be quicker still. It would be noisier, but the squelch
  confirms every candidate, so a false candidate costs one confirm.
- The display keeps its own timing, so it draws nothing extra.

### Estimated cost (not measured)

- **FFT work:** the same 8 FFTs per look as one display frame. At 25 to 50 looks a second that is
  200 to 400 FFTs a second, about what the display makes now at 30 frames/s (240 a second). I would
  expect 1 to 2% of one core on a modern desktop, going by tens of microseconds for a 2048-point
  FFT. The 2010 laptop would be several times slower; not measured there.
- **Only while scanning.** Nothing extra runs otherwise.
- **Display:** none.

### The simpler option, and why not

Raise the spectrum's frame rate while a scan runs (for example to 50 frames/s). It is a few lines,
but the window would then colour and draw 50 frames/s. Drawing costs far more than the FFTs
(about 1.3 ms colouring and 1.1 ms drawing a frame at 1111 by 700, release build, from the table
under "Later: drawing performance" in [MVP_PLAN.md](MVP_PLAN.md)). Not recommended on weak hardware.

### What building it involves

- A way for the controller to send the spectrum worker "take a burst after N samples".
- A "look" request from the scanner state machine in place of its passive frame watching, so the
  state machine still takes the time and the result as inputs and is tested without a radio.
- Samples still queued from before a retune must be discarded or counted off. The settle time and
  the existing check that a frame's centre matches already cover most of this.
- Tests for each part, and a record in [DSP_ARCH_DECISIONS.md](DSP_ARCH_DECISIONS.md).
- An estimate of a few hundred lines across `engine/src/spectrum/`, `engine/src/scanner/` and
  `engine/src/controller/scanner.rs`.

### To measure before or after building

- Time per hop at 10, 30 and 60 frames/s today, and with bursts.
- Processor use of the spectrum worker while scanning, on the development PC and the 2010 laptop.
- How many segments a burst needs before false candidates become a problem.

## 2. Related limits already recorded

- The spectrum transforms only about a quarter of the samples (at most 8 FFTs a frame), so a short
  burst of signal can fall between frames and be missed. The user accepted this for the first
  version. A burst of back-to-back FFTs would look at a contiguous stretch, but still only briefly
  per hop.
- The default threshold of -60 dB on the spectrum's scale is a guess.
- None of the scanner has been tried with a radio at length; see "Scanner as built" in
  [DSP_ARCH_DECISIONS.md](DSP_ARCH_DECISIONS.md).
