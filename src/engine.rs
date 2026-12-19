//! Conversion engine: decode + smallest-faithful encoding + page placement.
//! Images are prepared in parallel (rayon) and written to the PDF in order.
use crate::jpeg;
use crate::layout::{layout, Options};
use crate::natural::natural_cmp;
use crate::pdf::{Cs, ImageData, Pdf};
use image::{DynamicImage, GrayImage, ImageDecoder, ImageFormat, RgbImage};
use rayon::prelude::*;
use std::collections::HashMap;
use std::fs;
use std::io::{BufWriter, Cursor, Write};
use std::path::{Path, PathBuf};

pub const EXTS: [&str; 13] = [
    ".bmp", ".gif", ".jpg", ".jpeg", ".jfif", ".png", ".tif", ".tiff", ".webp", ".avif", ".heic", ".heif", ".dng",
];
/// WebP -> JPEG when no explicit quality is set.
const LOSSY_REENCODE_Q: u8 = 90;
const CREATOR: &str = "Image to PDF";

pub fn has_image_ext(p: &Path) -> bool {
    let e = p.extension().map(|e| format!(".{}", e.to_string_lossy().to_lowercase()));
    e.map_or(false, |e| EXTS.contains(&e.as_str()))
}

pub fn sort_natural(v: &mut [PathBuf], reverse: bool) {
    v.sort_by(|a, b| {
        let (x, y) = (a.file_name().unwrap_or_default().to_string_lossy(), b.file_name().unwrap_or_default().to_string_lossy());
        let o = natural_cmp(&x, &y);
        if reverse { o.reverse() } else { o }
    });
}

/// Order for newly added files: by folder, then by file name, both natural.
pub fn sort_batch(v: &mut [PathBuf]) {
    v.sort_by(|a, b| {
        let dir = |p: &PathBuf| p.parent().map(|d| d.to_string_lossy().to_string()).unwrap_or_default();
        let nm = |p: &PathBuf| p.file_name().unwrap_or_default().to_string_lossy().to_string();
        natural_cmp(&dir(a), &dir(b)).then_with(|| natural_cmp(&nm(a), &nm(b)))
    });
}

type R<T> = Result<T, String>;
fn e<E: std::fmt::Display>(x: E) -> String { x.to_string() }

// ------------------------------------------------------------------ small helpers
fn zlib(data: &[u8]) -> Vec<u8> {
    let mut z = flate2::write::ZlibEncoder::new(Vec::with_capacity(data.len() / 2), flate2::Compression::best());
    z.write_all(data).expect("in-memory write");
    z.finish().expect("in-memory finish")
}

/// ICC profile -> ICCBased colour space, unless it is plain sRGB / mismatched.
fn icc_for(prof: &Option<Vec<u8>>, ncomp: u8) -> Option<Cs> {
    let p = prof.as_ref()?;
    if p.len() < 128 { return None; }
    let head = &p[..p.len().min(400)];
    let has = |needle: &[u8]| head.windows(needle.len()).any(|w| w == needle);
    if has(b"sRGB IEC61966") || has(b"sRGB built-in") { return None; }
    let sig: &[u8] = match ncomp { 1 => b"GRAY", 3 => b"RGB ", 4 => b"CMYK", _ => return None };
    if &p[16..20] != sig { return None; }
    Some(Cs::Icc(zlib(p), ncomp))
}

fn dev(nc: u8) -> Cs { match nc { 1 => Cs::Gray, 4 => Cs::Cmyk, _ => Cs::Rgb } }

