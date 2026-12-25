//! Playback with scrubbing, variable speed, spectating and keyframed camera paths.

use super::recorder::{Header, Replay};
use crate::storage::paths::write_atomic;
use crate::util::wrap_degrees;
use crate::world::ClientWorld;
use crate::world::events::WorldEvent;
use glam::DVec3;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Keyframe {
    pub tick: f64,
    pub pos: DVec3,
    pub yaw: f32,
    pub pitch: f32,
    pub fov: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pose {
    pub pos: DVec3,
    pub yaw: f32,
    pub pitch: f32,
    pub fov: f32,
}

/// Keyframes ordered by time and interpolated with a time-aware Catmull-Rom spline.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct CameraPath {
    pub keys: Vec<Keyframe>,
}

impl CameraPath {
    /// Adds a keyframe, replacing one within a tick of it.
    pub fn insert(&mut self, k: Keyframe) {
        self.keys.retain(|o| (o.tick - k.tick).abs() >= 1.0);
        let at = self.keys.partition_point(|o| o.tick < k.tick);
        self.keys.insert(at, k);
    }

    pub fn range(&self) -> Option<(f64, f64)> {
        Some((self.keys.first()?.tick, self.keys.last()?.tick))
    }

    pub fn sample(&self, tick: f64) -> Option<Pose> {
        let first = self.keys.first()?;
        let last = self.keys.last()?;
        let pose = |k: &Keyframe| Pose { pos: k.pos, yaw: k.yaw, pitch: k.pitch, fov: k.fov };
        if tick <= first.tick {
            return Some(pose(first));
        }
        if tick >= last.tick {
            return Some(pose(last));
        }
        let i = self.keys.partition_point(|k| k.tick <= tick) - 1;
        let k = |j: isize| &self.keys[(i as isize + j).clamp(0, self.keys.len() as isize - 1) as usize];
        let (p0, p1, p2, p3) = (k(-1), k(0), k(1), k(2));
        let dt = p2.tick - p1.tick;
        let u = (tick - p1.tick) / dt;
        let (u2, u3) = (u * u, u * u * u);
        let (h00, h10, h01, h11) = (2.0 * u3 - 3.0 * u2 + 1.0, u3 - 2.0 * u2 + u, -2.0 * u3 + 3.0 * u2, u3 - u2);
        // Tangents use real time distances, so uneven keyframes do not overshoot.
        let spline = |f: &dyn Fn(&Keyframe) -> f64| {
            let (a, b, c, d) = (f(p0), f(p1), f(p2), f(p3));
            let m1 = if p2.tick > p0.tick { (c - a) / (p2.tick - p0.tick) * dt } else { 0.0 };
            let m2 = if p3.tick > p1.tick { (d - b) / (p3.tick - p1.tick) * dt } else { 0.0 };
            h00 * b + h10 * m1 + h01 * c + h11 * m2
        };
        // Yaw is unwrapped relative to p1 so the camera takes the short way round.
        let yaw = |q: &Keyframe| f64::from(p1.yaw + wrap_degrees(q.yaw - p1.yaw));
        Some(Pose {
            pos: DVec3::new(spline(&|q| q.pos.x), spline(&|q| q.pos.y), spline(&|q| q.pos.z)),
            yaw: wrap_degrees(spline(&yaw) as f32),
            pitch: (spline(&|q| q.pitch.into()) as f32).clamp(-90.0, 90.0),
            fov: (spline(&|q| q.fov.into()) as f32).clamp(5.0, 150.0),
        })
    }

