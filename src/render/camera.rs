//! Camera matrices. Default rendering uses an infinite reversed-Z projection.

use crate::util::look_dir;
use glam::{DVec3, IVec3, Mat4, Vec3, Vec4};

#[derive(Clone, Copy, Debug)]
pub struct Camera {
    pub pos: DVec3,
    pub yaw: f32,
    pub pitch: f32,
    pub roll: f32,
    /// Vertical field of view in degrees.
    pub fov: f32,
}

pub const NEAR: f32 = 0.05;

impl Default for Camera {
    fn default() -> Self {
        Self { pos: DVec3::ZERO, yaw: 0.0, pitch: 0.0, roll: 0.0, fov: 70.0 }
    }
}

impl Camera {
    pub fn dir(&self) -> Vec3 {
        look_dir(self.yaw, self.pitch)
    }
    pub fn right(&self) -> Vec3 {
        look_dir(self.yaw + 90.0, 0.0)
    }
    pub fn up(&self) -> Vec3 {
        self.right().cross(self.dir())
    }

    /// Rotation only; geometry is submitted relative to the camera.
    pub fn view(&self) -> Mat4 {
        let (r, f) = (self.right(), self.dir());
        let u = r.cross(f);
        let m = Mat4::from_cols(Vec4::new(r.x, u.x, -f.x, 0.0), Vec4::new(r.y, u.y, -f.y, 0.0), Vec4::new(r.z, u.z, -f.z, 0.0), Vec4::W);
        Mat4::from_rotation_z(self.roll.to_radians()) * m
    }

    /// Infinite far plane, depth 1 at the near plane and 0 at infinity.
    pub fn projection(&self, aspect: f32) -> Mat4 {
        let f = 1.0 / (self.fov.to_radians() * 0.5).tan();
        Mat4::from_cols(Vec4::new(f / aspect, 0.0, 0.0, 0.0), Vec4::new(0.0, f, 0.0, 0.0), Vec4::new(0.0, 0.0, 0.0, -1.0), Vec4::new(0.0, 0.0, NEAR, 0.0))
    }

    /// OpenGL-convention projection (depth -1..1) for shader packs.
    pub fn projection_gl(&self, aspect: f32, near: f32, far: f32) -> Mat4 {
        let f = 1.0 / (self.fov.to_radians() * 0.5).tan();
        let d = near - far;
        Mat4::from_cols(
            Vec4::new(f / aspect, 0.0, 0.0, 0.0),
            Vec4::new(0.0, f, 0.0, 0.0),
            Vec4::new(0.0, 0.0, (far + near) / d, -1.0),
            Vec4::new(0.0, 0.0, 2.0 * far * near / d, 0.0),
        )
    }

    pub fn split_pos(&self) -> (IVec3, Vec3) {
        let i = self.pos.floor();
        (i.as_ivec3(), (self.pos - i).as_vec3())
    }
}

/// Left, right, bottom, top planes through the camera; a point is inside when `dot >= 0`.
pub fn side_planes(view_proj: Mat4) -> [Vec4; 4] {
    let r = |i| view_proj.row(i);
    [r(3) + r(0), r(3) - r(0), r(3) + r(1), r(3) - r(1)].map(|p| p / p.truncate().length())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn axes_and_depth() {
        let c = Camera::default(); // looks at +Z
        assert!((c.dir() - Vec3::Z).length() < 1e-6);
        assert!((c.up() - Vec3::Y).length() < 1e-6);
        let vp = c.projection(1.0) * c.view();
        let p = |v: Vec3| {
            let q = vp * v.extend(1.0);
            q.truncate() / q.w
        };
        assert!(p(Vec3::Z * 10.0).truncate().length() < 1e-6);
        assert!(p(Vec3::Z * 10.0).z > p(Vec3::Z * 1000.0).z && p(Vec3::Z * 1e6).z > 0.0);
        // Facing south, west (-X) is on the right-hand side of the screen.
        assert!(p(Vec3::new(-1.0, 0.0, 10.0)).x > 0.0 && p(Vec3::new(0.0, 1.0, 10.0)).y > 0.0);
        let planes = side_planes(vp);
        assert!(planes.iter().all(|q| q.dot(Vec3::Z.extend(1.0)) > 0.0));
        assert!(planes.iter().any(|q| q.dot((Vec3::X * 9.0).extend(1.0)) < 0.0));
    }
}
