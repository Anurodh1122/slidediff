//! One decoder thread per input. Images come out once as RGBA; videos are demuxed and decoded
//! (D3D11VA when possible) into NV12 frames.
use crate::still::{self, Still};
use ff::ffi;
use ff::{format::Pixel, software::scaling};
use ffmpeg_the_third as ff;
use std::path::PathBuf;
use std::ptr;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{sync_channel, Receiver, Sender, SyncSender, TryRecvError};
use std::sync::Arc;

pub struct Frame {
    pub gen_: u32,
    pub pts: f64,
    pub w: u32,
    pub h: u32,
    pub pixels: Pixels,
}

/// Plane buffers are handed back here when a frame is dropped and reused for the next one,
/// so a 4K frame does not need 25 MB of fresh memory every time.
static POOL: std::sync::Mutex<Vec<Vec<u8>>> = std::sync::Mutex::new(Vec::new());

fn take_buffer() -> Vec<u8> {
    let mut v = POOL.lock().map(|mut p| p.pop()).ok().flatten().unwrap_or_default();
    v.clear();
    v
}

impl Drop for Frame {
    fn drop(&mut self) {
        if let Pixels::Nv12 { y, uv, .. } = &mut self.pixels {
            if let Ok(mut pool) = POOL.lock() {
                for b in [std::mem::take(y), std::mem::take(uv)] {
                    if pool.len() < 16 && b.capacity() > 0 {
                        pool.push(b);
                    }
                }
            }
        }
    }
}

pub enum Pixels {
    /// Two planes, luma and interleaved chroma. `deep` frames are P010 (16-bit little-endian
    /// samples holding 10 bits); the others are NV12. `matrix`: 0 BT.601, 1 BT.709, 2 BT.2020.
    /// `transfer`: 0 standard (SDR), 1 PQ (HDR10, Dolby Vision base), 2 HLG.
    Nv12 { y: Vec<u8>, uv: Vec<u8>, deep: bool, matrix: u8, transfer: u8, full: bool },
    Still(Arc<Still>),
}

pub struct Info {
    pub duration: f64,
    pub hardware: bool,
    pub codec: String,
    /// Width and height of the source.
    pub size: (u32, u32),
    pub still: bool,
    pub note: String,
}

pub enum Msg {
    Info(Info),
    Frame(Frame),
    End(u32),
    Error(String),
}

pub struct Video {
    pub rx: Receiver<Msg>,
    seek_tx: Sender<(u32, f64)>,
    wanted: Arc<AtomicU32>,
}

impl Video {
    pub fn open(path: PathBuf, hw: bool, wake: impl Fn() + Send + Sync + 'static) -> Self {
        let (tx, rx) = sync_channel(3);
        let (seek_tx, seek_rx) = std::sync::mpsc::channel();
        let wanted = Arc::new(AtomicU32::new(0));
        let w = wanted.clone();
        std::thread::spawn(move || {
            let mut not_image = None;
            if !still::is_video(&path) {
                match still::load(&path) {
                    Ok(image) => return show_still(Arc::new(image), &tx, seek_rx, &wake),
                    Err(still::LoadError::Unsupported(e)) => not_image = Some(e),
                    Err(still::LoadError::Broken(e)) => {
                        let _ = tx.send(Msg::Error(format!("cannot open: {e}")));
                        wake();
                        return;
                    }
                }
            }
            // Anything the image loaders reject still gets a try as video.
            if let Err(e) = decode(path, hw, &tx, seek_rx, &w, &wake) {
                let text = match not_image {
                    Some(first) => format!("cannot open: {first}"),
                    None => format!("cannot open: {e}"),
                };
                let _ = tx.send(Msg::Error(text));
                wake();
            }
        });
        Self { rx, seek_tx, wanted }
    }

    /// Frames of older generations are stale and must be dropped by the caller.
    pub fn seek(&self, gen_: u32, t: f64) {
        self.wanted.store(gen_, Ordering::SeqCst);
        let _ = self.seek_tx.send((gen_, t));
    }
}

