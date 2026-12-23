//! The state kept between frames, and the components.

use std::collections::HashMap;
use std::hash::{DefaultHasher, Hasher};
use std::time::{Duration, Instant};

use winit::event::{ElementState, MouseButton, WindowEvent};
use winit::keyboard::{Key, NamedKey};

use super::glyph::Glyph;
use super::paint::{self, Align, Op, text_width};
use super::{BAR, LENS, Spring, flat, handle, id};
use super::{MAX_SLABS, Slab};

const WHITE: [f32; 4] = [1.0, 1.0, 1.0, 1.0];
/// The filled part of a slider.
const FILLED: [f32; 4] = [1.0, 1.0, 1.0, 0.95];
/// Half a caret blink.
/// Option labels outside the pill (Apple: white 248); must equal LABEL_DIM in glass.wgsl.
const LABEL_DIM: f32 = 0.973;

/// How far the held pill gives when pulled `over` pt past its end tab. Apple's
/// gives 6.4 pt at most; the port's end overhang already makes about 0.6 of it.
fn rubber_band(over: f32) -> f32 {
    const PULL: f32 = 5.8;
    PULL * (1.0 - (-over.abs() / 30.0).exp()) * over.signum()
}
const BLINK: Duration = Duration::from_millis(530);

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Variant {
    Glass,
    /// Filled with this colour.
    Prominent([f32; 4]),
    /// Text only, lit under the pointer.
    Plain,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FieldEvent {
    None,
    Changed,
    Submit,
    Escape,
}

enum Typed {
    /// A named key, and whether Ctrl was down.
    Named(NamedKey, bool),
    Text(String),
}

/// What one window's controls remember between frames.
pub struct Ui {
    springs: HashMap<u64, (Spring, u64)>,
    carets: HashMap<u64, usize>,
    pointer: Option<[f32; 2]>,
    down: bool,
    /// Where the button went down or up since the last frame.
    pressed_at: Option<[f32; 2]>,
    released_at: Option<[f32; 2]>,
    /// The control being pressed.
    active: Option<u64>,
    focus: Option<u64>,
    typed: Vec<Typed>,
    ctrl: bool,
    blink: Instant,
    stepped: Instant,
    frames: u64,
    /// Sheets and popovers of the last frame, in order.
    overlays: Vec<[f32; 4]>,
    moving: bool,
    /// Corner radius of buttons and tiles, as a fraction of half their height.
    pub corner: f32,
    /// Testing (`--lens-lab`): every frame steps the springs this long, s.
    pub step: Option<f32>,
    /// Size of the text-only picker (`pill_bar`).
    pub picker: Picker,
}

/// Size of a text-only picker: bar height, label size, and the width a tab adds to its text.
#[derive(Clone, Copy)]
pub struct Picker {
    pub bar: f32,
    pub px: f32,
    pub pad: f32,
}

impl Default for Picker {
    fn default() -> Self {
        Self { bar: 44.0, px: 14.0, pad: 28.8 }
    }
}

impl Default for Ui {
    fn default() -> Self {
        Self::new()
    }
}

impl Ui {
    pub fn new() -> Self {
        Self {
            springs: HashMap::new(),
            carets: HashMap::new(),
            pointer: None,
            down: false,
            pressed_at: None,
            released_at: None,
            active: None,
            focus: None,
            typed: Vec::new(),
            ctrl: false,
            blink: Instant::now(),
            stepped: Instant::now(),
            frames: 0,
            overlays: Vec::new(),
            moving: false,
            corner: 0.9,
            step: None,
            picker: Picker::default(),
        }
    }

    /// The pointer is at `p` (logical px). True: redraw.
    pub fn pointer(&mut self, p: [f32; 2]) -> bool {
        std::mem::replace(&mut self.pointer, Some(p)) != Some(p)
    }

    pub fn leave(&mut self) -> bool {
        // so does the pointer while a screenshot is taken, to keep the hover in it
        #[cfg(windows)]
        if false {
            return false;
        }
        // a drag keeps its pointer
        !self.down && self.pointer.take().is_some()
    }

    pub fn press(&mut self) -> bool {
        self.down = true;
        self.pressed_at = self.pointer;
        true
    }

    pub fn release(&mut self) -> bool {
        self.down = false;
        self.released_at = self.pointer;
        true
    }

    /// A key went down or up. Typed characters come through `text`.
    pub fn key(&mut self, key: &Key, pressed: bool) -> bool {
        let Key::Named(named) = *key else { return false };
        if named == NamedKey::Control {
            self.ctrl = pressed;
            return false;
        }
        if !pressed || self.focus.is_none() {
            return false;
        }
        self.typed.push(Typed::Named(named, self.ctrl));
        true
    }

    /// Typed characters, for the focused field.
    pub fn text(&mut self, text: &str) -> bool {
        let text: String = text.chars().filter(|c| !c.is_control()).collect();
        if text.is_empty() || self.focus.is_none() {
            return false;
        }
        self.typed.push(Typed::Text(text));
        true
    }

    /// All of the above from a window's events; `s` is its scale. True: redraw.
    pub fn window_event(&mut self, event: &WindowEvent, s: f32) -> bool {
        match event {
            WindowEvent::CursorMoved { position, .. } => self.pointer([position.x as f32 / s, position.y as f32 / s]),
            WindowEvent::CursorLeft { .. } => self.leave(),
            WindowEvent::MouseInput { state, button: MouseButton::Left, .. } => {
                if *state == ElementState::Pressed { self.press() } else { self.release() }
            }
            WindowEvent::ModifiersChanged(m) => {
                self.ctrl = m.state().control_key();
                false
            }
            WindowEvent::KeyboardInput { event, is_synthetic: false, .. } => {
                let pressed = event.state == ElementState::Pressed;
                let mut redraw = self.key(&event.logical_key, pressed);
                if pressed && let Some(t) = &event.text {
                    redraw |= self.text(t);
                }
                redraw
            }
            WindowEvent::Focused(false) => {
                // the snipping overlay takes the focus: keep what is held, so that
                // it can be captured. The next click lets it go.
                #[cfg(windows)]
                if false {
                    return false;
                }
                (self.ctrl, self.down, self.active) = (false, false, None);
                true
            }
            _ => false,
        }
    }

    /// The field that takes the keyboard.
    pub fn focused(&self) -> Option<u64> {
        self.focus
    }

    pub fn focus(&mut self, field: Option<u64>) {
        self.focus = field;
        self.blink = Instant::now();
    }

    /// True while a spring is still settling, so another frame is needed.
    pub fn animating(&self) -> bool {
        // a hidden or covered window gets no paints, so the springs would never settle
        self.moving && self.stepped.elapsed() < Duration::from_millis(500)
    }

    /// Start the next frame; `s` is logical px to window px.
    pub fn frame<'a>(&'a mut self, s: f32, font: &'a fontdue::Font) -> Frame<'a> {
        let dt = self.step.unwrap_or_else(|| self.stepped.elapsed().as_secs_f32().min(1.0 / 30.0));
        self.stepped = Instant::now();
        self.frames += 1;
        Frame {
            ui: self,
            font,
            s,
            dt,
            alpha: 1.0,
            slabs: Vec::new(),
            ops: Vec::new(),
            hover: None,
            overlays: Vec::new(),
            field_pressed: false,
            moving: false,
            changed: false,
            tick: None,
        }
    }
}

/// How far below its open place a sheet at progress `p` is (logical px).
pub fn sheet_offset(rect: [f32; 4], p: f32) -> f32 {
    (1.0 - p) * (rect[3] + 24.0)
}

fn inside([x, y, w, h]: [f32; 4], p: [f32; 2]) -> bool {
    p[0] >= x && p[0] < x + w && p[1] >= y && p[1] < y + h
}

fn scaled([x, y, w, h]: [f32; 4], k: f32) -> [f32; 4] {
    [x - w * (k - 1.0) / 2.0, y - h * (k - 1.0) / 2.0, w * k, h * k]
}

#[derive(Clone, Copy)]
struct Touch {
    hover: bool,
    held: bool,
    clicked: bool,
}

/// One redraw: call the components, then `finish`.
pub struct Frame<'a> {
    ui: &'a mut Ui,
    font: &'a fontdue::Font,
    s: f32,
    dt: f32,
    alpha: f32,
    slabs: Vec<Slab>,
    ops: Vec<Op<'a>>,
    hover: Option<usize>,
    overlays: Vec<[f32; 4]>,
    field_pressed: bool,
    moving: bool,
    changed: bool,
    tick: Option<Duration>,
}

