# Feature gaps against other SDR software

Written 2026-12-13. Answers one question: **what do the popular SDR receivers have that RustySDR
does not, yet?** It is a survey, not a plan. Nothing here is committed scope — [`PRODUCT_SCOPE.md`](./PRODUCT_SCOPE.md)
and [`MVP_PLAN.md`](./MVP_PLAN.md) still decide what gets built. Read this when picking the next
feature, not as a TODO list to work through in order.

The comparison set is SDR# (SDRSharp), SDR++, GQRX, SDRangel, HDSDR and SDRuno — the receivers a
new user is most likely to compare RustySDR against. Sources are listed at the end.

---

## 1. What RustySDR has today (the baseline)

Checked against the code, not against the plan docs, so the gap list below does not repeat anything
that already exists.

| Area | What is there |
|---|---|
| **Demodulation** | Wide FM with a stereo decoder and pilot/CNR blend, narrow FM, AM with envelope *and* synchronous detectors (full, upper, lower), USB/LSB with a fast/medium/slow AGC. Channel widths 1 kHz to 500 kHz. |
| **Audio** | Volume, de-emphasis (50/75 µs), tone control, high-pass and low-pass speech cuts, squelch with an optional "no squelch tail". |
| **Spectrum / waterfall** | Dynamic-FFT zoom, FFT sizes 256 to 32768, four windows, peak hold, frame averaging, waterfall history and new-rows-only colouring, colour maps, auto range, click-to-tune. Band-plan *config* exists (`bandplan`, `bandplan_enabled`). |
| **Recording** | Demodulated audio to WAV or FLAC, 8 to 48 kHz, mono or stereo, optional skip-silence. |
| **Scanning** | Range scan or channel-list scan (CSV import/export), stops on squelch. |
| **Radio control** | RTL-SDR: sample rate, tuner filter, gain and tuner/RTL AGC, ppm correction, direct sampling, bias tee, DC block, capture delay. |
| **State** | `config.toml` with comment-preserving writes, `[session]` restore, presets/bookmarks/band-plan **file schemas** in `settings/`. |
| **CLI** | `--tune`, `--start`, `--scan`, `--record`, `--mode`, `--width`, `--squelch`, `--synthetic`, `--probe-radio`, `--measure`, `--config-dir`. |

Two things worth knowing before reading the gaps:

- **There is no CW mode.** `messages::DemodMode` is `FmWide | FmNarrow | Am | SsbUpper | SsbLower`.
  `CLAUDE.md` mentions CW in the demodulator lists, and some plans assume a `Cw` variant, but no
  variant and no decoder exist. This doc treats CW as missing.
- **Bookmarks, presets and band plans are schema-only.** `settings/src/files.rs` can load and save
  `bookmarks.toml`, `presets/` and `bandplans/`, and `config.toml` names them — but nothing in
  `engine/` or `ui/` reads them. In practice there is no frequency memory and no band-plan overlay.

---

## 2. Gaps by category

### 2.1 Decoding and data — the largest gap

RustySDR decodes audio and nothing else. Every app in the comparison set decodes at least one data
format, and most decode several.

| Missing capability | Who has it | Notes |
|---|---|---|
| **RDS / RBDS** (PI, PS name, RadioText, PTY, AF, clock) | SDR# (native), SDR++, GQRX, SDRangel, SDRuno ([1], [2], [3], [4], [5]) | The most conspicuous omission: RustySDR's strongest mode is wide FM, and RDS is what a wide-FM listener expects on the window. |
| **CTCSS / DCS** decode and tone squelch | SDR# (plugin), SDRangel, SDRuno | Repeater work; also usable as a squelch condition. |
| **Digital voice** — DMR/MOTOTRBO, D-Star, YSF, NXDN, P25, dPMR, M17 | SDRangel (one DSD demod, auto protocol detect), SDR# (DSD/DSD+ plugins), SDR++ (community modules) | Large: needs a symbol/FEC layer, not a DSP block. |
| **Aviation / marine / paging** — ADS-B, AIS, ACARS, DSC, Navtex, POCSAG/FLEX | SDRangel, SDR# (plugins), SDR++ (`pager_decoder`) | Each is a self-contained consumer tapping the IQ stream. |
| **APRS / AX.25 packet** | SDRangel, GQRX (AFSK1200) | |
| **Broadcast digital** — DAB/DAB+, DRM, DVB-T/S | SDRangel (DVB-T/T2/S/S2, DAB), SDR++ (`dab_decoder`), SDR# (VDK plugins) | Out of reach without a big DSP addition. |
| **HF data modes** — FT8, WSPR, PSK31, RTTY | SDRangel natively; SDR#/SDR++ via rigctl to WSJT-X/fldigi | Mostly a matter of exposing rigctl (§2.8) rather than writing the decoders. |
| **Weather-satellite imagery** — NOAA APT, Meteor | SDR++ (`weather_sat_decoder`, `meteor_demodulator`), GQRX (APT mode), SDRangel (APT) | Popular weekend feature; needs image output, which RustySDR has no path for. |
| **Radiosondes, radio clocks, VOR/ILS, SSTV, ATV** | SDRangel, SDR++ (`kg_sstv_decoder`, `vor_receiver`, `ryfi_decoder`) | Breadth, not priority. |

