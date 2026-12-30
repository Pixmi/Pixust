//! Windows helpers shared by the editor and the daemon.

use std::path::PathBuf;

use image::RgbaImage;

#[cfg(windows)]
pub mod assoc;
#[cfg(windows)]
pub mod dialog;
pub mod hdr;
#[cfg(windows)]
pub mod install;
#[cfg(windows)]
pub mod reg;
#[cfg(windows)]
pub mod settings;
#[cfg(windows)]
pub mod update;
#[cfg(windows)]
pub mod wic;
#[cfg(windows)]
pub mod window;

/// Lines that Windows scrolls per wheel notch (Settings > Mouse), which GPUI
/// multiplies wheel movement by. 0: scrolling is off.
#[cfg(windows)]
pub fn wheel_scroll_lines() -> u32 {
    use windows::Win32::UI::WindowsAndMessaging::{
        SPI_GETWHEELSCROLLLINES, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW,
    };
    let mut lines = 3u32;
    unsafe {
        let _ = SystemParametersInfoW(
            SPI_GETWHEELSCROLLLINES,
            0,
            Some(&mut lines as *mut u32 as *mut _),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        );
    }
    lines
}

/// Where screenshots are kept: the folder chosen in the settings, or
/// `Pictures\Pixust` when there is none or it cannot be created (a drive
/// that is gone). Created on demand.
pub fn screenshot_dir() -> PathBuf {
    #[cfg(windows)]
    if let Some(dir) = settings::save_folder()
        && std::fs::create_dir_all(&dir).is_ok()
    {
        return dir;
    }
    let dir = default_screenshot_dir();
    let _ = std::fs::create_dir_all(&dir);
    dir
}

/// `Pictures\Pixust`, whether it exists or not.
pub fn default_screenshot_dir() -> PathBuf {
    pictures_dir().unwrap_or_else(std::env::temp_dir).join("Pixust")
}

#[cfg(windows)]
fn pictures_dir() -> Option<PathBuf> {
    known_folder(&windows::Win32::UI::Shell::FOLDERID_Pictures)
}

#[cfg(windows)]
fn known_folder(id: &windows::core::GUID) -> Option<PathBuf> {
    use windows::Win32::{
        System::Com::CoTaskMemFree,
        UI::Shell::{KNOWN_FOLDER_FLAG, SHGetKnownFolderPath},
    };
    unsafe {
        let p = SHGetKnownFolderPath(id, KNOWN_FOLDER_FLAG(0), None).ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as *const _));
        s.map(PathBuf::from)
    }
}

/// Where Windows keeps "Use the Print screen key to open screen capture".
#[cfg(windows)]
pub const KEYBOARD_SETTINGS: windows::core::PCWSTR = windows::core::w!("ms-settings:easeofaccess-keyboard");

/// Open a URI or file with whatever handles it.
#[cfg(windows)]
pub fn shell_open(target: windows::core::PCWSTR) {
    use windows::Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL};
    unsafe {
        ShellExecuteW(None, windows::core::w!("open"), target, None, None, SW_SHOWNORMAL);
    }
}

/// Move a file to the Recycle Bin. Where it cannot go there (a network
/// drive, say), Windows asks before deleting it for good. `Ok(false)`: the
/// answer was no, and the file is still there.
#[cfg(windows)]
pub fn recycle(path: &std::path::Path, owner: Option<isize>) -> Result<bool, String> {
    use std::os::windows::ffi::OsStrExt;
    use windows::Win32::{
        Foundation::{HWND, WIN32_ERROR},
        UI::Shell::{
            FO_DELETE, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_SILENT, FOF_WANTNUKEWARNING, SHFILEOPSTRUCTW,
            SHFileOperationW,
        },
    };
    // A list of paths, each ended by a nul, the list by another.
    let mut from: Vec<u16> = path.as_os_str().encode_wide().collect();
    from.extend([0, 0]);
    let mut op = SHFILEOPSTRUCTW {
        hwnd: HWND(owner.unwrap_or(0) as _),
        wFunc: FO_DELETE,
        pFrom: windows::core::PCWSTR(from.as_ptr()),
        fFlags: (FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_WANTNUKEWARNING | FOF_SILENT | FOF_NOERRORUI).0 as u16,
        ..Default::default()
    };
    let code = unsafe { SHFileOperationW(&mut op) };
    if op.fAnyOperationsAborted.as_bool() {
        return Ok(false);
    }
    // SHFileOperation's own codes (DE_*, 0x71 to 0x88 and others) read as
    // unrelated Win32 errors: those get no message (`Err` empty).
    const OWN_CODES: [i32; 4] = [0xB7, 0x402, 0x10000, 0x10074];
    match code {
        0 if path.exists() => Err(String::new()),
        0 => Ok(true),
        c if (0x71..=0x88).contains(&c) || OWN_CODES.contains(&c) => Err(String::new()),
        c => Err(windows::core::Error::from(WIN32_ERROR(c as u32)).message()),
    }
}