fn exif_info(bytes: &[u8]) -> (u32, Option<(f64, f64)>) {
    let mut orient = 1;
    let mut dpi = None;
    if let Ok(ex) = exif::Reader::new().read_from_container(&mut Cursor::new(bytes)) {
        if let Some(f) = ex.get_field(exif::Tag::Orientation, exif::In::PRIMARY) {
            orient = f.value.get_uint(0).unwrap_or(1);
        }
        let rat = |t| ex.get_field(t, exif::In::PRIMARY).and_then(|f| match &f.value {
            exif::Value::Rational(v) if !v.is_empty() && v[0].denom != 0 => Some(v[0].num as f64 / v[0].denom as f64),
            _ => None,
        });
        if let (Some(x), Some(y)) = (rat(exif::Tag::XResolution), rat(exif::Tag::YResolution)) {
            let unit = ex.get_field(exif::Tag::ResolutionUnit, exif::In::PRIMARY).and_then(|f| f.value.get_uint(0)).unwrap_or(2);
            let k = if unit == 3 { 2.54 } else { 1.0 };
            if x > 1.0 && y > 1.0 { dpi = Some((x * k, y * k)); }
        }
    }
    (orient, dpi)
}

fn png_dpi(b: &[u8]) -> Option<(f64, f64)> {
    let mut pos = 8usize;
    while pos + 12 <= b.len() {
        let ln = u32::from_be_bytes(b[pos..pos + 4].try_into().ok()?) as usize;
        let typ = &b[pos + 4..pos + 8];
        if typ == b"pHYs" && ln == 9 && pos + 8 + 9 <= b.len() {
            let x = u32::from_be_bytes(b[pos + 8..pos + 12].try_into().ok()?) as f64;
            let y = u32::from_be_bytes(b[pos + 12..pos + 16].try_into().ok()?) as f64;
            return if b[pos + 16] == 1 { Some((x * 0.0254, y * 0.0254)) } else { None };
        }
        if typ == b"IDAT" { break; }
        pos += 12 + ln;
    }
    None
}

fn valid_dpi(d: Option<(f64, f64)>) -> (f64, f64) {
    match d { Some((x, y)) if x > 1.0 && y > 1.0 => (x, y), _ => (96.0, 96.0) }
}

// ------------------------------------------------------------------ pixel buffers
enum Px {
    Bit1(u32, u32, Vec<u8>),                 // packed, MSB first, rows padded to bytes; 1 = white
    Gray(u32, u32, Vec<u8>),
    Rgb(u32, u32, Vec<u8>),
    Cmyk(u32, u32, Vec<u8>),
    Idx(u32, u32, Vec<u8>, Vec<u8>),         // indices, rgb palette
}

fn flatten_white(img: DynamicImage) -> DynamicImage {
    use image::ColorType::*;
    let blend = |c: u8, a: u8| -> u8 { ((c as u32 * a as u32 + 255 * (255 - a as u32) + 127) / 255) as u8 };
    match img.color() {
        La8 | La16 => {
            let g = img.to_luma_alpha8();
            let (w, h) = g.dimensions();
            let mut out = GrayImage::new(w, h);
            for (o, p) in out.pixels_mut().zip(g.pixels()) { o.0[0] = blend(p.0[0], p.0[1]); }
            DynamicImage::ImageLuma8(out)
        }
        Rgba8 | Rgba16 | Rgba32F => {
            let g = img.to_rgba8();
            let (w, h) = g.dimensions();
            let mut out = RgbImage::new(w, h);
            for (o, p) in out.pixels_mut().zip(g.pixels()) {
                o.0 = [blend(p.0[0], p.0[3]), blend(p.0[1], p.0[3]), blend(p.0[2], p.0[3])];
            }
            DynamicImage::ImageRgb8(out)
        }
        _ => img,
    }
}

fn apply_orientation(img: DynamicImage, o: u32) -> DynamicImage {
    match o {
        2 => img.fliph(),
        3 => img.rotate180(),
        4 => img.flipv(),
        5 => img.rotate90().fliph(),
        6 => img.rotate90(),
        7 => img.rotate270().fliph(),
        8 => img.rotate270(),
        _ => img,
    }
}

fn luma(r: u8, g: u8, b: u8) -> u8 { ((r as u32 * 19595 + g as u32 * 38470 + b as u32 * 7471 + 0x8000) >> 16) as u8 }

