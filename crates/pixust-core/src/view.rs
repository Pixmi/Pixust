//! Viewport math: maps image pixels to screen (logical) pixels and back.

use crate::model::Pt;

pub const MIN_ZOOM: f32 = 0.02;
pub const MAX_ZOOM: f32 = 64.0;

/// `screen = origin + image * zoom`, in logical pixels relative to the
/// canvas' top-left corner.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct View {
    pub zoom: f32,
    pub origin_x: f32,
    pub origin_y: f32,
}

impl Default for View {
    fn default() -> Self {
        Self {
            zoom: 1.0,
            origin_x: 0.0,
            origin_y: 0.0,
        }
    }
}

impl View {
    pub fn to_screen(&self, p: Pt) -> (f32, f32) {
        (self.origin_x + p.x * self.zoom, self.origin_y + p.y * self.zoom)
    }

    pub fn to_image(&self, x: f32, y: f32) -> Pt {
        Pt::new((x - self.origin_x) / self.zoom, (y - self.origin_y) / self.zoom)
    }

    /// Fit the image inside the viewport with a margin, never upscaling past
    /// `max_zoom` (pass 1/scale_factor to cap at 100% device pixels).
    pub fn fit(img_w: f32, img_h: f32, vp_w: f32, vp_h: f32, margin: f32, max_zoom: f32) -> Self {
        let aw = (vp_w - 2.0 * margin).max(1.0);
        let ah = (vp_h - 2.0 * margin).max(1.0);
        let zoom = (aw / img_w).min(ah / img_h).min(max_zoom);
        Self::centered(zoom, img_w, img_h, vp_w, vp_h)
    }

    pub fn centered(zoom: f32, img_w: f32, img_h: f32, vp_w: f32, vp_h: f32) -> Self {
        Self {
            zoom,
            origin_x: ((vp_w - img_w * zoom) / 2.0).round(),
            origin_y: ((vp_h - img_h * zoom) / 2.0).round(),
        }
    }

    /// Zoom by `factor`, keeping the image point under (`x`, `y`) fixed.
    pub fn zoom_at(&mut self, x: f32, y: f32, factor: f32) {
        let anchor = self.to_image(x, y);
        self.zoom = (self.zoom * factor).clamp(MIN_ZOOM, MAX_ZOOM);
        self.origin_x = x - anchor.x * self.zoom;
        self.origin_y = y - anchor.y * self.zoom;
    }

    /// The viewport changed size: keep the image point at its centre there.
    /// Not rounded, so that many small steps add up to the same as one.
    pub fn resize(&mut self, old: (f32, f32), new: (f32, f32)) {
        self.pan((new.0 - old.0) / 2.0, (new.1 - old.1) / 2.0);
    }

    pub fn pan(&mut self, dx: f32, dy: f32) {
        self.origin_x += dx;
        self.origin_y += dy;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip() {
        let v = View { zoom: 2.5, origin_x: 10.0, origin_y: -4.0 };
        let p = Pt::new(33.0, 7.0);
        let (sx, sy) = v.to_screen(p);
        let q = v.to_image(sx, sy);
        assert!((q.x - p.x).abs() < 1e-4 && (q.y - p.y).abs() < 1e-4);
    }

    #[test]
    fn zoom_keeps_anchor() {
        let mut v = View { zoom: 1.0, origin_x: 0.0, origin_y: 0.0 };
        let before = v.to_image(100.0, 50.0);
        v.zoom_at(100.0, 50.0, 3.0);
        let after = v.to_image(100.0, 50.0);
        assert!((before.x - after.x).abs() < 1e-3 && (before.y - after.y).abs() < 1e-3);
    }

    #[test]
    fn resize_keeps_centre() {
        let start = View { zoom: 1.7, origin_x: -120.0, origin_y: 33.0 };
        let mut v = start;
        let before = v.to_image(600.0, 364.0);
        v.resize((1200.0, 728.0), (2560.0, 1311.0));
        let after = v.to_image(1280.0, 655.5);
        assert!((before.x - after.x).abs() < 1e-3 && (before.y - after.y).abs() < 1e-3);
        // Back again, one pixel at a time.
        for w in (1200..2560).rev() {
            v.resize((w as f32 + 1.0, 1311.0), (w as f32, 1311.0));
        }
        v.resize((1200.0, 1311.0), (1200.0, 728.0));
        assert_eq!(v, start);
    }

    #[test]
    fn fit_centers() {
        let v = View::fit(2000.0, 1000.0, 1000.0, 1000.0, 0.0, 10.0);
        assert_eq!(v.zoom, 0.5);
        assert_eq!(v.origin_y, 250.0);
    }
}
