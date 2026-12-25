//! Uploads the two current pictures as textures and draws them with shader.wgsl inside egui.
use crate::glass::engine::{self, Layer};
use crate::layout::View;
use crate::video::{Frame, Pixels};
use eframe::egui_wgpu::{self, wgpu};
use std::sync::Arc;

pub struct Draw {
    pub view: View,
    /// The glass interface for this frame; without it the picture is drawn alone.
    pub glass: Option<engine::Frame>,
    /// A frame is uploaded again only when its serial changes.
    pub frames: [Option<(u64, Arc<Frame>)>; 2],
}

struct Side {
    y: wgpu::Texture,
    uv: wgpu::Texture,
    size: (u32, u32),
    rgba: bool,
    deep: bool,
    serial: u64,
    info: [f32; 4],
    /// 16-bit scale, transfer curve (0 SDR, 1 PQ, 2 HLG), unused, unused.
    extra: [f32; 4],
}

pub struct Gpu {
    pipeline: wgpu::RenderPipeline,
    uniforms: wgpu::Buffer,
    sampler: wgpu::Sampler,
    sides: [Side; 2],
    bind: wgpu::BindGroup,
    /// The same picture drawn into the glass layer's backdrop texture.
    wall_pipeline: wgpu::RenderPipeline,
    wall_uniforms: wgpu::Buffer,
    wall_bind: wgpu::BindGroup,
    glass: Layer,
    linear_target: bool,
    /// The device can sample 16-bit normalised textures (needed for 10-bit video).
    deep_ok: bool,
    /// Reused buffer for the 10-bit to 8-bit fallback.
    scratch: Vec<u8>,
}

fn texture(d: &wgpu::Device, w: u32, h: u32, levels: u32, format: wgpu::TextureFormat) -> wgpu::Texture {
    d.create_texture(&wgpu::TextureDescriptor {
        label: None,
        size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
        mip_level_count: levels,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    })
}

/// `levels` above zero means an RGBA image with that many mip levels, zero means NV12 video
/// (or P010 with `deep`).
fn side(d: &wgpu::Device, w: u32, h: u32, levels: u32, deep: bool) -> Side {
    use wgpu::TextureFormat as F;
    let rgba = levels > 0;
    let (y, uv) = if rgba {
        (texture(d, w, h, levels, F::Rgba8Unorm), texture(d, 1, 1, 1, F::Rg8Unorm))
    } else {
        if deep {
            (texture(d, w, h, 1, F::R16Unorm), texture(d, w / 2, h / 2, 1, F::Rg16Unorm))
        } else {
            (texture(d, w, h, 1, F::R8Unorm), texture(d, w / 2, h / 2, 1, F::Rg8Unorm))
        }
    };
    Side {
        y,
        uv,
        rgba,
        deep,
        size: (w, h),
        serial: 0,
        info: [1.0, 1.0, 0.0, 0.0],
        extra: [1.0, 0.0, 0.0, 0.0],
    }
}

/// The high byte of every 16-bit little-endian sample, written into a reused buffer.
fn high_bytes(src: &[u8], dst: &mut Vec<u8>) {
    dst.clear();
    dst.extend(src.chunks_exact(2).map(|c| c[1]));
}

#[cfg(test)]
mod tests {
    #[test]
    fn high_bytes_keeps_top_byte_and_reuses_buffer() {
        let mut v = vec![9u8; 64];
        super::high_bytes(&[1, 2, 3, 4, 5, 6], &mut v);
        assert_eq!(v, [2, 4, 6]);
        assert!(v.capacity() >= 64);
    }
}

fn upload(q: &wgpu::Queue, tex: &wgpu::Texture, level: u32, data: &[u8], row: u32, w: u32, h: u32) {
    q.write_texture(
        wgpu::TexelCopyTextureInfo { mip_level: level, ..tex.as_image_copy() },
        data,
        wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(row), rows_per_image: None },
        wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
    );
}

