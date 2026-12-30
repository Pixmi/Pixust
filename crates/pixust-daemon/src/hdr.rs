//! Screenshots of monitors in HDR mode.
//!
//! GDI sees an HDR desktop through a lossy conversion: colours come out
//! washed out or too bright. Here those monitors are read in their own format
//! (half-float scRGB) and converted so ordinary windows get exactly the
//! colours they were drawn with.
//!
//! The graphics DLLs are loaded on demand: without an HDR monitor they never
//! enter the process.

use std::time::{Duration, Instant};

use windows::{
    Win32::{
        Devices::Display::{
            DISPLAYCONFIG_DEVICE_INFO_GET_ADVANCED_COLOR_INFO, DISPLAYCONFIG_DEVICE_INFO_GET_SDR_WHITE_LEVEL,
            DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME, DISPLAYCONFIG_DEVICE_INFO_HEADER,
            DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO, DISPLAYCONFIG_MODE_INFO, DISPLAYCONFIG_PATH_INFO,
            DISPLAYCONFIG_SDR_WHITE_LEVEL, DISPLAYCONFIG_SOURCE_DEVICE_NAME, DisplayConfigGetDeviceInfo,
            GetDisplayConfigBufferSizes, QDC_ONLY_ACTIVE_PATHS, QueryDisplayConfig,
        },
        Foundation::{HMODULE, LUID},
        Graphics::{
            Direct3D::D3D_DRIVER_TYPE_UNKNOWN,
            Direct3D11::{
                D3D11_CPU_ACCESS_READ, D3D11_MAP_READ, D3D11_MAPPED_SUBRESOURCE,
                D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC, D3D11_USAGE_STAGING, ID3D11Device, ID3D11DeviceContext,
                ID3D11Texture2D,
            },
            Dxgi::{
                Common::{
                    DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020, DXGI_FORMAT_R16G16B16A16_FLOAT,
                    DXGI_MODE_ROTATION_ROTATE90, DXGI_MODE_ROTATION_ROTATE180, DXGI_MODE_ROTATION_ROTATE270,
                },
                DXGI_OUTDUPL_FRAME_INFO, IDXGIAdapter1, IDXGIFactory1, IDXGIOutput6,
            },
        },
        System::LibraryLoader::{GetProcAddress, LoadLibraryW},
    },
    core::{GUID, HRESULT, Interface, s, w},
};

use crate::capture::Shot;

/// A monitor in HDR mode.
pub struct HdrMonitor {
    /// GDI device name (`\\.\DISPLAY1`), zero-padded.
    device: [u16; 32],
    /// Brightness of ordinary white, in units of 80 nits.
    white: f32,
}

/// The monitors now in HDR mode. Cheap: asks the display configuration only.
pub fn monitors() -> Vec<HdrMonitor> {
    fn header<T>(kind: i32, adapter: LUID, id: u32) -> DISPLAYCONFIG_DEVICE_INFO_HEADER {
        DISPLAYCONFIG_DEVICE_INFO_HEADER {
            r#type: windows::Win32::Devices::Display::DISPLAYCONFIG_DEVICE_INFO_TYPE(kind),
            size: size_of::<T>() as u32,
            adapterId: adapter,
            id,
        }
    }
    unsafe {
        let (mut np, mut nm) = (0, 0);
        if GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut np, &mut nm).is_err() {
            return Vec::new();
        }
        let mut paths = vec![DISPLAYCONFIG_PATH_INFO::default(); np as usize];
        let mut modes = vec![DISPLAYCONFIG_MODE_INFO::default(); nm as usize];
        if QueryDisplayConfig(
            QDC_ONLY_ACTIVE_PATHS,
            &mut np,
            paths.as_mut_ptr(),
            &mut nm,
            modes.as_mut_ptr(),
            None,
        )
        .is_err()
        {
            return Vec::new();
        }
        paths[..np as usize]
            .iter()
            .filter_map(|p| {
                let (target, source) = (p.targetInfo, p.sourceInfo);
                let mut color = DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO {
                    header: header::<DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO>(
                        DISPLAYCONFIG_DEVICE_INFO_GET_ADVANCED_COLOR_INFO.0,
                        target.adapterId,
                        target.id,
                    ),
                    ..Default::default()
                };
                let enabled = DisplayConfigGetDeviceInfo(&mut color.header) == 0 && color.Anonymous.value & 0b10 != 0;
                if !enabled {
                    return None;
                }
                let mut white = DISPLAYCONFIG_SDR_WHITE_LEVEL {
                    header: header::<DISPLAYCONFIG_SDR_WHITE_LEVEL>(
                        DISPLAYCONFIG_DEVICE_INFO_GET_SDR_WHITE_LEVEL.0,
                        target.adapterId,
                        target.id,
                    ),
                    ..Default::default()
                };
                let white = if DisplayConfigGetDeviceInfo(&mut white.header) == 0 && white.SDRWhiteLevel > 0 {
                    white.SDRWhiteLevel as f32 / 1000.0
                } else {
                    1.0
                };
                let mut name = DISPLAYCONFIG_SOURCE_DEVICE_NAME {
                    header: header::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>(
                        DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME.0,
                        source.adapterId,
                        source.id,
                    ),
                    ..Default::default()
                };
                (DisplayConfigGetDeviceInfo(&mut name.header) == 0)
                    .then_some(HdrMonitor { device: name.viewGdiDeviceName, white })
            })
            .collect()
    }
}

