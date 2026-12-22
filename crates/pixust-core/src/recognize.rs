//! Recognising a line, rectangle, ellipse or arrow in a freehand stroke.
//!
//! Deliberately strict: turning handwriting into shapes is worse than leaving
//! a sloppy rectangle as it was drawn. Anything doubtful returns `None`.

use std::f32::consts::{FRAC_PI_2, PI, TAU};

use crate::{
    hit::segment_distance,
    model::{Pt, Shape, ShapeKind, Stroke, Tool},
};

/// Smallest size, in screen pixels, that is taken for a shape. Letters and
/// tick marks are smaller.
const MIN_LINE: f32 = 48.0;
const MIN_BOX: f32 = 32.0;

/// Points the stroke is resampled to.
const SAMPLES: usize = 96;

fn dist(a: Pt, b: Pt) -> f32 {
    (a.x - b.x).hypot(a.y - b.y)
}

fn path_length(p: &[Pt]) -> f32 {
    p.windows(2).map(|w| dist(w[0], w[1])).sum()
}

/// `n` points evenly spaced along the path: drawing speed no longer matters.
fn resample(points: &[Pt], n: usize) -> Vec<Pt> {
    let step = path_length(points) / (n - 1) as f32;
    let mut out = vec![points[0]];
    let mut travelled = 0.0;
    for w in points.windows(2) {
        let d = dist(w[0], w[1]);
        while d > 0.0 && out.len() < n - 1 && travelled + d >= step * out.len() as f32 {
            let t = (step * out.len() as f32 - travelled) / d;
            out.push(Pt::new(w[0].x + (w[1].x - w[0].x) * t, w[0].y + (w[1].y - w[0].y) * t));
        }
        travelled += d;
    }
    out.push(points[points.len() - 1]);
    out
}

/// Average each point with its neighbours: a trembling hand must not count as
/// extra length. The ends stay where they are.
fn smooth(p: &[Pt]) -> Vec<Pt> {
    (0..p.len())
        .map(|i| {
            let r = 2.min(i).min(p.len() - 1 - i);
            let n = (2 * r + 1) as f32;
            let (x, y) = p[i - r..=i + r].iter().fold((0.0, 0.0), |(x, y), q| (x + q.x, y + q.y));
            Pt::new(x / n, y / n)
        })
        .collect()
}

/// The shape a stroke was meant to be, if it is clear. `zoom` is the zoom it
/// was drawn at (sizes are judged as the user saw them).
pub fn recognize(s: &Stroke, zoom: f32) -> Option<Shape> {
    if s.points.len() < 3 || path_length(&s.points) * zoom < MIN_LINE {
        return None;
    }
    let p = smooth(&resample(&s.points, SAMPLES));
    let (kind, a, b) = line(&p, zoom)
        // A highlighter arrow's head would cover its own shaft twice.
        .or_else(|| if s.tool == Tool::Pencil { arrow(&p, zoom) } else { None })
        .or_else(|| closed(&p, zoom))?;
    Some(Shape { kind, tool: s.tool, color: s.color, width: s.width, a, b })
}

/// Largest distance of the points from the chord between the first and last,
/// relative to its length.
fn bend(p: &[Pt]) -> f32 {
    let (a, b) = (p[0], p[p.len() - 1]);
    p.iter().map(|&q| segment_distance(q, a, b)).fold(0.0, f32::max) / dist(a, b).max(1e-3)
}

/// Make a nearly horizontal or vertical end exactly so.
fn snap_axis(a: Pt, b: Pt) -> Pt {
    let (dx, dy) = ((b.x - a.x).abs(), (b.y - a.y).abs());
    let tan4 = 0.07;
    if dy < dx * tan4 {
        Pt::new(b.x, a.y)
    } else if dx < dy * tan4 {
        Pt::new(a.x, b.y)
    } else {
        b
    }
}

