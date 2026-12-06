# Scanner plan

Planned 2026-12-06. Built the same day; see "Scanner as built" in
[DSP_ARCH_DECISIONS.md](DSP_ARCH_DECISIONS.md), which also records where the build differs. The decisions below are the user's answers (labelled
**Decided**); everything else is **Proposed** and needs approval. Related:
[MVP_PLAN.md](MVP_PLAN.md), [STEP7_PLAN.md](STEP7_PLAN.md) (how controls are added),
[DSP_ARCH_DECISIONS.md](DSP_ARCH_DECISIONS.md) (record the answers there, letters DW onwards).

## What it is

A scanner that drives the receiver's single VFO. Its options are in a **new window**, not the
side panel. Two modes for the first version:

- **Range mode:** watch the spectrum between two user frequencies, move the VFO to a frequency
  that is strong enough, and keep it there if the squelch opens.
- **Channel mode:** the user keeps a list of frequencies ("channels"); only those are watched.

## Decided

1. **Detection is two stages.** The spectrum has its own threshold set by the user (like SDR++:
   a peak above the level is a candidate). The VFO then moves to the candidate. If the signal
   there does not open the squelch, the scanner moves on.
2. **Ranges wider than the radio's view:** the scanner hops the centre frequency automatically.
3. **Hold and resume:** hold while the squelch is open; after it closes, wait a user-set delay,
   then continue.
4. **Channel list:** the scanner window has its own list, saved in its own file.
5. **Step size:** range mode follows the main window's step as chosen when the scan starts.
6. **Manual tuning stops the scan.** Stopping leaves the VFO on the last frequency.
7. **Recording:** unchanged. A running recording keeps going as one file.
8. **Ignored zones: none.** The scanner does not skip bins near the centre spike or the band
   edges. (A spike that triggers falsely is simply not confirmed by the squelch.)
9. **The scan loops until stopped.**
10. **Step count:** no cap. The scanner window shows how many steps one pass has, so the user
    is informed.
11. **Main window while scanning:** shows a "Scanning" note and locks its tuning boxes.
12. **The VFO idles between hits.** While the scanner is not locked onto a frequency the active
    VFO does nothing, so it is never tuned to an empty frequency (no noise, no audio). It
    becomes active only when the scanner moves it to a frequency that is active. When the user
    stops the scan, the VFO and receiver work as normal again.
13. **Defaults:** values that seem reasonable; the user changes them. Proposal below.
14. **Extras in the first version:** CSV import and export of the channel list. Not included
   now: lockout, scan direction, Hold button, per-channel name and mode (a name column is
   cheap and is proposed below).

## Evidence from other programs and the code

- SDR++ (range only) uses a peak-in-window test against a level, 250 ms tuning time and
  1000 ms linger. It cannot hop the centre. SDR# and SDRangel hop; SDRangel groups channels so
  one centre covers many and keeps channels off the DC spike. Hardware scanners resume after a
  delay of 0 to 30 s and can force a resume.
- A known trap: a scan threshold lower than the squelch stops on a frequency with no audio.
  Ours avoids it, because the squelch confirms.
- After a retune, `rtl_power` waits about 5 ms and discards 2048 samples. Make both settings.
- The squelch gate measures the channel level every block and the controller can read it
  (`Session::status()`), but it is stale until a block has been processed after a retune.
  Compare `level_db` with the threshold, not `squelch_open` (the zero-tail gate delays that).
- The spectrum frames go to the window only. The controller cannot see them, and a second
  reader would steal frames. Bins and squelch use different dB scales.
- The step size exists only in the window (`ViewModel.chosen_step`).
- There is no second window in `ui/` yet, and the window test allows one platform per process.

## Proposed design

### Messages

- `ScanSetup` (domain type): mode (`Range { from, to }` or `Channels(Vec<Frequency>)`), step,
  spectrum threshold (dB), settle time, measure time, resume delay, optional maximum hold.
- `Command::StartScan(ScanSetup)` and `Command::StopScan`, each answered with a `State`.
- `Event::Scan(ScanReport)`: `Stopped`, `Looking { frequency }`, `Holding { frequency }`,
  `Waiting { frequency, seconds_left }`. Sent only when it changes, not every hop, so the main
  window does not rewrite its frequency box ten times a second.
