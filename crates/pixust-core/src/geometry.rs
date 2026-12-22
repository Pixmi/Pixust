//! Turns annotations into drawing primitives. Both the GPUI preview and the
//! tiny-skia export draw from these, so they always agree.

use std::borrow::Cow;

use crate::model::{Annotation, Pt, Shape, ShapeKind, Stroke};

/// A drawing primitive. Freehand strokes borrow their points (no copy per
/// frame or per export); shapes own the few points they generate.
#[derive(Clone, Debug, PartialEq)]
pub enum Prim<'a> {
    /// A stroked polyline with round caps and joins. A single point is a dot.
    Polyline { points: Cow<'a, [Pt]>, width: f32, closed: bool },
    /// A filled polygon.
    Polygon { points: Cow<'a, [Pt]> },
}

const ELLIPSE_SEGMENTS: usize = 72;

pub fn prims(a: &Annotation) -> Vec<Prim<'_>> {
    match a {
        Annotation::Stroke(s) => vec![stroke_prim(s)],
        Annotation::Shape(s) => shape_prims(s),
    }
}

pub fn stroke_prim(s: &Stroke) -> Prim<'_> {
    Prim::Polyline { points: Cow::Borrowed(&s.points), width: s.width, closed: false }
}

pub fn shape_prims(s: &Shape) -> Vec<Prim<'static>> {
    let (a, b, w) = (s.a, s.b, s.width);
    let line = |points: Vec<Pt>, closed: bool| Prim::Polyline { points: points.into(), width: w, closed };
    match s.kind {
        ShapeKind::Line => vec![line(vec![a, b], false)],
        ShapeKind::Rect => vec![line(vec![a, Pt::new(b.x, a.y), b, Pt::new(a.x, b.y)], true)],
        ShapeKind::Ellipse => {
            let (cx, cy) = ((a.x + b.x) / 2.0, (a.y + b.y) / 2.0);
            let (rx, ry) = ((b.x - a.x).abs() / 2.0, (b.y - a.y).abs() / 2.0);
            let points = (0..ELLIPSE_SEGMENTS)
                .map(|i| {
                    let t = i as f32 / ELLIPSE_SEGMENTS as f32 * std::f32::consts::TAU;
                    Pt::new(cx + rx * t.cos(), cy + ry * t.sin())
                })
                .collect();
            vec![line(points, true)]
        }
        ShapeKind::Arrow => arrow(a, b, w),
    }
}

/// Shaft plus a filled head. The shaft stops inside the head so its round
/// cap never pokes out of the tip.
fn arrow(a: Pt, b: Pt, w: f32) -> Vec<Prim<'static>> {
    let (dx, dy) = (b.x - a.x, b.y - a.y);
    let len = (dx * dx + dy * dy).sqrt();
    if len < 0.5 {
        return vec![Prim::Polyline { points: vec![a].into(), width: w, closed: false }];
    }
    let (ux, uy) = (dx / len, dy / len);
    let head_len = (w * 4.0 + 6.0).min(len * 0.6);
    let head_half = head_len * 0.55;
    let base = Pt::new(b.x - ux * head_len, b.y - uy * head_len);
    let left = Pt::new(base.x - uy * head_half, base.y + ux * head_half);
    let right = Pt::new(base.x + uy * head_half, base.y - ux * head_half);
    let shaft_end = Pt::new(b.x - ux * head_len * 0.7, b.y - uy * head_len * 0.7);
    vec![
        Prim::Polyline { points: vec![a, shaft_end].into(), width: w, closed: false },
        Prim::Polygon { points: vec![b, left, right].into() },
    ]
}
