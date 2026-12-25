//! Frame graph: cull -> terrain + sky + entities + translucency -> post -> target.

use super::camera::{Camera, side_planes};
use super::entity::{EVertex, Scene, Texture};
use super::gpu::{Gpu, upload_blocks};
use super::shaderpack::ShaderPack;
use super::terrain::{DrawGpu, TerrainGpu};
use crate::assets::terrain::Terrain;
use crate::world::{ClientWorld, Skin};
use glam::{IVec3, Mat4, Vec3, Vec4};
use std::collections::HashMap;
use std::num::NonZeroU64;
use uuid::Uuid;

pub const DEPTH: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub struct Globals {
    view_proj: Mat4,
    inv_view_proj: Mat4,
    cam_int: [i32; 4],
    /// `w` is the depth value of the sky.
    cam_frac: Vec4,
    sun: Vec4,
    sky_top: Vec4,
    sky_horizon: Vec4,
    fog: Vec4,
    light: Vec4,
    held: Vec4,
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct CullUniform {
    planes: [Vec4; 4],
    cam_int: [i32; 4],
    cam_frac: Vec4,
    count: u32,
    horizon: u32,
    pad: [u32; 2],
}

/// Everything about a frame that is not geometry.
#[derive(Clone, Debug)]
pub struct Environment {
    /// 0-24000.
    pub time: f32,
    /// Seconds, for animation.
    pub clock: f32,
    pub rain: f32,
    pub fullbright: f32,
    /// Held light range in blocks.
    pub held_light: f32,
    pub sky: Option<([f32; 3], [f32; 3])>,
    pub underwater: bool,
    /// Distance in blocks where fog becomes opaque.
    pub view_distance: f32,
    pub motion_blur: f32,
    /// Menu backdrop blur radius in pixels.
    pub blur: f32,
    pub dimension: i32,
}

impl Default for Environment {
    fn default() -> Self {
        Self {
            time: 6000.0,
            clock: 0.0,
            rain: 0.0,
            fullbright: 0.0,
            held_light: 0.0,
            sky: None,
            underwater: false,
            view_distance: 192.0,
            motion_blur: 0.0,
            blur: 0.0,
            dimension: 0,
        }
    }
}

pub struct Light {
    pub sun: Vec3,
    pub day: f32,
}

/// Sun direction and daylight for a time of day (0 = sunrise, 6000 = noon).
pub fn celestial(time: f32) -> Light {
    let a = (time / 24000.0) * std::f32::consts::TAU;
    let sun = Vec3::new(a.cos(), a.sin(), 0.12).normalize();
    Light { sun, day: ((sun.y + 0.18) * 2.6).clamp(0.0, 1.0) * 0.86 + 0.14 }
}

impl Environment {
    fn sky_colors(&self) -> (Vec3, Vec3) {
        if let Some((t, h)) = self.sky {
            return (t.into(), h.into());
        }
        match self.dimension {
            1 => return (Vec3::new(0.2, 0.03, 0.03), Vec3::new(0.25, 0.05, 0.04)),
            2 => return (Vec3::new(0.05, 0.04, 0.07), Vec3::new(0.08, 0.06, 0.1)),
            _ => {}
        }
        let d = (celestial(self.time).day - 0.14) / 0.86;
        let top = Vec3::new(0.01, 0.015, 0.045).lerp(Vec3::new(0.36, 0.58, 0.98), d);
        let hor = Vec3::new(0.03, 0.04, 0.09).lerp(Vec3::new(0.70, 0.83, 1.0), d);
        let grey = Vec3::splat(0.42 * d + 0.05);
        (top.lerp(grey, self.rain * 0.8), hor.lerp(grey * 1.1, self.rain * 0.8))
    }

    pub fn globals(&self, cam: &Camera, view_proj: Mat4, sky_depth: f32, size: (u32, u32), res: u32) -> Globals {
        let (cam_int, frac) = cam.split_pos();
        let l = celestial(self.time);
        let (top, hor) = self.sky_colors();
        let day = if self.dimension == 0 { l.day * (1.0 - self.rain * 0.25) } else { 0.45 };
        let stars = if self.dimension == 0 { (0.5 - l.day).max(0.0) * 2.5 } else { 0.0 };
        Globals {
            view_proj,
            inv_view_proj: view_proj.inverse(),
            cam_int: cam_int.extend(0).to_array(),
            cam_frac: frac.extend(sky_depth),
            sun: l.sun.extend(stars.min(1.0)),
            sky_top: top.extend(1.0),
            sky_horizon: hor.extend(1.0),
            fog: Vec4::new(self.view_distance * 0.72, self.view_distance * 0.98, f32::from(u8::from(self.underwater)), 0.0),
            light: Vec4::new(day, self.fullbright, self.clock, self.rain),
            held: Vec4::new(self.held_light, size.0 as f32, size.1 as f32, res as f32),
        }
    }
}

/// Built-in pipelines for one output configuration.
struct Pipelines {
    terrain: wgpu::RenderPipeline,
    translucent: wgpu::RenderPipeline,
    sky: wgpu::RenderPipeline,
    entity: wgpu::RenderPipeline,
    blend: wgpu::RenderPipeline,
    lines: wgpu::RenderPipeline,
}

struct Targets {
    size: (u32, u32),
    color: wgpu::Texture,
    color_view: wgpu::TextureView,
    depth: wgpu::TextureView,
    history: [wgpu::TextureView; 2],
    history_tex: [wgpu::Texture; 2],
    flip: usize,
    fresh: bool,
}

struct Growable {
    buffer: wgpu::Buffer,
    label: &'static str,
    usage: wgpu::BufferUsages,
}

impl Growable {
    fn new(gpu: &Gpu, label: &'static str, usage: wgpu::BufferUsages) -> Self {
        Self { buffer: Self::make(gpu, label, usage, 1 << 16), label, usage }
    }
    fn make(gpu: &Gpu, label: &'static str, usage: wgpu::BufferUsages, size: u64) -> wgpu::Buffer {
        gpu.device.create_buffer(&wgpu::BufferDescriptor { label: Some(label), size, usage: usage | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false })
    }
    /// Ensures room for `size` bytes; returns true if the buffer was replaced.
    fn reserve(&mut self, gpu: &Gpu, size: u64) -> bool {
        if size <= self.buffer.size() {
            return false;
        }
        self.buffer = Self::make(gpu, self.label, self.usage, size.next_power_of_two());
        true
    }
    fn write<T: bytemuck::Pod>(&mut self, gpu: &Gpu, data: &[T]) -> bool {
        let bytes: &[u8] = bytemuck::cast_slice(data);
        let r = self.reserve(gpu, bytes.len() as u64);
        if !bytes.is_empty() {
            gpu.queue.write_buffer(&self.buffer, 0, bytes);
        }
        r
    }
}

pub struct Renderer {
    pub gpu: Gpu,
    pub format: wgpu::TextureFormat,
    pub terrain: TerrainGpu,
    pub pack: Option<ShaderPack>,
    globals_layout: wgpu::BindGroupLayout,
    pub texture_layout: wgpu::BindGroupLayout,
    pipelines: Pipelines,
    pack_pipelines: Option<Pipelines>,
    globals: wgpu::Buffer,
    globals_bind: wgpu::BindGroup,
    blocks_view: wgpu::TextureView,
    blocks_bind: wgpu::BindGroup,
    block_layers: usize,
    block_res: u32,
    block_sampler: wgpu::Sampler,
    pixel_sampler: wgpu::Sampler,
    linear_sampler: wgpu::Sampler,
    skins: HashMap<Texture, wgpu::BindGroup>,
    cull: wgpu::ComputePipeline,
    cull_layout: wgpu::BindGroupLayout,
    cull_uniform: [wgpu::Buffer; 2],
    slopes: wgpu::Buffer,
    draws: [Growable; 2],
    args: [Growable; 2],
    entity_vertices: Growable,
    post: wgpu::RenderPipeline,
    post_layout: wgpu::BindGroupLayout,
    post_uniform: wgpu::Buffer,
    targets: Option<Targets>,
}

const TERRAIN_BUFFERS: [Option<wgpu::VertexBufferLayout<'static>>; 2] = [
    Some(wgpu::VertexBufferLayout { array_stride: 8, step_mode: wgpu::VertexStepMode::Vertex, attributes: &[wgpu::VertexAttribute { format: wgpu::VertexFormat::Uint32x2, offset: 0, shader_location: 0 }] }),
    Some(wgpu::VertexBufferLayout {
        array_stride: std::mem::size_of::<DrawGpu>() as u64,
        step_mode: wgpu::VertexStepMode::Instance,
        attributes: &[
            wgpu::VertexAttribute { format: wgpu::VertexFormat::Sint32x3, offset: 0, shader_location: 1 },
            wgpu::VertexAttribute { format: wgpu::VertexFormat::Uint32, offset: 12, shader_location: 2 },
        ],
    }),
];
pub fn terrain_buffers() -> &'static [Option<wgpu::VertexBufferLayout<'static>>] {
    &TERRAIN_BUFFERS
}

