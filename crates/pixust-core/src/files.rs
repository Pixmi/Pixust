//! Opening, browsing and saving image files.

use std::{
    fs,
    io::{self, Cursor},
    path::{Path, PathBuf},
    time::Duration,
};

use image::{
    AnimationDecoder, DynamicImage, ExtendedColorType, Frames, ImageDecoder, ImageEncoder, ImageFormat, ImageReader,
    ImageResult, RgbaImage,
    codecs::{
        bmp::BmpEncoder,
        gif::GifDecoder,
        jpeg::JpegEncoder,
        png::{CompressionType, FilterType, PngEncoder},
        webp::{WebPDecoder, WebPEncoder},
    },
    metadata::Orientation,
};

/// Extensions this module decodes itself, lower case.
pub const OPEN_EXTS: &[&str] = &["png", "jpg", "jpeg", "bmp", "webp", "gif", "tif", "tiff", "ico"];

/// Extensions left to the operating system's codecs (see `pixust-win::wic`).
pub const SYSTEM_EXTS: &[&str] = &["heic", "heif", "avif", "jxr", "wdp", "hdp"];

/// Drawings: opened by the editor (drawn into pixels), never written.
pub const VECTOR_EXTS: &[&str] = &["svg", "svgz"];

/// Extensions we can save to, as offered in menus.
pub const SAVE_EXTS: &[&str] = &["png", "jpg", "webp", "bmp"];

/// Lower-case extension of a path ("" if none).
pub fn ext_of(path: &Path) -> String {
    path.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default()
}

pub fn is_image(path: &Path) -> bool {
    let e = ext_of(path);
    [OPEN_EXTS, SYSTEM_EXTS, VECTOR_EXTS].iter().any(|l| l.contains(&e.as_str()))
}

/// Whether [`save`] can write this extension.
pub fn is_writable(ext: &str) -> bool {
    ext == "jpeg" || SAVE_EXTS.contains(&ext)
}

// ---- opening ---------------------------------------------------------------

/// What a file carries besides its pixels, kept so saving does not lose it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Metadata {
    /// Colour profile; only RGB ones, as we always write RGB.
    pub icc: Option<Vec<u8>>,
    /// EXIF, with the orientation already applied and the thumbnail removed.
    pub exif: Option<Vec<u8>>,
}

pub struct Opened {
    pub image: RgbaImage,
    pub meta: Metadata,
    pub animation: Option<Animation>,
}

/// Open an image upright: the EXIF orientation is applied to the pixels.
pub fn open(path: &Path) -> ImageResult<Opened> {
    let reader = ImageReader::open(path)?.with_guessed_format()?;
    if matches!(reader.format(), Some(ImageFormat::Gif | ImageFormat::WebP))
        && let Some(opened) = open_animation(path)
    {
        return Ok(opened);
    }
    let mut decoder = reader.into_decoder()?;
    let orientation = decoder.orientation().unwrap_or(Orientation::NoTransforms);
    let icc = decoder.icc_profile().ok().flatten().filter(|p| p.get(16..20) == Some(b"RGB "));
    let exif = decoder.exif_metadata().ok().flatten().map(|mut e| {
        let _ = Orientation::remove_from_exif_chunk(&mut e);
        strip_thumbnail(&mut e);
        e
    });
    let mut image = DynamicImage::from_decoder(decoder)?;
    image.apply_orientation(orientation);
    Ok(Opened { image: image.into_rgba8(), meta: Metadata { icc, exif }, animation: None })
}

