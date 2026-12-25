#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
mod bar;
mod dialog;
#[allow(dead_code)]
mod glass;
mod icon;
mod layout;
mod render;
mod still;
mod video;
mod window;

use eframe::egui::{self, Color32, Key, Sense};
use eframe::egui_wgpu;
use layout::View;
use render::{Draw, Gpu};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;
use video::{Frame, Msg, Video};

const ACCENT: Color32 = Color32::from_rgb(64, 156, 255);

#[derive(Default)]
struct Side {
    name: String,
    video: Option<Video>,
    info: Option<video::Info>,
    shown: Option<(u64, Arc<Frame>)>,
    next: Option<Frame>,
    ended: bool,
    error: Option<String>,
}

/// Command line options used to test and measure the build.
#[derive(Default)]
struct Test {
    /// Inputs the app feeds itself, so tests never touch the desktop: `--script "1.5=key:Space;3=drop:a.png|b.png"`.
    script: Vec<(f64, Act)>,
    seconds: Option<f64>,
    report: Option<PathBuf>,
    shot: Option<PathBuf>,
    /// With `--shot PREFIX`: after the time is up, draw this many pictures with the slider moved from
    /// the left edge to the right one, each saved as `PREFIX-000.ppm` and so on (for a README animation).
    sweep: Option<usize>,
}

/// Slider place of picture `i` of `n` in a sweep: 0 on the first, 1 on the last.
fn sweep_split(i: usize, n: usize) -> f32 {
    if n < 2 { 0.5 } else { i as f32 / (n - 1) as f32 }
}

/// Where to seek to show the frame before the one on screen. A seek shows the first frame at or
/// after its target, so the target sits one and a half frame spacings back (the spacing is read
/// from the next frame; 30 fps when unknown), which works at 24, 30 and 60 fps alike.
fn back_target(shown: f64, next: Option<f64>) -> f64 {
    let spacing = next.map(|n| n - shown).filter(|d| *d > 0.001).unwrap_or(1.0 / 30.0);
    (shown - 1.5 * spacing).max(0.0)
}

/// One scripted input.
#[derive(Clone, Debug, PartialEq)]
enum Act {
    Key(Key),
    Drop(Vec<PathBuf>),
}

/// A dropped file made by the test script, shaped like the one the window system hands over.
#[derive(Debug)]
struct ScriptedFile(PathBuf);

impl egui::DroppedFile for ScriptedFile {
    fn path(&self) -> &std::path::Path {
        &self.0
    }
    fn bytes(&self) -> Result<Vec<u8>, String> {
        std::fs::read(&self.0).map_err(|e| e.to_string())
    }
}

/// Parses `time=key:Name` and `time=drop:path|path`, separated by `;`. Bad items are skipped.
fn parse_script(text: &str) -> Vec<(f64, Act)> {
    let mut out: Vec<(f64, Act)> = text
        .split(';')
        .filter_map(|item| {
            let (t, act) = item.split_once('=')?;
            let t = t.trim().parse().ok()?;
            let (kind, arg) = act.split_once(':')?;
            let act = match kind.trim() {
                "key" => Act::Key(Key::from_name(arg.trim())?),
                "drop" => Act::Drop(arg.split('|').map(PathBuf::from).collect()),
                _ => return None,
            };
            Some((t, act))
        })
        .collect();
    out.sort_by(|a, b| a.0.total_cmp(&b.0));
    out
}

struct App {
    sides: [Side; 2],
    view: View,
    hw: bool,
    playing: bool,
    /// At the end of the video: start again (true) or stop on the last frame.
    looping: bool,
    clock: f64,
    offset: f64,
    last: Instant,
    last_move: Instant,
    settle: Settle,
    gen_: u32,
    /// Show the first frame after a seek even while paused.
    refresh: [bool; 2],
    serial: u64,
    start: Instant,
    first_frame: Option<f64>,
    frames: u64,
    dropped: u64,
    /// Updates where a side showed a picture over 0.1 s older than the clock, and the worst gap.
    late: u64,
    max_lag: f64,
    /// Worst age of a shown picture against the clock at the last update.
    lag_now: f64,
    bar: Option<bar::Bar>,
    /// The glass bar's rectangle at the last frame (logical px, canvas local).
    bar_rect: Option<[f32; 4]>,
    /// A press that started on the bar; the picture ignores it until it is let go.
    bar_drag: bool,
    /// Last pointer position (canvas px) the bar saw, for the test report.
    seen_pointer: Option<[f32; 2]>,
    /// Seconds the clock waited for slow decoding.
    stalled: f64,
    test: Test,
    shot_asked: bool,
    sweep_at: usize,
    sweep_placed: bool,
    sweep_busy: std::sync::Arc<std::sync::atomic::AtomicBool>,
    /// Scripted inputs fed so far (test report).
    scripted: usize,
    /// The open file dialog, while it is up.
    picking: Option<dialog::Picking>,
    /// Clicks are ignored until then (see `dialog::QUIET`).
    quiet_until: Instant,
}

impl App {
    fn open(&mut self, i: usize, path: PathBuf, ctx: &egui::Context) {
        let c = ctx.clone();
        let video = Video::open(path.clone(), self.hw, move || c.request_repaint());
        self.adopt(i, &path, video);
    }