fn bind(
    d: &wgpu::Device,
    p: &wgpu::RenderPipeline,
    u: &wgpu::Buffer,
    s: &wgpu::Sampler,
    sides: &[Side; 2],
) -> wgpu::BindGroup {
    let views = [&sides[0].y, &sides[0].uv, &sides[1].y, &sides[1].uv]
        .map(|t| t.create_view(&Default::default()));
    let mut entries = vec![
        wgpu::BindGroupEntry { binding: 0, resource: u.as_entire_binding() },
        wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(s) },
    ];
    for (i, v) in views.iter().enumerate() {
        entries.push(wgpu::BindGroupEntry {
            binding: 2 + i as u32,
            resource: wgpu::BindingResource::TextureView(v),
        });
    }
    d.create_bind_group(&wgpu::BindGroupDescriptor {
        label: None,
        layout: &p.get_bind_group_layout(0),
        entries: &entries,
    })
}

impl Gpu {
    pub fn new(state: &egui_wgpu::RenderState) -> Self {
        let d = &state.device;
        let shader = d.create_shader_module(wgpu::include_wgsl!("shader.wgsl"));
        let make = |format: wgpu::TextureFormat| d.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: None,
            layout: None,
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs"),
                buffers: &[],
                compilation_options: Default::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs"),
                targets: &[Some(format.into())],
                compilation_options: Default::default(),
            }),
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            multiview_mask: None,
            cache: None,
        });
        let pipeline = make(state.target_format);
        let wall_pipeline = make(engine::WALL);
        let uniforms = d.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: 128,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let wall_uniforms = d.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: 128,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let sampler = d.create_sampler(&wgpu::SamplerDescriptor {
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            ..Default::default()
        });
        let sides = [side(d, 2, 2, 0, false), side(d, 2, 2, 0, false)];
        let bind = bind(d, &pipeline, &uniforms, &sampler, &sides);
        let wall_bind = self::bind(d, &wall_pipeline, &wall_uniforms, &sampler, &sides);
        let glass = Layer::new(d, state.target_format, (2, 2));
        let deep_ok = d.features().contains(wgpu::Features::TEXTURE_FORMAT_16BIT_NORM);
        Self { pipeline, uniforms, sampler, sides, bind, wall_pipeline, wall_uniforms, wall_bind, glass, linear_target: state.target_format.is_srgb(), deep_ok, scratch: Vec::new() }
    }
}

