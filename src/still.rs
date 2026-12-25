//! Still images: decoded to full-resolution RGBA, never through the video (chroma-subsampled) path.
use image::{DynamicImage, ImageDecoder, ImageReader, RgbaImage};
use std::path::Path;

/// Largest texture side every adapter we target accepts.
pub const MAX_SIDE: u32 = 8192;

pub struct Still {
    /// Mip chain, full size first. Straight (not premultiplied) alpha.
    pub mips: Vec<RgbaImage>,
    pub format: String,
    /// Anything the user should know about how the file was reduced to 8-bit RGBA.
    pub note: String,
}

impl Still {
    pub fn size(&self) -> (u32, u32) {
        self.mips[0].dimensions()
    }
}

/// Files that go straight to the video decoder (GIF is there so that it animates).
pub fn is_video(path: &Path) -> bool {
    const EXT: &[&str] = &[
        "mp4", "mkv", "mov", "webm", "avi", "wmv", "flv", "ts", "m2ts", "mts", "m4v", "mpg",
        "mpeg", "3gp", "ogv", "gif", "y4m", "mxf", "vob", "h264", "h265", "hevc", "ivf",
    ];
    extension(path).is_some_and(|e| EXT.contains(&e.as_str()))
}

fn extension(path: &Path) -> Option<String> {
    Some(path.extension()?.to_str()?.to_ascii_lowercase())
}

#[derive(Debug)]
pub enum LoadError {
    /// Not an image format we know: the video decoder may still open it.
    Unsupported(String),
    /// A known image format that could not be read.
    Broken(String),
}

impl std::fmt::Display for LoadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (Self::Unsupported(e) | Self::Broken(e)) = self;
        f.write_str(e)
    }
}

pub fn load(path: &Path) -> Result<Still, LoadError> {
    // A decoder bug on an odd file must not take the app down.
    let t = std::time::Instant::now();
    let r = std::panic::catch_unwind(|| load_any(path))
        .unwrap_or_else(|_| Err(LoadError::Broken("the decoder failed on this file".into())));
    if std::env::var_os("SBS_TRACE").is_some() {
        eprintln!("still load {:.0} ms  {}", t.elapsed().as_secs_f64() * 1e3, path.display());
    }
    r
}

fn load_any(path: &Path) -> Result<Still, LoadError> {
    let ext = extension(path).unwrap_or_default();
    if ext == "svg" || ext == "svgz" {
        return svg(path).map_err(LoadError::Broken);
    }
    // Camera RAW files are often TIFF inside: the TIFF reader would show only the thumbnail.
    const RAW: &[&str] = &[
        "dng", "cr2", "cr3", "nef", "nrw", "arw", "srf", "sr2", "orf", "rw2", "raf", "pef", "srw",
    ];
    if RAW.contains(&ext.as_str()) {
        return raw(path).map_err(|e| LoadError::Broken(format!("camera RAW: {e}")));
    }
    // HEIC and AVIF share a container; the brand tells them apart even under a wrong extension.
    match brand(path) {
        Some(Brand::Heic) => {
            // The built-in HEIC reader is fast; FFmpeg covers what it cannot (10-bit, odd layouts).
            return heic(path)
                .or_else(|first| with_ffmpeg(path, "HEIC").map_err(|second| format!("{first}; {second}")))
                .map_err(LoadError::Broken);
        }
        Some(Brand::Avif) => return with_ffmpeg(path, "AVIF").map_err(LoadError::Broken),
        None => {}
    }
    if is_jxl(path) {
        return jxl(path).map_err(LoadError::Broken);
    }
    match rust_decoders(path) {
        // Unusual TIFF, PSD, JPEG 2000: the bundled FFmpeg reads these.
        Err(LoadError::Unsupported(first)) => {
            const FFMPEG: &[&str] = &[
                "tif", "tiff", "psd", "jp2", "j2k", "jpx", "pcx", "sgi", "dpx", "xbm",
                "xpm", "pam",
            ];
            if FFMPEG.contains(&ext.as_str()) {
                with_ffmpeg(path, &ext.to_uppercase()).map_err(LoadError::Broken)
            } else {
                Err(LoadError::Unsupported(first))
            }
        }
        other => other,
    }
}