    fn adopt(&mut self, i: usize, path: &std::path::Path, video: Video) {
        self.sides[i] = Side {
            name: path.file_name().unwrap_or_default().to_string_lossy().into_owned(),
            video: Some(video),
            ..Default::default()
        };
        // A new file starts upright.
        self.view.turns[i] = 0;
        // Restart both so they stay paired.
        self.seek(0.0);
    }

    /// Turn a picture a quarter clockwise (or back) and fit it again.
    fn turn(&mut self, i: usize, back: bool) {
        let t = &mut self.view.turns[i];
        *t = (*t + if back { 3 } else { 1 }) & 3;
        self.view.zoom = 1.0;
        self.view.pan = [0.0, 0.0];
    }

    fn duration(&self) -> f64 {
        self.sides.iter().filter_map(|s| s.info.as_ref()).map(|i| i.duration).fold(0.0, f64::max)
    }

    fn seek(&mut self, t: f64) {
        // Durations are unknown until the files are open, so only clamp once known.
        let end = self.duration();
        self.clock = if end > 0.0 { t.clamp(0.0, end) } else { t.max(0.0) };
        self.gen_ += 1;
        for (i, s) in self.sides.iter_mut().enumerate() {
            if let Some(v) = &s.video {
                let target = if i == 1 { (self.clock + self.offset).max(0.0) } else { self.clock };
                v.seek(self.gen_, target);
                s.next = None;
                s.ended = false;
                self.refresh[i] = true;
            }
        }
    }

    /// Move every side forward to the clock.
    fn advance(&mut self) {
        self.lag_now = 0.0;
        for (i, s) in self.sides.iter_mut().enumerate() {
            let Some(v) = &s.video else { continue };
            let target = if i == 1 { self.clock + self.offset } else { self.clock };
            let mut taken: Option<Frame> = None;
            loop {
                if s.next.is_none() {
                    match v.rx.try_recv() {
                        Ok(Msg::Frame(f)) if f.gen_ == self.gen_ => s.next = Some(f),
                        Ok(Msg::Frame(_)) => continue,
                        Ok(Msg::Info(info)) => {
                            s.info = Some(info);
                            continue;
                        }
                        Ok(Msg::End(g)) => {
                            if g == self.gen_ {
                                s.ended = true;
                                self.refresh[i] = false;
                            }
                            continue;
                        }
                        Ok(Msg::Error(e)) => {
                            s.error = Some(e);
                            self.refresh[i] = false;
                            continue;
                        }
                        Err(_) => break,
                    }
                }
                if self.refresh[i] {
                    self.refresh[i] = false;
                    taken = s.next.take();
                    break;
                }
                if !s.next.as_ref().is_some_and(|f| f.pts <= target + 0.002) {
                    break;
                }
                if taken.is_some() {
                    self.dropped += 1;
                }
                taken = s.next.take();
            }
            if let Some(f) = taken {
                self.serial += 1;
                self.frames += 1;
                s.shown = Some((self.serial, Arc::new(f)));
            }
            // Behind only when the next picture has not arrived: one that is held for long
            // (a GIF pause) is on time however old it gets.
            if self.playing && !s.ended && s.next.is_none() {
                if let Some((_, f)) = &s.shown {
                    if f.gen_ == self.gen_ {
                        let lag = target - f.pts;
                        self.lag_now = self.lag_now.max(lag);
                        self.max_lag = self.max_lag.max(lag);
                        self.late += u64::from(lag > 0.1);
                    }
                }
            }
        }
    }

    /// Play or pause. Playing from the very end (looping off) starts again from 0.
    fn play_or_restart(&mut self) {
        let d = self.duration();
        if !self.playing && d > 0.1 && self.clock >= d {
            self.seek(0.0);
        }
        self.playing = !self.playing;
    }

    fn step(&mut self, forward: bool) {
        self.playing = false;
        trace(self.start, &format!("step fwd={forward} clock={:.3} shown={:?} next={:?}", self.clock, self.sides[0].shown.as_ref().map(|f| f.1.pts), self.sides[0].next.as_ref().map(|f| f.pts)));
        if forward {
            if let Some(f) = &self.sides[0].next {
                self.clock = f.pts;
            }
        } else if let Some((_, f)) = &self.sides[0].shown {
            let next = self.sides[0].next.as_ref().map(|n| n.pts);
            let t = back_target(f.pts, next);
            self.seek(t);
        }
    }

    fn pick(&mut self, i: usize, ctx: &egui::Context) {
        if self.picking.is_none() {
            self.picking = Some(dialog::Picking::start(i, ctx));
        }
    }

    fn poll_dialog(&mut self, ctx: &egui::Context) {
        let Some(picking) = &mut self.picking else { return };
        let Some(choice) = picking.poll(ctx.input(|i| i.focused)) else {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
            return;
        };
        let side = picking.side;
        self.picking = None;
        self.quiet_until = Instant::now() + dialog::QUIET;
        if let Some(p) = choice {
            self.open(side, p, ctx);
        }
    }

