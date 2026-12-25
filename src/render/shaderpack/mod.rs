//! OptiFine / Iris shader packs.
//!
//! Supported: `shadow`, `gbuffers_terrain`, `gbuffers_water` (with the usual fallbacks),
//! `deferred*`, `composite*` and `final`; `colortex0-7`, `depthtex0-1`, `shadowtex0-1`; options,
//! screens and language files. A program that cannot be translated is skipped with a message
//! instead of disabling the whole pack. Geometry, compute and custom-image stages are not
//! supported.
mod options;
mod preprocess;
mod translate;

pub use options::{Item, ShaderOption};

use super::camera::{Camera, side_planes};
use super::gpu::Gpu;
use super::renderer::{DEPTH, Environment, Renderer, celestial, terrain_buffers};
use crate::util::sha256_hex;
use anyhow::{Context, Result, bail};
use glam::{IVec3, Mat4, Vec3, Vec4};
use naga::ShaderStage;
use options::Files;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use translate::{Kind, MATRICES, VECTORS};

pub const HDR: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
const MAX_TARGETS: usize = 8;

/// Compiled, device-independent form of one program.
struct Source {
    name: String,
    vertex: Vec<u32>,
    fragment: Vec<u32>,
    targets: Vec<u8>,
    kind: Kind,
}

struct Program {
    name: String,
    pipeline: wgpu::RenderPipeline,
    targets: Vec<u8>,
}

pub struct PackMeta {
    pub name: String,
    pub options: Vec<ShaderOption>,
    pub screens: BTreeMap<String, Vec<Item>>,
    pub lang: BTreeMap<String, String>,
    /// Programs that were skipped and why.
    pub problems: Vec<String>,
}

impl PackMeta {
    pub fn option_label(&self, name: &str) -> String {
        self.lang.get(&format!("option.{name}")).cloned().unwrap_or_else(|| name.replace('_', " "))
    }
    pub fn screen_label(&self, name: &str) -> String {
        self.lang.get(&format!("screen.{name}")).cloned().unwrap_or_else(|| name.replace('_', " "))
    }
    pub fn value_label(&self, option: &str, value: &str) -> String {
        self.lang.get(&format!("value.{option}.{value}")).cloned().unwrap_or_else(|| value.into())
    }
}

struct Frame {
    size: (u32, u32),
    main: [Option<wgpu::TextureView>; MAX_TARGETS],
    alt: [Option<wgpu::TextureView>; MAX_TARGETS],
    depth: [wgpu::Texture; 2],
    depth_view: [wgpu::TextureView; 2],
}

/// Which uniform block a pass reads.
#[derive(Clone, Copy)]
enum Space {
    World = 0,
    Shadow = 1,
    Screen = 2,
}

pub struct ShaderPack {
    pub meta: PackMeta,
    terrain: Option<Program>,
    water: Option<Program>,
    shadow_program: Option<Program>,
    deferred: Vec<Program>,
    composite: Vec<Program>,
    last: Source,
    last_pipeline: Option<(wgpu::TextureFormat, wgpu::RenderPipeline)>,
    layout: wgpu::BindGroupLayout,
    pipeline_layout: wgpu::PipelineLayout,
    uniforms: [wgpu::Buffer; 3],
    linear: wgpu::Sampler,
    point: wgpu::Sampler,
    white: wgpu::TextureView,
    noise: wgpu::TextureView,
    shadow_map: wgpu::TextureView,
    shadow_distance: f32,
    shadow_planes: [Vec4; 4],
    frame: Option<Frame>,
    blocks: Option<(wgpu::TextureView, wgpu::Sampler)>,
    used: u8,
    previous: Option<(Mat4, Mat4, glam::DVec3)>,
    frame_index: u32,
    device: wgpu::Device,
}

/// Packs installed in the given folders: `(id, path)`.
pub fn list(dirs: &[PathBuf]) -> Vec<(String, PathBuf)> {
    let mut out: Vec<(String, PathBuf)> = dirs
        .iter()
        .flat_map(|d| std::fs::read_dir(d).into_iter().flatten().flatten())
        .map(|e| e.path())
        .filter(|p| p.is_dir() && (p.join("shaders").is_dir()) || p.extension().is_some_and(|e| e.eq_ignore_ascii_case("zip")))
        .map(|p| (p.file_name().unwrap_or_default().to_string_lossy().into_owned(), p))
        .collect();
    out.sort();
    out
}