fn pack_bits(w: u32, h: u32, gray: &[u8]) -> Vec<u8> {
    let stride = ((w + 7) / 8) as usize;
    let mut out = vec![0u8; stride * h as usize];
    for y in 0..h as usize {
        for x in 0..w as usize {
            if gray[y * w as usize + x] == 255 { out[y * stride + x / 8] |= 0x80 >> (x % 8); }
        }
    }
    out
}

/// Pixel-exact size reductions: RGB->gray, gray->1-bit, <=256 colours -> palette. Returns the new buffer and whether
/// an RGB ICC profile may no longer apply.
fn reduce(px: Px, icc: &mut Option<Vec<u8>>) -> Px {
    let mut px = px;
    if let Px::Rgb(w, h, d) = &px {
        if d.chunks_exact(3).all(|p| p[0] == p[1] && p[1] == p[2]) {
            let g: Vec<u8> = d.chunks_exact(3).map(|p| p[0]).collect();
            if icc.as_ref().map_or(false, |p| p.len() < 20 || &p[16..20] != b"GRAY") { *icc = None; }
            px = Px::Gray(*w, *h, g);
        }
    }
    if let Px::Gray(w, h, d) = &px {
        if d.iter().all(|&v| v == 0 || v == 255) {
            let packed = pack_bits(*w, *h, d);
            *icc = None;
            return Px::Bit1(*w, *h, packed);
        }
    }
    if let Px::Rgb(w, h, d) = &px {
        let mut map: HashMap<[u8; 3], u8> = HashMap::new();
        let mut pal: Vec<u8> = Vec::new();
        let mut idx = Vec::with_capacity(d.len() / 3);
        let mut ok = true;
        for p in d.chunks_exact(3) {
            let k = [p[0], p[1], p[2]];
            let n = map.len();
            let i = *map.entry(k).or_insert_with(|| { pal.extend_from_slice(&k); n as u8 });
            if map.len() > 256 { ok = false; break; }
            idx.push(i);
        }
        if ok {
            *icc = None;
            return Px::Idx(*w, *h, idx, pal);
        }
    }
    px
}

/// PNG-encode to get adaptively filtered Flate data, reuse the IDAT payload as PDF /Predictor 15.
fn png_idat(w: u32, h: u32, color: png::ColorType, depth: png::BitDepth, pal: Option<&[u8]>, data: &[u8]) -> R<Vec<u8>> {
    let mut buf = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut buf, w, h);
        enc.set_color(color);
        enc.set_depth(depth);
        enc.set_compression(png::Compression::Best);
        enc.set_filter(png::FilterType::Paeth);
        enc.set_adaptive_filter(png::AdaptiveFilterType::Adaptive);
        if let Some(p) = pal { enc.set_palette(p.to_vec()); }
        let mut wr = enc.write_header().map_err(e)?;
        wr.write_image_data(data).map_err(e)?;
        wr.finish().map_err(e)?;
    }
    let mut pos = 8usize;
    let mut idat = Vec::new();
    while pos + 12 <= buf.len() {
        let ln = u32::from_be_bytes(buf[pos..pos + 4].try_into().unwrap()) as usize;
        if &buf[pos + 4..pos + 8] == b"IDAT" { idat.extend_from_slice(&buf[pos + 8..pos + 8 + ln]); }
        pos += 12 + ln;
    }
    Ok(idat)
}

fn predictor(colors: u8, bpc: u8, w: u32) -> String {
    format!("<</Predictor 15/Colors {}/BitsPerComponent {}/Columns {}>>", colors, bpc, w)
}

fn encode_jpeg(w: u32, h: u32, gray: bool, data: &[u8], q: u8) -> R<jpeg::Cleaned> {
    let mut out = Vec::new();
    let mut enc = jpeg_encoder::Encoder::new(&mut out, q.clamp(1, 100));
    enc.set_optimized_huffman_tables(true);
    let ct = if gray { jpeg_encoder::ColorType::Luma } else { jpeg_encoder::ColorType::Rgb };
    enc.encode(data, w.min(65535) as u16, h.min(65535) as u16, ct).map_err(e)?;
    jpeg::clean(&out).ok_or_else(|| "internal JPEG encode error".to_string())
}