/// Sends the picture, then sends it again for every seek so that both sides stay in step.
fn show_still(image: Arc<Still>, tx: &SyncSender<Msg>, seek_rx: Receiver<(u32, f64)>, wake: &dyn Fn()) {
    let (w, h) = image.size();
    let info = Info {
        duration: 0.0,
        hardware: false,
        codec: image.format.clone(),
        size: (w, h),
        still: true,
        note: image.note.clone(),
    };
    if tx.send(Msg::Info(info)).is_err() {
        return;
    }
    while let Ok((mut gen_, _)) = seek_rx.recv() {
        while let Ok((g, _)) = seek_rx.try_recv() {
            gen_ = g;
        }
        let frame = Frame { gen_, pts: 0.0, w, h, pixels: Pixels::Still(image.clone()) };
        if tx.send(Msg::Frame(frame)).is_err() || tx.send(Msg::End(gen_)).is_err() {
            return;
        }
        wake();
    }
}

unsafe extern "C" fn pick_d3d11(
    _: *mut ffi::AVCodecContext,
    fmts: *const ffi::AVPixelFormat,
) -> ffi::AVPixelFormat {
    // FFmpeg passes a list that ends with NONE.
    unsafe {
        let mut p = fmts;
        while *p != ffi::AVPixelFormat::NONE {
            if *p == ffi::AVPixelFormat::D3D11 {
                return *p;
            }
            p = p.add(1);
        }
        // No hardware path for this stream: take the first software format.
        *fmts
    }
}

fn open_decoder(stream: &ff::format::stream::Stream, hw: bool) -> Result<ff::decoder::Video, ff::Error> {
    let mut ctx = ff::codec::Context::from_parameters(stream.parameters())?;
    unsafe {
        let c = ctx.as_mut_ptr();
        (*c).thread_count = 0;
        if hw {
            let mut dev = ptr::null_mut();
            let kind = ffi::AVHWDeviceType::D3D11VA;
            if ffi::av_hwdevice_ctx_create(&mut dev, kind, ptr::null(), ptr::null_mut(), 0) >= 0 {
                (*c).hw_device_ctx = dev; // freed with the codec context
                (*c).get_format = Some(pick_d3d11);
                // Frames waiting for the download thread stay out of the decoder's pool.
                (*c).extra_hw_frames = 6;
            }
        }
    }
    ctx.decoder().video()
}

fn seek_to(input: &mut ff::format::context::Input, t: f64) -> Result<(), ff::Error> {
    let ts = (t * f64::from(ffi::AV_TIME_BASE)) as i64;
    // Images and some streams cannot seek; decoding then just continues from where it is.
    if input.seek(ts, ..=ts).is_err() {
        input.seek(0, ..)?;
    }
    Ok(())
}

fn decode(
    path: PathBuf,
    hw: bool,
    tx: &SyncSender<Msg>,
    seek_rx: Receiver<(u32, f64)>,
    wanted: &AtomicU32,
    wake: &(dyn Fn() + Sync),
) -> Result<(), ff::Error> {
    let mut input = ff::format::input(&path)?;
    let duration = (input.duration().max(0) as f64) / f64::from(ffi::AV_TIME_BASE);
    let (index, tb, start, mut dec) = {
        let stream = input
            .streams()
            .best(ff::media::Type::Video)
            .ok_or(ff::Error::StreamNotFound)?;
        let tb = f64::from(stream.time_base());
        let start = if stream.start_time() != ffi::AV_NOPTS_VALUE {
            stream.start_time() as f64 * tb
        } else {
            0.0
        };
        (stream.index(), tb, start, open_decoder(&stream, hw)?)
    };
    let codec = dec.codec().map(|c| c.name().to_string()).unwrap_or_default();

    std::thread::scope(|scope| {
        let (jtx, jrx) = sync_channel::<Job>(2);
        let worker = scope.spawn(move || download_worker(jrx, tx, wanted, wake));
        let r = decode_loop(&mut input, &mut dec, index, tb, start, duration, &codec, tx, seek_rx, wanted, &jtx);
        drop(jtx);
        let _ = worker.join();
        r
    })
}