/// Replace the HDR monitors' part of a GDI screenshot with properly converted
/// pixels. Returns how many were; the others keep what GDI gave.
pub fn refine(shot: &mut Shot, monitors: &[HdrMonitor]) -> usize {
    if monitors.is_empty() {
        return 0;
    }
    unsafe { refine_all(shot, monitors, false) }.unwrap_or(0)
}

type CreateFactory = unsafe extern "system" fn(*const GUID, *mut *mut core::ffi::c_void) -> HRESULT;
type CreateDevice = unsafe extern "system" fn(
    *mut core::ffi::c_void, // adapter
    i32,                    // driver type
    HMODULE,
    u32,        // flags
    *const i32, // feature levels
    u32,
    u32, // SDK version
    *mut Option<ID3D11Device>,
    *mut i32,
    *mut Option<ID3D11DeviceContext>,
) -> HRESULT;

/// `sdr_too` is for tests: the same path must reproduce an ordinary desktop.
unsafe fn refine_all(shot: &mut Shot, monitors: &[HdrMonitor], sdr_too: bool) -> Option<usize> {
    unsafe {
        let dxgi = LoadLibraryW(w!("dxgi.dll")).ok()?;
        let create: CreateFactory = std::mem::transmute(GetProcAddress(dxgi, s!("CreateDXGIFactory1"))?);
        let mut raw = std::ptr::null_mut();
        create(&IDXGIFactory1::IID, &mut raw).ok().ok()?;
        let factory = IDXGIFactory1::from_raw(raw);

        let mut done = 0;
        for a in 0.. {
            let Ok(adapter) = factory.EnumAdapters1(a) else { break };
            for o in 0.. {
                let Ok(output) = adapter.EnumOutputs(o) else { break };
                let Ok(output) = output.cast::<IDXGIOutput6>() else { continue };
                let Ok(desc) = output.GetDesc1() else { continue };
                let Some(m) = monitors.iter().find(|m| m.device == desc.DeviceName) else { continue };
                if (sdr_too || desc.ColorSpace == DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020)
                    && refine_one(shot, &adapter, &output, m.white).is_some()
                {
                    done += 1;
                }
            }
        }
        Some(done)
    }
}

