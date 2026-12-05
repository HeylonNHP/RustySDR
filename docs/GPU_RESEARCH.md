# GPU drawing: research notes

2026-12-05. Detail behind [GUI_PLAN.md §6.7](GUI_PLAN.md#67-gpu-research-2026-12-05), which has the
summary. **Nothing here has been built or run.** Three research agents gathered it from the web and
from the crate sources; most has not been checked a second time.

How sure each line is:

- **Seen**: from our own measurements or the user's output.
- **Read**: in source code or a primary page.
- **Reported**: a search summary or a user's post.
- **Judgement**: reasoning, not found written down.

## Where the time goes now

- **Seen:** on the 2010 laptop, at 1280x708 and not maximized, making one picture takes 8.4 ms on
  average, 28.8 times a second: about 240 ms a second, roughly a quarter of one core, of the 66%
  the whole program uses ([SUPPORT_RECORD.md](SUPPORT_RECORD.md)). `slint` then drawing the window
  is not in that figure and has not been measured there.
- **Seen:** that laptop's graphics is Intel Ironlake on Mesa 25.2.8, accelerated: OpenGL 2.1
  (compatibility only, GLSL 1.20) and OpenGL ES 2.0 (GLSL ES 1.00). Its extensions include
  non-power-of-two textures, float textures and `EXT_texture_rg`. Whether it also has a separate
  graphics chip has not been checked (`lspci`).

## What the machines offer

| Machine | Linux driver | OpenGL / ES | Largest texture | How sure |
|---|---|---|---|---|
| Ironlake (2010) | `crocus` | 2.1 / 2.0 | 8192 | Versions seen; size read |
| Sandy Bridge | `crocus` | 3.3 / 3.0 | 8192 | Reported; size read |
| Ivy Bridge | `crocus` | 4.2 / 3.0 | 16384 | Reported; size read |
| Raspberry Pi 4 and 5 | `v3d` | 3.1 / 3.1 | 4096 | ES read; size reported |
| Radeon HD 5000 | `r600` | not found | 16384 | Read |
| GeForce 300M | `nouveau` | 3.3 / not found | 8192 | Read |

- **Judgement:** none of the 2010 chips has Vulkan.
- **Reported:** Mesa has discussed moving some old drivers (`r600`, `nv50`, `i915`) to a legacy
  branch; `crocus` was not named.
- **Reported:** a 2010 laptop fell back to software drawing after a Mesa update because an old
  X driver package was installed
  ([Launchpad 2120238](https://bugs.launchpad.net/ubuntu/+source/mesa/+bug/2120238)).
- Laptops with two graphics chips: `DRI_PRIME=1` picks the other one on many
  ([Arch wiki, PRIME](https://wiki.archlinux.org/title/PRIME)); some 2010 machines switch in the
  BIOS instead.
- **Windows 10:** Intel offers Ironlake no driver for it (reported). Microsoft's compatibility pack
  needs DirectX 12. [ANGLE](https://chromium.googlesource.com/angle/angle/+/main/README.md) runs
  OpenGL ES 2.0 on Direct3D 9 or 11 (read), untried by us.

To check a machine:

```bash
lspci -nnk | grep -A3 -E 'VGA|3D|Display'
```

```bash
glxinfo -B
```

`Accelerated: yes` and a renderer other than `llvmpipe` mean the GPU is in use. `glxinfo -l` gives
the limits, `eglinfo -B` the ES and Wayland side.

## `slint` 1.19.1

All **read** in the crate sources unless marked.

- `renderer-femtovg` asks for OpenGL ES 2.0, falls back to the default context, and its shaders are
  `#version 100`. Software and femtovg can be built into one program; femtovg then wins.
- The renderer is chosen with `SLINT_BACKEND=winit-software` or `winit-femtovg`, or in code with
  `BackendSelector`; a choice in code beats the variable.
- `require_opengl()` and its relatives rule out the software renderer, so the official underlay and
  texture examples cannot be copied as they are.
- Only on Windows is OpenGL tried first with a fallback. On Linux the context is made late, and a
  failure ends the event loop. femtovg's set-up contains `unwrap`s.
- `set_rendering_notifier` works with femtovg and Skia; the software renderer returns
  `Unsupported`, which also tells which renderer is running. Under femtovg, frames actually drawn
  could be counted, as answer AL first wanted.
- `BorrowedOpenGLTexture` takes an RGBA 2D texture made in the window's own context.
- A changed `from_rgb8` image gets a new texture: allocate, clear, upload.
- No check for `llvmpipe` in the backend or femtovg. `LIBGL_ALWAYS_SOFTWARE=true` forces it, for
  testing a fallback.

## Drawing a waterfall on OpenGL ES 2.0

**How others do it** (read):

| Program | Method |
|---|---|
| SDRangel (GPL-3.0-or-later) | Colours on the processor; adds rows with `glTexSubImage2D` into a wrapping texture |
| CubicSDR (GPL-2.0+) | Byte rows into a ring texture, scrolled by texture coordinate; colour map uses old OpenGL that ES 2.0 lacks |
| SDR++ (GPL-3.0) | Colours on the processor, moves the whole image and re-uploads it; takes the maximum per pixel column |
| Gqrx | No OpenGL; an image ring drawn as two rectangles; maximum per column |
| OpenWebRX (AGPL: ideas only) | A 2D canvas |

Nothing needs copying; the techniques are simple.

**Suggested design** (judgement):

1. A processor core shared with the software drawing: bins to dB, stored as 8 bits over a fixed
   range (for example -140 to 0 dB, about 0.6 dB a step), with the history at bin resolution.
2. Upload a width of the least of plot pixels, bins and the texture limit, taking the maximum when
   reducing so no narrow peak is lost. Linear filtering would lose some.
3. One `LUMINANCE` texture; one row uploaded per new line; drawn as two quads split at the newest
   row.
4. Floor, range and colour map applied in the fragment shader through a 256x1 colour texture, so a
   change recolours the history at once.
5. Spectrum as a triangle strip for the fill and thin quads for the line, not `glLineWidth`.
6. Draw into our own texture and show it as a `slint` image; keep text, axes and the marker in
   `slint`. An underlay would sit behind the whole interface.
7. Redraw only when data or settings change. On resize or zoom, rebuild from the history.

Uploading one 2048-wide 8-bit row 30 times a second is about 61 KB/s. Two whole 1920x1000 colour
pictures each time would be hundreds of MB/s.

**Pitfalls** (judgement unless marked):

- ES 2.0 has no single-channel `R8`, float textures or pixel buffers without extensions.
- Non-power-of-two textures in strict ES 2.0 allow only clamping, no wrapping (read).
- High precision in fragment shaders is optional (read); test for it.
- `slint` requires its OpenGL state to be put back exactly (read). Vertex array objects must be
  treated as optional.
- `slint`'s texture example uses calls that are not in ES 2.0.
- Our texture would appear upside down unless its origin is set.
- If the desktop fallback context is used, `#version 100` shaders need ES 2.0 compatibility.

**Testing without the hardware** (judgement, not tried): check the shaders with `glslangValidator`;
on Linux draw off screen under `xvfb-run` with `LIBGL_ALWAYS_SOFTWARE=1` and compare the pixels.
A pass there says nothing about the real Ironlake or Pi.

## Not found

- Any measurement of femtovg on Ironlake or a Pi 4.
- A report of femtovg itself running on Ironlake.
- Build-time figures for the extra libraries.

## Not decided

Asked 2026-12-05, not yet answered. Next letters in
[DSP_ARCH_DECISIONS.md](DSP_ARCH_DECISIONS.md): CY onwards.

| Question | Suggested |
|---|---|
| Start now, or after the maximized laptop run and the Pi runs? | After, so there is a figure to compare with |
| First step? | A trial: femtovg built in, chosen only by `SLINT_BACKEND`, measured both ways on the laptop; fix the fixed "slint software" line in `--measure` |
| If the GPU fails? | The program restarts itself with software drawing |

Cheaper, and good for every machine: [MVP_PLAN.md](MVP_PLAN.md) step 9, colouring only the new
waterfall row. Built the same day, after these notes.
