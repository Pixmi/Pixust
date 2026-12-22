//! The full-screen selection overlay shown over the frozen screenshot.
//!
//! Drag to select a region, click to take the window under the cursor,
//! Space/Enter for the monitor under the cursor, Esc or right click to cancel.
//!
//! Memory: the only full-screen buffer is the capture itself. The dimmed
//! look is computed while painting, into a band buffer a few hundred rows
//! high, and only the parts of the window that change are repainted: when
//! the selection moves, that is the difference between the old and the new
//! rectangle plus their borders and size labels.

use std::cell::RefCell;

use windows::Win32::{
    Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
    Graphics::{
        Dwm::{DWMWA_CLOAK, DwmSetWindowAttribute},
        Gdi::{
            BeginPaint, BitBlt, CombineRgn, CreateFontIndirectW, CreatePen, CreateRectRgn, CreateSolidBrush,
            DT_CALCRECT, DT_CENTER, DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER, DeleteObject, DrawTextW, EndPaint,
            FONT_QUALITY, GetMonitorInfoW, GetRegionData, GetStockObject, GetUpdateRgn, HDC, HFONT, HRGN,
            InvalidateRgn, LOGFONTW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint, NULL_BRUSH, NULL_PEN,
            PAINTSTRUCT, PS_SOLID, RGN_OR, RGN_XOR, RGNDATA, RGNDATAHEADER, Rectangle, RoundRect, SRCCOPY,
            SelectObject, SetBkMode, SetTextColor, SetViewportOrgEx, TRANSPARENT, UpdateWindow,
        },
    },
    System::LibraryLoader::GetModuleHandleW,
    UI::{
        HiDpi::GetDpiForWindow,
        Input::KeyboardAndMouse::{ReleaseCapture, SetCapture, SetFocus, VK_ESCAPE, VK_RETURN, VK_SPACE},
        WindowsAndMessaging::{
            CreateWindowExW, DefWindowProcW, DestroyWindow, GetCursorPos, IDC_CROSS, LoadCursorW, RegisterClassW,
            SW_SHOW, SetCursor, SetForegroundWindow, ShowWindow, WM_CLOSE, WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP,
            WM_MOUSEMOVE, WM_PAINT, WM_RBUTTONUP, WM_SETCURSOR, WM_SYSCHAR, WM_SYSKEYDOWN, WM_SYSKEYUP, WNDCLASSW, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
            WS_POPUP,
        },
    },
};
use windows::core::{BOOL, w};

use crate::capture::{Dib, Shot};

const ACCENT: COLORREF = COLORREF(0x00F7_8E3E); // #3E8EF7 as 0x00BBGGRR
const DIM: u32 = 115; // brightness kept outside the selection, of 255
const DRAG_THRESHOLD: i32 = 4;
/// Rows composed at a time. The band buffer is `screen width × BAND` pixels.
const BAND: i32 = 256;

struct Overlay {
    hwnd: HWND,
    shot: Shot,
    /// Composition buffer for one band of rows, full screen width.
    band: Dib,
    /// `DIM` applied to one channel value.
    dim: [u8; 256],
    /// Candidate window rectangles in overlay coordinates, topmost first.
    windows: Vec<RECT>,
    hint: String,
    /// Where the hint goes: centred near the top of the monitor the
    /// capture started on. Measured once.
    hint_rect: RECT,
    press: Option<POINT>,
    dragging: bool,
    sel: Option<RECT>,
    font: HFONT,
    scale: f32,
    on_done: Box<dyn FnOnce(Option<image::RgbaImage>)>,
}

thread_local! {
    static OVERLAY: RefCell<Option<Overlay>> = const { RefCell::new(None) };
}

pub fn is_open() -> bool {
    OVERLAY.with(|o| o.borrow().is_some())
}

