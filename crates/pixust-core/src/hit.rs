//! Finding the annotation under a point, and its extent.

use crate::{
    geometry::{Prim, prims},
    model::{Annotation, Pt},
};

/// Distance from `p` to the segment `a`–`b`.
pub(crate) fn segment_distance(p: Pt, a: Pt, b: Pt) -> f32 {
    let (dx, dy) = (b.x - a.x, b.y - a.y);
    let len2 = dx * dx + dy * dy;
    let t = if len2 > 0.0 { (((p.x - a.x) * dx + (p.y - a.y) * dy) / len2).clamp(0.0, 1.0) } else { 0.0 };
    (p.x - a.x - t * dx).hypot(p.y - a.y - t * dy)
}

fn in_polygon(p: Pt, v: &[Pt]) -> bool {
    let mut inside = false;
    for (i, a) in v.iter().enumerate() {
        let b = v[(i + 1) % v.len()];
        if (a.y > p.y) != (b.y > p.y) && p.x < (b.x - a.x) * (p.y - a.y) / (b.y - a.y) + a.x {
            inside = !inside;
        }
    }
    inside
}

/// Whether `p` is on the ink, within `tolerance` image pixels. The inside of
/// an outlined shape does not count.
pub fn hit(a: &Annotation, p: Pt, tolerance: f32) -> bool {
    prims(a).iter().any(|prim| match prim {
        Prim::Polyline { points, width, closed } => {
            let reach = width / 2.0 + tolerance;
            let near = |a: Pt, b: Pt| segment_distance(p, a, b) <= reach;
            match points.len() {
                0 => false,
                1 => near(points[0], points[0]),
                n => points.windows(2).any(|w| near(w[0], w[1])) || (*closed && near(points[n - 1], points[0])),
            }
        }
        Prim::Polygon { points } => in_polygon(p, points),
    })
}

/// Corners of the box around the ink.
pub fn extent(a: &Annotation) -> Option<(Pt, Pt)> {
    let (mut lo, mut hi) = (Pt::new(f32::MAX, f32::MAX), Pt::new(f32::MIN, f32::MIN));
    for prim in prims(a) {
        let (points, pad) = match &prim {
            Prim::Polyline { points, width, .. } => (points, width / 2.0),
            Prim::Polygon { points } => (points, 0.0),
        };
        for p in points.iter() {
            lo = Pt::new(lo.x.min(p.x - pad), lo.y.min(p.y - pad));
            hi = Pt::new(hi.x.max(p.x + pad), hi.y.max(p.y + pad));
        }
    }
    (lo.x <= hi.x).then_some((lo, hi))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Rgba, Shape, ShapeKind, Tool};

    #[test]
    fn outline_only() {
        let a = Annotation::Shape(Shape {
            kind: ShapeKind::Rect,
            tool: Tool::Pencil,
            color: Rgba::rgb(0),
            width: 4.0,
            a: Pt::new(0.0, 0.0),
            b: Pt::new(100.0, 50.0),
        });
        assert!(hit(&a, Pt::new(50.0, 3.0), 2.0));
        assert!(hit(&a, Pt::new(0.0, 25.0), 0.0), "the closing edge counts");
        assert!(!hit(&a, Pt::new(50.0, 25.0), 2.0));
        assert_eq!(extent(&a), Some((Pt::new(-2.0, -2.0), Pt::new(102.0, 52.0))));
    }
}
