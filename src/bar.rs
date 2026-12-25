//! Compare's controls, drawn with the glass components (see `glass`): a glass pane with the
//! timeline, play, open, mode and offset controls, and glass name tags for the two pictures.
use crate::glass::engine::Frame;
use crate::glass::{self, Align, Glyph, Slab, Ui, Variant, id, text_width};
use std::sync::Arc;

/// The mode toggle: smaller than the engine's default picker.
const PICKER: glass::Picker = glass::Picker { bar: 34.0, px: 12.5, pad: 24.0 };
/// Space between the bar's controls.
const GAP: f32 = 18.0;
pub const MODES: [&str; 5] = ["Slider", "Side by side", "Difference", "L", "R"];

/// What the controls need to know each frame.
pub struct Input {
    /// Canvas size, logical px.
    pub canvas: [f32; 2],
    /// Physical px per logical px.
    pub scale: f32,
    /// Pointer in canvas logical px, if it is over the window.
    pub pointer: Option<[f32; 2]>,
    pub pressed: bool,
    pub released: bool,
    pub clock: f64,
    pub duration: f64,
    pub playing: bool,
    /// Start again at the end of the video.
    pub looping: bool,
    pub video: bool,
    pub mode: u32,
    pub gain: f32,
    pub offset: f64,
    /// Show the bar (it hides while a video plays and the pointer rests).
    pub show_bar: bool,
    pub full: bool,
    /// Name tags for A and B.
    pub tags: [String; 2],
}

pub enum Act {
    Seek(f64),
    TogglePlay,
    Loop,
    Open(usize),
    Mode(u32),
    Gain(f32),
    Offset(f64),
    Fit,
    Fullscreen,
    /// Turn a side a quarter clockwise.
    Turn(usize),
}

pub struct Built {
    pub frame: Frame,
    pub acts: Vec<Act>,
    pub animating: bool,
    /// The bar's rectangle (logical px) while it is shown, so the picture ignores clicks on it.
    pub bar: Option<[f32; 4]>,
}

pub struct Bar {
    ui: Ui,
    font: fontdue::Font,
    ink: (u64, Arc<Vec<u8>>),
}

fn clock(t: f64) -> String {
    let t = t.max(0.0);
    format!("{}:{:04.1}", (t / 60.0) as u32, t % 60.0)
}

impl Bar {
    pub fn new() -> Option<Self> {
        let dir = std::path::PathBuf::from(std::env::var_os("windir")?).join("Fonts");
        let bytes = std::fs::read(dir.join("segoeui.ttf")).ok()?;
        let font = fontdue::Font::from_bytes(bytes, fontdue::FontSettings::default()).ok()?;
        Some(Self { ui: { let mut u = Ui::new(); u.picker = PICKER; u }, font, ink: (0, Arc::new(Vec::new())) })
    }

