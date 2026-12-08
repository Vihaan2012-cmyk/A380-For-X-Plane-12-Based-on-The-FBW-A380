//! Chart sheets for the Charts page: a PDF page through PDFium or a PNG or JPEG decoded here, written as a PNG the efbx display draws as a background image.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use super::pdf::{self, PdfRenderer, Pdfium};

/// The longest side of a drawn sheet in pixels; the display keeps every sheet it has decoded.
pub const MAX_SIDE: u32 = 2200;
/// How many drawn sheets stay on disk.
const KEEP: usize = 40;

#[derive(Clone, Debug, PartialEq)]
pub struct Sheet {
    pub file: PathBuf,
    pub width: u32,
    pub height: u32,
    pub page: usize,
    pub pages: usize,
}

static PDFIUM: Mutex<Option<Result<Pdfium, String>>> = Mutex::new(None);

/// Where PDFium is looked for: `A380_PDFIUM_DIR`, then beside the plugin binary, then the plugin folder.
fn pdfium_dirs() -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = std::env::var_os("A380_PDFIUM_DIR").map(PathBuf::from).into_iter().collect();
    if let Some(p) = crate::js_bridge::plugin_dir() {
        dirs.push(p.join("64"));
        dirs.push(p);
    }
    dirs
}

fn with_pdfium<T>(f: impl FnOnce(&mut Pdfium) -> Result<T, String>) -> Result<T, String> {
    let mut g = PDFIUM.lock().unwrap_or_else(PoisonError::into_inner);
    let slot = g.get_or_insert_with(|| {
        let mut last = format!("{} not found", pdf::library_name());
        for d in pdfium_dirs() {
            match Pdfium::load(&d, None) {
                Ok(p) => return Ok(p),
                Err(e) => last = e,
            }
        }
        Err(last)
    });
    match slot {
        Ok(p) => f(p),
        Err(e) => Err(format!("PDF charts need PDFium ({e})")),
    }
}

/// The chart's bytes: a file under Documents, a download, or a path on the AMDB Bridge.
pub fn fetch(url: &str) -> Result<Vec<u8>, String> {
    if let Some(q) = url.strip_prefix("/oit/file?") {
        return crate::oit_files::file_bytes(q).map(|(_, b)| b).ok_or_else(|| "the chart file is missing".to_string());
    }
    let full = if url.starts_with('/') {
        format!("{}{url}", crate::oans::plugin::bridge_base().ok_or("the AMDB Bridge is turned off")?)
    } else {
        url.to_string()
    };
    match crate::net::request_bytes("GET", &full, &[], "", crate::net::RECEIVE_MS) {
        Some((200, _, b)) => Ok(b),
        Some((s, _, _)) => Err(format!("the chart server replied {s}")),
        None => Err("could not download the chart".into()),
    }
}

static LAST: Mutex<Option<(String, Arc<Vec<u8>>)>> = Mutex::new(None);

/// [`fetch`], keeping the last chart so its other pages and night copy need no second download.
pub fn fetch_cached(url: &str) -> Result<Arc<Vec<u8>>, String> {
    if let Some((u, b)) = LAST.lock().unwrap_or_else(PoisonError::into_inner).as_ref() {
        if u == url {
            return Ok(b.clone());
        }
    }
    let b = Arc::new(fetch(url)?);
    *LAST.lock().unwrap_or_else(PoisonError::into_inner) = Some((url.to_string(), b.clone()));
    Ok(b)
}

pub fn is_pdf(b: &[u8]) -> bool {
    b[..b.len().min(1024)].windows(5).any(|w| w == b"%PDF-")
}

