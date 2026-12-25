//! Device creation: Vulkan first, OpenGL ES only where no Vulkan driver exists.

use anyhow::{Context, Result};

pub struct Gpu {
    pub instance: wgpu::Instance,
    pub adapter: wgpu::Adapter,
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    pub info: wgpu::AdapterInfo,
    /// GPU culling plus multi-draw indirect; otherwise the CPU culls and draws one by one.
    pub indirect: bool,
    pub max_layers: usize,
}

fn instance(backends: wgpu::Backends) -> wgpu::Instance {
    wgpu::Instance::new(wgpu::InstanceDescriptor { backends, ..wgpu::InstanceDescriptor::new_without_display_handle() })
}

impl Gpu {
    /// `make_surface` runs once per attempted backend because surfaces belong to one instance.
    pub fn new<'w>(make_surface: impl Fn(&wgpu::Instance) -> Result<Option<wgpu::Surface<'w>>>) -> Result<(Self, Option<wgpu::Surface<'w>>)> {
        let mut last = None;
        for backends in [wgpu::Backends::VULKAN, wgpu::Backends::GL] {
            // The fallback exists for legacy Android GPUs only.
            if backends == wgpu::Backends::GL && !cfg!(target_os = "android") {
                break;
            }
            let instance = instance(backends);
            match make_surface(&instance).and_then(|s| Self::open(instance, s.as_ref()).map(|g| (g, s))) {
                Ok(r) => return Ok(r),
                Err(e) => {
                    log::warn!("{backends:?} is unavailable: {e:#}");
                    last.get_or_insert(e);
                }
            }
        }
        Err(last.expect("at least one backend was tried")).context("RustBedrock needs a Vulkan driver; please update your graphics driver")
    }

    pub fn headless() -> Result<Self> {
        Self::new(|_| Ok(None)).map(|r| r.0)
    }

    fn open(instance: wgpu::Instance, surface: Option<&wgpu::Surface<'_>>) -> Result<Self> {
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            compatible_surface: surface,
            ..Default::default()
        }))?;
        let info = adapter.get_info();
        let have = adapter.limits();
        let features = adapter.features() & (wgpu::Features::INDIRECT_FIRST_INSTANCE | wgpu::Features::FLOAT32_FILTERABLE);
        let down = adapter.get_downlevel_capabilities().flags;
        let indirect = features.contains(wgpu::Features::INDIRECT_FIRST_INSTANCE)
            && down.contains(wgpu::DownlevelFlags::COMPUTE_SHADERS | wgpu::DownlevelFlags::INDIRECT_EXECUTION);
        // Start from what every GLES 3 device has and raise only what we use.
        let base = if info.backend == wgpu::Backend::Gl { wgpu::Limits::downlevel_webgl2_defaults() } else { wgpu::Limits::downlevel_defaults() };
        let limits = wgpu::Limits {
            max_texture_dimension_2d: have.max_texture_dimension_2d,
            max_texture_array_layers: have.max_texture_array_layers.min(2048),
            max_buffer_size: have.max_buffer_size,
            max_storage_buffer_binding_size: have.max_storage_buffer_binding_size,
            max_uniform_buffer_binding_size: have.max_uniform_buffer_binding_size.min(65536),
            max_sampled_textures_per_shader_stage: have.max_sampled_textures_per_shader_stage.min(32),
            max_color_attachments: have.max_color_attachments.min(8),
            max_color_attachment_bytes_per_sample: have.max_color_attachment_bytes_per_sample,
            max_bindings_per_bind_group: have.max_bindings_per_bind_group,
            max_inter_stage_shader_variables: have.max_inter_stage_shader_variables,
            ..base
        };
        let max_layers = limits.max_texture_array_layers as usize;
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("rustbedrock"),
            required_features: features,
            required_limits: limits,
            ..Default::default()
        }))?;
        device.on_uncaptured_error(std::sync::Arc::new(|e| log::error!("GPU error: {e}")));
        log::info!("rendering on {} ({:?}, {})", info.name, info.backend, info.driver_info);
        Ok(Self { instance, adapter, device, queue, info, indirect, max_layers })
    }

    /// Reads a tightly packed RGBA8 image back from a `COPY_SRC` texture.
    pub fn read_rgba(&self, texture: &wgpu::Texture) -> Result<Vec<u8>> {
        let (w, h) = (texture.width(), texture.height());
        let stride = (w * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("readback"),
            size: u64::from(stride) * u64::from(h),
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mut enc = self.device.create_command_encoder(&Default::default());
        enc.copy_texture_to_buffer(
            texture.as_image_copy(),
            wgpu::TexelCopyBufferInfo { buffer: &buffer, layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(stride), rows_per_image: None } },
            texture.size(),
        );
        self.queue.submit([enc.finish()]);
        let (tx, rx) = std::sync::mpsc::channel();
        buffer.slice(..).map_async(wgpu::MapMode::Read, move |r| {
            let _ = tx.send(r);
        });
        self.device.poll(wgpu::PollType::wait_indefinitely())?;
        rx.recv()??;
        let mapped = buffer.slice(..).get_mapped_range()?;
        let mut out = Vec::with_capacity((w * h * 4) as usize);
        for row in mapped.chunks(stride as usize) {
            out.extend_from_slice(&row[..w as usize * 4]);
        }
        if matches!(texture.format(), wgpu::TextureFormat::Bgra8Unorm | wgpu::TextureFormat::Bgra8UnormSrgb) {
            out.chunks_exact_mut(4).for_each(|p| p.swap(0, 2));
        }
        Ok(out)
    }

    pub fn texture_2d(&self, label: &str, w: u32, h: u32, format: wgpu::TextureFormat, usage: wgpu::TextureUsages) -> wgpu::Texture {
        self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some(label),
            size: wgpu::Extent3d { width: w.max(1), height: h.max(1), depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage,
            view_formats: &[],
        })
    }

    pub fn upload_rgba(&self, label: &str, w: u32, h: u32, px: &[u8]) -> wgpu::TextureView {
        let t = self.texture_2d(label, w, h, wgpu::TextureFormat::Rgba8Unorm, wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST);
        self.queue.write_texture(t.as_image_copy(), px, wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(w * 4), rows_per_image: None }, t.size());
        t.create_view(&Default::default())
    }
}

