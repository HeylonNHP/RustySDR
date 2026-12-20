# Third-party material

RustySDR is licensed under GPL-3.0-only (see [`LICENSE`](../LICENSE) and the README). Its Rust
dependencies are checked by `cargo deny check`. This file records what is used that is not a
Rust dependency, and so is not covered by that check.

## DPDFNet (the neural noise reduction's model)

| | |
|---|---|
| What | The `dpdfnet2` speech-enhancement network, as the ONNX file `dpdfnet2.onnx` (about 9.7 MB) |
| By | Ceva, Inc. ([`ceva-ip/DPDFNet`](https://github.com/ceva-ip/DPDFNet)) |
| Paper | [arXiv 2512.16420](https://arxiv.org/abs/2512.16420) |
| Licence | Apache License 2.0, as stated by the project and its model card: <https://www.apache.org/licenses/LICENSE-2.0> |
| Where RustySDR gets it | <https://huggingface.co/Ceva-IP/DPDFNet/resolve/main/onnx/dpdfnet2.onnx> |
| Checked against | SHA-256 `4f0ee28935b4a32abecc717d745416976565834d839601acf43031094b4dc94c` |

How it is used:

- **The file is not part of this repository or of a RustySDR build.** The program fetches it into
  `<config dir>/models/` only when a user picks the Neural method and says yes to the download
  (`src/models.rs`), and it checks the size and checksum before keeping it. A file placed there by
  hand works too.
- **None of Ceva's code is copied.** RustySDR runs the model with its own code (`engine/src/dsp/neural/`):
  it frames the audio at 16 kHz with the Vorbis window the model expects, runs the network with
  [`tract`](https://github.com/sonos/tract), and joins the frames again. The model's output was
  checked against onnxruntime frame by frame.
- **Redistributing the file.** Anyone who passes `dpdfnet2.onnx` on, for example inside an
  installer, should include the Apache-2.0 licence text and Ceva's copyright notice from the
  project's repository with it. Nothing here does that, because nothing here ships the file.

The exact copyright line is the one in Ceva's repository; copy it from there if the file is ever
bundled.