/// Open a web page in the default browser.
#[cfg(windows)]
pub fn open_url(url: &str) {
    shell_open(windows::core::PCWSTR(windows::core::HSTRING::from(url).as_ptr()));
}

#[cfg(not(windows))]
fn pictures_dir() -> Option<PathBuf> {
    std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Pictures"))
}

/// Another app may hold the clipboard for a moment: retry briefly.
#[cfg(windows)]
unsafe fn open_clipboard() -> Result<(), String> {
    for _ in 0..10 {
        if unsafe { windows::Win32::System::DataExchange::OpenClipboard(None) }.is_ok() {
            return Ok(());
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    Err("the clipboard is in use by another app".into())
}

/// Put an image on the clipboard as both `CF_DIB` (what Paint, Office and
/// most apps read) and `PNG` (keeps transparency for apps that support it).
#[cfg(windows)]
pub fn copy_image(img: &RgbaImage, png: Option<&[u8]>) -> Result<(), String> {
    use windows::Win32::{
        Foundation::{GlobalFree, HANDLE, HGLOBAL},
        System::{
            DataExchange::{
                CloseClipboard, EmptyClipboard, RegisterClipboardFormatW, SetClipboardData,
            },
            Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock},
            Ole::CF_DIB,
        },
    };
    use windows::core::w;

    /// Allocate movable global memory of `len` bytes and let `fill` write it.
    unsafe fn global(len: usize, fill: impl FnOnce(&mut [u8])) -> Result<HGLOBAL, String> {
        unsafe {
            let h = GlobalAlloc(GMEM_MOVEABLE, len).map_err(|e| e.to_string())?;
            let p = GlobalLock(h) as *mut u8;
            if p.is_null() {
                let _ = GlobalFree(Some(h));
                return Err("GlobalLock failed".into());
            }
            fill(std::slice::from_raw_parts_mut(p, len));
            let _ = GlobalUnlock(h);
            Ok(h)
        }
    }

    unsafe {
        open_clipboard()?;
        let result = (|| {
            EmptyClipboard().map_err(|e| e.to_string())?;
            // The DIB is written straight into the clipboard memory: no
            // intermediate buffer.
            let h = global(dib_len(img), |out| write_dib(img, out))?;
            if SetClipboardData(CF_DIB.0 as u32, Some(HANDLE(h.0))).is_err() {
                let _ = GlobalFree(Some(h));
                return Err("SetClipboardData(CF_DIB) failed".to_string());
            }
            if let Some(png) = png {
                let fmt = RegisterClipboardFormatW(w!("PNG"));
                let h = global(png.len(), |out| out.copy_from_slice(png))?;
                if SetClipboardData(fmt, Some(HANDLE(h.0))).is_err() {
                    let _ = GlobalFree(Some(h));
                }
            }
            Ok(())
        })();
        let _ = CloseClipboard();
        result
    }
}

#[cfg(not(windows))]
pub fn copy_image(_img: &RgbaImage, _png: Option<&[u8]>) -> Result<(), String> {
    Err("clipboard not implemented on this platform".into())
}

/// What was on the clipboard.
pub enum Pasted {
    Image(RgbaImage),
    /// Files copied in Explorer.
    Files(Vec<PathBuf>),
}

/// Read an image or files from the clipboard. `None`: neither is there.
#[cfg(windows)]
pub fn paste() -> Result<Option<Pasted>, String> {
    use windows::Win32::{
        Foundation::HGLOBAL,
        System::{
            DataExchange::{CloseClipboard, GetClipboardData, RegisterClipboardFormatW},
            Memory::{GlobalLock, GlobalSize, GlobalUnlock},
            Ole::{CF_DIB, CF_DIBV5, CF_HDROP},
        },
        UI::Shell::{DragQueryFileW, HDROP},
    };
    use windows::core::w;

    /// Copy out one format's bytes.
    unsafe fn bytes(format: u32) -> Option<Vec<u8>> {
        unsafe {
            let h = HGLOBAL(GetClipboardData(format).ok()?.0);
            let p = GlobalLock(h) as *const u8;
            if p.is_null() {
                return None;
            }
            let v = std::slice::from_raw_parts(p, GlobalSize(h)).to_vec();
            let _ = GlobalUnlock(h);
            Some(v)
        }
    }

    // Only copy while the clipboard is open; decode after closing it.
    let (png, files, dib) = unsafe {
        open_clipboard()?;
        let png = bytes(RegisterClipboardFormatW(w!("PNG")));
        let mut files = Vec::new();
        if png.is_none()
            && let Ok(h) = GetClipboardData(CF_HDROP.0 as u32)
        {
            let drop = HDROP(h.0);
            for i in 0..DragQueryFileW(drop, u32::MAX, None) {
                let mut buf = vec![0u16; DragQueryFileW(drop, i, None) as usize + 1];
                let n = DragQueryFileW(drop, i, Some(&mut buf)) as usize;
                files.push(PathBuf::from(String::from_utf16_lossy(&buf[..n])));
            }
        }
        let dib = if files.is_empty() {
            bytes(CF_DIBV5.0 as u32).or_else(|| bytes(CF_DIB.0 as u32))
        } else {
            None
        };
        let _ = CloseClipboard();
        (png, files, dib)
    };
    if !files.is_empty() {
        return Ok(Some(Pasted::Files(files)));
    }
    if let Some(img) = png.and_then(|b| image::load_from_memory(&b).ok()) {
        return Ok(Some(Pasted::Image(img.into_rgba8())));
    }
    dib.map(|b| read_dib(&b).map(Pasted::Image)).transpose()
}

/// Decode a packed DIB of any kind.
pub fn read_dib(dib: &[u8]) -> Result<RgbaImage, String> {
    use image::ImageDecoder;
    let decoder = image::codecs::bmp::BmpDecoder::new_without_file_header(std::io::Cursor::new(dib)).and_then(|mut d| {
        d.set_limits(image::Limits::default())?;
        Ok(d)
    });
    let mut img = decoder.and_then(image::DynamicImage::from_decoder).map_err(|e| e.to_string())?.into_rgba8();
    // Many programs leave the fourth byte zero without meaning "transparent".
    if img.pixels().all(|p| p.0[3] == 0) {
        img.pixels_mut().for_each(|p| p.0[3] = 255);
    }
    Ok(img)
}

/// Size of the packed DIB that [`write_dib`] writes.
pub fn dib_len(img: &RgbaImage) -> usize {
    40 + img.as_raw().len()
}

/// Write a packed bottom-up 32-bit DIB (BITMAPINFOHEADER, then BGRA rows)
/// into `out`, which must be [`dib_len`] bytes.
pub fn write_dib(img: &RgbaImage, out: &mut [u8]) {
    let (w, h) = img.dimensions();
    let (header, pixels) = out.split_at_mut(40);
    let fields: [&[u8]; 8] = [
        &40u32.to_le_bytes(), // biSize
        &(w as i32).to_le_bytes(),
        &(h as i32).to_le_bytes(), // positive = bottom-up
        &1u16.to_le_bytes(),       // planes
        &32u16.to_le_bytes(),      // bit count
        &0u32.to_le_bytes(),       // BI_RGB
        &w.saturating_mul(h).saturating_mul(4).to_le_bytes(),
        &[0u8; 16], // ppm x/y, colors used/important
    ];
    let mut at = 0;
    for f in fields {
        header[at..at + f.len()].copy_from_slice(f);
        at += f.len();
    }
    let stride = w as usize * 4;
    let rows = img.as_raw().chunks_exact(stride).rev();
    for (dst, src) in pixels.chunks_exact_mut(stride).zip(rows) {
        for (d, s) in dst.as_chunks_mut::<4>().0.iter_mut().zip(src.as_chunks::<4>().0) {
            d.copy_from_slice(&[s[2], s[1], s[0], s[3]]);
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn dib_layout() {
        let mut img = image::RgbaImage::new(2, 2);
        img.put_pixel(0, 1, image::Rgba([1, 2, 3, 255])); // bottom-left
        let mut d = vec![0; super::dib_len(&img)];
        super::write_dib(&img, &mut d);
        assert_eq!(d.len(), 40 + 16);
        assert_eq!(&d[40..44], &[3, 2, 1, 255], "first row in a DIB is the bottom one, BGRA");
        assert_eq!(&d[0..12], &[40, 0, 0, 0, 2, 0, 0, 0, 2, 0, 0, 0], "biSize, width, positive height");
        assert_eq!(&d[14..16], &[32, 0], "32 bits per pixel");
    }

    #[test]
    fn dib_reads_back() {
        let mut img = image::RgbaImage::from_pixel(3, 2, image::Rgba([9, 8, 7, 255]));
        img.put_pixel(2, 0, image::Rgba([1, 2, 3, 255]));
        let mut d = vec![0; super::dib_len(&img)];
        super::write_dib(&img, &mut d);
        assert_eq!(super::read_dib(&d).unwrap(), img);
        // The same with the alpha bytes left at zero.
        d[40..].as_chunks_mut::<4>().0.iter_mut().for_each(|p| p[3] = 0);
        assert_eq!(super::read_dib(&d).unwrap(), img);
    }

    #[test]
    fn dib_24_bit_top_down() {
        // 1×2, negative height: the first row is the top one. Rows pad to 4 bytes.
        let mut d = Vec::new();
        d.extend(40u32.to_le_bytes());
        d.extend(1i32.to_le_bytes());
        d.extend((-2i32).to_le_bytes());
        d.extend(1u16.to_le_bytes());
        d.extend(24u16.to_le_bytes());
        d.extend([0u8; 24]);
        d.extend([3, 2, 1, 0, 6, 5, 4, 0]);
        let img = super::read_dib(&d).unwrap();
        assert_eq!(img.get_pixel(0, 0).0, [1, 2, 3, 255]);
        assert_eq!(img.get_pixel(0, 1).0, [4, 5, 6, 255]);
    }
}
