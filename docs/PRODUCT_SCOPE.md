# RustySDR Product Scope and Acceptance Criteria

- **Scope snapshot:** 2026-11-30
- **Reconciled with the code:** 2026-12-01
- **Status:** Intended product scope; acceptance thresholds are proposed, not measured results.
- **Scope authority:** This document defines user-facing support claims, the first-run path, and acceptance criteria. MVP feature scope and build order live in [`MVP_PLAN.md`](./MVP_PLAN.md) and [`DSP_ARCH_DECISIONS.md`](./DSP_ARCH_DECISIONS.md); subsystem design remains in [`ARCH_PLAN.md`](./ARCH_PLAN.md), [`GUI_PLAN.md`](./GUI_PLAN.md), and [`AUDIO_PLAN.md`](./AUDIO_PLAN.md); development practices remain in [`CLAUDE.md`](../CLAUDE.md) and [`TOOLING_PLAN.md`](./TOOLING_PLAN.md). Where this document and the MVP documents describe the same feature, the MVP documents are the settled record and win.

> **Implementation status:** RustySDR is in early development. The workspace exists: `messages` holds the checked value types, commands and events; `settings` loads, saves and migrates the config; `engine` holds the `Radio` and `SampleStream` traits with synthetic, file and RTL-SDR signal sources; the binary parses `--config-dir`, loads the config, logs a startup line and can check a live radio with `--probe-radio`. `ui` is empty. The DSP pipeline, demodulation, audio output, spectrum/waterfall and the GUI are therefore intended scope—not implemented features. No OS, hardware, mode or performance target below is currently implemented or tested. See the [README](../README.md), the [architecture plan](./ARCH_PLAN.md), the [MVP build plan](./MVP_PLAN.md) and the [handoff notes](./HANDOFF.md).

Use these terms consistently:

- **Planned** means included in product intent, not necessarily implemented.
- **Implemented** means present in code; it does not by itself establish compatibility or quality.
- **Verified** means tested on a named OS release, architecture, hardware, driver/backend, and configuration, with the result recorded. Only verified configurations may be advertised as tested support.

## 1. Product promise and MVP boundary

RustySDR is intended to be a **desktop, receive-only software-defined radio**. The first product release is focused on one supported RTL-SDR receiver, one active tuned/demodulated channel, a live spectrum and waterfall, and analog receive audio. Its central user outcome is: **connect a supported receiver, tune a signal, see it on the spectrum/waterfall, and hear it.**

The intended application is written in Rust, is planned to use the selected Slint GUI, and is designed for CPU DSP. The device abstraction and DSP/render/audio boundaries are described in the subsystem plans; those designs are not evidence that an end-to-end receiver exists yet.

| Area | MVP product scope | Current product status |
|---|---|---|
| Operating mode | Receive-only. No RF transmission in the MVP. Transmit capability may be reconsidered later, with no date or commitment. | Planned; not implemented or verified. |
| Receiver count | One supported physical receiver and one active demodulated channel. | Planned; not implemented or verified. |
| Visualization | Live spectrum and waterfall from the selected receiver. | Planned; not implemented or verified. |
| Launch analog modes | Wide FM and narrow FM, mono, with user-set de-emphasis (off, 50 µs or 75 µs). AM, SSB, CW and DSB are **not** in the MVP. | Planned; not implemented or verified. |
| Audio | Listen to demodulated audio through the system default output. There is no output-device picker in the MVP. | Designed in [`AUDIO_PLAN.md`](./AUDIO_PLAN.md); not implemented or verified. |
| Hardware focus | RTL-SDR first. A named, tested model/backend combination—not the generic RTL-SDR label—defines a supported receiver. | Signal sources exist in `engine/src/device/` and were exercised on one RTL-SDR during development; no model is certified as supported. |

The MVP mode list is settled in [`DSP_ARCH_DECISIONS.md`](./DSP_ARCH_DECISIONS.md) ("MVP feature decisions"): wide FM and narrow FM, mono, no RDS, de-emphasis configurable. Channel-spacing labels for narrow FM (for example 25 kHz and 12.5 kHz) are a candidate presentation detail; the exact narrow-FM deviation, receive-filter width and channel raster are still open, and are listed in §6. Analog AM/FM/SSB reception does not imply digital signal decoding.

