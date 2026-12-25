// Placement rules are mirrored in layout.rs (used for zoom and pan, tested there).
struct U {
    // split (0..1), mode (0 slider, 1 side by side, 2 difference, 3 A, 4 B), gain, cell aspect
    p: vec4<f32>,
    // per side: drawn aspect, colour (0 BT.601, 1 BT.709, 2 BT.2020, -1 RGBA image), full range or exact pixels, present
    a: vec4<f32>,
    b: vec4<f32>,
    // zoom, pan x, pan y, linear target
    v: vec4<f32>,
    // mip level A, mip level B
    l: vec4<f32>,
    // per side: 16-bit scale, transfer curve (0 SDR, 1 PQ, 2 HLG), clockwise quarter turns
    c: vec4<f32>,
    d: vec4<f32>,
    // canvas width px, height px, physical px per logical px
    e: vec4<f32>,
}
@group(0) @binding(0) var<uniform> u: U;
@group(0) @binding(1) var s: sampler;
@group(0) @binding(2) var ya: texture_2d<f32>;
@group(0) @binding(3) var ca: texture_2d<f32>;
@group(0) @binding(4) var yb: texture_2d<f32>;
@group(0) @binding(5) var cb: texture_2d<f32>;

struct V { @builtin(position) pos: vec4<f32>, @location(0) uv: vec2<f32> }

@vertex
fn vs(@builtin(vertex_index) i: u32) -> V {
    let p = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    return V(vec4<f32>(p * vec2<f32>(2.0, -2.0) + vec2<f32>(-1.0, 1.0), 0.0, 1.0), p);
}

fn rgb(y: f32, c: vec2<f32>, side: vec4<f32>, extra: vec4<f32>) -> vec3<f32> {
    var l = y * extra.x;
    var d = c * extra.x - vec2<f32>(128.0 / 255.0);
    if side.z < 0.5 {
        l = (l - 16.0 / 255.0) * 255.0 / 219.0;
        d = d * 255.0 / 224.0;
    }
    var k = vec2<f32>(0.299, 0.114);
    if side.y > 1.5 { k = vec2<f32>(0.2627, 0.0593); } else if side.y > 0.5 { k = vec2<f32>(0.2126, 0.0722); }
    let r = l + 2.0 * (1.0 - k.x) * d.y;
    let b = l + 2.0 * (1.0 - k.y) * d.x;
    let g = (l - k.x * r - k.y * b) / (1.0 - k.x - k.y);
    return clamp(vec3<f32>(r, g, b), vec3<f32>(0.0), vec3<f32>(1.0));
}

// HDR to a standard screen. `e` is non-linear BT.2020 RGB. Scene brightness is relative to
// SDR white (203 nits); highlights above a knee are rolled off smoothly towards 1.0.
fn pq_eotf(e: vec3<f32>) -> vec3<f32> {
    let p = pow(max(e, vec3<f32>(0.0)), vec3<f32>(1.0 / 78.84375));
    return pow(max(p - 0.8359375, vec3<f32>(0.0)) / (18.8515625 - 18.6875 * p), vec3<f32>(1.0 / 0.1593017578125));
}

fn hlg_inverse_oetf(e: vec3<f32>) -> vec3<f32> {
    return select(e * e / 3.0, (exp((e - 0.55991073) / 0.17883277) + 0.28466892) / 12.0, e > vec3<f32>(0.5));
}

fn rolloff(l: f32) -> f32 {
    let knee = 0.6;
    if l <= knee { return l; }
    let x = (l - knee) / (1.0 - knee);
    let x_peak = (4.93 - knee) / (1.0 - knee);
    let big = x_peak / (x_peak - 1.0);
    return min(knee + (1.0 - knee) * x / (1.0 + x / big), 1.0);
}

fn hdr_to_sdr(e: vec3<f32>, curve: f32) -> vec3<f32> {
    var lin: vec3<f32>;
    if curve < 1.5 {
        lin = pq_eotf(e) * (10000.0 / 203.0);
    } else {
        lin = pow(hlg_inverse_oetf(e), vec3<f32>(1.2)) * (1000.0 / 203.0);
    }
    let to709 = mat3x3<f32>(
        vec3<f32>(1.6605, -0.1246, -0.0182),
        vec3<f32>(-0.5876, 1.1329, -0.1006),
        vec3<f32>(-0.0728, -0.0083, 1.1187),
    );
    let c = max(to709 * lin, vec3<f32>(0.0));
    let l = dot(c, vec3<f32>(0.2126, 0.7152, 0.0722));
    let mapped = c * (rolloff(l) / max(l, 1e-5));
    return pow(clamp(mapped, vec3<f32>(0.0), vec3<f32>(1.0)), vec3<f32>(1.0 / 2.2));
}