/// Show the overlay over `shot`. `on_done` gets the selected pixels, or
/// `None` if the user cancelled.
pub fn show(shot: Shot, windows: Vec<RECT>, on_done: impl FnOnce(Option<image::RgbaImage>) + 'static) {
    if is_open() {
        return;
    }
    let (w, h) = (shot.w, shot.h);
    let Some(band) = Dib::new(w, BAND.min(h)) else {
        on_done(None);
        return;
    };
    let dim = std::array::from_fn(|v| ((v as u32 * DIM) / 255) as u8);
    let to_local = |r: RECT| RECT {
        left: r.left - shot.x,
        top: r.top - shot.y,
        right: r.right - shot.x,
        bottom: r.bottom - shot.y,
    };
    let windows = windows.into_iter().map(to_local).collect();

    let hint_monitor = unsafe {
        let mut p = POINT::default();
        let _ = GetCursorPos(&mut p);
        let m = MonitorFromPoint(p, MONITOR_DEFAULTTONEAREST);
        let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(m, &mut mi);
        to_local(mi.rcMonitor)
    };

    unsafe {
        let hinst = GetModuleHandleW(None).unwrap_or_default();
        let class = w!("PixustOverlay");
        let wc = WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: hinst.into(),
            lpszClassName: class,
            ..Default::default()
        };
        RegisterClassW(&wc); // fails harmlessly when already registered
        let (x, y) = (shot.x, shot.y);
        let Ok(hwnd) = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            class,
            w!("Pixust"),
            WS_POPUP,
            x,
            y,
            w,
            h,
            None,
            None,
            Some(hinst.into()),
            None,
        ) else {
            on_done(None);
            return;
        };
        let scale = GetDpiForWindow(hwnd).max(96) as f32 / 96.0;
        let mut lf = LOGFONTW {
            lfHeight: -(14.0 * scale) as i32,
            lfWeight: 400,
            lfQuality: FONT_QUALITY(5), // CLEARTYPE_QUALITY
            ..Default::default()
        };
        let strings = crate::i18n::strings();
        for (i, c) in strings.font.encode_utf16().enumerate().take(31) {
            lf.lfFaceName[i] = c;
        }
        let font = CreateFontIndirectW(&lf);
        let hint = strings.overlay_hint.to_string();
        let (hw, hh) = label_size(band.dc, font, &hint, scale);
        let m = hint_monitor;
        let hx = m.left + ((m.right - m.left) - hw) / 2;
        let hy = m.top + (24.0 * scale) as i32;
        let hint_rect = RECT { left: hx, top: hy, right: hx + hw, bottom: hy + hh };

        OVERLAY.with(|o| {
            *o.borrow_mut() = Some(Overlay {
                hwnd,
                shot,
                band,
                dim,
                windows,
                hint,
                hint_rect,
                press: None,
                dragging: false,
                sel: None,
                font,
                scale,
                on_done: Box::new(on_done),
            })
        });
        // Highlight the window under the cursor right away.
        let mut p = POINT::default();
        let _ = GetCursorPos(&mut p);
        hover(POINT { x: p.x - x, y: p.y - y });

        // Paint the first frame while cloaked, so the window never appears
        // half drawn.
        let cloak = |on: bool| {
            let v = BOOL::from(on);
            let _ = DwmSetWindowAttribute(hwnd, DWMWA_CLOAK, &v as *const _ as *const _, size_of::<BOOL>() as u32);
        };
        cloak(true);
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = UpdateWindow(hwnd);
        cloak(false);
        let _ = SetForegroundWindow(hwnd);
        let _ = SetFocus(Some(hwnd));
    }
}

fn with<R>(f: impl FnOnce(&mut Overlay) -> R) -> Option<R> {
    OVERLAY.with(|o| o.borrow_mut().as_mut().map(f))
}

fn norm(a: POINT, b: POINT) -> RECT {
    RECT { left: a.x.min(b.x), top: a.y.min(b.y), right: a.x.max(b.x), bottom: a.y.max(b.y) }
}

fn clip(r: RECT, w: i32, h: i32) -> RECT {
    RECT { left: r.left.max(0), top: r.top.max(0), right: r.right.min(w), bottom: r.bottom.min(h) }
}

fn inflate(r: RECT, d: i32) -> RECT {
    RECT { left: r.left - d, top: r.top - d, right: r.right + d, bottom: r.bottom + d }
}

fn intersects(a: RECT, b: RECT) -> bool {
    a.left < b.right && a.right > b.left && a.top < b.bottom && a.bottom > b.top
}

impl Overlay {
    fn border_width(&self) -> i32 {
        (2.0 * self.scale).round().max(1.0) as i32
    }

    /// The size label for selection `s`, and where it goes: under the
    /// selection, or inside it if there is no room below.
    fn label(&self, s: RECT) -> (String, RECT) {
        let text = format!("{} × {}", s.right - s.left, s.bottom - s.top);
        let gap = (6.0 * self.scale) as i32;
        let (lw, lh) = unsafe { label_size(self.band.dc, self.font, &text, self.scale) };
        let mut lx = s.left;
        let mut ly = s.bottom + gap;
        if ly + lh > self.shot.h {
            ly = s.top + gap;
            lx = s.left + gap;
        }
        lx = lx.min(self.shot.w - lw).max(0);
        (text, RECT { left: lx, top: ly, right: lx + lw, bottom: ly + lh })
    }