/// Cut the embedded thumbnail out of an EXIF block: it would still show the
/// picture as it was before our edits.
fn strip_thumbnail(exif: &mut [u8]) {
    let little = match exif.get(..4) {
        Some([0x49, 0x49, 42, 0]) => true,
        Some([0x4D, 0x4D, 0, 42]) => false,
        _ => return,
    };
    let u16_at = |d: &[u8], at: usize| -> Option<usize> {
        let b: [u8; 2] = d.get(at..at.checked_add(2)?)?.try_into().ok()?;
        Some(if little { u16::from_le_bytes(b) } else { u16::from_be_bytes(b) } as usize)
    };
    let u32_at = |d: &[u8], at: usize| -> Option<usize> {
        let b: [u8; 4] = d.get(at..at.checked_add(4)?)?.try_into().ok()?;
        Some(if little { u32::from_le_bytes(b) } else { u32::from_be_bytes(b) } as usize)
    };
    let mut strip = || -> Option<()> {
        let ifd0 = u32_at(exif, 4)?;
        let next_at = ifd0 + 2 + u16_at(exif, ifd0)? * 12;
        let ifd1 = u32_at(exif, next_at)?;
        if ifd1 == 0 {
            return None;
        }
        let (mut start, mut len) = (0, 0);
        for i in 0..u16_at(exif, ifd1).unwrap_or(0) {
            let entry = ifd1 + 2 + i * 12;
            match u16_at(exif, entry) {
                Some(0x0201) => start = u32_at(exif, entry + 8).unwrap_or(0),
                Some(0x0202) => len = u32_at(exif, entry + 8).unwrap_or(0),
                _ => {}
            }
        }
        if let Some(thumb) = start.checked_add(len).and_then(|end| exif.get_mut(start..end)) {
            thumb.fill(0);
        }
        // IFD0 no longer points to the thumbnail's directory.
        exif[next_at..next_at + 4].fill(0);
        Some(())
    };
    let _ = strip();
}

// ---- animation ---------------------------------------------------------------

/// A playing GIF or WebP. Holds the file and decodes one frame at a time, so
/// a long animation costs no more memory than its file and one frame.
pub struct Animation {
    data: Vec<u8>,
    webp: bool,
    frames: Frames<'static>,
    /// How long the frame handed out last stays on screen.
    pub delay: Duration,
}

/// Most memory one frame (or the canvas frames are drawn on) may take, as
/// `image`'s default limit: a tiny file can claim a huge canvas.
const MAX_FRAME_BYTES: u64 = 512 << 20;

fn fits((w, h): (u32, u32)) -> bool {
    w as u64 * h as u64 * 4 <= MAX_FRAME_BYTES
}

fn frames_of(data: &[u8], webp: bool) -> Option<Frames<'static>> {
    let cur = Cursor::new(data.to_vec());
    Some(if webp {
        let d = WebPDecoder::new(cur).ok()?;
        if !fits(d.dimensions()) {
            return None;
        }
        d.into_frames()
    } else {
        let mut d = GifDecoder::new(cur).ok()?;
        // The animation path skips ImageReader, and with it the limits.
        d.set_limits(image::Limits::default()).ok()?;
        if !fits(d.dimensions()) {
            return None;
        }
        d.into_frames()
    })
}

fn split(frame: image::Frame) -> (RgbaImage, Duration) {
    let d = Duration::from(frame.delay());
    // Like browsers: "as fast as possible" means 10 frames a second.
    let d = if d < Duration::from_millis(20) { Duration::from_millis(100) } else { d };
    (frame.into_buffer(), d)
}

impl Animation {
    /// The next frame, starting over at the end. Sets `delay`.
    pub fn next_frame(&mut self) -> Option<RgbaImage> {
        let frame = match self.frames.next() {
            Some(Ok(f)) => f,
            _ => {
                self.frames = frames_of(&self.data, self.webp)?;
                self.frames.next()?.ok()?
            }
        };
        let (image, delay) = split(frame);
        self.delay = delay;
        Some(image)
    }
}

