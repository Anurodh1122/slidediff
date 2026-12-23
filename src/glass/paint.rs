//! The ink of a frame: text, icons and pictures, painted into the label buffer.

use std::hash::{Hash, Hasher};
use std::sync::OnceLock;

use super::glyph::Glyph;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Align {
    Left,
    Centre,
    Right,
}

/// One piece of ink, in window px.
pub(super) enum Op<'a> {
    Text { pos: [f32; 2], text: String, px: f32, align: Align, alpha: f32, clip: Option<[f32; 4]>, bold: bool },
    Glyph { centre: [f32; 2], size: f32, glyph: Glyph, alpha: f32 },
    Image { centre: [f32; 2], side: f32, image: &'a image::RgbaImage, alpha: f32 },
    /// Remove the ink under an overlay.
    Erase { rect: [f32; 4], radius: f32 },
    /// Turn the ink painted so far inside `rect` black (it sits on white).
    Darken { rect: [f32; 4] },
}

fn put(h: &mut impl Hasher, values: &[f32]) {
    values.iter().for_each(|v| v.to_bits().hash(h));
}

impl Op<'_> {
    pub(super) fn hash(&self, h: &mut impl Hasher) {
        std::mem::discriminant(self).hash(h);
        match self {
            Op::Text { pos, text, px, align, alpha, clip, bold } => {
                bold.hash(h);
                put(h, &[pos[0], pos[1], *px, *alpha]);
                put(h, &clip.unwrap_or_default());
                text.hash(h);
                align.hash(h);
            }
            Op::Glyph { centre, size, glyph, alpha } => {
                put(h, &[centre[0], centre[1], *size, *alpha]);
                format!("{glyph:?}").hash(h);
            }
            Op::Image { centre, side, image, alpha } => {
                put(h, &[centre[0], centre[1], *side, *alpha]);
                image.dimensions().hash(h);
                image.as_raw().hash(h);
            }
            Op::Erase { rect, radius } => {
                put(h, rect);
                put(h, &[*radius]);
            }
            Op::Darken { rect } => put(h, rect),
        }
    }
}

/// The system's semibold face (pill bar labels); None: the regular one is used.
fn semibold() -> Option<&'static fontdue::Font> {
    static FONT: OnceLock<Option<fontdue::Font>> = OnceLock::new();
    let load = || fontdue::Font::from_bytes(std::fs::read(std::path::PathBuf::from(std::env::var_os("windir")?).join(r"Fonts\seguisb.ttf")).ok()?, fontdue::FontSettings::default()).ok();
    FONT.get_or_init(load).as_ref()
}

pub fn text_width(font: &fontdue::Font, text: &str, px: f32) -> f32 {
    text.chars().map(|c| font.metrics(c, px).advance_width).sum()
}

fn pixel(buf: &mut [u8], width: usize, x: i32, y: i32) -> Option<&mut [u8]> {
    if x < 0 || y < 0 || x as usize >= width {
        return None;
    }
    let at = (y as usize * width + x as usize) * 4;
    buf.get_mut(at..at + 4)
}

/// White ink at this opacity, never weaker than what is there.
fn white(buf: &mut [u8], width: usize, x: i32, y: i32, a: u8) {
    if a > 0
        && let Some(p) = pixel(buf, width, x, y)
    {
        p.copy_from_slice(&[255, 255, 255, a.max(p[3])]);
    }
}

pub(super) fn paint(ops: &[Op], font: &fontdue::Font, buf: &mut [u8], width: usize) {
    for op in ops {
        match op {
            Op::Text { pos, text, px, align, alpha, clip, bold } => {
                let font = if *bold { semibold().unwrap_or(font) } else { font };
                let total = text_width(font, text, *px);
                let mut x = pos[0]
                    - match align {
                        Align::Left => 0.0,
                        Align::Centre => total / 2.0,
                        Align::Right => total,
                    };
                let baseline = pos[1] + px * 0.35;
                for ch in text.chars() {
                    let (m, bitmap) = font.rasterize(ch, *px);
                    let left = (x + m.xmin as f32).round() as i32;
                    let top = (baseline - m.height as f32 - m.ymin as f32).round() as i32;
                    for (i, &a) in bitmap.iter().enumerate() {
                        let (gx, gy) = (left + (i % m.width) as i32, top + (i / m.width) as i32);
                        if clip.is_some_and(|c| (gx as f32) < c[0] || gx as f32 >= c[0] + c[2]) {
                            continue;
                        }
                        white(buf, width, gx, gy, (a as f32 * alpha) as u8);
                    }
                    x += m.advance_width;
                }
            }
            Op::Glyph { centre, size, glyph, alpha } => {
                // glyphs are drawn 16 units tall
                let unit = size / 16.0;
                let r = (size * 0.75).ceil() as i32;
                let (cx, cy) = (centre[0].round() as i32, centre[1].round() as i32);
                for y in cy - r..=cy + r {
                    for x in cx - r..=cx + r {
                        let (dx, dy) = ((x as f32 - centre[0]) / unit, (y as f32 - centre[1]) / unit);
                        let d = glyph.distance(dx, dy) * unit;
                        white(buf, width, x, y, ((0.5 - d).clamp(0.0, 1.0) * 235.0 * alpha) as u8);
                    }
                }
            }
            Op::Image { centre, side, image, alpha } => {
                let n = (side.round() as u32).max(1);
                let small = image::imageops::resize(*image, n, n, image::imageops::FilterType::Lanczos3);
                let (left, top) = (centre[0] as i32 - n as i32 / 2, centre[1] as i32 - n as i32 / 2);
                for (x, y, p) in small.enumerate_pixels() {
                    let a = (p.0[3] as f32 * alpha) as u8;
                    if a > 0
                        && let Some(d) = pixel(buf, width, left + x as i32, top + y as i32)
                    {
                        d.copy_from_slice(&[p.0[0], p.0[1], p.0[2], a]);
                    }
                }
            }
            Op::Darken { rect: [x, y, w, h] } => {
                for py in y.floor() as i32..(y + h).ceil() as i32 {
                    for px in x.floor() as i32..(x + w).ceil() as i32 {
                        if let Some(p) = pixel(buf, width, px, py) {
                            p[..3].copy_from_slice(&[20, 20, 24]);
                        }
                    }
                }
            }
            Op::Erase { rect: [x, y, w, h], radius } => {
                let r = radius.min(w / 2.0).min(h / 2.0);
                for py in y.floor() as i32..(y + h).ceil() as i32 {
                    for px in x.floor() as i32..(x + w).ceil() as i32 {
                        let qx = (px as f32 + 0.5 - (x + w / 2.0)).abs() - w / 2.0 + r;
                        let qy = (py as f32 + 0.5 - (y + h / 2.0)).abs() - h / 2.0 + r;
                        let d = qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - r;
                        if d < 0.0
                            && let Some(p) = pixel(buf, width, px, py)
                        {
                            p[3] = 0;
                        }
                    }
                }
            }
        }
    }
}