/// PNG or JPEG to straight RGBA.
pub fn decode_raster(b: &[u8]) -> Result<(u32, u32, Vec<u8>), String> {
    if b.starts_with(&[0x89, b'P', b'N', b'G']) {
        let mut d = png::Decoder::new(b);
        d.set_transformations(png::Transformations::normalize_to_color8());
        let mut r = d.read_info().map_err(|e| format!("unreadable PNG: {e}"))?;
        let mut buf = vec![0; r.output_buffer_size()];
        let info = r.next_frame(&mut buf).map_err(|e| format!("unreadable PNG: {e}"))?;
        buf.truncate(info.buffer_size());
        let rgba = match info.color_type {
            png::ColorType::Rgba => buf,
            png::ColorType::Rgb => buf.chunks_exact(3).flat_map(|p| [p[0], p[1], p[2], 255]).collect(),
            png::ColorType::GrayscaleAlpha => buf.chunks_exact(2).flat_map(|p| [p[0], p[0], p[0], p[1]]).collect(),
            _ => buf.iter().flat_map(|&g| [g, g, g, 255]).collect(),
        };
        return Ok((info.width, info.height, rgba));
    }
    if b.starts_with(&[0xFF, 0xD8]) {
        use zune_jpeg::zune_core::{bytestream::ZCursor, colorspace::ColorSpace, options::DecoderOptions};
        let mut d = zune_jpeg::JpegDecoder::new_with_options(ZCursor::new(b), DecoderOptions::default().jpeg_set_out_colorspace(ColorSpace::RGBA));
        let rgba = d.decode().map_err(|e| format!("unreadable JPEG: {e:?}"))?;
        let info = d.info().ok_or("unreadable JPEG")?;
        return Ok((info.width as u32, info.height as u32, rgba));
    }
    Err("this chart is not a PDF, PNG or JPEG".into())
}

/// Area-averaged down to at most `max` on the longest side.
pub fn shrink(w: u32, h: u32, rgba: Vec<u8>, max: u32) -> (u32, u32, Vec<u8>) {
    let k = w.max(h).div_ceil(max.max(1));
    if k <= 1 {
        return (w, h, rgba);
    }
    let (nw, nh) = (w / k, h / k);
    let mut out = Vec::with_capacity(nw as usize * nh as usize * 4);
    for y in 0..nh {
        for x in 0..nw {
            let mut acc = [0u32; 4];
            for dy in 0..k {
                let row = ((y * k + dy) * w + x * k) as usize * 4;
                for dx in 0..k as usize {
                    for (c, a) in acc.iter_mut().enumerate() {
                        *a += rgba[row + dx * 4 + c] as u32;
                    }
                }
            }
            out.extend(acc.iter().map(|a| (a / (k * k)) as u8));
        }
    }
    (nw, nh, out)
}

/// CSS `invert(0.92) hue-rotate(180deg)`, the old EFB's night charts.
pub fn night(rgba: &mut [u8]) {
    const M: [[f32; 3]; 3] = [[-0.574, 1.430, 0.144], [0.426, 0.430, 0.144], [0.426, 1.430, -0.856]];
    for p in rgba.chunks_exact_mut(4) {
        let i = [p[0], p[1], p[2]].map(|c| 0.92 * (255.0 - c as f32) + 0.08 * c as f32);
        for (c, row) in M.iter().enumerate() {
            p[c] = (row[0] * i[0] + row[1] * i[1] + row[2] * i[2]).round().clamp(0.0, 255.0) as u8;
        }
    }
}

/// Width and height from a PNG file's header.
fn png_size(file: &Path) -> Option<(u32, u32)> {
    use std::io::Read;
    let mut head = [0u8; 24];
    std::fs::File::open(file).ok()?.read_exact(&mut head).ok()?;
    (&head[12..16] == b"IHDR").then(|| (u32::from_be_bytes(head[16..20].try_into().unwrap()), u32::from_be_bytes(head[20..24].try_into().unwrap())))
}

/// Keeps the newest drawn sheets.
fn prune(dir: &Path) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    let mut files: Vec<(std::time::SystemTime, PathBuf)> = rd.flatten().filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path()))).filter(|(_, p)| p.extension().is_some_and(|x| x == "png")).collect();
    files.sort_by(|a, b| b.0.cmp(&a.0));
    for (_, p) in files.into_iter().skip(KEEP) {
        let _ = std::fs::remove_file(p);
    }
}

/// Page `page` of the chart drawn into `dir`, or the copy drawn before.
pub fn sheet(bytes: &[u8], page: usize, dark: bool, dir: &Path) -> Result<Sheet, String> {
    let pdf = is_pdf(bytes);
    let pages = if pdf { with_pdfium(|p| p.page_count(bytes))?.max(1) } else { 1 };
    let page = page.min(pages - 1);
    let file = dir.join(format!("{:016x}-{page}-{}.png", pdf::fnv64(bytes), if dark { "n" } else { "d" }));
    if let Some((width, height)) = png_size(&file) {
        return Ok(Sheet { file, width, height, page, pages });
    }
    let (w, h, mut rgba) = if pdf {
        let p = with_pdfium(|p| p.render(bytes, page, MAX_SIDE, MAX_SIDE))?;
        (p.width, p.height, p.rgba)
    } else {
        let (w, h, rgba) = decode_raster(bytes)?;
        shrink(w, h, rgba, MAX_SIDE)
    };
    if dark {
        night(&mut rgba);
    }
    std::fs::create_dir_all(dir).map_err(|e| format!("cannot write {}: {e}", dir.display()))?;
    let tmp = file.with_extension("tmp");
    std::fs::write(&tmp, pdf::encode_png(w, h, &rgba)).and_then(|_| std::fs::rename(&tmp, &file)).map_err(|e| format!("cannot write {}: {e}", file.display()))?;
    prune(dir);
    Ok(Sheet { file, width: w, height: h, page, pages })
}