enum Brand {
    Heic,
    Avif,
}

fn header(path: &Path) -> Vec<u8> {
    use std::io::Read;
    let mut data = Vec::new();
    if let Ok(f) = std::fs::File::open(path) {
        let _ = f.take(64).read_to_end(&mut data);
    }
    data
}

fn brand(path: &Path) -> Option<Brand> {
    let h = header(path);
    if h.get(4..8)? != b"ftyp" {
        return None;
    }
    let end = (u32::from_be_bytes(h[..4].try_into().ok()?) as usize).min(h.len());
    // The major brand and the compatible ones; bytes 12..16 are a version number.
    let brands = || h.get(8..end).unwrap_or_default().chunks_exact(4);
    if brands().any(|b| b == b"avif" || b == b"avis") {
        return Some(Brand::Avif);
    }
    const HEIC: [&[u8]; 5] = [b"heic", b"heix", b"heim", b"heis", b"mif1"];
    brands().any(|b| HEIC.contains(&b)).then_some(Brand::Heic)
}

fn is_jxl(path: &Path) -> bool {
    let h = header(path);
    h.starts_with(&[0xFF, 0x0A]) || h.starts_with(b"\0\0\0\x0cJXL ")
}

fn heic(path: &Path) -> Result<Still, String> {
    use zune_heic::zune_core::{bytestream::ZCursor, colorspace::ColorSpace};
    let data = std::fs::read(path).map_err(|e| e.to_string())?;
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get());
    let options = zune_heic::zune_core::options::DecoderOptions::default()
        .set_hevc_max_mdat_size(1 << 30)
        .set_num_threads(threads.min(255) as u8)
        .set_max_width(32768)
        .set_max_height(32768);
    let mut decoder = zune_heic::HeifDecoder::new_with_options(ZCursor::new(&data), options);
    decoder.decode_headers().map_err(|e| format!("{e:?}"))?;
    let pixels = decoder.decode().map_err(|e| format!("{e:?}"))?;
    let (Some(w), Some(h), Some(space)) = (decoder.width(), decoder.height(), decoder.colorspace())
    else {
        return Err("no picture in the file".into());
    };
    let channels = space.num_components();
    let mut out = Vec::with_capacity(w * h * 4);
    for p in pixels.chunks_exact(channels) {
        match space {
            ColorSpace::RGBA => out.extend_from_slice(p),
            ColorSpace::RGB => out.extend([p[0], p[1], p[2], 255]),
            ColorSpace::Luma => out.extend([p[0], p[0], p[0], 255]),
            ColorSpace::LumaA => out.extend([p[0], p[0], p[0], p[1]]),
            other => return Err(format!("unsupported colour layout {other:?}")),
        }
    }
    let rgba = RgbaImage::from_raw(w as u32, h as u32, out).ok_or("bad picture size")?;
    finish(rgba, "HEIC".into(), String::new())
}

fn raw(path: &Path) -> Result<Still, String> {
    use rawler::imgop::develop::RawDevelop;
    let image = rawler::decode_file(path).map_err(|e| e.to_string())?;
    let developed = RawDevelop::default()
        .develop_intermediate(&image)
        .map_err(|e| e.to_string())?
        .to_dynamic_image()
        .ok_or("could not develop the sensor data")?;
    let mut picture = DynamicImage::ImageRgba8(developed.into_rgba8());
    if let Some(o) = image::metadata::Orientation::from_exif(image.orientation.to_u16() as u8) {
        picture.apply_orientation(o);
    }
    let name = extension(path).unwrap_or_default().to_uppercase();
    finish(picture.into_rgba8(), name, "developed from RAW".into())
}

