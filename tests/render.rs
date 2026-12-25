//! Headless rendering checks. They need any Vulkan driver (llvmpipe is enough) and are skipped
//! without one. Set `RB_SHOTS=<dir>` to keep the images.

use glam::{DVec3, IVec3, Vec3};
use rustbedrock::assets::terrain::Terrain;
use rustbedrock::packs::PackStack;
use rustbedrock::render::camera::Camera;
use rustbedrock::render::entity::{LOCAL_SKIN, Look, Pose, Scene, player};
use rustbedrock::render::gpu::Gpu;
use rustbedrock::render::lod::LodStore;
use rustbedrock::render::renderer::{Environment, Renderer};
use rustbedrock::render::shaderpack::ShaderPack;
use rustbedrock::world::events::WorldEvent;
use rustbedrock::world::worldgen::{Generator, WorldGen};
use rustbedrock::world::{ClientWorld, Skin};
use std::collections::BTreeMap;
use std::sync::Arc;

const SIZE: (u32, u32) = (960, 540);

/// Block states are process-wide, so tests that add some must not interleave.
static SERIAL: std::sync::Mutex<()> = std::sync::Mutex::new(());

struct Setup {
    _serial: std::sync::MutexGuard<'static, ()>,
    r: Renderer,
    world: ClientWorld,
    terrain: Terrain,
    eye: DVec3,
}

fn packs() -> PackStack {
    // Optional: point at a data directory with the vanilla pack installed.
    let Some(root) = std::env::var_os("RB_DATA") else { return PackStack::default() };
    let paths = rustbedrock::storage::paths::Paths::resolve(Some(root.as_ref())).unwrap();
    rustbedrock::assets::downloader::load_block_states(&paths).unwrap();
    PackStack::load(&paths, &Default::default())
}

fn setup(radius: i32) -> Option<Setup> {
    let serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let _ = env_logger::builder().is_test(true).try_init();
    let gpu = match Gpu::headless() {
        Ok(g) => g,
        Err(e) => {
            eprintln!("skipped: {e:#}");
            return None;
        }
    };
    let stack = packs();
    let world_gen = WorldGen::new(1234, Generator::Overworld);
    let (sx, sy, sz) = world_gen.spawn();
    let mut world = ClientWorld::default();
    let (cx, cz) = (sx >> 4, sz >> 4);
    for x in -radius..=radius {
        for z in -radius..=radius {
            world.apply(&WorldEvent::Chunk(Arc::new(world_gen.generate(cx + x, cz + z))));
        }
    }
    let terrain = Terrain::build(&stack, gpu.max_layers);
    let mut r = Renderer::new(gpu, wgpu::TextureFormat::Rgba8Unorm);
    r.sync_blocks(&terrain, true);
    let dir = std::env::temp_dir().join(format!("rb-lod-{}-{radius}", std::process::id()));
    r.terrain.set_lod(Some(LodStore::new(dir, Some(world_gen), terrain.colors.clone())));
    Some(Setup { _serial: serial, r, world, terrain, eye: DVec3::new(f64::from(sx) + 0.5, f64::from(sy) + 14.0, f64::from(sz) + 0.5) })
}

fn save(name: &str, px: &[u8]) {
    if let Some(d) = std::env::var_os("RB_SHOTS") {
        image::save_buffer(std::path::Path::new(&d).join(name), px, SIZE.0, SIZE.1, image::ColorType::Rgba8).unwrap();
    }
}

/// Distinct colours in the picture: a crude "something was drawn" measure.
fn variety(px: &[u8]) -> usize {
    px.chunks_exact(4).map(|p| (p[0] / 8, p[1] / 8, p[2] / 8)).collect::<std::collections::HashSet<_>>().len()
}

fn difference(a: &[u8], b: &[u8]) -> f64 {
    a.iter().zip(b).map(|(a, b)| f64::from(a.abs_diff(*b))).sum::<f64>() / a.len() as f64
}

#[test]
fn world_and_lod() {
    let Some(mut s) = setup(4) else { return };
    let env = Environment { time: 3000.0, view_distance: 256.0 * 16.0, ..Environment::default() };
    let cam = Camera { pos: s.eye, yaw: 30.0, pitch: 12.0, ..Camera::default() };
    s.r.settle(&mut s.world, &s.terrain, s.eye, 3, 256, 2.0);
    let mut scene = Scene::default();
    let skin = rustbedrock::wardrobe::default_skin();
    let skin = Skin { width: 64, height: 64, rgba: Arc::new(skin.into_raw()), slim: false, cape: None };
    s.r.set_skins(&[(LOCAL_SKIN, skin.clone())].into());
    let at = (cam.dir() * 6.0) - Vec3::Y * 1.5;
    player(&mut scene, LOCAL_SKIN, &skin, at, Pose { body_yaw: 200.0, head_yaw: 215.0, speed: 0.6, walk: 2.0, ..Pose::default() }, Look { color: [255; 4], overlay: [0; 4], sky: 255, block: 0, unlit: false });
    scene.wire_box(at - 0.4, at + Vec3::new(0.4, 1.9, 0.4), [255, 255, 255, 255]);
    let plain = s.r.capture(SIZE, &cam, &env, &scene).unwrap();
    save("world.png", &plain);
    assert!(variety(&plain) > 150, "{}", variety(&plain));
    assert!(s.r.terrain.stats.tiles > 40, "LOD tiles are on the GPU");

    // Without LOD the horizon is empty, so the picture must change.
    s.r.terrain.set_lod(None);
    s.r.settle(&mut s.world, &s.terrain, s.eye, 3, 0, 2.0);
    let near = s.r.capture(SIZE, &cam, &env, &scene).unwrap();
    save("no_lod.png", &near);
    assert!(difference(&plain, &near) > 1.0);
}

