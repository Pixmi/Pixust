//! The crop tool's frame, as in phone photo editors: it starts around the
//! whole image, and its corners and edges are dragged to resize it, its inside
//! to move it. Dragging outside it draws a new one.

use gpui::CursorStyle;
use pixust_core::{Pt, RectI};

/// How far from an edge, in screen pixels, it can still be grabbed.
pub const REACH: f32 = 12.0;
/// The smallest frame that dragging an edge leaves, in screen pixels.
pub const MIN_SIDE: f32 = 16.0;

/// What the pointer holds, or would hold if pressed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Grip {
    /// The edges that follow the pointer: left, top, right, bottom. A corner
    /// is two of them.
    Edges { l: bool, t: bool, r: bool, b: bool },
    /// The inside: the frame moves whole.
    Move,
    /// Outside: a new frame is drawn.
    #[default]
    New,
}

impl Grip {
    pub fn cursor(self, dragging: bool) -> CursorStyle {
        match self {
            Grip::Edges { l, t, r, b } => match (l || r, t || b) {
                (true, true) if (l && t) || (r && b) => CursorStyle::ResizeUpLeftDownRight,
                (true, true) => CursorStyle::ResizeUpRightDownLeft,
                (true, false) => CursorStyle::ResizeLeftRight,
                _ => CursorStyle::ResizeUpDown,
            },
            Grip::Move if dragging => CursorStyle::ClosedHand,
            Grip::Move => CursorStyle::OpenHand,
            Grip::New => CursorStyle::Crosshair,
        }
    }
}

/// What is under `p`, given the frame's corners; both in screen pixels.
pub fn grip_at(lo: (f32, f32), hi: (f32, f32), p: (f32, f32)) -> Grip {
    let ((x0, y0), (x1, y1), (x, y)) = (lo, hi, p);
    let near_x = x >= x0 - REACH && x <= x1 + REACH;
    let near_y = y >= y0 - REACH && y <= y1 + REACH;
    if !(near_x && near_y) {
        return Grip::New;
    }
    // Outside, an edge reaches REACH; inside, at most a quarter of the
    // frame, so that a small frame still has a middle to move it by.
    let (in_x, in_y) = (REACH.min((x1 - x0) / 4.0), REACH.min((y1 - y0) / 4.0));
    let l = x - x0 >= -REACH && x - x0 <= in_x;
    let r = x1 - x >= -REACH && x1 - x <= in_x && !l;
    let t = y - y0 >= -REACH && y - y0 <= in_y;
    let b = y1 - y >= -REACH && y1 - y <= in_y && !t;
    if l || r || t || b {
        Grip::Edges { l, t, r, b }
    } else if x > x0 && x < x1 && y > y0 && y < y1 {
        Grip::Move
    } else {
        Grip::New
    }
}

