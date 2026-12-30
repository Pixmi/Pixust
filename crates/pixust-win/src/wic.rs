//! Decoding with Windows' own codecs: HEIC, AVIF and JPEG XR.
//!
//! They cost us no code size. HEIC and AVIF need Microsoft's extensions from
//! the Store, which most Windows 11 machines already have.

use std::path::Path;

use image::RgbaImage;
use windows::{
    Win32::{
        Foundation::GENERIC_READ,
        Graphics::Imaging::{
            CLSID_WICImagingFactory, GUID_WICPixelFormat32bppRGBA, GUID_WICPixelFormat128bppRGBAFloat,
            IWICImagingFactory, IWICPixelFormatInfo2, WICBitmapDitherTypeNone, WICBitmapPaletteTypeCustom,
            WICDecodeMetadataCacheOnDemand, WICPixelFormatNumericRepresentationFixed,
            WICPixelFormatNumericRepresentationFloat, WICRect,
        },
        System::Com::{CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx},
    },
    core::{GUID, HRESULT, HSTRING, Interface},
};

use crate::hdr::tonemap;

#[derive(Debug)]
pub enum Error {
    /// No installed codec reads this file.
    NoCodec,
    Other(String),
}

const COMPONENT_NOT_FOUND: HRESULT = HRESULT(0x88982F50_u32 as i32);
const UNKNOWN_IMAGE_FORMAT: HRESULT = HRESULT(0x88982F07_u32 as i32);
/// Media Foundation: the container is known but its video codec is missing
/// (a HEIC file without the HEVC extension).
const TOPO_CODEC_NOT_FOUND: HRESULT = HRESULT(0xC00D5212_u32 as i32);

impl From<windows::core::Error> for Error {
    fn from(e: windows::core::Error) -> Self {
        match e.code() {
            COMPONENT_NOT_FOUND | UNKNOWN_IMAGE_FORMAT | TOPO_CODEC_NOT_FOUND => Error::NoCodec,
            _ => Error::Other(e.message()),
        }
    }
}

/// Decode the first frame. HDR content is tone-mapped to sRGB.
pub fn decode(path: &Path) -> Result<RgbaImage, Error> {
    unsafe {
        // Already initialised, in whichever mode, is fine.
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let factory: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let file = HSTRING::from(path);
        let decoder = factory.CreateDecoderFromFilename(&file, None, GENERIC_READ, WICDecodeMetadataCacheOnDemand)?;
        let frame = decoder.GetFrame(0)?;
        let (mut w, mut h) = (0, 0);
        frame.GetSize(&mut w, &mut h)?;

        let format = frame.GetPixelFormat()?;
        // Float and fixed-point formats hold linear scRGB, beyond 0..1.
        let hdr = factory
            .CreateComponentInfo(&format)
            .and_then(|i| i.cast::<IWICPixelFormatInfo2>())
            .and_then(|i| i.GetNumericRepresentation())
            .is_ok_and(|n| {
                n == WICPixelFormatNumericRepresentationFloat || n == WICPixelFormatNumericRepresentationFixed
            });
        let convert = |to: &GUID| {
            let c = factory.CreateFormatConverter()?;
            c.Initialize(&frame, to, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom)?;
            Ok::<_, windows::core::Error>(c)
        };
        // A small file can claim a huge image: the same limit as `image`'s.
        let len = w as u64 * h as u64 * 4;
        if len > 512 << 20 {
            return Err(Error::Other(format!("{w} × {h}: too large to open")));
        }
        let mut out = vec![0u8; len as usize];
        if hdr {
            let src = convert(&GUID_WICPixelFormat128bppRGBAFloat)?;
            // Row by row: the float image is four times the size of the result.
            let stride = w as usize * 16;
            let mut row = vec![0u8; stride];
            for (y, line) in out.chunks_exact_mut(w as usize * 4).enumerate() {
                let rect = WICRect { X: 0, Y: y as i32, Width: w as i32, Height: 1 };
                src.CopyPixels(&rect, stride as u32, &mut row)?;
                for (d, s) in line.as_chunks_mut::<4>().0.iter_mut().zip(row.as_chunks::<16>().0) {
                    let f = |i: usize| f32::from_le_bytes([s[i * 4], s[i * 4 + 1], s[i * 4 + 2], s[i * 4 + 3]]);
                    d[..3].copy_from_slice(&tonemap([f(0), f(1), f(2)]));
                    d[3] = (f(3).clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
                }
            }
        } else {
            convert(&GUID_WICPixelFormat32bppRGBA)?.CopyPixels(std::ptr::null(), w * 4, &mut out)?;
        }
        RgbaImage::from_raw(w, h, out).ok_or_else(|| Error::Other("empty image".into()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Graphics::Imaging::{GUID_ContainerFormatHeif, WICBitmapEncoderNoCache};

    /// Write a HEIC with Windows' encoder: left half red, right half blue.
    unsafe fn write_heic(path: &Path) -> windows::core::Result<()> {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let factory: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
            let (w, h) = (256u32, 128u32);
            let px: Vec<u8> =
                (0..w * h).flat_map(|i| if i % w < w / 2 { [255, 0, 0, 255] } else { [0, 0, 255, 255] }).collect();
            let bitmap = factory.CreateBitmapFromMemory(w, h, &GUID_WICPixelFormat32bppRGBA, w * 4, &px)?;
            let stream = factory.CreateStream()?;
            stream.InitializeFromFilename(&HSTRING::from(path), windows::Win32::Foundation::GENERIC_WRITE.0)?;
            let encoder = factory.CreateEncoder(&GUID_ContainerFormatHeif, std::ptr::null())?;
            encoder.Initialize(&stream, WICBitmapEncoderNoCache)?;
            let (mut frame, mut options) = (None, None);
            encoder.CreateNewFrame(&mut frame, &mut options)?;
            let frame = frame.unwrap();
            frame.Initialize(options.as_ref())?;
            frame.SetSize(w, h)?;
            frame.WriteSource(&bitmap, std::ptr::null())?;
            frame.Commit()?;
            encoder.Commit()
        }
    }

    #[test]
    fn decodes_heic() {
        let path = std::env::temp_dir().join(format!("pixust-test-{}.heic", std::process::id()));
        if let Err(e) = unsafe { write_heic(&path) } {
            eprintln!("skipped, this machine cannot write HEIC: {e}");
            return;
        }
        let img = decode(&path).expect("decodes");
        let _ = std::fs::remove_file(&path);
        assert_eq!(img.dimensions(), (256, 128));
        assert!(img.get_pixel(40, 60).0[0] > 200 && img.get_pixel(200, 60).0[2] > 200);
    }

    #[test]
    fn rubbish_is_no_codec() {
        let path = std::env::temp_dir().join(format!("pixust-test-{}-bad.heic", std::process::id()));
        std::fs::write(&path, b"not an image at all").unwrap();
        assert!(matches!(decode(&path), Err(Error::NoCodec)));
        let _ = std::fs::remove_file(&path);
    }
}