const ENTITY_BUFFERS: [Option<wgpu::VertexBufferLayout<'static>>; 1] = [Some(wgpu::VertexBufferLayout {
    array_stride: std::mem::size_of::<EVertex>() as u64,
    step_mode: wgpu::VertexStepMode::Vertex,
    attributes: &wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x2, 2 => Unorm8x4, 3 => Unorm8x4, 4 => Unorm8x4],
})];

fn module(gpu: &Gpu, label: &str, parts: &[&str]) -> wgpu::ShaderModule {
    gpu.device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some(label), source: wgpu::ShaderSource::Wgsl(parts.concat().into()) })
}

fn uniform_entry(binding: u32, visibility: wgpu::ShaderStages, size: usize) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility,
        ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: NonZeroU64::new(size as u64) },
        count: None,
    }
}
fn texture_entry(binding: u32, dim: wgpu::TextureViewDimension) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Float { filterable: true }, view_dimension: dim, multisampled: false },
        count: None,
    }
}
fn sampler_entry(binding: u32) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry { binding, visibility: wgpu::ShaderStages::FRAGMENT, ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering), count: None }
}

impl Pipelines {
    /// `pack` selects the shader-pack convention: HDR target, conventional depth, flipped Y.
    fn new(gpu: &Gpu, format: wgpu::TextureFormat, globals: &wgpu::BindGroupLayout, array: &wgpu::BindGroupLayout, plain: &wgpu::BindGroupLayout, pack: bool) -> Self {
        let common = include_str!("shaders/common.wgsl");
        let terrain = module(gpu, "terrain", &[common, include_str!("shaders/terrain.wgsl")]);
        let scene = module(gpu, "scene", &[common, include_str!("shaders/scene.wgsl")]);
        let layout = |groups: &[&wgpu::BindGroupLayout]| {
            let groups: Vec<_> = groups.iter().map(|g| Some(*g)).collect();
            gpu.device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: None, bind_group_layouts: &groups, immediate_size: 0 })
        };
        let (with_array, with_plain, only) = (layout(&[globals, array]), layout(&[globals, plain]), layout(&[globals]));
        let near = if pack { wgpu::CompareFunction::LessEqual } else { wgpu::CompareFunction::GreaterEqual };
        struct Spec<'a> {
            label: &'a str,
            module: &'a wgpu::ShaderModule,
            layout: &'a wgpu::PipelineLayout,
            entry: (&'a str, &'a str),
            buffers: &'a [Option<wgpu::VertexBufferLayout<'static>>],
            blend: bool,
            write: bool,
            cull: bool,
            lines: bool,
        }
        let make = |s: Spec<'_>| {
            gpu.device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(s.label),
                layout: Some(s.layout),
                vertex: wgpu::VertexState { module: s.module, entry_point: Some(s.entry.0), buffers: s.buffers, compilation_options: Default::default() },
                primitive: wgpu::PrimitiveState {
                    topology: if s.lines { wgpu::PrimitiveTopology::LineList } else { wgpu::PrimitiveTopology::TriangleList },
                    front_face: if pack { wgpu::FrontFace::Cw } else { wgpu::FrontFace::Ccw },
                    cull_mode: s.cull.then_some(wgpu::Face::Back),
                    ..Default::default()
                },
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: DEPTH,
                    depth_write_enabled: Some(s.write),
                    depth_compare: Some(near),
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multisample: Default::default(),
                fragment: Some(wgpu::FragmentState {
                    module: s.module,
                    entry_point: Some(s.entry.1),
                    targets: &[Some(wgpu::ColorTargetState { format, blend: s.blend.then_some(wgpu::BlendState::ALPHA_BLENDING), write_mask: wgpu::ColorWrites::ALL })],
                    compilation_options: Default::default(),
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        let base = |label, entry| Spec { label, module: &scene, layout: &with_plain, entry, buffers: &ENTITY_BUFFERS, blend: false, write: true, cull: false, lines: false };
        Self {
            terrain: make(Spec { module: &terrain, layout: &with_array, buffers: &TERRAIN_BUFFERS, cull: true, ..base("terrain", ("vs", "fs")) }),
            translucent: make(Spec { module: &terrain, layout: &with_array, buffers: &TERRAIN_BUFFERS, blend: true, ..base("translucent", ("vs", "fs_translucent")) }),
            sky: make(Spec { layout: &only, buffers: &[], write: false, ..base("sky", ("vs_sky", "fs_sky")) }),
            entity: make(base("entity", ("vs_entity", "fs_entity"))),
            blend: make(Spec { blend: true, write: false, ..base("blend", ("vs_entity", "fs_blend")) }),
            lines: make(Spec { blend: true, write: false, lines: true, ..base("lines", ("vs_entity", "fs_blend")) }),
        }
    }
}