    /// What looks different with selection `s` than without it, besides the
    /// selection's own pixels: its border and its label.
    fn decorations(&self, s: RECT) -> [RECT; 5] {
        // The border straddles the edge; cover its full width on both sides.
        let d = self.border_width() + 2;
        let (l, t, r, b) = (s.left, s.top, s.right, s.bottom);
        [
            RECT { left: l - d, top: t - d, right: r + d, bottom: t + d },
            RECT { left: l - d, top: b - d, right: r + d, bottom: b + d },
            RECT { left: l - d, top: t - d, right: l + d, bottom: b + d },
            RECT { left: r - d, top: t - d, right: r + d, bottom: b + d },
            inflate(self.label(s).1, 1),
        ]
    }
}

/// Mark what changes between the old and the new selection for repainting.
fn set_sel(sel: Option<RECT>) {
    with(|o| {
        if o.sel == sel {
            return;
        }
        unsafe {
            let rgn = |r: RECT| CreateRectRgn(r.left, r.top, r.right, r.bottom);
            let empty = || CreateRectRgn(0, 0, 0, 0);
            // Pixels switch between dimmed and bright only in the symmetric
            // difference of the two rectangles.
            let (a, b) = (o.sel.map_or_else(empty, rgn), sel.map_or_else(empty, rgn));
            let dirty = empty();
            CombineRgn(Some(dirty), Some(a), Some(b), RGN_XOR);
            // The borders and labels of both, and the hint (a selection
            // over it hides it).
            let mut extra: Vec<RECT> = [o.sel, sel].into_iter().flatten().flat_map(|s| o.decorations(s)).collect();
            extra.push(o.hint_rect);
            for r in extra {
                let part = rgn(r);
                CombineRgn(Some(dirty), Some(dirty), Some(part), RGN_OR);
                let _ = DeleteObject(part.into());
            }
            let _ = InvalidateRgn(o.hwnd, Some(dirty), false);
            for r in [a, b, dirty] {
                let _ = DeleteObject(r.into());
            }
        }
        o.sel = sel;
    });
}

fn hover(p: POINT) {
    let sel = with(|o| {
        o.windows
            .iter()
            .find(|r| p.x >= r.left && p.x < r.right && p.y >= r.top && p.y < r.bottom)
            .map(|r| clip(*r, o.shot.w, o.shot.h))
    })
    .flatten();
    set_sel(sel);
}

fn finish(ok: bool) {
    let Some(o) = OVERLAY.with(|o| o.borrow_mut().take()) else { return };
    unsafe {
        let _ = ReleaseCapture();
        let _ = DestroyWindow(o.hwnd);
        let _ = DeleteObject(o.font.into());
    }
    let img = if ok { o.sel.and_then(|r| o.shot.crop_rgba(r)) } else { None };
    (o.on_done)(img);
}