    fn keys(&mut self, ctx: &egui::Context) {
        let pressed = |k| ctx.input(|i| i.key_pressed(k));
        if pressed(Key::Space) {
            self.play_or_restart();
        }
        if pressed(Key::L) {
            self.looping = !self.looping;
        }
        if pressed(Key::ArrowRight) {
            self.seek(self.clock + 5.0);
        }
        if pressed(Key::ArrowLeft) {
            self.seek(self.clock - 5.0);
        }
        if pressed(Key::Period) {
            self.step(true);
        }
        if pressed(Key::Comma) {
            self.step(false);
        }
        let numbers = [Key::Num1, Key::Num2, Key::Num3, Key::Num4, Key::Num5];
        for (i, k) in numbers.into_iter().enumerate() {
            if pressed(k) {
                self.view.mode = i as u32;
            }
        }
        if pressed(Key::Tab) {
            self.view.mode = if self.view.mode == 3 { 4 } else { 3 };
        }
        if pressed(Key::S) {
            self.sides.swap(0, 1);
            self.view.turns.swap(0, 1);
            self.seek(self.clock);
        }
        // Q turns the left picture, E the right one; Shift turns back.
        let back = ctx.input(|i| i.modifiers.shift);
        if pressed(Key::Q) {
            self.turn(0, back);
        }
        if pressed(Key::E) {
            self.turn(1, back);
        }
        if pressed(Key::N) {
            self.view.smooth = !self.view.smooth;
        }
        if pressed(Key::Z) {
            self.actual_size();
        }
        if pressed(Key::R) {
            self.view.zoom = 1.0;
            self.view.pan = [0.0, 0.0];
        }
        if pressed(Key::Escape) && ctx.input(|i| i.viewport().fullscreen.unwrap_or(false)) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(false));
        }
        if pressed(Key::F) {
            let full = ctx.input(|i| i.viewport().fullscreen.unwrap_or(false));
            ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(!full));
        }
        let drop: Vec<PathBuf> =
            ctx.input(|i| i.raw.dropped_files.iter().filter_map(|f| Some(f.path().to_path_buf()).filter(|p| !p.as_os_str().is_empty())).collect());
        if drop.len() >= 2 {
            self.open(0, drop[0].clone(), ctx);
            self.open(1, drop[1].clone(), ctx);
        } else if let Some(p) = drop.first() {
            // One file goes to the empty side, else to the side under the pointer.
            let right = ctx.input(|i| {
                i.pointer.latest_pos().is_some_and(|m| m.x > i.viewport_rect().center().x)
            });
            let i = if self.sides[0].video.is_none() {
                0
            } else if self.sides[1].video.is_none() {
                1
            } else {
                right as usize
            };
            self.open(i, p.clone(), ctx);
        }
    }

    fn canvas(&mut self, ui: &mut egui::Ui) {
        let rect = ui.max_rect();
        let r = ui.interact(rect, ui.scope_id().with("canvas"), Sense::click_and_drag());
        let ppp = ui.ctx().pixels_per_point();
        self.view.canvas = [rect.width() * ppp, rect.height() * ppp];
        let glass = self.glass_bar(ui, rect, ppp);
        let blocked = glass.1;
        let scroll = ui.input(|i| i.smooth_scroll_delta().y);
        if !blocked && r.hovered() && scroll != 0.0 {
            // Small pictures at actual size sit below zoom 1.
            let low = self.one_to_one().map_or(1.0, |z| z.min(1.0));
            let old = self.view.zoom;
            let new = (old * (scroll * 0.004).exp()).clamp(low, 256.0);
            // Keep the point under the pointer where it is.
            if let Some(m) = r.hover_pos() {
                let at = [(m.x - rect.left()) / rect.width(), (m.y - rect.top()) / rect.height()];
                let before = self.view.hit(at, self.aspects()).1;
                self.view.zoom = new;
                let after = self.view.hit(at, self.aspects()).1;
                self.view.pan[0] += before[0] - after[0];
                self.view.pan[1] += before[1] - after[1];
            }
            self.view.zoom = new;
        }
        // Left drag moves the slider; right or middle drag pans.
        if blocked {
        } else if r.dragged_by(egui::PointerButton::Secondary) || r.dragged_by(egui::PointerButton::Middle) {
            let d = r.drag_delta();
            // How much of the picture a step across the canvas covers, from the same mapping as drawing.
            let aspects = self.aspects();
            let from = self.view.hit([0.1, 0.1], aspects).1;
            let to = self.view.hit([0.2, 0.2], aspects).1;
            self.view.pan[0] -= d.x / rect.width() * (to[0] - from[0]) / 0.1;
            self.view.pan[1] -= d.y / rect.height() * (to[1] - from[1]) / 0.1;
        } else if self.view.mode == 0 && (r.dragged() || r.clicked()) {
            if let Some(p) = r.interact_pointer_pos() {
                self.view.split = ((p.x - rect.left()) / rect.width()).clamp(0.0, 1.0);
            }
        }
        let frames = [0, 1].map(|i| self.sides[i].shown.clone());
        ui.painter()
            .add(egui_wgpu::Callback::new_paint_callback(rect, Draw { view: self.view, glass: glass.0, frames }));
    }

    /// The text of a side's name tag: its name and what was opened.
    fn tag(&self, i: usize) -> String {
        let s = &self.sides[i];
        if s.video.is_none() {
            return String::new();
        }
        let extra = match (&s.error, &s.info) {
            (Some(e), _) => e.clone(),
            (None, Some(info)) => {
                let (w, h) = info.size;
                let how = match (info.still, info.hardware) {
                    (true, _) if info.note.is_empty() => String::new(),
                    (true, _) => format!("  ·  {}", info.note),
                    (false, true) => "  GPU".into(),
                    (false, false) => "  CPU".into(),
                };
                format!("{} {w}×{h}{how}", info.codec)
            }
            _ => "loading".into(),
        };
        format!("{}  {}  ·  {extra}", ["L", "R"][i], s.name)
    }

    /// Build the glass controls for this frame and carry out what was clicked. Returns the frame
    /// for the glass pass and whether the pointer is busy with the controls.
    fn glass_bar(&mut self, ui: &egui::Ui, rect: egui::Rect, ppp: f32) -> (Option<glass::engine::Frame>, bool) {
        let ctx = ui.ctx().clone();
        let Some(mut bar) = self.bar.take() else { return (None, false) };
        let pointer = ctx.input(|i| i.pointer.latest_pos()).map(|p| [p.x - rect.left(), p.y - rect.top()]);
        let (pressed, released) = ctx.input(|i| (i.pointer.primary_pressed(), i.pointer.primary_released()));
        if pointer.is_some() {
            self.seen_pointer = pointer;
        }
        let over = |r: Option<[f32; 4]>, p: Option<[f32; 2]>| {
            matches!((r, p), (Some([x, y, w, h]), Some(p)) if p[0] >= x && p[0] < x + w && p[1] >= y && p[1] < y + h)
        };
        if pressed && over(self.bar_rect, pointer) {
            self.bar_drag = true;
        }
        let blocked = self.bar_drag || over(self.bar_rect, pointer);
        let empty = self.sides.iter().all(|s| s.video.is_none());
        let video = self.sides.iter().any(|s| s.info.as_ref().is_some_and(|i| !i.still));
        let full = ctx.input(|i| i.viewport().fullscreen.unwrap_or(false));
        // The window changed size: a still picture asks for no repaint, so the screen stayed black.
        if self.settle.tick(full, Instant::now()) {
            ctx.request_repaint_after(std::time::Duration::from_millis(16));
        }
        let idle = self.last_move.elapsed().as_secs_f32();
        let y = pointer.map(|p| p[1]);
        let shown = bar_shown(full, empty, idle, y, rect.height(), self.bar_drag);
        // Nothing else redraws a still picture: come back to hide the panel.
        if shown && !full && idle <= REST {
            ctx.request_repaint_after(std::time::Duration::from_secs_f32(REST - idle + 0.05));
        }
        let built = bar.build(&bar::Input {
            canvas: [rect.width(), rect.height()],
            scale: ppp,
            pointer,
            pressed: pressed && blocked,
            released,
            clock: self.clock,
            duration: self.duration(),
            playing: self.playing,
            looping: self.looping,
            video,
            mode: self.view.mode,
            gain: self.view.gain,
            offset: self.offset,
            show_bar: shown,
            full,
            tags: [self.tag(0), self.tag(1)],
        });
        self.bar = Some(bar);
        self.bar_rect = built.bar;
        if released {
            self.bar_drag = false;
        }
        for act in built.acts {
            match act {
                bar::Act::Seek(t) => self.seek(t),
                bar::Act::TogglePlay => self.play_or_restart(),
                bar::Act::Loop => self.looping = !self.looping,
                bar::Act::Open(i) => self.pick(i, &ctx),
                bar::Act::Mode(m) => self.view.mode = m,
                bar::Act::Gain(g) => self.view.gain = g,
                bar::Act::Offset(o) => {
                    self.offset = o;
                    self.seek(self.clock);
                }
                bar::Act::Fullscreen => ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(!full)),
                bar::Act::Turn(i) => self.turn(i, false),
                bar::Act::Fit => {
                    self.view.zoom = 1.0;
                    self.view.pan = [0.0, 0.0];
                }
            }
        }
        if built.animating {
            ctx.request_repaint();
        }
        (Some(built.frame), blocked)
    }

    fn sizes(&self) -> [Option<(u32, u32)>; 2] {
        [0, 1].map(|i| self.sides[i].shown.as_ref().map(|(_, f)| (f.w, f.h)))
    }

    fn aspects(&self) -> [f32; 2] {
        self.view.aspects(self.sizes())
    }

    /// The zoom at which the first picture shows one source pixel per screen pixel.
    fn one_to_one(&self) -> Option<f32> {
        let k = usize::from(self.sizes()[0].is_none());
        let (w, _) = self.view.shown(k, self.sizes()[k]?);
        let aspect = self.aspects()[k];
        let mut v = self.view;
        v.zoom = 1.0;
        Some(v.density(w, aspect))
    }

    fn actual_size(&mut self) {
        if let Some(z) = self.one_to_one() {
            self.view.zoom = z;
        }
    }

    fn measure(&mut self, ctx: &egui::Context) {
        let opened = self.sides.iter().any(|s| s.video.is_some());
        if self.first_frame.is_none()
            && opened
            && self.sides.iter().all(|s| s.video.is_none() || s.shown.is_some())
        {
            self.first_frame = Some(self.start.elapsed().as_secs_f64());
            trace(self.start, "first picture drawn");
        }
        let Some(limit) = self.test.seconds else { return };
        ctx.request_repaint_after(std::time::Duration::from_millis(50));
        if let (Some(n), Some(prefix)) = (self.test.sweep, self.test.shot.clone()) {
            if self.start.elapsed().as_secs_f64() < limit || self.sweep_busy.load(std::sync::atomic::Ordering::SeqCst) {
                return;
            }
            if self.sweep_at >= n {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                return;
            }
            if !self.sweep_placed {
                // one drawn frame with the slider in its place, then the picture is taken
                self.view.split = sweep_split(self.sweep_at, n);
                self.sweep_placed = true;
                ctx.request_repaint();
                return;
            }
            self.sweep_placed = false;
            let file = PathBuf::from(format!("{}-{:03}.ppm", prefix.display(), self.sweep_at));
            self.sweep_at += 1;
            self.sweep_busy.store(true, std::sync::atomic::Ordering::SeqCst);
            let (busy, c) = (self.sweep_busy.clone(), ctx.clone());
            ctx.request_screenshot(move |image| {
                let mut out = format!("P6\n{} {}\n255\n", image.width(), image.height()).into_bytes();
                out.extend(image.pixels().iter().flat_map(|p| [p.r(), p.g(), p.b()]));
                let _ = std::fs::write(file, out);
                busy.store(false, std::sync::atomic::Ordering::SeqCst);
                c.request_repaint();
            });
            return;
        }
        if self.start.elapsed().as_secs_f64() < limit || self.shot_asked {
            return;
        }
        self.shot_asked = true;
        trace(self.start, "test time is up, closing");
        if let Some(path) = &self.test.report {
            let info: Vec<String> = self
                .sides
                .iter()
                .map(|s| {
                    let pts = s.shown.as_ref().map_or(-1.0, |f| f.1.pts);
                    let codec = s.info.as_ref().map(|i| (i.codec.clone(), i.hardware));
                    format!("{codec:?} pts={pts:.3} err={:?}", s.error)
                })
                .collect();
            let text = format!(
                "first_frames_s={:.3}\nran_s={:.2}\nclock_s={:.3}\nframes_shown={}\nframes_dropped={}\nlate_updates={}\nmax_lag_s={:.3}\nstalled_s={:.2}\npointer={:?} bar={:?} canvas={:?}\nview=mode:{} zoom:{:.3} pan:{:.3},{:.3} split:{:.3} smooth:{}\nstate=playing:{} loop:{} fullscreen:{} scripted:{}\nnames={:?}\nsides={info:?}\n",
                self.first_frame.unwrap_or(-1.0),
                self.start.elapsed().as_secs_f64(),
                self.clock,
                self.frames,
                self.dropped,
                self.late,
                self.max_lag,
                self.stalled,
                self.seen_pointer,
                self.bar_rect,
                self.view.canvas,
                self.view.mode,
                self.view.zoom,
                self.view.pan[0],
                self.view.pan[1],
                self.view.split,
                self.view.smooth,
                self.playing,
                self.looping,
                ctx.input(|i| i.viewport().fullscreen.unwrap_or(false)),
                self.scripted,
                self.sides.iter().map(|s| s.name.clone()).collect::<Vec<_>>(),
            );
            let _ = std::fs::write(path, text);
        }
        let Some(path) = self.test.shot.clone() else {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        };
        let c = ctx.clone();
        ctx.request_screenshot(move |image| {
            let mut out = format!("P6\n{} {}\n255\n", image.width(), image.height()).into_bytes();
            out.extend(image.pixels().iter().flat_map(|p| [p.r(), p.g(), p.b()]));
            let _ = std::fs::write(path, out);
            c.send_viewport_cmd(egui::ViewportCommand::Close);
            c.request_repaint();
        });
    }
}

