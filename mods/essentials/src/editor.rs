//! Moving and resizing widgets with the pointer while the HUD editor is open.

use crate::modules::Place;

/// How close an edge or centre line pulls a dragged widget, in GUI units.
const SNAP: f32 = 4.0;
/// The gap widgets keep from the screen's edges when snapped to them.
pub const MARGIN: f32 = 4.0;
/// Scale change for each wheel notch.
const SCALE_STEP: f32 = 0.05;

/// A drawn widget, in GUI units from the screen's top left.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub at: [f32; 2],
    pub size: [f32; 2],
}

impl Rect {
    fn contains(&self, point: [f32; 2]) -> bool {
        (0..2).all(|axis| {
            point[axis] >= self.at[axis] && point[axis] < self.at[axis] + self.size[axis]
        })
    }
}

/// Pointer state for one frame.
#[derive(Clone, Copy, Debug, Default)]
pub struct Pointer {
    pub at: [f32; 2],
    pub pressed: bool,
    pub held: bool,
    pub wheel: f32,
}

/// What the pointer asks for this frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Edit {
    Move(usize, Place),
    /// A signed scale change.
    Scale(usize, f32),
}

/// The widget being dragged, and the lines it is snapped to.
#[derive(Debug, Default)]
pub struct Editor {
    drag: Option<(usize, [f32; 2])>,
    /// The vertical and horizontal line drawn through the screen while snapped to it.
    pub guides: [Option<f32>; 2],
}

/// Fraction of the screen, and of the widget, an anchor third measures from.
fn fraction(anchor: u8) -> f32 {
    f32::from(anchor) / 2.0
}

/// Where a widget of `size` lies on `screen`, kept fully visible where it fits.
pub fn position(place: Place, size: [f32; 2], screen: [f32; 2]) -> [f32; 2] {
    [0, 1].map(|axis| {
        let part = fraction(place.anchor[axis]);
        let at = screen[axis] * part + place.offset[axis] - size[axis] * part;
        at.clamp(0.0, (screen[axis] - size[axis]).max(0.0))
    })
}

/// The place that keeps `rect` where it is, measured from the screen third its centre is in, so
/// it stays put when the window or the widget's own size changes.
pub fn place(rect: Rect, screen: [f32; 2]) -> Place {
    let anchor = [0, 1].map(|axis| {
        let centre = rect.at[axis] + rect.size[axis] / 2.0;
        (centre * 3.0 / screen[axis].max(1.0)).clamp(0.0, 2.0) as u8
    });
    Place {
        anchor,
        offset: [0, 1].map(|axis| {
            let part = fraction(anchor[axis]);
            rect.at[axis] + rect.size[axis] * part - screen[axis] * part
        }),
    }
}

impl Editor {
    /// Advances one frame. `boxes` are the drawn widgets in drawing order.
    pub fn update(
        &mut self,
        pointer: Pointer,
        boxes: &[(usize, Rect)],
        screen: [f32; 2],
    ) -> Option<Edit> {
        self.guides = [None; 2];
        let under = || {
            boxes
                .iter()
                .rev()
                .find(|(_, rect)| rect.contains(pointer.at))
        };
        if pointer.pressed {
            self.drag = under().map(|(module, rect)| {
                (*module, [0, 1].map(|axis| pointer.at[axis] - rect.at[axis]))
            });
        }
        if !pointer.held {
            self.drag = None;
        }
        if let Some((module, grab)) = self.drag {
            let size = boxes.iter().find(|(index, _)| *index == module)?.1.size;
            let mut rect = Rect {
                at: [0, 1].map(|axis| {
                    (pointer.at[axis] - grab[axis]).clamp(0.0, (screen[axis] - size[axis]).max(0.0))
                }),
                size,
            };
            for axis in 0..2 {
                self.snap(axis, module, &mut rect, boxes, screen);
            }
            return Some(Edit::Move(module, place(rect, screen)));
        }
        if pointer.wheel != 0.0
            && let Some((module, _)) = under()
        {
            return Some(Edit::Scale(*module, pointer.wheel.signum() * SCALE_STEP));
        }
        None
    }