/// The first frame plus a player, or `None` for a still image.
fn open_animation(path: &Path) -> Option<Opened> {
    let data = fs::read(path).ok()?;
    let webp = data.get(8..12) == Some(b"WEBP");
    if webp && !WebPDecoder::new(Cursor::new(&data[..])).ok()?.has_animation() {
        return None;
    }
    let mut probe = frames_of(&data, webp)?;
    probe.next()?.ok()?;
    probe.next()?.ok()?;
    let mut animation = Animation { frames: frames_of(&data, webp)?, data, webp, delay: Duration::ZERO };
    let image = animation.next_frame()?;
    Some(Opened { image, meta: Metadata::default(), animation: Some(animation) })
}

// ---- browsing ------------------------------------------------------------------

/// Images in the same folder as `path`, in natural name order
/// ("2.png" before "10.png").
///
/// Filters by extension before asking for the file type, and uses the type
/// that `read_dir` already returned, so no extra `stat` is made per entry.
pub fn siblings(path: &Path) -> Vec<PathBuf> {
    let Some(dir) = path.parent() else { return vec![] };
    let Ok(rd) = fs::read_dir(dir) else { return vec![] };
    let mut v: Vec<(String, PathBuf)> = rd
        .filter_map(Result::ok)
        .filter(|e| is_image(Path::new(&e.file_name())))
        .filter(|e| match e.file_type() {
            Ok(t) if t.is_symlink() => e.path().is_file(),
            Ok(t) => t.is_file(),
            Err(_) => false,
        })
        .map(|e| (e.file_name().to_string_lossy().to_lowercase(), e.path()))
        .collect();
    v.sort_by(|a, b| natural_cmp(&a.0, &b.0));
    v.into_iter().map(|(_, p)| p).collect()
}

/// Compare strings treating digit runs as numbers.
pub fn natural_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    let (mut a, mut b) = (a.chars().peekable(), b.chars().peekable());
    loop {
        match (a.peek().copied(), b.peek().copied()) {
            (None, None) => return std::cmp::Ordering::Equal,
            (None, _) => return std::cmp::Ordering::Less,
            (_, None) => return std::cmp::Ordering::Greater,
            (Some(x), Some(y)) if x.is_ascii_digit() && y.is_ascii_digit() => {
                let take = |it: &mut std::iter::Peekable<std::str::Chars>| {
                    let mut s = String::new();
                    while let Some(c) = it.peek().copied().filter(char::is_ascii_digit) {
                        s.push(c);
                        it.next();
                    }
                    s
                };
                let (na, nb) = (take(&mut a), take(&mut b));
                let (ta, tb) = (na.trim_start_matches('0'), nb.trim_start_matches('0'));
                let ord = ta.len().cmp(&tb.len()).then_with(|| ta.cmp(tb));
                if ord.is_ne() {
                    return ord;
                }
            }
            (Some(x), Some(y)) => {
                if x != y {
                    return x.cmp(&y);
                }
                a.next();
                b.next();
            }
        }
    }
}

// ---- saving ----------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SaveOptions {
    /// 1 to 100.
    pub jpeg_quality: u8,
    /// `None` writes lossless WebP.
    pub webp_quality: Option<u8>,
}

impl Default for SaveOptions {
    fn default() -> Self {
        Self { jpeg_quality: 90, webp_quality: None }
    }
}

