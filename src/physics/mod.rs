//! 20 TPS Bedrock-style movement.
pub mod profiles;

use crate::world::ClientWorld;
use crate::world::block::{Registry, Shape, registry};
use glam::{DVec3, IVec3, Vec2};

pub const WIDTH: f32 = 0.6;
pub const HEIGHT: f32 = 1.8;
pub const SNEAK_HEIGHT: f32 = 1.5;
pub const EYE: f32 = 1.62;
const STEP: f64 = 0.5625;

#[derive(Clone, Copy, Debug, Default)]
pub struct Input {
    /// x = strafe right, y = forward, each in `[-1, 1]`.
    pub movement: Vec2,
    pub jump: bool,
    pub sneak: bool,
    pub sprint: bool,
}

#[derive(Clone, Debug)]
pub struct Player {
    pub pos: DVec3,
    pub prev_pos: DVec3,
    pub vel: DVec3,
    pub yaw: f32,
    pub pitch: f32,
    pub on_ground: bool,
    pub hit_wall: bool,
    pub in_water: bool,
    pub sneaking: bool,
    pub sprinting: bool,
    pub flying: bool,
    pub can_fly: bool,
    pub spectator: bool,
    pub fall_distance: f64,
    pub health: f32,
    pub speed_multiplier: f32,
}

impl Default for Player {
    fn default() -> Self {
        Self {
            pos: DVec3::ZERO,
            prev_pos: DVec3::ZERO,
            vel: DVec3::ZERO,
            yaw: 0.0,
            pitch: 0.0,
            on_ground: false,
            hit_wall: false,
            in_water: false,
            sneaking: false,
            sprinting: false,
            flying: false,
            can_fly: false,
            spectator: false,
            fall_distance: 0.0,
            health: 20.0,
            speed_multiplier: 1.0,
        }
    }
}

pub struct Swept {
    pub pos: DVec3,
    pub on_ground: bool,
    pub hit_wall: bool,
    pub hit_ceiling: bool,
}

fn boxes_around(world: &ClientWorld, reg: &Registry, lo: DVec3, hi: DVec3) -> Vec<(DVec3, DVec3)> {
    let (a, b) = ((lo - 0.01).floor().as_ivec3() - IVec3::Y, (hi + 0.01).floor().as_ivec3());
    let mut out = Vec::new();
    for x in a.x..=b.x {
        for z in a.z..=b.z {
            if !world.is_loaded(IVec3::new(x, 0, z)) {
                // Unloaded terrain is solid so nobody falls out of the world while it streams in.
                out.push((DVec3::new(x.into(), -1e6, z.into()), DVec3::new(f64::from(x) + 1.0, 1e6, f64::from(z) + 1.0)));
                continue;
            }
            for y in a.y..=b.y {
                let p = IVec3::new(x, y, z);
                let props = reg.props(world.block(p));
                if !props.collides {
                    continue;
                }
                let o = p.as_dvec3();
                if props.shape == Shape::Cube {
                    out.push((o, o + 1.0));
                } else {
                    out.extend(props.collision().iter().map(|(l, h)| (o + l.as_dvec3(), o + h.as_dvec3())));
                }
            }
        }
    }
    out
}

fn clip(axis: usize, mut d: f64, lo: DVec3, hi: DVec3, boxes: &[(DVec3, DVec3)]) -> f64 {
    let (u, v) = ((axis + 1) % 3, (axis + 2) % 3);
    for (bl, bh) in boxes {
        if hi[u] <= bl[u] + 1e-7 || lo[u] >= bh[u] - 1e-7 || hi[v] <= bl[v] + 1e-7 || lo[v] >= bh[v] - 1e-7 {
            continue;
        }
        if d > 0.0 && hi[axis] <= bl[axis] + 1e-7 {
            d = d.min(bl[axis] - hi[axis]);
        } else if d < 0.0 && lo[axis] >= bh[axis] - 1e-7 {
            d = d.max(bh[axis] - lo[axis]);
        }
    }
    d
}

