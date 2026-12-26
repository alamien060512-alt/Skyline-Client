//! CPU-built geometry: players with full skins and capes, simple mob models, dropped items,
//! particles, lines, holograms and beacon beams. Positions are camera relative.

use crate::world::{Entity, Skin};
use glam::{DVec3, Mat4, Vec2, Vec3};
use std::collections::BTreeMap;
use uuid::Uuid;

#[repr(C)]
#[derive(Clone, Copy, Debug, bytemuck::Pod, bytemuck::Zeroable)]
pub struct EVertex {
    pub pos: [f32; 3],
    pub uv: [f32; 2],
    pub color: [u8; 4],
    /// Mixed over the texture by its alpha; used for the hurt flash.
    pub overlay: [u8; 4],
    /// Sky light, block light, face shade, unlit flag.
    pub light: [u8; 4],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Texture {
    White,
    Skin(Uuid),
    Cape(Uuid),
}

/// The local player's entry in the skin table.
pub const LOCAL_SKIN: Uuid = Uuid::nil();

#[derive(Default)]
pub struct Scene {
    pub solid: BTreeMap<Texture, Vec<EVertex>>,
    pub blend: Vec<EVertex>,
    pub lines: Vec<EVertex>,
}

#[derive(Clone, Copy)]
pub struct Look {
    pub color: [u8; 4],
    pub overlay: [u8; 4],
    pub sky: u8,
    pub block: u8,
    pub unlit: bool,
}
impl Look {
    pub fn unlit(color: [u8; 4]) -> Self {
        Self { color, overlay: [0; 4], sky: 255, block: 0, unlit: true }
    }
}

pub fn bytes(c: [f32; 4]) -> [u8; 4] {
    c.map(|v| (v.clamp(0.0, 1.0) * 255.0) as u8)
}

const SHADE: [u8; 6] = [160, 160, 130, 255, 205, 205];

/// Emits a box. `uv` maps a face index and corner to texture coordinates.
fn cuboid(out: &mut Vec<EVertex>, m: Mat4, lo: Vec3, hi: Vec3, look: Look, uv: impl Fn(usize, usize) -> Vec2) {
    // Corners run top-left, top-right, bottom-right, bottom-left as seen from outside.
    let (a, b) = (lo, hi);
    let f = [
        [(a.x, b.y, a.z), (a.x, b.y, b.z), (a.x, a.y, b.z), (a.x, a.y, a.z)],
        [(b.x, b.y, b.z), (b.x, b.y, a.z), (b.x, a.y, a.z), (b.x, a.y, b.z)],
        [(a.x, a.y, b.z), (b.x, a.y, b.z), (b.x, a.y, a.z), (a.x, a.y, a.z)],
        [(a.x, b.y, a.z), (b.x, b.y, a.z), (b.x, b.y, b.z), (a.x, b.y, b.z)],
        [(b.x, b.y, a.z), (a.x, b.y, a.z), (a.x, a.y, a.z), (b.x, a.y, a.z)],
        [(a.x, b.y, b.z), (b.x, b.y, b.z), (b.x, a.y, b.z), (a.x, a.y, b.z)],
    ];
    for (n, face) in f.iter().enumerate() {
        let v: [EVertex; 4] = std::array::from_fn(|i| EVertex {
            pos: m.transform_point3(Vec3::from(face[i])).to_array(),
            uv: uv(n, i).to_array(),
            color: look.color,
            overlay: look.overlay,
            light: [look.sky, look.block, SHADE[n], if look.unlit { 255 } else { 0 }],
        });
        out.extend([v[0], v[3], v[2], v[0], v[2], v[1]]);
    }
}

/// Box with the standard Minecraft unwrap at `(u, v)`; sizes in texels.
#[allow(clippy::too_many_arguments)]
fn skinned(out: &mut Vec<EVertex>, m: Mat4, lo: Vec3, size: Vec3, grow: f32, uv: (f32, f32), tex: Vec2, look: Look) {
    let (w, h, d) = (size.x, size.y, size.z);
    let (u, v) = uv;
    // Model space faces -Z; +X is the character's left as seen from behind.
    let rect = |n: usize| -> (f32, f32, f32, f32) {
        match n {
            0 => (u, v + d, d, h),                 // right side of the character
            1 => (u + d + w, v + d, d, h),         // left side
            2 => (u + d + w, v, w, d),             // bottom
            3 => (u + d, v, w, d),                 // top
            4 => (u + d, v + d, w, h),             // front
            _ => (u + d + w + d, v + d, w, h),     // back
        }
    };
    cuboid(out, m, (lo - grow) / 16.0, (lo + size + grow) / 16.0, look, |n, i| {
        let (x, y, rw, rh) = rect(n);
        let (cx, cy) = [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)][i];
        // Front texture runs from the character's right (-X here) to left, i.e. mirrored to our
        // outside view of face -Z.
        let cx = if n == 4 || n == 5 { 1.0 - cx } else { cx };
        Vec2::new(x + cx * rw, y + cy * rh) / tex
    });
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Pose {
    pub walk: f32,
    /// 0-1 limb swing strength.
    pub speed: f32,
    pub swing: f32,
    pub sneak: bool,
    pub body_yaw: f32,
    pub head_yaw: f32,
    pub pitch: f32,
}

/// A full player model standing at `feet`.
pub fn player(scene: &mut Scene, key: Uuid, skin: &Skin, feet: Vec3, pose: Pose, look: Look) {
    let tex = Vec2::new(64.0, 64.0);
    let scale = 0.9375;
    // Yaw 0 faces +Z while the model faces -Z.
    let root = Mat4::from_translation(feet) * Mat4::from_rotation_y((180.0 - pose.body_yaw).to_radians()) * Mat4::from_scale(Vec3::splat(scale));
    let out = scene.solid.entry(Texture::Skin(key)).or_default();
    let swing = (pose.walk * 0.6662).cos() * 1.1 * pose.speed;
    let lean = if pose.sneak { 0.5 } else { 0.0 };
    let drop = if pose.sneak { -0.18 } else { 0.0 };
    let about = |p: Vec3, r: Mat4| root * Mat4::from_translation(p / 16.0 + Vec3::Y * drop) * r * Mat4::from_translation(-p / 16.0);
    let body = about(Vec3::new(0.0, 12.0, 0.0), Mat4::from_rotation_x(-lean));
    let head = body
        * Mat4::from_translation(Vec3::new(0.0, 1.5, 0.0))
        * Mat4::from_rotation_y(-(pose.head_yaw - pose.body_yaw).to_radians())
        * Mat4::from_rotation_x(lean - pose.pitch.to_radians())
        * Mat4::from_translation(Vec3::new(0.0, -1.5, 0.0));
    let part = |out: &mut Vec<EVertex>, m, lo, size, uv, over: Option<(f32, f32)>| {
        skinned(out, m, lo, size, 0.0, uv, tex, look);
        if let Some(o) = over {
            skinned(out, m, lo, size, 0.3, o, tex, look);
        }
    };
    let leg = Vec3::new(4.0, 12.0, 4.0);
    let v = Vec3::new;
    part(out, head, v(-4.0, 24.0, -4.0), Vec3::splat(8.0), (0.0, 0.0), Some((32.0, 0.0)));
    part(out, body, v(-4.0, 12.0, -2.0), v(8.0, 12.0, 4.0), (16.0, 16.0), Some((16.0, 32.0)));
    let aw = if skin.slim { 3.0 } else { 4.0 };
    let punch = (pose.swing * std::f32::consts::PI).sin() * 1.4;
    let shoulder = |x: f32, r: f32| body * Mat4::from_translation(v(x, 22.0, 0.0) / 16.0) * Mat4::from_rotation_x(r) * Mat4::from_translation(-v(x, 22.0, 0.0) / 16.0);
    part(out, shoulder(-5.0, -swing + punch), v(-4.0 - aw, 12.0, -2.0), v(aw, 12.0, 4.0), (40.0, 16.0), Some((40.0, 32.0)));
    part(out, shoulder(5.0, swing), v(4.0, 12.0, -2.0), v(aw, 12.0, 4.0), (32.0, 48.0), Some((48.0, 48.0)));
    let hip = |x: f32, r: f32| {
        let p = v(x, 12.0, if pose.sneak { 3.0 } else { 0.0 });
        root * Mat4::from_translation(p / 16.0 + Vec3::Y * drop) * Mat4::from_rotation_x(r) * Mat4::from_translation(-v(x, 12.0, 0.0) / 16.0)
    };
    part(out, hip(-2.0, swing), v(-4.0, 0.0, -2.0), leg, (0.0, 16.0), Some((0.0, 32.0)));
    part(out, hip(2.0, -swing), v(0.0, 0.0, -2.0), leg, (16.0, 48.0), Some((0.0, 48.0)));
    if skin.cape.is_some() {
        let out = scene.solid.entry(Texture::Cape(key)).or_default();
        let m = body * Mat4::from_translation(v(0.0, 24.0, 2.0) / 16.0) * Mat4::from_rotation_x(-0.1 - pose.speed * 0.9) * Mat4::from_translation(-v(0.0, 24.0, 2.0) / 16.0);
        skinned(out, m, v(-5.0, 8.0, 2.0), v(10.0, 16.0, 1.0), 0.0, (0.0, 0.0), Vec2::new(64.0, 32.0), look);
    }
}

fn mob_color(kind: &str) -> [u8; 4] {
    let c: [u8; 3] = match kind.trim_start_matches("minecraft:") {
        "pig" => [240, 165, 162],
        "cow" => [92, 66, 48],
        "mooshroom" => [165, 30, 30],
        "sheep" => [235, 235, 235],
        "chicken" => [250, 250, 250],
        "zombie" | "husk" | "drowned" => [80, 130, 70],
        "creeper" => [70, 170, 60],
        "skeleton" | "stray" => [190, 190, 190],
        "spider" => [50, 42, 38],
        "enderman" => [20, 20, 24],
        "slime" => [110, 190, 90],
        "iron_golem" => [200, 190, 180],
        "xp_orb" => [120, 255, 60],
        k => {
            let h = k.bytes().fold(7u32, |h, b| h.wrapping_mul(33) ^ u32::from(b));
            [90 + (h % 130) as u8, 90 + (h / 131 % 130) as u8, 90 + (h / 17_029 % 130) as u8]
        }
    };
    [c[0], c[1], c[2], 255]
}

/// Generic mob: body, head and legs scaled to the entity's hitbox.
pub fn mob(scene: &mut Scene, e: &Entity, feet: Vec3, yaw: f32, look: Look) {
    let (w, h) = e.size();
    let kind = e.state.kind.trim_start_matches("minecraft:");
    let look = Look { color: mob_color(kind), ..look };
    let dark = Look { color: look.color.map(|c| (u32::from(c) * 3 / 4) as u8), ..look };
    let dark = Look { color: [dark.color[0], dark.color[1], dark.color[2], 255], ..dark };
    let out = scene.solid.entry(Texture::White).or_default();
    let m = Mat4::from_translation(feet) * Mat4::from_rotation_y((180.0 - yaw).to_radians());
    let uv = |_: usize, _: usize| Vec2::splat(0.5);
    if matches!(kind, "slime" | "magma_cube" | "xp_orb" | "arrow") {
        cuboid(out, m, Vec3::new(-w / 2.0, 0.0, -w / 2.0), Vec3::new(w / 2.0, h, w / 2.0), look, uv);
        return;
    }
    let swing = (e.walk_phase * 1.5).sin() * 0.6;
    let upright = h > w * 1.6;
    let leg = if upright { h * 0.4 } else { h * 0.42 };
    let (bw, bl) = if upright { (w * 0.7, w * 0.4) } else { (w * 0.62, w * 1.25) };
    cuboid(out, m, Vec3::new(-bw / 2.0, leg, -bl / 2.0), Vec3::new(bw / 2.0, h * if upright { 0.75 } else { 0.92 }, bl / 2.0), look, uv);
    let hs = if upright { h * 0.25 } else { w * 0.5 };
    let hz = if upright { 0.0 } else { -bl / 2.0 - hs * 0.2 };
    let hy = if upright { h * 0.75 } else { h * 0.72 };
    let head = m * Mat4::from_translation(Vec3::new(0.0, hy, hz)) * Mat4::from_rotation_x(-e.state.pitch.to_radians());
    cuboid(out, head, Vec3::new(-hs / 2.0, 0.0, -hs / 2.0), Vec3::new(hs / 2.0, hs, hs / 2.0), look, uv);
    let eye = Look { color: [15, 15, 18, 255], ..look };
    for s in [-1.0, 1.0] {
        let c = Vec3::new(s * hs * 0.25, hs * 0.55, -hs / 2.0);
        cuboid(out, head, c - Vec3::new(hs * 0.09, hs * 0.09, 0.01), c + Vec3::new(hs * 0.09, hs * 0.09, 0.01), eye, uv);
    }
    let t = bw * 0.3;
    let feet: &[(f32, f32, f32)] = if upright { &[(-0.25, 0.0, 1.0), (0.25, 0.0, -1.0)] } else { &[(-0.33, -0.36, 1.0), (0.33, -0.36, -1.0), (-0.33, 0.36, -1.0), (0.33, 0.36, 1.0)] };
    for (x, z, s) in feet {
        let hip = m * Mat4::from_translation(Vec3::new(x * bw, leg, z * bl)) * Mat4::from_rotation_x(swing * s);
        cuboid(out, hip, Vec3::new(-t / 2.0, -leg, -t / 2.0), Vec3::new(t / 2.0, 0.0, t / 2.0), dark, uv);
    }
}

/// A dropped item: spinning by default, resting flat with item physics.
pub fn item(scene: &mut Scene, at: Vec3, age: f32, color: [u8; 3], physics: Option<bool>, look: Look) {
    let look = Look { color: [color[0], color[1], color[2], 255], ..look };
    let out = scene.solid.entry(Texture::White).or_default();
    let (m, half) = match physics {
        None => (Mat4::from_translation(at + Vec3::Y * (0.2 + (age * 2.0).sin() * 0.05)) * Mat4::from_rotation_y(age), Vec3::splat(0.125)),
        Some(three_d) => {
            let h = if three_d { 0.125 } else { 0.02 };
            (Mat4::from_translation(at + Vec3::Y * h) * Mat4::from_rotation_y(at.x * 7.0 + at.z * 3.0), Vec3::new(0.125, h, 0.125))
        }
    };
    cuboid(out, m, -half, half, look, |_, _| Vec2::splat(0.5));
}

/// Untextured box under an arbitrary transform.
pub fn model_box(scene: &mut Scene, m: Mat4, lo: Vec3, hi: Vec3, look: Look) {
    cuboid(scene.solid.entry(Texture::White).or_default(), m, lo, hi, look, |_, _| Vec2::splat(0.5));
}

/// A block drawn texel by texel, so held items need no access to the terrain atlas. `faces` follow
/// the terrain order (-X +X -Y +Y -Z +Z) and alpha marks the tinted part of solid textures.
pub fn textured_block(scene: &mut Scene, m: Mat4, half: f32, faces: [&image::RgbaImage; 6], tint: [f32; 3], cutout: bool, look: Look) {
    const N: u32 = 16;
    let out = scene.solid.entry(Texture::White).or_default();
    for (i, img) in faces.into_iter().enumerate() {
        // Texture axes: right and down along each face.
        let (n, r, d) = [
            (Vec3::NEG_X, Vec3::Z, Vec3::NEG_Y),
            (Vec3::X, Vec3::NEG_Z, Vec3::NEG_Y),
            (Vec3::NEG_Y, Vec3::X, Vec3::NEG_Z),
            (Vec3::Y, Vec3::X, Vec3::Z),
            (Vec3::NEG_Z, Vec3::NEG_X, Vec3::NEG_Y),
            (Vec3::Z, Vec3::X, Vec3::NEG_Y),
        ][i];
        for y in 0..N {
            for x in 0..N {
                let p = img.get_pixel((x * img.width() + img.width() / 2) / N, (y * img.height() + img.height() / 2) / N).0;
                if cutout && p[3] < 128 {
                    continue;
                }
                let mask = f32::from(p[3]) / 255.0;
                let c: [u8; 3] = std::array::from_fn(|k| (f32::from(p[k]) * (1.0 + (tint[k] - 1.0) * mask)) as u8);
                let v = |dx: u32, dy: u32| {
                    let (u, w) = ((x + dx) as f32 / N as f32 * 2.0 - 1.0, (y + dy) as f32 / N as f32 * 2.0 - 1.0);
                    let pos = m.transform_point3((n + r * u + d * w) * half);
                    EVertex { pos: pos.to_array(), uv: [0.5; 2], color: [c[0], c[1], c[2], 255], overlay: look.overlay, light: [look.sky, look.block, SHADE[i], 0] }
                };
                let q = [v(0, 1), v(1, 1), v(1, 0), v(0, 0)];
                out.extend([q[0], q[1], q[2], q[0], q[2], q[3]]);
            }
        }
    }
}

impl Scene {
    pub fn line(&mut self, a: Vec3, b: Vec3, color: [u8; 4]) {
        let v = |p: Vec3| EVertex { pos: p.to_array(), uv: [0.5; 2], color, overlay: [0; 4], light: [255, 0, 255, 255] };
        self.lines.extend([v(a), v(b)]);
    }