/// Save in the format given by the extension; an unknown one is an error.
///
/// The file is encoded in memory, written next to the target and then
/// renamed over it: a failure never leaves a half-written or lost original.
pub fn save(img: &RgbaImage, path: &Path, opts: &SaveOptions, meta: &Metadata) -> io::Result<()> {
    let data = encode(img, &ext_of(path), opts, meta)?;
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let tmp = path.with_file_name(format!(".{name}.{}.tmp", std::process::id()));
    let result = fs::write(&tmp, data).and_then(|()| fs::rename(&tmp, path));
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

/// Encode to the format named by `ext`. JPEG has no alpha: transparent pixels
/// are composited onto white.
pub fn encode(img: &RgbaImage, ext: &str, opts: &SaveOptions, meta: &Metadata) -> io::Result<Vec<u8>> {
    let mut out = Vec::new();
    let (w, h) = img.dimensions();
    let rgba = ExtendedColorType::Rgba8;
    let res = match ext {
        "jpg" | "jpeg" => {
            let rgb = flatten_on_white(img);
            let enc = JpegEncoder::new_with_quality(&mut out, opts.jpeg_quality.clamp(1, 100));
            with_meta(enc, meta).write_image(&rgb, w, h, ExtendedColorType::Rgb8)
        }
        "bmp" => BmpEncoder::new(&mut out).write_image(img, w, h, rgba),
        "png" => with_meta(PngEncoder::new(&mut out), meta).write_image(img, w, h, rgba),
        "webp" => match opts.webp_quality {
            None => with_meta(WebPEncoder::new_lossless(&mut out), meta).write_image(img, w, h, rgba),
            Some(q) => return lossy_webp(img, q, meta),
        },
        _ => return Err(io::Error::new(io::ErrorKind::Unsupported, format!("cannot write .{ext} files"))),
    };
    res.map_err(|e| io::Error::other(e.to_string()))?;
    Ok(out)
}

fn with_meta<E: ImageEncoder>(mut enc: E, meta: &Metadata) -> E {
    // Formats that cannot hold one of these simply go without.
    if let Some(icc) = &meta.icc {
        let _ = enc.set_icc_profile(icc.clone());
    }
    if let Some(exif) = &meta.exif {
        let _ = enc.set_exif_metadata(exif.clone());
    }
    enc
}

fn lossy_webp(img: &RgbaImage, quality: u8, meta: &Metadata) -> io::Result<Vec<u8>> {
    let (w, h) = img.dimensions();
    let mut config = webp::WebPConfig::new().map_err(|()| io::Error::other("WebP: no encoder"))?;
    config.quality = quality.clamp(1, 100) as f32;
    config.alpha_compression = 1;
    // Less than half the time of the default (4), for about the same size
    // and quality.
    config.method = 2;
    let data = webp::Encoder::from_rgba(img, w, h)
        .encode_advanced(&config)
        .map_err(|e| io::Error::other(format!("WebP: {e:?}")))?;
    Ok(webp_with_meta(&data, w, h, meta).unwrap_or_else(|| data.to_vec()))
}

/// libwebp writes pixels only: put the profile and EXIF around them (the
/// "extended" container). `None` if there is nothing to add.
fn webp_with_meta(data: &[u8], w: u32, h: u32, meta: &Metadata) -> Option<Vec<u8>> {
    if *meta == Metadata::default() {
        return None;
    }
    const ICC: u8 = 0x20;
    const ALPHA: u8 = 0x10;
    const EXIF: u8 = 0x08;
    let mut flags = 0;
    let mut image_chunks: &[u8] = data.get(12..)?;
    if image_chunks.get(..4)? == b"VP8X" {
        flags |= image_chunks.get(8)? & ALPHA;
        image_chunks = image_chunks.get(18..)?;
    }
    fn chunk(out: &mut Vec<u8>, id: &[u8; 4], body: &[u8]) {
        out.extend_from_slice(id);
        out.extend_from_slice(&(body.len() as u32).to_le_bytes());
        out.extend_from_slice(body);
        if body.len() % 2 == 1 {
            out.push(0);
        }
    }
    flags |= if meta.icc.is_some() { ICC } else { 0 } | if meta.exif.is_some() { EXIF } else { 0 };
    let mut vp8x = [0u8; 10];
    vp8x[0] = flags;
    vp8x[4..7].copy_from_slice(&(w - 1).to_le_bytes()[..3]);
    vp8x[7..10].copy_from_slice(&(h - 1).to_le_bytes()[..3]);
    let mut body = b"WEBP".to_vec();
    chunk(&mut body, b"VP8X", &vp8x);
    if let Some(icc) = &meta.icc {
        chunk(&mut body, b"ICCP", icc);
    }
    body.extend_from_slice(image_chunks);
    if let Some(exif) = &meta.exif {
        chunk(&mut body, b"EXIF", exif);
    }
    let mut out = b"RIFF".to_vec();
    out.extend_from_slice(&(body.len() as u32).to_le_bytes());
    out.extend_from_slice(&body);
    Some(out)
}

fn flatten_on_white(img: &RgbaImage) -> image::RgbImage {
    let (w, h) = img.dimensions();
    let mut out = image::RgbImage::new(w, h);
    for (o, p) in out.pixels_mut().zip(img.pixels()) {
        let a = p.0[3] as u32;
        let mix = |c: u8| ((c as u32 * a + 255 * (255 - a) + 127) / 255) as u8;
        o.0 = [mix(p.0[0]), mix(p.0[1]), mix(p.0[2])];
    }
    out
}

/// PNG bytes, for the clipboard.
pub fn encode_png(img: &RgbaImage) -> Vec<u8> {
    let mut buf = Vec::new();
    // Fast compression: clipboard round trips should feel instant.
    PngEncoder::new_with_quality(&mut buf, CompressionType::Fast, FilterType::Adaptive)
        .write_image(img.as_raw(), img.width(), img.height(), ExtendedColorType::Rgba8)
        .expect("in-memory PNG encoding cannot fail");
    buf
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Delay, Frame, Rgba, codecs::gif::GifEncoder};

    #[test]
    fn huge_gif_canvas_is_refused() {
        // A valid GIF of a few bytes that claims a 65535 × 65535 canvas (16 GiB).
        let mut gif = b"GIF89a".to_vec();
        gif.extend([0xFF, 0xFF, 0xFF, 0xFF, 0x00, 0x00, 0x00]);
        gif.extend([0x2C, 0, 0, 0, 0, 1, 0, 1, 0, 0, 0x02, 0x02, 0x44, 0x01, 0x00, 0x3B]);
        assert!(frames_of(&gif, false).is_none());
    }

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("pixust-core-test-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        dir.join(name)
    }

    /// A 2×1 red/blue image.
    fn sample() -> RgbaImage {
        let mut img = RgbaImage::new(2, 1);
        img.put_pixel(0, 0, Rgba([255, 0, 0, 255]));
        img.put_pixel(1, 0, Rgba([0, 0, 255, 255]));
        img
    }

    /// Little-endian EXIF: orientation in IFD0, and a thumbnail in IFD1.
    fn exif(orientation: u16) -> Vec<u8> {
        let mut e = vec![0x49, 0x49, 42, 0, 8, 0, 0, 0, 1, 0];
        let entry = |tag: u16, kind: u16, v: u32| {
            let mut b = Vec::new();
            b.extend(tag.to_le_bytes());
            b.extend(kind.to_le_bytes());
            b.extend(1u32.to_le_bytes());
            b.extend(v.to_le_bytes());
            b
        };
        e.extend(entry(0x0112, 3, orientation as u32));
        e.extend(26u32.to_le_bytes()); // IFD1 follows
        e.extend(2u16.to_le_bytes());
        e.extend(entry(0x0201, 4, 56));
        e.extend(entry(0x0202, 4, 5));
        e.extend(0u32.to_le_bytes());
        assert_eq!(e.len(), 56);
        e.extend(b"THUMB");
        e
    }

    #[test]
    fn natural_order() {
        let mut v = ["b10.png", "b2.png", "a.png", "b02.png"];
        v.sort_by(|a, b| natural_cmp(a, b));
        assert_eq!(v[0], "a.png");
        assert_eq!(v[3], "b10.png");
    }

    #[test]
    fn save_formats_roundtrip() {
        let img = RgbaImage::from_pixel(32, 16, Rgba([200, 40, 40, 255]));
        let lossy = SaveOptions { webp_quality: Some(80), ..Default::default() };
        for (name, opts) in [
            ("a.png", SaveOptions::default()),
            ("a.jpg", SaveOptions::default()),
            ("a.jpeg", SaveOptions::default()),
            ("a.webp", SaveOptions::default()),
            ("b.webp", lossy),
            ("a.bmp", SaveOptions::default()),
        ] {
            let p = temp(name);
            save(&img, &p, &opts, &Metadata::default()).unwrap();
            let back = open(&p).unwrap().image;
            assert_eq!(back.dimensions(), (32, 16), "{name}");
            let px = back.get_pixel(16, 8).0;
            assert!((px[0] as i32 - 200).abs() < 8 && (px[1] as i32 - 40).abs() < 8, "{name}: {px:?}");
        }
    }

    #[test]
    fn unknown_extension_is_refused() {
        let p = temp("x.gif");
        assert!(save(&sample(), &p, &SaveOptions::default(), &Metadata::default()).is_err());
        assert!(!p.exists(), "no PNG bytes under a .gif name");
    }

    #[test]
    fn exif_orientation_is_applied_once() {
        // 6 = rotate 90° clockwise to view: a 2×1 file shows as 1×2, red on top.
        let meta = Metadata { icc: None, exif: Some(exif(6)) };
        for name in ["o.png", "o.webp", "o.jpg"] {
            let p = temp(name);
            save(&sample(), &p, &SaveOptions::default(), &meta).unwrap();
            let o = open(&p).unwrap();
            assert_eq!(o.image.dimensions(), (1, 2), "{name}");
            let top = o.image.get_pixel(0, 0).0;
            assert!(top[0] > top[2], "{name}: red on top, got {top:?}");
            // Saving what we opened must not rotate it again.
            save(&o.image, &p, &SaveOptions::default(), &o.meta).unwrap();
            assert_eq!(open(&p).unwrap().image.dimensions(), (1, 2), "{name}");
            let kept = o.meta.exif.unwrap();
            assert!(!kept.windows(5).any(|w| w == b"THUMB"), "{name}: the old thumbnail must not survive");
        }
    }

    #[test]
    fn lossy_webp_keeps_metadata() {
        let mut icc = vec![7u8; 41];
        icc[16..20].copy_from_slice(b"RGB ");
        let meta = Metadata { icc: Some(icc), exif: Some(exif(1)) };
        for alpha in [255, 100] {
            let img = RgbaImage::from_pixel(33, 17, Rgba([10, 200, 30, alpha]));
            let p = temp(&format!("m{alpha}.webp"));
            save(&img, &p, &SaveOptions { webp_quality: Some(70), ..Default::default() }, &meta).unwrap();
            let o = open(&p).unwrap();
            assert_eq!(o.image.dimensions(), (33, 17));
            assert_eq!(o.image.get_pixel(5, 5).0[3], alpha);
            assert_eq!(o.meta.icc, meta.icc);
            assert!(o.meta.exif.is_some());
        }
    }

    #[test]
    fn gif_plays_and_loops() {
        let p = temp("anim.gif");
        {
            let mut enc = GifEncoder::new(fs::File::create(&p).unwrap());
            for c in [[255, 0, 0, 255], [0, 255, 0, 255]] {
                let f = RgbaImage::from_pixel(4, 4, Rgba(c));
                enc.encode_frame(Frame::from_parts(f, 0, 0, Delay::from_numer_denom_ms(50, 1))).unwrap();
            }
        }
        let o = open(&p).unwrap();
        let mut a = o.animation.expect("two frames");
        assert_eq!(o.image.get_pixel(0, 0).0[0], 255);
        let second = a.next_frame().unwrap();
        assert!(second.get_pixel(0, 0).0[1] > 200);
        assert_eq!(a.delay, Duration::from_millis(50));
        assert!(a.next_frame().unwrap().get_pixel(0, 0).0[0] > 200, "starts over");
    }
}
