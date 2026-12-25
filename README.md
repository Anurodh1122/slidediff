<div align="center">

<img src="assets/slidediff.svg" width="112" height="112" alt="SlideDiff icon">

# SlideDiff

**Compare two images or two videos, side by side or with a slider, on Windows**

![Windows 11](https://img.shields.io/badge/Windows-11-0078D4)
![Rust](https://img.shields.io/badge/Rust-native-DE6428)
![Offline](https://img.shields.io/badge/decoders-built%20in-555)
[![Licence: MIT](https://img.shields.io/badge/licence-MIT-2ea44f)](LICENSE)

[Features](#features) · [Install](#install) · [Use](#use) · [Build](#build) · [Credits](#credits)

</div>

![SlideDiff: the slider moving across a picture and a heavily compressed copy of it](docs/slidediff.gif)

SlideDiff compares two images or two videos. It has five modes: Slider, Side by side, Difference, L and R (each side alone). It is fast, and every decoder is built in: no Windows codecs are used, it is one exe, and it works offline. Bad files show an error instead of crashing.

Tested on one Windows 11 PC (NVIDIA and AMD graphics). Other hardware is not tested; see [Limits](#limits).

## Features

Pictures: whatever the Rust `image` crate reads (JPEG, PNG, GIF, WebP, BMP and similar), plus JPEG XL, HEIC, AVIF, SVG/SVGZ, camera RAW (DNG, CR2, CR3, NEF, NRW, ARW, SRF, SR2, ORF, RW2, RAF, PEF, SRW), and through FFmpeg TIFF, PSD, JPEG 2000, PCX, SGI, DPX, XBM, XPM, PAM.

Video (FFmpeg, built with only these): containers MP4/MOV, Matroska/WebM, MPEG-TS, MPEG-PS, AVI, ASF/WMV, FLV, GIF, IVF, raw H.264/HEVC. Decoders: AV1, H.264, HEVC, MPEG-4, MPEG-1/2, VP8, VP9, VC-1, WMV1-3, MS-MPEG4, ProRes, MJPEG. Hardware decoding (D3D11VA/DXVA2) is used where it can be, with a software fallback.

## Install

Download `slidediff-setup-<version>.exe` from Releases and run it. It installs for your user only (no administrator rights), adds a Start-menu entry and an optional desktop shortcut, and uninstalls from Windows Settings. The plain `slidediff.exe` on the same page runs without installing. Neither is code-signed, so SmartScreen warns: click More info, then Run anyway.

## Use

| Key | Action |
|---|---|
| 1 to 5 | Pick a mode (Slider, Side by side, Difference, L, R) |
| Tab | Switch between L and R |
| Space | Play or pause (restarts at the end) |
| L | Loop on or off |
| Left / Right | Seek 5 seconds back / forward |
| , and . | Step one frame back / forward |
| S | Swap the two sides |
| Q / E | Turn the left / right picture a quarter clockwise (Shift turns back); also the Turn L and Turn R buttons |
| N | Smooth or sharp scaling |
| Z | Actual pixels |
| R | Reset zoom and pan |
| F | Full screen; Esc leaves it |

Drop two files on the window to compare them, or use Open Left and Open Right.

Command line: `slidediff.exe <left> <right>`, `--mode N`, `--at SECONDS`, `--paused`, `--no-loop`, `--software` (no hardware decode), `--gpu auto|high|low`, `--version`. Test options: `--seconds`, `--script`, `--report`, `--shot`, `--sweep N` (with `--shot PREFIX`: N pictures with the slider moving across, used for the README animation).

## Glass

The panel glass uses the shaders of Glasswright, the author's glass engine. If `%APPDATA%\win-glass\settings.txt` exists (from the author's dock), its look values are read at start-up. If it is missing, the built-in defaults are used (regular glass).

## Build

Needs Rust (MSVC toolchain), Visual Studio with the C++ tools, and the FFmpeg build prerequisites:

1. MSYS2 (make, diffutils, pkgconf), nasm, meson and ninja, and the sources of FFmpeg 8.1 and dav1d 1.5.1 unpacked under `.tools\src` (see the header of `tools\build-ffmpeg-static.ps1`).
2. `pwsh tools\build-ffmpeg-static.ps1` once. Output goes to `third_party\ffmpeg-static`.
3. Set `LIBCLANG_PATH` to a folder containing libclang, then `cargo build --release`.

`cargo test --release` runs the tests. `sh tools/selftest.sh` runs the real app with scripted input and opens windows briefly.

Installer (needs [Inno Setup](https://jrsoftware.org/isinfo.php) 6.3 or newer): `pwsh tools\release-build.ps1` makes a release build without the builder's folder names inside, then `pwsh installer\build.ps1` makes `installer\out\slidediff-setup-<version>.exe`.

## Limits

Windows 11 only, tested on one PC; reports are welcome. Two 4K60 HDR videos at once may stall. Dolby Vision profile 5 colours are not correct. There is no HDR tone mapping or 10-bit output yet.

## Licence

MIT, see `LICENSE`. Third-party components are listed in `THIRD-PARTY.md`.

## Credits

Created and maintained by [Anurodh1122](https://github.com/Anurodh1122). Built with egui, wgpu, FFmpeg and dav1d, and the Rust libraries in `THIRD-PARTY.md`.
