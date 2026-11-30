# Architecture TODO — pieces to consider before building

From: research across SDR projects (SDR++, SDRangel, CubicSDR, Gqrx, OpenWebRX, SDR++ CE, SwissKnifeEdition, AI-SDR) + existing RustySDR docs.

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
- [ ] Drag-tune vs click-to-tune vs type-to-tune.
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

## Bottom line

Biggest architectural blanks relative to where the docs are today:

1. Configuration/presets/sessions/persistence.
2. Keyboard-shortcut + input model.
3. Device-layer breadth + platform-driver realities.
4. DSP model choice — inline monolithic chain vs per-channel plugin vs flowgraph blocks.

The rest (demod breadth, rendering, recording, remote control, audio/AGC/squelch, frequency management, plugin ABI, build provisioning, sample metadata) are all things mature SDR projects have already had to own — worth scoping now rather than discovering during implementation.
