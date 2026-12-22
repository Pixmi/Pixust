//! The clipboard, on a window station of our own: that has a clipboard of
//! its own, so the user's is neither read nor replaced. The station belongs
//! to the process, which is why this is a test program by itself.

#![cfg(windows)]

use image::{Rgba, RgbaImage};
use pixust_win::{Pasted, copy_image, paste};
use windows::{
    Win32::{
        Foundation::{GlobalFree, HANDLE},
        System::{
            DataExchange::{CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData},
            Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock},
            StationsAndDesktops::{CreateWindowStationW, SetProcessWindowStation},
        },
    },
    core::PCWSTR,
};

fn put(format: u32, data: &[u8]) {
    unsafe {
        let mem = GlobalAlloc(GMEM_MOVEABLE, data.len()).unwrap();
        std::ptr::copy_nonoverlapping(data.as_ptr(), GlobalLock(mem).cast(), data.len());
        let _ = GlobalUnlock(mem);
        OpenClipboard(None).unwrap();
        EmptyClipboard().unwrap();
        if SetClipboardData(format, Some(HANDLE(mem.0))).is_err() {
            let _ = GlobalFree(Some(mem));
            panic!("SetClipboardData");
        }
        CloseClipboard().unwrap();
    }
}

fn utf16(s: &str) -> Vec<u8> {
    s.encode_utf16().flat_map(u16::to_le_bytes).collect()
}

#[test]
fn copy_and_paste() {
    unsafe {
        let Ok(station) = CreateWindowStationW(PCWSTR::null(), 0, 0x37F, None) else {
            eprintln!("skipped: no window station");
            return;
        };
        SetProcessWindowStation(station).unwrap();
        // Some systems refuse the clipboard to a station that is not the
        // interactive one: nothing to test there without the user's.
        if OpenClipboard(None).is_err() {
            eprintln!("skipped: no clipboard on a window station of our own");
            return;
        }
        CloseClipboard().unwrap();
    }

    put(13, &utf16("text\0"));
    assert!(matches!(paste(), Ok(None)), "text is not an image");

    // What we copy comes back unchanged, transparency included.
    let img = RgbaImage::from_fn(7, 5, |x, y| Rgba([x as u8 * 30, y as u8 * 50, 9, if x == 0 { 128 } else { 255 }]));
    copy_image(&img, Some(&pixust_core_png(&img))).unwrap();
    match paste() {
        Ok(Some(Pasted::Image(p))) => assert_eq!(p, img),
        _ => panic!("no image"),
    }

    // A plain bottom-up 24-bit bitmap, as other programs put there.
    let mut dib = vec![0u8; 40 + 12 * 2];
    dib[0] = 40;
    dib[4] = 3;
    dib[8] = 2;
    dib[12] = 1;
    dib[14] = 24;
    dib[40 + 12 + 2] = 255; // red, first pixel of the last row: top left
    put(8, &dib);
    match paste() {
        Ok(Some(Pasted::Image(p))) => {
            assert_eq!(p.dimensions(), (3, 2));
            assert_eq!(p.get_pixel(0, 0).0, [255, 0, 0, 255]);
            assert_eq!(p.get_pixel(0, 1).0, [0, 0, 0, 255]);
        }
        _ => panic!("no image"),
    }

    // Files copied in Explorer.
    let mut drop = vec![0u8; 20];
    drop[0] = 20;
    drop[16] = 1;
    drop.extend(utf16("C:\\圖 1.png\0C:\\b.txt\0\0"));
    put(15, &drop);
    match paste() {
        Ok(Some(Pasted::Files(f))) => assert_eq!(f, ["C:\\圖 1.png", "C:\\b.txt"].map(std::path::PathBuf::from)),
        _ => panic!("no files"),
    }
}

fn pixust_core_png(img: &RgbaImage) -> Vec<u8> {
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png).unwrap();
    out.into_inner()
}
