//! Geometry and color of the block outline.

/// How far the outline stands off the block, so it does not fight its faces.
const STAND_OFF: f32 = 0.002;
/// Seconds a rainbow takes to come back to its first color.
const RAINBOW_SECONDS: f64 = 4.0;

/// The twelve edges of a block-local box at `block`, as four lines around it and two loops.
pub fn edges(block: [i32; 3], bounds: [f64; 6]) -> Vec<Vec<[f32; 3]>> {
    let corner = |x: usize, y: usize, z: usize| {
        let mut at = [0.0; 3];
        for (axis, end) in [x, y, z].into_iter().enumerate() {
            let side = bounds[axis + 3 * end] as f32;
            let out = if end == 1 { STAND_OFF } else { -STAND_OFF };
            at[axis] = block[axis] as f32 + side + out;
        }
        at
    };
    let ring = |y: usize| {
        [(0, 0), (1, 0), (1, 1), (0, 1), (0, 0)]
            .map(|(x, z)| corner(x, y, z))
            .to_vec()
    };
    let mut lines = vec![ring(0), ring(1)];
    lines.extend(
        [(0, 0), (1, 0), (1, 1), (0, 1)].map(|(x, z)| vec![corner(x, 0, z), corner(x, 1, z)]),
    );
    lines
}

/// The rainbow's color at `now` seconds.
pub fn rainbow(now: f64) -> [f32; 3] {
    let hue = (now / RAINBOW_SECONDS).rem_euclid(1.0) as f32 * 6.0;
    [0.0, 4.0, 2.0].map(|shift| {
        let distance = ((hue + shift) % 6.0 - 3.0).abs();
        (distance - 1.0).clamp(0.0, 1.0)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_slab_is_outlined_just_outside_its_faces() {
        let lines = edges([10, -5, 3], [0.0, 0.0, 0.0, 1.0, 0.5, 1.0]);
        assert_eq!(lines.iter().map(|line| line.len() - 1).sum::<usize>(), 12);
        let points: Vec<_> = lines.into_iter().flatten().collect();
        let range = |axis: usize| {
            points.iter().fold((f32::MAX, f32::MIN), |(low, high), at| {
                (low.min(at[axis]), high.max(at[axis]))
            })
        };
        assert_eq!(range(0), (10.0 - STAND_OFF, 11.0 + STAND_OFF));
        assert_eq!(range(1), (-5.0 - STAND_OFF, -4.5 + STAND_OFF));
    }

    #[test]
    fn the_rainbow_starts_red_and_comes_back() {
        assert_eq!(rainbow(0.0), [1.0, 0.0, 0.0]);
        assert_eq!(rainbow(RAINBOW_SECONDS), [1.0, 0.0, 0.0]);
        assert_eq!(rainbow(RAINBOW_SECONDS / 3.0), [0.0, 1.0, 0.0]);
    }
}