impl egui_wgpu::CallbackTrait for Draw {
    fn prepare(
        &self,
        d: &wgpu::Device,
        q: &wgpu::Queue,
        _: &egui_wgpu::ScreenDescriptor,
        _: &mut wgpu::CommandEncoder,
        res: &mut egui_wgpu::CallbackResources,
    ) -> Vec<wgpu::CommandBuffer> {
        let g: &mut Gpu = res.get_mut().unwrap();
        for (i, f) in self.frames.iter().enumerate() {
            let Some((serial, f)) = f else {
                g.sides[i].info[3] = 0.0;
                continue;
            };
            if g.sides[i].serial == *serial {
                g.sides[i].info[3] = 1.0;
                continue;
            }
            let (levels, deep) = match &f.pixels {
                Pixels::Still(s) => (s.mips.len() as u32, false),
                Pixels::Nv12 { deep, .. } => (0, *deep && g.deep_ok),
            };
            let old = &g.sides[i];
            let same = old.size == (f.w, f.h)
                && old.rgba == (levels > 0)
                && old.deep == deep
                && (levels == 0 || old.y.mip_level_count() == levels);
            if !same {
                g.sides[i] = side(d, f.w, f.h, levels, deep);
                g.bind = bind(d, &g.pipeline, &g.uniforms, &g.sampler, &g.sides);
                g.wall_bind = bind(d, &g.wall_pipeline, &g.wall_uniforms, &g.sampler, &g.sides);
            }
            let s = &mut g.sides[i];
            match &f.pixels {
                Pixels::Still(still) => {
                    for (level, m) in still.mips.iter().enumerate() {
                        let (w, h) = m.dimensions();
                        upload(q, &s.y, level as u32, m, w * 4, w, h);
                    }
                    s.info = [1.0, -1.0, 0.0, 1.0];
                    s.extra = [1.0, 0.0, 0.0, 0.0];
                }
                Pixels::Nv12 { y, uv, deep: frame_deep, matrix, transfer, full } => {
                    if s.deep {
                        upload(q, &s.y, 0, y, f.w * 2, f.w, f.h);
                        upload(q, &s.uv, 0, uv, f.w * 2, f.w / 2, f.h / 2);
                    } else if *frame_deep {
                        // No 16-bit textures here: keep the top 8 of the 10 bits.
                        high_bytes(y, &mut g.scratch);
                        upload(q, &s.y, 0, &g.scratch, f.w, f.w, f.h);
                        high_bytes(uv, &mut g.scratch);
                        upload(q, &s.uv, 0, &g.scratch, f.w, f.w / 2, f.h / 2);
                    } else {
                        upload(q, &s.y, 0, y, f.w, f.w, f.h);
                        upload(q, &s.uv, 0, uv, f.w, f.w / 2, f.h / 2);
                    }
                    s.info = [1.0, f32::from(*matrix), *full as u8 as f32, 1.0];
                    // A 10-bit code sits in the top bits of a 16-bit sample.
                    let scale = if *frame_deep && s.deep { 65535.0 / 65472.0 } else { 1.0 };
                    s.extra = [scale, f32::from(*transfer), 0.0, 0.0];
                }
            }
            s.serial = *serial;
        }
        let v = &self.view;
        let sizes = [0, 1].map(|i| self.frames[i].as_ref().map(|(_, f)| (f.w, f.h)));
        let aspects = v.aspects(sizes);
        let mut info = [g.sides[0].info, g.sides[1].info];
        let mut lod = [0.0f32; 4];
        for i in 0..2 {
            info[i][0] = aspects[i];
            if let (Some(size), true) = (sizes[i], g.sides[i].rgba) {
                let density = v.density(v.shown(i, size).0, aspects[i]);
                info[i][2] = f32::from(density <= 1.001 && !v.smooth);
                lod[i] = density.max(1.0).log2();
            }
        }
        let cell = v.cell();
        let mut extra = [g.sides[0].extra, g.sides[1].extra];
        for i in 0..2 {
            extra[i][2] = f32::from(v.turns[i] & 3);
        }
        let data: [[f32; 4]; 8] = [
            [v.split, v.mode as f32, v.gain, cell[0] / cell[1]],
            info[0],
            info[1],
            [v.zoom, v.pan[0], v.pan[1], g.linear_target as u8 as f32],
            lod,
            extra[0],
            extra[1],
            [v.canvas[0], v.canvas[1], self.glass.as_ref().map_or(1.0, |g| g.scale), 0.0],
        ];
        q.write_buffer(&g.uniforms, 0, bytemuck::cast_slice(&data));
        if let Some(glass) = &self.glass {
            // The picture goes into the backdrop texture (stored as is, never linearised), the
            // glass pass then draws it with the controls over it.
            let mut wall = data;
            wall[3][3] = 0.0;
            q.write_buffer(&g.wall_uniforms, 0, bytemuck::cast_slice(&wall));
            g.glass.fit(d, (glass.size[0], glass.size[1]));
            let mut enc = d.create_command_encoder(&Default::default());
            {
                let view = g.glass.wall_view();
                let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: None,
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &view,
                        resolve_target: None,
                        depth_slice: None,
                        ops: wgpu::Operations::default(),
                    })],
                    ..Default::default()
                });
                pass.set_pipeline(&g.wall_pipeline);
                pass.set_bind_group(0, &g.wall_bind, &[]);
                pass.draw(0..3, 0..1);
            }
            q.submit([enc.finish()]);
            g.glass.update(d, q, glass);
        }
        Vec::new()
    }

    fn paint(
        &self,
        _: eframe::egui::PaintCallbackInfo,
        pass: &mut wgpu::RenderPass<'static>,
        res: &egui_wgpu::CallbackResources,
    ) {
        let g: &Gpu = res.get().unwrap();
        if self.glass.is_some() {
            g.glass.paint(pass);
            return;
        }
        pass.set_pipeline(&g.pipeline);
        pass.set_bind_group(0, &g.bind, &[]);
        pass.draw(0..3, 0..1);
    }
}