### 2.2 Frequency management

| Missing capability | Who has it | Notes |
|---|---|---|
| **Usable bookmark / memory-channel list** — add, rename, recall, tags/groups, favourites, show-on-spectrum, import/export | SDR++ (JSON lists), GQRX (tagged CSV), SDR# (Frequency Manager + FMSuite groups), HDSDR (Eibi/HFCC/ham imports), SDRuno (memory banks with search/filter) ([2], [4], [5], [6]) | The file format already exists here; this is UI + command wiring, not new architecture. |
| **Band-plan overlay** drawn on spectrum/waterfall, editable per region | SDR++ (per-region, editable JSON), SDR# (band plan), SDRuno (band framing) | `bandplan` and `bandplan_enabled` are in `config.toml` and do nothing today. |
| **Applyable presets** (freq + mode + width + gain + squelch in one action) | SDR#, HDSDR (quicksaves/profiles), SDRuno (profiles) | Schema exists in `settings/`; not exposed. |
| **DX-cluster / spot integration** | GQRX (spot dialog tunes the radio) | Nice-to-have. |
| **Memory-bank scanning** (scan a saved list, lock out channels, hold time, save-on-hit) | SDRuno, SDR# FMSuite, SDRangel Frequency Scanner | Current scanner sweeps a range or a CSV list but has no memory banks or lockouts. |

### 2.3 Multiple VFOs and multiple channels

| Missing capability | Who has it | Notes |
|---|---|---|
| **More than one demodulator from one capture** | SDR++ (multi-VFO as a core feature), SDRuno (up to ~16 VRX, each with its own mode/filter/audio device), SDRangel ("any number of channels" per device set) ([3], [4], [5], [7]) | GQRX and HDSDR are single-VFO like RustySDR, so this is a differentiator, not table stakes. The architecture leaves room (fan-out is already one ring per consumer). |
| **Several devices open at once** | SDR++, SDRangel (multiple device sets, local/remote/UDP) | |
| **Per-VFO audio routing** (separate output devices, virtual cables, network sink) | SDR++, SDRuno, SDRangel (UDP audio) | |

### 2.4 Recording and replay

| Missing capability | Who has it | Notes |
|---|---|---|
| **Baseband IQ recording** (WAV, RF64 for >2 GiB, 8/16-bit PCM, 32-bit float) | SDR# (8/16-bit PCM, float), SDR++ (IQ WAV, 4 GB cap), GQRX (raw + SigMF), SDRangel (SigMF sink), SDRuno (IQ WAV) ([2], [4], [5], [7]) | RustySDR records **audio only**. It can *replay* a headerless `rtl_sdr` file (`engine/src/device/file.rs`) but cannot produce one. |
| **Recorded-file replay with seek and full-file waterfall** | SDR# (File Player), SDR++ (file as a source), SDRuno (play IQ while scanning several VRX) | The file source exists but has no seek/skip UI. |
| **Scheduled / timed / repeating recordings** | HDSDR (recording scheduler), SDRuno (calendar scheduler), SDR# (plugins) | |
| **Signal-triggered recording** ("record only when the squelch opens") | SDR# plugins, SDRuno scan-with-save | Skip-silence in the audio recorder is the nearest thing RustySDR has. |
| **Per-channel / IF-only / MPX recording** | SDR# (MPX output plugin, IF recorder) | Needed if RDS or external decoders are ever added. |

### 2.5 Spectrum and waterfall instrumentation

RustySDR's display is good; what it lacks is the *measurement* layer.