/// First picture of the file as RGBA, using the FFmpeg that ships with the app.
fn with_ffmpeg(path: &Path, name: &str) -> Result<Still, String> {
    use ff::ffi;
    use ff::format::Pixel;
    use ff::software::scaling;
    use ffmpeg_the_third as ff;
    let text = |e: ff::Error| e.to_string();

    let mut input = ff::format::input(path).map_err(text)?;
    // SAFETY: reading a counter of the open format context.
    if unsafe { (*input.as_ptr()).nb_stream_groups } > 0 {
        return Err("tiled images of this kind are not supported yet".into());
    }
    let pictures: Vec<usize> = input
        .streams()
        .filter(|s| s.parameters().medium() == ff::media::Type::Video)
        .map(|s| s.index())
        .collect();
    let colour = *pictures.first().ok_or("no picture in the file")?;
    let mut decoders = Vec::new();
    let mut turn = 0.0;
    // AVIF keeps transparency in a second, grey picture.
    for &index in pictures.iter().take(2) {
        let stream = input.stream(index).ok_or("stream missing")?;
        if index == colour {
            // SAFETY: side data of the stream parameters, checked for size before reading.
            unsafe {
                let p = stream.parameters().as_ptr();
                let side = ffi::av_packet_side_data_get(
                    (*p).coded_side_data,
                    (*p).nb_coded_side_data,
                    ffi::AVPacketSideDataType::DISPLAYMATRIX,
                );
                if !side.is_null() && (*side).size >= 36 {
                    turn = -ffi::av_display_rotation_get((*side).data.cast());
                }
            }
        }
        let mut context = ff::codec::Context::from_parameters(stream.parameters()).map_err(text)?;
        // SAFETY: plain field of the freshly created, not yet opened codec context.
        unsafe { (*context.as_mut_ptr()).thread_count = 0 };
        decoders.push((index, context.decoder().video().map_err(text)?, None));
    }
    for packet in input.packets() {
        let (stream, packet) = packet.map_err(text)?;
        for (index, decoder, frame) in &mut decoders {
            if *index == stream.index() && frame.is_none() {
                decoder.send_packet(&packet).map_err(text)?;
                let mut f = ff::frame::Video::empty();
                if decoder.receive_frame(&mut f).is_ok() {
                    *frame = Some(f);
                }
            }
        }
        if decoders.iter().all(|d| d.2.is_some()) {
            break;
        }
    }
    let mut frames = Vec::new();
    for (_, decoder, frame) in &mut decoders {
        if frame.is_none() {
            let _ = decoder.send_eof();
            let mut f = ff::frame::Video::empty();
            if decoder.receive_frame(&mut f).is_ok() {
                *frame = Some(f);
            }
        }
        frames.push(frame.take());
    }
    let mut frames = frames.into_iter();
    let first = frames.next().flatten().ok_or("could not decode the picture")?;
    let alpha = frames.next().flatten();

    let to = |frame: &ff::frame::Video, format: Pixel| -> Result<ff::frame::Video, String> {
        let (w, h) = (frame.width(), frame.height());
        let mut scaler = scaling::Context::get(
            frame.format(), w, h, format, w, h,
            scaling::Flags::BICUBIC | scaling::Flags::ACCURATE_RND | scaling::Flags::FULL_CHR_H_INT,
        )
        .map_err(text)?;
        // YUV sources need their own matrix and range, or colours shift.
        // SAFETY: coefficient tables are static and the context is live.
        unsafe {
            let matrix = match frame.color_space() {
                ff::color::Space::BT709 => ffi::SWS_CS_ITU709,
                ff::color::Space::BT2020NCL => ffi::SWS_CS_BT2020,
                _ => ffi::SWS_CS_ITU601,
            };
            let table = ffi::sws_getCoefficients(matrix as i32);
            let full = i32::from(frame.color_range() == ff::color::Range::JPEG);
            ffi::sws_setColorspaceDetails(scaler.as_mut_ptr(), table, full, table, 1, 0, 1 << 16, 1 << 16);
        }
        let mut out = ff::frame::Video::empty();
        scaler.run(frame, &mut out).map_err(text)?;
        Ok(out)
    };
    let (w, h) = (first.width(), first.height());
    let rgb = to(&first, Pixel::RGBA)?;
    let mut data = Vec::with_capacity(w as usize * h as usize * 4);
    for y in 0..h as usize {
        let start = y * rgb.stride(0);
        data.extend_from_slice(&rgb.data(0)[start..start + w as usize * 4]);
    }
    if let Some(a) = alpha.filter(|a| a.width() == w && a.height() == h) {
        let grey = to(&a, Pixel::GRAY8)?;
        for y in 0..h as usize {
            for x in 0..w as usize {
                data[(y * w as usize + x) * 4 + 3] = grey.data(0)[y * grey.stride(0) + x];
            }
        }
    }
    let mut rgba = RgbaImage::from_raw(w, h, data).ok_or("bad picture size")?;
    rgba = match ((turn / 90.0f64).round() as i32).rem_euclid(4) {
        1 => image::imageops::rotate90(&rgba),
        2 => image::imageops::rotate180(&rgba),
        3 => image::imageops::rotate270(&rgba),
        _ => rgba,
    };
    let bits = first.format().descriptor().map_or(8, |d| unsafe { (*d.as_ptr()).comp[0].depth });
    let note = if bits > 8 { "shown as 8-bit" } else { "" };
    finish(rgba, name.into(), note.into())
}