impl eframe::App for App {
    fn raw_input_hook(&mut self, _ctx: &egui::Context, raw: &mut egui::RawInput) {
        // A click on the app while the file dialog is up only cancels the dialog.
        if self.picking.is_some() || Instant::now() < self.quiet_until {
            raw.events.retain(|e| !matches!(e, egui::Event::PointerButton { .. }));
        }
        // Script times count from the first drawn picture, so they never race startup.
        // With nothing open there is no first picture, so use a fixed 0.5 s for the window to appear.
        let first = match self.first_frame {
            Some(f) => f,
            None if self.sides.iter().all(|s| s.video.is_none()) => 0.5,
            None => return,
        };
        let now = self.start.elapsed().as_secs_f64() - first;
        while self.test.script.first().is_some_and(|(t, _)| *t <= now) {
            let (_, act) = self.test.script.remove(0);
            self.scripted += 1;
            match act {
                Act::Key(key) => {
                    for pressed in [true, false] {
                        raw.events.push(egui::Event::Key {
                            key,
                            physical_key: Some(key),
                            pressed,
                            repeat: false,
                            modifiers: egui::Modifiers::NONE,
                        });
                    }
                }
                Act::Drop(paths) => raw
                    .dropped_files
                    .extend(paths.into_iter().map(|p| Arc::new(ScriptedFile(p)) as egui::DroppedFileHandle)),
            }
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let now = Instant::now();
        let dt = (now - self.last).as_secs_f64().min(0.1);
        self.last = now;
        if ctx.input(|i| i.pointer.velocity() != egui::Vec2::ZERO || i.pointer.any_down()) {
            self.last_move = now;
        }
        self.poll_dialog(&ctx);
        self.keys(&ctx);
        // Hold the clock until every side has delivered its frame.
        if self.playing && !self.refresh.iter().any(|r| *r) {
            let (clock, waited) = clock_step(self.clock, dt, self.lag_now);
            self.clock = clock;
            self.stalled += waited;
            match at_end(self.clock, self.duration(), self.looping) {
                End::Loop => self.seek(0.0),
                End::Stop(t) => {
                    self.clock = t;
                    self.playing = false;
                }
                End::Play => {}
            }
        }
        self.advance();
        self.canvas(ui);
        if self.sides.iter().all(|s| s.video.is_none()) {
            ui.painter().text(
                ui.max_rect().center(),
                egui::Align2::CENTER_CENTER,
                "Drop two images or videos here",
                egui::FontId::proportional(22.0),
                Color32::GRAY,
            );
        }
        // Redraw only while something is moving.
        let moving = self.sides.iter().any(|s| s.video.is_some() && !s.ended && s.error.is_none());
        if self.playing && moving {
            ctx.request_repaint();
        }
        self.measure(&ctx);
    }
}

/// The panel is called up within this distance of the bottom edge (logical px).
const REVEAL: f32 = 200.0;
/// In a window it also shows while the pointer moves, and this long after.
const REST: f32 = 2.0;

/// Whether to draw the panel. `idle`: seconds since the pointer moved; `y`: its height on a
/// canvas `height` tall. Full screen shows it only when asked for, like the dock.
fn bar_shown(full: bool, empty: bool, idle: f32, y: Option<f32>, height: f32, dragging: bool) -> bool {
    empty || dragging || y.is_some_and(|y| y >= height - REVEAL) || (!full && idle <= REST)
}

/// Longest a shown picture may trail the clock before the clock waits for the decoders.
const MAX_LAG: f64 = 0.1;

/// What the player does when the clock reaches the end of the video.
#[derive(Debug, PartialEq)]
enum End {
    Play,
    /// Back to the start, still playing.
    Loop,
    /// Stop at this time (the end).
    Stop(f64),
}

fn at_end(clock: f64, duration: f64, looping: bool) -> End {
    if duration <= 0.1 || clock < duration {
        End::Play
    } else if looping {
        End::Loop
    } else {
        End::Stop(duration)
    }
}

/// Advance the clock by `dt`, unless a side is more than `MAX_LAG` behind: then it waits, so both
/// sides stay in step and play slower instead of skipping. Returns the new clock and time waited.
fn clock_step(clock: f64, dt: f64, lag: f64) -> (f64, f64) {
    if lag > MAX_LAG {
        (clock, dt)
    } else {
        (clock + dt, 0.0)
    }
}

/// The last start-up or shutdown stage reached, for the test watchdog.
static STAGE: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());