/// Moves an upright box through the world: Y first, then X and Z, stepping up `step` blocks.
pub fn sweep(world: &ClientWorld, reg: &Registry, pos: DVec3, vel: DVec3, w: f32, h: f32, step: f64) -> Swept {
    let half = f64::from(w) / 2.0;
    let lo = pos - DVec3::new(half, 0.0, half);
    let hi = pos + DVec3::new(half, h.into(), half);
    let boxes = boxes_around(world, reg, lo.min(lo + vel), hi.max(hi + vel) + DVec3::Y * step);
    let run = |vel: DVec3, start: f64| {
        let (mut l, mut u) = (lo + DVec3::Y * start, hi + DVec3::Y * start);
        let mut d = DVec3::ZERO;
        for axis in [1, 0, 2] {
            d[axis] = clip(axis, vel[axis], l, u, &boxes);
            l[axis] += d[axis];
            u[axis] += d[axis];
        }
        d
    };
    let mut d = run(vel, 0.0);
    let blocked = |d: DVec3| (d.x - vel.x).abs() > 1e-7 || (d.z - vel.z).abs() > 1e-7;
    let mut on_ground = vel.y < 0.0 && d.y > vel.y + 1e-9;
    let mut hit_wall = blocked(d);
    if hit_wall && on_ground && step > 0.0 {
        let up = clip(1, step, lo, hi, &boxes);
        let mut raised = run(DVec3::new(vel.x, 0.0, vel.z), up);
        if raised.with_y(0.0).length_squared() > d.with_y(0.0).length_squared() + 1e-9 {
            let base = DVec3::new(raised.x, up, raised.z);
            raised.y = up + clip(1, -up, lo + base, hi + base, &boxes);
            d = raised;
            on_ground = true;
            hit_wall = blocked(d);
        }
    }
    Swept { pos: pos + d, on_ground, hit_wall, hit_ceiling: vel.y > 0.0 && d.y < vel.y - 1e-9 }
}

impl Player {
    pub fn height(&self) -> f32 {
        if self.sneaking && !self.flying { SNEAK_HEIGHT } else { HEIGHT }
    }
    pub fn eye(&self, alpha: f32) -> DVec3 {
        self.prev_pos.lerp(self.pos, f64::from(alpha)) + DVec3::Y * f64::from(EYE - if self.sneaking && !self.flying { 0.35 } else { 0.0 })
    }
    pub fn teleport(&mut self, pos: DVec3) {
        self.pos = pos;
        self.prev_pos = pos;
        self.vel = DVec3::ZERO;
        self.fall_distance = 0.0;
    }
    pub fn knockback(&mut self, motion: DVec3) {
        self.vel = motion;
        self.on_ground = false;
    }

    pub fn tick(&mut self, world: &ClientWorld, input: Input) {
        self.prev_pos = self.pos;
        let reg = registry();
        self.sneaking = input.sneak && !self.spectator;
        self.sprinting = input.sprint && input.movement.y > 0.1 && !input.sneak;
        let feet = (self.pos + DVec3::Y * 0.4).floor().as_ivec3();
        self.in_water = reg.props(world.block(feet)).is_liquid();
        let mut m = input.movement;
        if m.length_squared() > 1.0 {
            m = m.normalize();
        }
        m *= 0.98;
        let (s, c) = f64::from(self.yaw).to_radians().sin_cos();
        let wish = DVec3::new(-s * f64::from(m.y) - c * f64::from(m.x), 0.0, c * f64::from(m.y) - s * f64::from(m.x));

        if self.flying || self.spectator {
            let speed = if self.sprinting { 0.1 } else { 0.05 } * if self.spectator { 1.6 } else { 1.0 };
            self.vel += wish * speed;
            self.vel.y += (f64::from(input.jump) - f64::from(input.sneak)) * 0.15;
            if self.spectator {
                self.pos += self.vel;
                self.on_ground = false;
            } else {
                self.collide(world, &reg, false);
                if self.on_ground && !input.jump {
                    self.flying = false;
                }
            }
            self.vel *= DVec3::new(0.91, 0.6, 0.91);
            self.fall_distance = 0.0;
            return;
        }

        if self.in_water {
            self.vel += wish * 0.02;
            if input.jump {
                self.vel.y += 0.04;
            }
            self.collide(world, &reg, false);
            self.vel *= 0.8;
            self.vel.y -= 0.02;
            if self.hit_wall && input.jump {
                self.vel.y = 0.3;
            }
            self.fall_distance = 0.0;
            return;
        }

        if input.jump && self.on_ground {
            self.vel.y = 0.42;
            if self.sprinting {
                self.vel += DVec3::new(-s, 0.0, c) * 0.2;
            }
            self.on_ground = false;
        }
        let ladder = {
            let b = reg.def(world.block(self.pos.floor().as_ivec3()));
            matches!(b.name.as_ref(), "minecraft:ladder" | "minecraft:vine")
        };
        let below = reg.def(world.block((self.pos - DVec3::Y * 0.5).floor().as_ivec3()));
        let slip = if below.name.ends_with("ice") { 0.98 } else { 0.6 };
        let friction = if self.on_ground { slip * 0.91 } else { 0.91 };
        let mut speed = 0.1 * f64::from(self.speed_multiplier) * if self.sprinting { 1.3 } else { 1.0 };
        if self.sneaking {
            speed *= 0.3;
        }
        let accel = if self.on_ground { speed * (0.6 * 0.91f64 / friction).powi(3) } else if self.sprinting { 0.026 } else { 0.02 };
        self.vel += wish * accel;
        if ladder {
            self.vel.x = self.vel.x.clamp(-0.15, 0.15);
            self.vel.z = self.vel.z.clamp(-0.15, 0.15);
            self.vel.y = if self.hit_wall || input.jump { 0.2 } else { self.vel.y.max(if input.sneak { 0.0 } else { -0.15 }) };
            self.fall_distance = 0.0;
        }
        self.collide(world, &reg, self.sneaking);
        self.vel.y = (self.vel.y - 0.08) * 0.98;
        self.vel.x *= friction;
        self.vel.z *= friction;
    }