fn rust_decoders(path: &Path) -> Result<Still, LoadError> {
    let text = |e: image::ImageError| match e {
        image::ImageError::Unsupported(_) => LoadError::Unsupported(e.to_string()),
        _ => LoadError::Broken(e.to_string()),
    };
    let reader = ImageReader::open(path)
        .and_then(|r| r.with_guessed_format())
        .map_err(|e| LoadError::Broken(e.to_string()))?;
    let format = reader
        .format()
        .ok_or_else(|| LoadError::Unsupported("not a known image format".into()))?;
    let decoder = reader.into_decoder().map_err(text)?;
    decoded(decoder, format!("{format:?}").to_uppercase())
}

/// JPEG XL, decoded by jxl-oxide on all cores (it applies the orientation itself).
fn jxl(path: &Path) -> Result<Still, String> {
    let file = std::io::BufReader::new(std::fs::File::open(path).map_err(|e| e.to_string())?);
    let decoder = jxl_oxide::integration::JxlDecoder::new(file).map_err(|e| e.to_string())?;
    decoded(decoder, "JXL".into()).map_err(|e| e.to_string())
}

/// Orientation, HDR and bit depth handling shared by the Rust decoders.
fn decoded(mut decoder: impl ImageDecoder, name: String) -> Result<Still, LoadError> {
    let text = |e: image::ImageError| match e {
        image::ImageError::Unsupported(_) => LoadError::Unsupported(e.to_string()),
        _ => LoadError::Broken(e.to_string()),
    };
    let orientation = decoder.orientation().map_err(text)?;
    let bits = decoder.color_type().bytes_per_pixel() / decoder.color_type().channel_count();
    let mut img = DynamicImage::from_decoder(decoder).map_err(text)?;
    img.apply_orientation(orientation);
    let mut note = String::new();
    let rgba = match img {
        // Float images (EXR, HDR) hold linear light: clip to SDR and apply the sRGB curve.
        DynamicImage::ImageRgb32F(_) | DynamicImage::ImageRgba32F(_) => {
            note = "HDR clipped to 8-bit".into();
            let f = img.into_rgba32f();
            RgbaImage::from_fn(f.width(), f.height(), |x, y| {
                let p = f.get_pixel(x, y).0;
                let byte = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
                let srgb = |v: f32| {
                    let v = v.clamp(0.0, 1.0);
                    byte(if v <= 0.003_130_8 { v * 12.92 } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 })
                };
                image::Rgba([srgb(p[0]), srgb(p[1]), srgb(p[2]), byte(p[3])])
            })
        }
        other => {
            if bits > 1 {
                note = "shown as 8-bit".into();
            }
            other.into_rgba8()
        }
    };
    finish(rgba, name, note).map_err(LoadError::Broken)
}