/// `/* DRAWBUFFERS:03 */` or `/* RENDERTARGETS: 0,3 */`; the last active one wins.
fn draw_buffers(directives: &[String]) -> Vec<u8> {
    let mut out = vec![0];
    for d in directives {
        if let Some((_, r)) = d.split_once("RENDERTARGETS:") {
            out = r.split(',').map_while(|p| p.trim().split(|c: char| !c.is_ascii_digit()).next()?.parse().ok()).collect();
        } else if let Some((_, r)) = d.split_once("DRAWBUFFERS:") {
            out = r.trim_start().chars().map_while(|c| c.to_digit(10)).map(|c| c as u8).collect();
        }
    }
    out.retain(|b| usize::from(*b) < MAX_TARGETS);
    if out.is_empty() { vec![0] } else { out }
}

const DEFAULT_VERTEX: &str = "varying vec2 texcoord;\nvoid main() { gl_Position = ftransform(); texcoord = gl_MultiTexCoord0.xy; }\n";
const DEFAULT_FINAL: &str = "uniform sampler2D colortex0;\nvarying vec2 texcoord;\nvoid main() { gl_FragColor = vec4(texture2D(colortex0, texcoord).rgb, 1.0); }\n";

struct Compiler<'a> {
    files: &'a Files,
    chosen: &'a BTreeMap<String, String>,
    cache: Option<PathBuf>,
    consts: HashMap<String, f64>,
}

impl Compiler<'_> {
    fn stage(&mut self, path: &str, stage: ShaderStage) -> Result<(translate::Stage, Vec<String>)> {
        let read = |p: &str| match p {
            "<vertex>" => Some(DEFAULT_VERTEX.to_string()),
            "<final>" => Some(DEFAULT_FINAL.to_string()),
            p => self.files.0.get(p).map(|t| options::apply(t, self.chosen)),
        };
        let mut pp = preprocess::Preprocessor::new(&read);
        for (k, v) in [
            ("MC_VERSION", "12104"),
            ("MC_GL_VERSION", "450"),
            ("MC_GLSL_VERSION", "450"),
            (if cfg!(windows) { "MC_OS_WINDOWS" } else { "MC_OS_LINUX" }, ""),
            ("MC_RENDER_QUALITY", "1.0"),
            ("MC_SHADOW_QUALITY", "1.0"),
            ("MC_HAND_DEPTH", "0.125"),
        ] {
            pp.define(k, v);
        }
        let toks = pp.run(path)?;
        let directives = std::mem::take(&mut pp.directives);
        Ok((translate::parse(toks, stage)?, directives))
    }

    fn spirv(&self, src: &str, stage: ShaderStage) -> Result<Vec<u32>> {
        let file = self.cache.as_ref().map(|c| c.join(format!("{}.spv", sha256_hex(format!("v2{stage:?}{src}").as_bytes()))));
        if let Some(b) = file.as_ref().and_then(|f| std::fs::read(f).ok()).filter(|b| b.len() % 4 == 0 && b.starts_with(&0x0723_0203u32.to_le_bytes())) {
            return Ok(b.as_chunks::<4>().0.iter().map(|c| u32::from_le_bytes(*c)).collect());
        }
        let words = translate::to_spirv(src, stage)?;
        if let Some(f) = file {
            let bytes: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
            if let Err(e) = crate::storage::paths::write_atomic(&f, &bytes) {
                log::warn!("shader cache: {e}");
            }
        }
        Ok(words)
    }

    fn program(&mut self, name: &str, vsh: &str, fsh: &str, kind: Kind, limit: usize) -> Result<Source> {
        let (vs, _) = self.stage(vsh, ShaderStage::Vertex).context("vertex")?;
        let (fs, directives) = self.stage(fsh, ShaderStage::Fragment).context("fragment")?;
        self.consts.extend(vs.consts.iter().chain(&fs.consts).map(|(k, v)| (k.clone(), *v)));
        let mut targets = if name == "final" { vec![0] } else { draw_buffers(&directives) };
        targets.truncate(limit);
        let flip = name != "final";
        let (v, f) = translate::link(&vs, &fs, kind, if name == "shadow" { 0 } else { targets.len() }, flip)?;
        Ok(Source { name: name.into(), vertex: self.spirv(&v, ShaderStage::Vertex).context("vertex")?, fragment: self.spirv(&f, ShaderStage::Fragment).context("fragment")?, targets, kind })
    }
}

