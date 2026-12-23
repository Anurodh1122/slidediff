//! The glass layer's GPU side: the backdrop texture the picture is drawn into, its blurred copy,
//! the text layer, and the pass that draws the picture and the glass controls from them.
//! Ported from win-glass (`Gpu` in its main.rs); the backdrop is Compare's own picture.
use super::frost::Frost;
use super::{MAX_SLABS, Slab};
use eframe::egui_wgpu::wgpu;

/// The look settings in the order of win-glass's `settings::ITEMS` (the approved defaults).
pub const LOOK: [f32; 20] = [
    1.2, 15.0, 0.1, 0.08, 0.65, 3.0, 0.75, 0.5, 1.15, 0.035, 0.11, 0.86, 0.14, 0.93, 1.0, 0.08, 0.08, 3.2, 1.0, 0.85,
];

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub struct Globals {
    size: [f32; 2],
    origin: [f32; 2],
    screen: [f32; 2],
    hover: f32,
    count: f32,
    live: f32,
    scale: f32,
    lin: f32,
    preset: f32,
    look: [[f32; 4]; 5],
    slabs: [Slab; MAX_SLABS],
}

/// What the interface wants drawn this frame.
pub struct Frame {
    pub slabs: Vec<Slab>,
    pub hover: Option<usize>,
    /// Physical px per logical px.
    pub scale: f32,
    /// Where the canvas starts in the frame, physical px.
    pub origin: [f32; 2],
    /// Canvas size, physical px.
    pub size: [u32; 2],
    /// Half the short side of the main glass pane, logical px (sets its corner roundness).
    pub body_short: f32,
    /// Changes when the text does; `labels` is the painted text for it (RGBA, canvas sized).
    pub labels_key: u64,
    pub labels: std::sync::Arc<Vec<u8>>,
}

pub struct Layer {
    pipeline: wgpu::RenderPipeline,
    uniforms: wgpu::Buffer,
    sampler: wgpu::Sampler,
    size: (u32, u32),
    pub wall: wgpu::Texture,
    frost: Frost,
    labels: wgpu::Texture,
    bind: wgpu::BindGroup,
    inked: Option<u64>,
    linear_target: bool,
    /// The dock's look on this PC.
    look: [f32; 20],
    /// The main pane's preset as the shader takes it: 0 off, 1 dock dark, 2 dock light, 3 clear, 4 regular.
    preset: f32,
}

/// The names and ranges of `LOOK`'s values, as win-glass writes them in its settings file.
const ITEMS: [(&str, f32, f32); 20] = [
    ("refract", 0.0, 1.5), ("curve", 3.0, 30.0), ("dispersion", 0.0, 1.0), ("frost", 0.0, 1.0),
    ("rim_frost", 0.0, 1.0), ("rim_falloff", 0.5, 12.0), ("tile_refract", 0.0, 2.0), ("tile_frost", 0.0, 2.0),
    ("saturation", 0.5, 1.8), ("lift", 0.0, 0.5), ("hover_lift", 0.0, 0.5), ("brightness", 0.6, 1.2),
    ("tint", 0.0, 0.5), ("tile_dark", 0.4, 1.0), ("edge", 0.0, 2.0), ("glow", 0.0, 0.5),
    ("shadow", 0.0, 0.3), ("corner", 2.0, 6.0), ("radius", 0.4, 1.0), ("tile_radius", 0.4, 1.0),
];

/// `LOOK` with the `name = value` lines of a win-glass settings file applied. Other lines (the
/// dock's own options) and bad values are ignored.
fn look_from(text: &str) -> [f32; 20] {
    let mut look = LOOK;
    for line in text.lines() {
        let Some((name, value)) = line.split_once('=') else { continue };
        let Some(at) = ITEMS.iter().position(|i| i.0 == name.trim()) else { continue };
        if let Ok(v) = value.trim().parse::<f32>()
            && v.is_finite()
        {
            look[at] = v.clamp(ITEMS[at].1, ITEMS[at].2);
        }
    }
    look
}