// ------------------------------------------------------------------ raster path
fn raster(img: DynamicImage, o: &Options, lossless_src: bool, orient: u32, mut icc: Option<Vec<u8>>, dw_in: f64, dh_in: f64) -> R<ImageData> {
    let mut img = if o.exif && orient != 1 { apply_orientation(img, orient) } else { img };
    img = flatten_white(img);
    if o.limit_dpi && dw_in > 0.0 && img.width() as f64 / dw_in > o.dpi as f64 {
        let nw = ((dw_in * o.dpi as f64) as u32).max(1);
        let nh = ((dh_in * o.dpi as f64) as u32).max(1);
        img = img.resize_exact(nw, nh, image::imageops::FilterType::Lanczos3);
    }
    let (w, h) = (img.width(), img.height());
    let is_gray = matches!(img.color(), image::ColorType::L8 | image::ColorType::L16);
    let mut px = if is_gray { Px::Gray(w, h, img.to_luma8().into_raw()) } else { Px::Rgb(w, h, img.to_rgb8().into_raw()) };

    if o.convert {
        icc = None;
        px = match (px, o.convert_bw) {
            (Px::Rgb(w, h, d), true) => Px::Gray(w, h, d.chunks_exact(3).map(|p| luma(p[0], p[1], p[2])).collect()),
            (Px::Rgb(w, h, d), false) => Px::Cmyk(w, h, d.chunks_exact(3).flat_map(|p| [255 - p[0], 255 - p[1], 255 - p[2], 0]).collect()),
            (Px::Gray(w, h, d), false) => Px::Cmyk(w, h, d.iter().flat_map(|&v| [0, 0, 0, 255 - v]).collect()),
            (p, _) => p,
        };
    }
    let px = reduce(px, &mut icc);

    // continuous-tone: JPEG when a quality was requested or the source was already lossy
    let want_jpeg = o.quality < 100 || !lossless_src;
    match px {
        Px::Gray(w, h, d) | Px::Rgb(w, h, d) if want_jpeg => {
            let gray = d.len() == (w * h) as usize;
            let q = if o.quality < 100 { o.quality as u8 } else { LOSSY_REENCODE_Q };
            let j = encode_jpeg(w, h, gray, &d, q)?;
            let nc = if gray { 1 } else { 3 };
            let cs = if o.convert { None } else { icc_for(&icc, nc) }.unwrap_or_else(|| dev(nc));
            Ok(ImageData { w, h, cs, bpc: 8, filter: "/DCTDecode", parms: String::new(), extra: String::new(), data: j.data })
        }
        Px::Gray(w, h, d) => {
            let z = png_idat(w, h, png::ColorType::Grayscale, png::BitDepth::Eight, None, &d)?;
            let cs = icc_for(&icc, 1).unwrap_or(Cs::Gray);
            Ok(ImageData { w, h, cs, bpc: 8, filter: "/FlateDecode", parms: predictor(1, 8, w), extra: String::new(), data: z })
        }
        Px::Rgb(w, h, d) => {
            let z = png_idat(w, h, png::ColorType::Rgb, png::BitDepth::Eight, None, &d)?;
            let cs = icc_for(&icc, 3).unwrap_or(Cs::Rgb);
            Ok(ImageData { w, h, cs, bpc: 8, filter: "/FlateDecode", parms: predictor(3, 8, w), extra: String::new(), data: z })
        }
        Px::Bit1(w, h, d) => {
            let z = png_idat(w, h, png::ColorType::Grayscale, png::BitDepth::One, None, &d)?;
            Ok(ImageData { w, h, cs: Cs::Gray, bpc: 1, filter: "/FlateDecode", parms: predictor(1, 1, w), extra: String::new(), data: z })
        }
        Px::Idx(w, h, idx, pal) => {
            let n = pal.len() / 3;
            let z = png_idat(w, h, png::ColorType::Indexed, png::BitDepth::Eight, Some(&pal), &idx)?;
            Ok(ImageData { w, h, cs: Cs::Indexed(n.max(2), { let mut p = pal; p.resize(n.max(2) * 3, 0); p }), bpc: 8, filter: "/FlateDecode", parms: predictor(1, 8, w), extra: String::new(), data: z })
        }
        // CMYK: raw (non-inverted) Flate; always lossless
        Px::Cmyk(w, h, d) => Ok(ImageData { w, h, cs: Cs::Cmyk, bpc: 8, filter: "/FlateDecode", parms: String::new(), extra: String::new(), data: zlib(&d) }),
    }
}

