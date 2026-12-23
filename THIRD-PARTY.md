# Third-party software

## FFmpeg 8.1 - LGPL-2.1-or-later
https://ffmpeg.org. Built from source with `tools/build-ffmpeg-static.ps1`, with only the decoders, demuxers and parsers SlideDiff needs, and linked statically. The script does not pass `--enable-gpl`, `--enable-version3` or `--enable-nonfree`, so no GPL parts are enabled. Because it is statically linked, you can rebuild SlideDiff with a modified FFmpeg: change the FFmpeg source, run `pwsh tools\build-ffmpeg-static.ps1`, then `cargo build --release`. This repository holds everything needed to relink.

## dav1d 1.5.1 - BSD-2-Clause
https://code.videolan.org/videolan/dav1d. AV1 decoder, built by the same script and linked statically.

## rawler 0.8.0 - LGPL-2.1
Camera RAW decoding. Its licence is LGPL-2.1. It is statically linked, so the source of SlideDiff in this repository is provided so that anyone can relink it with a modified rawler (change the dependency, rebuild with cargo).

## Rust crates (direct dependencies)
Licences below are those declared in each crate's `Cargo.toml` (checked 2026-12-22); the full text ships with each crate.

| Crate | Version | Licence |
|---|---|---|
| eframe, egui-wgpu (egui) | 0.38 | MIT or Apache-2.0 |
| wgpu (via eframe) | - | MIT or Apache-2.0 |
| winit | 0.30 | Apache-2.0 |
| image | 0.25 | MIT or Apache-2.0 |
| jxl-oxide | 0.12.6 | MIT or Apache-2.0 |
| zune-heic | 0.5.1 | MIT or Apache-2.0 or Zlib |
| resvg | 0.51.0 | Apache-2.0 or MIT |
| rfd | 0.18.0 | MIT |
| fontdue | 0.9 | MIT or Apache-2.0 |
| bytemuck | 1.25.2 | MIT or Apache-2.0 or Zlib |
| ffmpeg-the-third | 6 | WTFPL |

Glass shaders are derived from Glasswright (MIT), the author's own glass engine.