/// The last value of the `name = value` line `name` in the dock's settings file.
fn setting<'a>(text: &'a str, name: &str) -> Option<&'a str> {
    text.lines().filter_map(|l| l.split_once('=')).filter(|(n, _)| n.trim() == name).map(|(_, v)| v.trim()).last()
}

/// The `apple` line of the dock's settings file: 0 off, 1 dark, 2 light. `on` follows the Windows
/// theme in the dock; Compare is always dark with white labels, so there it means dark.
fn apple_from(text: &str) -> f32 {
    match setting(text, "apple") {
        Some("on" | "dark") => 1.0,
        Some("light") => 2.0,
        _ => 0.0,
    }
}

/// The `panels` line (win-glass `Panels`): 0 off, 3 clear, 4 regular. Missing or unknown is regular.
fn panels_from(text: &str) -> f32 {
    match setting(text, "panels") {
        Some("off") => 0.0,
        Some("clear") => 3.0,
        _ => 4.0,
    }
}

/// The main pane's preset: the dock look from `apple` when it is on, otherwise `panels`.
fn preset_from(text: &str) -> f32 {
    match apple_from(text) {
        0.0 => panels_from(text),
        dock => dock,
    }
}

/// The dock's settings file, read once; empty where there is no dock.
fn dock_settings() -> String {
    let file = std::env::var_os("APPDATA")
        .map(|base| std::path::PathBuf::from(base).join("win-glass").join("settings.txt"));
    file.and_then(|f| std::fs::read_to_string(f).ok()).unwrap_or_default()
}

/// The dock's look, with a flyout's changes: the main pane more frosted, its corners from its size
/// (win-glass `Surface::draw`). Every preset was fitted at the dock's own frost, so it keeps that.
fn look_for(base: [f32; 20], body_short: f32, preset: f32) -> [f32; 20] {
    let mut look = base;
    if preset == 0.0 {
        look[3] = (look[3] + 0.45).min(1.0); // frost
    }
    look[4] = 0.9; // rim_frost
    look[18] = (26.0 / body_short.max(1.0)).clamp(0.05, 1.0); // radius
    look[19] = 0.9; // tile_radius
    look[13] = 0.82; // tile_dark
    look
}

pub const WALL: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

fn texture(d: &wgpu::Device, w: u32, h: u32, usage: wgpu::TextureUsages) -> wgpu::Texture {
    d.create_texture(&wgpu::TextureDescriptor {
        label: None,
        size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: WALL,
        usage,
        view_formats: &[],
    })
}