impl ShaderPack {
    pub fn load(gpu: &Gpu, path: &Path, chosen: &BTreeMap<String, String>, cache: Option<PathBuf>) -> Result<Self> {
        let files = Files::open(path)?;
        let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        Self::from_files(gpu, files, name, chosen, cache)
    }

    fn from_files(gpu: &Gpu, files: Files, name: String, chosen: &BTreeMap<String, String>, cache: Option<PathBuf>) -> Result<Self> {
        let props = files.0.get("shaders.properties").map(|t| options::properties(t)).unwrap_or_default();
        let opts = options::collect(&files);
        let screens = options::screens(&props, &opts);
        let lang = files.0.iter().find(|(k, _)| k.eq_ignore_ascii_case("lang/en_us.lang")).map(|(_, t)| options::properties(t)).unwrap_or_default();
        let mut problems = Vec::new();
        let limit = gpu.device.limits();
        let attachments = (limit.max_color_attachments.min(limit.max_color_attachment_bytes_per_sample / 8) as usize).clamp(1, MAX_TARGETS);
        let mut c = Compiler { files: &files, chosen, cache, consts: HashMap::new() };
        // Overworld-specific programs take precedence over shared ones.
        let find = |n: &str, ext: &str| ["world0/", ""].iter().map(|d| format!("{d}{n}.{ext}")).find(|p| files.0.contains_key(p));
        let mut build = |label: &str, candidates: &[&str], kind: Kind| -> Option<Source> {
            for n in candidates {
                let Some(fsh) = find(n, "fsh") else { continue };
                let vsh = find(n, "vsh").or_else(|| (kind == Kind::Fullscreen).then(|| "<vertex>".to_string()))?;
                match c.program(label, &vsh, &fsh, kind, attachments) {
                    Ok(p) => return Some(p),
                    Err(e) => problems.push(format!("{n}: {e:#}")),
                }
            }
            None
        };
        const TERRAIN: [&str; 4] = ["gbuffers_terrain", "gbuffers_textured_lit", "gbuffers_textured", "gbuffers_basic"];
        let terrain = build("terrain", &TERRAIN, Kind::Geometry);
        let water = build("water", &[&["gbuffers_water"], &TERRAIN[..]].concat(), Kind::Geometry);
        let shadow = build("shadow", &["shadow"], Kind::Geometry);
        let mut series = |base: &str| -> Vec<Source> {
            (0..16)
                .map(|i| if i == 0 { base.to_string() } else { format!("{base}{i}") })
                .filter(|n| props.get(&format!("program.{n}.enabled")).is_none_or(|v| v != "false"))
                .filter_map(|n| build(&n, &[&n], Kind::Fullscreen))
                .collect()
        };
        let deferred = series("deferred");
        let composite = series("composite");
        let last = match build("final", &["final"], Kind::Fullscreen) {
            Some(p) => p,
            None => c.program("final", "<vertex>", "<final>", Kind::Fullscreen, 1).context("built-in final pass")?,
        };
        if terrain.is_none() && composite.is_empty() && !files.0.contains_key("final.fsh") {
            bail!("no usable program: {}", problems.first().map_or("the pack is empty", String::as_str));
        }
        let consts = c.consts;
        for p in &problems {
            log::warn!("shader pack {name}: {p}");
        }

        let d = &gpu.device;
        let visible = wgpu::ShaderStages::VERTEX_FRAGMENT;
        let texture = |binding, filterable, view_dimension| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Float { filterable }, view_dimension, multisampled: false },
            count: None,
        };
        let sampler = |binding, kind| wgpu::BindGroupLayoutEntry { binding, visibility: wgpu::ShaderStages::FRAGMENT, ty: wgpu::BindingType::Sampler(kind), count: None };
        use wgpu::{SamplerBindingType as S, TextureViewDimension as V};
        let mut entries = vec![
            wgpu::BindGroupLayoutEntry { binding: 0, visibility: visible, ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None }, count: None },
            sampler(1, S::Filtering),
            sampler(2, S::NonFiltering),
        ];
        entries.extend((3..11).map(|b| texture(b, true, V::D2)));
        entries.extend((translate::BIND_DEPTH0..=translate::BIND_SHADOW1).map(|b| texture(b, false, V::D2)));
        entries.extend([translate::BIND_SHADOWCOLOR, translate::BIND_NOISE].map(|b| texture(b, true, V::D2)));
        entries.push(texture(translate::BIND_BLOCKS, true, V::D2Array));
        entries.push(sampler(translate::BIND_BLOCK_SAMPLER, S::Filtering));
        let layout = d.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: Some("shader pack"), entries: &entries });
        let pipeline_layout = d.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some("shader pack"), bind_group_layouts: &[Some(&layout)], immediate_size: 0 });

        let mut problems = problems;
        let mut make = |s: Option<Source>| -> Option<Program> {
            let s = s?;
            match pipeline(d, &pipeline_layout, &s, HDR) {
                Ok(pipeline) => Some(Program { name: s.name, pipeline, targets: s.targets }),
                Err(e) => {
                    problems.push(format!("{}: {e:#}", s.name));
                    None
                }
            }
        };
        let (terrain, water, shadow_program) = (make(terrain), make(water), make(shadow));
        let deferred: Vec<Program> = deferred.into_iter().filter_map(|s| make(Some(s))).collect();
        let composite: Vec<Program> = composite.into_iter().filter_map(|s| make(Some(s))).collect();

        let mut used = 1u8;
        for p in terrain.iter().chain(&water).chain(&deferred).chain(&composite) {
            p.targets.iter().for_each(|t| used |= 1 << t);
        }
        let res = consts.get("shadowMapResolution").map_or(1024.0, |v| v.clamp(256.0, 8192.0)) as u32;
        let res = res.min(limit.max_texture_dimension_2d);
        let shadow_distance = consts.get("shadowDistance").or(consts.get("shadowMapHalfPlane")).map_or(128.0, |v| v.clamp(16.0, 512.0)) as f32;
        let uniform_size = (MATRICES.len() * 64 + VECTORS.len() * 16) as u64;
        let filter = |f, m| d.create_sampler(&wgpu::SamplerDescriptor { mag_filter: f, min_filter: f, mipmap_filter: m, ..Default::default() });
        let mut seed = 0x2545_F491_4F6C_DD1Du64;
        let noise: Vec<u8> = (0..256 * 256 * 4)
            .map(|_| {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                (seed >> 32) as u8
            })
            .collect();
        Ok(Self {
            meta: PackMeta { name, options: opts, screens, lang, problems },
            terrain,
            water,
            shadow_program,
            deferred,
            composite,
            last,
            last_pipeline: None,
            uniforms: std::array::from_fn(|_| {
                d.create_buffer(&wgpu::BufferDescriptor { label: Some("shader pack uniforms"), size: uniform_size, usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false })
            }),
            linear: filter(wgpu::FilterMode::Linear, wgpu::MipmapFilterMode::Nearest),
            point: filter(wgpu::FilterMode::Nearest, wgpu::MipmapFilterMode::Nearest),
            white: gpu.upload_rgba("white", 1, 1, &[255; 4]),
            noise: gpu.upload_rgba("noise", 256, 256, &noise),
            shadow_map: gpu
                .texture_2d("shadow map", res, res, DEPTH, wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING)
                .create_view(&Default::default()),
            shadow_distance,
            shadow_planes: [Vec4::ZERO; 4],
            frame: None,
            blocks: None,
            used,
            previous: None,
            frame_index: 0,
            layout,
            pipeline_layout,
            device: d.clone(),
        })
    }

    pub fn has_terrain(&self) -> bool {
        self.terrain.is_some()
    }
    pub fn has_water(&self) -> bool {
        self.water.is_some()
    }
    pub fn invalidate_bindings(&mut self) {
        self.blocks = None;
    }
    /// Names of the programs that will run, in order.
    pub fn programs(&self) -> Vec<&str> {
        self.shadow_program.iter().chain(&self.terrain).chain(&self.deferred).chain(&self.water).chain(&self.composite).map(|p| p.name.as_str()).chain([self.last.name.as_str()]).collect()
    }

    /// Allocates targets for this size and writes all uniforms.
    pub(super) fn begin(&mut self, gpu: &Gpu, size: (u32, u32), cam: &Camera, env: &Environment, far: f32, blocks: (&wgpu::TextureView, &wgpu::Sampler)) {
        self.blocks = Some((blocks.0.clone(), blocks.1.clone()));
        if self.frame.as_ref().is_none_or(|f| f.size != size) {
            use wgpu::TextureUsages as U;
            let color = |i: usize| (self.used >> i & 1 == 1).then(|| gpu.texture_2d("colortex", size.0, size.1, HDR, U::RENDER_ATTACHMENT | U::TEXTURE_BINDING).create_view(&Default::default()));
            let depth: [wgpu::Texture; 2] = std::array::from_fn(|_| gpu.texture_2d("depthtex", size.0, size.1, DEPTH, U::RENDER_ATTACHMENT | U::TEXTURE_BINDING | U::COPY_SRC | U::COPY_DST));
            self.frame = Some(Frame {
                size,
                main: std::array::from_fn(color),
                alt: std::array::from_fn(color),
                depth_view: std::array::from_fn(|i| depth[i].create_view(&Default::default())),
                depth,
            });
        }
        let aspect = size.0 as f32 / size.1.max(1) as f32;
        let (view, proj) = (cam.view(), cam.projection_gl(aspect, 0.05, far));
        let light = celestial(env.time);
        let day = light.sun.y > 0.0;
        let caster = if day { light.sun } else { -light.sun };
        let h = self.shadow_distance;
        // Light space centred on the camera, snapped to whole blocks so shadows do not crawl.
        let frac = (cam.pos - cam.pos.floor()).as_vec3();
        let right = caster.cross(Vec3::Z).normalize_or(Vec3::X);
        let up = right.cross(-caster);
        let shadow_view = Mat4::from_translation(Vec3::NEG_Z * h * 1.5)
            * Mat4::from_cols(Vec4::new(right.x, up.x, caster.x, 0.0), Vec4::new(right.y, up.y, caster.y, 0.0), Vec4::new(right.z, up.z, caster.z, 0.0), Vec4::W)
            * Mat4::from_translation(frac);
        let (n, f) = (0.05, h * 3.0);
        let shadow_proj = Mat4::from_cols(Vec4::X / h, Vec4::Y / h, Vec4::new(0.0, 0.0, -2.0 / (f - n), 0.0), Vec4::new(0.0, 0.0, -(f + n) / (f - n), 1.0));
        self.shadow_planes = side_planes(shadow_proj * shadow_view);
        let (pv, pp, pc) = self.previous.unwrap_or((view, proj, cam.pos));
        let in_view = |v: Vec3| view.transform_vector3(v) * 100.0;
        let (sky, horizon) = {
            let t = if day { 1.0 } else { 0.08 };
            (Vec3::new(0.36, 0.58, 0.98) * t, Vec3::new(0.70, 0.83, 1.0) * t)
        };
        let angle = (env.time / 24000.0).rem_euclid(1.0);
        for space in [Space::World, Space::Shadow, Space::Screen] {
            let (mv, pr) = match space {
                Space::World => (view, proj),
                Space::Shadow => (shadow_view, shadow_proj),
                // Fullscreen quads span 0..1.
                Space::Screen => (Mat4::IDENTITY, Mat4::from_translation(Vec3::new(-1.0, -1.0, 0.0)) * Mat4::from_scale(Vec3::new(2.0, 2.0, 1.0))),
            };
            let mats = [view, view.inverse(), proj, proj.inverse(), pv, pp, shadow_view, shadow_view.inverse(), shadow_proj, shadow_proj.inverse(), mv, pr];
            let mut data: Vec<f32> = mats.iter().flat_map(|m| m.to_cols_array()).collect();
            for (name, _) in VECTORS {
                let v = match *name {
                    "cameraPosition" => cam.pos.as_vec3().extend(0.0),
                    "previousCameraPosition" => pc.as_vec3().extend(0.0),
                    // `w` feeds the built-in light map.
                    "sunPosition" => in_view(light.sun).extend(light.day),
                    "moonPosition" => in_view(-light.sun).extend(0.0),
                    "shadowLightPosition" => in_view(caster).extend(0.0),
                    "upPosition" => in_view(Vec3::Y).extend(0.0),
                    "skyColor" => sky.extend(0.0),
                    "fogColor" => horizon.extend(0.0),
                    "eyeBrightness" | "eyeBrightnessSmooth" => Vec4::new(0.0, 240.0, 0.0, 0.0),
                    "atlasSize" => Vec4::new(1024.0, 1024.0, 0.0, 0.0),
                    n => Vec4::X
                        * match n {
                            "near" => 0.05,
                            "far" => far,
                            "viewWidth" => size.0 as f32,
                            "viewHeight" => size.1 as f32,
                            "aspectRatio" => aspect,
                            "frameTimeCounter" => env.clock % 3600.0,
                            "frameTime" => 1.0 / 60.0,
                            "sunAngle" => angle,
                            "shadowAngle" => angle % 0.5,
                            "rainStrength" | "wetness" => env.rain,
                            "screenBrightness" => 0.5 + env.fullbright * 0.5,
                            "nightVision" => env.fullbright,
                            "eyeAltitude" => cam.pos.y as f32,
                            "centerDepthSmooth" => 0.95,
                            "fogStart" => env.view_distance * 0.72,
                            "fogEnd" => env.view_distance,
                            "worldTime" => env.time.rem_euclid(24000.0),
                            "frameCounter" => (self.frame_index % 720_720) as f32,
                            "isEyeInWater" => f32::from(u8::from(env.underwater)),
                            "heldBlockLightValue" => env.held_light,
                            "fogMode" => 9729.0,
                            _ => 0.0,
                        },
                };
                data.extend(v.to_array());
            }
            gpu.queue.write_buffer(&self.uniforms[space as usize], 0, bytemuck::cast_slice(&data));
        }
        self.previous = Some((view, proj, cam.pos));
        self.frame_index = self.frame_index.wrapping_add(1);
    }

    fn frame(&self) -> &Frame {
        self.frame.as_ref().expect("begin() runs first")
    }

    /// Binds every texture. `written` targets show their other copy, and a depth buffer that is
    /// being rendered to is replaced by its snapshot.
    fn bind(&self, space: Space, written: &[u8], depth_attached: bool, shadow_attached: bool) -> wgpu::BindGroup {
        let f = self.frame();
        let (blocks, block_sampler) = self.blocks.as_ref().expect("begin() runs first");
        let view = |binding, v| wgpu::BindGroupEntry { binding, resource: wgpu::BindingResource::TextureView(v) };
        let sampler = |binding, s| wgpu::BindGroupEntry { binding, resource: wgpu::BindingResource::Sampler(s) };
        let mut e = vec![wgpu::BindGroupEntry { binding: 0, resource: self.uniforms[space as usize].as_entire_binding() }, sampler(1, &self.linear), sampler(2, &self.point)];
        for i in 0..MAX_TARGETS {
            let set = if written.contains(&(i as u8)) { &f.alt } else { &f.main };
            e.push(view(3 + i as u32, set[i].as_ref().unwrap_or(&self.white)));
        }
        e.push(view(translate::BIND_DEPTH0, &f.depth_view[usize::from(depth_attached)]));
        e.push(view(translate::BIND_DEPTH1, &f.depth_view[1]));
        let shadow = if shadow_attached { &f.depth_view[1] } else { &self.shadow_map };
        e.push(view(translate::BIND_SHADOW0, shadow));
        e.push(view(translate::BIND_SHADOW1, shadow));
        e.push(view(translate::BIND_SHADOWCOLOR, &self.white));
        e.push(view(translate::BIND_NOISE, &self.noise));
        e.push(view(translate::BIND_BLOCKS, blocks));
        e.push(sampler(translate::BIND_BLOCK_SAMPLER, block_sampler));
        self.device.create_bind_group(&wgpu::BindGroupDescriptor { label: Some("shader pack"), layout: &self.layout, entries: &e })
    }

    pub(super) fn shadow(&self, r: &Renderer, enc: &mut wgpu::CommandEncoder) {
        let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("shadow"),
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &self.shadow_map,
                depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(1.0), store: wgpu::StoreOp::Store }),
                stencil_ops: None,
            }),
            ..Default::default()
        });
        let Some(p) = &self.shadow_program else { return };
        pass.set_pipeline(&p.pipeline);
        pass.set_bind_group(0, &self.bind(Space::Shadow, &[], false, true), &[]);
        let (i, f) = match self.previous {
            Some((_, _, pos)) => (pos.floor().as_ivec3(), (pos - pos.floor()).as_vec3()),
            None => return,
        };
        r.draw_terrain(&mut pass, false, Some((&self.shadow_planes, i, f)), true);
    }

    /// Pass onto `colortex0` for built-in geometry. `clear` also resets the other buffers.
    pub(super) fn base_pass<'e>(&self, enc: &'e mut wgpu::CommandEncoder, clear: bool) -> wgpu::RenderPass<'e> {
        let f = self.frame();
        if clear {
            for v in f.main.iter().skip(1).flatten() {
                drop(enc.begin_render_pass(&wgpu::RenderPassDescriptor { label: Some("clear"), color_attachments: &[Some(attachment(v, true))], ..Default::default() }));
            }
        }
        enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("built-in geometry"),
            color_attachments: &[Some(attachment(f.main[0].as_ref().expect("colortex0 always exists"), clear))],
            depth_stencil_attachment: Some(depth_attachment(&f.depth_view[0], clear)),
            ..Default::default()
        })
    }

    pub(super) fn gbuffers(&self, r: &Renderer, enc: &mut wgpu::CommandEncoder, translucent: bool, cull: Option<(&[Vec4; 4], IVec3, Vec3)>) {
        let f = self.frame();
        if translucent {
            // depthtex1 is the depth without translucent geometry.
            enc.copy_texture_to_texture(f.depth[0].as_image_copy(), f.depth[1].as_image_copy(), f.depth[0].size());
        }
        let Some(p) = (if translucent { &self.water } else { &self.terrain }) else { return };
        let views: Vec<_> = p.targets.iter().map(|t| Some(attachment(f.main[usize::from(*t)].as_ref().expect("allocated in begin()"), false))).collect();
        let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some(&p.name),
            color_attachments: &views,
            depth_stencil_attachment: Some(depth_attachment(&f.depth_view[0], false)),
            ..Default::default()
        });
        pass.set_pipeline(&p.pipeline);
        pass.set_bind_group(0, &self.bind(Space::World, &p.targets, true, false), &[]);
        r.draw_terrain(&mut pass, translucent, cull, false);
    }

    pub(super) fn deferred(&mut self, enc: &mut wgpu::CommandEncoder) {
        for i in 0..self.deferred.len() {
            self.fullscreen(enc, true, i);
        }
    }
    pub(super) fn composite(&mut self, enc: &mut wgpu::CommandEncoder) {
        for i in 0..self.composite.len() {
            self.fullscreen(enc, false, i);
        }
    }

    /// Reads the main buffers, writes the alternates, then swaps the written ones.
    fn fullscreen(&mut self, enc: &mut wgpu::CommandEncoder, deferred: bool, i: usize) {
        let p = if deferred { &self.deferred[i] } else { &self.composite[i] };
        let targets = p.targets.clone();
        {
            let f = self.frame();
            let views: Vec<_> = targets.iter().map(|t| Some(attachment(f.alt[usize::from(*t)].as_ref().expect("allocated in begin()"), true))).collect();
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor { label: Some(&p.name), color_attachments: &views, ..Default::default() });
            pass.set_pipeline(&p.pipeline);
            pass.set_bind_group(0, &self.bind(Space::Screen, &[], false, false), &[]);
            pass.draw(0..3, 0..1);
        }
        let f = self.frame.as_mut().expect("begin() runs first");
        for t in targets {
            std::mem::swap(&mut f.main[usize::from(t)], &mut f.alt[usize::from(t)]);
        }
    }

    pub(super) fn finish(&mut self, gpu: &Gpu, enc: &mut wgpu::CommandEncoder, target: &wgpu::TextureView, format: wgpu::TextureFormat) {
        if self.last_pipeline.as_ref().is_none_or(|p| p.0 != format) {
            match pipeline(&gpu.device, &self.pipeline_layout, &self.last, format) {
                Ok(p) => self.last_pipeline = Some((format, p)),
                Err(e) => {
                    log::error!("final: {e:#}");
                    return;
                }
            }
        }
        let Some((_, p)) = &self.last_pipeline else { return };
        let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor { label: Some("final"), color_attachments: &[Some(attachment(target, true))], ..Default::default() });
        pass.set_pipeline(p);
        pass.set_bind_group(0, &self.bind(Space::Screen, &[], false, false), &[]);
        pass.draw(0..3, 0..1);
    }
}

