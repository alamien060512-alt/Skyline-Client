//! A mod's colour for the sky.

use super::{AtmosphereFrame, CameraMedium, bounded_level, celestial, mix3};
use bevy::math::Vec4;

impl AtmosphereFrame {
    /// Turns the sky, its horizon and air's distance fog towards a gamma `rgb` by `strength`,
    /// each at its own brightness.
    #[must_use]
    pub fn with_sky_tint(mut self, [r, g, b, strength]: [f32; 4]) -> Self {
        let color = celestial::rgb_to_linear([r, g, b]);
        let brightest = |rgb: [f32; 3]| rgb.into_iter().fold(0.0, f32::max);
        let full = brightest(color).max(f32::EPSILON);
        let in_air = self.camera_medium() == CameraMedium::Air;
        for (record, tinted) in [
            (&mut self.sky_zenith_rain, true),
            (&mut self.sky_horizon_thunder, true),
            (&mut self.fog_color_start, in_air),
        ] {
            if tinted {
                let native = [record.x, record.y, record.z];
                let target = color.map(|channel| channel / full * brightest(native));
                let [x, y, z] = mix3(native, target, bounded_level(strength));
                *record = Vec4::new(x, y, z, record.w);
            }
        }
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sky_tint_changes_the_hue_and_keeps_the_brightness() {
        let brightest = |rgb: [f32; 3]| rgb.into_iter().fold(0.0, f32::max);
        for time in [6_000.0, 18_000.0] {
            let frame = AtmosphereFrame::from_bedrock_time(time, 0.0, 0.0);
            assert_eq!(frame.with_sky_tint([1.0, 0.0, 0.0, 0.0]), frame);
            let red = frame.with_sky_tint([0.5, 0.0, 0.0, 1.0]);
            for (native, tinted) in [
                (frame.sky_zenith(), red.sky_zenith()),
                (frame.sky_horizon(), red.sky_horizon()),
                (frame.fog_color(), red.fog_color()),
            ] {
                assert!((tinted[0] - brightest(native)).abs() < 1e-6);
                assert_eq!([tinted[1], tinted[2]], [0.0; 2]);
            }
            assert_eq!(red.fog_start(), frame.fog_start());
            assert_eq!(red.thunder_level(), frame.thunder_level());
        }
    }
}
