//! Vector icons as signed distances, about 16 units tall, centred on 0,0.

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Glyph {
    Sun,
    Moon,
    Plane,
    Gear,
    Power,
    Restart,
    Sleep,
    Lock,
    Search,
    Close,
    Check,
    ChevronUp,
    ChevronDown,
    ChevronLeft,
    ChevronRight,
    Bell,
    Grid,
    Calendar,
    /// Two photos, one behind the other (Apple's "Library" tab icon).
    Photos,
    /// A card with two thinner ones stacked behind it (Apple's "Collections").
    Stack,
    Play,
    Pause,
    /// Four corners pointing out (go full screen) and in (leave it).
    Expand,
    Shrink,
    StepBack,
    StepForward,
    /// An open folder (Open A / Open B).
    Folder,
    Swap,
    /// Two arrows chasing each other (repeat), the same turned half way round.
    Loop,
}

/// Distance to the line from `a` to `b`.
fn seg(x: f32, y: f32, a: (f32, f32), b: (f32, f32)) -> f32 {
    let (px, py, bx, by) = (x - a.0, y - a.1, b.0 - a.0, b.1 - a.1);
    let h = ((px * bx + py * by) / (bx * bx + by * by)).clamp(0.0, 1.0);
    (px - bx * h).hypot(py - by * h)
}

/// A stroke through the points.
fn path(x: f32, y: f32, points: &[(f32, f32)]) -> f32 {
    points.windows(2).map(|w| seg(x, y, w[0], w[1])).fold(f32::MAX, f32::min) - 0.85
}

fn rounded(x: f32, y: f32, hw: f32, hh: f32, r: f32) -> f32 {
    let (qx, qy) = (x.abs() - hw + r, y.abs() - hh + r);
    qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - r
}

/// Signed distance to a closed polygon.
fn polygon(x: f32, y: f32, p: &[(f32, f32)]) -> f32 {
    let (mut d, mut inside) = (f32::MAX, false);
    for (i, &a) in p.iter().enumerate() {
        let b = p[(i + 1) % p.len()];
        d = d.min(seg(x, y, a, b));
        if (a.1 > y) != (b.1 > y) && x < a.0 + (y - a.1) / (b.1 - a.1) * (b.0 - a.0) {
            inside = !inside;
        }
    }
    if inside { -d } else { d }
}

fn ring(x: f32, y: f32, r: f32) -> f32 {
    (x.hypot(y) - r).abs() - 0.85
}