    pub fn wire_box(&mut self, lo: Vec3, hi: Vec3, color: [u8; 4]) {
        let c = |i: usize| Vec3::new(if i & 1 == 0 { lo.x } else { hi.x }, if i & 2 == 0 { lo.y } else { hi.y }, if i & 4 == 0 { lo.z } else { hi.z });
        for i in 0..8 {
            for bit in [1, 2, 4] {
                if i & bit == 0 {
                    self.line(c(i), c(i | bit), color);
                }
            }
        }
    }

    pub fn fill_box(&mut self, lo: Vec3, hi: Vec3, color: [u8; 4]) {
        cuboid(&mut self.blend, Mat4::IDENTITY, lo, hi, Look::unlit(color), |_, _| Vec2::splat(0.5));
    }

    /// Camera-facing square.
    pub fn particle(&mut self, at: Vec3, size: f32, right: Vec3, up: Vec3, color: [u8; 4]) {
        let v = |x: f32, y: f32| EVertex { pos: (at + right * x * size + up * y * size).to_array(), uv: [0.5; 2], color, overlay: [0; 4], light: [255, 0, 255, 0] };
        let q = [v(-0.5, -0.5), v(0.5, -0.5), v(0.5, 0.5), v(-0.5, 0.5)];
        self.blend.extend([q[0], q[1], q[2], q[0], q[2], q[3]]);
    }