/// Uploads block textures as a mipmapped 2D array.
pub fn upload_blocks(gpu: &Gpu, layers: &[image::RgbaImage], res: u32) -> wgpu::TextureView {
    let mips = (res.ilog2() + 1).min(5);
    let count = layers.len().next_multiple_of(256).min(gpu.max_layers).max(layers.len()) as u32;
    let t = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("blocks"),
        size: wgpu::Extent3d { width: res, height: res, depth_or_array_layers: count },
        mip_level_count: mips,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    for (i, img) in layers.iter().enumerate() {
        let mut level = img.clone();
        for mip in 0..mips {
            let size = res >> mip;
            if mip > 0 {
                level = halve(&level);
            }
            gpu.queue.write_texture(
                wgpu::TexelCopyTextureInfo { texture: &t, mip_level: mip, origin: wgpu::Origin3d { x: 0, y: 0, z: i as u32 }, aspect: wgpu::TextureAspect::All },
                &level,
                wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(size * 4), rows_per_image: Some(size) },
                wgpu::Extent3d { width: size, height: size, depth_or_array_layers: 1 },
            );
        }
    }
    t.create_view(&wgpu::TextureViewDescriptor { dimension: Some(wgpu::TextureViewDimension::D2Array), ..Default::default() })
}

/// Box filter that keeps cutout coverage: colour ignores transparent texels, alpha takes the
/// strongest pair so leaves and grass do not vanish in the distance.
fn halve(img: &image::RgbaImage) -> image::RgbaImage {
    image::RgbaImage::from_fn(img.width() / 2, img.height() / 2, |x, y| {
        let px = [(0, 0), (1, 0), (0, 1), (1, 1)].map(|(dx, dy)| img.get_pixel(x * 2 + dx, y * 2 + dy).0);
        let solid = px.iter().filter(|p| p[3] > 0).count() as u32;
        let rgb = |c: usize| {
            if solid == 0 { px.iter().map(|p| u32::from(p[c])).sum::<u32>() / 4 } else { px.iter().filter(|p| p[3] > 0).map(|p| u32::from(p[c])).sum::<u32>() / solid }
        };
        let mut a = px.map(|p| u32::from(p[3]));
        a.sort_unstable();
        image::Rgba([rgb(0) as u8, rgb(1) as u8, rgb(2) as u8, ((a[2] + a[3]) / 2) as u8])
    })
}