unsafe fn refine_one(shot: &mut Shot, adapter: &IDXGIAdapter1, output: &IDXGIOutput6, white: f32) -> Option<()> {
    unsafe {
        let d3d = LoadLibraryW(w!("d3d11.dll")).ok()?;
        let create: CreateDevice = std::mem::transmute(GetProcAddress(d3d, s!("D3D11CreateDevice"))?);
        let (mut device, mut context) = (None::<ID3D11Device>, None::<ID3D11DeviceContext>);
        create(
            adapter.as_raw(),
            D3D_DRIVER_TYPE_UNKNOWN.0,
            HMODULE::default(),
            0,
            std::ptr::null(),
            0,
            D3D11_SDK_VERSION,
            &mut device,
            std::ptr::null_mut(),
            &mut context,
        )
        .ok()
        .ok()?;
        let (device, context) = (device?, context?);

        let dup = output.DuplicateOutput1(&device, 0, &[DXGI_FORMAT_R16G16B16A16_FLOAT]).ok()?;
        // Duplication usually starts with an empty frame, before the first one
        // with the desktop in it: wait for that. If none comes, keep what GDI
        // gave.
        let deadline = Instant::now() + Duration::from_millis(500);
        let (staging, map, td) = loop {
            let left = deadline.saturating_duration_since(Instant::now()).as_millis() as u32;
            let (mut info, mut frame) = (DXGI_OUTDUPL_FRAME_INFO::default(), None);
            dup.AcquireNextFrame(left, &mut info, &mut frame).ok()?;
            let texture: ID3D11Texture2D = frame?.cast().ok()?;
            let mut td = D3D11_TEXTURE2D_DESC::default();
            texture.GetDesc(&mut td);
            if td.Format != DXGI_FORMAT_R16G16B16A16_FLOAT {
                return None;
            }
            let staging_desc = D3D11_TEXTURE2D_DESC {
                Usage: D3D11_USAGE_STAGING,
                BindFlags: 0,
                CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                MiscFlags: 0,
                MipLevels: 1,
                ArraySize: 1,
                ..td
            };
            let mut staging = None;
            device.CreateTexture2D(&staging_desc, None, Some(&mut staging)).ok()?;
            let staging = staging?;
            context.CopyResource(&staging, &texture);
            let mut map = D3D11_MAPPED_SUBRESOURCE::default();
            context.Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut map)).ok()?;
            let _ = dup.ReleaseFrame();
            if !is_black(&map, &td) {
                break (staging, map, td);
            }
            context.Unmap(&staging, 0);
            // Shown on the screen, so the screen really is black.
            if info.LastPresentTime != 0 {
                return None;
            }
        };

        let desc = output.GetDesc1().ok()?;
        let (tw, th, pitch) = (td.Width as usize, td.Height as usize, map.RowPitch as usize);
        let pixels = std::slice::from_raw_parts(map.pData as *const u8, pitch * th);
        let turns = match desc.Rotation {
            DXGI_MODE_ROTATION_ROTATE90 => 1,
            DXGI_MODE_ROTATION_ROTATE180 => 2,
            DXGI_MODE_ROTATION_ROTATE270 => 3,
            _ => 0,
        };
        let lut = pixust_win::hdr::screen_lut(white);
        let r = desc.DesktopCoordinates;
        let (sw, sh) = (shot.w, shot.h);
        let (left, top) = (r.left - shot.x, r.top - shot.y);
        let (w, h) = ((r.right - r.left) as usize, (r.bottom - r.top) as usize);
        let out = shot.dib.pixels_mut();
        for y in 0..h {
            for x in 0..w {
                let (dx, dy) = (left + x as i32, top + y as i32);
                let (tx, ty) = unrotate(turns, x, y, w, h);
                if dx < 0 || dy < 0 || dx >= sw || dy >= sh || tx >= tw || ty >= th {
                    continue;
                }
                let s = &pixels[ty * pitch + tx * 8..][..6];
                let d = &mut out[(dy * sw + dx) as usize * 4..][..3];
                for c in 0..3 {
                    d[2 - c] = lut[u16::from_le_bytes([s[c * 2], s[c * 2 + 1]]) as usize];
                }
            }
        }
        context.Unmap(&staging, 0);
        Some(())
    }
}

/// Whether a mapped half-float frame has nothing but black in it.
unsafe fn is_black(map: &D3D11_MAPPED_SUBRESOURCE, td: &D3D11_TEXTURE2D_DESC) -> bool {
    let (w, h, pitch) = (td.Width as usize, td.Height as usize, map.RowPitch as usize);
    let pixels = unsafe { std::slice::from_raw_parts(map.pData as *const u8, pitch * h) };
    (0..h).all(|y| pixels[y * pitch..][..w * 8].as_chunks::<8>().0.iter().all(|p| p[..6] == [0; 6]))
}

