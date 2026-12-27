//! Pictures (PNG, JPEG, GIF, WebP, BMP): read once, turned upright, kept small
//! enough for any graphics card.
use crate::scene::Still;
use image::{DynamicImage, ImageDecoder, ImageReader, Limits};
use std::io::{BufReader, Cursor};
use std::path::Path;

pub const MAX_SIDE: u32 = 16384;
pub const MAX_PIXELS: u64 = 150_000_000;
const KEEP_SIDE: u32 = 8192;

fn open(path: &Path) -> Result<ImageReader<BufReader<std::fs::File>>, String> {
    let mut r = ImageReader::open(path).map_err(|_| "This picture cannot be opened.".to_owned())?.with_guessed_format().map_err(|_| "This picture cannot be read.".to_owned())?;
    let mut l = Limits::default();
    l.max_image_width = Some(MAX_SIDE); l.max_image_height = Some(MAX_SIDE); l.max_alloc = Some(1 << 30);
    r.limits(l);
    Ok(r)
}
fn too_big() -> String { "This picture is too large or damaged.".into() }
/// Upright size, without decoding the pixels.
pub fn size(path: &Path) -> Result<(u32, u32), String> {
    if kf_core::safety::is_foreign_path(path) { return Err("This file is on another computer.".into()); }
    let mut d = open(path)?.into_decoder().map_err(|_| too_big())?;
    let (w, h) = d.dimensions();
    if w == 0 || h == 0 || w > MAX_SIDE || h > MAX_SIDE || w as u64 * h as u64 > MAX_PIXELS { return Err(too_big()); }
    let o = d.orientation().map(|o| o.to_exif()).unwrap_or(1);
    Ok(if o >= 5 { (h, w) } else { (w, h) })
}
pub fn load(path: &Path, max: u32) -> Result<Still, String> {
    size(path)?;
    let mut d = open(path)?.into_decoder().map_err(|_| too_big())?;
    let o = d.orientation().ok();
    let mut im = DynamicImage::from_decoder(d).map_err(|_| too_big())?;
    if let Some(o) = o { im.apply_orientation(o); }
    Ok(shrink(im, max))
}
/// Colour times opacity: what lies under see-through pixels must not bleed into
/// their neighbours when the picture is scaled.
pub fn premultiply(px: &mut [u8]) {
    for p in px.chunks_exact_mut(4) { let a = p[3] as u16; if a < 255 { for c in &mut p[..3] { *c = ((*c as u16 * a + 127) / 255) as u8; } } }
}
fn shrink(mut im: DynamicImage, max: u32) -> Still {
    let max = max.min(KEEP_SIDE);
    if im.width() > max || im.height() > max { im = im.thumbnail(max, max); }
    let alpha = im.color().has_alpha();
    let im = im.into_rgba8();
    let (w, h) = im.dimensions();
    let mut px = im.into_raw();
    if alpha { premultiply(&mut px); }
    static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    Still { id: N.fetch_add(1, std::sync::atomic::Ordering::Relaxed), w, h, px, alpha }
}
pub fn from_png(bytes: &[u8]) -> Result<Still, String> { ImageReader::with_format(Cursor::new(bytes), image::ImageFormat::Png).decode().map(|i| shrink(i, KEEP_SIDE)).map_err(|e| e.to_string()) }
pub fn save_png(path: &Path, w: u32, h: u32, rgba: &[u8]) -> Result<(), String> {
    let mut v = vec![];
    image::write_buffer_with_format(&mut Cursor::new(&mut v), rgba, w, h, image::ExtendedColorType::Rgba8, image::ImageFormat::Png).map_err(|e| e.to_string())?;
    kf_core::safety::atomic_write(path, &v).map_err(|e| e.to_string())
}
