# Architecture TODO — pieces to consider before building

From: research across SDR projects (SDR++, SDRangel, CubicSDR, Gqrx, OpenWebRX, SDR++ CE, SwissKnifeEdition, AI-SDR) + existing RustySDR docs.

Sections 16 to 21 were added on 2026-12-01, mainly from a review of the plan set against the code
as it stands (steps 1 to 3 built). §16 to §18 also use a survey of other receivers' source code (see
"Survey sources" after §21). Each section names the document that already commits to something, so
it can be closed rather than re-argued.

Authoritative RustySDR docs:
- `docs/ARCH_PLAN.md` — architecture, crate boundaries, DSP pipeline, device layer, fan-out, audio
- `docs/GUI_PLAN.md` — slint, backends, waterfall feasibility, licensing decision (§7.3)
- `docs/AUDIO_PLAN.md` — cpal + ringbuf + rubato, threading model, gating
- `docs/LOGGING_PLAN.md` — tracing stack, NDJSON schema, per-subsystem levels, hot-path rules
- `docs/TOOLING_PLAN.md` — process/docs conventions
- [`docs/CONFIG_ARCH_DECISIONS.md`](CONFIG_ARCH_DECISIONS.md) — settled decisions on config, presets, sessions, persistence (answers much of §1)
- [`docs/DSP_ARCH_DECISIONS.md`](DSP_ARCH_DECISIONS.md) — DSP threading, buffering, multi-VFO intent and MVP scope
- `claude.md` — coding conventions, build/test/lint gate, dependency policy, anti-patterns

---

## 1. Configuration, presets, sessions, persistence

Decisions so far: [CONFIG_ARCH_DECISIONS.md](CONFIG_ARCH_DECISIONS.md).

Reference: SDRangel has a full presets/config system (device sets, channel setups, feature configs, user prefs, window/workspace geometry, saved at exit and reloaded at start; `--scratch` bypasses) [73] [82]. SDR++ has `config.json` (root dir + per-module paths + module list) [16]. SDR++ CE built a "Discrete Recording System" where filenames embed frequency/timestamp/mode/sequence with min-duration filtering and per-day counter [23] [13]. HDSDR has `Save HDSDR Settings F10` + Options menu (F7) with RF-front-end frequency options, calibration, recording/scheduler, DDE options [50]. PowerSDR has its own keyboard-shortcut reference [54].

