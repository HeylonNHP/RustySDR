# Support record

What has been measured, on which machine. How each figure is taken is in
[DSP_ARCH_DECISIONS.md](DSP_ARCH_DECISIONS.md), "Measurement procedure" and "Step 8 decisions";
what a record has to say is in
[PRODUCT_SCOPE.md §2](PRODUCT_SCOPE.md#2-operating-system-and-architecture-support-contract).
A machine with no run recorded here is not claimed to work.

## How to record a machine

1. Build it there; see [BUILD.md](BUILD.md#linux).
2. Run `cargo run --release` once and set the same things on every machine. The program does not
   set them for you; it measures whatever was left.

   | Setting | Value |
   |---|---|
   | Sample rate | 2.048 MS/s |
   | Tuner filter | Automatic |
   | Delay | None |
   | Mode | Wide FM |
   | Frames a second | 30 |
   | Waterfall | Shown |
   | Verbose logging | Off |
   | Colour only new rows | Off, then a second run with it on |

   Choose a strong station and check you can hear it. Then close the window.
3. With the radio plugged in, on mains power, and little else running:

```bash
cargo run --release -- --measure 60
```

4. Leave the window in view until it closes. Copy what it prints. Do two runs: one with the window
   not maximized, then maximize it in a normal run, close, and measure again.
5. Add: whether it looked smooth and sounded clean, the screen's size, the USB port used, and the
   radio's model.

The runs recorded so far were made before that checkbox and the delay existed, so they redrew
everything and had no delay.

## Machines

| Machine | Measured | Result |
|---|---|---|
| Development PC (i9-14900HX) | Not yet | A 10-second muted check of the measuring itself, below |
| Raspberry Pi 4, 64-bit OS | Not yet | |
| 2010 first-generation Core i laptop (i7 M 640) | 2026-12-05, not maximized; the maximized run is still to do | Kept up in wide and narrow FM: nothing lost. The user: "It looked smooth and sounded clean." |

## Runs

### Development PC, 2026-12-05: check of the measuring, not a support record

10 seconds, muted, window not maximized, so sound was not judged by ear.

```text
RustySDR 0.1.0 measurement
EndeavourOS, kernel 7.3.5-arch1-1, x86_64
Processor: Intel(R) Core(TM) i9-14900HX, 32 threads
Graphics session: wayland
Renderer: slint software; window 1280x720
Radio: Nooelec NESDR SMArt v5 (00000001), tuner R820T
Sound: ALSA, alsa:default, 48000 Hz
Receiver: 100.000 MHz, 2048000 S/s, filter auto, FmWide, 30 frames/s asked, waterfall shown
Measured for 10.0 s
Processor use: 15.1% of one core, 0.5% of all 32
Pictures: 30.0 a second, slowest second 30.0, longest stretch at 5 or more 10 s
Drawing one: mean 1.4 ms, worst 2.4 ms
Radio samples arriving: 99.9% of the rate
Lost by the demodulator: 0; audio dropped: 0; lost by the spectrum (allowed): 0
Sound gaps: 0 while measuring, 0 since Start
Nothing lost on the way to the sound: yes
```

### 2010 laptop, 2026-12-05: not maximized

Run by the user. It differs from the settings above in one way: the mode was narrow FM, not wide
FM, so it says nothing yet about processor use in wide FM. The graphics chip, screen size and USB
port are not recorded.

```text
RustySDR 0.1.0 measurement
Linux Mint 22.1, kernel 6.8.0-147-generic, x86_64
Processor: Intel(R) Core(TM) i7 CPU       M 640  @ 2.80GHz, 4 threads
Graphics session: x11
Renderer: slint software; window 1280x708
Radio: RTLSDRBlog Blog V4 (00000001), tuner R828D
Sound: ALSA, alsa:default, 48000 Hz
Receiver: 477.400 MHz, 2048000 S/s, filter auto, FmNarrow, 30 frames/s asked, waterfall shown
Measured for 60.0 s
Processor use: 56.6% of one core, 14.1% of all 4
Pictures: 28.7 a second, slowest second 26.8, longest stretch at 5 or more 59 s
Drawing one: mean 8.3 ms, worst 14.3 ms
Radio samples arriving: 100.0% of the rate
Lost by the demodulator: 0; audio dropped: 0; lost by the spectrum (allowed): 0
Sound gaps: 0 while measuring, 0 since Start
Nothing lost on the way to the sound: yes
```

### 2010 laptop, 2026-12-05: not maximized, wide FM

Run by the user, with the settings above as far as the summary shows them. Asked about the
laptop after this run, they said: "It looked smooth and sounded clean." The screen size and USB
port are not recorded.

Graphics, from the user's `glxinfo` on the laptop (the runs above did not use it, being drawn in
software): Mesa Intel HD Graphics (ILK), device `0x46`, Mesa 25.2.8, accelerated; OpenGL 2.1
(compatibility only, GLSL 1.20) and OpenGL ES 2.0 (GLSL ES 1.00).

```text
RustySDR 0.1.0 measurement
Linux Mint 22.1, kernel 6.8.0-147-generic, x86_64
Processor: Intel(R) Core(TM) i7 CPU       M 640  @ 2.80GHz, 4 threads
Graphics session: x11
Renderer: slint software; window 1280x708
Radio: RTLSDRBlog Blog V4 (00000001), tuner R828D
Sound: ALSA, alsa:default, 48000 Hz
Receiver: 94.300 MHz, 2048000 S/s, filter auto, FmWide, 30 frames/s asked, waterfall shown
Measured for 60.1 s
Processor use: 65.9% of one core, 16.5% of all 4
Pictures: 28.8 a second, slowest second 26.8, longest stretch at 5 or more 59 s
Drawing one: mean 8.4 ms, worst 18.2 ms
Radio samples arriving: 100.0% of the rate
Lost by the demodulator: 0; audio dropped: 0; lost by the spectrum (allowed): 0
Sound gaps: 0 while measuring, 0 since Start
Nothing lost on the way to the sound: yes
```