| Missing capability | Who has it | Notes |
|---|---|---|
| **Numeric level readout** — dBm-calibrated power, S-meter, SNR | SDR#, GQRX (dBFS/dBV/dBm/RBW and dBm/Hz scales), SDRangel (RBW/CF/SP, channel power), SDRuno (S-meter RMS/peak, PWR and SNR to CSV), HDSDR (S-meter) ([4], [5], [7], [8]) | There is no numeric level or S-meter anywhere in the window today. |
| **A/B measurement markers with delta** | GQRX, SDRangel (two markers, CSV export) | |
| **Quality metrics** — SNR, THD, SINAD, SFDR | SDRangel | |
| **Plot modes** — filled, average, histogram, min-hold, true max-hold trace | GQRX (Avg/Fill/Histogram, peak-hold, min-hold), SDRangel (histogram, max-hold), SDR# (attack/decay averaging, FFT peak-hold plugin) | RustySDR has peak hold *seconds* and frame averaging, not the trace/mode family. |
| **3D spectrogram** | SDRangel | |
| **Auxiliary spectra** — audio (AF) spectrum, FM MPX view, IF zoom | SDR# (Zoom FFT, MPX and audio views), HDSDR (AF spectrum and cepstrum) | |
| **Waterfall time markers and clickable bookmarks on the waterfall** | SDR# (time markers), SDR++ (bookmark markers) | |
| **User-controlled RBW / fixed-FFT zoom with pan** | GQRX (up to 4M FFT), SDR++, SDR# | RustySDR's zoom model is dynamic FFT (`zoom_model = "dynamic_fft"`). |

### 2.6 Audio DSP depth

| Missing capability | Who has it | Notes |
|---|---|---|
| **Noise reduction** (spectral NR, profile-based NR, NN-based NR) | SDR# (IF/AF NR profiles, NINR with voice detection), SDR++ (IF NR with APT/voice/narrowband profiles), SDRangel (VST3/EQ denoiser) ([2], [4], [7]) | RustySDR has spectral noise reduction for NFM, AM and SSB, and an optional neural method (DPDFNet, downloaded on request; too heavy for a Raspberry Pi 4; see [`NEURAL_NR_PLAN.md`](./NEURAL_NR_PLAN.md)). No profile-based NR; see [`NOISE_REDUCTION_RESEARCH.md`](./NOISE_REDUCTION_RESEARCH.md). |
| **Impulse noise blanker** (IF and AF) | SDR#, SDR++, HDSDR, SDRuno | |
| **Notch filters** — automatic carrier notch, plus a bank of manual notches | HDSDR (auto + 10 manual), SDR#, SDRuno (4 notches) | The only "notch" here is the fixed 30 Hz DC blocker. |
| **Level audio AGC with hang/decay/slope, on all modes** | SDR#, SDRuno (fast/med/slow), SDR++ (per-mode attack/decay, carrier AGC) | RustySDR's AGC is SSB-only (`AgcSpeed`); AM/FM/CW have none. |
| **Audio equaliser / VST3 plugin hosting** | SDRangel | |
| **Richer squelch** — noise squelch, auto-squelch, CTCSS-gated | GQRX (auto-squelch), SDR#, SDRuno | Current squelch is level-only. |
| **Co-channel canceller / micro-tuner** | SDR# (AM and FM variants) ([9]) | Differentiator; not a realistic early target. |
| **CW mode** — CW-L/CW-U with pitch offset, BFO shift, CW peak/zap | SDR#, GQRX, HDSDR (CW zap/peak/despreading), SDRuno (CW peak, CWAFC) | Missing entirely here (see §1). |

### 2.7 Device support and network sources

| Missing capability | Who has it | Notes |
|---|---|---|
| **Other radios** — Airspy/Airspy HF+, SDRplay, HackRF, LimeSDR, PlutoSDR, BladeRF, USRP, Funcube, Perseus, RFSpace, KiwiSDR | All of them, to varying degrees ([1], [4], [5], [7]) | RustySDR is RTL-SDR-only. **One SoapySDR backend would cover most of the list.** |
| **Network input** — `rtl_tcp`, SpyServer, SDR++ server, SoapyRemote | SDR# (SpyServer, rtl_tcp), SDR++ (SpyServer client, own server), GQRX (rtl_tcp), SDRangel (local/remote/UDP, KiwiSDR) | No network path in or out today. |
| **Headless / server operation** | SDR++ (`--server`, runs on a Pi), SDRangel (`sdrangelsrv`, Docker/ARM) | RustySDR always opens a window. |

### 2.8 Remote control, automation, interoperability

| Missing capability | Who has it | Notes |
|---|---|---|
| **rigctl / rigctld CAT server** (tune from WSJT-X, fldigi, Gpredict) | GQRX, SDR++ (`rigctl_server`), SDRangel, HDSDR (CAT/OmniRig), SDRuno (CAT/OmniRig) ([4], [5], [6]) | Cheapest way to interoperate with the whole HF digital ecosystem. |
| **REST / Web API and web client** | SDRangel (Swagger + SDRangelcli) ([7]) | |
| **Satellite Doppler tracking and rotator control** | SDR# (Gpredict/DDE), SDRangel (satellite tracker + GS-232/SPID/rotctld), SDR++ (rigctl + gpredict) | |
| **Runtime IPC / remote start-stop** | SDR#, SDRangel, SDR++ | RustySDR's only control surface is launch-time CLI flags. |