fn svg(path: &Path) -> Result<Still, String> {
    use resvg::{tiny_skia, usvg};
    let data = std::fs::read(path).map_err(|e| e.to_string())?;
    let options = usvg::Options {
        resources_dir: path.parent().map(Path::to_path_buf),
        ..Default::default()
    };
    // System fonts are scanned only when the drawing actually has text.
    let fonts = usvg::FontdbResolver::system();
    let resolvers = usvg::Resolvers { font: &fonts, ..Default::default() };
    let tree = usvg::Tree::from_data(&data, &options, &resolvers).map_err(|e| e.to_string())?;
    let size = tree.size();
    // Vectors have no pixel size: render small ones up so that zooming stays sharp.
    let long = size.width().max(size.height());
    let scale = long.clamp(2048.0, MAX_SIDE as f32) / long;
    let (w, h) = ((size.width() * scale).round() as u32, (size.height() * scale).round() as u32);
    let mut pixmap = tiny_skia::Pixmap::new(w.max(1), h.max(1)).ok_or("SVG has no size")?;
    resvg::render(&tree, tiny_skia::Transform::from_scale(scale, scale), &mut pixmap.as_mut());
    let mut out = Vec::with_capacity(pixmap.data().len());
    for p in pixmap.pixels() {
        let c = p.demultiply();
        out.extend([c.red(), c.green(), c.blue(), c.alpha()]);
    }
    let rgba = RgbaImage::from_raw(pixmap.width(), pixmap.height(), out).ok_or("SVG render failed")?;
    finish(rgba, "SVG".into(), format!("rendered at {w}×{h}"))
}

fn finish(mut rgba: RgbaImage, format: String, mut note: String) -> Result<Still, String> {
    let (w, h) = rgba.dimensions();
    if w == 0 || h == 0 {
        return Err("empty image".into());
    }
    if w.max(h) > MAX_SIDE {
        let k = f64::from(MAX_SIDE) / f64::from(w.max(h));
        let size = |v: u32| ((f64::from(v) * k).round() as u32).clamp(1, MAX_SIDE);
        rgba = image::imageops::resize(&rgba, size(w), size(h), image::imageops::FilterType::Triangle);
        note = format!("reduced from {w}×{h}");
    }
    // Mip chain, so that a large picture shown small does not shimmer.
    let t = std::time::Instant::now();
    let mut mips = vec![rgba];
    loop {
        let last = mips.last().unwrap();
        let (w, h) = last.dimensions();
        if w == 1 && h == 1 {
            break;
        }
        let next = half(last);
        mips.push(next);
    }
    if std::env::var_os("SBS_TRACE").is_some() {
        eprintln!("  mip chain {:.0} ms", t.elapsed().as_secs_f64() * 1e3);
    }
    Ok(Still { mips, format, note })
}