    pub fn build(&mut self, i: &Input) -> Built {
        let s = i.scale;
        let [cw, ch] = i.canvas;
        match i.pointer {
            Some(p) => {
                self.ui.pointer(p);
            }
            None => {
                self.ui.leave();
            }
        }
        if i.pressed {
            self.ui.press();
        }
        if i.released {
            self.ui.release();
        }
        let font = &self.font;
        let button_width = |t: &str| text_width(font, t, 14.0) + 28.0;
        let mut f = self.ui.frame(s, font);
        let mut acts = Vec::new();

        // Name tags, top left and right.
        let tag = |f: &mut glass::Frame, text: &str, right: bool| {
            if text.is_empty() {
                return;
            }
            let w = (text_width(font, text, 13.0) + 24.0).min(cw * 0.45);
            let x = if right { cw - 14.0 - w } else { 14.0 };
            f.card([x, 14.0, w, 30.0]);
            f.text([x + w / 2.0, 29.0], text, 13.0, Align::Centre, 1.0);
        };
        tag(&mut f, &i.tags[0], false);
        tag(&mut f, &i.tags[1], true);

        let mut bar = None;
        let mut body_short = 40.0;
        let mut body = None;
        if i.show_bar {
            let timeline = i.duration > 0.1;
            let rows = if timeline { 2.0 } else { 1.0 };
            let (pad, row, gap) = (14.0, 44.0, 6.0);
            let h = pad * 2.0 + rows * row + (rows - 1.0) * gap;
            // widths of the second row
            let mode_w = MODES.iter().map(|m| text_width(font, m, PICKER.px) + PICKER.pad).sum::<f32>() + 8.0;
            let fit = button_width("Fit");
            // Videos also have the offset stepper.
            let offset_w = if i.video { 150.0 + GAP } else { 0.0 };
            let play = if i.video { 44.0 } else { 0.0 };
            let loop_w = if i.video { 44.0 } else { 0.0 };
            let row_w = play + loop_w + button_width("Open Left") + button_width("Open Right") + 2.0 * button_width("Turn L") + mode_w + offset_w + fit + 44.0 + (6.0 + 2.0 * f32::from(i.video)) * GAP;
            let w = (row_w + pad * 2.0).min(cw - 24.0).max(320.0);
            let x = (cw - w) / 2.0;
            let y = ch - 16.0 - h;
            bar = Some([x, y, w, h]);
            body_short = h.min(w) / 2.0;
            body = Some([x, y, w, h]);
            let mut top = y + pad;
            if timeline {
                let label = format!("{} / {}", clock(i.clock), clock(i.duration));
                let lw = text_width(font, &label, 13.0) + 8.0;
                let value = (i.clock / i.duration).clamp(0.0, 1.0) as f32;
                if let Some(v) = f.slider(id("timeline"), [x + pad, top, w - pad * 2.0 - lw - 10.0, row], value, None) {
                    acts.push(Act::Seek(f64::from(v) * i.duration));
                }
                f.text([x + w - pad - lw / 2.0, top + row / 2.0], &label, 13.0, Align::Centre, 0.9);
                top += row + gap;
            }
            let mut cx = x + pad;
            let mid = top + row / 2.0;
            let mut put = |f: &mut glass::Frame, width: f32, make: &mut dyn FnMut(&mut glass::Frame, [f32; 4])| {
                make(f, [cx, mid - 17.0, width, 34.0]);
                cx += width + GAP;
            };
            if i.video {
                put(&mut f, 44.0, &mut |f, r| {
                    if f.button(id("play"), r, "", Variant::Glass) {
                        acts.push(Act::TogglePlay);
                    }
                    f.glyph([r[0] + r[2] / 2.0, r[1] + r[3] / 2.0], 18.0, if i.playing { Glyph::Pause } else { Glyph::Play });
                });
            }
            if i.video {
                put(&mut f, 44.0, &mut |f, r| {
                    if f.button(id("loop"), r, "", Variant::Glass) {
                        acts.push(Act::Loop);
                    }
                    // Bright while looping, dim when off.
                    f.fade(if i.looping { 1.0 } else { 0.4 });
                    f.glyph([r[0] + r[2] / 2.0, r[1] + r[3] / 2.0], 18.0, Glyph::Loop);
                    f.fade(1.0);
                });
            }
            for (n, name) in ["Open Left", "Open Right"].into_iter().enumerate() {
                let bw = button_width(name);
                put(&mut f, bw, &mut |f, r| {
                    if f.button(id(("open", n)), r, name, Variant::Glass) {
                        acts.push(Act::Open(n));
                    }
                });
            }
            for (n, name) in ["Turn L", "Turn R"].into_iter().enumerate() {
                put(&mut f, button_width(name), &mut |f, r| {
                    if f.button(id(("turn", n)), r, name, Variant::Glass) {
                        acts.push(Act::Turn(n));
                    }
                });
            }
            put(&mut f, mode_w, &mut |f, r| {
                if let Some(m) = f.pill_bar(id("modes"), [r[0], r[1] - 2.0, r[2], r[3] + 4.0], &MODES, i.mode as usize) {
                    acts.push(Act::Mode(m as u32));
                }
            });
            if i.video {
                put(&mut f, 150.0, &mut |f, r| {
                    stepper(f, "offset", r, format!("R {:+.2} s", i.offset), |up| {
                        acts.push(Act::Offset(i.offset + if up { 0.01 } else { -0.01 }));
                    });
                });
            }
            put(&mut f, fit, &mut |f, r| {
                if f.button(id(("view", "Fit")), r, "Fit", Variant::Glass) {
                    acts.push(Act::Fit);
                }
            });
            put(&mut f, 44.0, &mut |f, r| {
                if f.button(id("full"), r, "", Variant::Glass) {
                    acts.push(Act::Fullscreen);
                }
                f.glyph([r[0] + r[2] / 2.0, r[1] + r[3] / 2.0], 18.0, if i.full { Glyph::Shrink } else { Glyph::Expand });
            });
            // Difference gain floats above the panel, so the panel needs no room for it.
            if i.mode == 2 {
                let (pw, ph) = (146.0, 46.0);
                let pill = [(cw - pw) / 2.0, y - 8.0 - ph, pw, ph];
                f.card(pill);
                stepper(&mut f, "gain", [pill[0] + 6.0, pill[1] + 6.0, pw - 12.0, 34.0], format!("gain {:.0}×", i.gain), |up| {
                    acts.push(Act::Gain((i.gain + if up { 1.0 } else { -1.0 }).clamp(1.0, 32.0)));
                });
                // the picture ignores the pointer here too
                bar = Some([x, pill[1], w, y + h - pill[1]]);
            }
        }
        let out = f.finish();
        // Slab 0 is the main pane; the rest follow it.
        let mut slabs = Vec::with_capacity(out.slabs.len() + 1);
        let px = |r: [f32; 4]| r.map(|v| v * s);
        slabs.push(match body {
            Some(r) => Slab { rect: px(r), style: [0.0, 0.0, 1.0, 0.0], color: [0.0; 4] },
            None => Slab::default(),
        });
        slabs.extend(out.slabs.iter().copied());
        let size = [(cw * s).round() as u32, (ch * s).round() as u32];
        if self.ink.0 != out.labels_key || self.ink.1.len() != (size[0] * size[1] * 4) as usize {
            let mut buf = vec![0u8; (size[0] * size[1] * 4) as usize];
            out.paint(&mut buf, size[0] as usize);
            self.ink = (out.labels_key, Arc::new(buf));
        }
        Built {
            frame: Frame {
                slabs,
                hover: out.hover.map(|h| h + 1),
                scale: s,
                origin: [0.0, 0.0],
                size,
                body_short,
                labels_key: self.ink.0,
                labels: self.ink.1.clone(),
            },
            acts,
            animating: out.animating,
            bar,
        }
    }
}

