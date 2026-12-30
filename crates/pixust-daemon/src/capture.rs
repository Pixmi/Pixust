//! Grabbing the screen and finding the windows on it.

use windows::Win32::{
    Foundation::{HWND, LPARAM, RECT},
    Graphics::{
        Dwm::{DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute},
        Gdi::{
            BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BitBlt, CAPTUREBLT, CreateCompatibleDC, CreateDIBSection,
            DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDC, HBITMAP, HDC, ReleaseDC, SRCCOPY, SelectObject,
        },
    },
    UI::WindowsAndMessaging::{
        EnumWindows, GetSystemMetrics, IsIconic, IsWindowVisible, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN,
        SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN,
    },
};
use windows::core::BOOL;

use crate::hdr::HdrMonitor;

/// A frozen copy of the whole virtual screen (all monitors), top-down BGRA.
///
/// The pixels stay in the DIB section they were captured into, which the
/// overlay also paints from, so the screen is held in memory only once.
pub struct Shot {
    /// Virtual screen origin in screen coordinates (can be negative).
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub dib: Dib,
}

impl Shot {
    /// The pixels, top-down BGRA. The alpha bytes are undefined (GDI leaves them).
    pub fn bgra(&self) -> &[u8] {
        self.dib.pixels()
    }

    /// Crop a rectangle given in shot coordinates and convert to RGBA.
    pub fn crop_rgba(&self, r: RECT) -> Option<image::RgbaImage> {
        let (x0, y0) = (r.left.clamp(0, self.w), r.top.clamp(0, self.h));
        let (x1, y1) = (r.right.clamp(0, self.w), r.bottom.clamp(0, self.h));
        if x1 <= x0 || y1 <= y0 {
            return None;
        }
        let (w, h) = ((x1 - x0) as u32, (y1 - y0) as u32);
        let mut out = Vec::with_capacity((w * h * 4) as usize);
        for y in y0..y1 {
            let row = (y * self.w + x0) as usize * 4;
            for px in self.bgra()[row..row + w as usize * 4].as_chunks::<4>().0 {
                out.extend_from_slice(&[px[2], px[1], px[0], 255]);
            }
        }
        image::RgbaImage::from_raw(w, h, out)
    }
}

/// A 32-bit top-down DIB section selected into its own memory DC.
pub struct Dib {
    pub dc: HDC,
    bmp: HBITMAP,
    old: windows::Win32::Graphics::Gdi::HGDIOBJ,
    pub bits: *mut u8,
    pub w: i32,
    pub h: i32,
}

impl Dib {
    pub fn new(w: i32, h: i32) -> Option<Self> {
        unsafe {
            let screen = GetDC(None);
            let dc = CreateCompatibleDC(Some(screen));
            ReleaseDC(None, screen);
            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w,
                    biHeight: -h, // top-down
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits = std::ptr::null_mut();
            let Ok(bmp) = CreateDIBSection(Some(dc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0) else {
                let _ = DeleteDC(dc);
                return None;
            };
            let old = SelectObject(dc, bmp.into());
            Some(Self { dc, bmp, old, bits: bits as *mut u8, w, h })
        }
    }

    pub fn pixels(&self) -> &[u8] {
        unsafe { std::slice::from_raw_parts(self.bits, (self.w * self.h * 4) as usize) }
    }

    pub fn pixels_mut(&mut self) -> &mut [u8] {
        unsafe { std::slice::from_raw_parts_mut(self.bits, (self.w * self.h * 4) as usize) }
    }
}

impl Drop for Dib {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.old);
            let _ = DeleteObject(self.bmp.into());
            let _ = DeleteDC(self.dc);
        }
    }
}

pub fn virtual_screen() -> RECT {
    unsafe {
        let x = GetSystemMetrics(SM_XVIRTUALSCREEN);
        let y = GetSystemMetrics(SM_YVIRTUALSCREEN);
        RECT {
            left: x,
            top: y,
            right: x + GetSystemMetrics(SM_CXVIRTUALSCREEN),
            bottom: y + GetSystemMetrics(SM_CYVIRTUALSCREEN),
        }
    }
}

/// Copy every monitor into one buffer. Physical pixels, as the process is
/// per-monitor DPI aware.
///
/// `hdr`: the monitors to read again without GDI's colour loss.
pub fn grab(hdr: &[HdrMonitor]) -> Option<Shot> {
    let vs = virtual_screen();
    let (w, h) = (vs.right - vs.left, vs.bottom - vs.top);
    let dib = Dib::new(w, h)?;
    unsafe {
        let screen = GetDC(None);
        let ok = BitBlt(dib.dc, 0, 0, w, h, Some(screen), vs.left, vs.top, SRCCOPY | CAPTUREBLT);
        ReleaseDC(None, screen);
        ok.ok()?;
    }
    let mut shot = Shot { x: vs.left, y: vs.top, w, h, dib };
    crate::hdr::refine(&mut shot, hdr);
    Some(shot)
}

/// Visible top-level windows, topmost first, as screen rectangles without
/// the invisible resize borders.
pub fn window_rects() -> Vec<RECT> {
    unsafe extern "system" fn each(hwnd: HWND, lp: LPARAM) -> BOOL {
        unsafe {
            let list = &mut *(lp.0 as *mut Vec<RECT>);
            if !IsWindowVisible(hwnd).as_bool() || IsIconic(hwnd).as_bool() {
                return true.into();
            }
            let mut cloaked = 0u32;
            let _ = DwmGetWindowAttribute(
                hwnd,
                DWMWA_CLOAKED,
                &mut cloaked as *mut _ as *mut _,
                size_of::<u32>() as u32,
            );
            if cloaked != 0 {
                return true.into();
            }
            let mut r = RECT::default();
            if DwmGetWindowAttribute(
                hwnd,
                DWMWA_EXTENDED_FRAME_BOUNDS,
                &mut r as *mut _ as *mut _,
                size_of::<RECT>() as u32,
            )
            .is_ok()
                && r.right - r.left > 8
                && r.bottom - r.top > 8
            {
                list.push(r);
            }
            true.into()
        }
    }
    let mut list: Vec<RECT> = Vec::new();
    unsafe {
        let _ = EnumWindows(Some(each), LPARAM(&mut list as *mut _ as isize));
    }
    list
}