**Not MVP commitments:** transmit; multiple receivers or simultaneous VFO/demod channels; AM, SSB, DSB and CW demodulators; digital-mode decoders; WFM stereo, RDS, or other broadcast extras; squelch; PPM correction; click-to-tune; IQ correction; recording or network streaming; an audio output picker; and macOS, mobile, or web/remote clients. Some subsystem plans mention these as possible extensions or architectural hooks. Those mentions do not make them launch requirements; this document sets the product boundary. No schedule is promised for future features. Squelch and click-to-tune have since been built at the user's request (answers BC and BU in [DSP_ARCH_DECISIONS.md](DSP_ARCH_DECISIONS.md)), and so have AM, SSB and a tone control (answers CY to DD).

## 2. Operating-system and architecture support contract

A product support claim is an **OS-release + architecture + tested-configuration** claim—not a claim that a Rust compiler target exists. A successful `x86_64` build does not prove that the GUI renderer, USB capture, driver, DSP load, or audio path works on a particular computer.[13]

The intended baseline desktop architecture is **x86_64**. The table is the target policy snapshot on 2026-11-30; it is not a record of completed tests. For a release, record the actual OS release/build and the configuration tested. Windows versions are dynamic servicing releases; Ubuntu and Fedora policy is also dynamic, so re-check the upstream lifecycle at release time.

| Platform | Intended baseline target (snapshot 2026-11-30) | Support boundary |
|---|---|---|
| Windows 11 | Microsoft-supported Home/Pro servicing versions, x86_64.[7] | Baseline target. Name the tested Windows release/build in each test record and release note. Radio support on Windows is not yet set up. |
| Windows 10 | Windows 10 22H2, x86_64. | Legacy RustySDR compatibility target, not a promise of ongoing Windows security support. Microsoft ended Windows 10 support on 2025-10-14; eligible consumer ESU provides limited updates only through 2027-10-12.[5][6] |
| Ubuntu LTS | 22.04, 24.04, and 26.04, x86_64, while each is in Canonical standard security maintenance.[1–4] | Ubuntu Pro/ESM-only releases outside that standard window are excluded from the baseline unless separately committed. Re-check the release and security-maintenance status for each product release. |
| Fedora | Current stable and immediately previous stable, x86_64—45 and 44 in this snapshot.[8][9] | N-2 is best effort only while it remains upstream-supported. No Rawhide or Branched guarantee. |
| Arch Linux | Latest fully upgraded stable x86_64 system using official stable repositories.[10][11] | No guarantee for partial upgrades, testing repositories, or AUR packages. |
| EndeavourOS | Current, fully updated stable x86_64 system.[12] | A mandatory, separately named target: test it independently rather than treating an Arch Linux result as proof of EndeavourOS compatibility. Record the image/release and update state. |
| Raspberry Pi 4/5 and other AArch64 | The intended hardware floor is a Raspberry Pi 4 (64-bit OS) and a 2010 first-generation Core i laptop (Arrandale), per [`DSP_ARCH_DECISIONS.md`](./DSP_ARCH_DECISIONS.md). | Not certified. No board + OS image + SDR + driver/backend combination has been tested, so none may be advertised as supported. Add only named combinations after testing on the actual board with a real receiver. Raspberry Pi OS availability or an AArch64 Rust target alone is not RustySDR certification.[13–16] |

For Linux, representative **X11 and Wayland** configurations are in scope. Test and record representative configurations rather than promising every distribution × desktop environment × compositor × graphics-driver combination. The 2010 first-generation Core i laptop is the low-end design/performance floor in the GUI plan, but no OS + GPU + renderer combination is currently certified.

A support record should identify at least: OS name and exact release/build; architecture; X11 or Wayland session (Linux); CPU/GPU and graphics driver/backend; receiver model, tuner/board revision, and USB connection; SDR driver/backend and version; audio output configuration; RustySDR build; test date; and test outcome. Do not mark a configuration supported merely because it compiles or because a different device on that OS passed.

## 3. Receiver, RF coverage, and sample-rate contract

### 3.1 RTL-SDR and frequency coverage

The MVP starts with RTL-SDR, but **there is no single universal RTL-SDR frequency range**. Tuner models have materially different ranges and gaps. Illustrative nominal tuner coverage includes E4000 at about 52–2200 MHz with a gap; R820T/T2/R860 at about 24–1766 MHz; FC0013 at about 22–1100 MHz; FC0012 at about 22–948.6 MHz; and FC2580 in disjoint ranges.[17] These examples are not a promise that every clone, board revision, tuner, driver, or frequency within a stated range will work.