// The colour of one side at texture coordinate t; transparency shows the backdrop.
// Explicit levels: these samples sit next to non-uniform branches.
fn colour(luma: texture_2d<f32>, chroma: texture_2d<f32>, t: vec2<f32>, side: vec4<f32>, extra: vec4<f32>, lod: f32, backdrop: vec3<f32>) -> vec3<f32> {
    if side.y < -0.5 {
        var c: vec4<f32>;
        if side.z > 0.5 {
            let size = vec2<f32>(textureDimensions(luma, 0));
            c = textureLoad(luma, vec2<i32>(clamp(t * size, vec2<f32>(0.0), size - 1.0)), 0);
        } else {
            c = textureSampleLevel(luma, s, t, lod);
        }
        return mix(backdrop, c.rgb, c.a);
    }
    let c = rgb(textureSampleLevel(luma, s, t, 0.0).r, textureSampleLevel(chroma, s, t, 0.0).rg, side, extra);
    if extra.y > 0.5 { return hdr_to_sdr(c, extra.y); }
    return c;
}

// Map a point of a cell (0..1) to texture coordinates, keeping the picture's aspect.
fn place(p: vec2<f32>, cell_aspect: f32, aspect: f32) -> vec2<f32> {
    var q = (p - vec2<f32>(0.5)) / u.v.x;
    if cell_aspect > aspect { q.x *= cell_aspect / aspect; } else { q.y *= aspect / cell_aspect; }
    return q + u.v.yz + vec2<f32>(0.5);
}

// Where a picture turned k quarter turns clockwise comes from in the stored picture (layout.rs `unturn`).
fn turn(t: vec2<f32>, k: f32) -> vec2<f32> {
    if k < 0.5 { return t; }
    if k < 1.5 { return vec2<f32>(t.y, 1.0 - t.x); }
    if k < 2.5 { return vec2<f32>(1.0 - t.x, 1.0 - t.y); }
    return vec2<f32>(1.0 - t.y, t.x);
}

fn inside(t: vec2<f32>) -> bool { return all(t >= vec2<f32>(0.0)) && all(t <= vec2<f32>(1.0)); }

@fragment
fn fs(v: V) -> @location(0) vec4<f32> {
    let mode = u32(u.p.y);
    var p = v.uv;
    var use_b = mode == 4u || (mode == 0u && v.uv.x > u.p.x);
    if mode == 1u {
        use_b = v.uv.x > 0.5;
        p.x = fract(v.uv.x * 2.0);
    }
    let ta = turn(place(p, u.p.w, u.a.x), u.c.z);
    let tb = turn(place(p, u.p.w, u.b.x), u.d.z);
    // Checkerboard behind transparent pixels.
    let tile = floor(v.pos.xy / 10.0);
    let backdrop = vec3<f32>(select(0.16, 0.24, (i32(tile.x + tile.y) & 1) == 1));
    let a = colour(ya, ca, ta, u.a, u.c, u.l.x, backdrop);
    let b = colour(yb, cb, tb, u.b, u.d, u.l.y, backdrop);
    var out = vec3<f32>(0.035);
    if mode == 2u {
        if inside(ta) && inside(tb) && u.a.w > 0.5 && u.b.w > 0.5 {
            out = clamp(abs(a - b) * u.p.z, vec3<f32>(0.0), vec3<f32>(1.0));
        }
    } else if use_b {
        if inside(tb) && u.b.w > 0.5 { out = b; }
    } else {
        if inside(ta) && u.a.w > 0.5 { out = a; }
    }
    // The slider's divider line and handle belong to the picture: the glass controls sit over them.
    if mode == 0u {
        let px = v.uv * u.e.xy;
        let k = u.e.z;
        let at = u.p.x * u.e.x;
        let line = 1.0 - smoothstep(0.75 * k, 0.75 * k + 1.0, abs(px.x - at));
        let dot_ = 1.0 - smoothstep(9.0 * k - 1.0, 9.0 * k, length(px - vec2<f32>(at, 0.5 * u.e.y)));
        out = mix(out, vec3<f32>(1.0), max(line, dot_));
    }
    if u.v.w > 0.5 { out = pow(out, vec3<f32>(2.2)); }
    return vec4<f32>(out, 1.0);
}
