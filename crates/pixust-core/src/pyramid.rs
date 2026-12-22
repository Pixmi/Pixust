//! A tiled mip pyramid for display.
//!
//! Why: GPUI's D3D11 atlas caps textures at 16384 px and has no mipmaps, so
//! big images must be tiled, and zoomed-out views need pre-shrunk levels or
//! they alias badly (bilinear sampling skips pixels below 50%).

use image::RgbaImage;

/// Tile edge in pixels. Small enough to fit any GPU, big enough to keep the
/// number of draw calls low.
pub const TILE: u32 = 2048;
/// Border copied from neighbouring tiles.
pub const PAD: u32 = 1;
/// Stop shrinking once the longest side is at most this.
const MIN_SIDE: u32 = 256;

pub struct Tile {
    /// The area this tile is responsible for, in this level's pixels.
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
    /// Where `pixels` actually starts: the tile carries a 1 px border copied
    /// from its neighbours (`PAD`), so bilinear sampling at the edge blends
    /// across tiles instead of clamping (which shows as a hard seam when
    /// zoomed in). Draw `pixels` at (`px`, `py`) and clip to (x, y, w, h).
    pub px: u32,
    pub py: u32,
    pub pixels: RgbaImage,
}

/// The halved images of `img` (levels 1, 2, ...), stopping at `MIN_SIDE`.
/// Level 0 is `img` itself and is not included.
pub fn mips(img: &RgbaImage) -> Vec<RgbaImage> {
    let mut out: Vec<RgbaImage> = Vec::new();
    loop {
        let cur = out.last().unwrap_or(img);
        let (w, h) = cur.dimensions();
        if w.max(h) <= MIN_SIDE || w <= 1 || h <= 1 {
            return out;
        }
        let next = halve(cur);
        out.push(next);
    }
}

/// Cut one level into padded tiles.
pub fn tile(img: &RgbaImage) -> Vec<Tile> {
    let (w, h) = img.dimensions();
    let mut tiles = Vec::new();
    let mut y = 0;
    while y < h {
        let th = TILE.min(h - y);
        let mut x = 0;
        while x < w {
            let tw = TILE.min(w - x);
            let (px, py) = (x.saturating_sub(PAD), y.saturating_sub(PAD));
            let pw = (x + tw + PAD).min(w) - px;
            let ph = (y + th + PAD).min(h) - py;
            let pixels = image::imageops::crop_imm(img, px, py, pw, ph).to_image();
            tiles.push(Tile { x, y, w: tw, h: th, px, py, pixels });
            x += tw;
        }
        y += th;
    }
    tiles
}

/// 2x2 box-filter downscale: cheap and alias-free for exact halving.
fn halve(src: &RgbaImage) -> RgbaImage {
    let (w, h) = src.dimensions();
    let (nw, nh) = ((w / 2).max(1), (h / 2).max(1));
    let s = src.as_raw();
    let mut out = vec![0u8; (nw * nh * 4) as usize];
    let stride = (w * 4) as usize;
    for y in 0..nh as usize {
        let r0 = (2 * y).min(h as usize - 1) * stride;
        let r1 = (2 * y + 1).min(h as usize - 1) * stride;
        for x in 0..nw as usize {
            let c0 = (2 * x).min(w as usize - 1) * 4;
            let c1 = (2 * x + 1).min(w as usize - 1) * 4;
            let o = (y * nw as usize + x) * 4;
            for c in 0..4 {
                let sum = s[r0 + c0 + c] as u32
                    + s[r0 + c1 + c] as u32
                    + s[r1 + c0 + c] as u32
                    + s[r1 + c1 + c] as u32;
                out[o + c] = ((sum + 2) / 4) as u8;
            }
        }
    }
    RgbaImage::from_raw(nw, nh, out).expect("size matches")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn levels_and_tiles() {
        let img = RgbaImage::new(5000, 1000);
        assert_eq!(tile(&img).len(), 3); // 2048 + 2048 + 904
        let mips = mips(&img);
        assert_eq!(mips[0].width(), 2500);
        assert!(mips.last().unwrap().width() <= 256);
    }
}