fn line(p: &[Pt], zoom: f32) -> Option<(ShapeKind, Pt, Pt)> {
    let (a, b) = (p[0], p[p.len() - 1]);
    let chord = dist(a, b);
    (chord * zoom >= MIN_LINE && bend(p) < 0.05 && path_length(p) < chord * 1.08)
        .then(|| (ShapeKind::Line, a, snap_axis(a, b)))
}

/// A straight shaft whose far end folds back to both sides.
fn arrow(p: &[Pt], zoom: f32) -> Option<(ShapeKind, Pt, Pt)> {
    let a = p[0];
    // The pen may come back to the tip while drawing the head: take the first visit.
    let far = p.iter().map(|&q| dist(a, q)).fold(0.0, f32::max);
    let mut tip = p.iter().position(|&q| dist(a, q) >= far * 0.95)?;
    while tip + 1 < p.len() && dist(a, p[tip + 1]) > dist(a, p[tip]) {
        tip += 1;
    }
    let (b, len) = (p[tip], dist(a, p[tip]));
    let (shaft, head) = (&p[..=tip], &p[tip..]);
    if len * zoom < MIN_LINE || head.len() < 4 || shaft.len() < 8 || bend(shaft) > 0.08 {
        return None;
    }
    if path_length(shaft) > len * 1.12 {
        return None;
    }
    let (ux, uy) = ((b.x - a.x) / len, (b.y - a.y) / len);
    let (mut left, mut right, mut back) = (0f32, 0f32, 0f32);
    for q in head {
        let (dx, dy) = (q.x - b.x, q.y - b.y);
        let side = ux * dy - uy * dx;
        left = left.max(side);
        right = right.max(-side);
        back = back.max(-(ux * dx + uy * dy));
    }
    let balanced = left.min(right) > left.max(right) * 0.3;
    (balanced && left.min(right) > len * 0.04 && back > len * 0.05 && back < len * 0.5 && left.max(right) < len * 0.5)
        .then(|| (ShapeKind::Arrow, a, snap_axis(a, b)))
}

/// The loop without the tails of an end that crosses or overshoots the start:
/// cut where the first and last quarter come closest.
fn trim_overlap(p: &[Pt]) -> &[Pt] {
    let q = p.len() / 4;
    let (mut best, mut cut) = (f32::MAX, (0, p.len() - 1));
    for i in 0..q {
        for j in p.len() - q..p.len() {
            let d = dist(p[i], p[j]);
            if d < best {
                (best, cut) = (d, (i, j));
            }
        }
    }
    &p[cut.0..=cut.1]
}

fn closed(p: &[Pt], zoom: f32) -> Option<(ShapeKind, Pt, Pt)> {
    let p = trim_overlap(p);
    let lo = p.iter().fold(Pt::new(f32::MAX, f32::MAX), |m, q| Pt::new(m.x.min(q.x), m.y.min(q.y)));
    let hi = p.iter().fold(Pt::new(f32::MIN, f32::MIN), |m, q| Pt::new(m.x.max(q.x), m.y.max(q.y)));
    let (w, h) = (hi.x - lo.x, hi.y - lo.y);
    if w.min(h) * zoom < MIN_BOX || dist(p[0], p[p.len() - 1]) > w.hypot(h) * 0.22 {
        return None;
    }
    // Once around, in one direction. Scribbles, spirals and figure eights are not.
    if !(0.8..1.25).contains(&(turning(p).abs() / TAU)) {
        return None;
    }
    let (cx, cy, rx, ry) = ((lo.x + hi.x) / 2.0, (lo.y + hi.y) / 2.0, w / 2.0, h / 2.0);
    let n = p.len() as f32;
    let off_ellipse = p.iter().map(|q| (((q.x - cx) / rx).hypot((q.y - cy) / ry) - 1.0).abs()).sum::<f32>() / n;
    let off_rect = p
        .iter()
        .map(|q| {
            // Relative to the half-size, so long thin boxes are judged fairly.
            let (dx, dy) = ((q.x - lo.x).min(hi.x - q.x) / rx, (q.y - lo.y).min(hi.y - q.y) / ry);
            dx.min(dy)
        })
        .sum::<f32>()
        / n;
    let kind = match (off_ellipse < 0.085, off_rect < 0.07) {
        (true, true) if off_rect < off_ellipse => ShapeKind::Rect,
        (true, _) => ShapeKind::Ellipse,
        (_, true) => ShapeKind::Rect,
        _ => return None,
    };
    // Nearly as wide as high: a square or a circle.
    let (rx, ry) = if (rx - ry).abs() < rx.max(ry) * 0.08 { ((rx + ry) / 2.0, (rx + ry) / 2.0) } else { (rx, ry) };
    Some((kind, Pt::new(cx - rx, cy - ry), Pt::new(cx + rx, cy + ry)))
}