/// A value with a minus and a plus button either side.
fn stepper(f: &mut glass::Frame, name: &str, r: [f32; 4], text: String, mut step: impl FnMut(bool)) {
    let b = r[3];
    if f.button(id((name, "down")), [r[0], r[1], b, b], "−", Variant::Glass) {
        step(false);
    }
    f.text([r[0] + r[2] / 2.0, r[1] + b / 2.0], &text, 13.0, Align::Centre, 1.0);
    if f.button(id((name, "up")), [r[0] + r[2] - b, r[1], b, b], "+", Variant::Glass) {
        step(true);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The mode toggle is smaller than the engine's default picker, and the controls have room
    /// between them (2026-12-15: it was too big and the controls too close).
    #[test]
    fn the_mode_toggle_is_small_and_the_controls_are_spaced() {
        let default = glass::Picker::default();
        assert!(PICKER.bar < default.bar && PICKER.px < default.px && PICKER.pad < default.pad);
        assert!(GAP >= 16.0);
    }

    /// The bar stays as wide when the mode changes (2026-12-16: it grew for Difference).
    #[test]
    fn the_bar_keeps_its_width_in_every_mode() {
        let mut bar = Bar::new().expect("no system font");
        for video in [false, true] {
            let widths: Vec<f32> = (0..MODES.len() as u32)
                .map(|mode| {
                    let input = Input {
                        canvas: [1600.0, 900.0], scale: 1.0, pointer: None, pressed: false, released: false,
                        full: false, clock: 0.0, duration: if video { 10.0 } else { 0.0 }, playing: false, looping: true,
                        video, mode, gain: 4.0, offset: 0.0, show_bar: true, tags: Default::default(),
                    };
                    bar.build(&input).bar.expect("no bar")[2]
                })
                .collect();
            assert!(widths.iter().all(|&w| w == widths[0]), "video {video}: {widths:?}");
        }
    }

    /// Every mode has a Fit button (2026-12-16: Difference had none).
    #[test]
    fn every_mode_has_fit() {
        for video in [false, true] {
            for mode in 0..MODES.len() as u32 {
                let mut bar = Bar::new().expect("no system font");
                let mut input = Input {
                    canvas: [1600.0, 900.0], scale: 1.0, pointer: None, pressed: false, released: false,
                    full: false, clock: 0.0, duration: if video { 10.0 } else { 0.0 }, playing: false, looping: true,
                    video, mode, gain: 4.0, offset: 0.0, show_bar: true, tags: Default::default(),
                };
                let [x, y, w, h] = bar.build(&input).bar.expect("no bar");
                // click along the second row until something answers Fit
                let found = (0..w as u32).step_by(8).any(|dx| {
                    input.pointer = Some([x + dx as f32, y + h - 36.0]);
                    (input.pressed, input.released) = (true, true);
                    bar.build(&input).acts.iter().any(|a| matches!(a, Act::Fit))
                });
                assert!(found, "no Fit: video {video}, mode {mode}");
            }
        }
    }

    /// Each side has a Turn button, and the panel still fits a 1280 px window with them
    /// (2026-12-25: a file stored sideways could not be turned).
    #[test]
    fn each_side_has_a_turn_button_and_the_panel_still_fits() {
        for video in [false, true] {
            let mut bar = Bar::new().expect("no system font");
            let mut input = Input {
                canvas: [1280.0, 760.0], scale: 1.0, pointer: None, pressed: false, released: false,
                full: false, clock: 0.0, duration: if video { 10.0 } else { 0.0 }, playing: false, looping: true,
                video, mode: 0, gain: 4.0, offset: 0.0, show_bar: true, tags: Default::default(),
            };
            let [x, y, w, h] = bar.build(&input).bar.expect("no bar");
            assert!(x >= 12.0 && x + w <= 1268.0, "video {video}: {w} wide");
            let mut turned = [false; 2];
            for dx in (0..w as u32).step_by(6) {
                input.pointer = Some([x + dx as f32, y + h - 36.0]);
                (input.pressed, input.released) = (true, true);
                for a in bar.build(&input).acts {
                    if let Act::Turn(n) = a {
                        turned[n] = true;
                    }
                }
            }
            assert_eq!(turned, [true, true], "video {video}");
        }
    }

    #[test]
    fn the_sides_are_called_l_and_r() {
        assert_eq!(&MODES[3..], ["L", "R"]);
    }

    #[test]
    fn difference_has_a_gain_stepper_above_a_panel_that_fits_the_window() {
        for video in [false, true] {
            let mut bar = Bar::new().expect("no system font");
            let mut input = Input {
                canvas: [1280.0, 760.0], scale: 1.0, pointer: None, pressed: false, released: false,
                full: false, clock: 0.0, duration: if video { 10.0 } else { 0.0 }, playing: false, looping: true,
                video, mode: 2, gain: 4.0, offset: 0.0, show_bar: true, tags: Default::default(),
            };
            let [x, y, w, _] = bar.build(&input).bar.expect("no bar");
            assert!(x >= 12.0 && x + w <= 1268.0, "video {video}: {w} wide");
            let found = (0..w as u32).step_by(8).any(|dx| {
                input.pointer = Some([x + dx as f32, y + 23.0]);
                (input.pressed, input.released) = (true, true);
                bar.build(&input).acts.iter().any(|a| matches!(a, Act::Gain(_)))
            });
            assert!(found, "no gain stepper, video {video}");
        }
    }
}