/// In test mode (`--seconds N`), a run that is still alive 12 s after it should have ended is
/// stuck: write where it stopped to the report and exit with code 3 instead of lingering.
fn watchdog(seconds: f64, report: Option<PathBuf>, start: Instant) {
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_secs_f64(seconds + 12.0));
        let stage = STAGE.lock().map(|s| s.clone()).unwrap_or_default();
        let text = format!("HUNG after {:.1} s; last stage: {stage}\n", start.elapsed().as_secs_f64());
        eprintln!("{text}");
        if let Some(p) = report {
            let _ = std::fs::write(p, text);
        }
        std::process::exit(3);
    });
}

fn trace(start: Instant, what: &str) {
    if let Ok(mut s) = STAGE.lock() {
        *s = format!("{what} at {:.0} ms", start.elapsed().as_secs_f64() * 1000.0);
    }
    if std::env::var_os("SBS_TRACE").is_some() {
        eprintln!("{:7.1} ms  {what}", start.elapsed().as_secs_f64() * 1000.0);
    }
}

fn main() -> eframe::Result {
    let start = Instant::now();
    ffmpeg_the_third::init().ok();
    trace(start, "ffmpeg init done");
    let mut files = Vec::new();
    let mut test = Test::default();
    let (mut hw, mut mode, mut playing, mut at, mut looping) = (true, 0, true, 0.0, true);
    let mut gpu = std::env::var("SBS_GPU").unwrap_or_else(|_| "auto".into());
    let mut args = std::env::args_os().skip(1);
    while let Some(a) = args.next() {
        let mut value =
            || args.next().map(|v| v.to_string_lossy().into_owned()).unwrap_or_default();
        match a.to_str() {
            Some("--seconds") => test.seconds = value().parse().ok(),
            Some("--script") => test.script = parse_script(&value()),
            Some("--report") => test.report = Some(value().into()),
            Some("--shot") => test.shot = Some(value().into()),
            Some("--sweep") => test.sweep = value().parse().ok(),
            Some("--mode") => mode = value().parse().unwrap_or(0),
            Some("--at") => at = value().parse().unwrap_or(0.0),
            Some("--paused") => playing = false,
            Some("--no-loop") => looping = false,
            Some("--software") => hw = false,
            Some("--gpu") => gpu = value(),
            Some("--version") => {
                println!("slidediff {}", env!("CARGO_PKG_VERSION"));
                return Ok(());
            }
            _ => files.push(PathBuf::from(a)),
        }
    }
    // Start decoding now so it overlaps with window and GPU start-up.
    let ctx_slot: std::sync::Arc<std::sync::OnceLock<egui::Context>> = Default::default();
    if let Some(sec) = test.seconds {
        watchdog(sec, test.report.clone(), start);
    }
    let early: Vec<(PathBuf, Video)> = files
        .into_iter()
        .take(2)
        .map(|f| {
            let slot = ctx_slot.clone();
            let v = Video::open(f.clone(), hw, move || {
                if let Some(c) = slot.get() {
                    c.request_repaint()
                }
            });
            (f, v)
        })
        .collect();
    let any_video = early.iter().any(|(f, _)| still::is_video(f));
    let input = std::sync::Arc::new(std::sync::Mutex::new(Some((early, test))));
    // First try the chosen GPU set-up; if the machine cannot start it, retry with wgpu's defaults.
    let mut attempt = 0;
    loop {
        let mut options = eframe::NativeOptions {
            viewport: egui::ViewportBuilder::default()
                .with_inner_size([1280.0, 760.0])
                .with_icon(egui::IconData { rgba: icon::pixels(64), width: 64, height: 64 })
                .with_title(concat!("SlideDiff ", env!("CARGO_PKG_VERSION"))),
            ..Default::default()
        };
        if attempt == 0 {
            options.wgpu_options.wgpu_setup = gpu_setup(&gpu, any_video);
        }
        let (shared, ctx_slot) = (input.clone(), ctx_slot.clone());
        let result = eframe::run_native(
            "SlideDiff",
            options,
        Box::new(move |cc| {
            let (early, test) = shared.lock().unwrap().take().ok_or("already started")?;
            trace(start, "window and GPU ready (creator called)");
            window::black_background_of(cc);
            let state = cc.wgpu_render_state.as_ref().ok_or("wgpu is not available")?;
            let gpu = Gpu::new(state);
            trace(start, "pipeline built");
            state.renderer.write().callback_resources.insert(gpu);
            let mut v = egui::Visuals::dark();
            v.selection.bg_fill = ACCENT;
            v.selection.stroke.color = Color32::WHITE;
            v.window_fill = Color32::from_black_alpha(215);
            cc.egui_ctx.set_visuals(v);
            let mut app = App {
                sides: Default::default(),
                view: View { split: 0.5, mode, gain: 4.0, canvas: [1.0; 2], zoom: 1.0, pan: [0.0; 2], smooth: false, turns: [0; 2] },
                hw,
                playing,
                looping,
                clock: 0.0,
                offset: 0.0,
                last: Instant::now(),
                last_move: Instant::now(),
                settle: Settle::default(),
                gen_: 0,
                refresh: [false; 2],
                serial: 0,
                start,
                first_frame: None,
                frames: 0,
                dropped: 0,
                late: 0,
                max_lag: 0.0,
                lag_now: 0.0,
                bar: bar::Bar::new(),
                bar_rect: None,
                bar_drag: false,
                seen_pointer: None,
                stalled: 0.0,
                test,
                shot_asked: false,
                sweep_at: 0,
                sweep_placed: false,
                sweep_busy: Default::default(),
                scripted: 0,
                picking: None,
                quiet_until: Instant::now(),
            };
            let _ = ctx_slot.set(cc.egui_ctx.clone());
            for (i, (f, v)) in early.into_iter().enumerate() {
                app.adopt(i, &f, v);
            }
            cc.egui_ctx.request_repaint();
            if at > 0.0 {
                app.seek(at);
            }
            Ok(Box::new(app))
        }),
        );
        trace(start, "window loop ended");
        match result {
            Err(e) if attempt == 0 && input.lock().unwrap().is_some() => {
                eprintln!("GPU set-up '{gpu}' failed ({e}); retrying with defaults");
                attempt += 1;
            }
            other => return other,
        }
    }
}