fn attachment(view: &wgpu::TextureView, clear: bool) -> wgpu::RenderPassColorAttachment<'_> {
    let load = if clear { wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT) } else { wgpu::LoadOp::Load };
    wgpu::RenderPassColorAttachment { view, depth_slice: None, resolve_target: None, ops: wgpu::Operations { load, store: wgpu::StoreOp::Store } }
}
fn depth_attachment(view: &wgpu::TextureView, clear: bool) -> wgpu::RenderPassDepthStencilAttachment<'_> {
    let load = if clear { wgpu::LoadOp::Clear(1.0) } else { wgpu::LoadOp::Load };
    wgpu::RenderPassDepthStencilAttachment { view, depth_ops: Some(wgpu::Operations { load, store: wgpu::StoreOp::Store }), stencil_ops: None }
}

fn pipeline(d: &wgpu::Device, layout: &wgpu::PipelineLayout, s: &Source, format: wgpu::TextureFormat) -> Result<wgpu::RenderPipeline> {
    let scope = d.push_error_scope(wgpu::ErrorFilter::Validation);
    let module = |label: &str, words: &[u32]| d.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some(label), source: wgpu::ShaderSource::SpirV(words.to_vec().into()) });
    let (vs, fs) = (module(&s.name, &s.vertex), module(&s.name, &s.fragment));
    let geometry = s.kind == Kind::Geometry;
    let (shadow, water) = (s.name == "shadow", s.name == "water");
    let targets: Vec<Option<wgpu::ColorTargetState>> = if shadow {
        vec![]
    } else {
        (0..s.targets.len()).map(|i| Some(wgpu::ColorTargetState { format, blend: (water && i == 0).then_some(wgpu::BlendState::ALPHA_BLENDING), write_mask: wgpu::ColorWrites::ALL })).collect()
    };
    let p = d.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(&s.name),
        layout: Some(layout),
        vertex: wgpu::VertexState { module: &vs, entry_point: Some("main"), buffers: if geometry { terrain_buffers() } else { &[] }, compilation_options: Default::default() },
        primitive: wgpu::PrimitiveState { front_face: wgpu::FrontFace::Cw, cull_mode: (geometry && !shadow && !water).then_some(wgpu::Face::Back), ..Default::default() },
        depth_stencil: geometry.then(|| wgpu::DepthStencilState {
            format: DEPTH,
            depth_write_enabled: Some(true),
            depth_compare: Some(wgpu::CompareFunction::LessEqual),
            stencil: Default::default(),
            bias: if shadow { wgpu::DepthBiasState { constant: 2, slope_scale: 2.0, clamp: 0.0 } } else { Default::default() },
        }),
        multisample: Default::default(),
        fragment: Some(wgpu::FragmentState { module: &fs, entry_point: Some("main"), targets: &targets, compilation_options: Default::default() }),
        multiview_mask: None,
        cache: None,
    });
    match pollster::block_on(scope.pop()) {
        Some(e) => bail!("{e}"),
        None => Ok(p),
    }
}