impl Layer {
    pub fn new(d: &wgpu::Device, target: wgpu::TextureFormat, size: (u32, u32)) -> Self {
        let shader = d.create_shader_module(wgpu::include_wgsl!("glass.wgsl"));
        let pipeline = d.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: None,
            layout: None,
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs"),
                compilation_options: Default::default(),
                targets: &[Some(target.into())],
            }),
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            multiview_mask: None,
            cache: None,
        });
        let uniforms = d.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: size_of::<Globals>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let sampler = d.create_sampler(&wgpu::SamplerDescriptor {
            address_mode_u: wgpu::AddressMode::MirrorRepeat,
            address_mode_v: wgpu::AddressMode::MirrorRepeat,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let (wall, frost, labels, bind) = Self::sized(d, &pipeline, &uniforms, &sampler, size);
        let settings = dock_settings();
        Self { pipeline, uniforms, sampler, size, wall, frost, labels, bind, inked: None, linear_target: target.is_srgb(), look: look_from(&settings), preset: preset_from(&settings) }
    }

    fn sized(
        d: &wgpu::Device,
        pipeline: &wgpu::RenderPipeline,
        uniforms: &wgpu::Buffer,
        sampler: &wgpu::Sampler,
        (w, h): (u32, u32),
    ) -> (wgpu::Texture, Frost, wgpu::Texture, wgpu::BindGroup) {
        let wall = texture(d, w, h, wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_DST);
        let frost = Frost::new(d, &wall);
        let labels = texture(d, w, h, wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST);
        let views = [&wall, &frost.texture, &labels].map(|t| t.create_view(&Default::default()));
        let bind = d.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &pipeline.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: uniforms.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&views[0]) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(&views[1]) },
                wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::TextureView(&views[2]) },
                wgpu::BindGroupEntry { binding: 4, resource: wgpu::BindingResource::Sampler(sampler) },
            ],
        });
        (wall, frost, labels, bind)
    }

    /// Make the backdrop and text textures match the canvas.
    pub fn fit(&mut self, d: &wgpu::Device, size: (u32, u32)) {
        let size = (size.0.max(1), size.1.max(1));
        if size == self.size {
            return;
        }
        let (wall, frost, labels, bind) = Self::sized(d, &self.pipeline, &self.uniforms, &self.sampler, size);
        (self.wall, self.frost, self.labels, self.bind, self.size, self.inked) = (wall, frost, labels, bind, size, None);
    }

    pub fn wall_view(&self) -> wgpu::TextureView {
        self.wall.create_view(&Default::default())
    }

    /// Blur the backdrop (after the picture was drawn into it) and upload this frame's controls.
    pub fn update(&mut self, d: &wgpu::Device, q: &wgpu::Queue, f: &Frame) {
        self.frost.run(d, q);
        if self.inked != Some(f.labels_key) {
            let (w, h) = self.size;
            if f.labels.len() == (w * h * 4) as usize {
                q.write_texture(
                    self.labels.as_image_copy(),
                    &f.labels,
                    wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(4 * w), rows_per_image: None },
                    wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
                );
                self.inked = Some(f.labels_key);
            }
        }
        let n = f.slabs.len().min(MAX_SLABS);
        let mut g = Globals {
            size: [self.size.0 as f32, self.size.1 as f32],
            origin: f.origin,
            screen: [self.size.0 as f32, self.size.1 as f32],
            hover: f.hover.map_or(-1.0, |h| h as f32),
            count: n as f32,
            live: 1.0,
            scale: f.scale,
            lin: f32::from(self.linear_target),
            preset: self.preset,
            look: bytemuck::cast(look_for(self.look, f.body_short, self.preset)),
            slabs: [Slab::default(); MAX_SLABS],
        };
        g.slabs[..n].copy_from_slice(&f.slabs[..n]);
        q.write_buffer(&self.uniforms, 0, bytemuck::bytes_of(&g));
    }

    pub fn paint(&self, pass: &mut wgpu::RenderPass<'static>) {
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &self.bind, &[]);
        pass.draw(0..3, 0..1);
    }
}

#[cfg(test)]
mod look_tests {
    use super::*;

    #[test]
    fn the_docks_apple_setting_reaches_the_main_pane() {
        assert_eq!(apple_from(""), 0.0);
        assert_eq!(apple_from("apple = off"), 0.0);
        assert_eq!((apple_from("frost = 0.02\napple = on\n"), apple_from("apple = dark")), (1.0, 1.0));
        assert_eq!(apple_from("apple = light"), 2.0);
        assert_eq!(apple_from("apple = banana"), 0.0);
        // the fit was made at the dock's own frost; with no preset the flyout frost is added
        assert_eq!(look_for(LOOK, 40.0, 1.0)[3], LOOK[3]);
        assert_eq!(look_for(LOOK, 40.0, 4.0)[3], LOOK[3]);
        assert_eq!(look_for(LOOK, 40.0, 3.0)[3], LOOK[3]);
        assert!(look_for(LOOK, 40.0, 0.0)[3] > LOOK[3]);
    }

    #[test]
    fn the_panels_setting_picks_regular_or_clear_glass() {
        assert_eq!(panels_from(""), 4.0, "missing is regular");
        assert_eq!(panels_from("frost = 0.1\n"), 4.0);
        assert_eq!(panels_from("panels = regular"), 4.0);
        assert_eq!(panels_from("panels = clear"), 3.0);
        assert_eq!(panels_from("panels=off"), 0.0);
        assert_eq!(panels_from("panels = banana"), 4.0, "garbage is regular");
        assert_eq!(panels_from("panels = off\npanels = clear\n"), 3.0, "the last line wins");
    }