/// 2×2 box filter; sizes follow the GPU mip rule (rounded down, at least 1).
/// Works on raw rows and spreads them over all cores.
fn half(src: &RgbaImage) -> RgbaImage {
    let (w, h) = src.dimensions();
    let (nw, nh) = ((w / 2).max(1), (h / 2).max(1));
    let mut out = vec![0u8; nw as usize * nh as usize * 4];
    let input = src.as_raw();
    let row = |y: usize, dst: &mut [u8]| {
        let (y0, y1) = ((2 * y).min(h as usize - 1), (2 * y + 1).min(h as usize - 1));
        for x in 0..nw as usize {
            let (x0, x1) = ((2 * x).min(w as usize - 1), (2 * x + 1).min(w as usize - 1));
            for c in 0..4 {
                let at = |yy: usize, xx: usize| u32::from(input[(yy * w as usize + xx) * 4 + c]);
                let sum = at(y0, x0) + at(y0, x1) + at(y1, x0) + at(y1, x1);
                dst[x * 4 + c] = ((sum + 2) / 4) as u8;
            }
        }
    };
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get());
    let rows_per = (nh as usize).div_ceil(threads).max(1);
    let stride = nw as usize * 4;
    std::thread::scope(|scope| {
        for (n, chunk) in out.chunks_mut(rows_per * stride).enumerate() {
            let row = &row;
            scope.spawn(move || {
                for (i, dst) in chunk.chunks_mut(stride).enumerate() {
                    row(n * rows_per + i, dst);
                }
            });
        }
    });
    RgbaImage::from_raw(nw, nh, out).expect("size matches")
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgba;
    use std::path::PathBuf;

    fn dir() -> PathBuf {
        let d = std::env::temp_dir().join(format!("slidediff-test-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn sample() -> RgbaImage {
        RgbaImage::from_fn(5, 3, |x, y| Rgba([(x * 50) as u8, (y * 100) as u8, 7, 255]))
    }

    #[test]
    fn lossless_formats_keep_every_pixel_even_at_odd_sizes() {
        for name in ["a.png", "a.bmp", "a.tif", "a.webp", "a.tga", "a.qoi"] {
            let path = dir().join(name);
            sample().save(&path).unwrap();
            let s = load(&path).unwrap();
            assert_eq!(s.mips[0], sample(), "{name}");
        }
    }

    #[test]
    fn content_wins_over_a_wrong_extension() {
        let path = dir().join("really-a-png.jpg");
        sample().save_with_format(&path, image::ImageFormat::Png).unwrap();
        assert_eq!(load(&path).unwrap().format, "PNG");
    }

    #[test]
    fn alpha_stays_straight() {
        let path = dir().join("alpha.png");
        RgbaImage::from_pixel(2, 2, Rgba([200, 100, 50, 64])).save(&path).unwrap();
        assert_eq!(load(&path).unwrap().mips[0].get_pixel(1, 1).0, [200, 100, 50, 64]);
    }

    #[test]
    fn exif_rotation_is_applied() {
        let mut jpeg = Vec::new();
        DynamicImage::ImageRgba8(RgbaImage::new(8, 4))
            .into_rgb8()
            .write_to(&mut std::io::Cursor::new(&mut jpeg), image::ImageFormat::Jpeg)
            .unwrap();
        // APP1 Exif block holding only Orientation = 6 (rotate 90° clockwise).
        let exif: &[u8] = &[
            0xFF, 0xE1, 0x00, 0x22, b'E', b'x', b'i', b'f', 0, 0, b'M', b'M', 0, 42, 0, 0, 0, 8,
            0, 1, 0x01, 0x12, 0, 3, 0, 0, 0, 1, 0, 6, 0, 0, 0, 0, 0, 0,
        ];
        jpeg.splice(2..2, exif.iter().copied());
        let path = dir().join("rotated.jpg");
        std::fs::write(&path, jpeg).unwrap();
        assert_eq!(load(&path).unwrap().size(), (4, 8));
    }

    #[test]
    fn svg_is_rendered_large_with_straight_alpha() {
        let path = dir().join("a.svg");
        std::fs::write(&path, r##"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="5"><rect width="10" height="5" fill="#ff0000" fill-opacity="0.5"/></svg>"##).unwrap();
        let s = load(&path).unwrap();
        assert_eq!(s.size(), (2048, 1024));
        let p = s.mips[0].get_pixel(100, 100).0;
        assert!(p[0] >= 253 && (126..=129).contains(&p[3]), "{p:?}");
    }

    #[test]
    fn oversize_images_are_reduced_and_say_so() {
        let path = dir().join("wide.png");
        RgbaImage::new(MAX_SIDE + 100, 2).save(&path).unwrap();
        let s = load(&path).unwrap();
        assert_eq!(s.size().0, MAX_SIDE);
        assert!(s.note.contains("reduced"));
    }

    #[test]
    fn mip_chain_ends_at_one_pixel() {
        let s = finish(RgbaImage::new(640, 3), "x".into(), String::new()).unwrap();
        let sizes: Vec<_> = s.mips.iter().map(|m| m.dimensions()).collect();
        assert_eq!(sizes.first(), Some(&(640, 3)));
        assert_eq!(sizes.last(), Some(&(1, 1)));
        assert_eq!(sizes.len(), 10);
    }

    #[test]
    fn broken_files_give_an_error_not_a_crash() {
        for (name, data) in [("empty.png", &b""[..]), ("junk.jpg", &b"not an image"[..])] {
            let path = dir().join(name);
            std::fs::write(&path, data).unwrap();
            assert!(load(&path).is_err(), "{name}");
        }
        let path = dir().join("cut.png");
        sample().save(&path).unwrap();
        let data = std::fs::read(&path).unwrap();
        std::fs::write(&path, &data[..data.len() / 2]).unwrap();
        assert!(matches!(load(&path), Err(LoadError::Broken(_))), "truncated");
    }

    /// Real-world files: set SAMPLES to a folder; every file in it must open.
    #[test]
    fn samples_folder() {
        // Committed fixtures by default; SAMPLES points at a bigger private folder.
        let folder = std::env::var("SAMPLES")
            .unwrap_or_else(|_| concat!(env!("CARGO_MANIFEST_DIR"), "/fixtures").into());
        let fixtures = !std::env::var("SAMPLES").is_ok();
        let mut failed = Vec::new();
        for e in std::fs::read_dir(folder).unwrap().flatten() {
            // Videos (the small v30/v60 fixtures) are covered by tools/selftest.sh, not here.
            if is_video(&e.path()) {
                continue;
            }
            let t = std::time::Instant::now();
            match load(&e.path()) {
                Ok(s) if fixtures && s.size() != (640, 360) => {
                    failed.push(format!("{:?}: wrong size {:?}", e.file_name(), s.size()))
                }
                Ok(s) => println!("{:?}: {} {:?} {} [{} ms]", e.file_name(), s.format, s.size(), s.note, t.elapsed().as_millis()),
                Err(err) => failed.push(format!("{:?}: {err}", e.file_name())),
            }
        }
        assert!(failed.is_empty(), "{failed:#?}");
    }

    /// The plain per-pixel version the fast one replaced; results must stay identical.
    fn half_reference(src: &RgbaImage) -> RgbaImage {
        let (w, h) = src.dimensions();
        RgbaImage::from_fn((w / 2).max(1), (h / 2).max(1), |x, y| {
            let mut sum = [0u32; 4];
            for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                let p = src.get_pixel((2 * x + dx).min(w - 1), (2 * y + dy).min(h - 1));
                for i in 0..4 {
                    sum[i] += u32::from(p.0[i]);
                }
            }
            Rgba(sum.map(|s| ((s + 2) / 4) as u8))
        })
    }

    #[test]
    fn fast_mips_match_the_plain_version_at_odd_and_tiny_sizes() {
        for (w, h) in [(1, 1), (1, 7), (9, 1), (7, 5), (64, 33), (501, 3)] {
            let img = RgbaImage::from_fn(w, h, |x, y| {
                Rgba([(x * 7 + y) as u8, (y * 13) as u8, (x ^ y) as u8, (x + y * 3) as u8])
            });
            assert_eq!(half(&img).as_raw(), half_reference(&img).as_raw(), "{w}x{h}");
        }
    }
}