    /// Pulls one axis of `rect` onto the nearest screen or widget line within reach.
    fn snap(
        &mut self,
        axis: usize,
        module: usize,
        rect: &mut Rect,
        boxes: &[(usize, Rect)],
        screen: [f32; 2],
    ) {
        let (size, end) = (rect.size[axis], screen[axis]);
        // Each candidate is the widget's new position and the line that explains it.
        let mut candidates = vec![
            (MARGIN, MARGIN),
            ((end - size) / 2.0, end / 2.0),
            (end - MARGIN - size, end - MARGIN),
        ];
        for (_, other) in boxes.iter().filter(|(index, _)| *index != module) {
            let (start, stop) = (other.at[axis], other.at[axis] + other.size[axis]);
            candidates.extend([(start, start), (stop - size, stop), (stop, stop)]);
        }
        let distance = |candidate: &(f32, f32)| (candidate.0 - rect.at[axis]).abs();
        if let Some((at, line)) = candidates
            .into_iter()
            .filter(|candidate| distance(candidate) <= SNAP)
            .min_by(|left, right| distance(left).total_cmp(&distance(right)))
        {
            rect.at[axis] = at;
            self.guides[axis] = Some(line);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCREEN: [f32; 2] = [640.0, 360.0];

    fn rect(x: f32, y: f32) -> Rect {
        Rect {
            at: [x, y],
            size: [40.0, 20.0],
        }
    }

    fn pointer(x: f32, y: f32, pressed: bool) -> Pointer {
        Pointer {
            at: [x, y],
            pressed,
            held: true,
            wheel: 0.0,
        }
    }

    #[test]
    fn places_and_positions_are_inverse_in_every_third() {
        for (x, y) in [(10.0, 9.0), (290.0, 170.0), (590.0, 330.0), (10.0, 330.0)] {
            let place = place(rect(x, y), SCREEN);
            assert_eq!(position(place, [40.0, 20.0], SCREEN), [x, y]);
        }
        let corner = place(rect(596.0, 336.0), SCREEN);
        assert_eq!(corner.offset, [-4.0, -4.0]);
        assert_eq!(
            position(corner, [80.0, 20.0], [1000.0, 500.0]),
            [916.0, 476.0]
        );
        assert_eq!(position(corner, [2000.0, 20.0], SCREEN)[0], 0.0);
    }

    #[test]
    fn dragging_keeps_the_grab_point_and_ends_on_release() {
        let mut editor = Editor::default();
        let boxes = [(3, rect(100.0, 100.0))];
        assert_eq!(editor.update(pointer(5.0, 5.0, true), &boxes, SCREEN), None);
        editor.update(pointer(110.0, 105.0, true), &boxes, SCREEN);
        let moved = editor.update(pointer(160.0, 135.0, false), &boxes, SCREEN);
        assert_eq!(
            moved,
            Some(Edit::Move(3, place(rect(150.0, 130.0), SCREEN)))
        );
        assert_eq!(editor.guides, [None; 2]);
        let released = Pointer {
            held: false,
            ..pointer(200.0, 200.0, false)
        };
        assert_eq!(editor.update(released, &boxes, SCREEN), None);
    }

    #[test]
    fn dragging_snaps_to_the_screen_and_to_other_widgets() {
        let mut editor = Editor::default();
        let boxes = [(3, rect(100.0, 100.0)), (4, rect(200.0, 240.0))];
        editor.update(pointer(100.0, 100.0, true), &boxes, SCREEN);
        let Some(Edit::Move(3, to)) = editor.update(pointer(302.0, 2.0, false), &boxes, SCREEN)
        else {
            panic!("the widget moves");
        };
        assert_eq!(position(to, [40.0, 20.0], SCREEN), [300.0, MARGIN]);
        assert_eq!(editor.guides, [Some(320.0), Some(MARGIN)]);
        let Some(Edit::Move(3, to)) = editor.update(pointer(202.0, 258.0, false), &boxes, SCREEN)
        else {
            panic!("the widget moves");
        };
        assert_eq!(position(to, [40.0, 20.0], SCREEN), [200.0, 260.0]);
    }

    #[test]
    fn the_wheel_scales_the_topmost_widget_under_the_pointer() {
        let mut editor = Editor::default();
        let boxes = [(3, rect(100.0, 100.0)), (4, rect(110.0, 100.0))];
        let wheel = Pointer {
            at: [115.0, 105.0],
            wheel: -2.0,
            ..Default::default()
        };
        assert_eq!(
            editor.update(wheel, &boxes, SCREEN),
            Some(Edit::Scale(4, -SCALE_STEP))
        );
    }
}
