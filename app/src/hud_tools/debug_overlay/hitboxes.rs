//! Entity boxes with an eye-height ring and a look ray, as Java's F3+B draws them.

use std::sync::Arc;

use mod_render::{LinePattern, Primitives, Rgba, Ribbon, geometry::ModVertex};

use super::{DebugContext, spatial};

const RANGE_BLOCKS: f32 = 64.0;
const MAX_ACTORS: usize = 256;
const LINE_WIDTH: f32 = 1.5;
const LOOK_BLOCKS: f32 = 2.0;
const BOX: Rgba = [1.0, 1.0, 1.0, 1.0];
const EYE: Rgba = [1.0, 0.0, 0.0, 1.0];
const LOOK: Rgba = [0.0, 0.0, 1.0, 1.0];
/// Eyes as a share of the box height: a standing player's 1.62 of 1.8 blocks, and Java's default
/// for other entities. Only this drawing uses them.
const PLAYER_EYE_SHARE: f32 = 1.62 / 1.8;
const DEFAULT_EYE_SHARE: f32 = 0.85;

/// The boxes of actors near the player. Invisible actors stay hidden, so the boxes reveal nobody
/// the game hides.
pub(super) fn vertices(context: &DebugContext) -> Arc<[ModVertex]> {
    let Some((feet, _, _)) = spatial::player_origins(&context.frame, context.view.as_deref())
    else {
        return Arc::default();
    };
    let Some(stream) = context.client_world.stream() else {
        return Arc::default();
    };
    let near =
        |position: [f32; 3]| feet.distance_squared(position.into()) <= RANGE_BLOCKS * RANGE_BLOCKS;
    let mut ribbons = Vec::new();
    for (actor, (min, max)) in stream
        .authority()
        .remote_actors()
        .filter(|actor| near(actor.position) && !actor.is_invisible())
        .filter_map(|actor| Some((actor, actor.bounding_box()?)))
        .take(MAX_ACTORS)
    {
        let eye_share = match actor.kind {
            protocol::ActorKind::Player { .. } => PLAYER_EYE_SHARE,
            protocol::ActorKind::Entity { .. } => DEFAULT_EYE_SHARE,
        };
        append(
            &mut ribbons,
            min,
            max,
            eye_share,
            actor.head_yaw,
            actor.pitch,
        );
    }
    mod_render::geometry::build(&Primitives {
        ribbons,
        ..Default::default()
    })
    .into()
}

/// Adds one actor's lines; angles are in degrees, yaw 0 facing +Z.
fn append(
    ribbons: &mut Vec<Ribbon>,
    min: [f32; 3],
    max: [f32; 3],
    eye_share: f32,
    yaw: f32,
    pitch: f32,
) {
    let mut line = |points: Vec<[f32; 3]>, color| {
        ribbons.push(Ribbon {
            pattern: LinePattern::Solid,
            taper: false,
            points,
            width: LINE_WIDTH,
            color,
        });
    };
    let corners = |y| {
        [
            [min[0], y, min[2]],
            [max[0], y, min[2]],
            [max[0], y, max[2]],
            [min[0], y, max[2]],
        ]
    };
    let eye_y = min[1] + (max[1] - min[1]) * eye_share;
    for (y, color) in [(min[1], BOX), (max[1], BOX), (eye_y, EYE)] {
        let ring = corners(y);
        for (index, corner) in ring.into_iter().enumerate() {
            line(vec![corner, ring[(index + 1) % ring.len()]], color);
        }
    }
    for (low, high) in corners(min[1]).into_iter().zip(corners(max[1])) {
        line(vec![low, high], BOX);
    }
    let eye = [(min[0] + max[0]) / 2.0, eye_y, (min[2] + max[2]) / 2.0];
    let (yaw_sin, yaw_cos) = yaw.to_radians().sin_cos();
    let (pitch_sin, pitch_cos) = pitch.to_radians().sin_cos();
    let direction = [-yaw_sin * pitch_cos, -pitch_sin, yaw_cos * pitch_cos];
    let end = std::array::from_fn(|axis| eye[axis] + direction[axis] * LOOK_BLOCKS);
    line(vec![eye, end], LOOK);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_box_has_edges_an_eye_ring_and_a_look_ray() {
        let mut ribbons = Vec::new();
        append(&mut ribbons, [0.0; 3], [1.0, 2.0, 1.0], 0.5, -90.0, 0.0);
        let count = |color| ribbons.iter().filter(|line| line.color == color).count();
        assert_eq!((count(BOX), count(EYE), count(LOOK)), (12, 4, 1));
        let look = &ribbons.last().unwrap().points;
        assert_eq!(look[0], [0.5, 1.0, 0.5]);
        // Yaw -90 looks east.
        assert!((look[1][0] - (0.5 + LOOK_BLOCKS)).abs() < 1e-5, "{look:?}");
        assert!((look[1][2] - 0.5).abs() < 1e-5, "{look:?}");
    }
}