/// Work for the download thread: a decoded frame (still on the GPU when hardware) or an end mark.
enum Job {
    Frame(ff::frame::Video, f64, u32),
    End(u32),
}

/// Downloads hardware frames to system memory and converts them, one behind the decoder, so the
/// copy overlaps with decoding the next frame. Frames of an older seek are dropped undownloaded.
fn download_worker(jrx: Receiver<Job>, tx: &SyncSender<Msg>, wanted: &AtomicU32, wake: &(dyn Fn() + Sync)) {
    let mut scaler: Option<(Pixel, u32, u32, scaling::Context)> = None;
    let mut sw = ff::frame::Video::empty();
    let mut stats = [0.0f64; 3];
    while let Ok(job) = jrx.recv() {
        match job {
            Job::End(g) => {
                if tx.send(Msg::End(g)).is_err() {
                    return;
                }
                wake();
            }
            Job::Frame(frame, pts, gen_) => {
                if wanted.load(Ordering::SeqCst) != gen_ {
                    continue;
                }
                let t0 = std::time::Instant::now();
                let src: &ff::frame::Video = if frame.format() == Pixel::D3D11 {
                    // The download buffer is reused from frame to frame (no 25 MB allocation each time).
                    if unsafe { ffi::av_hwframe_transfer_data(sw.as_mut_ptr(), frame.as_ptr(), 0) } < 0 {
                        let _ = tx.send(Msg::Error("cannot open: hardware download failed".into()));
                        wake();
                        return;
                    }
                    &sw
                } else {
                    &frame
                };
                let t1 = std::time::Instant::now();
                let out = match to_nv12(src, &frame, pts, gen_, &mut scaler) {
                    Ok(o) => o,
                    Err(e) => {
                        let _ = tx.send(Msg::Error(format!("cannot open: {e}")));
                        wake();
                        return;
                    }
                };
                let t2 = std::time::Instant::now();
                if tx.send(Msg::Frame(out)).is_err() {
                    return;
                }
                if std::env::var_os("SBS_TRACE").is_some() {
                    stats[0] += (t1 - t0).as_secs_f64();
                    stats[1] += (t2 - t1).as_secs_f64();
                    stats[2] += 1.0;
                    if stats[2] >= 120.0 {
                        eprintln!(
                            "download thread per frame: transfer {:.1} ms, convert/copy {:.1} ms",
                            stats[0] / stats[2] * 1e3, stats[1] / stats[2] * 1e3
                        );
                        stats = [0.0; 3];
                    }
                }
                wake();
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn decode_loop(
    input: &mut ff::format::context::Input,
    dec: &mut ff::decoder::Video,
    index: usize,
    tb: f64,
    start: f64,
    duration: f64,
    codec: &str,
    tx: &SyncSender<Msg>,
    seek_rx: Receiver<(u32, f64)>,
    wanted: &AtomicU32,
    jtx: &SyncSender<Job>,
) -> Result<(), ff::Error> {
    let mut gen_ = 0u32;
    let mut skip_until = f64::MIN;
    let mut frame = ff::frame::Video::empty();
    let mut sent_info = false;
    let mut pending: Option<(u32, f64)> = None;
    'outer: loop {
        // Handle the newest pending seek.
        loop {
            match seek_rx.try_recv() {
                Ok(s) => pending = Some(s),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => return Ok(()),
            }
        }
        if let Some((g, t)) = pending.take() {
            // The first request at time zero needs no seek; still images cannot seek at all.
            if !(sent_info == false && t == 0.0) {
                seek_to(input, t + start)?;
                dec.flush();
            }
            gen_ = g;
            skip_until = t - 0.001;
        }

        let packet = match input.packets().next() {
            Some(Ok((s, p))) => {
                if s.index() != index {
                    continue;
                }
                Some(p)
            }
            Some(Err(e)) => return Err(e),
            None => None,
        };
        let eof = packet.is_none();
        match &packet {
            // A broken packet should not end playback.
            Some(p) => {
                let _ = dec.send_packet(p);
            }
            None => {
                let _ = dec.send_eof();
            }
        }

        while dec.receive_frame(&mut frame).is_ok() {
            if wanted.load(Ordering::SeqCst) != gen_ {
                continue 'outer;
            }
            let pts = frame.timestamp().map_or(0.0, |t| t as f64 * tb - start);
            if pts < skip_until {
                continue;
            }
            if !sent_info {
                sent_info = true;
                let _ = tx.send(Msg::Info(Info {
                    duration,
                    hardware: frame.format() == Pixel::D3D11,
                    codec: codec.to_string(),
                    size: (frame.width(), frame.height()),
                    still: false,
                    note: String::new(),
                }));
            }
            // Hand the decoded frame over; the decoder gets a fresh one on the next call.
            let mut job = ff::frame::Video::empty();
            unsafe { ffi::av_frame_move_ref(job.as_mut_ptr(), frame.as_mut_ptr()) };
            if jtx.send(Job::Frame(job, pts, gen_)).is_err() {
                return Ok(());
            }
        }

        if eof {
            if !sent_info && gen_ <= 1 {
                return Err(ff::Error::InvalidData);
            }
            if jtx.send(Job::End(gen_)).is_err() {
                return Ok(());
            }
            // Sleep until asked to seek again.
            match seek_rx.recv() {
                Ok(s) => {
                    pending = Some(s);
                    // A finished decoder must be flushed even for time zero.
                    seek_to(input, s.1 + start)?;
                    dec.flush();
                }
                Err(_) => return Ok(()),
            }
        }
    }
}


/// Colour matrix (0 BT.601, 1 BT.709, 2 BT.2020) and transfer curve (0 SDR, 1 PQ, 2 HLG) from the
/// stream's tags; untagged video follows its size.
pub fn colour_tags(
    space: ff::color::Space,
    transfer: ff::color::TransferCharacteristic,
    height: u32,
) -> (u8, u8) {
    use ff::color::{Space, TransferCharacteristic as T};
    let curve = match transfer {
        T::SMPTE2084 => 1,
        T::ARIB_STD_B67 => 2,
        _ => 0,
    };
    let matrix = match space {
        Space::BT709 => 1,
        Space::BT2020NCL | Space::BT2020CL => 2,
        Space::BT470BG | Space::SMPTE170M => 0,
        _ if curve != 0 => 2,
        _ => u8::from(height >= 720),
    };
    (matrix, curve)
}

/// `src` holds the pixels (system memory), `meta` the decoded frame's colour tags.
fn to_nv12(
    src: &ff::frame::Video,
    meta: &ff::frame::Video,
    pts: f64,
    gen_: u32,
    scaler: &mut Option<(Pixel, u32, u32, scaling::Context)>,
) -> Result<Frame, ff::Error> {
    let (w, h) = (src.width(), src.height());
    // NV12 needs even sizes.
    let (ow, oh) = ((w + 1) & !1, (h + 1) & !1);
    let mut converted;
    let mut full = meta.color_range() == ff::color::Range::JPEG;
    // 10-bit stays 10-bit: P010 straight from the decoder, other deep layouts converted to it.
    let deep = matches!(
        src.format(),
        Pixel::P010LE | Pixel::YUV420P10LE | Pixel::YUV420P10BE | Pixel::YUV422P10LE | Pixel::YUV444P10LE
    ) || matches!(src.format(), Pixel::P016LE | Pixel::YUV420P12LE);
    let target = if deep { Pixel::P010LE } else { Pixel::NV12 };
    let nv12 = if src.format() == target && (w, h) == (ow, oh) {
        src
    } else {
        if !matches!(scaler, Some((f, sw, sh, _)) if *f == src.format() && *sw == w && *sh == h) {
            let ctx = scaling::Context::get(
                src.format(), w, h, target, ow, oh, scaling::Flags::BILINEAR,
            )?;
            *scaler = Some((src.format(), w, h, ctx));
        }
        converted = ff::frame::Video::empty();
        scaler.as_mut().unwrap().3.run(src, &mut converted)?;
        full = false; // swscale output is limited range
        &converted
    };
    let plane = |i: usize, rows: u32| {
        let bytes = if deep { 2 } else { 1 };
        let (stride, data, row) = (nv12.stride(i), nv12.data(i), ow as usize * bytes);
        let mut v = take_buffer();
        if stride == row {
            v.extend_from_slice(&data[..row * rows as usize]);
            return v;
        }
        v.reserve(row * rows as usize);
        for y in 0..rows as usize {
            v.extend_from_slice(&data[y * stride..y * stride + row]);
        }
        v
    };
    let (matrix, transfer) = colour_tags(
        meta.color_space(),
        meta.color_transfer_characteristic(),
        h,
    );
    let pixels = Pixels::Nv12 { y: plane(0, oh), uv: plane(1, oh / 2), deep, matrix, transfer, full };
    Ok(Frame { gen_, pts, w: ow, h: oh, pixels })
}

#[cfg(test)]
mod tests {
    use super::*;
    use ff::color::{Space, TransferCharacteristic as T};

    #[test]
    fn download_thread_skips_frames_of_an_old_seek() {
        let (jtx, jrx) = sync_channel(4);
        let (tx, rx) = sync_channel(4);
        let wanted = AtomicU32::new(2);
        jtx.send(Job::Frame(ff::frame::Video::empty(), 0.0, 1)).unwrap();
        jtx.send(Job::End(2)).unwrap();
        drop(jtx);
        download_worker(jrx, &tx, &wanted, &|| {});
        drop(tx);
        let got: Vec<_> = rx.iter().collect();
        assert!(matches!(got.as_slice(), [Msg::End(2)]));
    }

    #[test]
    fn hdr_tags_select_bt2020_and_the_right_curve() {
        assert_eq!(colour_tags(Space::BT2020NCL, T::SMPTE2084, 2160), (2, 1));
        assert_eq!(colour_tags(Space::BT2020NCL, T::ARIB_STD_B67, 2160), (2, 2));
        // Untagged matrix but an HDR curve: still BT.2020.
        assert_eq!(colour_tags(Space::Unspecified, T::SMPTE2084, 2160), (2, 1));
    }

    #[test]
    fn standard_video_stays_sdr_and_follows_size_when_untagged() {
        assert_eq!(colour_tags(Space::BT709, T::BT709, 1080), (1, 0));
        assert_eq!(colour_tags(Space::SMPTE170M, T::SMPTE170M, 480), (0, 0));
        assert_eq!(colour_tags(Space::Unspecified, T::Unspecified, 1080), (1, 0));
        assert_eq!(colour_tags(Space::Unspecified, T::Unspecified, 576), (0, 0));
    }

    #[test]
    fn dropped_frames_give_their_buffers_back_for_reuse() {
        let frame = Frame {
            gen_: 0,
            pts: 0.0,
            w: 2,
            h: 2,
            pixels: Pixels::Nv12 {
                y: vec![0; 4096],
                uv: vec![0; 2048],
                deep: false,
                matrix: 1,
                transfer: 0,
                full: false,
            },
        };
        drop(frame);
        let reused = take_buffer();
        assert!(reused.is_empty(), "a reused buffer starts empty");
        assert!(reused.capacity() >= 2048, "but keeps its memory");
    }
}

#[cfg(test)]
mod hw_tests {
    use super::*;

    /// The static FFmpeg build once came out with no hardware decoding at all (2026-12-15):
    /// video still played, on the CPU, and only large files showed it.
    #[test]
    fn hardware_decoding_is_built_in_for_the_common_codecs() {
        use ff::codec::Id;
        for id in [Id::H264, Id::HEVC, Id::VP9, Id::MPEG2VIDEO] {
            // SAFETY: FFmpeg returns pointers to static tables, or null past the end.
            let found = unsafe {
                let codec = ffi::avcodec_find_decoder(id.into());
                assert!(!codec.is_null(), "no decoder for {id:?}");
                (0..)
                    .map(|i| ffi::avcodec_get_hw_config(codec, i))
                    .take_while(|c| !c.is_null())
                    .any(|c| (*c).device_type == ffi::AVHWDeviceType::D3D11VA)
            };
            assert!(found, "{id:?} has no D3D11VA hardware decoding");
        }
    }
}