    /// Polyline for the in-world preview.
    pub fn polyline(&self, per_segment: usize) -> Vec<DVec3> {
        self.keys
            .windows(2)
            .flat_map(|w| (0..=per_segment).map(move |i| w[0].tick + (w[1].tick - w[0].tick) * i as f64 / per_segment as f64))
            .filter_map(|t| self.sample(t).map(|p| p.pos))
            .collect()
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum CameraMode {
    Free,
    /// The recording player's own eyes.
    Recorded,
    Spectate(u64),
    Path,
}

pub struct Viewer {
    pub header: Header,
    pub path: PathBuf,
    events: Vec<(u32, WorldEvent)>,
    next: usize,
    /// Playhead in ticks; fractional between ticks.
    pub time: f64,
    applied: u32,
    pub playing: bool,
    pub speed: f64,
    pub mode: CameraMode,
    pub camera: CameraPath,
    recorded: Vec<Keyframe>,
}

pub const SPEEDS: std::ops::RangeInclusive<f64> = 0.1..=10.0;

impl Viewer {
    pub fn new(replay: Replay, path: PathBuf) -> Self {
        let recorded = replay
            .events
            .iter()
            .filter_map(|(t, e)| match e {
                WorldEvent::Camera { pos, yaw, pitch } => Some(Keyframe { tick: f64::from(*t), pos: *pos, yaw: *yaw, pitch: *pitch, fov: 70.0 }),
                _ => None,
            })
            .collect();
        let camera = std::fs::read(Self::camera_file(&path)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        Self { header: replay.header, path, events: replay.events, next: 0, time: 0.0, applied: 0, playing: true, speed: 1.0, mode: CameraMode::Recorded, camera, recorded }
    }

    pub fn camera_file(path: &Path) -> PathBuf {
        path.with_extension("camera.json")
    }
    pub fn save_camera(&self) -> anyhow::Result<()> {
        write_atomic(&Self::camera_file(&self.path), &serde_json::to_vec_pretty(&self.camera)?)?;
        Ok(())
    }

    pub fn duration(&self) -> f64 {
        f64::from(self.header.ticks)
    }

    /// Advances by wall time; the world gets every tick in between so interpolation stays smooth.
    pub fn advance(&mut self, dt: f64, world: &mut ClientWorld) -> Vec<(String, String)> {
        if !self.playing {
            return vec![];
        }
        let to = (self.time + dt * 20.0 * self.speed).min(self.duration());
        if to >= self.duration() {
            self.playing = false;
        }
        self.seek(to, world)
    }

    /// Moves the playhead. Going backwards replays from the start snapshot.
    pub fn seek(&mut self, to: f64, world: &mut ClientWorld) -> Vec<(String, String)> {
        let to = to.clamp(0.0, self.duration());
        let mut chat = Vec::new();
        let target = to.floor() as u32;
        if target < self.applied || self.next == 0 {
            self.next = 0;
            self.applied = 0;
            world.entities.clear();
            self.apply_tick(0, world, &mut chat);
            chat.clear();
        }
        while self.applied < target {
            self.applied += 1;
            world.tick();
            self.apply_tick(self.applied, world, &mut chat);
        }
        self.time = to;
        chat
    }

    fn apply_tick(&mut self, tick: u32, world: &mut ClientWorld, chat: &mut Vec<(String, String)>) {
        while let Some((t, e)) = self.events.get(self.next) {
            if *t > tick {
                break;
            }
            if let WorldEvent::Chat { sender, message } = e {
                chat.push((sender.clone(), message.clone()));
            }
            world.apply(e);
            self.next += 1;
        }
    }

    pub fn alpha(&self) -> f32 {
        self.time.fract() as f32
    }

    /// The camera for the current mode; `None` means the free camera is in charge.
    pub fn pose(&self, world: &ClientWorld) -> Option<Pose> {
        match self.mode {
            CameraMode::Free => None,
            CameraMode::Path => self.camera.sample(self.time),
            CameraMode::Spectate(id) => {
                let e = world.entities.get(&id)?;
                let h = f64::from(e.size().1) * 0.9;
                Some(Pose { pos: e.lerp_pos(self.alpha()) + DVec3::Y * h, yaw: e.state.head_yaw, pitch: e.state.pitch, fov: 70.0 })
            }
            CameraMode::Recorded => {
                let i = self.recorded.partition_point(|k| k.tick <= self.time);
                let a = self.recorded.get(i.saturating_sub(1))?;
                let b = self.recorded.get(i).unwrap_or(a);
                let t = if b.tick > a.tick { ((self.time - a.tick) / (b.tick - a.tick)).clamp(0.0, 1.0) } else { 0.0 };
                Some(Pose {
                    pos: a.pos.lerp(b.pos, t),
                    yaw: a.yaw + wrap_degrees(b.yaw - a.yaw) * t as f32,
                    pitch: a.pitch + (b.pitch - a.pitch) * t as f32,
                    fov: a.fov,
                })
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::replay::recorder::{load, tests::sample};
    use glam::IVec3;

    #[test]
    fn scrubbing_is_consistent() {
        let dir = tempfile::tempdir().unwrap();
        let p = sample(dir.path());
        let mut v = Viewer::new(load(&p).unwrap(), p);
        let mut w = ClientWorld::default();
        v.seek(75.5, &mut w);
        assert_eq!(w.entities[&7].state.pos.x, 75.0);
        assert_eq!(w.entities[&7].lerp_pos(v.alpha()).x, 74.5);
        assert_ne!(w.block(IVec3::new(1, 2, 3)), crate::world::block::BlockId::AIR);
        v.seek(20.0, &mut w);
        assert_eq!(w.entities[&7].state.pos.x, 20.0);
        assert_eq!(w.block(IVec3::new(1, 2, 3)), crate::world::block::BlockId::AIR);
        v.speed = 10.0;
        v.advance(60.0, &mut w);
        assert!(!v.playing && v.time == 100.0);
    }

    #[test]
    fn spline_hits_keys_and_wraps_yaw() {
        let k = |tick, x, yaw| Keyframe { tick, pos: DVec3::X * x, yaw, pitch: 0.0, fov: 70.0 };
        let mut c = CameraPath::default();
        for q in [k(40.0, 9.0, -170.0), k(0.0, 0.0, 160.0), k(20.0, 5.0, 175.0)] {
            c.insert(q);
        }
        for q in &c.keys {
            assert!((c.sample(q.tick).unwrap().pos - q.pos).length() < 1e-9);
        }
        let mid = c.sample(30.0).unwrap();
        assert!(mid.yaw.abs() > 170.0, "{}", mid.yaw); // passes through 180, not 0
        assert!(mid.pos.x > 5.0 && mid.pos.x < 9.0);
        assert_eq!(c.range(), Some((0.0, 40.0)));
        assert!(CameraPath::default().sample(1.0).is_none());
    }
}