The RTL-SDR Blog V3 direct-sampling route can receive roughly 500 kHz–28.8 MHz, with artifacts and other limitations; the V4 HF route differs and needs its own version-specific validation. Do not attribute V3 direct-sampling behavior to every RTL-SDR or assume the V4 path is interchangeable.[18–20]

The product goal is broad, useful tuning coverage comparable in spirit to leading desktop SDR applications, **bounded by the receiver and its driver**. Where a backend exposes its frequency ranges, RustySDR should query and present those capabilities. Where it does not, show a clearly labelled model/driver/version-specific advisory profile. *(For RTL-SDR, `librtlsdr` has no range query, and the current decision is to report no ranges yet; see [`DSP_ARCH_DECISIONS.md`](./DSP_ARCH_DECISIONS.md#device-capabilities-2026-12-02).)* Distinguish tuner coverage, direct-sampling coverage, and any upconverter path; allow manual tuning within the backend's accepted capabilities rather than imposing a universal RTL-SDR band.[25]

Frequency shown in the UI is the requested tune frequency unless a device correction is applied; it is not a calibrated measurement. Oscillator error varies by receiver. Do not publish a frequency-accuracy claim until per-device calibration/PPM correction behavior and a reference test procedure have been decided and measured.

### 3.2 RF sample rates

The product goal is a broad, useful set of rates comparable to leading desktop receivers, without promising rates that the particular hardware/driver/USB host cannot sustain. As examples of **application menus**, SDR++ exposes common RTL-SDR rates from about 250 kS/s up to 3.2 MS/s, while SDRangel offers low-rate choices around 230–300 kS/s and higher choices around 950–2400 kS/s.[21][22] Upstream `librtlsdr` accepts rate ranges of 225001–300000 Hz and 900001–3200000 Hz; acceptance by an API is not proof of continuous, lossless capture. USB-host load and driver behavior can cause drops, and a nominal 3.2 MS/s ceiling must not be advertised as a universal stable rate.[23][24]

**Proposed RTL-SDR rate policy:**

| Rate choice | Product behavior intended |
|---|---|
| Default | Start at **2.048 MS/s** as a conservative general-purpose default. This is the rate the signal sources use today. |
| 2.4 MS/s | Make a first-class preset only after sustained capture has been tested on the named reference configurations. Until then, label it unverified/best effort. |
| 2.56 MS/s | Optional advanced choice. It is sometimes cited as a practical no-drop ceiling, but that is only a rule of thumb—not a guarantee across USB hosts.[23][24] |
| Above 2.56 MS/s through a backend-supported maximum (up to 3.2 MS/s where accepted) | Best effort with a clear warning and visible capture/drop status where the backend exposes it. Never call this universally stable. |
| Low rates and other exact driver-supported values | Preserve the low-rate range and offer the exact values accepted by the selected backend where it can report them. Do not assume all intermediate rates are valid just because they fall between a minimum and maximum. |

**Built 2026-12-05** (answers CF to CK in [`DSP_ARCH_DECISIONS.md`](./DSP_ARCH_DECISIONS.md#sample-rate-and-tuner-filter-2026-12-05)): 0.25, 1.024, 1.536, 1.92, 2.048, 2.4, 2.56, 2.88 and 3.2 MS/s are offered with no labels or warning beforehand; a note shows while samples are being lost. None of them has been tested for sustained capture on the reference machines.

RF sample rate is the complex-I/Q capture rate and affects the instantaneous spectrum bandwidth. It is **not** the tuner's RF frequency range, the audio output rate (the audio plan targets 48 kHz demodulated audio), narrow-FM channel spacing, or the channel receive-filter width. The latter two remain distinct product/DSP parameters.

## 4. First-run path: live RF to audible audio

**Decided 2026-12-02: this section is the post-MVP path.** Steps 1 (welcome and region) and the optional scan are not in the MVP build plan. The MVP first run is: open the program, pick the device, start, tune, listen ([`MVP_PLAN.md`](./MVP_PLAN.md) step 7a to 7c), and A6's three-minute goal is measured on that shorter path. Region profiles stay an open decision (§6.6).

The intended first-run happy path is a guided route, not a claim of current behavior. The proposed three-minute goal applies only when a supported receiver and antenna are available, its driver/permissions are already usable, a receivable local signal exists, and an audio output is ready.

1. **Welcome and region.** State plainly that RustySDR is receive-only. Offer a region selected as an editable guess from the OS locale; do not require precise location, GPS, an IP-location lookup, or internet access. Region profiles select useful starting ranges and optional scan defaults; they are not a global tuning lock. Bundle/version the profile source and allow a custom band.
2. **Connect one receiver.** Ask the user to connect a supported receiver and antenna, detect/select the device, and show whether the RF receiver is ready. Make driver and permission guidance specific to the identified model and OS. For applicable Windows setups, provide user-directed Zadig/WinUSB instructions and call out the RTL-SDR Blog V4's updated driver requirements; never replace a USB driver automatically.[19][26][27]
3. **Start conservatively.** Open at 2.048 MS/s with moderate gain, then show the live spectrum and waterfall. Make capture state visible. Do not silently switch to a synthetic source when real hardware is absent.
4. **Tune a signal.** Let the user enter a frequency directly, then select wide or narrow FM. Optionally offer a user-initiated broadcast-FM scan using the selected region profile; scanning is not in the MVP build plan today, so treat it as a convenience to add later, not a launch requirement. Show candidates for the user to choose when scanning is available. The direct-frequency-to-FM listening path is illustrated in receiver quick-start guides.[28][29] A US FM profile might use 88–108 MHz, while broad ITU planning and the Australian ACMA context use 87.5–108 MHz; profiles should be sourced and region-specific, not one hard-coded worldwide band.[31–34]
5. **Hear audio.** Use the system default output, start the chosen demodulator, and show its output state. The first-run success outcome is live RF visible at the selected signal on spectrum/waterfall **and user-confirmed audible live audio**.

Keep three states distinct: **RF receiver ready**, **RF candidate found**, and **audio output ready**. No FM candidate does not mean the receiver is broken; users must be able to continue with spectrum/waterfall and manual tuning. A region profile is a convenience, not a restriction.

| Condition | User-facing recovery and safe continuation |
|---|---|
| Receiver absent | Say no supported receiver was detected; prompt to check USB/connection and rescan. Offer optional simulation separately, never as live RF. |
| Receiver busy | Identify that it may be held by another application where possible; ask the user to close that application and retry. Do not force-close another process. |
| Driver or permissions problem | Give model- and OS-specific steps. Do not replace USB drivers automatically. On Linux, explain driver conflicts (including a DVB driver claiming the device) and udev permissions; never tell users to run the entire GUI as root.[30] |
| No broadcast-FM candidate | Keep live spectrum/waterfall available; let the user check the antenna, region/range, gain, and manual frequency. Make clear that no local station may be receivable. |
| No audio | Keep spectrum-only monitoring available; guide the user to unmute the output and check system volume. An optional software test tone can test the software output path, but cannot prove that sound is physically audible; ask the user to confirm. |
| Receiver disconnects | Stop presenting stale samples as live, show a disconnected state, preserve tuning/configuration for recovery, and let the user reconnect. |
| Optional synthetic-IQ demo | Keep a persistent **DEMO / SIMULATED** label on the window and relevant exports. It may demonstrate UI/DSP behavior without hardware, but never satisfies live-RF acceptance. |

## 5. Proposed acceptance criteria

The targets below are **proposals**, not current measurements, release guarantees, or claims that the feature exists. Validate them on a named reference machine and named device/driver configuration; record the OS/build, CPU/GPU/renderer, receiver/driver, antenna or fixture, audio output, build, and test date. The exact reference machine and RF fixture are still to be selected.

| ID | Proposed acceptance check | Proposed pass condition and scope |
|---|---|---|
| A1 — receiver open | Time from user selecting **Connect** to stable live I/Q capture. | **≤5 seconds** after prerequisites are satisfied (device connected, driver/permissions ready, device not busy), for each configuration claimed as verified. |
| A2 — live visualization | Spectrum and waterfall update together on the named reference desktop. | At least **5 updates/second for 10 consecutive seconds**, without a frozen UI. Record renderer and display size; do not generalize beyond the tested configuration. |
| A3 — broadcast-FM scan | Scan using a named regional profile on a named reference receiver. | **≤15 seconds at P95** across a declared repeat set. Scan is optional and not in the MVP build plan; no candidate is not a capture failure. |
| A4 — controlled RF candidate | Known WFM test signal in a conducted/shielded setup, at least **8 dB above the measured local floor**. | Candidate appears in at least **2 of 3 scans**. Do not use an over-the-air QA test transmitter. |
| A5 — audio stream | Live demodulated output to the configured system device. | Runs for **5 seconds** without a callback error or underrun on the tested configuration. Separately ask a human to confirm actual audibility for end-to-end tests. |
| A6 — first-run outcome | Fresh-install guided path with receiver, driver, antenna, local station, and output available. | Reach first **audible live** audio in **≤3 minutes**. This conditional goal is not a promise when prerequisites or a local signal are absent. |
| A7 — MVP demod coverage | Wide FM and narrow FM, mono, with de-emphasis off, 50 µs and 75 µs. | Each mode/profile can be selected and passes a known-IQ or controlled-RF demodulation/audio test against the filter and deviation parameters recorded in `DSP_ARCH_DECISIONS.md`, "Step 4 parameters". AM and SSB are outside the MVP. |
| A8 — recovery behavior | Exercise absent/busy device, driver/permissions issue, no RF candidate, no audio, and disconnect. | Each condition is reported distinctly with an actionable next step; spectrum-only continuation remains possible where appropriate; simulation is never labelled live. |
| A9 — sample-rate promotion | Test each candidate rate on named device/OS/USB-host configurations. | Promote 2.4 MS/s to first-class only after sustained-capture validation on its stated matrix. Untested higher rates remain explicitly best effort; no app-wide no-drop claim. |
| A10 — support claim | Release support matrix and release notes. | Every claimed supported OS configuration has a recorded test using an exact OS release + architecture + graphics session/backend + receiver/driver + audio setup. Compilation alone is insufficient.[13] |

## 6. Decisions to close before implementation or release claims

Already settled, and not reopened here: the MVP mode list, mono audio, no RDS, and user-configurable de-emphasis (`DSP_ARCH_DECISIONS.md`, "MVP feature decisions"); the MVP build order (`MVP_PLAN.md`); the hardware floor (`DSP_ARCH_DECISIONS.md`, "Hardware floor"); and where the config code lives (`CONFIG_ARCH_DECISIONS.md` §16).

Open, unless marked closed. The numbering is kept stable so earlier references still point at the
same item.

1. **Certified receiver list and driver packaging:** exact RTL-SDR models/tuners/revisions (including whether Blog V3 and V4 are certification targets), backend/library per OS, Windows driver workflow, and Linux permissions/udev guidance.
2. **Frequency and rate certification:** how model/driver-specific ranges are exposed, which combinations are tested, the sustained-capture test used to promote 2.4 MS/s, and how reported sample drops are displayed.
3. **Frequency calibration:** whether MVP exposes a per-device PPM correction, how it is stored, what reference source is used, and whether any frequency-accuracy target will be published. PPM correction is not in the MVP today.
4. **NFM profiles:** *closed 2026-12-02* — channel widths 12.5 kHz and 25 kHz plus a user-specified
   width, deviation derived as width / 5, filter width locked to the channel width and labelled.
   See [DSP_ARCH_DECISIONS.md](DSP_ARCH_DECISIONS.md), "Step 4 parameters".
5. **WFM detail:** *closed 2026-12-02* — peak deviation ±75 kHz; de-emphasis off / 50 µs / 75 µs
   only; mono and no RDS (already decided in [DSP_ARCH_DECISIONS.md](DSP_ARCH_DECISIONS.md), "MVP
   feature decisions", answer C).
6. **Regional profiles:** initial country/region coverage; authoritative source, versioning and update policy; custom-band behavior; whether profile data ships offline; and whether scanning is added to the MVP.
7. **Test/replay and recording:** whether a synthetic-IQ demo or recorded-IQ replay ships in the first version; whether WAV or IQ recording is product scope or diagnostics only.
8. **Benchmark fixtures:** named reference x86_64 machine(s), representative Linux X11/Wayland environments, audio output device, controlled/shielded RF fixture, and test procedure for every proposed metric.
9. **Ubuntu lifecycle boundary:** whether any Ubuntu Pro/ESM-only release should be added to the baseline; default policy is to exclude it unless explicitly committed.

Until these decisions and the corresponding tests are complete, treat the platform list and acceptance numbers as **product intent**, not a certification or an implementation status report.

## Sources

- [1] Canonical — Ubuntu release cycle — https://ubuntu.com/about/release-cycle
- [2] Canonical — List of Ubuntu releases — https://ubuntu.com/project/docs/release-team/list-of-releases/
- [3] Canonical — Ubuntu security updates — https://documentation.ubuntu.com/security/security-updates/
- [4] Canonical — Ubuntu 26.04 release notes — https://documentation.ubuntu.com/release-notes/26.04/
- [5] Microsoft — Windows 10 support has ended — https://support.microsoft.com/en-us/windows/deployment/updates-lifecycle/windows-10-support-has-ended-on-october-14-2025
- [6] Microsoft — Windows 10 Extended Security Updates — https://www.microsoft.com/en-us/windows/extended-security-updates
- [7] Microsoft Learn — Windows 11 release information — https://learn.microsoft.com/en-us/windows/release-health/windows11-release-information
- [8] Fedora Docs — Fedora releases — https://docs.fedoraproject.org/en-US/releases/
- [9] Fedora Docs — Release life cycle — https://docs.fedoraproject.org/en-US/releases/lifecycle/
- [10] ArchWiki — Frequently asked questions — https://wiki.archlinux.org/title/Frequently_asked_questions
- [11] Arch Linux — About — https://archlinux.org/about/
- [12] EndeavourOS — About us — https://endeavouros.com/about-us/
- [13] Rust — Platform Support — https://doc.rust-lang.org/rustc/platform-support.html
- [14] Ubuntu — Supported Raspberry Pi boards — https://ubuntu.com/hardware/docs/boards/how-to/ubuntu_supported/raspberry-pi/
- [15] Fedora Wiki — Raspberry Pi — https://fedoraproject.org/wiki/Architectures/ARM/Raspberry_Pi
- [16] EndeavourOS — ARM — https://endeavouros.com/endeavouros-arm/
- [17] RTL-SDR Blog — About RTL-SDR — https://www.rtl-sdr.com/about-rtl-sdr/
- [18] RTL-SDR Blog — V3 dongle user guide — https://www.rtl-sdr.com/rtl-sdr-blog-v-3-dongles-user-guide/
- [19] RTL-SDR Blog — V4 guide — https://www.rtl-sdr.com/V4/
- [20] RTL-SDR Blog — V4 initial release — https://www.rtl-sdr.com/rtl-sdr-blog-v4-dongle-initial-release/
- [21] SDR++ — RTL-SDR source — https://github.com/AlexandreRouma/SDRPlusPlus/blob/master/source_modules/rtl_sdr_source/src/main.cpp
- [22] SDRangel — RTL-SDR input — https://github.com/f4exb/sdrangel/blob/master/plugins/samplesource/rtlsdr/readme.md
- [23] Osmocom — RTL-SDR header — https://github.com/osmocom/rtl-sdr/blob/master/include/rtl-sdr.h
- [24] Osmocom — RTL-SDR wiki — https://osmocom.org/projects/sdr/wiki/rtl-sdr
- [25] SoapySDR — Device API — https://pothosware.github.io/SoapySDR/doxygen/latest/classSoapySDR_1_1Device.html
- [26] RTL-SDR Blog — Quick start guide — https://www.rtl-sdr.com/rtl-sdr-quick-start-guide/
- [27] Zadig — USB device driver installation tool — https://zadig.akeo.ie/
- [28] Adafruit — Getting started with RTL-SDR and SDR# (FM radio) — https://learn.adafruit.com/getting-started-with-rtl-sdr-and-sdr-sharp/sdr-number-fm-radio
- [29] SDRangel — Quick start — https://github.com/f4exb/sdrangel/wiki/Quick-start
- [30] ArchWiki — RTL-SDR — https://wiki.archlinux.org/title/RTL-SDR
- [31] FCC — FM Radio — https://www.fcc.gov/general/fm-radio
- [32] eCFR — FM broadcast channel allocation — https://www.ecfr.gov/current/title-47/chapter-I/subchapter-C/part-73/subpart-B/section-73.201
- [33] ITU — Terrestrial broadcast bands — https://www.itu.int/en/ITU-R/terrestrial/broadcast/Pages/Bands.aspx
- [34] ACMA — Broadcasting transmitter apparatus licences — https://www.acma.gov.au/broadcasting-transmitter-apparatus-licences
