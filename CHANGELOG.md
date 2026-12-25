# Changelog

## 0.8.0 - 2026-12-26
- Turn each picture a quarter at a time, for files stored sideways: `Q` turns L, `E` turns R (Shift turns back), or use the Turn L / Turn R buttons. A new file starts upright; swapping sides keeps each turn with its picture.
- Smoother playback: the GPU-to-RAM download and plane copy run on their own thread, overlapping with decoding. Two 4K60 streams, 9 runs each: late updates 50 to 3, stall 0.07 to 0.01 s; dropped frames unchanged.
- 10-bit video on GPUs without 16-bit textures reuses one buffer per frame.

## 0.7.0 - 2026-12-22
First public release.
- Compares two images or videos in five modes: Slider, Side by side, Difference, L and R.
- Every decoder is built in (FFmpeg 8.1 and dav1d linked statically); no Windows codecs, one exe, works offline.
- Videos play in step with hardware decoding where available, with a software fallback.
- Still pictures include HEIC, AVIF, JPEG XL, camera RAW and SVG.
- The control panel uses Glasswright glass shaders and follows the optional win-glass dock settings.
- Window background is black, so switching to or from full screen no longer flashes white (best guess at the cause; to be confirmed).
- After switching to or from full screen the app keeps repainting for 1.5 s, so a still picture no longer stays black.
- Pictures now use the strong GPU like video does; the light AMD GPU over Vulkan blacked the whole screen out in full screen. `--gpu low` still picks it. The `--gpu cpu` option is removed: it never started (the DX12 shader compiler cannot build the glass shader). Setup is an Inno Setup installer (`installer/`), per user, no admin.