    fn collide(&mut self, world: &ClientWorld, reg: &Registry, hold_edge: bool) {
        let mut v = self.vel;
        if hold_edge && self.on_ground && v.y <= 0.0 {
            // Sneaking players may not walk off an edge.
            let supported = |dx: f64, dz: f64| {
                let s = sweep(world, reg, self.pos + DVec3::new(dx, 0.0, dz), DVec3::Y * -STEP, WIDTH, self.height(), 0.0);
                s.on_ground
            };
            for _ in 0..40 {
                if supported(v.x, v.z) {
                    break;
                }
                v.x *= 0.8;
                v.z *= 0.8;
            }
            if !supported(v.x, v.z) {
                (v.x, v.z) = (0.0, 0.0);
            }
        }
        let r = sweep(world, reg, self.pos, v, WIDTH, self.height(), if self.on_ground { STEP } else { 0.0 });
        let moved = r.pos - self.pos;
        self.fall_distance = if r.on_ground { 0.0 } else { self.fall_distance - moved.y.min(0.0) };
        self.pos = r.pos;
        if (moved.x - v.x).abs() > 1e-7 {
            self.vel.x = 0.0;
        }
        if (moved.z - v.z).abs() > 1e-7 {
            self.vel.z = 0.0;
        }
        if r.on_ground || r.hit_ceiling {
            self.vel.y = 0.0;
        }
        self.on_ground = r.on_ground;
        self.hit_wall = r.hit_wall;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::block::registry_mut;
    use crate::world::chunk::Chunk;
    use crate::world::events::WorldEvent;
    use std::sync::Arc;

    fn floor() -> ClientWorld {
        let stone = registry_mut().intern_name("stone");
        let mut w = ClientWorld::default();
        for cx in -2..3 {
            for cz in -2..3 {
                let mut c = Chunk::empty(cx, cz);
                for x in 0..16 {
                    for z in 0..16 {
                        c.set_block(x, 0, z, stone);
                    }
                }
                w.apply(&WorldEvent::Chunk(Arc::new(c)));
            }
        }
        w
    }

    fn standing() -> Player {
        let mut p = Player::default();
        p.teleport(DVec3::new(0.5, 1.0, 0.5));
        p
    }

    #[test]
    fn walk_and_sprint_speeds() {
        let w = floor();
        for (sprint, expect) in [(false, 4.317), (true, 5.612)] {
            let mut p = standing();
            let input = Input { movement: Vec2::Y, sprint, ..Input::default() };
            (0..20).for_each(|_| p.tick(&w, input));
            let z = p.pos.z;
            p.tick(&w, input);
            let bps = (p.pos.z - z) * 20.0;
            assert!((bps - expect).abs() < 0.12, "{bps} vs {expect}");
            assert!(p.on_ground);
        }
    }

    #[test]
    fn jump_height() {
        let w = floor();
        let mut p = standing();
        (0..2).for_each(|_| p.tick(&w, Input::default())); // settle
        let mut top = 0.0f64;
        for i in 0..12 {
            p.tick(&w, Input { jump: i == 0, ..Input::default() });
            top = top.max(p.pos.y - 1.0);
        }
        assert!((top - 1.2522).abs() < 0.01, "{top}");
        assert!(p.on_ground && (p.pos.y - 1.0).abs() < 1e-6);
    }

    #[test]
    fn walls_steps_and_edges() {
        let mut w = floor();
        let (stone, slab) = {
            let mut r = registry_mut();
            (r.intern_name("stone"), r.intern_name("oak_slab"))
        };
        w.set_block(IVec3::new(0, 1, 3), stone);
        w.set_block(IVec3::new(0, 2, 3), stone);
        w.set_block(IVec3::new(0, 1, 2), slab);
        let mut p = standing();
        (0..40).for_each(|_| p.tick(&w, Input { movement: Vec2::Y, ..Input::default() }));
        assert!((p.pos.y - 1.5).abs() < 1e-6, "stepped onto the slab, y={}", p.pos.y);
        assert!(p.pos.z > 2.0);
        let mut p = standing();
        p.teleport(DVec3::new(0.5, 1.0, -30.0));
        (0..200).for_each(|_| p.tick(&w, Input { movement: Vec2::NEG_Y, sneak: true, ..Input::default() }));
        assert!(p.on_ground && p.pos.y > 0.9);
    }
}