// ------------------------------------------------------------------ per-file preparation
struct Prepared {
    page_w: f64, page_h: f64, // points
    matrix: [f64; 6],
    img: ImageData,
}

fn jpeg_image(c: jpeg::Cleaned) -> Option<ImageData> {
    if !matches!(c.ncomp, 1 | 3 | 4) { return None; }
    let nc = c.ncomp;
    let cs = icc_for(&c.icc, nc).unwrap_or_else(|| dev(nc));
    let extra = if nc == 4 { "/Decode[1 0 1 0 1 0 1 0]".to_string() } else { String::new() }; // Adobe CMYK is inverted
    let z = zlib(&c.data);
    let (filter, data) = if (z.len() as f64) < c.data.len() as f64 * 0.99 { ("[/FlateDecode/DCTDecode]", z) } else { ("/DCTDecode", c.data) };
    Some(ImageData { w: c.width, h: c.height, cs, bpc: 8, filter, parms: String::new(), extra, data })
}

fn prepare(path: &Path, o: &Options) -> R<Prepared> {
    let bytes = fs::read(path).map_err(e)?;
    let fmt = image::guess_format(&bytes).map_err(|_| {
        let ext = path.extension().map(|x| x.to_string_lossy().to_lowercase()).unwrap_or_default();
        match ext.as_str() {
            "heic" | "heif" | "avif" | "dng" => format!("{} files are not supported in this build", ext.to_uppercase()),
            _ => "unrecognised or unsupported image format".to_string(),
        }
    })?;
    let (exif_orient, exif_dpi) = exif_info(&bytes);
    let orient = if o.exif { exif_orient } else { 1 };

    let cleaned = if fmt == ImageFormat::Jpeg { jpeg::clean(&bytes) } else { None };
    let (w, h) = match &cleaned {
        Some(c) => (c.width, c.height),
        None => image::ImageReader::with_format(Cursor::new(&bytes), fmt).into_dimensions().map_err(e)?,
    };
    let dpi = valid_dpi(cleaned.as_ref().and_then(|c| c.dpi).or(if fmt == ImageFormat::Png { png_dpi(&bytes) } else { None }).or(exif_dpi));
    let (dx, dy) = dpi;
    let swap = matches!(orient, 5..=8);
    let (iw_px, ih_px) = if swap { (h, w) } else { (w, h) };
    let l = layout(iw_px as f64 / if swap { dy } else { dx }, ih_px as f64 / if swap { dx } else { dy }, o);

    // plain JPEG: embed original bytes (metadata stripped); EXIF rotation via the page matrix
    let mut rot = 0i32;
    let mut img: Option<ImageData> = None;
    if fmt == ImageFormat::Jpeg && !o.convert && !o.limit_dpi && o.quality >= 100 && matches!(orient, 1 | 3 | 6 | 8) {
        if let Some(c) = cleaned {
            if let Some(x) = jpeg_image(c) {
                img = Some(x);
                rot = match orient { 3 => 180, 6 => -90, 8 => 90, _ => 0 };
            }
        }
    }
    let img = match img {
        Some(i) => i,
        None => {
            let mut dec = image::ImageReader::with_format(Cursor::new(&bytes), fmt).into_decoder().map_err(e)?;
            let icc = dec.icc_profile().ok().flatten();
            let di = DynamicImage::from_decoder(dec).map_err(e)?;
            let lossless = matches!(fmt, ImageFormat::Png | ImageFormat::Bmp | ImageFormat::Tiff | ImageFormat::Gif);
            raster(di, o, lossless, orient, icc, l.draw_w, l.draw_h)?
        }
    };

    let (x, y, dw, dh) = (l.x * 72.0, (l.page_h - l.y_top - l.draw_h) * 72.0, l.draw_w * 72.0, l.draw_h * 72.0);
    let matrix = match rot {
        -90 => [0.0, -dh, dw, 0.0, x, y + dh],
        90 => [0.0, dh, -dw, 0.0, x + dw, y],
        180 => [-dw, 0.0, 0.0, -dh, x + dw, y + dh],
        _ => [dw, 0.0, 0.0, dh, x, y],
    };
    Ok(Prepared { page_w: l.page_w * 72.0, page_h: l.page_h * 72.0, matrix, img })
}

