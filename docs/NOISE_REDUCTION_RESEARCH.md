# Noise reduction: research notes

2026-12-13. For **narrow FM, AM and SSB** (the user's priority; wide FM is covered briefly at the
end). The research itself ran and listened to nothing. **The "Standard" level has since been built**
(2026-12-13): see "Noise reduction" in [DSP_ARCH_DECISIONS.md](DSP_ARCH_DECISIONS.md), which also
says where it differs from what is proposed here. The other levels are not built. Sources: shallow clones of the SDR and
noise-reduction projects named below, a few papers, and web searches.

How sure each line is:

- **Read**: in source code or a paper's own text.
- **Reported**: a search summary, a secondary article or a user's post.
- **Judgement**: reasoning, not found written down.

## Short answer

- **No one method is best.** Neural networks score higher than classical methods on speech
  benchmarks (Read: the RNNoise paper shows RNNoise ahead of a classical MMSE suppressor, and the
  newer networks below are well ahead of RNNoise). Those benchmarks use room, street and office
  noise on full-band speech. I found no controlled comparison on demodulated radio audio.
- **Recommended:** two levels, both off by default.
  1. **Standard:** our own spectral noise reducer (MMSE log-spectral amplitude gain with a tracked
     noise estimate), in the family of WDSP's "NR2". Cheap, no new dependency, usable on all three
     modes.
  2. **Voice (strong):** DeepFilterNet (version 2 or 3, after measuring), for speech only, on
     machines that can carry it.
- **Before building either**, compare them on your own recordings ([Next step](#next-step)). That
  needs no code in RustySDR and can change the choice.
- **Also worth having:** an LMS filter, mainly because the same code gives an automatic notch.

## What other receivers use

| Program | Audio noise reduction | How sure |
|---|---|---|
| Thetis (and WDSP, piHPSDR) | ANR (LMS), EMNR ("NR2", spectral MMSE); Thetis adds RNNoise ("NR3") and libspecbleach ("NR4") | Read |
| KiwiSDR | WDSP LMS, its own LMS, and a spectral method from the UHSDR / Teensy projects | Read |
| SDRangel | A WDSP-based receiver, and a simple FFT bin gate (`sdrbase/dsp/fftnr.cpp`) | Read (names and gate) |
| SDR++ | Upstream `core` has only an IF stage for FM, no audio noise reduction | Read |
| GQRX | A noise blanker; no noise reduction found | Read (file list) |
| SDR# | "NINR", on the IF or the audio. Closed source; the method is not published | Reported |
| RM Noise (add-on) | A neural network trained on SSB and CW, run on a server | Reported |

Users most often praise Thetis's NR2, and report mixed results for NR4 (Reported, from forum posts
and one article; anecdotes, not tests).

## Candidates

### 1. Spectral estimation (the WDSP EMNR design)

Split the audio into short frames, estimate the noise in each frequency bin, and turn down the bins
in proportion to how little they stand above it.

- **Read** (`Thetis/.../wdsp/emnr.c`):
  - three noise estimators: Martin's minimum statistics (the default), an SPP-MMSE tracker, and a
    per-band threshold tracker;
  - four gain rules, including the Ephraim–Malah amplitude and log-spectral amplitude forms. The
    default is a 241×241 lookup table;
  - a smoothing pass over the gains (`aepf`) against "musical noise", the warbling that crude
    spectral subtraction leaves;
  - defaults of 4096-point frames with 4× overlap. At 48 kHz that is an 85 ms frame, far more delay
    than we want.
- **Licence (Read):** GPL-2.0-**or-later** in the files read, so it may be ported into our GPL-3.0
  code with its copyright notices. Check each further file, and the table files, before copying.
- **For us (Judgement):** write it in Rust on `rustfft`, with 20–32 ms frames, the SPP-MMSE noise
  tracker and the log-spectral amplitude rule. Both formulas are published and small, and need no
  large tables.
- **CPU (Judgement):** a few percent of one core at most. Measure with `--measure`.
- **Delay:** about one frame.
- Plain spectral subtraction (Boll, 1979) is the weakest of this family and is not proposed.

KiwiSDR's `rx/Teensy/NR_spectral.cpp` is a smaller relative (512-point frames, after Kim & Ruwisch
and Romanin; from a GPL-3.0 project) and a useful second reference (Read).

libspecbleach is a maintained C library of the same kind with more refinements (LGPL-2.1-or-later,
Read). It would be a C dependency, against [CLAUDE.md §8.2](../CLAUDE.md), so it is a reference
rather than a choice.

### 2. Neural networks