    #[test]
    fn apple_overrides_panels_and_panels_fill_in_otherwise() {
        assert_eq!(preset_from(""), 4.0);
        assert_eq!(preset_from("panels = clear"), 3.0);
        assert_eq!(preset_from("panels = off"), 0.0);
        assert_eq!(preset_from("apple = on\npanels = clear"), 1.0);
        assert_eq!(preset_from("apple = dark\npanels = regular"), 1.0);
        assert_eq!(preset_from("apple = light\npanels = off"), 2.0);
        assert_eq!(preset_from("apple = off\npanels = clear"), 3.0, "apple off leaves the panels");
        assert_eq!(preset_from("apple = ???\npanels = off"), 0.0);
    }

    #[test]
    fn the_shader_has_the_glasswright_presets() {
        let shader = include_str!("glass.wgsl");
        for part in [
            "fn measuredGlass", "fn dockDark", "fn dockLight", "fn soft", "fn sharp", "fn toneOf", "fn edgeLight", "fn lumaOf",
            "preset: f32", "return mix(out, dockDark", "return mix(out, measuredGlass", "c += bleed(",
            "sdBox(pc, half, radius, G.look[4].y)",
        ] {
            assert!(shader.contains(part), "{part}");
        }
        assert!(!shader.contains("G.apple") && !shader.contains("appleDock"), "renamed");
        // the panel's soft picture is built from the sharp one, not from backdrop() (which mixes in the frosted one)
        let soft = &shader[shader.find("fn soft(").unwrap()..];
        let soft = &soft[..soft.find("\n}").unwrap()];
        assert!(soft.contains("sharp(") && !soft.contains("backdrop("));
        let sharp = &shader[shader.find("fn sharp(").unwrap()..];
        assert!(sharp[..sharp.find("\n}").unwrap()].contains("wall"), "sharp reads the wall texture");
    }

