//! The program's icon, drawn in code: a rounded square of two pictures (cool
//! left, warm right) split by a bright slider line with a round handle.

const SS: usize = 4; // sub-samples per pixel side

fn mix(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t]
}

/// Colour at (x, y) in 0..1 square coordinates, or None outside the shape.
fn sample(x: f32, y: f32) -> Option<[f32; 3]> {
    // rounded square with a 0.2 corner radius
    let r = 0.2;
    let (cx, cy) = ((x - 0.5).abs() - (0.5 - r), (y - 0.5).abs() - (0.5 - r));
    if cx.max(0.0).hypot(cy.max(0.0)) > r {
        return None;
    }
    let (dx, dy) = (x - 0.5, y - 0.5);
    let d = dx.hypot(dy);
    // handle: white disc with a rust dot
    if d < 0.06 {
        return Some([183.0, 65.0, 14.0]);
    }
    if d < 0.17 {
        return Some([255.0, 255.0, 255.0]);
    }
    // thin bright slider line
    if dx.abs() < 0.026 {
        return Some([255.0, 255.0, 255.0]);
    }
    // two "pictures" in rust tones: a deep rust left, a light rust right
    let t = y;
    Some(if dx < 0.0 {
        mix([190.0, 75.0, 22.0], [84.0, 28.0, 10.0], t)
    } else {
        mix([255.0, 176.0, 100.0], [222.0, 100.0, 40.0], t)
    })
}

/// `side` x `side` pixels, RGBA from the top, anti-aliased.
pub fn pixels(side: usize) -> Vec<u8> {
    let mut p = vec![0u8; side * side * 4];
    for y in 0..side {
        for x in 0..side {
            let (mut sum, mut n) = ([0.0f32; 3], 0usize);
            for sy in 0..SS {
                for sx in 0..SS {
                    let u = (x * SS + sx) as f32 + 0.5;
                    let v = (y * SS + sy) as f32 + 0.5;
                    let k = (side * SS) as f32;
                    if let Some(c) = sample(u / k, v / k) {
                        for i in 0..3 {
                            sum[i] += c[i];
                        }
                        n += 1;
                    }
                }
            }
            if n > 0 {
                let o = (y * side + x) * 4;
                for i in 0..3 {
                    p[o + i] = (sum[i] / n as f32).round() as u8;
                }
                p[o + 3] = (n * 255 / (SS * SS)) as u8;
            }
        }
    }
    p
}

#[cfg(test)]
mod tests {
    use super::pixels;

    fn at(p: &[u8], side: usize, x: usize, y: usize) -> [u8; 4] {
        p[(y * side + x) * 4..][..4].try_into().unwrap()
    }

    #[test]
    fn length_and_corners() {
        for side in [16, 32, 48, 256] {
            let p = pixels(side);
            assert_eq!(p.len(), side * side * 4);
            for (x, y) in [(0, 0), (side - 1, 0), (0, side - 1), (side - 1, side - 1)] {
                assert_eq!(at(&p, side, x, y)[3], 0, "corner at {side}");
            }
        }
    }

    #[test]
    fn centre_handle_is_opaque() {
        for side in [16, 32, 48, 256] {
            assert_eq!(at(&pixels(side), side, side / 2, side / 2)[3], 255);
        }
    }

    #[test]
    fn halves_differ() {
        for side in [16, 32, 48, 256] {
            let p = pixels(side);
            let (l, r) = (at(&p, side, side / 5, side / 2), at(&p, side, side * 4 / 5, side / 2));
            assert_ne!(l, r);
            assert!(r[0] > r[2], "right is rust");
            assert!(l[0] > l[2] && l[0] < r[0], "left is a deeper rust");
        }
    }

    #[test]
    fn line_is_bright_at_centre_column() {
        let side = 256;
        let p = pixels(side);
        let c = at(&p, side, side / 2, side / 6);
        assert_eq!(c, [255, 255, 255, 255]);
    }

    #[test]
    #[ignore]
    fn write_png() {
        let p = pixels(256);
        image::save_buffer("docs/icon.png", &p, 256, 256, image::ColorType::Rgba8).unwrap();
    }

    /// Writes installer/slidediff.ico (PNG frames) for the setup program.
    #[test]
    #[ignore]
    fn write_ico() {
        let sides = [16usize, 24, 32, 48, 64, 128, 256];
        let mut frames = Vec::new();
        for side in sides {
            let mut png = std::io::Cursor::new(Vec::new());
            image::write_buffer_with_format(&mut png, &pixels(side), side as u32, side as u32, image::ColorType::Rgba8, image::ImageFormat::Png).unwrap();
            frames.push(png.into_inner());
        }
        let mut out = vec![0, 0, 1, 0, sides.len() as u8, 0];
        let mut offset = 6 + 16 * sides.len();
        for (side, f) in sides.iter().zip(&frames) {
            out.extend([*side as u8, *side as u8, 0, 0, 1, 0, 32, 0]);
            out.extend((f.len() as u32).to_le_bytes());
            out.extend((offset as u32).to_le_bytes());
            offset += f.len();
        }
        for f in frames {
            out.extend(f);
        }
        std::fs::create_dir_all("installer").unwrap();
        std::fs::write("installer/slidediff.ico", out).unwrap();
    }
}