Published scores on VoiceBank+DEMAND (higher is better; PESQ is speech quality, STOI is
intelligibility). Read, from the DeepFilterNet2 and DeepFilterNet3 papers:

| | PESQ | STOI | Parameters | Operations/s |
|---|---|---|---|---|
| Untreated | 1.97 | 0.921 | | |
| RNNoise | 2.33 | 0.922 | 0.06 M | 0.04 G MACs |
| DeepFilterNet2 | 3.08 | 0.943 | 2.31 M | 0.36 G MACs |
| DeepFilterNet3 | 3.17 | 0.944 | 2.14 M | 0.35 G MACs |

The DeepFilterNet3 size and operations are from the DPDFNet paper's table (below).

A second study, on its own set at 0 to 10 dB SNR, gives: untreated 1.32 / 83.2%, RNNoise 2.36 /
88.5%, DeepFilterNet3 2.76 / 90.5%, its own DPDFNet-2 3.14 / 92.6% (PESQ / STOI; Read,
[arXiv 2512.16420](https://arxiv.org/abs/2512.16420); the authors are rating their own model).

**DeepFilterNet3** ([repository](https://github.com/Rikorose/DeepFilterNet))

- MIT or Apache-2.0; Rust, with `tract` to run the model; 48 kHz; model file about 8 MB (Read).
- 40 ms delay: 20 ms frames, 10 ms hop, two frames of look-ahead (Read).
- **It returns silence when it estimates the frame's SNR below −10 dB**, and skips its second stage
  above 20 dB (Read, the 2023 paper). A very weak station could be muted. The thresholds and the
  most it may attenuate can be set; we would need to set them and test.
- Speed (Read): the DeepFilterNet2 paper gives 0.42 of real time for version 2 on a Raspberry
  Pi 4 and 0.04 on an i5-8250U laptop. The 2023 demonstration paper gives 0.19 on the same laptop
  chip for its single-threaded real-time loop. The two setups differ, so this does not show how
  much slower version 3 is.
- **Judgement:** version 3 may not run in real time on the Pi 4 or on the 2010 laptop (no AVX);
  neither is measured, and narrow FM already uses 57% of a core on the laptop
  ([SUPPORT_RECORD.md](SUPPORT_RECORD.md)). The repository also ships the version 2 models (Read),
  so the strong level can use whichever fits.
- Unchecked: whether the library is usable from crates.io (a git dependency would need a
  `deny.toml` change), and whether it passes `cargo deny`.

**RNNoise, as `nnnoiseless`** ([repository](https://github.com/jneem/nnnoiseless))

- Pure Rust port, BSD-3-Clause (Read).
- It carries the **old, small model** (87 KB, 22 bands), not Xiph's current one (Read). Upstream
  RNNoise has since moved to a much larger network (Read: Thetis ships 1.5 MB and 3.5 MB weight
  files); its cost on our machines is unknown.
- Very cheap: about 40 MFLOPS, 1.3% of a Haswell core, 14% of a Raspberry Pi 3 core, for the old
  model (Read, [arXiv 1709.08243](https://arxiv.org/abs/1709.08243)).
- Needs 48 kHz in 480-sample frames, with samples on a 16-bit scale. Thetis puts its own gain
  control in front of RNNoise to get the level right (Read, `rnnr.c`).
- Large PESQ gap to DeepFilterNet, and hardly any STOI gain in the first table.

**Others:** GTCRN is tiny but is published at 16 kHz (Reported). DPDFNet is newer and scores higher,
at about four times DeepFilterNet's operations; licence reported Apache-2.0, not checked, and I
found no Rust runtime for it.

**All speech networks (Judgement):** they treat tones and data as noise, so they must not be on for
CW or for audio fed to a decoder. None of these was trained on radio noise or on 3 kHz-wide speech,
so their scores may not carry over.

### 3. LMS adaptive filter (WDSP "ANR")

Predicts the repeating part of the audio from its own recent past.

- Defaults: 64 taps, delay 16, variable leakage (Read, `anr.c`, `RXA.c`). No delay to the audio, very
  cheap.
- One filter, two uses: the prediction is the noise-reduced signal; the remainder is the audio with
  steady tones removed, an **automatic notch** (Read, KiwiSDR `lms.cpp`), which
  [FEATURE_GAPS.md](FEATURE_GAPS.md) also lists as missing.
- **Judgement:** good on CW and whistles, weaker than spectral estimation on voice.

### 4. Narrow FM below threshold

A weak FM signal breaks into clicks and roar. **Judgement:** audio noise reduction can soften the
hiss above the threshold but cannot rebuild speech lost to clicks. That has to be done before the
discriminator. Both options are experiments, not proven gains.

- **Erase and interpolate:** zero the IF samples whose amplitude is very low (they cause the
  clicks) and fill them in from the band-limited neighbours, then demodulate as usual
  ([Hansen, GNU Radio Conference 2026](https://pubs.gnuradio.org/index.php/grcon/article/download/196/171/477)).
  Read: "several dB" near the wanted signal in one simulated tone; parameters not optimised. This
  is a possible answer to the narrow-FM click problem that the amplitude-threshold suppressor
  could not solve (answer DR in [DSP_ARCH_DECISIONS.md](DSP_ARCH_DECISIONS.md)). The licence of
  the author's code was not checked.
- **SDR++ "IF noise reduction"** (GPL-3.0): for every sample, keep only the strongest bin of a
  short FFT of the IF around it, 15 points in its "Voice" preset, 31 in "Narrow Band" (Read,
  `fm_if.h`). **Judgement:** in effect a very narrow filter that follows the carrier; it will
  distort, and it costs far more than the audio methods.

## Fitting it into RustySDR

Items marked Read are from our own code.

- **Place:** in `demod/post.rs`, after de-emphasis and the audio cuts, before the squelch gate and
  tone.
- **SSB: noise reduction must come before the automatic gain.** Our gain is inside `ssb.rs`, ahead
  of `Post` (Read). Behind it, the noise floor rises and falls with the gain and the estimator
  cannot follow. WDSP runs its noise reduction before its AGC by default (Read, `RXA.c`). So the
  gain stage has to move after the reducer, at least while the reducer is on.
- **Narrow FM:** the noise with no carrier is loud and unlike the noise with one. Freeze or reset
  the estimate while the squelch is closed (Judgement).
- **Squelch and delay:** the gates decide from the channel samples but would act on audio that is
  now late by the reducer's delay. Without correction the end of each transmission is clipped by
  that much. Delay the gate's decision, and add it to the zero-tail gate's timing.
- **Sample rate:** the output is 48 kHz when the sound device offers it, otherwise the device's
  default (Read, `audio/device.rs`). The networks need 48 kHz: resample around them, or disable
  them at other rates. The spectral and LMS methods work at any rate.
- **Threading:** it runs on the demodulation worker. A network that nearly fills a core would delay
  audio, so check its speed at start and measure it.
- **Fidelity controls:** one "strength" setting that limits the most any bin is turned down
  (about 6 to 20 dB). A little remaining noise sounds far more natural than none (Judgement).
- **Recordings** are taken from the same audio, so they would be noise-reduced. That is a choice to
  put to the user when it is built.
- **Real time:** all buffers and plans made at build time, as elsewhere.

## Next step

Record noisy NFM, AM and SSB with the Recording section (48 kHz WAV, noise reduction being absent is
exactly what is wanted), then run the files through the two ready-made tools:

- DeepFilterNet's `deep-filter` program (release downloads in its repository);
- `nnnoiseless`'s command-line tool (`cargo install nnnoiseless`).

For a classical method to compare against, build libspecbleach's example program
(`-DENABLE_EXAMPLES=ON`, needs libsndfile); it is what Thetis calls NR4. Listen, and note where each
harms the voice or mutes a weak station.

The comparison is not quite even. A recording is taken after SSB's automatic gain, the condition a
spectral method handles worst, so record SSB with the gain set to slow (Judgement).

Then, for numbers that can be repeated as tests: add white and FM-shaped noise to clean speech at
−5, 0, 5, 10 and 20 dB SNR, pass it through our demodulators, and measure segmental SNR and STOI (or
PESQ) before and after, including the damage done to already clean speech.

## Build order, if the listening agrees

1. Spectral reducer for NFM, AM and SSB, with the SSB gain moved after it.
2. LMS automatic notch (and LMS noise reduction for CW when CW exists).
3. DeepFilterNet3 as an optional "Voice" level, after measuring it on the 2010 laptop and Pi 4.
4. Narrow-FM erase-and-interpolate, as an experiment with its own test.

## Wide FM

Not a priority. It already has a click suppressor and a treble-first stereo blend. Speech networks
would damage music, and spectral reducers tend to warble on it (Judgement).

## Repositories read

Commits as cloned on 2026-12-13: WDSP (`TAPR/OpenHPSDR-wdsp` e69de50), Thetis (852bf0e), piHPSDR
(7060cab), SDR++ (349e059), SDRangel (aea789ad), KiwiSDR (efb38e2), Teensy-ConvolutionSDR
(59f66a9), GQRX (5f5c9af), RNNoise (70f1d25), nnnoiseless (49fa194), DeepFilterNet (7b14b89),
libspecbleach (7823f32). Not every one was read in depth.
