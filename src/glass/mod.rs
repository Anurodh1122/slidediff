//! Immediate-mode glass components after slab's (`slab/engine/glass-components.js`),
//! for every glass window: the settings panel, the flyouts, `--gallery`.
//!
//! An owner keeps one [`Ui`] per window. Window events go to [`Ui::window_event`]
//! (or `pointer`, `leave`, `press`, `release`, `key`, `text`), which say whether a
//! redraw is needed. On each redraw it builds a [`Frame`], calls the components
//! (rects in logical px), and draws the [`Output`]:
//!
//! ```ignore
//! let mut f = ui.frame(surface.s, &font);
//! if f.button(ui::id("ok"), [20.0, 20.0, 90.0, 34.0], "OK", Variant::Glass) { .. }
//! if f.toggle(ui::id(("row", 1)), [20.0, 70.0, 300.0, 34.0], on) { on = !on }
//! let out = f.finish();
//! surface.labels(out.labels_key, |buf, w| out.paint(buf, w));
//! surface.draw(&look, screen, &out.slabs, out.hover);
//! ```
//!
//! While `out.animating` (or [`Ui::animating`]) redraw about every 8 ms; otherwise
//! redraw after `out.tick` if it is set (the caret blink).
//!
//! Components: `button`, `toggle`, `slider`, `segmented`, `tabs`, `navbar`, `field`,
//! `card`, `sheet`, `popover`, `badge`, `text`, `glyph`, `image`, `fill`.
//! Whatever is drawn after `sheet` or `popover` is on top of it: it gets the
//! clicks, and the text underneath is removed.

mod frame;
mod glyph;
mod paint;
pub mod engine;
pub mod frost;

#[cfg(test)]
mod tests;

/// One shape for the shader (see glass.wgsl).
#[repr(C)]
#[derive(Clone, Copy, Default, bytemuck::Pod, bytemuck::Zeroable)]
pub struct Slab {
    pub rect: [f32; 4],
    /// kind, dark tile, label scale, lens strength
    pub style: [f32; 4],
    pub color: [f32; 4],
}

pub const MAX_SLABS: usize = 96;

#[allow(unused_imports)]
pub use frame::{FieldEvent, Frame, Output, Picker, Ui, Variant, sheet_offset};
pub use glyph::Glyph;
pub use paint::{Align, text_width};

use std::hash::{DefaultHasher, Hash, Hasher};



/// A control's key: `id("name")` or `id(("name", index))`.
pub fn id(key: impl Hash) -> u64 {
    let mut h = DefaultHasher::new();
    key.hash(&mut h);
    h.finish()
}

/// Damped spring; by default slab's stiffness 420, damping ratio 0.82.
#[derive(Clone, Copy)]
pub struct Spring {
    pub at: f32,
    velocity: f32,
    pub target: f32,
    stiffness: f32,
    damping: f32,
}

impl Default for Spring {
    fn default() -> Self {
        Self::new(0.0)
    }
}

impl Spring {
    pub fn new(at: f32) -> Self {
        let mut s = Self { at, velocity: 0.0, target: at, stiffness: 0.0, damping: 0.0 };
        s.tune(420.0, 0.82);
        s
    }

    /// A spring at 0 with this stiffness and damping ratio.
    #[allow(dead_code)]
    pub fn with(stiffness: f32, damping_ratio: f32) -> Self {
        let mut s = Self::new(0.0);
        s.tune(stiffness, damping_ratio);
        s
    }

    /// Change the feel without disturbing the motion.
    pub fn tune(&mut self, stiffness: f32, damping_ratio: f32) {
        self.stiffness = stiffness;
        self.damping = 2.0 * stiffness.sqrt() * damping_ratio;
    }

    pub fn step(&mut self, dt: f32) {
        // small steps keep stiff springs stable
        let n = (dt * 240.0).ceil().max(1.0);
        for _ in 0..n as usize {
            self.velocity += ((self.target - self.at) * self.stiffness - self.velocity * self.damping) * (dt / n);
            self.at += self.velocity * (dt / n);
        }
        if !self.moving() {
            (self.at, self.velocity) = (self.target, 0.0);
        }
    }

    pub fn moving(&self) -> bool {
        (self.at - self.target).abs() > 0.002 || self.velocity.abs() > 0.02
    }
}

pub const FLAT: f32 = 2.0;
pub const LENS: f32 = 3.0;
/// The grey bar of `Frame::pill_bar` (glass.wgsl barBody).
pub const BAR: f32 = 4.0;

pub fn flat(rect: [f32; 4], color: [f32; 4]) -> Slab {
    Slab { rect, style: [FLAT, 0.0, 1.0, 0.0], color }
}

/// A round or pill-shaped handle at rest is solid white; held or moving
/// (`active` 0..1, overshooting a little) it swells 1.57x, as Apple's knobs
/// (37x24 pt -> 58x38 pt, Glass/ScreenRecording_12-14-2026 01-29-38_1.mov), and
/// turns into a lens over what is beneath. `stretch`: speed squash, wider by
/// 1 + stretch and lower by the same factor. `kind`: which knob, for the
/// shader's per-control constants (0 any, 2 slider).
pub fn handle(out: &mut Vec<Slab>, centre: [f32; 2], size: [f32; 2], active: f32, rest: [f32; 4], stretch: f32, kind: f32) {
    // held: 37x24 -> 58x38.33 pt
    let up = active.clamp(-0.2, 1.2);
    let k = (1.0 + stretch).clamp(0.6, 1.6);
    let [w, h] = [size[0] * (1.0 + 0.568 * up) * k, size[1] * (1.0 + 0.597 * up) / k];
    let rect = [centre[0] - w / 2.0, centre[1] - h / 2.0, w, h];
    let a = active.clamp(0.0, 1.0);
    // each half is left out when it would not show: slabs are limited
    if a < 0.999 {
        out.push(flat(rect, [rest[0], rest[1], rest[2], rest[3] * (1.0 - a)]));
    }
    if a > 0.001 {
        out.push(Slab { rect, style: [LENS, 0.0, 0.0, a], color: [0.0, 0.0, kind, 0.0] });
    }
}
