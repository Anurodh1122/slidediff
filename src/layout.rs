//! Where each picture lands on screen. shader.wgsl follows the same rules.

pub const SLIDER: u32 = 0;
pub const SIDE_BY_SIDE: u32 = 1;
pub const DIFFERENCE: u32 = 2;
pub const ONLY_B: u32 = 4;

#[derive(Clone, Copy)]
pub struct View {
    pub split: f32,
    pub mode: u32,
    pub gain: f32,
    /// Canvas size in physical pixels.
    pub canvas: [f32; 2],
    pub zoom: f32,
    pub pan: [f32; 2],
    /// Smooth instead of showing exact pixels when magnified.
    pub smooth: bool,
    /// Clockwise quarter turns of each picture (0..3), for files stored sideways.
    pub turns: [u8; 2],
}

/// Where a point of a picture turned `k` quarter turns clockwise comes from in the stored picture.
/// shader.wgsl `turn` does the same.
#[cfg(test)]
pub fn unturn(t: [f32; 2], k: u8) -> [f32; 2] {
    match k & 3 {
        0 => t,
        1 => [t[1], 1.0 - t[0]],
        2 => [1.0 - t[0], 1.0 - t[1]],
        _ => [1.0 - t[1], t[0]],
    }
}

impl View {
    /// A picture's size as shown: width and height swap on a quarter turn.
    pub fn shown(&self, side: usize, size: (u32, u32)) -> (u32, u32) {
        if self.turns[side] & 1 == 1 { (size.1, size.0) } else { size }
    }

    /// Size in pixels of the area one picture is fitted into.
    pub fn cell(&self) -> [f32; 2] {
        let w = if self.mode == SIDE_BY_SIDE { self.canvas[0] / 2.0 } else { self.canvas[0] };
        [w.max(1.0), self.canvas[1].max(1.0)]
    }

    /// The aspect each side is drawn with: B is stretched over A where they are overlaid.
    pub fn aspects(&self, sizes: [Option<(u32, u32)>; 2]) -> [f32; 2] {
        let own = [0, 1].map(|i| {
            sizes[i].map_or(1.0, |s| {
                let (w, h) = self.shown(i, s);
                w as f32 / h as f32
            })
        });
        let overlay = self.mode == SLIDER || self.mode == DIFFERENCE;
        [own[0], if overlay && sizes[0].is_some() { own[0] } else { own[1] }]
    }

    /// Source pixels per screen pixel; 1.0 is exact size, below 1.0 is magnified.
    pub fn density(&self, width: u32, aspect: f32) -> f32 {
        let [cw, ch] = self.cell();
        let shown = cw.min(ch * aspect) * self.zoom;
        width as f32 / shown.max(1e-3)
    }

    /// Texture coordinate under a canvas point (0..1 each way), and which side is visible there.
    pub fn hit(&self, at: [f32; 2], aspects: [f32; 2]) -> (usize, [f32; 2]) {
        let mut p = at;
        let mut side = usize::from(self.mode == ONLY_B || (self.mode == SLIDER && at[0] > self.split));
        if self.mode == SIDE_BY_SIDE {
            side = usize::from(at[0] > 0.5);
            p[0] = (at[0] * 2.0).fract();
        }
        let [cw, ch] = self.cell();
        (side, self.place(p, cw / ch, aspects[side]))
    }

    fn place(&self, p: [f32; 2], cell_aspect: f32, aspect: f32) -> [f32; 2] {
        let mut q = [(p[0] - 0.5) / self.zoom, (p[1] - 0.5) / self.zoom];
        if cell_aspect > aspect {
            q[0] *= cell_aspect / aspect;
        } else {
            q[1] *= aspect / cell_aspect;
        }
        [q[0] + self.pan[0] + 0.5, q[1] + self.pan[1] + 0.5]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn view(mode: u32) -> View {
        View { split: 0.5, mode, gain: 1.0, canvas: [800.0, 400.0], zoom: 1.0, pan: [0.0; 2], smooth: false, turns: [0; 2] }
    }

    /// A picture stored sideways, turned a quarter, is laid out with swapped width and height,
    /// and each corner comes from the right stored corner (2026-12-25: no way to turn a picture).
    #[test]
    fn a_quarter_turn_swaps_the_shape_and_moves_the_corners() {
        let mut v = view(SLIDER);
        v.turns = [1, 0];
        // 200x100 stored, shown 100x200; the other side is untouched.
        assert_eq!(v.aspects([Some((200, 100)), Some((200, 100))]), [0.5, 0.5]);
        v.mode = SIDE_BY_SIDE;
        assert_eq!(v.aspects([Some((200, 100)), Some((200, 100))]), [0.5, 2.0]);
        assert_eq!(v.shown(0, (200, 100)), (100, 200));
        assert_eq!(v.shown(1, (200, 100)), (200, 100));
        // Clockwise: the stored top-left shows at the top-right.
        assert_eq!(unturn([1.0, 0.0], 1), [0.0, 0.0]);
        assert_eq!(unturn([1.0, 1.0], 1), [1.0, 0.0]);
        assert_eq!(unturn([0.0, 0.0], 2), [1.0, 1.0]);
        assert_eq!(unturn([0.0, 0.0], 3), [1.0, 0.0]);
        // Four quarter turns come back; one then three cancel.
        let p = [0.3, 0.8];
        let mut q = p;
        for _ in 0..4 {
            q = unturn(q, 1);
        }
        assert!((q[0] - p[0]).abs() < 1e-6 && (q[1] - p[1]).abs() < 1e-6);
        let back = unturn(unturn(p, 1), 3);
        assert!((back[0] - p[0]).abs() < 1e-6 && (back[1] - p[1]).abs() < 1e-6);
    }

    #[test]
    fn a_fitted_picture_is_centred_with_bars() {
        // A square picture in a 2:1 canvas covers the middle half.
        let v = view(SLIDER);
        assert_eq!(v.hit([0.5, 0.5], [1.0, 1.0]).1, [0.5, 0.5]);
        assert_eq!(v.hit([0.25, 0.0], [1.0, 1.0]).1, [0.0, 0.0]);
        assert_eq!(v.hit([0.75, 1.0], [1.0, 1.0]).1, [1.0, 1.0]);
    }

    #[test]
    fn slider_and_side_by_side_pick_the_side() {
        assert_eq!(view(SLIDER).hit([0.4, 0.5], [1.0, 1.0]).0, 0);
        assert_eq!(view(SLIDER).hit([0.6, 0.5], [1.0, 1.0]).0, 1);
        // Each half centre is the centre of its picture.
        assert_eq!(view(SIDE_BY_SIDE).hit([0.25, 0.5], [1.0, 1.0]), (0, [0.5, 0.5]));
        assert_eq!(view(SIDE_BY_SIDE).hit([0.75, 0.5], [1.0, 1.0]), (1, [0.5, 0.5]));
    }

    #[test]
    fn one_to_one_zoom_gives_density_one() {
        let mut v = view(SLIDER);
        v.zoom = v.density(1600, 2.0);
        assert_eq!(v.zoom, 2.0);
        assert_eq!(v.density(1600, 2.0), 1.0);
    }

    #[test]
    fn overlay_modes_stretch_b_over_a() {
        let sizes = [Some((200, 100)), Some((100, 100))];
        assert_eq!(view(DIFFERENCE).aspects(sizes), [2.0, 2.0]);
        assert_eq!(view(SIDE_BY_SIDE).aspects(sizes), [2.0, 1.0]);
    }
}