    /// Renders one panel over a gradient picture with the given preset; None where there is no GPU.
    fn render(preset: f32) -> Option<Vec<u8>> {
        use std::task::{Context, Poll, Waker};
        fn block<T>(f: impl Future<Output = T>) -> T {
            let mut f = std::pin::pin!(f);
            let mut cx = Context::from_waker(Waker::noop());
            loop {
                if let Poll::Ready(v) = f.as_mut().poll(&mut cx) {
                    return v;
                }
                std::thread::yield_now();
            }
        }
        const N: u32 = 128;
        let instance = wgpu::Instance::default();
        let adapter = block(instance.request_adapter(&wgpu::RequestAdapterOptions::default())).ok()?;
        let (d, q) = block(adapter.request_device(&Default::default())).ok()?;
        let mut layer = Layer::new(&d, WALL, (N, N));
        layer.preset = preset;
        let picture: Vec<u8> = (0..N * N)
            .flat_map(|i| {
                let (x, y) = (i % N, i / N);
                let stripe = if (x / 8 + y / 8) % 2 == 0 { 40 } else { 0 };
                [(x * 2) as u8, (y * 2) as u8, (200 - x) as u8 + stripe, 255]
            })
            .collect();
        q.write_texture(
            layer.wall.as_image_copy(),
            &picture,
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(4 * N), rows_per_image: None },
            wgpu::Extent3d { width: N, height: N, depth_or_array_layers: 1 },
        );
        let slab = Slab { rect: [24.0, 24.0, 80.0, 80.0], style: [0.0, 0.0, 1.0, 1.0], color: [0.0; 4] };
        let frame = Frame { slabs: vec![slab], hover: None, scale: 1.0, origin: [0.0, 0.0], size: [N, N], body_short: 40.0, labels_key: 1, labels: Default::default() };
        layer.update(&d, &q, &frame);
        let target = texture(&d, N, N, wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC);
        let out = d.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: u64::from(4 * N * N),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut enc = d.create_command_encoder(&Default::default());
        {
            let view = target.create_view(&Default::default());
            let mut pass = enc
                .begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: None,
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment { view: &view, resolve_target: None, depth_slice: None, ops: wgpu::Operations::default() })],
                    ..Default::default()
                })
                .forget_lifetime();
            layer.paint(&mut pass);
        }
        enc.copy_texture_to_buffer(
            target.as_image_copy(),
            wgpu::TexelCopyBufferInfo { buffer: &out, layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(4 * N), rows_per_image: None } },
            wgpu::Extent3d { width: N, height: N, depth_or_array_layers: 1 },
        );
        q.submit([enc.finish()]);
        out.slice(..).map_async(wgpu::MapMode::Read, |r| r.unwrap());
        d.poll(wgpu::PollType::wait_indefinitely()).ok()?;
        let bytes = out.slice(..).get_mapped_range().ok()?.to_vec();
        Some(bytes)
    }

    #[test]
    fn regular_and_clear_panels_render_differently_from_off() {
        let Some(off) = render(0.0) else {
            eprintln!("no GPU adapter: skipped");
            return;
        };
        let regular = render(4.0).unwrap();
        let clear = render(3.0).unwrap();
        let inside = |img: &[u8]| -> Vec<u8> {
            (40..90u32).flat_map(|y| (40..90u32).flat_map(move |x| (0..3).map(move |c| (y * 128 + x) as usize * 4 + c))).map(|i| img[i]).collect()
        };
        let (o, r, c) = (inside(&off), inside(&regular), inside(&clear));
        assert_ne!(o, r, "regular differs from off");
        assert_ne!(o, c, "clear differs from off");
        assert_ne!(r, c, "regular differs from clear");
        // outside the panel and its shadow the picture is untouched by the preset
        let corner = |img: &[u8]| img[..4 * 4].to_vec();
        assert_eq!(corner(&off), corner(&regular));
        assert_eq!(corner(&off), corner(&clear));
        // a real image: not blank, and not all one value
        for img in [&regular, &clear] {
            assert!(img.chunks(4).all(|p| p[3] == 255));
            assert!(img.iter().any(|&b| b > 0) && img.iter().any(|&b| b < 255));
        }
    }

    #[test]
    fn the_shadow_is_short_and_does_not_spread() {
        let Some(img) = render(4.0) else {
            eprintln!("no GPU adapter: skipped");
            return;
        };
        let px = |x: u32, y: u32| -> [u8; 3] {
            let i = (y * 128 + x) as usize * 4;
            [img[i], img[i + 1], img[i + 2]]
        };
        let picture = |x: u32, y: u32| -> [u8; 3] {
            let stripe = if (x / 8 + y / 8) % 2 == 0 { 40 } else { 0 };
            [(x * 2) as u8, (y * 2) as u8, (200 - x) as u8 + stripe]
        };
        // the panel's bottom edge is at y = 104: 3 px below it is shaded, 14 px below it is not
        let (near, far) = (px(64, 107), px(64, 118));
        let sum = |c: [u8; 3]| c.iter().map(|&v| u32::from(v)).sum::<u32>();
        assert!(sum(near) < sum(picture(64, 107)), "shadow under the edge");
        assert_eq!(far, picture(64, 118), "no shadow 14 px away");
    }

    #[test]
    fn the_docks_settings_file_changes_the_glass() {
        assert_eq!(look_from(""), LOOK);
        let look = look_from("# comment\nrefract = 0.3\ntint=9\ngpu = auto\ncurve = nonsense\nfrost = NaN\n");
        assert_eq!(look[0], 0.3);
        assert_eq!(look[12], 0.5, "clamped to the dock's range");
        assert_eq!((look[1], look[3]), (LOOK[1], LOOK[3]), "bad values are ignored");
        // and every built-in value is inside the range it is clamped to
        for (v, (name, min, max)) in LOOK.iter().zip(ITEMS) {
            assert!((min..=max).contains(v), "{name} {v}");
        }
    }
}