- [ ] What is the unit of persistence? Device+gain+frequency+demod "session"? Named preset? Per-user defaults? Window geometry?
- [ ] Do presets include DSP chain state, demod parameters, recording paths, band plans, scanner lists?
- [ ] Where does config live? App data dir? Portable file next to binary? Cross-platform path conventions?
- [ ] Schema, versioning, migration story for config/presets.
- [ ] Does window/panel layout get persisted as part of sessions (SDRangel does [73])?
- [ ] Where does this fit in the arch: new `config/` crate? Part of `messages/`? Owned in CLI or a settings crate? (Decided: a `settings` crate, see [CONFIG_ARCH_DECISIONS.md §16](CONFIG_ARCH_DECISIONS.md#16-where-the-config-code-lives-decided-2026-11-30).)

Related open item: `arch_plan.md §12` item on "config format" [4].

---

## 2. Keyboard shortcuts and input model

Decided: keyboard use follows the ordinary desktop-form (WinForms-like) style — the user can navigate between controls and type with the keyboard. This does not by itself settle app-specific shortcuts or spectrum/waterfall tuning.

Reference: HDSDR documents a full shortcut taxonomy across functional groups: Main, GUI, Mode, Frequency, Audio, DSP, CW, DigiMode, ExtIO, Wave file, Lab — e.g. F2 start/stop, F10 save settings, Ctrl+A AM / Ctrl+F FM / Ctrl+L LSB / Ctrl+U USB, AGC (G), squelch (Ctrl+Shift+PageUp/PageDown), noise blanker (B=RF, I=IF), noise reduction (R), AFC (F), notch (N) [50]. PowerSDR has its own keyboard-shortcut reference [54]. SDR++ has an open GitHub discussion explicitly requesting keyboard shortcuts for VFO, squelch, gain, macro-button control [49]; community module DB includes controller/USB-button modules [93]. CubicSDR tuning model: drag on spectrum/waterfall, tuning bar, snap values, '[' / ']' nudge, per-modem focus, D/M/E keys on modems [39].

- [ ] Hard-coded vs remappable shortcuts?
- [ ] Focus model: does spectrum/waterfall accept drag-tune? Does typing a frequency go to active VFO or global field?
- [ ] Shortcut conflicts with screen readers and OS media keys.
- [ ] How shortcuts reach DSP/device/audio layers.
- [ ] "Busy mode" that suppresses shortcuts?
- [ ] Decision: single focus vs per-VFO/per-modem focus (CubicSDR model [39]) vs global.

---

## 3. Device-layer breadth and platform-driver realities

Reference: SDR++ supports both native RTL-SDR module and SoapySDR, advertises "wide hardware support (both through SoapySDR and dedicated modules)" [25] [16]. Windows build needs vcpkg (fftw3/glfw3/zstd), PothosSDR, RtAudio to `C:/Program Files`, CMake toolchain file [16]. SwissKnifeEdition fork adds device-adjacent plugins: new `rtlsdr_source` with R820T2 tuner hack + manual controls [93], radiosonde decoder [92], tetra demodulator (libosmocore) [93], inmarsat-c TDM demodulator [93], VHF voice radio (CTCSS/DCS/DSD) [93]. SDRangel supports RTL-SDR, HackRF, LimeSDR, PlutoSDR, USRP, Airspy, SDRplay, FunCube + RX/TX channel plugins sharing a device passband [80] [71] [15]. OpenWebRX signal chain: SoapySDR/rtl-sdr driver → channelizer → codecserver → WebRTC audio [86]. Windows USB story is a real architectural concern: Zadig/WinUSB on correct interface (Interface 0, not 1), USB hub/power/cable problems, another program locking dongle, gain at zero, V4 driver versions [101] [30]. udev rules on Linux are gating too [104] [83]. OmniCore-SDR-Host is a good reference for fidelity concerns: exact data boundaries, dropped-sample counting [27].

- [ ] Device discovery model: enumerate → user picks? Auto-open first?
- [ ] Exclusive-access conflict handling (another app has the device).
- [ ] Gain stages: RF vs IF, manual vs AGC, per-device gain maps.
- [ ] Sample-rate/bandwidth constraints per device.
- [ ] Bias tee, frequency correction/IQ balance per device.
- [ ] Native modules vs SoapySDR-only — how far to go?
- [ ] C-bridge system libs (librtlsdr/libhackrf/SoapySDR system libs) — provisioning on each platform.
- [ ] USB permissions/udev rules as a documented install step.

---

## 4. DSP pipeline model — inline vs per-channel plugin, static vs dynamic

Decisions so far: [DSP_ARCH_DECISIONS.md](DSP_ARCH_DECISIONS.md).

Reference: CubicSDR uses static factory-registration for modems — all compiled in and registered at startup, no dynamic plugin discovery for modems; analog (FM, NBFM, AM, CW, LSB, USB, DSB) and digital (BPSK, DPSK, FSK, GMSK, OOK, PSK, QAM, QPSK, SQAM, ST) conditionally compiled under `ENABLE_DIGITAL_LAB` [35]. CubicSDR source layout: `sdr/` (SoapySDR wrapper), `demod/`, `audio/` (RtAudio + recording), `visual/` (OpenGL canvas), `modules/modem/`, `process/` (FFT + visual data), `rig/` (hamlib CAT), `forms/`, `panel/` [32]. SDRangel: one wideband device stream → N channel plugins, each digitally tunes to offset, filters, decimates, demodulates/modulates; RX and TX channel plugins coexist; MIMO channels separate; Qt/OpenGL with plugin manager loading device + channel + feature plugins [80] [77] [71]. Gqrx: GNU-Radio-flowgraph-based with "Receiver proxy" controlling application-specific receivers: narrow-band (`nbrx`) for AM/FM/SSB and wide-band FM (`wfmrx`); DSP blocks in `dsp/`, receivers in `receivers/`, Qt GUI talks to SDR only via receiver proxy [102] [104] [106] [108].

- [ ] Single monolithic DSP chain (current plan)?
- [ ] Plugin-per-channel model (SDRangel-style: easier to add demodulators later, harder to get real-time fan-out right)?
- [ ] GNU-Radio-style flowgraph with swappable receiver blocks (Gqrx-style: heavy dependency on GNU Radio)?
- [ ] The fan-out in `arch_plan.md §6` is the SDRangel-style concern [4] — does it need to become the primary architecture?
- [ ] Where do demods live relative to the fan-out point?

---

## 5. Demodulation breadth — analog is easy, digital is a whole ecosystem

Reference: CubicSDR modem system already enumerates digital set under conditional compilation: BPSK, DPSK, FSK, GMSK, OOK, PSK, QAM, QPSK, SQAM, ST [35]. SDR++ community module DB: tetra demodulator (libosmocore), radiosonde decoder, inmarsat-c TDM demodulator (libinmarsatc), dvbs/DVB-S2 demodulator, vhfvoiceradio (CTCSS/DCS/DSD), DAB plugin, new rtlsdr_source with R820T2 tuner hack [93]. DAB plugin vendors SDR++ core library as DLL module, requires version-matching with host [90]. F4JTV SDR++ SwissKnifeEdition fork: dsd-fme + mbelib (DMR/P25 phases 1/2/NXDN/dPMR/YSF), dumpvdl2 + libacars (VDL2), rtl_433, welle.io (DAB), Dream (DRM), codec2 (FreeDV), FLDIGI text modes (PSK/RTTY/MFSK/Olivia/Contestia/DominoEX/THOR/MT63/Hellschreiber/CW), FT8/FT4/WSPR, satellite tracking with vendored libpredict, telemetry pipeline to Django+Leaflet map [12]. Gqrx demodulators: AM/SSB/CW, FM-N and FM-W (mono + stereo), special FM mode for NOAA APT, RDS [106]. AI-SDR: AM/FM/WFM/NFM/SSB/CW with "extensible plugin architecture for custom modes" [20].

- [ ] Which digital modes are in scope for v1?
- [ ] Which are "plugin later"?
- [ ] Link external engines as subprocesses or linked libraries? (SwissKnifeEdition documents the choice per engine [12].)
- [ ] Do digital demods get their own channel/plugin slot (SDRangel/CubicSDR) or just another consumer on the fan-out (current plan)?
- [ ] Dependencies: dsd-fme/mbelib, welle.io, dumpvdl2/libacars, codec2, libpredict — license compatibility with GPL-3.0-only and the `cargo deny` gate.

---

## 6. Spectrum / waterfall rendering architecture

Reference: CubicSDR waterfall/spectrum is a channelized feed from main input to active modem, with known aliasing artifacts from fixed-resolution FFT + scaling/decimation for zoom — docs call this out as something to eliminate later [39]; user-reported bug: modem waterfall disappears at narrow bandwidths on some builds [40]. CubicSDR renders on OpenGL canvas [32]. SDR++ advertises "Full waterfall update when possible" [25]. SDRangel renders spectrum/waterfall in Qt/OpenGL GUI [71]. OpenWebRX renders HTML5 waterfall with mouse-controlled frequency selection [86]. AI-SDR: customizable FFT size (256–8192), window functions (Hann/Hamming/Blackman/Bartlett), FFT averaging, peak detection, waterfall history up to 500 lines [20]. HDSDR has Peak Hold, Spectrum Averaging, Waterfall Speed, Visual Gain, zoom-to-bandwidth [50] [31].

- [ ] Fixed-FFT vs dynamic-FFT?
- [ ] GPU vs CPU rendering?
- [ ] Scrolling waterfall buffer model and history depth.
- [ ] Shared waterfall across VFOs vs per-VFO?
- [ ] Zoom model: fixed-FFT aliasing vs true resample.
- [ ] Peak hold/averaging/contrast controls.
- [ ] Color map and its persistence.
- [ ] This is where `gui_plan.md §8` waterfall feasibility work connects [4].

---

## 7. Recording — IQ, audio, and discrete recording state

Reference: HDSDR records both demodulated audio and raw baseband I/Q, with scheduler/periodic-save and binary-discriminator "not for listening" mode [50]. Gqrx records/plays back audio to/from WAV and raw baseband data, with I/Q recording controllable through remote-control interface [106] [108]. SDR++ CE discrete recording system: auto-splits by scanner linger time, names files with frequency+timestamp+mode+sequence, filters below min duration, per-day counter with midnight reset [23] [13]. SDRangel supports sample-sink plugins sending I/Q to hardware device for TX, channel-Tx plugins producing modulated samples mixed into transmission passband [70].

- [ ] Record raw IQ, demodulated audio, or both?
- [ ] File format, sample encoding.
- [ ] Metadata alongside capture (center frequency, sample rate, bandwidth, bit depth, gain state, demod context, time origin) — see §14.
- [ ] Max file size/rotation.
- [ ] Periodic-save/scheduler.
- [ ] "Record this frequency" vs "record the active bandwidth".
- [ ] Where recordings live (path, folder structure).

---

## 8. Remote control, network, multi-client

Reference: Gqrx has TCP remote-control interface (rigctld-compatible) supporting multiple simultaneous connections + UDP streaming of demodulated audio; exposes RDS info to remote clients and audio-muting control [106] [108] [107]. OpenWebRX is multi-user: each client gets independent virtual receiver slice from shared spectrum, demodulates in browser, audio over WebRTC; band plans, frequency presets, user admin, bookmark/share [86]. SDRangel runs headless server mode + REST API for remote control/integration [71] [83]. SDR++ has open discussion about adding keyboard/remote control for macro-button/streamer docks [49]. SDRplay SDRconnect ships headless version so third-party apps can use hardware without UI [56].

- [ ] Do you want remote control at all?
- [ ] If yes: protocol? TCP sockets (Gqrx), HTTP/REST (SDRangel), WebRTC/web (OpenWebRX)?
- [ ] Multiple clients tuning different slices simultaneously (OpenWebRX model) vs single-user?
- [ ] Remote control only RX or also TX?
- [ ] Headless/server mode?

---

## 9. Audio routing, AGC, squelch, and DSP "front-end" controls

Reference: HDSDR DSP family: AGC (fast/mid/slow/off), gain/AGC-threshold (fast and slow), squelch, noise blanker (RF and IF), noise reduction, AFC, manual and automatic notch filters, CW peak/despreading/ZAP, "FM binary discriminator (not for listening)" [50]. Gqrx: AGC, squelch, noise blanker, variable band-pass filter, FM-stereo + RDS for wide-FM [106]. CubicSDR: audio routed per-modem ("Audio Out" configurable per modem, solo/mute/delta-lock), squelch, audio gain, manual gain, FM-stereo demod with pilot-gated blend, de-emphasis, hilbert transforms in `ModemKitFMStereo` [39] [35]. `audio_plan.md` already covers cpal + ringbuf + rubato and audio threading [4].

- [ ] Where do AGC/squelch/noise-blanker/AFC/notch sit relative to DSP chain: DSP-chain blocks, demod-block options, or UI-facing controls that reach into DSP?
- [ ] Audio routing: one global output, per-demod outputs, or in between?
- [ ] Per-demod audio routing (CubicSDR model [39]) vs global?

---

## 10. Frequency management, band plans, scanner

Reference: SDR++ CE: "Frequency manager with per-entry tuning profiles and band definitions" + "Professional frequency scanner" with scan lists, blacklists, per-frequency profiles, auto-discovery scanning across ranges [23]. SDRangel: "Frequency scanning facilities [that] automate searches across configured ranges" + mapping tools for geographically-referenced info [71]. HDSDR: Frequency Manager + Bands (Ctrl+B), Quicksave (Alt+number), Restore (Ctrl+number), band/step selection, snap-value per digit [50]. SDR++: "Multiple bandplans available (very easy to write your own)" + frequency manager [70] [16].

- [ ] Band plans as data: who defines them, how extended, do they carry mode/gain/demod defaults?
- [ ] Scanner behavior: step, dwell, pause, blacklist, auto-record-on-detection.
- [ ] Quick-save/restore.
- [ ] Frequency manager global vs per-VFO.

---

## 11. UI framework, accessibility, and input beyond the slint decision

References: Gqrx = Qt [106] [104], CubicSDR = wxWidgets + OpenGL canvas [32] [36], SDR++ = Dear ImGui [25], SDRangel = Qt/OpenGL [77] [71], OpenWebRX = HTML5/WebRTC [86], AI-SDR = tabbed dark-theme UI with antenna calculator + local-AI chat panel [20]. CubicSDR tuning model is concrete reference for what "input model" means in an SDR UI: drag on spectrum/waterfall, tuning bar, snap, '[' / ']' nudge, per-modem focus keys (D/M/E) [39].

- [ ] Focus policy: what accepts keyboard vs mouse?
- [ ] Drag-tune vs click-to-tune vs type-to-tune. (Click-to-tune and type-to-tune are built: answer
  BU in `DSP_ARCH_DECISIONS.md`. Drag-tune is not decided.)
- [ ] How spectrum/waterfall and demod controls communicate.
- [ ] Whether UI state (window geometry, panel layout, zoom) is persisted as part of sessions (SDRangel does [73]).
- [ ] How accessibility requirements constrain the design.

Note: slint is already decided in `gui_plan.md §7.3` (open-source, GPLv3) [4] — this is about UI-architecture questions that survive the framework choice.

---

## 12. Plugin architecture model and ABI/versioning

Reference: SDR++ plugins are independent shared objects discovered at runtime and loaded by Module Manager; each can bring its own deps — DAB plugin vendors SDR++ core library as DLL module, requires version-matching with host [16] [90]. Community module DB tracks which plugins work on which platforms [93]. SDR++ Brown documents module plugin system: module structure, loading mechanics, instance lifecycle, interface patterns — so hardware sources, audio sinks, decoders, feature modules can be added without recompiling core [89]. By contrast, CubicSDR registers modems statically at startup — no dynamic discovery for modems [35]; Gqrx extensibility is at flowgraph-block level, not runtime plugin system for demods [102]. Plugin-design references: Backstage rules of plugins — isolated, communicate over network, horizontally scalable, stateless or external-state — and plugin-package-structure ADR (co-located frontend/backend/common) [57] [58].

- [ ] Runtime shared-object plugins (SDR++-style, with ABI/versioning and per-plugin deps)?
- [ ] Statically linked/registered demods (CubicSDR-style)?
- [ ] Flowgraph blocks (Gqrx-style)?
- [ ] If runtime: plugin API boundary, loading/sandboxing, version negotiation, binary compatibility across host updates.

---

## 13. Build and cross-platform dependency provisioning

Reference: SDR++ Windows build needs vcpkg (fftw3/glfw3/zstd), PothosSDR, RtAudio to `C:/Program Files`, CMake toolchain file [16]; CE fork fixed Android compilation issues, libc++ override keywords, cross-platform CI [13]. SDRangel Linux story: Docker-based Ubuntu 20.04 archives, udev rules for hardware access, Windows installer built with MSVC 2022 [83] [15]; device support (RTL-SDR, HackRF, LimeSDR, PlutoSDR, etc.) means per-device system-library and udev/USB-permission concerns [15] [80]. Gqrx requires specific GNU Radio component set (gnuradio-runtime, -analog, -audio, -blocks, -digital, -fft, -filter, -pmt, -network for 3.10), gr-osmosdr, Qt 5 or 6 (Core/GUI/Network/Widgets/Svg), `volk_profile` for SIMD tuning [104] [106]; Windows support routed through radioconda, not official installer [104] [111].

- [ ] Which deps vendored vs system-installed?
- [ ] How provision on Windows vs Linux vs macOS?
- [ ] C-bridge hardware libs (librtlsdr/libhackrf/SoapySDR system libs) provisioning on each platform.
- [ ] CI matrix across platforms.
- [ ] GPL-3.0-only license gate (`Cargo.toml license = "GPL-3.0-only"`, LICENSE, deny.toml) means any GPL-incompatible dep is a hard stop [4] — constraint shapes provisioning.

---

## 14. Sample file format and metadata (for IQ recording)

Reference: ION GNSS SDR Metadata Standard exists specifically because SDR sample files historically are "various formats whose subtleties are often lost in translation"; defines XML metadata schema for RF bands, sampling rate, bandwidth, bits per sample, etc., with supported C++ API [21] [24]. Existing SDR sample formats in the wild (`.sdrx`, `.usb`, `.int8` captures from HackRF, IFEN SX3, LabSat, Fraunhofer Flexiband) — metadata standard's sample-data page hosts these as interoperability references [24].

- [ ] If recording IQ: on-disk format.
- [ ] Metadata accompanying capture (center frequency, sample rate, bandwidth, bit depth, gain state, demod context, time origin).
- [ ] Compatibility with any existing tool's playback?
- [ ] Even if not adopting ION standard, the problem it solves is worth naming now rather than retrofitting [21] [24].

---

## 15. Licensing compatibility (already done — note ecosystem context)

Already done: GPL-3.0-only with `cargo deny` gate and audited planned dependency tree [4].

Ecosystem context: Gqrx is GPL-3.0 [106] [111]; CubicSDR is GPL-2.0 with conditionally-compiled modem system under `ENABLE_DIGITAL_LAB` [35] [38]; SDRangel is GPL-3.0, ships both RX and TX [71] [15]; SDR++ core is GPL-3.0 with modular plugin ecosystem [79] [16].

- [ ] Watch CubicSDR cautionary tale: active commits but no recent release (last tagged 2022, commits recent, separate per-platform build repos, no machine-readable mapping from binary to commit [38]) — operating-model decision (who builds releases, how they're attributed) worth thinking about early.

---

## 16. Demodulation parameters and the decimation filter (blocks step 4)

**Decided 2026-12-02 and built 2026-12-03:** see [DSP_ARCH_DECISIONS.md](DSP_ARCH_DECISIONS.md), "Step 4
parameters" and "Step 4 as built". Still open from this section: the string-to-enum bridge between
`settings` and `messages`, and the meaning of the config's `bandwidth` and `filter` keys. The text
below is the original analysis.

**Found:** 2026-12-01. **Blocks:** MVP step 4 (FM demodulation), which is next.

Two documents already commit to this and neither settles it.

- [`PRODUCT_SCOPE.md` §6.4](PRODUCT_SCOPE.md#6-decisions-to-close-before-implementation-or-release-claims)
  lists "exact deviation, receive-filter widths, channel raster, whether 25 kHz and 12.5 kHz
  channel-spacing labels appear in the UI" as still open.
- [`HANDOFF.md`](HANDOFF.md) ("Starting step 4") says: "Step 4 is the first step that wants the DSP
  dependencies. [...] Agree the filter approach before writing code."

Meanwhile [`ARCH_PLAN.md` §4.3](ARCH_PLAN.md#4-dsp-pipeline-cpu-portable) ("Filtering (FIR/IIR)")
proposes a "hand-rolled FIR via rustfft (overlap-add / FFT-based fast convolution)" for the
decimation filter.

**The chain has to be staged, whatever the filter form.** Two constraints decide it:

- 2.048 MS/s ÷ 48 kHz is about 42.67, not an integer, so integer decimation alone cannot reach the
  audio rate.
- Wide FM cannot be brought down to 48 kHz before the discriminator. gqrx processes it at 240 kS/s
  and SDR++ uses a 250 kS/s IF; both use about 50 to 96 kS/s for narrow FM.

So the shape is: staged decimation to an IF rate per mode, channel filter, discriminator,
de-emphasis, then resampling the audio to 48 kHz. None of the programs checked in source uses a
single ~40× FIR. The FIR versus FFT question applies mainly to the channel filter at the IF rate,
where SDRangel uses an FFT filter and gqrx and SDR++ use FIRs.

| Program | Stages before the demodulator (2.048 MS/s figures worked out from the code, not run) |
|---|---|
| gqrx | Translating FIR (decimate by 2), polyphase arbitrary resampler to 96k (NFM) or 240k (WFM), band-pass channel filter |
| SDR++ | Mixer, power-of-two cascade of decimating FIRs, polyphase rational resampler to the IF rate, low-pass channel filter |
| SDRangel | Half-band cascade, then an interpolator/decimator and an FFT channel filter (order not confirmed) |
| CubicSDR | Polyphase filterbank channelizer above 500 kS/s, mixer, multi-stage resampler |
| rtl_fm | Integer decimation with a summing low-pass, or a cascade of 2:1 stages |

The cross-check with other projects is therefore partly done. Nothing here was measured on this
project's target hardware.

- [ ] Deviation per mode: WFM (±75 kHz for broadcast FM in both North America and Europe), NFM
      (±2.5 kHz to ±5 kHz).
      **Already partly committed in code:** `engine/src/device/synthetic.rs` documents
      `Station::deviation_hz` as "about 75 kHz for wide FM, 2.5 to 5 kHz for narrow", and
      `engine/tests/sources.rs` exercises 75 kHz and 5 kHz. The synthetic source is the test
      fixture for step 4, so the demodulator has to agree with it.
- [ ] Receive-filter widths per mode, and how they relate to the deviation.
- [ ] Channel raster and the tuning step size, and whether 25 kHz / 12.5 kHz channel-spacing labels
      appear in the UI or the filter is adjusted independently.
- [ ] The IF rate per mode, the decimation stages, and the audio resampling step.
- [ ] De-emphasis: a fixed regional default, or the user control already promised by
      [`MVP_PLAN.md`](MVP_PLAN.md) step 4.
- [ ] The filter form for each stage, including FIR versus FFT for the channel filter, with the
      operation count and latency. Update `ARCH_PLAN.md` §4.3 to match.

**The config layer has already picked some of these numbers.** `settings/src/lib.rs` and
`examples_config/` carry values that §16 above lists as open, so the decision is partly made and
only partly documented:

| Where | Value | What it implies |
|---|---|---|
| `settings/src/lib.rs` `demod_default_bandwidth_default` | `200_000` (Hz) | The default receive filter is 200 kHz — the broadcast-FM figure, not a narrow-FM one. |
| `examples_config/presets/fm_broadcast.toml` | `bandwidth = 200000`, `filter = 200000` | Same figure, in both the `bandwidth` and `filter` fields. |
| `examples_config/bookmarks.toml` (2 m handheld) | `bandwidth = 12500`, `filter = 12500` | Narrow FM: 12.5 kHz in both fields. |
| `settings/src/lib.rs` `demod_default_squelch_default` | `-60.0` (dB) | A squelch threshold, although squelch is "not yet" per `MVP_PLAN.md`. |
| `settings/src/lib.rs` `demod_de_emphasis_default` | `"50us"` | The European default. |

The narrow-FM bookmark had `filter = 125000`, a typo for 12.5 kHz, corrected on 2026-12-01.
Both examples now have the two fields equal.
The vocabulary still needs defining, because no document says how `bandwidth` and `filter` differ,
and `CONFIG_ARCH_DECISIONS.md` Decision 9 lists both in a preset. One usable definition, from SDR++:
`bandwidth` is the channel filter width, and the deviation is half of it.

Two further gaps in the same area:

- **`Bandwidth` is not a domain type yet.** `CLAUDE.md` §5.2 and §5.5 name `Bandwidth` as a
  `messages` type to add, and use it in the demod dispatch example
  (`DemodMode::FmNarrow => demod_fm(iq_slice, out_slice, Bandwidth::Narrow)`), but `messages` has
  no `Bandwidth` — only `DemodMode`, which is `FmWide`/`FmNarrow` and carries no width. `VfoSettings`
  has no bandwidth or filter field either, so a per-mode filter width has nowhere to live in the
  protocol. `CLAUDE.md` §3.2 is explicit that domain values are typed, not raw numbers; the config
  uses bare `f64` for all of these and nothing converts them yet.
- **The string-to-enum conversion does not exist.** `settings` stores `mode = "fm_w"`,
  `de_emphasis = "50us"` and the like as `String`; `messages` has `DemodMode` and `DeEmphasis`
  enums. No `From`/`FromStr` code bridges them, so it is worth writing once, deliberately.

**What other receivers use** (see "Survey sources"):

| Program | Narrow FM | Wide FM | De-emphasis | Tuning step |
|---|---|---|---|---|
| gqrx | Deviation 2.5k, 5k (default), 17k, 25k; filter ±2.5k, ±5k, ±10k | Deviation 75k; filter ±60k, ±80k, ±100k | NFM: selectable, 0 to 1000 µs, default 75 | 100 Hz click rounding, adjustable |
| SDR++ | Bandwidth 12.5k; deviation 6.25k | Bandwidth 150k | None, 22, 50, 75 µs; default none (NFM), 50 (WFM) | 2.5k (NFM), 100k (WFM), editable |
| SDRangel | RF 12.5k, audio 3k, deviation setting 5000 | RF 80k, or 180k in the broadcast plugin | Broadcast: 50 (default) or 75 µs | Not checked |
| CubicSDR | Bandwidth 12.5k | Bandwidth 200k | FM stereo: none, 10 to 75 µs; default 75 | Not checked |

gqrx's wide-FM stereo path hardcodes 50 µs; whether its de-emphasis setting also applies there was
not checked. For the 12.5 / 25 kHz label question, SDRangel has a channel-spacing table
(`plugins/channelrx/demodnfm/nfmdemodsettings.cpp`): spacing 12.5 kHz gives RF 11 kHz, audio 3 kHz,
deviation 2500 Hz; 25 kHz gives 16 kHz, 3 kHz, 5000 Hz. Its sources disagree on whether those
deviation values are peak or full, so check that before copying them.

**Suggested artifact:** a decision record, `docs/DEMOD_ARCH_DECISIONS.md`, covering the above. It
closes [`PRODUCT_SCOPE.md` §6.4](PRODUCT_SCOPE.md#6-decisions-to-close-before-implementation-or-release-claims)
and the `HANDOFF.md` "agree the filter approach" item at the same time.

## 17. Front-end corrections, and where they sit

**Decided 2026-12-02** in [DSP_ARCH_DECISIONS.md](DSP_ARCH_DECISIONS.md#front-end-corrections-2026-12-02):
DC blocker at capture, off by default, IQ imbalance deferred. The text below is the original analysis.

**Found:** 2026-12-01. **Blocks:** step 4 quality, step 6 display, step 4 and 6 ordering.

No document in this plan set mentions **DC offset** or **IQ imbalance** at all. PPM correction and
IQ correction appear only as deferred items ([`DSP_ARCH_DECISIONS.md`](DSP_ARCH_DECISIONS.md)
answers E and L). So this is not forgotten work — it is *unowned*: nothing in the plan owns the
question, and nothing says where the answer goes.

**The placement matters more than the features.** The fan-out is built
([`engine/src/fanout/mod.rs`](../engine/src/fanout/mod.rs)) and copies **raw** samples into one ring
per consumer. Corrections can go in two places:

- **At capture, before the fan-out** — one copy, every consumer benefits. The cost is that the
  correction runs on the capture thread, which the plan constrains to copy-only and never block.
- **Per consumer** — the demod chain can correct freely; the spectrum sink needs its own copy, and
  the spectrum display would show the uncorrected DC spike a RTL-SDR genuinely has.

That decision determines whether the spectrum shows a DC spike at centre frequency. Settle it before
steps 4 and 6, not between them.

**What other receivers do** (see "Survey sources"):

- The usual design is one switchable DC blocker on the raw stream, before it is split to the
  spectrum and the demodulators: gqrx, SDR++ and SDRangel all do this, and it is off by default
  (for SDRangel, checked for RTL-SDR). CubicSDR above 500 kS/s is the exception: it filters one
  channelizer channel and hides DC on the spectrum.
- gqrx records IQ *before* DC correction ("minimal pre-processing"), which matters for a later raw
  recorder.
- IQ imbalance correction is less common: gqrx (through gr-iqbalance) and SDRangel have it; none was
  found in SDR++ or CubicSDR. Deferring it is reasonable.
- Frequency error is a device setting. `rtlsdr_set_freq_correction` takes whole ppm and corrects
  both the tuner crystal and the sample clock, so it belongs on `Radio` (§18).

A single-pole IIR blocker is a few operations per sample with no allocation. That fits "never
block" but not "copy-only", so the real choice for a capture-side blocker is whether to relax
copy-only.

- [ ] DC offset: remove it, and where (capture or per consumer).
- [ ] IQ imbalance: whether it is corrected at all in the first version, and where.
- [ ] PPM correction: still deferred. When added, put it on the `Radio` trait as a device setting,
      unless there is a reason to differ from the programs surveyed.
- [ ] Whether a correction applies before or after the spectrum FFT, per consumer.

**The synthetic source cannot yet exercise any of this.** `engine/src/device/synthetic.rs` builds a
clean carrier — `carrier_phase` and `tone_phase`, scaled by 0.5, with no DC term, no I/Q imbalance
and no injected frequency error. So a correction added to the pipeline would have no test that
proves it works, and the step-4 acceptance test ("tests recover a synthetic tone at the right
frequency") would pass whether or not the correction is correct. Adding a DC offset, an imbalance
and a frequency error to `Station` — as optional fields, defaulting to zero — costs little and makes
the corrections testable without hardware. That is the natural home for this: the file source
(`engine/src/device/file.rs`) reads recorded samples and can carry real imperfections, but the
synthetic source is the one with known ground truth.

Note also that the synthetic source produces a *single* station at a known offset. It is the right
fixture for step 4, but it cannot produce the multi-signal, noisy, drifting capture that the
spectrum display and the sample-rate checks in §19 would need.

## 18. The device capability model

**Decided 2026-12-02** in [DSP_ARCH_DECISIONS.md](DSP_ARCH_DECISIONS.md#device-capabilities-2026-12-02):
one `capabilities()` call, a new `DeviceCapabilities` in `messages`, no RTL-SDR frequency ranges yet.
The text below is the original analysis; its claim that `librtlsdr` has no range query is now
confirmed from source.

**Found:** 2026-12-01. **Blocks:** the `Radio` trait's shape, before a second backend exists.

*Since 2026-12-05 the trait also reports the tuner filter's widths (R820T and R828D only) and sets
one, and the program offers a fixed list of sample rates. The rest of this section stands.*

`engine/src/device/mod.rs` — the `Radio` trait exposes `gains()` and setters, and nothing else. The
RTL-SDR backend (`engine/src/device/rtlsdr.rs`) reports a device count and the USB strings, and
nothing more: no tuner type, no frequency range, no set of valid sample rates.

But [`PRODUCT_SCOPE.md` §3.1](PRODUCT_SCOPE.md#31-rtl-sdr-and-frequency-coverage) promises that
"Where a backend exposes its frequency ranges, RustySDR should query and present those
capabilities", and §3.2 asks for "the exact values accepted by the selected backend". §3.1 also
distinguishes "tuner coverage, direct-sampling coverage, and any upconverter path" — three different
things that need three different queries, which the trait cannot express today.

Adding these to `Radio` is a breaking change to a trait that already has an FFI implementation plus
synthetic and file implementations. Cheap now, expensive once a second backend exists.

**What other receivers do** (see "Survey sources"): their RTL-SDR sources hardcode the sample-rate
list and take gain steps from the library. `librtlsdr` has no frequency-range query, as far as
this review knows (not checked by the survey), so ranges would come from a table keyed on tuner
type. The SoapySDR paths in CubicSDR and SDRangel do query ranges. So the model should allow both a
built-in per-tuner profile and queried values. SDR++'s RTL-SDR source also exposes direct sampling,
offset tuning and bias tee.

- [ ] What a backend reports: tuner type, tunable frequency range(s), valid sample rates, gain
      element names, whether it can transmit, whether it supports direct sampling.
- [ ] How `DeviceInfo` in `messages` grows to carry that, and whether it is a new type or an
      extension of the existing one.
- [ ] Where `set_ppm` lives when PPM correction is added (see §17).
- [ ] Whether the capability query is one call returning everything, or several narrow ones.

## 19. A measurement procedure for the acceptance criteria

**Decided 2026-12-02** in [DSP_ARCH_DECISIONS.md](DSP_ARCH_DECISIONS.md#measurement-procedure-2026-12-02)
for the MVP (A4, A3 and A6 still wait). The text below is the original analysis.

**Found:** 2026-12-01. **Blocks:** MVP step 8, and every claim in
[`PRODUCT_SCOPE.md`](PRODUCT_SCOPE.md).

[`PRODUCT_SCOPE.md` §6.8](PRODUCT_SCOPE.md#6-decisions-to-close-before-implementation-or-release-claims)
lists "named reference x86_64 machine(s), representative Linux X11/Wayland environments, audio
output device, controlled/shielded RF fixture, and test procedure for every proposed metric" as open.
MVP step 8 asks for "Processor use and a sustainable frame rate measured on each" without saying how
to measure them. The A-criteria (A1 ≤5 s to open, A2 ≥5 updates/s, A3 ≤15 s P95 scan) have no
procedure behind them.

Without a fixture and a method, step 8 produces anecdotes rather than the support record
[`PRODUCT_SCOPE.md` §2](PRODUCT_SCOPE.md#2-operating-system-and-architecture-support-contract)
asks for.

- [ ] The named reference machines, and what "the development machine" means in the record.
- [ ] The RF fixture: a controlled or conducted setup with a known signal at a known level, for A4
      and A7.
- [ ] The audio output configuration, for A5.
- [ ] The method for each metric: how CPU use is sampled, how the frame rate is counted, how a
      sample drop is counted, how a scan is timed.
- [ ] What a failed acceptance check means for the release — is it a blocker, or a documented
      limitation?

**Replay fixtures need metadata they do not have.** `engine/src/device/file.rs` replays "unsigned
8-bit I/Q pairs with no header", and takes the sample rate as a parameter at open time. A recording
therefore cannot say what rate it was made at, and replaying it at the wrong rate produces
plausible-looking but wrong audio and a wrong spectrum — silently. For a repeat-test fixture that
is a trap. This is the same problem [`ARCH_TODO.md` §14](#14-sample-file-format-and-metadata-for-iq-recording)
raises for the recording format; the fix could be a sidecar metadata file (the SigMF shape), or a
small header on the file itself. Recording is out of MVP scope, but the *fixture* format is a
step-4 and step-6 question, so it is worth deciding alongside the synthetic source's capabilities
(see §17) rather than after.

## 20. Inconsistencies between documents

**Closed 2026-12-02.** First-run flow marked post-MVP in `PRODUCT_SCOPE.md` §4; logging pulled
forward as `MVP_PLAN.md` step 3b; `GUI_PLAN.md` §12.3 items 8 to 11 settled; the config-format lines
in `ARCH_PLAN.md` §12.8 and `GUI_PLAN.md` item 12 were already closed by the master merge. The text
below is the original list.

**Found:** 2026-12-01. **Blocks:** nothing; these are one-line edits.

- **The first-run flow has no owner in the build order.**
  [`PRODUCT_SCOPE.md` §4](PRODUCT_SCOPE.md#4-first-run-path-live-rf-to-audible-audio) describes a
  five-step guided first run — welcome and region, connect one receiver, start conservatively, tune
  a signal, hear audio — and its first step asks for a region profile guessed from the OS locale.
  [`MVP_PLAN.md`](MVP_PLAN.md) step 7a is only "Window, start/stop, device picker, errors shown in
  plain words", so the welcome and region steps are unowned. §4 hedges its own scan step ("scanning
  is not in the MVP build plan today, so treat it as a convenience to add later"), but the region
  profile is not hedged the same way, and [`PRODUCT_SCOPE.md` §6.6](PRODUCT_SCOPE.md#6-decisions-to-close-before-implementation-or-release-claims)
  still lists regional profiles as an open decision. Either the welcome and region steps become a
  build-plan step, or §4 is marked as the post-MVP path.
  The config layer is already part-way there: `examples_config/bandplans/` holds `broadcast.toml`
  and `airband.toml`, but `BandPlanRange` carries only `label`, `center` and `span` — no mode and
  no default gain — so a plan cannot yet say "these frequencies are AM" the way a region profile
  is meant to.
- **Logging is deferred past the MVP.** [`MVP_PLAN.md`](MVP_PLAN.md) defers "the full NDJSON logging
  and runtime verbosity setup in [`LOGGING_PLAN.md`](LOGGING_PLAN.md)" — but "LLM-debuggable
  end-to-end" is the stated rationale for the whole architecture
  ([`ARCH_PLAN.md` §1](ARCH_PLAN.md#1-goal-and-guiding-principles), [`CLAUDE.md`](../CLAUDE.md) §10).
  The MVP is exactly when DSP bring-up needs it. Worth pulling the NDJSON layer forward rather than
  accepting the deferral.
- **[`GUI_PLAN.md` §12.3](GUI_PLAN.md#123-decisions-deferred) items 8 to 11 are undecided**, and steps 6
  and 7d need all four. The config layer has in fact already answered some of them, so the
  discrepancy is between the documents and the code, not purely open questions:
  - *Adaptive waterfall resolution/refresh* — `examples_config/config.toml` sets `fft_height = 256`
    (pixels) and `fft_rate` comes from `fft_rate = 30`. What is still open is the **policy** for
    adjusting them per backend, which is the part `GUI_PLAN.md` says to decide after measuring.
  - *Palette presets* — settled since 2026-12-15: ten presets (Blue to yellow, Heat, Grey, Green,
    Red, amber, green, Viridis, Turbo, Amber, Night red, Molten), with `color_map = "default"`
    naming the first. `GUI_PLAN.md` §8.3.4 and §12.3 item 10 record the decision.
  - *Scroll direction* and *spectrum-as-overlay versus a separate plot* — genuinely undecided, and
    nothing in the config speaks to either.
- **[`ARCH_PLAN.md` §12.8](ARCH_PLAN.md#12-open-questions-resolve-before-implementing) still lists "Config
  file format and location" as open**, and [`GUI_PLAN.md` §12.3](GUI_PLAN.md#123-decisions-deferred)
  item 12 repeats it. Both are settled by
  [`CONFIG_ARCH_DECISIONS.md`](CONFIG_ARCH_DECISIONS.md) (TOML, OS-conformant directory,
  `--config-dir` override). Close them by reference so nobody re-opens the question.

## 21. Not to be planned yet

**Found:** 2026-12-01. Recorded so §16 to §20 do not read as scope creep.

Per [`CLAUDE.md`](../CLAUDE.md) §3.9 (YAGNI), and because sections 1 to 15 already track them, the
following are deliberately **not** to be planned before the MVP ships:

- Recording and file formats (section 7, section 14) — the debug WAV path in
  [`AUDIO_PLAN.md`](AUDIO_PLAN.md) covers the diagnostic need.
- Plugin architecture and ABI versioning (section 12) — the static, one-module-per-demodulator layout in
  [`ARCH_PLAN.md`](ARCH_PLAN.md) §4.5 is the right first shape.
- Remote control and the WebSocket channel swap (section 8) — noted, not a goal
  ([`ARCH_PLAN.md` §12.9](ARCH_PLAN.md#12-open-questions-resolve-before-implementing)).
- Digital-mode decoders (section 5) — out of scope, but the fan-out point leaves room.
- Packaging and installers — deferred by [`MVP_PLAN.md`](MVP_PLAN.md).
- Band plans and the scanner as a first-class feature — settled for later in
  [`CONFIG_ARCH_DECISIONS.md` §7](CONFIG_ARCH_DECISIONS.md#7-presets-bookmarks-band-plans).

Nothing here blocks steps 4 to 8. Revisit only when a step above is finished and the relevant
section is closed.

## Survey sources

A subagent read these on 2026-12-01 from shallow clones, with search and partial reads; nothing was
built or run. **Not independently checked**; verify before relying on a detail. Findings from four
further helper agents never arrived and are not included.

| Repository | Commit | Commit date |
|---|---|---|
| [gqrx](https://github.com/gqrx-sdr/gqrx) | `5f5c9af` | 2026-11-23 |
| [SDR++](https://github.com/AlexandreRouma/SDRPlusPlus) | `bad387c` | 2026-11-18 |
| [SDRangel](https://github.com/f4exb/sdrangel) | `db0915f3` | 2026-12-01 |
| [CubicSDR](https://github.com/cjcliffe/CubicSDR) | `4d0a3e1` | 2026-11-24 |
| [rtl-sdr](https://github.com/osmocom/rtl-sdr) | `797f814` | 2026-08-12 |
| [gr-osmosdr](https://github.com/osmocom/gr-osmosdr) (osmocom) | `2f230c4` | 2026-08-23 |

rtl_fm was only partly read. SDR# was not read in source. **Not covered:** nrsc5, sigrok, inspiron,
rtl_power_fftw and GNU Radio's own filter code. Spectrum display, workflow features, operational
problems and benchmarking were not systematically researched.

---

## Bottom line

**Originally (before the 2026-12-01 update below), the biggest architectural blanks relative to
where the docs were then:**

1. Configuration/presets/sessions/persistence.
2. Keyboard-shortcut + input model.
3. Device-layer breadth + platform-driver realities.
4. DSP model choice — inline monolithic chain vs per-channel plugin vs flowgraph blocks.

The rest (demod breadth, rendering, recording, remote control, audio/AGC/squelch, frequency management, plugin ABI, build provisioning, sample metadata) are all things mature SDR projects have already had to own — worth scoping now rather than discovering during implementation.

---

**Update, 2026-12-01 (sections 16 to 21).** Of the four above, configuration (1) is answered by
[`CONFIG_ARCH_DECISIONS.md`](CONFIG_ARCH_DECISIONS.md) and the DSP model (4) by
[`DSP_ARCH_DECISIONS.md`](DSP_ARCH_DECISIONS.md); the keyboard model (2) is settled only in outline,
and device breadth (3) is still partly open (§18). What blocks the coming steps:

1. **Demodulation parameters and the decimation filter (§16).** Blocks step 4, which is next.
2. ~~**Front-end corrections and their placement (§17).**~~ Decided 2026-12-02.
3. ~~**The device capability model (§18).**~~ Decided 2026-12-02.
4. ~~**A measurement procedure for the acceptance criteria (§19).**~~ Decided 2026-12-02 for the MVP.

Plus the document fixes (§20, closed 2026-12-02) and an explicit "not now" list (§21).

**Suggested next artifact:** `docs/DEMOD_ARCH_DECISIONS.md` — one decision record for step 4's DSP
parameters and filter approach, closing [`PRODUCT_SCOPE.md` §6.4](PRODUCT_SCOPE.md#6-decisions-to-close-before-implementation-or-release-claims)
and the `HANDOFF.md` "agree the filter approach" item together.