/// Total change of direction, in radians, around the closed path. Measured
/// on a 16-sided outline, so a shaky hand averages out.
fn turning(p: &[Pt]) -> f32 {
    const SIDES: usize = 16;
    let mut ring = p.to_vec();
    ring.push(p[0]);
    let coarse = resample(&ring, SIDES + 1);
    let n = SIDES;
    let heading = |i: usize| {
        let (a, b) = (coarse[i % n], coarse[(i + 1) % n]);
        (dist(a, b) > 1e-3).then(|| (b.y - a.y).atan2(b.x - a.x))
    };
    let headings: Vec<f32> = (0..n).filter_map(heading).collect();
    (0..headings.len())
        .map(|i| {
            let d = headings[(i + 1) % headings.len()] - headings[i];
            (d + PI).rem_euclid(TAU) - PI
        })
        // A reversal is a fold, not part of going around.
        .filter(|d| d.abs() < FRAC_PI_2 * 1.8)
        .sum()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Rgba;

    /// Deterministic hand tremor.
    struct Hand(u32);

    impl Hand {
        fn jitter(&mut self, amount: f32) -> f32 {
            self.0 = self.0.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            ((self.0 >> 16) as f32 / 65535.0 - 0.5) * 2.0 * amount
        }

        /// A polyline through `v`, drawn with tremor.
        fn draw(&mut self, v: &[(f32, f32)], tremor: f32) -> Vec<Pt> {
            let mut out = Vec::new();
            for w in v.windows(2) {
                let n = ((w[1].0 - w[0].0).hypot(w[1].1 - w[0].1) / 4.0).max(1.0) as usize;
                for i in 0..n {
                    let t = i as f32 / n as f32;
                    out.push(Pt::new(
                        w[0].0 + (w[1].0 - w[0].0) * t + self.jitter(tremor),
                        w[0].1 + (w[1].1 - w[0].1) * t + self.jitter(tremor),
                    ));
                }
            }
            let l = v[v.len() - 1];
            out.push(Pt::new(l.0, l.1));
            out
        }
    }

    fn kind_at(points: Vec<Pt>, tool: Tool, zoom: f32) -> Option<ShapeKind> {
        recognize(&Stroke { tool, color: Rgba::rgb(0), width: 4.0, points }, zoom).map(|s| s.kind)
    }

    fn kind(points: Vec<Pt>) -> Option<ShapeKind> {
        kind_at(points, Tool::Pencil, 1.0)
    }

    /// An arc of an ellipse from angle `from`, covering `sweep`.
    fn arc(rx: f32, ry: f32, from: f32, sweep: f32) -> Vec<(f32, f32)> {
        (0..=60)
            .map(|i| from + sweep * i as f32 / 60.0)
            .map(|t| (300.0 + rx * t.cos(), 300.0 + ry * t.sin()))
            .collect()
    }

    #[test]
    fn shaky_shapes() {
        for seed in 0..40 {
            let mut h = Hand(seed);
            assert_eq!(kind(h.draw(&[(0., 0.), (200., 80.)], 2.5)), Some(ShapeKind::Line), "line {seed}");
            // Starts mid-corner, ends short of the start, sides not quite level.
            let rect = [(10., 8.), (240., 2.), (246., 130.), (4., 136.), (2., 20.)];
            assert_eq!(kind(h.draw(&rect, 2.5)), Some(ShapeKind::Rect), "rect {seed}");
            let from = seed as f32 * 0.4;
            let round = arc(110., 70., from, TAU * (0.93 + (seed % 5) as f32 * 0.04));
            assert_eq!(kind(h.draw(&round, 2.5)), Some(ShapeKind::Ellipse), "ellipse {seed}");
            let back: Vec<_> = round.into_iter().rev().collect();
            assert_eq!(kind(h.draw(&back, 2.5)), Some(ShapeKind::Ellipse), "other way round {seed}");
        }
    }

    #[test]
    fn one_stroke_arrows() {
        let heads: [&[(f32, f32)]; 2] = [
            // Back to one side, to the tip, to the other side.
            &[(0., 0.), (200., 0.), (165., -28.), (200., 0.), (165., 28.)],
            // Back to one side, straight across to the other.
            &[(0., 0.), (200., 0.), (165., -28.), (165., 28.)],
        ];
        for (n, v) in heads.iter().enumerate() {
            for seed in 0..20 {
                let a = (seed as f32 * 18.0).to_radians();
                let turned: Vec<_> = v
                    .iter()
                    .map(|&(x, y)| (400. + x * a.cos() - y * a.sin(), 400. + x * a.sin() + y * a.cos()))
                    .collect();
                let p = Hand(seed).draw(&turned, 1.5);
                assert_eq!(kind(p.clone()), Some(ShapeKind::Arrow), "head {n}, seed {seed}");
                assert_ne!(kind_at(p, Tool::Highlighter, 1.0), Some(ShapeKind::Arrow));
            }
        }
    }

    #[test]
    fn leaves_other_strokes_alone() {
        let cases: [(&str, Vec<(f32, f32)>); 9] = [
            ("tick", vec![(0., 40.), (40., 80.), (140., 0.)]),
            ("zigzag", vec![(0., 0.), (40., 60.), (80., 0.), (120., 60.), (160., 0.), (200., 60.)]),
            ("Z", vec![(0., 0.), (100., 0.), (0., 100.), (100., 100.)]),
            ("triangle", vec![(100., 0.), (200., 170.), (0., 170.), (100., 0.)]),
            ("half circle", arc(90., 90., 0., PI)),
            ("C", arc(90., 90., 0.8, TAU * 0.74)),
            ("spiral", arc(90., 90., 0., TAU * 2.0)),
            ("eight", (0..=60).map(|i| i as f32 / 60. * TAU).map(|t| (100. * t.sin(), 80. * (2. * t).sin())).collect()),
            ("diamond", vec![(100., 0.), (200., 100.), (100., 200.), (0., 100.), (100., 0.)]),
        ];
        for (name, v) in cases {
            for seed in 0..10 {
                assert_eq!(kind(Hand(seed).draw(&v, 1.5)), None, "{name} {seed}");
            }
        }
    }

    #[test]
    fn small_marks_stay_handwriting() {
        assert_eq!(kind(Hand(1).draw(&arc(10., 12., 0., TAU), 0.3)), None, "a letter o");
        assert_eq!(kind(Hand(1).draw(&[(0., 0.), (0., 30.)], 0.3)), None, "a letter l");
        // The same letter, zoomed in until it is large on screen, is a circle.
        assert_eq!(kind_at(Hand(1).draw(&arc(10., 12., 0., TAU), 0.2), Tool::Pencil, 8.0), Some(ShapeKind::Ellipse));
    }

    #[test]
    fn straightens() {
        let s = Stroke {
            tool: Tool::Highlighter,
            color: Rgba::rgb(0),
            width: 20.0,
            points: Hand(3).draw(&[(0., 100.), (300., 106.)], 2.0),
        };
        let shape = recognize(&s, 1.0).unwrap();
        assert_eq!(shape.a.y, shape.b.y, "nearly level becomes level");
        assert_eq!(shape.tool, Tool::Highlighter, "still translucent");
    }
}