/// What to draw.
pub struct Output<'a> {
    /// In window px, without the body.
    pub slabs: Vec<Slab>,
    /// The glass tile under the pointer.
    pub hover: Option<usize>,
    /// Changes when the ink does.
    pub labels_key: u64,
    pub animating: bool,
    /// Redraw after this long (the caret), if nothing else happens.
    pub tick: Option<Duration>,
    ops: Vec<Op<'a>>,
    font: &'a fontdue::Font,
}

impl Output<'_> {
    /// Draw the ink into a window-sized RGBA buffer `width` px wide.
    pub fn paint(&self, buf: &mut [u8], width: usize) {
        paint::paint(&self.ops, self.font, buf, width);
    }
}

impl<'a> Frame<'a> {
    pub fn finish(self) -> Output<'a> {
        let ui = self.ui;
        if ui.pressed_at.is_some() && !self.field_pressed {
            ui.focus = None;
        }
        ui.pressed_at = None;
        if ui.released_at.take().is_some() || !ui.down {
            ui.active = None;
        }
        ui.typed.clear();
        ui.overlays = self.overlays;
        let frames = ui.frames;
        ui.springs.retain(|_, v| v.1 == frames);
        // whatever was clicked changes something the next frame shows
        ui.moving = self.moving || self.changed;
        let mut h = DefaultHasher::new();
        for op in &self.ops {
            op.hash(&mut h);
        }
        if cfg!(debug_assertions) && self.slabs.len() > MAX_SLABS - 1 {
            eprintln!("ui: {} slabs, only {} are drawn", self.slabs.len(), MAX_SLABS - 1);
        }
        Output {
            slabs: self.slabs,
            hover: self.hover,
            labels_key: h.finish(),
            animating: ui.moving,
            tick: self.tick,
            ops: self.ops,
            font: self.font,
        }
    }

    /// Fade what follows (flat fills and ink); 1 is solid.
    pub fn fade(&mut self, alpha: f32) {
        // in steps, so a fade does not redraw the ink on every frame
        self.alpha = (alpha.clamp(0.0, 1.0) * 16.0).round() / 16.0;
    }

    /// The control `key` was let go in this frame (a drag ended).
    pub fn released(&self, key: u64) -> bool {
        self.ui.released_at.is_some() && self.ui.active == Some(key)
    }

    /// The button went down outside `rect` (to close a popover).
    pub fn pressed_outside(&self, rect: [f32; 4]) -> bool {
        self.ui.pressed_at.is_some_and(|p| !inside(rect, p))
    }

    /// Covered by a sheet or popover that comes later in the frame.
    fn blocked(&self, p: [f32; 2]) -> bool {
        self.ui.overlays.iter().skip(self.overlays.len()).any(|&r| inside(r, p))
    }

    fn touch(&mut self, key: u64, rect: [f32; 4]) -> Touch {
        let over = |p: Option<[f32; 2]>| p.is_some_and(|p| inside(rect, p) && !self.blocked(p));
        let (pressed, pointed, released) = (over(self.ui.pressed_at), over(self.ui.pointer), over(self.ui.released_at));
        if pressed {
            self.ui.active = Some(key);
        }
        let held = self.ui.active == Some(key);
        let clicked = held && released;
        self.changed |= clicked;
        Touch { hover: pointed && (held || self.ui.active.is_none()), held: held && self.ui.released_at.is_none(), clicked }
    }

    /// Step the spring `key` towards `target`; a new one starts at `start`.
    fn spring(&mut self, key: u64, target: f32, start: f32, (stiffness, ratio): (f32, f32)) -> f32 {
        let frames = self.ui.frames;
        let entry = self.ui.springs.entry(key).or_insert((Spring::new(start), frames));
        entry.1 = frames;
        let spring = &mut entry.0;
        spring.tune(stiffness, ratio);
        spring.target = target;
        spring.step(self.dt);
        self.moving |= spring.moving();
        spring.at
    }

    /// How "lifted" a thumb or pill is while held, 0..1.
    fn lift(&mut self, key: u64, held: bool) -> f32 {
        // Apple's knobs (fitted to the probe log): held 37x24 -> peak 60.6x40 at
        // ~117 ms -> 58x38; let go it shrinks ~250 ms, dips to 35.5x23, settles
        let feel = if held { (690.0, 0.543) } else { (140.0, 0.67) };
        // below 0 on the way back: the knob dips under its rest size
        self.spring(id((key, "lift")), f32::from(u8::from(held)), 0.0, feel)
    }

    fn px(&self, r: [f32; 4]) -> [f32; 4] {
        r.map(|v| v * self.s)
    }

    /// A flat pill.
    pub fn fill(&mut self, rect: [f32; 4], color: [f32; 4]) {
        let color = [color[0], color[1], color[2], color[3] * self.alpha];
        self.slabs.push(flat(self.px(rect), color));
    }

    /// A fill with a button's rounded corners instead of round ends. Hovered and
    /// chosen rows are both drawn with it, so that they have one shape.
    pub fn block(&mut self, rect: [f32; 4], color: [f32; 4]) {
        self.fill(rect, color);
        let r = self.px(rect);
        if let Some(slab) = self.slabs.last_mut() {
            // a big one keeps a row's corners, not a blob's
            slab.style[1] = (0.5 * self.ui.corner * r[2].min(r[3])).min(12.0 * self.s);
        }
    }

    /// Make the ink put in `rect` so far black.
    pub fn darken(&mut self, rect: [f32; 4]) {
        let rect = self.px(rect);
        self.ops.push(Op::Darken { rect });
    }

    /// A glass tile; `zoom` grows the ink on it with it. Returns its index.
    fn tile(&mut self, rect: [f32; 4], dark: bool, zoom: f32) -> usize {
        let dark = f32::from(u8::from(dark));
        self.slabs.push(Slab { rect: self.px(rect), style: [1.0, dark, 1.0 / zoom, 0.0], color: [0.0, 0.0, 22.0 * self.s, 0.0] });
        self.slabs.len() - 1
    }

    fn thumb(&mut self, centre: [f32; 2], size: [f32; 2], active: f32, rest: [f32; 4], stretch: f32, kind: f32) {
        let s = self.s;
        let rest = [rest[0], rest[1], rest[2], rest[3] * self.alpha];
        handle(&mut self.slabs, centre.map(|v| v * s), size.map(|v| v * s), active, rest, stretch, kind);
    }

    /// Speed squash of a moving lens (logical px/s in, stretch out): a spring
    /// pulled toward the speed, so a quick move widens it and a sudden stop
    /// rebounds it taller, as Apple's slider knob and segment pill
    /// (fitted: 0.09 per 1000 pt/s, stiffness 210, damping ratio 0.15).
    fn squash(&mut self, key: u64, x: f32) -> f32 {
        self.squash_with(key, x, 0.09, (210.0, 0.15), 0.0)
    }

    /// `squash` with its own gain (per 1000 px/s), spring and a steady offset
    /// (negative: narrower and taller, as a knob pushed against its end).
    fn squash_with(&mut self, key: u64, x: f32, gain: f32, feel: (f32, f32), offset: f32) -> f32 {
        let k_last = id((key, "last x"));
        let last = self.ui.springs.get(&k_last).map_or(x, |e| e.0.at);
        self.ui.springs.insert(k_last, (Spring::new(x), self.ui.frames));
        let speed = if self.dt > 0.0 { ((x - last) / self.dt).abs() } else { 0.0 };
        self.spring(id((key, "squash")), gain * speed / 1000.0 + offset, 0.0, feel)
    }

    pub fn text(&mut self, pos: [f32; 2], text: &str, size: f32, align: Align, alpha: f32) {
        self.clipped(pos, text, size, align, alpha, None);
    }

    fn clipped(&mut self, pos: [f32; 2], text: &str, size: f32, align: Align, alpha: f32, clip: Option<[f32; 4]>) {
        let s = self.s;
        let alpha = alpha * self.alpha;
        let clip = clip.map(|c| self.px(c));
        self.ops.push(Op::Text { pos: pos.map(|v| v * s), text: text.to_string(), px: size * s, align, alpha, clip, bold: false });
    }

    /// `text`, centred, in the semibold face: the pill bar's labels.
    fn pill_label(&mut self, pos: [f32; 2], text: &str, size: f32, alpha: f32) {
        self.text(pos, text, size, Align::Centre, alpha);
        if let Some(Op::Text { bold, .. }) = self.ops.last_mut() {
            *bold = true;
        }
    }

    pub fn glyph(&mut self, centre: [f32; 2], size: f32, glyph: Glyph) {
        let s = self.s;
        self.ops.push(Op::Glyph { centre: centre.map(|v| v * s), size: size * s, glyph, alpha: self.alpha });
    }

    pub fn image(&mut self, centre: [f32; 2], side: f32, image: &'a image::RgbaImage) {
        let s = self.s;
        self.ops.push(Op::Image { centre: centre.map(|v| v * s), side: side * s, image, alpha: self.alpha });
    }

    /// A glass tile to group things on.
    pub fn card(&mut self, rect: [f32; 4]) {
        self.tile(rect, true, 1.0);
    }

    /// A menu's pane: it hides the text and pictures behind it, and is solid enough
    /// that its rows read plainly.
    pub fn menu_pane(&mut self, rect: [f32; 4]) {
        let r = self.px(rect);
        self.ops.push(Op::Erase { rect: r, radius: 14.0 * self.s });
        self.card(rect);
        self.fill(rect, [0.13, 0.13, 0.14, 0.94]);
        let round = 14.0 * self.s;
        if let Some(slab) = self.slabs.last_mut() {
            slab.style[1] = round;
        }
    }

    /// A small red pill with a number or word in it.
    pub fn badge(&mut self, centre: [f32; 2], text: &str) {
        let w = (text_width(self.font, text, 11.0 * self.s) / self.s + 10.0).max(18.0);
        self.fill([centre[0] - w / 2.0, centre[1] - 9.0, w, 18.0], [1.0, 0.23, 0.19, 1.0]);
        self.text(centre, text, 11.0, Align::Centre, 1.0);
    }

    pub fn button(&mut self, key: u64, rect: [f32; 4], label: &str, variant: Variant) -> bool {
        // pressed and let go between two frames: still show the press
        let quick = self.ui.pressed_at.is_some();
        let t = self.touch(key, rect);
        let pressed = t.held && t.hover;
        let target = if pressed { 0.93 } else if t.hover { 1.04 } else { 1.0 };
        let feel = if pressed { (520.0, 0.7) } else { (300.0, 0.45) };
        if t.clicked && quick {
            self.ui.springs.insert(id((key, "press")), (Spring::new(0.93), self.ui.frames));
        }
        let k = self.spring(id((key, "press")), target, 1.0, feel);
        let shown = scaled(rect, k);
        match variant {
            Variant::Glass | Variant::Prominent(_) => {
                let i = self.tile(shown, true, k);
                if t.hover {
                    self.hover = Some(i);
                }
                if let Variant::Prominent([r, g, b, a]) = variant {
                    let [x, y, w, h] = shown;
                    let lift = if t.hover { 0.12 } else { 0.0 };
                    let up = |c: f32| c + (1.0 - c) * lift;
                    self.block([x + 1.0, y + 1.0, w - 2.0, h - 2.0], [up(r), up(g), up(b), a]);
                    // as round as the tile it colours
                    let round = 0.5 * self.ui.corner * (w - 2.0).min(h - 2.0) * self.s;
                    if let Some(slab) = self.slabs.last_mut() {
                        slab.style[1] = round;
                    }
                }
            }
            Variant::Plain => {
                // a frosted wash over the glass, not a clear lens, which is hard to read
                // the button's own size, as the chosen fill has
                if t.hover {
                    self.block(rect, [1.0, 1.0, 1.0, if pressed { 0.24 } else { 0.14 }]);
                }
            }
        }
        self.text([rect[0] + rect[2] / 2.0, rect[1] + rect[3] / 2.0], label, 14.0, Align::Centre, 1.0);
        t.clicked
    }

    /// A button that stays still under the pointer, only lighting up, so that what
    /// is laid on it stays in place. `rect` is drawn; a click counts inside `hit`.
    pub fn still(&mut self, key: u64, rect: [f32; 4], hit: [f32; 4]) -> bool {
        let t = self.touch(key, hit);
        let i = self.tile(rect, true, 1.0);
        if t.hover {
            self.hover = Some(i);
        }
        t.clicked
    }

    /// A switch at the right end of `rect`; all of `rect` is clickable. True: flip it.
    pub fn toggle(&mut self, key: u64, rect: [f32; 4], on: bool) -> bool {
        let t = self.touch(key, rect);
        let to = f32::from(u8::from(on));
        // held and moved, the knob follows the pointer; let go, it takes the nearer side
        let (k_x0, k_drag) = (id((key, "drag from")), id((key, "dragged")));
        let dragging = self.ui.active == Some(key);
        let kept = |ui: &Ui, k: u64| ui.springs.get(&k).map(|e| e.0.at);
        let x0 = self.ui.pressed_at.filter(|_| dragging).map(|p| p[0]).or_else(|| kept(self.ui, k_x0));
        let mut dragged = dragging && self.ui.pressed_at.is_none() && kept(self.ui, k_drag) == Some(1.0);
        let mut under = None;
        let mut push = 0.0; // how far the pointer is past the knob's end, px
        if dragging && let (Some(x0), Some(p)) = (x0, self.ui.released_at.or(self.ui.pointer)) {
            dragged |= (p[0] - x0).abs() >= 4.0;
            if dragged {
                // 22 is the knob's travel
                let raw = to + (p[0] - x0) / 22.0;
                push = (raw - 1.0).max(-raw).max(0.0) * 22.0;
                under = Some(raw.clamp(0.0, 1.0));
            }
        }
        if let Some(x0) = x0.filter(|_| dragging) {
            let frames = self.ui.frames;
            self.ui.springs.insert(k_x0, (Spring::new(x0), frames));
            self.ui.springs.insert(k_drag, (Spring::new(f32::from(u8::from(dragged))), frames));
        }
        let landed = under.filter(|_| self.ui.released_at.is_some());
        // it snaps to a side with a small overshoot, and keeps up closely in a drag
        let feel = if under.is_some() && landed.is_none() { (900.0, 0.7) } else { (700.0, 0.55) };
        let goal = landed.map_or_else(|| under.unwrap_or(to), |v| f32::from(u8::from(v > 0.5)));
        let at = self.spring(key, goal, to, feel);
        let lifted = self.lift(key, t.held);
        // Apple's switch: 63x28 track, 37x24 knob 2 px from the ends
        let (x, y) = (rect[0] + rect[2] - 63.0, rect[1] + rect[3] / 2.0);
        let c = at.clamp(0.0, 1.0);
        let mix = |a: f32, b: f32| a + (b - a) * c;
        self.fill([x, y - 14.0, 63.0, 28.0], [mix(0.5, 0.17), mix(0.5, 0.79), mix(0.55, 0.31), mix(0.45, 1.0)]);
        // a tap swells the knob while it travels; let go after a hold, it
        // shrinks as it travels (Apple's "toggle tap" and "toggle hold")
        let (k_down, k_long) = (id((key, "down for")), id((key, "long press")));
        let down = self.ui.springs.get(&k_down).map_or(0.0, |e| e.0.at);
        let down = if t.held { down + self.dt } else { 0.0 };
        let long = if t.clicked { f32::from(u8::from(self.ui.springs.get(&k_down).map_or(0.0, |e| e.0.at) > 0.3)) } else { self.ui.springs.get(&k_long).map_or(0.0, |e| e.0.at) };
        let frames = self.ui.frames;
        self.ui.springs.insert(k_down, (Spring::new(down), frames));
        let travel = ((to - at).abs() * 1.6).min(1.0);
        self.ui.springs.insert(k_long, (Spring::new(if t.held { 0.0 } else { long }), frames));
        let active = if long > 0.5 { lifted } else { travel.max(lifted) };
        // the held glass jiggles in a drag (Glass/toggle.mov, measured frame by
        // frame): ~2% wider and lower while it moves at ~80-100 pt/s, and pushed
        // past an end it stays ~3% narrower and taller until the pointer comes
        // back (it does not move past the end)
        const DRAG_GAIN: f32 = 0.2; // per 1000 px/s
        const DRAG_FEEL: (f32, f32) = (400.0, 0.45);
        const PUSH: f32 = 0.03;
        let knob = x + 20.5 + 22.0 * at;
        let press = if under.is_some() { PUSH * (1.0 - (-push / 6.0).exp()) } else { 0.0 };
        // only in a drag: a tap and the landing stay as they were
        let gain = if under.is_some() { DRAG_GAIN } else { 0.0 };
        let stretch = self.squash_with(key, knob, gain, DRAG_FEEL, -press) * lifted.clamp(0.0, 1.0);
        self.thumb([knob, y], [37.0, 24.0], active, WHITE, stretch, 0.0);
        match landed {
            Some(v) => {
                let flip = (v > 0.5) != on;
                self.changed |= flip;
                flip
            }
            None => t.clicked,
        }
    }

    /// A slider 0..1 across `rect`. Returns the new value while pressed or dragged.
    pub fn slider(&mut self, key: u64, rect: [f32; 4], value: f32, glyph: Option<Glyph>) -> Option<f32> {
        let t = self.touch(key, rect);
        let [mut x, y, mut w, h] = rect;
        let y = y + h / 2.0;
        if let Some(g) = glyph {
            self.glyph([x + 9.0, y], 18.0, g);
            (x, w) = (x + 26.0, w - 26.0);
        }
        // room for the knob's half width at each end
        let (x, w) = (x + 18.5, w - 37.0);
        let mut value = value.clamp(0.0, 1.0);
        let mut new = None;
        // also on the frame it is let go, so the last move counts
        if self.ui.active == Some(key)
            && let Some(p) = self.ui.released_at.or(self.ui.pointer)
        {
            let v = ((p[0] - x) / w).clamp(0.0, 1.0);
            if (v - value).abs() > 1e-4 {
                (value, new) = (v, Some(v));
                self.changed = true;
            }
        }
        let lifted = self.lift(key, t.held);
        let knob = x + value * w;
        self.fill([x, y - 3.0, w, 6.0], [1.0, 1.0, 1.0, 0.22]);
        self.fill([x, y - 3.0, (knob - x).max(6.0), 6.0], FILLED);
        let stretch = self.squash(key, knob);
        // Apple's slider knob: 37x24 at rest
        self.thumb([knob, y], [37.0, 24.0], lifted, WHITE, stretch * lifted.clamp(0.0, 1.0), 2.0);
        new
    }

    /// The sliding pill shared by the segmented control, tabs and navbar.
    /// Returns (hovered item, clicked item).
    fn picker(&mut self, key: u64, rect: [f32; 4], n: usize, selected: Option<usize>, inset: f32, swell: f32) -> (Option<usize>, Option<usize>) {
        let [x, y, w, h] = rect;
        let each = w / n.max(1) as f32;
        let (mut hovered, mut clicked, mut held) = (None, None, false);
        for i in 0..n {
            let t = self.touch(id((key, i)), [x + each * i as f32, y, each, h]);
            if t.hover {
                hovered = Some(i);
            }
            if t.clicked {
                clicked = Some(i);
            }
            held |= t.held && Some(i) == selected;
        }
        // a press held on any item drags the pill; letting go picks what is under it
        let dragging = (0..n).any(|i| self.ui.active == Some(id((key, i))));
        let along = |p: [f32; 2]| ((p[0] - x) / each - 0.5).clamp(0.0, n.saturating_sub(1) as f32);
        if dragging && let Some(p) = self.ui.released_at {
            clicked = Some(along(p).round() as usize);
            self.changed = true;
        }
        let drag = self.ui.pointer.filter(|_| dragging && selected.is_some()).map(along);
        let lifted = self.lift(key, held || drag.is_some());
        let pill = id((key, "pill"));
        // with nothing selected the spring is not used, so it is forgotten
        if let Some(sel) = selected {
            let to = drag.unwrap_or(sel as f32);
            let at = self.spring(pill, to, sel as f32, (380.0, 0.8));
            let a = ((sel as f32 - at).abs() * 1.6).min(1.0).max(lifted);
            let centre = [x + each * (at + 0.5), y + h / 2.0];
            // `swell`: how much taller than a thumb the lifted pill grows, past the track
            self.thumb(centre, [each - 2.0 * inset, (h - 2.0 * inset) * (1.0 + swell * a)], a, [1.0, 1.0, 1.0, 0.24], 0.0, 0.0);
        }
        (hovered, clicked)
    }

    /// A bar of options with a pill on the chosen one. Returns a click or a drag's end.
    pub fn segmented(&mut self, key: u64, rect: [f32; 4], items: &[&str], selected: impl Into<Option<usize>>) -> Option<usize> {
        self.pill_bar(key, rect, items, selected.into().unwrap_or(0))
    }

    /// A glass bar of icons with names. Returns a click.
    pub fn navbar(&mut self, rect: [f32; 4], items: &[(Glyph, &str)], selected: impl Into<Option<usize>>) -> Option<usize> {
        let selected = selected.into();
        let key = id(("navbar", rect.map(f32::to_bits)));
        let [x, y, w, h] = rect;
        self.tile(rect, true, 1.0);
        let (x, w) = (x + 8.0, w - 16.0);
        let (hovered, clicked) = self.picker(key, [x, y, w, h], items.len(), selected, 4.0, 0.1);
        let each = w / items.len().max(1) as f32;
        let was = self.alpha;
        for (i, &(glyph, name)) in items.iter().enumerate() {
            let cx = x + each * (i as f32 + 0.5);
            self.alpha = if Some(i) == selected || Some(i) == hovered { was } else { was * 0.7 };
            self.glyph([cx, y + h * 0.37], 18.0, glyph);
            self.text([cx, y + h * 0.74], name, 11.0, Align::Centre, 1.0);
        }
        self.alpha = was;
        clicked
    }

    /// Apple's tab bar (Glass/bar-pill.mov): `pill_bar` with an icon above each
    /// label, 62 pt tall, the held pill's sizes measured on it.
    pub fn tab_bar(&mut self, key: u64, rect: [f32; 4], items: &[(Glyph, &str)], selected: usize) -> Option<usize> {
        let items: Vec<(Option<Glyph>, &str)> = items.iter().map(|&(g, t)| (Some(g), t)).collect();
        self.pill_bar_with(key, rect, &items, selected)
    }

    /// The Portfolio's header tabs: slab `ui.tabs(bar, {refractContent: true,
    /// tune: SITE_TUNE_DARK})` (Portfolio public/vendor/glass/glass-components.js,
    /// values from src/components/glass/tune.ts). The labels are laid out as the
    /// header's CSS lays them out (14 px, 14.4 px side padding, 4 px bar padding).
    /// Press the selected tab and drag to scrub; a click moves the pill there.
    /// The pill and the bar are drawn by `pillLens` and `barBody` in glass.wgsl.
    /// Returns the tab picked.
    pub fn pill_bar(&mut self, key: u64, rect: [f32; 4], items: &[&str], selected: usize) -> Option<usize> {
        let items: Vec<(Option<Glyph>, &str)> = items.iter().map(|&t| (None, t)).collect();
        self.pill_bar_with(key, rect, &items, selected)
    }

    fn pill_bar_with(&mut self, key: u64, rect: [f32; 4], items: &[(Option<Glyph>, &str)], selected: usize) -> Option<usize> {
        // Motion: the Portfolio's tabs indicator (glass-components.js ui.tabs,
        // Mover, makeLiquid; glass-engine.js slab.animateTo), ported as it is:
        //  - `a` (the look, REST 0 .. ACTIVE 1): Mover spring, grow (T.grow 300,
        //    0.75), release (T.release 300, 0.5), monotonic at REST;
        //  - the glass's RECT is a second spring (engine animateTo) toward
        //    Mover._rect(useTargets): (520, 0.7) when only `a` changes, the
        //    move's own spring otherwise: travel (360, 0.55), scrub (900, 0.6);
        //    that spring is what overshoots and bounces;
        //  - slab.deform: min(0.25, speed / 4000) along the motion;
        //  - a pick (click or a drag let go): ACTIVE pulse for T.hold 220 ms;
        //  - scrub clamp: the CENTRE, so the bubble reaches both bar ends;
        //  - _rect: liquidEndOverhang (at the end tabs the lens passes the bar
        //    end by this x bar height) and liquidClampX 1.
        // Sizes are Apple's (probe log): picker 103x28 -> 127x44 (x1.57 tall,
        // +24/28 of the rest height wide); tab bar 95.7x54 -> 117.4x73.5
        // (x1.361, +0.402 x rest height), lens past the resting bar 12.7 pt.
        const HOLD: f32 = 0.22; // T.hold
        const GROW: (f32, f32) = (300.0, 0.75); // T.grow, makeLiquid damping
        const RELEASE: (f32, f32) = (300.0, 0.62); // T.release
        const LOOK: (f32, f32) = (520.0, 0.7); // _engineGo when only `a` changes
        const TRAVEL: (f32, f32) = (360.0, 0.68); // moveTo(animate)
        const SCRUB: (f32, f32) = (900.0, 0.6); // pointermove while scrubbing
        let icons = items.iter().any(|i| i.0.is_some());
        // per control: bar height, label px, held height x, added width x rest h,
        // end overhang (x bar height), bar lift (w, h) while held
        let (bh, label_px, scale, widen, overhang, lift_k) = if icons {
            (62.0, 10.5, 76.5 / 54.0, 30.5 / 54.0, 11.25 / 62.0, [0.074, 0.074])
        } else {
            // the picker: its lens stands out by its own growth (Apple: 10 pt), no shift
            (self.ui.picker.bar, self.ui.picker.px, 44.0 / 28.0, 24.0 / 28.0, ((24.0 / 28.0) * 36.0 / 2.0 - 4.0) / 44.0, [0.0, 0.0])
        };
        let n = items.len().max(1);
        let sel = selected.min(n - 1);
        let s = self.s;
        // layout: tab = text + 2 x 14.4 px (tab bar: Apple's 91.5 pt), bar
        // padding 4 px, centred in rect
        let widths: Vec<f32> = items.iter().map(|t| if icons { 91.5 } else { text_width(self.font, t.1, label_px * s) / s + self.ui.picker.pad }).collect();
        let bar_w = widths.iter().sum::<f32>() + 8.0;
        let (bx, by) = (rect[0] + (rect[2] - bar_w) / 2.0, rect[1] + (rect[3] - bh) / 2.0);
        let mut lefts = Vec::with_capacity(n);
        let mut at = 4.0;
        for w in &widths {
            lefts.push(at);
            at += w;
        }
        let tab = |i: usize| [bx + lefts[i], by + 4.0, widths[i], bh - 8.0];
        // pointer: clicks on any tab, scrubbing from the selected one
        let mut picked = None;
        let mut clicked = None;
        for i in 0..items.len() {
            if self.touch(id((key, i)), tab(i)).clicked {
                clicked = Some(i);
            }
        }
        let hold_key = id((key, "hold"));
        let (k_x, k_w, k_a, k_x0, k_sx, k_moved) = (id((key, "x")), id((key, "w")), id((key, "a")), id((key, "x0")), id((key, "sx")), id((key, "moved")));
        let (k_gx, k_gw, k_gh, k_feel) = (id((key, "glass x")), id((key, "glass w")), id((key, "glass h")), id((key, "glass feel")));
        let store = |ui: &mut Ui, k: u64, v: f32| {
            ui.springs.insert(k, (Spring::new(v), ui.frames));
        };
        let read = |ui: &Ui, k: u64| ui.springs.get(&k).map(|e| e.0.at);
        // the tab the press began on: the chosen one, or on the tab bar any
        let k_from = id((key, "from"));
        if let Some(p) = self.ui.pressed_at
            && let Some(i) = (0..n).find(|&i| (icons || i == sel) && inside(tab(i), p))
        {
            store(self.ui, k_from, i as f32);
        }
        let from = read(self.ui, k_from).map_or(sel, |v| (v as usize).min(n - 1));
        if let Some(v) = read(self.ui, k_from) {
            store(self.ui, k_from, v);
        }
        let sel_key = id((key, from));
        // the engine spring in use: 0 LOOK, 1 TRAVEL, 2 SCRUB (the last animateTo's)
        let mut feel_code = read(self.ui, k_feel).unwrap_or(0.0);
        if let Some(p) = self.ui.pressed_at
            && inside(tab(from), p)
        {
            let sx = if from == sel { read(self.ui, k_x).unwrap_or(lefts[sel]) } else { lefts[from] };
            store(self.ui, k_x0, p[0]);
            store(self.ui, k_sx, sx);
            store(self.ui, k_moved, 0.0);
            // activate(true); to another tab the pill travels there
            feel_code = if from == sel { 0.0 } else { 1.0 };
        }
        let scrubbing = self.ui.active == Some(sel_key);
        let mut moved = scrubbing && read(self.ui, k_moved) == Some(1.0);
        // what was noted at the press is forgotten unless kept up every frame
        if scrubbing {
            for k in [k_x0, k_sx, k_moved] {
                if let Some(v) = read(self.ui, k) {
                    store(self.ui, k, v);
                }
            }
        }
        // the dragged pill's left edge and width
        let mut drag: Option<(f32, f32)> = None;
        let mut pull = 0.0; // rubber band past an end tab, pt
        if scrubbing && let Some(p) = self.ui.released_at.or(self.ui.pointer) {
            let dx = p[0] - read(self.ui, k_x0).unwrap_or(p[0]);
            if !moved && dx.abs() >= 6.0 {
                moved = true;
                store(self.ui, k_moved, 1.0);
            }
            if moved {
                // Clamp the CENTRE, between the end tabs' centres, so the lensed
                // bubble can reach both bar ends
                let centre = |i: usize| lefts[i] + widths[i] / 2.0;
                let want = read(self.ui, k_sx).unwrap_or(lefts[sel]) + widths[from] / 2.0 + dx;
                let at = want.clamp(centre(0), centre(n - 1));
                // Apple's takes the size of what is under it: between two tabs,
                // part way from one width to the other
                let i = (0..n - 1).rfind(|&i| centre(i) <= at).unwrap_or(0);
                let next = (i + 1).min(n - 1);
                let part = if next > i { ((at - centre(i)) / (centre(next) - centre(i))).clamp(0.0, 1.0) } else { 0.0 };
                let w = widths[i] + (widths[next] - widths[i]) * part;
                drag = Some((at - w / 2.0, w));
                pull = rubber_band(want - at) * if icons { 1.3 } else { 1.0 };
                feel_code = 2.0;
            }
        }
        let released = self.ui.released_at.is_some();
        if moved && released {
            // endScrub: the tab whose centre is nearest the pill's centre
            // where it was let go: the spring lags behind a quick flick
            let (x, w) = drag.unwrap_or_else(|| (read(self.ui, k_x).unwrap_or(0.0), read(self.ui, k_w).unwrap_or(0.0)));
            let cx = x + w / 2.0;
            let best = (0..items.len()).min_by(|&i, &j| (lefts[i] + widths[i] / 2.0 - cx).abs().total_cmp(&(lefts[j] + widths[j] / 2.0 - cx).abs()));
            picked = best;
            store(self.ui, k_moved, 0.0);
            drag = None;
            pull = 0.0;
        } else if let Some(i) = clicked {
            picked = Some(i);
        }
        // select(animate) -> moveTo: liq.activate(true), release after T.hold,
        // mv.to(tab, TRAVEL); a drag let go does the same (endScrub -> select)
        if picked.is_some() {
            // the tab bar (the recording): let go after a hold or a drag it
            // shrinks at once; only a click on another tab pulses
            // (not if the press lifted it already)
            let pulse = !icons || (!moved && read(self.ui, k_a).unwrap_or(0.0) < 0.3);
            store(self.ui, hold_key, if pulse { HOLD } else { 0.0 });
            feel_code = 1.0;
            self.changed = true;
        }
        let goal = picked.unwrap_or(if scrubbing && !released { from } else { sel });
        let hold = read(self.ui, hold_key).unwrap_or(0.0);
        if hold > 0.0 {
            let left = (hold - self.dt).max(0.0);
            store(self.ui, hold_key, left);
            if left <= 0.0 && !scrubbing {
                feel_code = 0.0; // activate(false)
            }
            self.moving = true;
        }
        if scrubbing && released && !moved && !(icons && from != sel) {
            feel_code = 0.0; // a press let go without a move: activate(false)
        }
        store(self.ui, k_feel, feel_code);
        // Apple's pill swells as soon as the chosen one is pressed
        let on = (scrubbing && !released) || hold > 0.0;
        let a_goal = f32::from(u8::from(on));
        // the recording's tab bar grows faster and without overshoot
        let grow = if icons { (562.0, 0.944) } else { GROW };
        let a = self.spring(k_a, a_goal, 0.0, if on { grow } else { RELEASE });
        // the release is monotonic: once at rest it stays there (no flicker)
        let a = if !on && a <= 0.0 {
            store(self.ui, k_a, 0.0);
            0.0
        } else {
            a
        };
        let (x_goal, w0_goal) = drag.unwrap_or((lefts[goal], widths[goal]));
        let feel = if drag.is_some() { SCRUB } else { TRAVEL };
        // the Mover's own x / w (they place the labels' colour and the end tabs)
        self.spring(k_x, x_goal, lefts[sel], feel);
        self.spring(k_w, w0_goal, widths[sel], TRAVEL);
        // Mover._rect(useTargets): the glass's goal from the TARGETS
        let h0 = bh - 8.0;
        let target = |xt: f32, wt: f32, at: f32| -> [f32; 3] {
            let at = at.clamp(0.0, 1.2);
            let (w, h) = (wt + widen * h0 * at, h0 * (1.0 + (scale - 1.0) * at));
            let mut rx = xt + (wt - w) / 2.0;
            // liquidEndOverhang: near the first / last tab the bubble moves out
            // until it passes the bar end by `full` (ramps in over the last 35%
            // of a pill width, scales with the lens amount)
            let full = overhang * bh;
            let near = |d: f32| {
                let t = (1.0 - d / (0.35 * wt).max(1.0)).clamp(0.0, 1.0);
                t * t * (3.0 - 2.0 * t)
            };
            let grow = (w - wt) / 2.0;
            let last = lefts[n - 1] + widths[n - 1];
            let dl = (lefts[0] - grow + full).max(0.0);
            let dr = (bar_w - last - grow + full).max(0.0);
            rx += (near(last - (xt + wt)) * dr - near(xt - lefts[0]) * dl) * at.min(1.0);
            // liquidClampX 1: inside the bar, widened by the overhang
            let oh = full * at.min(1.0);
            let (l, r) = (-oh, bar_w + oh);
            rx += if w >= r - l { (l + r) / 2.0 - (rx + w / 2.0) } else if rx < l { l - rx } else if rx + w > r { r - (rx + w) } else { 0.0 };
            [rx + w / 2.0, w, h]
        };
        let [gx, gw, gh] = target(x_goal, w0_goal, a_goal);
        let geo = match feel_code as u8 {
            1 => TRAVEL,
            2 => SCRUB,
            // the recording's tab bar settles without overshoot
            _ if icons => (LOOK.0, 0.9),
            _ => LOOK,
        };
        let rest = target(lefts[sel], widths[sel], 0.0);
        let cx = self.spring(k_gx, gx + pull, rest[0], geo);
        let w = self.spring(k_gw, gw, rest[1], geo).max(1.0);
        let h = self.spring(k_gh, gh, rest[2], geo).max(1.0);
        // engine slab.deform: squash and stretch from the centre's speed
        let vx = self.ui.springs.get(&k_gx).map_or(0.0, |e| e.0.velocity);
        let deform = (vx.abs() / 4000.0).min(0.25) * vx.signum();
        // the tab bar's pill spreads from the bar's centre as the bar lifts
        let spread = if icons { 1.0 + 0.03 * a.clamp(0.0, 1.0) } else { 1.0 };
        let cx = bar_w / 2.0 + (cx - bar_w / 2.0) * spread;
        // the recording's flick: lower and wider while fast (66 of 76.5 pt), then
        // a rebound taller (84) where it stops
        let (w, h, deform) = if icons {
            let q = 1.0 + (self.squash_with(id((key, "speed")), cx, 0.2, (150.0, 0.25), 0.0) * a.clamp(0.0, 1.0)).clamp(-0.12, 0.17);
            (w * q, h / q, 0.0)
        } else {
            (w, h, deform)
        };
        let (rx, ry) = (bx + cx - w / 2.0, by + bh / 2.0 - h / 2.0);
        // the tab bar lifts while held (x1.074 both ways, measured on iOS 26 stills) and lights up (body
        // 29 -> 41); its labels and icons swell with it (x1.07 in the video)
        let lift = a.clamp(0.0, 1.2);
        let (lw, lh) = (bar_w * (1.0 + lift_k[0] * lift), bh * (1.0 + lift_k[1] * lift));
        let bar = [bx + (bar_w - lw) / 2.0, by + (bh - lh) / 2.0, lw, lh];
        let lit = if icons { 1.0 + (41.0 / 29.0 - 1.0) * lift.min(1.0) } else { 1.0 };
        let grey = if icons { 29.0 } else { 46.0 } / 255.0 * lit;
        let swell = if icons { 1.0 / (1.0 + 0.07 * lift) } else { 1.0 };
        self.slabs.push(Slab { rect: self.px(bar), style: [BAR, f32::from(u8::from(icons)), swell, 0.0], color: [grey, grey, grey, self.alpha] });
        let bar_px = self.px(bar);
        self.slabs.push(Slab { rect: self.px([rx, ry, w, h]), style: [LENS, if icons { n as f32 } else { 1.0 }, deform, a], color: bar_px });
        // labels dimmed; glass.wgsl lights them to SELECT_TINT per pixel under the
        // pill, so the chosen colour paints along as the glass moves
        let was = self.alpha;
        for (i, &(glyph, name)) in items.iter().enumerate() {
            let cx = bx + lefts[i] + widths[i] / 2.0;
            match glyph {
                // Apple: icon centre at 0.38, label centre at 0.737 of the bar
                Some(g) => {
                    self.alpha = was * LABEL_DIM;
                    self.glyph([cx, by + bh * 0.38], 30.0, g);
                    self.alpha = was;
                    self.pill_label([cx, by + bh * 0.737], name, label_px, LABEL_DIM);
                }
                None => self.pill_label([cx, by + bh / 2.0], name, label_px, LABEL_DIM),
            }
        }
        picked.filter(|&i| i != sel)
    }

    /// Put a dark glass tile over everything drawn so far.
    fn overlay(&mut self, rect: [f32; 4]) {
        let r = self.px(rect);
        // lenses are drawn last by the shader, so those underneath must go
        self.slabs.retain(|sl| {
            let [x, y, w, h] = sl.rect;
            sl.style[0] != LENS || x + w <= r[0] || x >= r[0] + r[2] || y + h <= r[1] || y >= r[1] + r[3]
        });
        self.ops.push(Op::Erase { rect: r, radius: 0.45 * r[2].min(r[3]) });
        self.tile(rect, true, 1.0);
    }

    /// A panel that slides up into `rect`. Returns the progress 0..1; draw its
    /// contents after this, moved down by `sheet_offset(rect, progress)`.
    pub fn sheet(&mut self, key: u64, rect: [f32; 4], open: bool) -> f32 {
        let feel = if open { (340.0, 0.86) } else { (380.0, 1.0) };
        let p = self.spring(key, f32::from(u8::from(open)), 0.0, feel).max(0.0);
        let [x, y, w, h] = rect;
        let shown = [x, y + sheet_offset(rect, p), w, h];
        self.overlays.push(if open { shown } else { [0.0; 4] });
        if p > 0.01 {
            self.overlay(shown);
        }
        p
    }

    /// A menu-like panel that grows from `anchor` into `rect`. Returns the progress
    /// 0..1; draw its contents after this once it is large enough, with `fade`.
    pub fn popover(&mut self, key: u64, anchor: [f32; 2], rect: [f32; 4], open: bool) -> f32 {
        let feel = if open { (420.0, 0.78) } else { (520.0, 1.0) };
        let p = self.spring(key, f32::from(u8::from(open)), 0.0, feel).max(0.0);
        let [x, y, w, h] = rect;
        let k = 0.4 + 0.6 * p;
        self.overlays.push(if open { rect } else { [0.0; 4] });
        if p > 0.05 {
            self.overlay([anchor[0] + (x - anchor[0]) * k, anchor[1] + (y - anchor[1]) * k, w * k, h * k]);
        }
        p
    }

    /// A line of text input.
    pub fn field(&mut self, key: u64, rect: [f32; 4], value: &mut String, placeholder: &str) -> FieldEvent {
        let [x, y, w, h] = rect;
        let (x0, room, cy) = (x + 14.0, w - 28.0, y + h / 2.0);
        let (font, s) = (self.font, self.s);
        let width = |chars: &[char]| text_width(font, &chars.iter().collect::<String>(), 14.0 * s) / s;
        let mut chars: Vec<char> = value.chars().collect();
        let mut caret = self.ui.carets.get(&key).map_or(chars.len(), |&c| c.min(chars.len()));
        // the first character shown, so that the caret stays in view
        let first = |chars: &[char], caret: usize| (0..caret).find(|&i| width(&chars[i..caret]) <= room).unwrap_or(caret);

        if let Some(p) = self.ui.pressed_at.filter(|&p| inside(rect, p) && !self.blocked(p)) {
            // the caret goes to the gap nearest the click
            let from = if self.ui.focus == Some(key) { first(&chars, caret) } else { 0 };
            caret = (from..=chars.len())
                .min_by(|&a, &b| {
                    let off = |i: usize| (x0 + width(&chars[from..i]) - p[0]).abs();
                    off(a).total_cmp(&off(b))
                })
                .unwrap_or(chars.len());
            self.ui.focus = Some(key);
            self.ui.blink = Instant::now();
            self.field_pressed = true;
        }

        let mut event = FieldEvent::None;
        if self.ui.focus == Some(key) {
            for typed in std::mem::take(&mut self.ui.typed) {
                self.ui.blink = Instant::now();
                match typed {
                    Typed::Text(t) => {
                        for c in t.chars() {
                            chars.insert(caret, c);
                            caret += 1;
                        }
                        event = FieldEvent::Changed;
                    }
                    Typed::Named(NamedKey::Backspace, word) if caret > 0 => {
                        let mut to = caret - 1;
                        if word {
                            to = caret;
                            while to > 0 && chars[to - 1].is_whitespace() {
                                to -= 1;
                            }
                            while to > 0 && !chars[to - 1].is_whitespace() {
                                to -= 1;
                            }
                        }
                        chars.drain(to..caret);
                        caret = to;
                        event = FieldEvent::Changed;
                    }
                    Typed::Named(NamedKey::Delete, _) if caret < chars.len() => {
                        chars.remove(caret);
                        event = FieldEvent::Changed;
                    }
                    Typed::Named(NamedKey::ArrowLeft, _) => caret = caret.saturating_sub(1),
                    Typed::Named(NamedKey::ArrowRight, _) => caret = (caret + 1).min(chars.len()),
                    Typed::Named(NamedKey::Home, _) => caret = 0,
                    Typed::Named(NamedKey::End, _) => caret = chars.len(),
                    Typed::Named(NamedKey::Enter, _) => {
                        event = FieldEvent::Submit;
                        break;
                    }
                    Typed::Named(NamedKey::Escape, _) => {
                        event = FieldEvent::Escape;
                        self.ui.focus = None;
                        break;
                    }
                    Typed::Named(..) => {}
                }
            }
        }
        if event != FieldEvent::None {
            *value = chars.iter().collect();
            self.changed = true;
        }
        self.ui.carets.insert(key, caret);

        let focused = self.ui.focus == Some(key);
        if focused {
            self.fill(rect, [1.0, 1.0, 1.0, 0.55]);
            self.fill([x + 1.5, y + 1.5, w - 3.0, h - 3.0], [0.07, 0.07, 0.09, 0.92]);
        } else {
            self.fill(rect, [0.0, 0.0, 0.0, 0.4]);
        }
        let from = if focused { first(&chars, caret) } else { 0 };
        let clip = Some([x0 - 1.0, y, room + 2.0, h]);
        if chars.is_empty() {
            self.clipped([x0, cy], placeholder, 14.0, Align::Left, 0.45, clip);
        } else {
            let shown: String = chars[from..].iter().collect();
            self.clipped([x0, cy], &shown, 14.0, Align::Left, 1.0, clip);
        }
        if focused {
            // the caret is a slab, so blinking does not redraw the ink
            let since = self.ui.blink.elapsed();
            if (since.as_millis() / BLINK.as_millis()).is_multiple_of(2) {
                let at = x0 + width(&chars[from..caret]);
                self.fill([at - 1.0, cy - 9.0, 2.0, 18.0], WHITE);
            }
            let next = BLINK.as_nanos() - since.as_nanos() % BLINK.as_nanos();
            self.tick = Some(Duration::from_nanos(next as u64) + Duration::from_millis(1));
        }
        event
    }
}