/// Vertex ranges of one uploaded [`Scene`].
#[derive(Default)]
struct SceneRanges {
    solid: Vec<(Texture, std::ops::Range<u32>)>,
    blend: std::ops::Range<u32>,
    lines: std::ops::Range<u32>,
}

impl Renderer {
    pub fn new(gpu: Gpu, format: wgpu::TextureFormat) -> Self {
        let d = &gpu.device;
        let layout = |label: &str, entries: &[wgpu::BindGroupLayoutEntry]| d.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: Some(label), entries });
        let globals_layout = layout("globals", &[uniform_entry(0, wgpu::ShaderStages::VERTEX_FRAGMENT, std::mem::size_of::<Globals>())]);
        let array_layout = layout("block array", &[texture_entry(0, wgpu::TextureViewDimension::D2Array), sampler_entry(1)]);
        let plain_layout = layout("texture", &[texture_entry(0, wgpu::TextureViewDimension::D2), sampler_entry(1)]);
        let post_layout = layout(
            "post",
            &[
                texture_entry(0, wgpu::TextureViewDimension::D2),
                texture_entry(1, wgpu::TextureViewDimension::D2),
                sampler_entry(2),
                uniform_entry(3, wgpu::ShaderStages::FRAGMENT, 16),
            ],
        );
        let storage = |binding, read_only| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Storage { read_only }, has_dynamic_offset: false, min_binding_size: None },
            count: None,
        };
        // Without compute support the cull pipeline is never built.
        let (cull_layout, cull) = if gpu.indirect {
            let l = layout("cull", &[uniform_entry(0, wgpu::ShaderStages::COMPUTE, std::mem::size_of::<CullUniform>()), storage(1, true), storage(2, false), storage(3, true)]);
            let pl = d.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: None, bind_group_layouts: &[Some(&l)], immediate_size: 0 });
            let m = module(&gpu, "cull", &[include_str!("shaders/cull.wgsl")]);
            let p = d.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some("cull"),
                layout: Some(&pl),
                module: &m,
                entry_point: Some("cull"),
                compilation_options: Default::default(),
                cache: None,
            });
            (Some(l), Some(p))
        } else {
            (None, None)
        };
        let uniform = |label: &str, size: usize| {
            d.create_buffer(&wgpu::BufferDescriptor { label: Some(label), size: size as u64, usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false })
        };
        let globals = uniform("globals", std::mem::size_of::<Globals>());
        let globals_bind = d.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("globals"),
            layout: &globals_layout,
            entries: &[wgpu::BindGroupEntry { binding: 0, resource: globals.as_entire_binding() }],
        });
        let sampler = |mag, min, mip, address| {
            d.create_sampler(&wgpu::SamplerDescriptor {
                mag_filter: mag,
                min_filter: min,
                mipmap_filter: mip,
                address_mode_u: address,
                address_mode_v: address,
                ..Default::default()
            })
        };
        use wgpu::{AddressMode::*, FilterMode::*, MipmapFilterMode};
        let block_sampler = sampler(Nearest, Nearest, MipmapFilterMode::Linear, Repeat);
        let pixel_sampler = sampler(Nearest, Nearest, MipmapFilterMode::Nearest, ClampToEdge);
        let linear_sampler = sampler(Linear, Linear, MipmapFilterMode::Nearest, ClampToEdge);
        let blocks_view = upload_blocks(&gpu, &[image::RgbaImage::from_pixel(16, 16, image::Rgba([255; 4]))], 16);
        let blocks_bind = Self::bind_texture(&gpu, &array_layout, &blocks_view, &block_sampler);
        let pipelines = Pipelines::new(&gpu, format, &globals_layout, &array_layout, &plain_layout, false);
        let post_module = module(&gpu, "post", &[include_str!("shaders/post.wgsl")]);
        let post_pl = d.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: None, bind_group_layouts: &[Some(&post_layout)], immediate_size: 0 });
        let post = d.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("post"),
            layout: Some(&post_pl),
            vertex: wgpu::VertexState { module: &post_module, entry_point: Some("vs"), buffers: &[], compilation_options: Default::default() },
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState { module: &post_module, entry_point: Some("fs"), targets: &[Some(format.into())], compilation_options: Default::default() }),
            multiview_mask: None,
            cache: None,
        });
        let white = gpu.upload_rgba("white", 1, 1, &[255; 4]);
        let skins = HashMap::from([(Texture::White, Self::bind_texture(&gpu, &plain_layout, &white, &pixel_sampler))]);
        let draw_usage = wgpu::BufferUsages::VERTEX | if gpu.indirect { wgpu::BufferUsages::STORAGE } else { wgpu::BufferUsages::empty() };
        let arg_usage = if gpu.indirect { wgpu::BufferUsages::INDIRECT | wgpu::BufferUsages::STORAGE } else { wgpu::BufferUsages::COPY_SRC };
        let slopes_size = (super::terrain::BINS * super::terrain::RINGS * 4) as u64;
        Self {
            terrain: TerrainGpu::new(&gpu),
            pack: None,
            pack_pipelines: None,
            cull: cull.unwrap_or_else(|| Self::unused_compute(&gpu)),
            cull_layout: cull_layout.unwrap_or_else(|| layout("unused", &[])),
            cull_uniform: [uniform("cull opaque", std::mem::size_of::<CullUniform>()), uniform("cull translucent", std::mem::size_of::<CullUniform>())],
            slopes: Growable::make(&gpu, "horizon", if gpu.indirect { wgpu::BufferUsages::STORAGE } else { wgpu::BufferUsages::COPY_SRC }, slopes_size),
            draws: [Growable::new(&gpu, "opaque draws", draw_usage), Growable::new(&gpu, "translucent draws", draw_usage)],
            args: [Growable::new(&gpu, "opaque args", arg_usage), Growable::new(&gpu, "translucent args", arg_usage)],
            entity_vertices: Growable::new(&gpu, "entities", wgpu::BufferUsages::VERTEX),
            post_uniform: uniform("post", 16),
            globals_layout,
            texture_layout: plain_layout,
            pipelines,
            globals,
            globals_bind,
            blocks_view,
            blocks_bind,
            block_layers: 0,
            block_res: 16,
            block_sampler,
            pixel_sampler,
            linear_sampler,
            skins,
            post,
            post_layout,
            targets: None,
            format,
            gpu,
        }
    }

    fn unused_compute(gpu: &Gpu) -> wgpu::ComputePipeline {
        // Placeholder handle; `indirect == false` guarantees it is never dispatched.
        let m = module(gpu, "noop", &["@compute @workgroup_size(1) fn main() {}"]);
        gpu.device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor { label: None, layout: None, module: &m, entry_point: Some("main"), compilation_options: Default::default(), cache: None })
    }

    fn array_layout(&self) -> wgpu::BindGroupLayout {
        self.gpu.device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("block array"),
            entries: &[texture_entry(0, wgpu::TextureViewDimension::D2Array), sampler_entry(1)],
        })
    }

    fn bind_texture(gpu: &Gpu, layout: &wgpu::BindGroupLayout, view: &wgpu::TextureView, sampler: &wgpu::Sampler) -> wgpu::BindGroup {
        gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(view) },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(sampler) },
            ],
        })
    }

    pub fn blocks(&self) -> (&wgpu::TextureView, &wgpu::Sampler) {
        (&self.blocks_view, &self.block_sampler)
    }

    /// Uploads the block atlas; a full swap takes effect on the next frame.
    pub fn sync_blocks(&mut self, t: &Terrain, force: bool) {
        if force || self.block_layers != t.layers.len() {
            self.blocks_view = upload_blocks(&self.gpu, &t.layers, t.res);
            self.blocks_bind = Self::bind_texture(&self.gpu, &self.array_layout(), &self.blocks_view, &self.block_sampler);
            self.block_layers = t.layers.len();
            self.block_res = t.res;
            if let Some(p) = &mut self.pack {
                p.invalidate_bindings();
            }
        }
    }

    pub fn set_skins(&mut self, skins: &HashMap<Uuid, Skin>) {
        self.skins.retain(|k, _| *k == Texture::White);
        for (id, s) in skins {
            if s.rgba.len() == (s.width * s.height * 4) as usize && s.width > 0 {
                // Legacy layouts are padded to the square atlas the model expects.
                let (h, px) = if s.height * 2 == s.width { (s.width, [s.rgba.as_slice(), &vec![0; s.rgba.len()]].concat()) } else { (s.height, s.rgba.to_vec()) };
                let view = self.gpu.upload_rgba("skin", s.width, h, &px);
                self.skins.insert(Texture::Skin(*id), Self::bind_texture(&self.gpu, &self.texture_layout, &view, &self.pixel_sampler));
            }
            if let Some((w, h, d)) = &s.cape
                && d.len() == (w * h * 4) as usize
                && *w > 0
            {
                let view = self.gpu.upload_rgba("cape", *w, *h, d);
                self.skins.insert(Texture::Cape(*id), Self::bind_texture(&self.gpu, &self.texture_layout, &view, &self.pixel_sampler));
            }
        }
    }

    pub fn set_pack(&mut self, pack: Option<ShaderPack>) {
        if pack.is_some() && self.pack_pipelines.is_none() {
            self.pack_pipelines = Some(Pipelines::new(&self.gpu, super::shaderpack::HDR, &self.globals_layout, &self.array_layout(), &self.texture_layout, true));
        }
        self.pack = pack;
    }

    fn ensure_targets(&mut self, size: (u32, u32)) {
        if self.targets.as_ref().is_some_and(|t| t.size == size) {
            return;
        }
        use wgpu::TextureUsages as U;
        let (w, h) = size;
        let color = self.gpu.texture_2d("scene", w, h, self.format, U::RENDER_ATTACHMENT | U::TEXTURE_BINDING | U::COPY_SRC);
        let depth = self.gpu.texture_2d("depth", w, h, DEPTH, U::RENDER_ATTACHMENT | U::TEXTURE_BINDING);
        let history: [wgpu::Texture; 2] = std::array::from_fn(|_| self.gpu.texture_2d("history", w, h, self.format, U::RENDER_ATTACHMENT | U::TEXTURE_BINDING | U::COPY_SRC));
        self.targets = Some(Targets {
            size,
            color_view: color.create_view(&Default::default()),
            color,
            depth: depth.create_view(&Default::default()),
            history: std::array::from_fn(|i| history[i].create_view(&Default::default())),
            history_tex: history,
            flip: 0,
            fresh: true,
        });
    }

    fn upload_scene(&mut self, scene: &Scene) -> SceneRanges {
        let mut all: Vec<EVertex> = Vec::new();
        let mut r = SceneRanges::default();
        for (t, v) in &scene.solid {
            let start = all.len() as u32;
            all.extend_from_slice(v);
            r.solid.push((*t, start..all.len() as u32));
        }
        let start = all.len() as u32;
        all.extend_from_slice(&scene.blend);
        r.blend = start..all.len() as u32;
        let start = all.len() as u32;
        all.extend_from_slice(&scene.lines);
        r.lines = start..all.len() as u32;
        self.entity_vertices.write(&self.gpu, &all);
        r
    }

    /// Uploads draw lists and records the culling pass.
    fn prepare_draws(&mut self, enc: &mut wgpu::CommandEncoder, planes: [Vec4; 4], cam: &Camera, horizon: bool) {
        let (cam_int, frac) = cam.split_pos();
        if self.gpu.indirect {
            self.gpu.queue.write_buffer(&self.slopes, 0, bytemuck::cast_slice(&self.terrain.slopes));
        }
        let lists = [&self.terrain.opaque, &self.terrain.translucent];
        for (i, list) in lists.into_iter().enumerate() {
            self.draws[i].write(&self.gpu, list);
            if !self.gpu.indirect || list.is_empty() {
                continue;
            }
            self.args[i].reserve(&self.gpu, list.len() as u64 * 20);
            let u = CullUniform { planes, cam_int: cam_int.extend(0).to_array(), cam_frac: frac.extend(0.0), count: list.len() as u32, horizon: u32::from(horizon), pad: [0; 2] };
            self.gpu.queue.write_buffer(&self.cull_uniform[i], 0, bytemuck::bytes_of(&u));
            let bind = self.gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("cull"),
                layout: &self.cull_layout,
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: self.cull_uniform[i].as_entire_binding() },
                    wgpu::BindGroupEntry { binding: 1, resource: self.draws[i].buffer.as_entire_binding() },
                    wgpu::BindGroupEntry { binding: 2, resource: self.args[i].buffer.as_entire_binding() },
                    wgpu::BindGroupEntry { binding: 3, resource: self.slopes.as_entire_binding() },
                ],
            });
            let mut pass = enc.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("cull"), timestamp_writes: None });
            pass.set_pipeline(&self.cull);
            pass.set_bind_group(0, &bind, &[]);
            pass.dispatch_workgroups((list.len() as u32).div_ceil(64), 1, 1);
        }
    }

    /// Issues terrain draws with whatever pipeline is bound. The GPU-culled argument buffers belong
    /// to the main camera, so other views (shadows) pass `cpu` to cull against their own planes.
    pub fn draw_terrain(&self, pass: &mut wgpu::RenderPass<'_>, translucent: bool, cull: Option<(&[Vec4; 4], IVec3, Vec3)>, cpu: bool) {
        let i = usize::from(translucent);
        let list = if translucent { &self.terrain.translucent } else { &self.terrain.opaque };
        if list.is_empty() {
            return;
        }
        pass.set_vertex_buffer(0, self.terrain.vertices().slice(..));
        pass.set_vertex_buffer(1, self.draws[i].buffer.slice(..));
        pass.set_index_buffer(self.terrain.indices.slice(..), wgpu::IndexFormat::Uint32);
        if self.gpu.indirect && !cpu {
            pass.multi_draw_indexed_indirect(&self.args[i].buffer, 0, list.len() as u32);
            return;
        }
        for (n, d) in list.iter().enumerate() {
            if cull.is_none_or(|(p, i, f)| TerrainGpu::visible(d, p, i, f)) {
                pass.draw_indexed(0..d.index_count, d.base_vertex, n as u32..n as u32 + 1);
            }
        }
    }

    fn draw_scene(&self, pass: &mut wgpu::RenderPass<'_>, p: &Pipelines, r: &SceneRanges, solid: bool) {
        pass.set_vertex_buffer(0, self.entity_vertices.buffer.slice(..));
        let white = &self.skins[&Texture::White];
        if solid {
            pass.set_pipeline(&p.entity);
            for (t, range) in &r.solid {
                // Players without a downloaded skin use the plain texture until it arrives.
                pass.set_bind_group(1, self.skins.get(t).unwrap_or(white), &[]);
                pass.draw(range.clone(), 0..1);
            }
            return;
        }
        pass.set_bind_group(1, white, &[]);
        for (pipe, range) in [(&p.blend, &r.blend), (&p.lines, &r.lines)] {
            if !range.is_empty() {
                pass.set_pipeline(pipe);
                pass.draw(range.clone(), 0..1);
            }
        }
    }

    /// Renders one frame into `target`.
    pub fn render(&mut self, enc: &mut wgpu::CommandEncoder, target: &wgpu::TextureView, size: (u32, u32), cam: &Camera, env: &Environment, scene: &Scene) {
        self.ensure_targets(size);
        let ranges = self.upload_scene(scene);
        self.terrain.build_draws(cam.pos);
        let aspect = size.0 as f32 / size.1.max(1) as f32;
        let view_proj = cam.projection(aspect) * cam.view();
        let planes = side_planes(view_proj);
        let (cam_int, frac) = cam.split_pos();
        let above = !env.underwater && env.dimension == 0;
        self.prepare_draws(enc, planes, cam, above);
        let cull = Some((&planes, cam_int, frac));

        if let Some(mut pack) = self.pack.take() {
            // Built-in passes share the pack's flipped, conventional-depth projection.
            let far = env.view_distance.max(256.0) * 1.5;
            let flip = Mat4::from_cols(Vec4::X, -Vec4::Y, Vec4::new(0.0, 0.0, 0.5, 0.0), Vec4::new(0.0, 0.0, 0.5, 1.0));
            let vp = flip * cam.projection_gl(aspect, 0.05, far) * cam.view();
            self.gpu.queue.write_buffer(&self.globals, 0, bytemuck::bytes_of(&env.globals(cam, vp, 1.0, size, self.block_res)));
            pack.begin(&self.gpu, size, cam, env, far, self.blocks());
            pack.shadow(self, enc);
            let p = self.pack_pipelines.as_ref().expect("created with the pack");
            {
                let mut pass = pack.base_pass(enc, true);
                pass.set_bind_group(0, &self.globals_bind, &[]);
                pass.set_pipeline(&p.sky);
                pass.draw(0..3, 0..1);
                if !pack.has_terrain() {
                    pass.set_pipeline(&p.terrain);
                    pass.set_bind_group(1, &self.blocks_bind, &[]);
                    self.draw_terrain(&mut pass, false, cull, false);
                }
                self.draw_scene(&mut pass, p, &ranges, true);
            }
            pack.gbuffers(self, enc, false, cull);
            pack.deferred(enc);
            pack.gbuffers(self, enc, true, cull);
            {
                let mut pass = pack.base_pass(enc, false);
                pass.set_bind_group(0, &self.globals_bind, &[]);
                if !pack.has_water() {
                    pass.set_pipeline(&p.translucent);
                    pass.set_bind_group(1, &self.blocks_bind, &[]);
                    self.draw_terrain(&mut pass, true, cull, false);
                }
                self.draw_scene(&mut pass, p, &ranges, false);
            }
            pack.composite(enc);
            let t = self.targets.as_ref().expect("created above");
            pack.finish(&self.gpu, enc, &t.color_view, self.format);
            self.pack = Some(pack);
        } else {
            self.gpu.queue.write_buffer(&self.globals, 0, bytemuck::bytes_of(&env.globals(cam, view_proj, 0.0, size, self.block_res)));
            let t = self.targets.as_ref().expect("created above");
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("world"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &t.color_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &t.depth,
                    depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(0.0), store: wgpu::StoreOp::Store }),
                    stencil_ops: None,
                }),
                ..Default::default()
            });
            pass.set_bind_group(0, &self.globals_bind, &[]);
            pass.set_bind_group(1, &self.blocks_bind, &[]);
            pass.set_pipeline(&self.pipelines.terrain);
            self.draw_terrain(&mut pass, false, cull, false);
            self.draw_scene(&mut pass, &self.pipelines, &ranges, true);
            pass.set_pipeline(&self.pipelines.sky);
            pass.draw(0..3, 0..1);
            pass.set_bind_group(1, &self.blocks_bind, &[]);
            pass.set_pipeline(&self.pipelines.translucent);
            self.draw_terrain(&mut pass, true, cull, false);
            self.draw_scene(&mut pass, &self.pipelines, &ranges, false);
        }
        self.post(enc, target, env);
    }

    /// Motion blur and menu blur, then the copy to the final target.
    fn post(&mut self, enc: &mut wgpu::CommandEncoder, target: &wgpu::TextureView, env: &Environment) {
        let t = self.targets.as_mut().expect("render() creates targets");
        let weight = if t.fresh { 0.0 } else { env.motion_blur };
        t.fresh = env.motion_blur <= 0.0;
        self.gpu.queue.write_buffer(&self.post_uniform, 0, bytemuck::cast_slice(&[weight, env.blur, 1.0 / t.size.0 as f32, 1.0 / t.size.1 as f32]));
        let run = |enc: &mut wgpu::CommandEncoder, out: &wgpu::TextureView, history: &wgpu::TextureView| {
            let bind = self.gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("post"),
                layout: &self.post_layout,
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&t.color_view) },
                    wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(history) },
                    wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::Sampler(&self.linear_sampler) },
                    wgpu::BindGroupEntry { binding: 3, resource: self.post_uniform.as_entire_binding() },
                ],
            });
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("post"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: out,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store },
                })],
                ..Default::default()
            });
            pass.set_pipeline(&self.post);
            pass.set_bind_group(0, &bind, &[]);
            pass.draw(0..3, 0..1);
        };
        run(enc, target, &t.history[t.flip]);
        if env.motion_blur > 0.0 {
            // The blended image becomes the next frame's history.
            run(enc, &t.history[1 - t.flip], &t.history[t.flip]);
            t.flip = 1 - t.flip;
        }
        let _ = (&t.color, &t.history_tex); // textures stay alive with their views
    }

    /// Renders off screen and returns RGBA pixels.
    pub fn capture(&mut self, size: (u32, u32), cam: &Camera, env: &Environment, scene: &Scene) -> anyhow::Result<Vec<u8>> {
        let t = self.gpu.texture_2d("capture", size.0, size.1, self.format, wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC);
        let mut enc = self.gpu.device.create_command_encoder(&Default::default());
        self.render(&mut enc, &t.create_view(&Default::default()), size, cam, env, scene);
        self.gpu.queue.submit([enc.finish()]);
        let mut px = self.gpu.read_rgba(&t)?;
        px.chunks_exact_mut(4).for_each(|p| p[3] = 255);
        Ok(px)
    }

    /// Blocks until every mesh and LOD tile for this view is on the GPU.
    pub fn settle(&mut self, world: &mut ClientWorld, textures: &Terrain, eye: glam::DVec3, radius: u32, lod: u32, quality: f64) {
        let start = std::time::Instant::now();
        loop {
            self.terrain.update(&self.gpu, world, textures, eye, radius, lod, quality);
            if self.terrain.idle(world) {
                return;
            }
            if start.elapsed().as_secs() >= 30 {
                log::warn!("terrain did not settle: {}", self.terrain.pending_report(world));
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    }
}
