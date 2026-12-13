# Configuration, presets, sessions, persistence — decisions (Part 1)

Durable record of the architecture decisions for config/persistence. These are settled; implementation should follow them.

Open questions list: [ARCH_TODO.md §1](ARCH_TODO.md#1-configuration-presets-sessions-persistence).

## 1. Storage location & file architecture

**Decision 1 — Where does config live on each platform?**
OS-conformant locations (the standard, makes backups predictable):

| Platform | Config location | Notes |
|---|---|---|
| Linux | `~/.config/RustySDR/` (XDG) | Saved tuning is in `config.toml` (`[session]`); `~/.local/state/RustySDR/` is not used |
| Windows | `%APPDATA%\RustySDR\` | Roaming, OS-conformant |
| macOS | `~/Library/Application Support/RustySDR/` | Conventional macOS app location |

**Decision 2 — One config file, or many?**
Single monolithic file for the *main* config (`config.toml`). Presets, bookmarks, and band plans are separate files (see §5).

**Decision 3 — Portable + OS-conformant?**
Yes — support both. Default = OS-conformant. Override via CLI flag and/or env var.

- **Default (OS-conformant):** Linux `~/.config/RustySDR/`, Windows `%APPDATA%\RustySDR\`, macOS `~/Library/Application Support/RustySDR/`.
- **Override:** `--config-dir <path>` CLI flag and/or `RUSTYSDR_CONFIG_DIR` env var, pointing at a portable directory (e.g. a thumbdrive or a folder next to the executable).
- The portable location is discovered as: explicit override first, then (optionally) a directory next to the executable, then the OS-conformant default.
- Document the override in the README / help text.

## 2. Format

**Decision 4 — Format:** TOML.

- Good human-editability, comments, clean tables/arrays-of-tables for device lists and bookmark lists.
- Document that special attention should be paid to maximise human readability: well-commented, well-grouped, consistent naming, examples in comments.
- No binary BLOB for the primary config (keep it human-editable). A "session export" feature, if ever added, can use a separate serialised snapshot + Base-64 export path later.

## 3. Schema / validation

**Decision 5 — Schema/validation:** Schema-less.

- Load it; if it parses, use it.
- Tolerate unknown keys gracefully (forward-compatible additive changes).
- At minimum: document the expected keys clearly (this file + inline comments in `config.toml`).

## 4. Versioning & migration

**Decision 14 — Version the config; maintain migration code like database ORMs do.**

- Add a version field to the main config (e.g. `[meta] version = 1`).
- On load, check the version; if an older version is loaded, run migration code to bring it up to the current version.
- Migration code is written per-version-transition (like an ORM: each migration knows how to rewrite the old shape into the new shape).
- Schema-less loading (tolerate unknown keys) is the fallback for additive changes that don't need a migration.
- Document the version transitions somewhere (this file, or a `config-migrations/` note).

## 5. Defaults layering

**Decision 16 — How defaults, config, and overrides layer (highest priority to lowest):**

```
Command-line args  >  Environment variables  >  User config file(s)  >  System-wide config  >  Built-in defaults
```

- Built-in defaults are shipped with the app.
- First launch (no user config) produces a config from the user's choices (the device-selection dialog) — Gqrx model.
- CLI args for one-off overrides (`--config-dir`, plus any future per-setting CLI overrides).
- Env vars for deployment/CI overrides.
- System-wide config (read-only dir, e.g. `/etc/RustySDR/` on Linux) if/when an admin wants to set defaults for a deployment — optional now, designed in so it can be added later.

## 6. Config/state/preset/session taxonomy (what is which)

**Decision 6 — Explicitly define which of these is which:**

| Artefact | Config (persisted settings) | Session state (persisted or ephemeral) | Named preset | Output/data |
|---|---|---|---|---|
| Device selection + sample rate + gain range | Config | — | Possibly (as part of a profile preset) | — |
| Current tuned frequency | `[session]`, written by the program (since 2026-12-05) | Saved | Part of a tuning preset if named | — |
| Demod mode / filter / squelch as currently set | `[session]`, written by the program (since 2026-12-05) | Saved | Part of a tuning preset if named | — |
| Automatic gain switches | `[session]`, written by the program (since 2026-12-05) | Saved | — | — |
| Noise blanker state | — | Ephemeral | — | — |
| UI theme, FFT size, waterfall colors | Config | — | — | — |
| Window geometry / panel layout | Config (validated on restore; never written back when bad) | — | — | — |
| Band plan selection | Config | — | Named artefact (the band plan itself is named) | — |
| Frequency bookmarks | Config (named) | — | Named artefacts | — |
| Recording filename template, min-duration, output folder | Config | — | — | — |
| In-progress recording (WAV file) | — | — | — | Output/data |
| Active module instances + their connections | Config (which modules are enabled) + State (current pipeline) | Depends on model | — | — |

### Session-restore model

**Decision 7 — Session restore:** Hybrid — persist *some* UI state, not full radio state.

- **Persist as config:** window geometry / panel layout (validated on restore), and the usual user settings (device, band plan, FFT size, theme, gain/demod defaults, bookmarks, recording config).
- **Overturned in part by the user on 2026-12-05** (answers CL and CM in [`DSP_ARCH_DECISIONS.md`](DSP_ARCH_DECISIONS.md#saving-what-was-tuned-2026-12-05)): the tuned frequency and center, mode and width, de-emphasis, gain and automatic gains, DC removal, volume, mute and squelch are saved as they change, in the `[session]` table of `config.toml`, and restored at start.
- The active module pipeline remains ephemeral. Before 2026-12-05 so was everything above.

### Window geometry

**Decision 17 — Persist window geometry and panel layout?** Yes (the default; users expect it). Persist as config.

**Decision 18 — How to handle geometry restoration failures?** Don't persist bad geometry as a setting. On restore, validate against the current monitor setup (on-screen, on an existing monitor); if the saved position is off-screen or on a missing monitor, fall back to centering on the primary monitor. Never write a bad value back.

## 7. Presets, bookmarks, band plans

### Presets

**Decision 8 — What is a "preset"?** Separate named artefacts.

**Decision 9 — What does a preset/bookmark carry?** Frequency + demod mode + bandwidth + gain + filter + squelch (a full tuning preset).

*Amended 2026-11-30:* a preset describes one VFO and is applied to the active VFO. Gain belongs to the device and so affects every VFO; it is therefore optional in a preset.

**Decision 6 (sub-answer) — Where are presets stored?** Separate files (one per preset), e.g. `presets/<name>.toml`. Each preset is independently named and loaded by name.

- Presets are opt-in / created-on-demand; the app doesn't need a preset to function.
- A preset is a named snapshot you can recall; it is distinct from the main config and from bookmarks.

### Bookmarks

**Decision 11 — Bookmarks:** Single user-owned bookmark list (Gqrx's `bookmarks.csv` model — simple, works for a single-user desktop app). A bookmark is recalled into the active VFO (see Decision 20).

- Stored as a separate file: `bookmarks.toml` (TOML, consistent with the main config) — or `.json` if preferred. TOML recommended for consistency.
- Editable in-app (live-editable — see §8).
- One list, owned by the user; no tiers (single-user desktop app).

### Band plans

**Decision 10 — Band plans:** Shipped/common band plans in separate files, one per band plan, in a `bandplans/` directory. User selects from shipped band plans in the main config. The user can modify a shipped band plan or add their own (new file in `bandplans/`).

- One file per band plan (`bandplans/<name>.toml`), so they're independently editable, shareable, and clearly distinct from bookmarks.
- Editable in-app / or by hand; live-editable for bookmark-like entries; structural band plan file changes may need a reconnect/restart (be explicit).
- The main config holds a *reference* to the active band plan (by name, matching a file in `bandplans/`).

## 8. Live-edit vs restart

**Decision 12 — Does changing band plans / bookmarks require a restart?** No — live-editable. Bookmarks are editable in-app without restart. Band plan *file* changes (adding a new band plan file, rewriting a band plan file) may need a reconnect/restart — be explicit about which changes are live and which need a reconnect.

## 9. Remote control boundary

**Decision 13 — Remote control (if exposed, TCP/rigctl-style):** Remote control changes runtime state only; the config file holds the settings; the user must explicitly save to config.

- A remote-control frequency change (e.g. `F <freq>`) takes effect immediately but does **not** write to `config.toml`.
- Remote control is single-user. Commands act on the active VFO unless one is named.
- Config changes require an explicit "save current state as config/preset" operation (GUI button, or a future remote-command affordance).
- This matches Gqrx: remote control (`F`) sets frequency immediately but doesn't write `default.conf`; the config and the live state are separate.

## 10. Reset affordance

**Decision 15 — Reset-to-defaults:** UI button (with confirmation).

- Clear about what it resets: "reset configuration" vs "reset session state" vs "reset everything including bookmarks."
- A CLI flag (`--reset-config` or similar) as a power-user/developer affordance is a good addition, but the UI button is the primary affordance.

## 11. Multi-device / server (out of scope for now)

**Decision 20 — Device model** *(amended 2026-11-30; previously "one device, one active profile, no slices")*: one device and one active profile at a time. The MVP has one VFO. Several VFOs come later, all inside that device's captured bandwidth.

- **Device settings** (center frequency, sample rate, gain, PPM) are kept apart from **VFO settings** (frequency, mode, bandwidth, squelch, volume).
- Each VFO has an ID from the start, and one VFO is the active one.
- Which VFOs exist is live state and is not saved (Decision 7).
- A VFO tuned outside the captured bandwidth moves the centre (one VFO; DSP_ARCH_DECISIONS.md,
  "Step 7b decisions"). Still open for several VFOs.
- Details: [DSP_ARCH_DECISIONS.md](DSP_ARCH_DECISIONS.md#multiple-vfos).

**Decision 22 — Server / user admin:** No server for now.

## 12. File layout (concrete)

Given the above, the on-disk layout under the config directory is:

```
$RUSTYSDR_CONFIG_DIR/
├── config.toml            # main config (single monolithic file)
├── bookmarks.toml         # single user-owned bookmark list (separate file)
├── bandplans/             # one file per band plan
│   ├── broadcast.toml
│   ├── airband.toml
│   ├── ham_2m.toml
│   └── ...                # user can add/modify
└── presets/                # one file per named preset (opt-in / on-demand)
    └── <name>.toml
```

- `config.toml` holds: device config, sample rate, gain defaults, band plan selection (by name → `bandplans/<name>.toml`), FFT size, theme, demod defaults, recording config (folder, template, min-duration), window geometry (persisted, validated), `[meta] version`.
- `bookmarks.toml` holds the user's bookmark list (frequency + name + optional metadata).
- `bandplans/<name>.toml` holds one band plan (frequency ranges, ideally with source attribution in comments since TOML supports comments).
- `presets/<name>.toml` holds one named tuning preset (frequency + demod mode + bandwidth + optional gain + filter + squelch).

## 13. Concrete `config.toml` skeleton (embodies the decisions)

An example that demonstrates the TOML readability goal (comments, grouping, examples):

```toml
# ============================================================================
# RustySDR — main configuration
# ============================================================================
# Location: $RUSTYSDR_CONFIG_DIR/config.toml
#   Default (OS-conformant):
#     Linux:   ~/.config/RustySDR/
#     Windows: %APPDATA%\RustySDR\
#     macOS:   ~/Library/Application Support/RustySDR/
#   Override: --config-dir <path>  or  RUSTYSDR_CONFIG_DIR env var
#   (portable install: a directory next to the executable, or any dir you point at)
#
# Format: TOML. Human-readable by design — comments, grouping, examples below.
# Versioning: [meta] version is checked on load; migration code rewrites older
#   versions up to the current one (like a database ORM). Unknown keys are
#   tolerated (schema-less, forward-compatible).
# ============================================================================

# ---------------------------------------------------------------------------
# Top-level keys. TOML requires these to come BEFORE the first [section]
# header; placed lower they would belong to that section and be ignored.
# ---------------------------------------------------------------------------
# Active band plan: resolves to bandplans/<name>.toml (one file per plan).
# Edit the files in bandplans/ or add your own; this selects which is active.
bandplan = "broadcast"
bandplan_enabled = true   # show the band plan overlay on the waterfall

# Single user-owned bookmark list (separate file).
bookmarks_file = "bookmarks.toml"

# Directory of named presets, one file per preset (created on demand).
# Each preset: { freq, mode, bandwidth, gain, filter, squelch }.
# gain is optional: it applies to the whole device.
presets_dir = "presets"

[meta]
version = 1

# ---------------------------------------------------------------------------
# Device — which SDR device + its static configuration
# ---------------------------------------------------------------------------
[device]
# Ordered by preference; first available is used.
# Each entry is tried in order until one opens.
devices = [
  # { type = "rtlsdr",  serial = "<serial-or-empty>", sample_rate = 2048000, ... }
  # { type = "hackrf",  serial = "",                sample_rate = 20000000, ... }
  # { type = "soapysdr", driver = "<soapysdr-driver-name-or-empty>", ... }
]

# Default device type when the user hasn't picked one yet (built-in default).
default_device_type = "rtlsdr"

# Sample rate (Hz) — device-specific; also a built-in default if not set per-device.
sample_rate = 2048000

# The tuner's filter width (Hz); 0 lets it follow the sample rate.
tuner_bandwidth = 0

# Run this far behind the radio (milliseconds, 50 to 5000), to ride out gaps in supply; 0 is none.
capture_delay_ms = 0

# Gain stage defaults (dB). The gain in use is saved in [session].
# device_gain_dB: gain applied on the device itself (RF-ish).
# channel_gain_dB: gain applied on the channel / DSP side.
device_gain_dB = 20.0
channel_gain_dB = 0.0

# ---------------------------------------------------------------------------
# Spectrum / waterfall — visual defaults (config = user prefs)
# ---------------------------------------------------------------------------
[spectrum]
fft_size = 2048          # number of bins (256..8192 common range)
fft_rate = 30            # FFT updates per second
fft_window = "hann"      # hann | hamming | blackman | bartlett
fft_height = 256         # pixels
peak_hold = 3            # seconds (0 = off)
spectrum_averaging = 5   # frames (0 = off)
waterfall_history = 200  # lines of history to keep (0 = continuous scroll)
waterfall_new_rows_only = false  # true: color only the new waterfall rows
color_map = "default"    # name of the color map preset
auto_range = true        # the dB scale follows the noise; if false, the two below
floor_db = -90.0
range_db = 60.0

# Zoom model: dynamic FFT (no fixed-FFT aliasing) is the default; if you ever
# add a fixed-FFT path, mark it clearly.
zoom_model = "dynamic_fft"

# ---------------------------------------------------------------------------
# Demod / audio — defaults (config = user prefs; what was left is in [session])
# ---------------------------------------------------------------------------
[demod]
# Default demod mode when a new VFO/preset is opened (built-in default):
# fm_w | fm_n | am | usb | lsb.
default_mode = "fm_w"

# Default channel width (Hz). Wideband FM uses about 200_000; narrowband FM uses
# 12_500 or 25_000, or a width the user chooses. See DSP_ARCH_DECISIONS.md,
# "Step 4 parameters".
default_bandwidth = 200_000

# Default squelch threshold (dB). The one in use is saved in [session].
default_squelch = -60.0

# De-emphasis (FM broadcast). None | 50us | 75us
de_emphasis = "50us"

# Audio output device name (config = user pref; live routing is session state).
# Empty = system default.
audio_output_device = ""

# Audio volume (0..1). The one in use is saved in [session].
default_volume = 0.8

# Audio routing default: which sink / output the default VFO uses.
audio_output = "default"

# ---------------------------------------------------------------------------
# Recording — config (destination / template), NOT output
# ---------------------------------------------------------------------------
[recording]
# Where recordings go (absolute or relative to config dir). NOT config dir.
folder = "recordings"

# Audio format ("flac" or "wav"), sample rate (8000, 16000, 22050, 44100 or 48000), stereo, and
# whether to pause while the squelch is shut. All four are set from the Recording panel.
format = "flac"
sample_rate = 48000
stereo = true
skip_silence = false
# FLAC only: how hard the encoder works, 0 (quickest, largest file) to 8 (slowest, smallest).
flac_level = 5

# UNUSED (built differently, answers DS to DV): files are named
# YYYY-MM-DD_HH-MM-SS_<frequency>MHz.<ext>. `template`, `min_duration` and `seq_width` are read
# but ignored.
# Filename template. Tokens: {date}, {time}, {freq}, {mode}, {seq}
# Example output: 2026-12-01_14-30-00_109000000_fm_w_001.wav
template = "{date}_{time}_{freq}_{mode}_{seq}"

# Minimum recording duration (seconds). Recordings shorter than this are dropped.
min_duration = 2.0

# Sequence width (digits).
seq_width = 3

# ---------------------------------------------------------------
# Live recording state (NOT config):
#   - in-progress recording samples  -> output (WAV file on disk)
#   - "recording active now"         -> session state (runtime only)
#   - remote-triggered start/stop    -> runtime control (does not persist)
# ---------------------------------------------------------------

# ---------------------------------------------------------------------------
# UI — window geometry (persisted, validated) + theme
# ---------------------------------------------------------------------------
[ui]
theme = "dark"        # dark | light
show_menu = true
show_waterfall = true
fullscreen = false
maximized = false

# Window geometry. Persisted as config, but VALIDATED on restore:
#   - If the saved position is off-screen or on a missing monitor ->
#     fall back to centering on the primary monitor.
#   - Bad geometry is NEVER written back as the saved value.
#   - Cross-machine exports: geometry is likely wrong; warn the user.
geometry = { x = 100, y = 100, width = 1280, height = 720 }

# The side panel of settings.
panel_shown = true
panel_on_right = false
panel_width = 300        # logical pixels
plot_percent = 33        # the spectrum's share of the height; drag the axis strip to change
folded_sections = []     # any of "radio", "receiver", "audio", "display", "diagnostics"

# ---------------------------------------------------------------------------
# How the receiver was left — written by the program, restored at start
# ---------------------------------------------------------------------------
# Anything missing starts from the values above. Delete a line, or the whole
# table, to go back to them. `--tune` overrides the saved frequency.
# [session]
# frequency_hz = 101500000
# center_hz = 101244000
# mode = "fm_w"            # fm_w | fm_n | am | usb | lsb
# wide_width_hz = 200000
# narrow_width_hz = 12500
# am_width_hz = 10000
# am_detector = "envelope"   # envelope | sync | sync_upper | sync_lower
# The tone control, one for each mode; db is -12 to 12.
# tone_am = { on = true, db = 6 }
# tone_fm_n = { on = false, db = 0 }
# tone_fm_w = { on = false, db = 0 }
# tone_usb = { on = false, db = 0 }
# tone_lsb = { on = false, db = 0 }
# Noise reduction: on, and the most noise is turned down by, 6 to 24 dB.
# nr_fm_n = { on = true, db = 12 }                           # also nr_am, nr_usb, nr_lsb
# Wide FM's stereo: "mono", "stereo" or "auto", and the signal quality in dB (12 to 35) at which
# automatic stereo is complete.
# stereo = "auto"
# stereo_threshold_db = 22
# The audio cuts, one for each mode: a high-pass at 300 Hz and a low-pass at 3 kHz.
# cut_fm_n = { high_pass = true, low_pass = false }   # also cut_fm_w, cut_am, cut_usb, cut_lsb
# The zero-tail squelch, one for each mode; hold_ms is 50 to 5000, margin_ms 0 to 100.
# tail_fm_n = { on = true, hold_ms = 250, margin_ms = 3 }    # also tail_fm_w, tail_am
# tail_usb = { on = false, hold_ms = 1000, margin_ms = 10 }  # also tail_lsb
# ssb_width_hz = 2700   # the audio's width; upper and lower share it
# ssb_agc = "medium"    # fast | medium | slow
# de_emphasis = "50us"     # off | 50us | 75us
# gain_db = 28.0           # used while tuner_agc is false
# tuner_agc = true
# rtl_agc = false
# dc_block = false
# squelch_on = false
# squelch_db = -60.0
# volume = 0.8
# muted = false

# ---------------------------------------------------------------------------
# Remote control (if enabled) — config; live changes are runtime only
# ---------------------------------------------------------------------------
[remote_control]
enabled = false
port = 7356
# bind_address = "127.0.0.1"   # default: localhost-only

# Remote control changes (frequency, demod, squelch, gain) update RUNTIME state
# only. They do NOT write to config.toml. To persist, use an explicit
# "save current state as config/preset" operation.
# (Not built. The window saves [session] from what the receiver reports, so remote
# control would have to be kept out of that.)

# ---------------------------------------------------------------------------
# System-wide config (optional, layered below user config)
# ---------------------------------------------------------------------------
# On Linux, a read-only system-wide config dir can sit at /etc/RustySDR/ and
# provide defaults that the user config overrides. Not required now; layered in
# so it can be added later without changing the key model.
#
# Override order (highest -> lowest):
#   CLI args > env vars > user config.toml > system-wide config > built-in defaults
```

## 14. Migration approach (concrete note)

- `config.toml` carries `[meta] version`.
- On load, if `version < current`, run the migration chain to bring it up.
- Each migration is a function: `config_v1_to_v2(config) -> config`, etc.
- Additive changes (new optional keys) don't need a migration — they're tolerated schema-less.
- Structural changes (renamed/removed/re-typed keys) need a migration.
- Keep a short changelog of version transitions (e.g. in `docs/config-migrations.md` or at the bottom of this file).

## 15. Open questions / edge cases to resolve in implementation

- Exact TOML shape of a bookmark entry (just `{ freq, name }` or `{ freq, name, mode, bandwidth, gain, filter, squelch }`?). Decision 9 says a *preset* carries the full tuning set; a *bookmark* might carry just frequency + name, with the option to attach tuning. Decide which.
- Exact TOML shape of a band plan entry (frequency ranges + labels + source attribution in comments). Decide the fields.
- Exact TOML shape of a preset entry — matches Decision 9: `{ freq, mode, bandwidth, gain, filter, squelch }`, with `gain` optional.
- Whether preset files are one-per-file (`presets/<name>.toml`) or a single `presets.toml` with named entries. Decision says "separate files" — I've gone with one-per-file, but a single file is also defensible. Pick one.
- Whether the app auto-creates a default `config.toml` on first launch (Gqrx model — yes, from the device dialog) or starts with built-in defaults until the user saves. Recommend: auto-create on first launch from the device-selection dialog.
- Whether `config.toml` should be created fresh if missing (regenerate defaults) — yes, like SDR++/Gqrx.
- How "save current state as config/preset" is exposed: GUI button (primary), future CLI / remote-command affordance.
- Whether window geometry is stored as explicit `{x,y,width,height}` or as a serialized layout blob from the UI framework. Explicit is more readable; a blob is more faithful. Pick based on what the UI framework makes practical.

---

*These decisions are settled. File: `docs/CONFIG_ARCH_DECISIONS.md`. Next: implement the config loader + `config.toml`/`bookmarks.toml`/`bandplans/<name>.toml`/`presets/<name>.toml` layout, with version check + migration hook + geometry validation on restore, and a "save current state as preset/config" affordance.*

## 16. Where the config code lives (decided 2026-11-30)

**A separate `settings` library crate that only the binary depends on.** Phases 1 and 2 are done, apart
from the empty `RUSTYSDR_CONFIG_DIR`; phases 3 and 4 are in part.

```
RustySDR (binary) ──> settings ──> messages
        ├───────────> engine ────> messages
        └───────────> ui ────────> messages
```

| Crate | Holds | Never holds |
|---|---|---|
| `messages` | Typed values (`Frequency`, `SampleRate`, `Gain`, `DemodMode`, `DeEmphasis`, `VfoId`, window geometry), `Command`, `Event` | serde, TOML, file access |
| `settings` | File format and key spellings, loading, saving, migration, directory choice | engine or GUI code |
| `engine`, `ui` | The typed settings each one needs at runtime | file access, a dependency on `settings` |
| binary | Loads, converts, wires the parts together, writes saves | radio, DSP or GUI logic |

`engine` and `ui` keep their existing rule of never depending on each other.

### Practices

- **Convert once, at the edge.** Only `settings` sees strings such as `"fm_w"`. Everything else gets
  checked types. Device settings and VFO settings are separate types.
- **A bad value costs one field.** It is replaced by the default with a warning, and is not written
  back. A file that cannot be parsed gives all defaults and is not overwritten.
- **Save one setting, not the file.** Edit the one key with `toml_edit` (0.22, already locked through
  `toml`), keeping comments and unknown keys, then replace the file atomically. A newer-version file
  is not written to.
- **Migrate the document before typing it**, so renamed keys are still there.
- **Pass inputs in.** Directory choice takes the command line, environment and platform as arguments,
  so it can be tested without changing the process environment.
- **Named errors** with `thiserror`, carrying the path. Warnings are data, logged by the binary.

### Saving from the settings panel

1. `ui` sends a `Command` so the frame rate changes at once.
2. `ui` also sends a save request, naming the setting and not the TOML key, on a channel the binary
   passed in.
3. A thread in the binary receives it and asks `settings` to write that key.
4. A failure is logged and shown to the user.

### Phases

Each keeps the build and tests passing.

1. **Workspace and move.** Add the crates and move the config code into `settings` with no behaviour
   change. The `--config-dir` test moves to the root's `tests/`. Set `publish = false` on members,
   inherit `rust-version`, license and lints, and extend the CI dependency check and spelling paths.
2. **Correctness fixes**, each with a test: reject preset names that leave the presets folder; treat
   a missing `[meta]` as version 1; treat an empty `RUSTYSDR_CONFIG_DIR` as unset; do not let one bad
   value stop startup. *Done 2026-12-08 except the empty `RUSTYSDR_CONFIG_DIR`: preset names are a
   checked `files::PresetName`; a file with no `[meta]` or no `version` is `version::UNVERSIONED`
   (1), and a file started by `store::save_settings` is given the current version; loading is
   `settings/src/load.rs` (below).*
3. **Typed values**, added as each MVP step first needs them. A test must still prove every key in
   the example config is read.
4. **Saving** (MVP step 7e): the `toml_edit` store for frame rate and window geometry, document
   migration, and a first run that writes the commented example. Window geometry checking moves to
   `ui`. *The store is built (`settings/src/store.rs`): it edits only the values named and replaces
   the file in one step. The first run writes `examples_config/config.toml` (`settings::EXAMPLE`,
   built in) and `save_config` and `reset_config` are gone. Document migration and moving the
   geometry check are not done.* *Since then the store also writes the sample rate, tuner filter and
   `[session]`.*

### How loading tolerates bad values (built 2026-12-08)

`settings::load::parse` reads in two passes. The text is parsed as TOML first; if that fails,
every setting has its default, the file is left alone, and saving a setting into it fails with an
error until it is fixed. Otherwise the file's values are put over the defaults one key at a time
(per key inside each section), and each is kept only if the whole config still reads, so a value
of the wrong type costs itself and nothing else. The migration then runs, and last a range check
puts back the default of any value that reads but cannot be used: `fft_rate` outside 1 to 120,
`fft_size` not a power of two from 64 to 65,536, a non-finite or impossible sample rate, volume,
squelch, gain or level, a capture delay that is neither 0 nor 50 to 5,000 ms, a recording rate
not offered, a FLAC level above 8. The limits come from the `messages` types where there is one,
so `settings` now depends on `messages`, as the diagram above allows.

Each value not used is a `ConfigWarning` (key, value, reason) in `Loaded::warnings`; the binary
logs each as `config_value_ignored`. Nothing is written back. Values the window already clamps
(panel width, plot share, the dB scale) are not checked again.

Chosen over a `deserialize_with` wrapper on every field (`serde_with::DefaultOnError` or our own
`lenient`): those drop the value silently and could only report it through global state.
`[session]` keeps its `lenient` fields, which never fail, so its values of the wrong type are
still dropped without a warning.

### Alternatives not chosen

| Alternative | Why not |
|---|---|
| Config types in `messages`, file access in the binary | Puts the file format into the protocol. Integration tests cannot import binary code, so it would need a library anyway. |
| Keep the library in the root package | The closest alternative. Once the root depends on `engine` and `ui`, testing config would also build the GUI, audio and radio libraries. |
| Each crate reads its own settings | Saving and migration need the whole file. |

The cost is one more crate with one user, and conversion code between file values and typed values.

### Defects noticed during this review

Found by reading, not run. Phase 2 and 4 cover the first group; all four are fixed (2026-12-08).

- ~~Preset names are not checked: `../config` would overwrite or delete `config.toml`.~~
- ~~A file with no `[meta]` is treated as the current version, so it would never be migrated.~~
- ~~One invalid value stops the whole load; there are no range checks (`fft_rate = 0` is
  accepted).~~
- ~~Saving drops comments and unknown keys and is not atomic.~~ Single settings are saved by
  `store::save_settings`, and the first run writes the commented example.

Also noted, not yet scheduled: one bad preset or band plan aborts the whole list (a preset file
whose name would be refused is now skipped); bookmark saving has the same problems as config
saving. A partial `geometry` table no longer fails the load.