/// Where drawn sheets go and the url prefix the efbx display reads them by.
pub fn cache() -> (PathBuf, String) {
    if let Some(d) = std::env::var_os("A380_CHART_CACHE") {
        return (PathBuf::from(d), String::new());
    }
    if let Some(dir) = crate::js_bridge::plugin_dir() {
        if let Some(name) = dir.file_name().and_then(|n| n.to_str()) {
            return (dir.join("chart-cache"), format!("../../../plugins/{name}/chart-cache/"));
        }
    }
    let d = std::env::temp_dir().join("a380-chart-cache");
    let prefix = format!("{}/", d.to_string_lossy().replace('\\', "/"));
    (d, prefix)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png_of(w: u32, h: u32, rgba: &[u8]) -> Vec<u8> {
        pdf::encode_png(w, h, rgba)
    }

    #[test]
    fn a_png_decodes_and_a_jpeg_is_recognised() {
        let (w, h, px) = decode_raster(&png_of(2, 1, &[255, 0, 0, 255, 0, 0, 255, 128])).unwrap();
        assert_eq!((w, h), (2, 1));
        assert_eq!(px, vec![255, 0, 0, 255, 0, 0, 255, 128]);
        assert!(decode_raster(&[0xFF, 0xD8, 0, 0]).unwrap_err().contains("JPEG"));
        assert!(decode_raster(b"hello").is_err());
        assert!(is_pdf(b"%PDF-1.7\n..."));
        assert!(!is_pdf(&png_of(1, 1, &[0; 4])));
    }

    #[test]
    fn shrink_averages_down_to_the_limit() {
        let (w, h, px) = shrink(4, 2, [[0u8, 0, 0, 255], [255, 255, 255, 255]].repeat(4).concat(), 2);
        assert_eq!((w, h), (2, 1));
        assert_eq!(px, vec![127, 127, 127, 255, 127, 127, 127, 255]);
        let (w, h, _) = shrink(3, 3, vec![0; 36], 10);
        assert_eq!((w, h), (3, 3));
    }

    #[test]
    fn night_turns_white_paper_dark_and_keeps_alpha() {
        let mut px = vec![255, 255, 255, 200, 0, 0, 0, 255];
        night(&mut px);
        assert!(px[0] < 40 && px[1] < 40 && px[2] < 40, "{px:?}");
        assert_eq!(px[3], 200);
        assert!(px[4] > 200, "{px:?}");
    }

    #[test]
    fn a_raster_sheet_is_written_once_and_reused() {
        let dir = std::env::temp_dir().join(format!("a380-chart-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let png = png_of(3, 2, &[200; 24]);
        let s = sheet(&png, 5, false, &dir).unwrap();
        assert_eq!((s.width, s.height, s.page, s.pages), (3, 2, 0, 1));
        let again = sheet(&png, 0, false, &dir).unwrap();
        assert_eq!(again, s);
        let dark = sheet(&png, 0, true, &dir).unwrap();
        assert_ne!(dark.file, s.file);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// `A380_PDFIUM_DIR` set to a folder with PDFium and `A380_CHART_PDF` to a chart PDF.
    #[test]
    #[ignore]
    fn a_pdf_page_draws_through_pdfium() {
        let bytes = std::fs::read(std::env::var("A380_CHART_PDF").unwrap()).unwrap();
        let dir = std::env::temp_dir().join("a380-chart-pdf-test");
        let _ = std::fs::remove_dir_all(&dir);
        let s = sheet(&bytes, 0, false, &dir).unwrap();
        assert!(s.width.max(s.height) == MAX_SIDE, "{s:?}");
        let (_, _, px) = decode_raster(&std::fs::read(&s.file).unwrap()).unwrap();
        assert!(px.chunks_exact(4).any(|p| p[0] < 64), "the page has ink");
        eprintln!("{}", s.file.display());
    }
}