    /// Two nested translucent columns, drawn from the ground to the build limit.
    pub fn beam(&mut self, base: DVec3, eye: DVec3, color: [u8; 4]) {
        let p = (base - eye).as_vec3();
        for (r, a) in [(0.1, 200u8), (0.22, 60)] {
            self.fill_box(p - Vec3::new(r, 0.0, r), p + Vec3::new(r, 320.0, r), [color[0], color[1], color[2], a]);
        }
    }

    pub fn is_empty(&self) -> bool {
        self.solid.is_empty() && self.blend.is_empty() && self.lines.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn player_faces_its_yaw_and_stays_in_the_texture() {
        let mut s = Scene::default();
        let skin = Skin { width: 64, height: 64, cape: Some((64, 32, Default::default())), ..Skin::default() };
        player(&mut s, LOCAL_SKIN, &skin, Vec3::ZERO, Pose::default(), Look::unlit([255; 4]));
        let v = &s.solid[&Texture::Skin(LOCAL_SKIN)];
        assert_eq!(v.len(), 12 * 36);
        assert!(v.iter().all(|v| v.uv.iter().all(|c| (0.0..=1.0).contains(c))));
        let top = v.iter().map(|v| v.pos[1]).fold(0.0, f32::max);
        assert!((1.8..2.0).contains(&top), "{top}");
        // The face texture (u 8-16, v 8-16) must be on the +Z side for yaw 0.
        let face: Vec<_> = v.iter().filter(|v| (8.0..=16.0).contains(&(v.uv[0] * 64.0)) && (8.0..=16.0).contains(&(v.uv[1] * 64.0))).collect();
        assert!(face.iter().filter(|v| v.pos[2] > 0.2).count() >= 6);
        // The cape hangs behind the player.
        assert!(s.solid[&Texture::Cape(LOCAL_SKIN)].iter().all(|v| v.pos[2] < 0.0));
    }
}