/// Where desktop pixel (`x`, `y`) of a `w`×`h` monitor is in its panel's own,
/// unrotated image. `turns`: quarter turns clockwise.
fn unrotate(turns: u32, x: usize, y: usize, w: usize, h: usize) -> (usize, usize) {
    match turns {
        1 => (y, w - 1 - x),
        2 => (w - 1 - x, h - 1 - y),
        3 => (h - 1 - y, x),
        _ => (x, y),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Ordinary monitors must match GDI exactly, which proves position and
    /// rotation; HDR ones, where GDI can be off, at least be similar. Needs a real desktop that is switched on, so
    /// it only runs on request. Nothing is saved or shown.
    #[test]
    #[ignore = "reads the screen"]
    fn agrees_with_gdi() {
        unsafe {
            let _ = windows::Win32::UI::HiDpi::SetProcessDpiAwarenessContext(
                windows::Win32::UI::HiDpi::DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
            );
        }
        let hdr = monitors();
        let mut shot = crate::capture::grab(&[]).expect("grab");
        let gdi = shot.bgra().to_vec();
        // The frames of ordinary monitors are not linear light but already
        // encoded, so there our conversion encodes them a second time.
        let twice: Vec<u8> = (0..=255).map(|v| pixust_win::hdr::linear_to_srgb8(v as f32 / 255.0)).collect();
        let mut compared = 0;
        for n in 1..=99 {
            let mut device = [0u16; 32];
            for (d, c) in device.iter_mut().zip(format!(r"\\.\DISPLAY{n}").encode_utf16()) {
                *d = c;
            }
            let white = hdr.iter().find(|m| m.device == device).map(|m| m.white);
            let m = HdrMonitor { device, white: white.unwrap_or(1.0) };
            // Alpha is not written, so it marks nothing; colours do.
            shot.dib.pixels_mut().fill(1);
            let start = std::time::Instant::now();
            if unsafe { refine_all(&mut shot, &[m], true) } != Some(1) {
                continue;
            }
            let ms = start.elapsed().as_millis();
            let (mut seen, mut close, mut error, mut lit) = (0usize, 0usize, 0usize, 0usize);
            for (a, b) in shot.bgra().as_chunks::<4>().0.iter().zip(gdi.as_chunks::<4>().0) {
                if a[..3] != [1, 1, 1] {
                    let want = |c: usize| if white.is_some() { b[c] } else { twice[b[c] as usize] };
                    let off = (0..3).map(|c| a[c].abs_diff(want(c))).max().unwrap();
                    seen += 1;
                    close += (off <= 2) as usize;
                    error += off as usize;
                    lit += (a[..3] != [0, 0, 0]) as usize;
                }
            }
            let (close, error) = (close * 100 / seen, error as f64 / seen as f64);
            println!("display {n}: white {white:?}, {ms} ms, {seen} pixels, {close}% equal, mean error {error:.1}");
            assert!(lit > 0, "blank");
            match white {
                None => assert!(close > 90),
                Some(_) => assert!(error < 60.0),
            }
            compared += 1;
        }
        assert!(compared > 0, "nothing captured: are the displays on?");
    }

    #[test]
    fn rotation_covers_the_panel() {
        // A portrait 3×5 monitor whose panel is 5×3.
        for turns in [1, 3] {
            let mut seen = std::collections::HashSet::new();
            for y in 0..5 {
                for x in 0..3 {
                    let (tx, ty) = unrotate(turns, x, y, 3, 5);
                    assert!(tx < 5 && ty < 3);
                    seen.insert((tx, ty));
                }
            }
            assert_eq!(seen.len(), 15);
        }
        // Turned clockwise, the panel's top-left corner is at the top right.
        assert_eq!(unrotate(1, 2, 0, 3, 5), (0, 0));
        assert_eq!(unrotate(3, 0, 4, 3, 5), (0, 0));
    }
}