#[test]
fn shader_pack() {
    let Some(mut s) = setup(4) else { return };
    s.r.terrain.set_lod(None);
    let env = Environment { time: 3000.0, view_distance: 160.0, ..Environment::default() };
    let cam = Camera { pos: s.eye, yaw: 30.0, pitch: 12.0, ..Camera::default() };
    s.r.settle(&mut s.world, &s.terrain, s.eye, 3, 0, 2.0);
    let mut scene = Scene::default();
    let at = (cam.dir() * 6.0) - Vec3::Y * 1.5;
    scene.wire_box(at - 0.4, at + Vec3::new(0.4, 1.9, 0.4), [255, 255, 255, 255]);
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/packs/demo");
    let load = |r: &Renderer, o: &[(&str, &str)]| {
        let chosen: BTreeMap<String, String> = o.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect();
        ShaderPack::load(&r.gpu, &path, &chosen, None).unwrap()
    };
    let pack = load(&s.r, &[]);
    assert_eq!(pack.meta.problems, Vec::<String>::new());
    assert_eq!(pack.programs(), ["shadow", "terrain", "deferred", "water", "final"]);
    assert_eq!(pack.meta.option_label("SHADOWS"), "Shadows");
    s.r.set_pack(Some(pack));
    let shaded = s.r.capture(SIZE, &cam, &env, &scene).unwrap();
    save("shaders.png", &shaded);
    assert!(variety(&shaded) > 150);
    let pack = load(&s.r, &[("SHADOWS", "false")]);
    s.r.set_pack(Some(pack));
    let unshadowed = s.r.capture(SIZE, &cam, &env, &scene).unwrap();
    save("no_shadows.png", &unshadowed);
    assert!(difference(&shaded, &unshadowed) > 0.5, "shadows change the image");
    let pack = load(&s.r, &[("SATURATION", "0.0")]);
    s.r.set_pack(Some(pack));
    let grey = s.r.capture(SIZE, &cam, &env, &scene).unwrap();
    assert!(grey.chunks_exact(4).all(|p| p[0].abs_diff(p[2]) <= 2), "options reach the shader");
}

#[test]
fn edits_and_time_of_day() {
    let Some(mut s) = setup(3) else { return };
    s.r.terrain.set_lod(None);
    let day = Environment { view_distance: 64.0, ..Environment::default() };
    let cam = Camera { pos: s.eye, pitch: 60.0, ..Camera::default() };
    s.r.settle(&mut s.world, &s.terrain, s.eye, 2, 0, 2.0);
    let a = s.r.capture(SIZE, &cam, &day, &Scene::default()).unwrap();
    let night = s.r.capture(SIZE, &cam, &Environment { time: 18000.0, ..day.clone() }, &Scene::default()).unwrap();
    save("night.png", &night);
    let brightness = |p: &[u8]| p.iter().map(|v| u64::from(*v)).sum::<u64>();
    assert!(brightness(&night) * 2 < brightness(&a));
    let bright = s.r.capture(SIZE, &cam, &Environment { time: 18000.0, fullbright: 1.0, ..day.clone() }, &Scene::default()).unwrap();
    assert!(brightness(&bright) > brightness(&night) * 2);
    // Breaking and placing blocks updates the mesh.
    let glow = rustbedrock::world::block::registry_mut().intern_name("glowstone");
    s.terrain.extend(&PackStack::default());
    s.r.sync_blocks(&s.terrain, false);
    let hit = s.world.raycast(s.eye, cam.dir(), 60.0).expect("ground below");
    for x in -2..3 {
        for z in -2..3 {
            s.world.set_block(hit.0 + hit.1 + IVec3::new(x, 0, z), glow);
        }
    }
    s.r.settle(&mut s.world, &s.terrain, s.eye, 2, 0, 2.0);
    let b = s.r.capture(SIZE, &cam, &Environment { time: 18000.0, ..day }, &Scene::default()).unwrap();
    save("glow.png", &b);
    assert!(brightness(&b) > brightness(&night), "glowstone lights the night");
}