/// `auto` and `high`: the strong GPU (the low-power one blacked the screen out in full screen on
/// the AMD Vulkan path). `low` picks the light one by hand.
fn gpu_setup(mode: &str, video: bool) -> egui_wgpu::WgpuSetup {
    use egui_wgpu::wgpu::{Backends, PowerPreference};
    let mut c = egui_wgpu::WgpuSetupCreateNew::without_display_handle();
    match (mode, video) {
        // The strong GPU for pictures too: the light one (Vulkan on the integrated AMD GPU that
        // drives the screen) blacked the whole screen out when the window went full screen.
        ("low", _) => {
            c.instance_descriptor.backends = Backends::VULKAN;
            c.power_preference = PowerPreference::LowPower;
        }
        _ => c.power_preference = PowerPreference::HighPerformance,
    }
    // 10-bit video needs 16-bit textures where the GPU has them.
    let base = c.device_descriptor.clone();
    c.device_descriptor = std::sync::Arc::new(move |adapter| {
        let mut d = base(adapter);
        d.required_features |= adapter.features() & egui_wgpu::wgpu::Features::TEXTURE_FORMAT_16BIT_NORM;
        d
    });
    egui_wgpu::WgpuSetup::CreateNew(c)
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui_wgpu::wgpu::{Backends, PowerPreference};

    fn create(mode: &str, video: bool) -> egui_wgpu::WgpuSetupCreateNew {
        match gpu_setup(mode, video) {
            egui_wgpu::WgpuSetup::CreateNew(c) => c,
            _ => panic!("expected a new set-up"),
        }
    }

    #[test]
    fn auto_uses_the_strong_gpu_for_pictures_and_video() {
        let (still, video) = (create("auto", false), create("auto", true));
        assert_eq!((still.power_preference, video.power_preference), (PowerPreference::HighPerformance, PowerPreference::HighPerformance));
    }

    #[test]
    fn a_sweep_moves_the_slider_from_edge_to_edge() {
        assert_eq!((sweep_split(0, 5), sweep_split(2, 5), sweep_split(4, 5)), (0.0, 0.5, 1.0));
        assert!((0..9).map(|i| sweep_split(i, 10)).collect::<Vec<_>>().windows(2).all(|w| w[0] < w[1]));
        assert_eq!(sweep_split(0, 1), 0.5);
    }

    #[test]
    fn clock_waits_for_slow_decoding_and_runs_freely_otherwise() {
        assert_eq!(clock_step(10.0, 0.016, 0.0), (10.016, 0.0));
        assert_eq!(clock_step(10.0, 0.016, MAX_LAG), (10.016, 0.0));
        assert_eq!(clock_step(10.0, 0.016, 1.5), (10.0, 0.016));
    }

    #[test]
    fn manual_modes_override_auto() {
        assert_eq!(create("high", false).power_preference, PowerPreference::HighPerformance);
        // The removed `cpu` mode is now just the default.
        assert_eq!(create("cpu", false).power_preference, PowerPreference::HighPerformance);
        let low = create("low", false);
        assert_eq!((low.power_preference, low.instance_descriptor.backends), (PowerPreference::LowPower, Backends::VULKAN));
    }
}

