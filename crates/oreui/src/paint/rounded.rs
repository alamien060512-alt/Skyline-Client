//! Rounded fills built from strips; classic menus keep them square.

use super::super::theme::{EDGE, Rgba};
use super::{Bounds, Canvas, PaintError};

impl Canvas<'_> {
    /// Fills `b` with corners of `radius` rem, stepped one layout unit at a time. The strips never
    /// overlap, so a translucent colour stays even.
    pub(crate) fn rounded(
        &mut self,
        b: Bounds,
        radius: f32,
        color: Rgba,
    ) -> Result<(), PaintError> {
        if self.appearance.is_classic() {
            return self.fill(b, color);
        }
        let radius = self
            .r(radius.max(0.0))
            .min((b[2] - b[0]) * 0.5)
            .min((b[3] - b[1]) * 0.5);
        let steps = radius.floor().max(0.0) as u32;
        if steps == 0 {
            return self.fill(b, color);
        }
        let step = radius / steps as f32;
        let strip = |index: u32| {
            let near = step * index as f32;
            let far = step * (index + 1) as f32;
            let rise = radius - (near + far) * 0.5;
            let inset = radius - (radius * radius - rise * rise).max(0.0).sqrt();
            (near, far, inset)
        };
        // Top to bottom, so the first node painted starts at the shape's top edge.
        for index in 0..steps {
            let (near, far, inset) = strip(index);
            self.fill([b[0] + inset, b[1] + near, b[2] - inset, b[1] + far], color)?;
        }
        self.fill([b[0], b[1] + radius, b[2], b[3] - radius], color)?;
        for index in (0..steps).rev() {
            let (near, far, inset) = strip(index);
            self.fill([b[0] + inset, b[3] - far, b[2] - inset, b[3] - near], color)?;
        }
        Ok(())
    }

    /// A rounded box of `fill` inside a one-texel `border`.
    pub(crate) fn rounded_box(
        &mut self,
        b: Bounds,
        radius: f32,
        border: Rgba,
        fill: Rgba,
    ) -> Result<(), PaintError> {
        let edge = self.r(EDGE);
        self.rounded(b, radius, border)?;
        self.rounded(
            [b[0] + edge, b[1] + edge, b[2] - edge, b[3] - edge],
            radius - EDGE,
            fill,
        )
    }
}