- Manual `SetVfoFrequency`, `StepVfoFrequency`, centre commands, `Stop` and sample-rate
  changes end the scan (Decided 6).

### Engine

- A scanner state machine in `engine/src/controller/scanner.rs`, shaped like
  `controller/recording.rs`, as an `Option<Scanner>` on `Controller` with its own deadline in
  the `run` loop (about 25 ms), so the 100 ms watch tick is not the scan speed.
- The state machine is plain Rust with a clock passed in, so tests need no hardware or sleeping.
- **Candidates from the spectrum.** The controller needs the frames. Proposal: the spectrum
  worker hands each frame to the controller as well as the window (a second small queue), not
  by reading the window's queue.
- Range mode: find bins above the threshold between the range ends and snap each to the step.
  Take the next one after the last stop in scan order. Hop the centre when the next stretch of
  the range is outside the view. No bins are ignored (Decided 8).
- Channel mode: channels inside the current view are checked from the same frame without a
  retune; channels outside need a centre hop, grouped so one hop covers as many as possible.
- Idle (Decided 12): while looking, the demodulator output stays muted and the VFO is not
  retuned to any empty frequency. The search is done on the spectrum alone, including the
  centre hops. Tuning the VFO is done only to confirm a candidate, for one settle time and one
  block (silent, because the squelch is shut until it opens). **To check with the user:** this
  brief confirm tune is the one exception to "the VFO does nothing"; the spectrum alone cannot
  say whether the squelch would open.
- Confirm: move the VFO (`tune_station`, no retune when it is inside the view), wait the
  settle time plus one block, then read `level_db`. At or above the squelch threshold: hold.
  Otherwise mark the candidate as not confirmed for this pass and move on.
- If the squelch is off, the scan has nothing to confirm with. Proposal: the window warns
  and Start is refused until a squelch is on.
- Hold: stay while open. When it closes, wait the resume delay, then continue.

### Window

- A second `ScannerWindow` in `app.slint`, opened by a button in the side panel and closed by
  its own button. Mode choice; range from/to boxes; threshold, settle and resume delay; the
  channel list (add, remove, enable) with Import CSV and Export CSV; Start/Stop; a status line.
- State and logic in plain Rust (`ui/src/view_model/scanner.rs`), tested without a window.
  (As built, the one window test could not open a second window: its platform gives every window
  the same adapter. The scanner window is tried by hand only.)
- Settings saved through `Saved` and `saver.rs` into a `[scanner]` table. The channel list is
  a file of its own in the config folder (as built: `scanner_channels.csv`, the same CSV as
  the export). CSV columns: `Freq (Hz), Enable, Notes`, like SDRangel's.

## Order of work

1. `messages` types and commands. Decision record.
2. Scanner state machine and its tests (fake clock, synthetic frames).
3. Spectrum frames to the controller.
4. Controller wiring, events, and `engine/tests/controller.rs` tests.
5. Second window, range mode first, then channel mode and the list.
6. Settings, list file and CSV.
7. Try it with the radio, then tune the defaults.

Stop after each part for the user to try it, as in the working agreement.

## Defaults (proposed)

Settle time 10 ms plus one block; resume delay 2 s; no maximum hold; spectrum threshold
-60 dB on the spectrum's scale (to be checked against a real noise floor, then adjusted).

## Known limitation (documented on purpose)

The spectrum transforms only about a quarter of the samples (at most 8 FFTs a frame), so a
short burst can fall between frames and be missed by the scanner. The user accepted this for
the first version. Raising it waits for step 8 measurements, as for the display
([STEP7_PLAN.md](STEP7_PLAN.md) 7d). Slow scanning is also a risk when the frame rate is low:
the scanner can only see a new candidate once per frame.

## Settled in the last round

- The brief confirm tune is intended: the VFO moves to a candidate only to check the squelch.
- **Stopping the scan leaves the VFO on the last frequency**, so the user can stop to listen
  without the scanner moving away. If the scan stops while no signal is held, the VFO stays
  wherever the last confirm left it.

## Still to ask

Nothing open. Next: record the answers in [DSP_ARCH_DECISIONS.md](DSP_ARCH_DECISIONS.md)
(DW onwards) and start step 1 of "Order of work" when the user asks.