#[cfg(test)]
mod script_tests {
    use super::*;

    #[test]
    fn script_is_parsed_sorted_and_bad_items_are_skipped() {
        let s = parse_script("2=key:F; 1=key:Space;3=drop:a.png|b.png;x=key:Q;4=key:Nope;5=wave:1");
        assert_eq!(
            s,
            vec![
                (1.0, Act::Key(Key::Space)),
                (2.0, Act::Key(Key::F)),
                (3.0, Act::Drop(vec!["a.png".into(), "b.png".into()])),
            ]
        );
    }
}

#[cfg(test)]
mod step_tests {
    use super::back_target;

    /// The frame a seek shows: the first one at or after the target.
    fn landing(fps: f64, shown_index: usize) -> usize {
        let shown = shown_index as f64 / fps;
        let target = back_target(shown, Some((shown_index + 1) as f64 / fps));
        (target * fps - 1e-6).ceil().max(0.0) as usize
    }

    #[test]
    fn stepping_back_goes_exactly_one_frame_at_any_frame_rate() {
        for fps in [24.0, 25.0, 30.0, 59.94, 60.0] {
            for shown in [1, 2, 10, 100] {
                assert_eq!(landing(fps, shown), shown - 1, "{fps} fps from frame {shown}");
            }
        }
    }