fn lparam_point(lp: LPARAM) -> POINT {
    POINT { x: (lp.0 & 0xFFFF) as i16 as i32, y: ((lp.0 >> 16) & 0xFFFF) as i16 as i32 }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_SETCURSOR => unsafe {
            SetCursor(LoadCursorW(None, IDC_CROSS).ok());
            LRESULT(1)
        },
        WM_LBUTTONDOWN => {
            let p = lparam_point(lp);
            with(|o| {
                o.press = Some(p);
                o.dragging = false;
            });
            unsafe {
                SetCapture(hwnd);
            }
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let p = lparam_point(lp);
            let drag = with(|o| {
                let start = o.press?;
                if !o.dragging && ((p.x - start.x).abs() > DRAG_THRESHOLD || (p.y - start.y).abs() > DRAG_THRESHOLD) {
                    o.dragging = true;
                }
                o.dragging.then(|| clip(norm(start, p), o.shot.w, o.shot.h))
            })
            .flatten();
            match drag {
                Some(r) => set_sel(Some(r)),
                None if with(|o| o.press.is_none()).unwrap_or(false) => hover(p),
                None => {}
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let had_press = with(|o| {
                o.dragging = false;
                o.press.take().is_some()
            })
            .unwrap_or(false);
            let ok = with(|o| o.sel.is_some_and(|r| r.right - r.left >= 2 && r.bottom - r.top >= 2)).unwrap_or(false);
            if had_press && ok {
                finish(true);
            }
            LRESULT(0)
        }
        WM_RBUTTONUP => {
            // Right click: abandon a drag in progress, otherwise cancel.
            let was_dragging = with(|o| {
                let d = o.dragging;
                o.press = None;
                o.dragging = false;
                d
            })
            .unwrap_or(false);
            if was_dragging {
                unsafe {
                    let _ = ReleaseCapture();
                }
                hover(lparam_point(lp));
            } else {
                finish(false);
            }
            LRESULT(0)
        }
        // The "sys" variants arrive while Alt, part of the default hotkey, is
        // still held.
        WM_KEYDOWN | WM_SYSKEYDOWN => {
            let vk = wp.0 as u16;
            if vk == VK_ESCAPE.0 {
                finish(false);
            } else if vk == VK_SPACE.0 || vk == VK_RETURN.0 {
                let r = with(|o| unsafe {
                    let mut p = POINT::default();
                    let _ = GetCursorPos(&mut p);
                    let m = MonitorFromPoint(p, MONITOR_DEFAULTTONEAREST);
                    let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
                    let _ = GetMonitorInfoW(m, &mut mi);
                    let r = mi.rcMonitor;
                    RECT {
                        left: r.left - o.shot.x,
                        top: r.top - o.shot.y,
                        right: r.right - o.shot.x,
                        bottom: r.bottom - o.shot.y,
                    }
                });
                set_sel(r);
                finish(true);
            } else if msg == WM_SYSKEYDOWN {
                return unsafe { DefWindowProcW(hwnd, msg, wp, lp) };
            }
            LRESULT(0)
        }
        // Letting go of Alt must not start menu mode: it would swallow the
        // first click.
        WM_SYSKEYUP | WM_SYSCHAR => LRESULT(0),
        // Alt+F4. Windows would only destroy the window: nobody would learn
        // that the capture is over.
        WM_CLOSE => {
            finish(false);
            LRESULT(0)
        }
        WM_PAINT => {
            with(|o| unsafe { paint(o) });
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
}

/// The rectangles making up a region.
unsafe fn region_rects(rgn: HRGN) -> Vec<RECT> {
    unsafe {
        let size = GetRegionData(rgn, 0, None);
        if size == 0 {
            return Vec::new();
        }
        // u32 storage keeps RGNDATA's alignment.
        let mut buf = vec![0u32; (size as usize).div_ceil(4)];
        let data = buf.as_mut_ptr() as *mut RGNDATA;
        if GetRegionData(rgn, size, Some(data)) == 0 {
            return Vec::new();
        }
        let header: RGNDATAHEADER = (*data).rdh;
        let rects = (data as *const u8).add(header.dwSize as usize) as *const RECT;
        std::slice::from_raw_parts(rects, header.nCount as usize).to_vec()
    }
}

unsafe fn paint(o: &mut Overlay) {
    unsafe {
        // Paint the update region rectangle by rectangle, not its bounding
        // box: while dragging it is a few thin strips.
        let rgn = CreateRectRgn(0, 0, 0, 0);
        GetUpdateRgn(o.hwnd, rgn, false);
        let mut ps = PAINTSTRUCT::default();
        let hdc = BeginPaint(o.hwnd, &mut ps);
        let rects = region_rects(rgn);
        let _ = DeleteObject(rgn.into());
        if rects.is_empty() {
            render(o, ps.rcPaint, hdc);
        }
        for r in rects {
            render(o, r, hdc);
        }
        let _ = EndPaint(o.hwnd, &ps);
    }
}

/// Compose rectangle `r` of the overlay and copy it to `dest` at the same
/// position, one band of rows at a time.
unsafe fn render(o: &mut Overlay, r: RECT, dest: HDC) {
    let r = clip(r, o.shot.w, o.shot.h);
    if r.right <= r.left || r.bottom <= r.top {
        return;
    }
    let w = o.shot.w as usize;
    let band_stride = w * 4;
    let mut top = r.top;
    while top < r.bottom {
        let b = RECT { left: r.left, top, right: r.right, bottom: (top + BAND).min(r.bottom) };
        let (bw, bh) = (b.right - b.left, b.bottom - b.top);

        // Pixels: bright inside the selection, dimmed outside.
        let src = o.shot.bgra();
        let dst = o.band.pixels_mut();
        for y in b.top..b.bottom {
            let s_row = &src[(y as usize * w + b.left as usize) * 4..(y as usize * w + b.right as usize) * 4];
            let d_row = &mut dst[(y - b.top) as usize * band_stride..][..bw as usize * 4];
            // The selection's span on this row, relative to the band.
            let (x0, x1) = match o.sel {
                Some(s) if y >= s.top && y < s.bottom => (
                    (s.left.clamp(b.left, b.right) - b.left) as usize * 4,
                    (s.right.clamp(b.left, b.right) - b.left) as usize * 4,
                ),
                _ => (0, 0),
            };
            for (d, s) in d_row[..x0].iter_mut().zip(&s_row[..x0]) {
                *d = o.dim[*s as usize];
            }
            d_row[x0..x1].copy_from_slice(&s_row[x0..x1]);
            for (d, s) in d_row[x1..].iter_mut().zip(&s_row[x1..]) {
                *d = o.dim[*s as usize];
            }
        }

        // Border and labels, drawn in overlay coordinates.
        unsafe {
            let dc = o.band.dc;
            let _ = SetViewportOrgEx(dc, -b.left, -b.top, None);
            if let Some(s) = o.sel {
                let pen = CreatePen(PS_SOLID, o.border_width(), ACCENT);
                let old_pen = SelectObject(dc, pen.into());
                let old_brush = SelectObject(dc, GetStockObject(NULL_BRUSH));
                let _ = Rectangle(dc, s.left, s.top, s.right + 1, s.bottom + 1);
                SelectObject(dc, old_brush);
                SelectObject(dc, old_pen);
                let _ = DeleteObject(pen.into());
                let (text, lr) = o.label(s);
                if intersects(lr, b) {
                    draw_label(dc, o.font, &text, lr, o.scale);
                }
            }
            let hr = o.hint_rect;
            let covered = o.sel.is_some_and(|s| intersects(s, hr));
            if !covered && intersects(hr, b) {
                draw_label(dc, o.font, &o.hint, hr, o.scale);
            }
            let _ = SetViewportOrgEx(dc, 0, 0, None);
            let _ = BitBlt(dest, b.left, b.top, bw, bh, Some(dc), 0, 0, SRCCOPY);
        }
        top = b.bottom;
    }
}

unsafe fn label_size(dc: HDC, font: HFONT, text: &str, scale: f32) -> (i32, i32) {
    unsafe {
        let old = SelectObject(dc, font.into());
        let mut wide: Vec<u16> = text.encode_utf16().collect();
        let mut r = RECT::default();
        DrawTextW(dc, &mut wide, &mut r, DT_CALCRECT | DT_SINGLELINE | DT_NOPREFIX);
        SelectObject(dc, old);
        let (px, py) = ((10.0 * scale) as i32, (5.0 * scale) as i32);
        (r.right - r.left + 2 * px, r.bottom - r.top + 2 * py)
    }
}

unsafe fn draw_label(dc: HDC, font: HFONT, text: &str, r: RECT, scale: f32) {
    unsafe {
        let brush = CreateSolidBrush(COLORREF(0x0020_2020));
        let old_brush = SelectObject(dc, brush.into());
        let old_pen = SelectObject(dc, GetStockObject(NULL_PEN));
        let rad = (8.0 * scale) as i32;
        let _ = RoundRect(dc, r.left, r.top, r.right + 1, r.bottom + 1, rad, rad);
        SelectObject(dc, old_pen);
        SelectObject(dc, old_brush);
        let _ = DeleteObject(brush.into());

        let old_font = SelectObject(dc, font.into());
        SetBkMode(dc, TRANSPARENT);
        SetTextColor(dc, COLORREF(0x00F0_F0F0));
        let mut wide: Vec<u16> = text.encode_utf16().collect();
        let mut r = r;
        DrawTextW(dc, &mut wide, &mut r, DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX);
        SelectObject(dc, old_font);
    }
}

/// `pixust-daemon --selftest`: open the overlay over a real capture, select
/// a rectangle and check the result. Never touches the clipboard or disk;
/// prints numbers only, never pixel contents.
///
/// Checks: composed pixels (bright inside, dimmed outside), that growing
/// the selection invalidates the new strip but not the rest of the screen,
/// and the size of the buffers the overlay holds.
pub fn selftest() -> Result<String, String> {
    use std::time::Instant;
    use windows::Win32::Graphics::Gdi::PtInRegion;
    let t = Instant::now();
    let windows = crate::capture::window_rects();
    let hdr = crate::hdr::monitors();
    let shot = crate::capture::grab(&hdr).ok_or("grab failed")?;
    let grab_ms = t.elapsed().as_secs_f32() * 1000.0;
    let (w, h) = (shot.w, shot.h);
    let n_windows = windows.len();
    let t = Instant::now();
    show(shot, windows, |_| {});
    let show_ms = t.elapsed().as_secs_f32() * 1000.0; // includes the first paint

    let hwnd = with(|o| o.hwnd).ok_or("no overlay")?;
    // A selection well away from the hint and with room for the label.
    let sel = RECT { left: w / 4, top: h / 3, right: w / 2, bottom: h * 2 / 3 };
    set_sel(Some(sel));
    unsafe {
        let _ = UpdateWindow(hwnd);
    }
    // Grow it by 10 px to the right and check what gets invalidated.
    let grown = RECT { right: sel.right + 10, ..sel };
    set_sel(Some(grown));
    let (in_strip, far_away) = unsafe {
        let rgn = CreateRectRgn(0, 0, 0, 0);
        GetUpdateRgn(hwnd, rgn, false);
        let strip = PtInRegion(rgn, sel.right + 5, (sel.top + sel.bottom) / 2).as_bool();
        let far = PtInRegion(rgn, w * 7 / 8, h / 8).as_bool() || PtInRegion(rgn, sel.left + 40, sel.top + 40).as_bool();
        let _ = DeleteObject(rgn.into());
        let _ = UpdateWindow(hwnd);
        (strip, far)
    };

    // Drag cost: grow the selection by 10 px 50 times, painting each step.
    let t = Instant::now();
    for i in 1..=50 {
        set_sel(Some(RECT { right: grown.right + i * 10, bottom: grown.bottom + i * 4, ..grown }));
        unsafe {
            let _ = UpdateWindow(hwnd);
        }
    }
    let drag_ms = t.elapsed().as_secs_f32() * 1000.0 / 50.0;
    set_sel(Some(grown));
    unsafe {
        let _ = UpdateWindow(hwnd);
    }

    let report = with(|o| unsafe {
        // Compose the whole screen into a test buffer and sample it.
        let test = Dib::new(w, h).ok_or("test buffer")?;
        render(o, RECT { left: 0, top: 0, right: w, bottom: h }, test.dc);
        let out = test.pixels();
        let src = o.shot.bgra();
        let at = |x: i32, y: i32| (y * w + x) as usize * 4;
        let (mut bad_in, mut bad_out, mut n) = (0, 0, 0);
        for i in 0..200 {
            let x = grown.left + 8 + (i * 37) % (grown.right - grown.left - 16);
            let y = grown.top + 8 + (i * 53) % (grown.bottom - grown.top - 16);
            if out[at(x, y)..at(x, y) + 3] != src[at(x, y)..at(x, y) + 3] {
                bad_in += 1;
            }
            // Outside: right half, lower part (no hint, no label there).
            let ox = w * 3 / 4 + (i * 29) % (w / 4 - 8);
            let oy = h * 3 / 4 + (i * 31) % (h / 4 - 8);
            for c in 0..3 {
                if out[at(ox, oy) + c] != o.dim[src[at(ox, oy) + c] as usize] {
                    bad_out += 1;
                }
            }
            n += 1;
        }
        let crop = o.shot.crop_rgba(grown).map(|i| i.dimensions());
        let band_mb = (o.band.w * o.band.h * 4) as f32 / 1048576.0;
        let shot_mb = (w * h * 4) as f32 / 1048576.0;
        Ok::<_, String>(format!(
            "virtual screen {w}x{h}, HDR monitors {}, windows {n_windows}, grab {grab_ms:.0} ms, overlay shown and painted {show_ms:.0} ms, \
             samples {n}: inside mismatches {bad_in}, outside mismatches {bad_out}, crop {crop:?}, \
             invalidation: strip {in_strip}, untouched areas clean {}, drag repaint {drag_ms:.2} ms/move, buffers: capture {shot_mb:.0} MB + band {band_mb:.1} MB",
            hdr.len(),
            !far_away
        ))
    })
    .ok_or("no overlay")??;
    finish(false);
    Ok(report)
}