### 2.9 Extensibility

| Missing capability | Who has it | Notes |
|---|---|---|
| **Plugin / module architecture** where decoders are separate binaries | SDR# (large plugin ecosystem), SDR++ (decoders are modules), SDRangel (channel Rx/Tx plugins) ([3], [7]) | Deliberately not built here (`CLAUDE.md` §3.9, YAGNI). The cost is that every new decoder must live in-tree. |

### 2.10 Transmission

| Missing capability | Who has it | Notes |
|---|---|---|
| **TX / modulator chains** (SSB, AM, FM, CW, DATV, paging, M17, …) | SDRangel (full modulator set), HDSDR (experimental TX) ([7], [8]) | Almost certainly out of scope for a receiver, listed only for completeness. |

---

## 3. Where the gaps are cheapest to close

Ordered by value per unit of work, given what already exists in the tree:

1. **RDS on wide FM.** A user-visible, self-contained decoder on the existing FM chain. Every
   competitor has it; it is the natural next demodulator-side feature.
2. **Wire up bookmarks, presets and the band-plan overlay.** The file formats and loaders already
   exist in `settings/`; this is a `Command`/`State` pair, a panel section and a canvas draw — no new
   architecture.
3. **IQ recording alongside the existing audio recorder.** The fan-out already offers a tap, the
   device layer already *reads* raw files, and the writer thread pattern exists in
   `engine/src/recorder/`.
4. **One noise-reduction stage and a level AGC.** Small DSP blocks, both measurable on the target
   hardware with `--measure`.
5. **CW mode.** Small: a BFO/offset filter and a beat detector on the SSB path, plus a `DemodMode`
   variant.
6. **SoapySDR backend.** One `Radio` implementation, most of the device list at once. Worth doing
   only after the RTL-SDR path and the target-hardware measurements are settled.
7. **rigctl server.** Broad interoperability for a modest amount of code.

## 4. Deliberately out of scope (for now)

- Digital-voice and broadcast-digital decoders (DMR, D-Star, P25, DAB, DVB) — a symbol/FEC layer, not
  a block.
- Multi-VFO — a real change to the controller, the fan-out consumers and the UI; not MVP.
- TX.
- Plugin architecture — contradicts the YAGNI rule in `CLAUDE.md` §3.9 until contributors need it.

## 5. Sources

- SDR# / Airspy downloads — https://airspy.com/download/
- SDRSharp Users Guide (rtl-sdr.com) — https://www.rtl-sdr.com/sdrsharp-users-guide/
- List of SDRSharp plugins — https://www.rtl-sdr.com/sdrsharp-plugins/
- SDR# co-channel canceller and micro tuner — https://www.rtl-sdr.com/sdr-co-channel-canceller-and-micro-tuner-updates/
- Frequency Manager Suite user guide — https://www.freqmgrsuite.com/p/frequency-manager-scanner-users-guide.html
- SDR++ README — https://github.com/AlexandreRouma/SDRPlusPlus
- SDR++ User Guide (PDF) — https://www.sdrpp.org/manual.pdf
- SDR++ decoder and misc modules — https://github.com/AlexandreRouma/SDRPlusPlus/tree/master/decoder_modules
- Gqrx homepage — https://www.gqrx.dk/
- gqrx README — https://github.com/gqrx-sdr/gqrx
- gqrx remote control — https://github.com/gqrx-sdr/gqrx/blob/master/resources/remote-control.txt
- SDRangel — https://www.sdrangel.org/
- SDRangel channel Rx plugins — https://github.com/f4exb/sdrangel/wiki/Channel-Rx-plugins
- SDRangel DSD demodulator — https://github.com/f4exb/sdrangel/blob/master/plugins/channelrx/demoddsd/readme.md
- SDRangel server / REST API — https://github.com/f4exb/sdrangel/wiki/SDRangel-server
- HDSDR homepage — https://www.hdsdr.de/
- HDSDR FAQ — https://www.hdsdr.de/faq.html
- SDRplay SDRuno User Manual v1.42 — https://sdrplay.com/wp-content/uploads/2026/04/SDRplay_SDRuno_User_Manual.pdf

*Companion to [`PRODUCT_SCOPE.md`](./PRODUCT_SCOPE.md), [`MVP_PLAN.md`](./MVP_PLAN.md) and
[`ARCH_TODO.md`](./ARCH_TODO.md). Not a commitment: update it when the comparison set or the
feature set changes, and delete items as they get built.*