    #[test]
    fn stepping_back_at_the_start_stays_at_zero_and_works_without_a_next_frame() {
        assert_eq!(back_target(0.0, Some(0.04)), 0.0);
        assert!((back_target(1.0, None) - (1.0 - 1.5 / 30.0)).abs() < 1e-9);
    }
}

#[cfg(test)]
mod end_tests {
    use super::*;

    #[test]
    fn at_the_end_a_looping_video_starts_again_and_a_non_looping_one_stops() {
        assert_eq!(at_end(1.0, 2.0, true), End::Play);
        assert_eq!(at_end(1.0, 2.0, false), End::Play);
        assert_eq!(at_end(2.0, 2.0, true), End::Loop);
        assert_eq!(at_end(2.05, 2.0, false), End::Stop(2.0));
        // Still images and unknown lengths never end.
        assert_eq!(at_end(5.0, 0.0, false), End::Play);
    }
}

#[cfg(test)]
mod hide_tests {
    use super::bar_shown;

    #[test]
    fn full_screen_shows_the_panel_only_near_the_bottom() {
        assert!(!bar_shown(true, false, 0.0, Some(300.0), 900.0, false));
        assert!(!bar_shown(true, false, 0.0, None, 900.0, false));
        assert!(bar_shown(true, false, 60.0, Some(850.0), 900.0, false));
        assert!(bar_shown(true, false, 60.0, Some(300.0), 900.0, true), "a drag keeps it");
    }

    #[test]
    fn in_a_window_the_panel_hides_after_a_rest_unless_the_pointer_is_on_it() {
        assert!(bar_shown(false, false, 1.0, Some(300.0), 900.0, false));
        assert!(!bar_shown(false, false, 3.0, Some(300.0), 900.0, false));
        assert!(bar_shown(false, false, 3.0, Some(850.0), 900.0, false));
        assert!(bar_shown(false, true, 3.0, None, 900.0, false), "nothing open");
    }
}

/// After the window enters or leaves full screen, keep drawing for a moment: the first frames
/// at the new size can be lost, and a still picture would stay black until something else
/// asked for a repaint.
#[derive(Default)]
struct Settle {
    full: bool,
    until: Option<Instant>,
}

impl Settle {
    const FOR: std::time::Duration = std::time::Duration::from_millis(1500);

    /// True while the app should keep repainting.
    fn tick(&mut self, full: bool, now: Instant) -> bool {
        if full != self.full {
            self.full = full;
            self.until = Some(now + Self::FOR);
        }
        self.until.is_some_and(|u| now < u)
    }
}

#[cfg(test)]
mod settle_tests {
    use super::*;

    #[test]
    fn repaints_for_a_moment_after_full_screen_changes() {
        let (mut s, t0) = (Settle::default(), Instant::now());
        assert!(!s.tick(false, t0), "nothing changed");
        assert!(s.tick(true, t0), "entered full screen");
        assert!(s.tick(true, t0 + Settle::FOR / 2));
        assert!(!s.tick(true, t0 + Settle::FOR + std::time::Duration::from_millis(1)), "settled");
        assert!(s.tick(false, t0 + Settle::FOR * 2), "left full screen");
    }
}
