//! Turning HDR pixels into 8-bit sRGB.
//!
//! Windows hands out HDR as scRGB: linear light, sRGB primaries, 1.0 = 80 nits.

/// IEEE half float to f32.
pub fn half_to_f32(h: u16) -> f32 {
    let sign = if h & 0x8000 != 0 { -1.0 } else { 1.0 };
    let (exp, frac) = ((h >> 10) & 0x1F, (h & 0x3FF) as f32);
    sign * match exp {
        0 => frac * 2f32.powi(-24),
        31 if frac == 0.0 => f32::INFINITY,
        31 => f32::NAN,
        e => (1.0 + frac / 1024.0) * 2f32.powi(e as i32 - 15),
    }
}

/// Linear 0..1 to 8-bit sRGB. NaN and negatives become 0.
pub fn linear_to_srgb8(v: f32) -> u8 {
    let v = if v > 0.0 { v.min(1.0) } else { 0.0 };
    let s = if v <= 0.003_130_8 { v * 12.92 } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 };
    (s * 255.0 + 0.5) as u8
}

/// For screenshots: scRGB half float to sRGB, indexed by the half's bits.
/// `white` is the desktop's SDR white (1.0 = 80 nits), so ordinary windows
/// come out with exactly their own colours and only highlights clip.
pub fn screen_lut(white: f32) -> Vec<u8> {
    (0..=u16::MAX).map(|h| linear_to_srgb8(half_to_f32(h) / white)).collect()
}

/// For pictures: compress highlights instead of clipping them. Input is
/// scRGB; diffuse white is taken as 203 nits (ITU-R BT.2408).
pub fn tonemap(rgb: [f32; 3]) -> [u8; 3] {
    const WHITE: f32 = 203.0 / 80.0;
    const KNEE: f32 = 0.8;
    let c = rgb.map(|v| if v > 0.0 { (v / WHITE).min(1e4) } else { 0.0 });
    let peak = c[0].max(c[1]).max(c[2]);
    // Scale all channels alike, so a highlight keeps its hue.
    let k = if peak > KNEE {
        let over = (peak - KNEE) / (1.0 - KNEE);
        (KNEE + (1.0 - KNEE) * over / (1.0 + over)) / peak
    } else {
        1.0
    };
    c.map(|v| linear_to_srgb8(v * k))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn halves() {
        for (bits, v) in [(0x3C00, 1.0), (0x4000, 2.0), (0xBC00, -1.0), (0x3800, 0.5), (0x0001, 5.960_464_5e-8)] {
            assert_eq!(half_to_f32(bits), v);
        }
    }

    #[test]
    fn desktop_white_is_white() {
        let lut = screen_lut(2.5);
        assert_eq!(lut[0x4100], 255); // 2.5 = SDR white
        assert_eq!(lut[0x3D00], 188); // half of it, linear
        assert_eq!(lut[0x7C00], 255); // infinity
        assert_eq!(lut[0xBC00], 0); // out of gamut
    }

    #[test]
    fn tonemap_is_monotonic_and_keeps_highlights() {
        let mut last = 0;
        for i in 0..200 {
            let v = tonemap([i as f32 * 0.1; 3])[0];
            assert!(v >= last);
            last = v;
        }
        assert!(tonemap([4.0; 3])[0] < tonemap([12.0; 3])[0], "highlights keep detail");
    }
}
