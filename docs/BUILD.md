# Building RustySDR

How to build the project on each platform. The Windows instructions were checked on a Windows 11
machine with the MSVC toolchain. The Linux ones come from the development PC (an Arch-based
system); **the Debian and Raspberry Pi OS commands have not been tried.**

The five gates in [`CLAUDE.md`](../CLAUDE.md) §2 apply to every platform: format, clippy, test,
release build, and `cargo deny`.

- [Windows](#windows)
- [Linux](#linux)

---

## Windows

### What you need

| Requirement | Why |
|---|---|
| [Rust](https://rustup.rs) with the `x86_64-pc-windows-msvc` toolchain | The project pins its compiler version in `rust-toolchain.toml`, so `rustup` installs it on the first build. |
| Visual Studio Build Tools with the **Desktop development with C++** workload | The MSVC linker and the Windows SDK. `rustup` finds them through `vswhere`. |
| `librtlsdr` and its import library | Radio support. It is the `rtlsdr` feature, on by default. |
| Zadig | Installs the WinUSB driver the radio needs. |

Sound output is the `audio_output` feature, on by default. Windows needs nothing extra for it. On Linux it needs the ALSA development files: `alsa-lib` on Arch, `libasound2-dev` on Debian, Ubuntu or Raspberry Pi OS. Build with `--no-default-features` on a machine without them.

Check what is already there:

```powershell
rustc -vV
```

The `host:` line must say `x86_64-pc-windows-msvc`. A `host:` of `x86_64-pc-windows-gnu` means
the GNU toolchain is installed instead; install the MSVC one with
`rustup toolchain install stable-x86_64-pc-windows-msvc` and `rustup default stable-x86_64-pc-windows-msvc`.

### Building without radio support

If you have no radio and do not want the C library, turn the `rtlsdr` feature off:

```bash
cargo build --release --no-default-features
cargo test --no-default-features
```

The program still builds and runs. `--probe-radio` reports "no radio found", because
`engine::device::list_devices` returns an empty list without the feature.

This is what CI does on Windows (see [`.github/workflows/ci.yml`](../.github/workflows/ci.yml)),
so it is the path with the fewest moving parts. The rest of this section is for working on radio
support itself.

### Getting `librtlsdr`

Radio support links against the system `librtlsdr`. `engine/src/device/rtlsdr/ffi.rs` declares
the calls we use, and `#[link(name = "rtlsdr")]` asks the linker for `rtlsdr.lib`. On Windows that
means an **MSVC import library** — a `.lib` file, not a MinGW `.dll.a`.

There are two ways to get one.

#### Option A: the prebuilt binaries from the RTL-SDR Blog

This is what was tested. It takes about two minutes and needs no compiler.

Download [`Release.zip` from the RTL-SDR Blog's releases](https://github.com/rtlsdrblog/rtl-sdr-blog/releases/download/V1.4.0/Release.zip)
and unzip it. It contains an `x64` folder with:

| File | What it is |
|---|---|
| `x64/rtlsdr.lib` | The MSVC import library. This is what the linker needs. |
| `x64/rtlsdr.dll` | The library itself. |
| `x64/rtlsdr_static.lib` | A static build. See the note below — it does not work with the current FFI. |
| `x64/rtl_test.exe` | A test program, useful for checking the radio and driver. |
| `x64/msvcr100.dll`, `x64/pthreadVC2.dll` | Needed by the command-line tools such as `rtl_fm.exe`, not by `rtlsdr.dll` or by the Rust program. Leave them in the `x64` folder if you want to run the tools. |

Copy the two files you need somewhere permanent. `$env:USERPROFILE` stands in for your own home
directory:

```powershell
mkdir -Force $env:USERPROFILE\rtl-sdr-win
Copy-Item .\x64\rtlsdr.lib $env:USERPROFILE\rtl-sdr-win\
Copy-Item .\x64\rtlsdr.dll $env:USERPROFILE\rtl-sdr-win\
```

This build is a fork of the upstream library with support for the RTL-SDR Blog V4. It exports the
same calls as upstream, so the existing FFI links against it unchanged — `rtlsdr_get_device_count`,
`rtlsdr_open`, `rtlsdr_read_async` and the rest are all present.

Its source headers say GPL version 2 or any later version, the same as upstream, so it is
compatible with this project's GPL-3.0-only licence.

#### Option B: build it with vcpkg

vcpkg has an `rtlsdr` port that builds the upstream library from source. It needs the MSVC
toolchain, CMake and about ten minutes.

```powershell
git clone https://github.com/microsoft/vcpkg C:\vcpkg
C:\vcpkg\bootstrap-vcpkg.bat
C:\vcpkg\vcpkg.exe install rtlsdr --triplet x64-windows
```

That installs `rtlsdr.lib` and `rtlsdr.dll` into `C:\vcpkg\installed\x64-windows\lib` and
`\bin`. Use the `lib` folder for linking and the `bin` folder for the DLL.

The port's `vcpkg.json` lists `libusb` as a dependency, and the port builds a shared `rtlsdr.dll`
by default, so `libusb-1.0.dll` ends up in the same `bin` folder and must be on `PATH` at run time.

#### Upstream Windows binaries do not work

The upstream project publishes weekly Windows builds at
[`ftp.osmocom.org/binaries/windows/rtl-sdr/`](https://ftp.osmocom.org/binaries/windows/rtl-sdr/).
They contain `librtlsdr.dll`, `libusb-1.0.dll` and `libwinpthread-1.dll`, but **no import
library**. Without `rtlsdr.lib` there is nothing for the linker to resolve against, so a Rust
build against them fails with `LNK1181: cannot open input file 'rtlsdr.lib'`.

### Pointing the linker at it

The linker needs to find `rtlsdr.lib`. Three ways, all tested.

**Put it in your own cargo configuration.** This is the best of the three: it survives every new
terminal, needs no environment variable, and stays out of the repository. The file is
`%USERPROFILE%\.cargo\config.toml` (the `CARGO_HOME` default):

```toml
[target.x86_64-pc-windows-msvc]
rustflags = ["-L", "native=C:/Users/hwhite/rtl-sdr-win"]
```

Use your own path. The forward slashes matter: `-L native=` wants a Unix-style path.

The `[target.x86_64-pc-windows-msvc]` table keeps the flag off other targets, so it does not
disturb a cross-compile. The plain `[build]` table works too, but applies to every target.

One trap: an **empty** `RUSTFLAGS` environment variable overrides this and the link fails with
`LNK1181` again. Do not set `RUSTFLAGS` to an empty string.

**Set `LIB`.** This is the MSVC linker's own search-path variable, and it needs no changes to the
repository:

```powershell
$env:LIB = "$env:USERPROFILE\rtl-sdr-win"
cargo build --release
```

`LIB` is per-shell, so set it again in each new terminal. To make it permanent, use the
Windows environment-variable settings, but do not replace the existing `LIB` value if one is
already set — the Visual Studio tooling sets its own.

**Or use `RUSTFLAGS`.** This finds the library without touching `LIB`:

```powershell
$env:RUSTFLAGS = "-L native=$($env:USERPROFILE -replace '\\','/')/rtl-sdr-win"
cargo build --release
```

The forward slashes matter: `-L native=` wants a Unix-style path, so the backslashes in
`$env:USERPROFILE` have to be replaced.

`RUSTFLAGS` overrides rather than appends, so if you already set it for something else, include
the existing value.

Do not put any of these paths in the repository. A repo-local `.cargo/config.toml` would work,
but it would put one machine's paths into a file every contributor shares.

The linker also searches the directory the build runs in, so dropping `rtlsdr.lib` in the
repository root works — but it puts a binary in a shared tree, so do not.

### Pointing the loader at it

The built program needs `rtlsdr.dll` at run time. Windows searches the directory holding the
executable first, then `PATH`.

**Next to the executable** — the simplest option, and the right one for a build you copy
elsewhere:

```powershell
Copy-Item $env:USERPROFILE\rtl-sdr-win\rtlsdr.dll .\target\release\
```

`cargo clean` deletes it, so copy it again after a clean.

**Or on `PATH`:**

```powershell
$env:PATH = "$env:USERPROFILE\rtl-sdr-win;" + $env:PATH
```

To make it permanent, add the folder to `PATH` in the Windows environment-variable settings. This
is the better of the two for a machine you build on: `cargo clean` cannot delete it.

The DLL needs `VCRUNTIME140.dll` and the Universal C Runtime, both of which are already on
Windows 11. It does **not** need `libusb-1.0.dll`: this build links libusb in statically.

### The radio driver

The radio needs the WinUSB driver. Until that is installed, `rtlsdr_get_device_count` finds
nothing and the program reports "no radio found".

1. Download Zadig from [zadig.akeo.ie](https://zadig.akeo.ie/downloads/) and run it as
   administrator.
2. Turn on **Options → List All Devices**, and on Windows 10 and 11 also turn off **Ignore Hubs
   or Composite Parents** so the radio appears.
3. Select the radio. It appears as **Bulk-In, Interface (Interface 0)**, with USB ID
   `0BDA 2838 00`. Make sure you pick the radio and not one of the hubs.
4. Set the driver to **WinUSB** and click **Replace Driver**.

Installing WinUSB replaces the TV-tuner driver, so the radio stops working as a TV stick. The
[RTL-SDR Blog's quick-start guide](https://www.rtl-sdr.com/rtl-sdr-quick-start-guide/) describes
the same procedure, and
[its manual page](https://www.rtl-sdr.com/manual-installation-of-sdr/) covers the driver package.

A radio in HID mode — the "RTL2838UHIDIR" device — is a different arrangement and needs the
Blog's own driver rather than WinUSB.

### Checking it works

With the radio plugged in:

```bash
cargo run --release -- --probe-radio 5
```

The program reports the number of samples it received, the rate that works out to, and the mean
power of the signal:

```
<samples> samples in <seconds> s = <rate> per second (expected 2048000); mean power <db> dBFS
```

The rate will come out slightly below the requested 2,048,000 — that is the dongle's own clock,
and the difference is normal. Over a 60-second window it reads about 2,040,000, or 0.4% low.

A short window reads much further low — 5 seconds gave 1,961,981 — because the probe starts its
clock on the first block and counts the last block whole, so a short run over-reports the elapsed
time. Judge the rate over 30 seconds or more; the shorter figure is not the dongle's clock.

To test the radio and the driver without the Rust program, run `x64/rtl_test.exe` from the
`Release.zip` folder. It should print the tuner's gain steps and the detected sample rate.

### When something goes wrong

| Symptom | Cause |
|---|---|
| `LNK1181: cannot open input file 'rtlsdr.lib'` | The linker cannot find the import library. Check that `LIB` or `RUSTFLAGS` points at the folder holding `rtlsdr.lib`. |
| The program exits with code `0xC0000135` and no message | `rtlsdr.dll` was not found at run time. Put it next to the executable or on `PATH`. |
| "no radio found" | Either the radio is not plugged in, or the WinUSB driver is not installed. Run `x64/rtl_test.exe` to tell the two apart. |
| "The application was unable to start correctly", or a missing-module error naming `libusb-1.0.dll` | You are using a vcpkg or upstream build, which links libusb dynamically. Put that DLL on `PATH` too. |
| The radio is found but reports zero samples | The radio is in use by another program. Close anything that might hold it, including a TV-tuner application. |

### A note on static linking

`Release.zip` also contains `rtlsdr_static.lib`, and vcpkg can build a static library. Neither
works with the current FFI. Rust's `#[link(name = "rtlsdr")]` expects an import library and
resolves symbols through the `__imp_` thunks an import library provides; a static library
exports the plain symbols instead, so the link fails with `LNK2019: unresolved external symbol
__imp_rtlsdr_open` and the rest.

Using it would mean changing `#[link(name = "rtlsdr")]` to
`#[link(name = "rtlsdr", kind = "static")]`, which changes the Linux build too, where the system
library is shared. That is a decision to make when there is a reason, not a workaround to apply
while setting up a machine.

---

## Neural noise reduction

The Neural noise-reduction method runs a trained network ([DPDFNet](https://github.com/ceva-ip/DPDFNet),
Apache-2.0; see [`THIRD_PARTY.md`](THIRD_PARTY.md)). It needs nothing installed, but it is built in
by two Cargo features, both on by default:

- `neural_nr` builds the part that runs the model (the pure-Rust `tract` library). Without it the
  Neural choice is refused with a message saying this build was made without it.
- `model_download` builds the part that offers to fetch the model file (an HTTPS client, with
  `rustls` and the system's certificate store). Without it nothing is ever fetched, and the model
  file has to be placed by hand.

Turn them off with `--no-default-features`, adding back what you want (`--features rtlsdr,audio_output`).

**The model file** is `dpdfnet2.onnx`, 9.7 MB, in the `models` folder inside the config directory
(Linux `~/.config/RustySDR/models/`, Windows `%APPDATA%\RustySDR\models\`, or the folder given
with `--config-dir`). Choosing Neural without it shows "Download the model?"; nothing is fetched
without a yes. To place it by hand, download
<https://huggingface.co/Ceva-IP/DPDFNet/resolve/main/onnx/dpdfnet2.onnx> into that folder; its
SHA-256 is `4f0ee28935b4a32abecc717d745416976565834d839601acf43031094b4dc94c`.

**Testing it.** The tests that use the real model do nothing unless a folder holding the file is named:

```bash
RUSTYSDR_TEST_MODELS=/path/to/models cargo test -p engine --release --test neural_model
```

**Speed.** The model is much heavier than the Spectral method. It has run on a 2010 Core i laptop
and a modern PC, and does not run on a Raspberry Pi 4 (see [`SUPPORT_RECORD.md`](SUPPORT_RECORD.md)).
It rests, doing no work, while the squelch is closed.

## Linux

Build on the machine that will run it. A program built on a newer system may not start on an older
one.

1. Install the compiler with [`rustup`](https://rustup.rs). The version comes from
   `rust-toolchain.toml` on the first build.
2. Install the libraries.

   Arch:

   ```bash
   sudo pacman -S --needed base-devel git rtl-sdr alsa-lib fontconfig
   ```

   Debian, Ubuntu or Raspberry Pi OS (use a 64-bit system on the Pi):

   ```bash
   sudo apt install build-essential pkg-config git librtlsdr-dev rtl-sdr libasound2-dev libfontconfig1-dev
   ```

3. Get the code and build:

   ```bash
   git clone https://github.com/HeylonNHP/RustySDR.git
   cd RustySDR
   git switch docs/arch-todo-gaps
   cargo build --release
   ```

   The first build takes a while on a slow machine. If it is killed for want of memory, try
   `cargo build --release -j 1`, or add swap space.

4. Plug in the radio and check it:

   ```bash
   cargo run --release -- --probe-radio 5
   ```

For maximum runtime speed on the build host only, there is also a `maxspeed` profile defined
in `Cargo.toml` (`inherits = "release"`, then adds `codegen-units = 1`, `lto = "thin"`,
`panic = "abort"`, `strip = "symbols"`, etc.). It combines with `-C target-cpu=native` from
`.cargo/config.toml`. Build and run it with:

   ```bash
   cargo build --profile maxspeed
   cargo run --profile maxspeed
   ```

**Do not ship maxspeed binaries to older hardware.** `-C target-cpu=native` can raise an
illegal-instruction error on CPUs that lack the enabled features. Use `cargo build --release`
for distribution.

"No permission" means the radio's udev rules are missing; the packages above normally install
them, and unplugging and replugging the radio applies them. "In use" can mean the kernel's
TV-tuner driver has taken it:

```bash
echo 'blacklist dvb_usb_rtl28xxu' | sudo tee /etc/modprobe.d/blacklist-rtlsdr.conf
```

Then unplug the radio and plug it in again.

To measure how a machine copes, see [SUPPORT_RECORD.md](SUPPORT_RECORD.md).