fn prepare_safe(path: &Path, o: &Options) -> R<Prepared> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| prepare(path, o)))
        .unwrap_or_else(|_| Err("decoder crashed on this file".into()))
        .map_err(|m| format!("{}: {}", path.file_name().unwrap_or_default().to_string_lossy(), m))
}

// ------------------------------------------------------------------ build
type Out = Pdf<BufWriter<fs::File>>;

fn open_pdf(path: &Path) -> R<Out> {
    let f = fs::File::create(path).map_err(|x| format!("{}: {}", path.display(), x))?;
    Pdf::new(BufWriter::with_capacity(1 << 20, f), CREATOR).map_err(e)
}

pub fn build(files: &[PathBuf], o: &Options, progress: &dyn Fn(usize, usize)) -> R<Vec<PathBuf>> {
    if files.is_empty() { return Err("No image files selected.".into()); }
    let folder = if o.out_folder.is_empty() { files[0].parent().map(Path::to_path_buf).unwrap_or_default() } else { PathBuf::from(&o.out_folder) };
    fs::create_dir_all(&folder).map_err(e)?;

    let mut outputs: Vec<PathBuf> = Vec::new();
    let mut pdf: Option<Out> = None;
    let batch = (rayon::current_num_threads() * 2).max(2);
    let mut done = 0usize;

    let result: R<()> = (|| {
        for chunk in files.chunks(batch) {
            let prepared: Vec<R<Prepared>> = chunk.par_iter().map(|p| prepare_safe(p, o)).collect();
            for (path, prep) in chunk.iter().zip(prepared) {
                let prep = prep?;
                if o.single {
                    if pdf.is_none() {
                        let cur = folder.join(format!("{}.pdf", if o.single_name.is_empty() { "output" } else { &o.single_name }));
                        pdf = Some(open_pdf(&cur)?);
                        outputs.push(cur);
                    }
                } else {
                    let mut base = path.file_name().unwrap_or_default().to_string_lossy().to_string();
                    if !o.keep_ext { base = path.file_stem().unwrap_or_default().to_string_lossy().to_string(); }
                    let cur = folder.join(format!("{}.pdf", base));
                    pdf = Some(open_pdf(&cur)?);
                    outputs.push(cur);
                }
                let p = pdf.as_mut().unwrap();
                let id = p.image(&prep.img).map_err(e)?;
                p.page(prep.page_w, prep.page_h, id, prep.matrix).map_err(e)?;
                if !o.single { pdf.take().unwrap().close().map_err(e)?; }
                done += 1;
                progress(done, files.len());
            }
        }
        if let Some(p) = pdf.take() { p.close().map_err(e)?; }
        Ok(())
    })();

    if let Err(m) = result {
        drop(pdf.take());
        if o.single { for f in &outputs { let _ = fs::remove_file(f); } } // don't leave a truncated PDF behind
        return Err(m);
    }
    Ok(outputs)
}