impl Glyph {
    pub(super) fn distance(self, x: f32, y: f32) -> f32 {
        match self {
            Glyph::Sun => {
                let rays = (0..8)
                    .map(|i| {
                        let (s, c) = (i as f32 * std::f32::consts::FRAC_PI_4).sin_cos();
                        seg(x, y, (5.6 * c, 5.6 * s), (7.2 * c, 7.2 * s)) - 0.85
                    })
                    .fold(f32::MAX, f32::min);
                rays.min(x.hypot(y) - 3.4)
            }
            Glyph::Moon => (x.hypot(y) - 7.0).max(5.8 - (x - 3.6).hypot(y + 3.0)),
            Glyph::Plane => {
                let body = seg(x, y, (0.0, -6.5), (0.0, 6.0)) - 1.3;
                let wings = seg(x.abs(), y, (0.0, -1.5), (7.0, 2.0)) - 1.0;
                let tail = seg(x.abs(), y, (0.0, 4.5), (3.0, 6.8)) - 0.8;
                body.min(wings).min(tail)
            }
            Glyph::Gear => {
                let r = x.hypot(y);
                let tooth = (y.atan2(x) * 8.0).cos().clamp(-0.5, 0.5) * 2.6;
                (r - (6.3 + tooth)).max(2.6 - r)
            }
            Glyph::Power => {
                let gap = rounded(x, y + 6.0, 2.6, 4.0, 0.0);
                ring(x, y - 0.5, 6.4).max(-gap).min(seg(x, y, (0.0, -7.5), (0.0, -1.0)) - 0.85)
            }
            Glyph::Restart => {
                // a ring open at the upper right, with an arrow head there
                let gap = (-x).max(y).max(-(y + x * 0.9));
                ring(x, y, 6.2).max(-gap).min(path(x, y, &[(6.4, -6.2), (5.9, -1.4), (1.2, -2.4)]))
            }
            Glyph::Sleep => {
                let z = |x: f32, y: f32, r: f32| path(x, y, &[(-r, -r), (r, -r), (-r, r), (r, r)]);
                z(x + 2.8, y - 2.0, 4.0).min(z(x - 4.0, y + 4.0, 2.5))
            }
            Glyph::Lock => {
                let shackle = if y < -2.0 { ring(x, y + 2.0, 3.7) } else { (x.abs() - 3.7).abs().max(y) - 0.85 };
                shackle.min(rounded(x, y - 3.0, 5.8, 4.6, 1.6).max(1.3 - x.hypot(y - 3.0)))
            }
            Glyph::Search => ring(x + 1.5, y + 1.5, 4.8).min(seg(x, y, (2.2, 2.2), (6.5, 6.5)) - 1.1),
            Glyph::Close => path(x, y, &[(-4.5, -4.5), (4.5, 4.5)]).min(path(x, y, &[(4.5, -4.5), (-4.5, 4.5)])),
            Glyph::Check => path(x, y, &[(-5.5, 0.5), (-1.8, 4.2), (5.8, -4.0)]),
            Glyph::ChevronUp => path(x, y, &[(-5.0, 2.5), (0.0, -2.5), (5.0, 2.5)]),
            Glyph::ChevronDown => path(x, y, &[(-5.0, -2.5), (0.0, 2.5), (5.0, -2.5)]),
            Glyph::ChevronLeft => path(x, y, &[(2.5, -5.0), (-2.5, 0.0), (2.5, 5.0)]),
            Glyph::ChevronRight => path(x, y, &[(-2.5, -5.0), (2.5, 0.0), (-2.5, 5.0)]),
            Glyph::Bell => {
                let dome = (x.hypot(y + 2.0) - 4.6).max(y + 2.0);
                let sides = rounded(x, y - 0.5, 4.6, 2.8, 0.0);
                let lip = seg(x, y, (-6.2, 3.8), (6.2, 3.8)) - 0.9;
                dome.min(sides).min(lip).min(x.hypot(y - 6.3) - 1.5).min(x.hypot(y + 7.0) - 1.0)
            }
            Glyph::Grid => rounded(x.abs() - 3.9, y.abs() - 3.9, 2.8, 2.8, 1.0),
            Glyph::Photos => {
                // proportions of bar-pill.mov: two cards 13.7 x 10.9, offset
                // (3.3, 3.1); the front one with a sun and two peaks cut out
                let front = rounded(x - 1.65, y - 1.55, 6.85, 5.45, 2.2);
                let (u, v) = (x - 1.65, y - 1.55);
                let sun = (u + 2.0).hypot(v + 1.2) - 1.35;
                let peaks = polygon(u, v, &[(-5.7, 3.3), (-3.0, 0.9), (-1.3, 2.3), (1.7, -0.6), (5.7, 3.3), (5.2, 4.2), (-5.2, 4.2)]);
                let photo = front.max(-sun).max(-peaks);
                // the one behind, kept clear of the front
                let back = rounded(x + 1.65, y + 1.55, 6.85, 5.45, 2.2).max(-(front - 1.0));
                photo.min(back)
            }
            Glyph::Stack => {
                let card = rounded(x, y - 1.7, 6.15, 4.9, 2.1);
                let mid = rounded(x, y + 4.65, 4.9, 0.48, 0.48);
                let top = rounded(x, y + 6.2, 3.75, 0.44, 0.44);
                card.min(mid).min(top)
            }
            Glyph::Play => polygon(x, y, &[(-3.6, -5.6), (5.6, 0.0), (-3.6, 5.6)]),
            Glyph::Pause => rounded(x.abs() - 3.0, y, 1.5, 5.4, 0.6),
            Glyph::StepBack => rounded(x + 4.6, y, 0.8, 5.4, 0.3).min(polygon(x, y, &[(5.4, -5.4), (-3.0, 0.0), (5.4, 5.4)])),
            Glyph::StepForward => rounded(x - 4.6, y, 0.8, 5.4, 0.3).min(polygon(x, y, &[(-5.4, -5.4), (3.0, 0.0), (-5.4, 5.4)])),
            Glyph::Folder => {
                let tab = rounded(x + 3.4, y + 4.6, 3.0, 1.2, 0.8);
                let body = rounded(x, y - 0.9, 7.2, 5.2, 1.6).abs() - 0.75;
                tab.min(body)
            }
            Glyph::Swap => path(x, y - 2.7, &[(-5.5, 0.0), (5.5, 0.0), (3.2, -2.3)])
                .min(path(x, y + 2.7, &[(5.5, 0.0), (-5.5, 0.0), (-3.2, 2.3)])),
            Glyph::Loop => {
                // one arrow along the top that turns down at its left end; the other is it
                // turned half way round
                let arrow = |x: f32, y: f32| {
                    path(x, y, &[(-6.0, 1.4), (-6.0, -2.0), (-3.8, -4.2), (4.2, -4.2)])
                        .min(path(x, y, &[(2.4, -6.3), (4.6, -4.2), (2.4, -2.1)]))
                };
                arrow(x, y).min(arrow(-x, -y))
            }
            Glyph::Expand => {
                // one corner, mirrored into all four
                path(x.abs(), y.abs(), &[(2.0, 6.0), (6.0, 6.0), (6.0, 2.0)])
            }
            Glyph::Shrink => path(x.abs(), y.abs(), &[(2.5, 6.5), (2.5, 2.5), (6.5, 2.5)]),
            Glyph::Calendar => {
                let frame = rounded(x, y - 0.5, 6.6, 6.2, 2.0).abs() - 0.75;
                let head = seg(x, y, (-6.0, -2.3), (6.0, -2.3)) - 0.75;
                let hooks = seg(x.abs(), y, (3.0, -7.3), (3.0, -5.0)) - 0.75;
                let days = x.abs().min((x.abs() - 3.0).abs()).hypot((y - 0.9).abs().min((y - 3.8).abs())) - 0.9;
                frame.min(head).min(hooks).min(days)
            }
        }
    }
}