/// The frame after dragging `grip` from `from` to `to`, starting from
/// `start`; all in image pixels, in an image of `size`. Edges stay at least
/// `min` apart. `None`: no new frame yet, as a new one smaller than `min`
/// either way is more likely a slip than meant.
pub fn drag(grip: Grip, start: RectI, from: Pt, to: Pt, size: (u32, u32), min: f32) -> Option<RectI> {
    let (w, h) = (size.0 as f32, size.1 as f32);
    let (dx, dy) = (to.x - from.x, to.y - from.y);
    let (x0, y0) = (start.x as f32, start.y as f32);
    let (x1, y1) = (x0 + start.w as f32, y0 + start.h as f32);
    match grip {
        Grip::New => RectI::from_points(from, to, size.0, size.1)
            .filter(|r| r.w as f32 >= min.min(size.0 as f32) && r.h as f32 >= min.min(size.1 as f32)),
        Grip::Move => {
            let x = (x0 + dx.clamp(-x0, w - x1)).round() as u32;
            let y = (y0 + dy.clamp(-y0, h - y1)).round() as u32;
            Some(RectI { x: x.min(size.0 - start.w), y: y.min(size.1 - start.h), ..start })
        }
        Grip::Edges { l, t, r, b } => {
            // A frame made smaller at a higher zoom is not snapped wider.
            let min_x = min.clamp(1.0, w).min(start.w as f32);
            let min_y = min.clamp(1.0, h).min(start.h as f32);
            let nx0 = if l { (x0 + dx).min(x1 - min_x).max(0.0) } else { x0 };
            let nx1 = if r { (x1 + dx).max(x0 + min_x).min(w) } else { x1 };
            let ny0 = if t { (y0 + dy).min(y1 - min_y).max(0.0) } else { y0 };
            let ny1 = if b { (y1 + dy).max(y0 + min_y).min(h) } else { y1 };
            RectI::from_points(Pt::new(nx0, ny0), Pt::new(nx1, ny1), size.0, size.1)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FRAME: RectI = RectI { x: 100, y: 100, w: 200, h: 100 };
    const SIZE: (u32, u32) = (1000, 500);

    fn edges(l: bool, t: bool, r: bool, b: bool) -> Grip {
        Grip::Edges { l, t, r, b }
    }

    #[test]
    fn grips() {
        let (lo, hi) = ((100.0, 100.0), (300.0, 200.0));
        assert_eq!(grip_at(lo, hi, (95.0, 105.0)), edges(true, true, false, false), "top left corner");
        assert_eq!(grip_at(lo, hi, (305.0, 200.0)), edges(false, false, true, true), "bottom right corner");
        assert_eq!(grip_at(lo, hi, (200.0, 101.0)), edges(false, true, false, false), "top edge");
        assert_eq!(grip_at(lo, hi, (295.0, 150.0)), edges(false, false, true, false), "right edge, inside");
        assert_eq!(grip_at(lo, hi, (200.0, 150.0)), Grip::Move);
        assert_eq!(grip_at(lo, hi, (50.0, 150.0)), Grip::New);
        assert_eq!(grip_at(lo, hi, (200.0, 230.0)), Grip::New);
        // A small frame: edges reach in a quarter of it, the middle moves it.
        let (lo, hi) = ((100.0, 100.0), (120.0, 120.0));
        assert_eq!(grip_at(lo, hi, (110.0, 110.0)), Grip::Move);
        assert_eq!(grip_at(lo, hi, (118.0, 110.0)), edges(false, false, true, false));
        assert_eq!(grip_at(lo, hi, (92.0, 110.0)), edges(true, false, false, false), "outside reaches as far");
    }

    #[test]
    fn no_snap_after_zooming_out() {
        // 10 px wide, made at a high zoom; the minimum is now 32.
        let small = RectI { x: 100, y: 100, w: 10, h: 10 };
        let r = drag(edges(false, false, true, false), small, Pt::new(110.0, 105.0), Pt::new(111.0, 105.0), SIZE, 32.0);
        assert_eq!(r, Some(RectI { w: 11, ..small }));
    }

    #[test]
    fn corner_resizes_two_edges() {
        let r = drag(edges(true, true, false, false), FRAME, Pt::new(100.0, 100.0), Pt::new(60.0, 130.0), SIZE, 10.0);
        assert_eq!(r, Some(RectI { x: 60, y: 130, w: 240, h: 70 }));
    }

    #[test]
    fn edges_stay_in_the_image_and_apart() {
        let r = drag(edges(true, false, false, false), FRAME, Pt::new(100.0, 0.0), Pt::new(-50.0, 0.0), SIZE, 10.0);
        assert_eq!(r.unwrap().x, 0, "not past the image");
        let r = drag(edges(false, false, true, false), FRAME, Pt::new(300.0, 0.0), Pt::new(0.0, 0.0), SIZE, 10.0);
        assert_eq!(r, Some(RectI { w: 10, ..FRAME }), "not past the other edge");
        let r = drag(edges(false, false, false, true), FRAME, Pt::new(0.0, 200.0), Pt::new(0.0, 900.0), SIZE, 10.0);
        assert_eq!(r.unwrap().h, 400, "down to the bottom");
    }

    #[test]
    fn moving_keeps_the_size_inside_the_image() {
        let r = drag(Grip::Move, FRAME, Pt::new(0.0, 0.0), Pt::new(5000.0, -80.4), SIZE, 10.0);
        assert_eq!(r, Some(RectI { x: 800, y: 20, ..FRAME }));
    }

    #[test]
    fn tiny_image_has_room_for_its_minimum() {
        let full = RectI { x: 0, y: 0, w: 4, h: 4 };
        let r = drag(edges(false, false, true, false), full, Pt::new(4.0, 0.0), Pt::new(0.0, 0.0), (4, 4), 16.0);
        assert_eq!(r, Some(full), "a minimum larger than the image is the image");
    }

    #[test]
    fn new_frame() {
        let r = drag(Grip::New, FRAME, Pt::new(500.0, 300.0), Pt::new(400.0, 250.0), SIZE, 10.0);
        assert_eq!(r, Some(RectI { x: 400, y: 250, w: 100, h: 50 }));
        let thin = drag(Grip::New, FRAME, Pt::new(0.0, 300.0), Pt::new(900.0, 302.0), SIZE, 10.0);
        assert_eq!(thin, None, "a near-horizontal slip draws nothing");
    }
}
