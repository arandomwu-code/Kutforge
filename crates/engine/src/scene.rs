//! What the frame at one moment consists of. Built from the project the same
//! way for the preview and for the export; only the size differs.
use crate::ff::Frame;
use crate::text::{Raster, TextEngine};
use kf_core::*;
use std::sync::Arc;

/// A decoded still picture, premultiplied RGBA.
pub struct Still { pub id: u64, pub w: u32, pub h: u32, pub px: Vec<u8>, pub alpha: bool }

#[derive(Clone)]
pub enum Source { Video(Frame), Still(Arc<Still>), Text(Arc<Raster>), Shape { color: [u8; 3], ellipse: bool } }

/// A rectangle on the frame, in pixels; turned about its own centre.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect { pub cx: f64, pub cy: f64, pub w: f64, pub h: f64, pub deg: f64 }
impl Rect {
    /// Frame position of a point given from the centre, in the rectangle's own directions.
    pub fn at(&self, x: f64, y: f64) -> (f64, f64) { let (s, c) = self.deg.to_radians().sin_cos(); (self.cx + x * c - y * s, self.cy + x * s + y * c) }
    pub fn local(&self, x: f64, y: f64) -> (f64, f64) { let (s, c) = self.deg.to_radians().sin_cos(); let (dx, dy) = (x - self.cx, y - self.cy); (dx * c + dy * s, -dx * s + dy * c) }
    pub fn hit(&self, x: f64, y: f64) -> bool { let (a, b) = self.local(x, y); a.abs() <= self.w / 2.0 && b.abs() <= self.h / 2.0 }
}

#[derive(Clone)]
pub struct Layer {
    /// Whose textures these are (a clip id): lets the compositor reuse them.
    pub key: String,
    pub src: Source,
    /// The whole picture; `crop` hides parts of it (left, top, right, bottom, 0..1).
    pub rect: Rect,
    pub crop: [f64; 4],
    pub flip: (bool, bool),
    pub opacity: f64,
    pub blend: Blend,
    /// Every remaining parameter at this moment, indexed by `Param`.
    pub vals: [f32; Param::COUNT],
    pub mask: Mask,
    pub chroma: ChromaKey,
}
impl Layer {
    fn val(&self, p: Param) -> f32 { self.vals[p as usize] }
    /// Fills the whole frame and lets nothing through.
    pub fn covers(&self, w: f64, h: f64) -> bool {
        let solid = match &self.src { Source::Video(f) => f.layout.is_some(), Source::Still(s) => !s.alpha, _ => false };
        let r = &self.rect;
        solid && self.opacity > 0.999 && self.blend == Blend::Normal && self.mask.shape == MaskShape::None && !self.chroma.on && self.val(Param::Radius) <= 0.0
            && self.crop == [0.0; 4] && r.deg == 0.0 && r.cx - r.w / 2.0 <= 0.01 && r.cy - r.h / 2.0 <= 0.01 && r.cx + r.w / 2.0 >= w - 0.01 && r.cy + r.h / 2.0 >= h - 0.01
    }
    /// The part of the frame this layer can touch: (x0, y0, x1, y1).
    pub fn reach(&self) -> [f64; 4] {
        let r = &self.rect; let (s, c) = r.deg.to_radians().sin_cos();
        let (hw, hh) = ((r.w * c.abs() + r.h * s.abs()) / 2.0, (r.w * s.abs() + r.h * c.abs()) / 2.0);
        [r.cx - hw - 2.0, r.cy - hh - 2.0, r.cx + hw + 2.0, r.cy + hh + 2.0]
    }
    /// Exactly the frame, with nothing changed: such a video needs no drawing.
    pub fn untouched(&self, w: f64, h: f64) -> bool {
        self.covers(w, h) && (self.rect.w - w).abs() < 0.5 && (self.rect.h - h).abs() < 0.5 && self.flip == (false, false)
            && [Param::Exposure, Param::Brightness, Param::Contrast, Param::Saturation, Param::Temperature, Param::Tint, Param::Highlights, Param::Shadows, Param::Hue, Param::Blur, Param::Sharpen, Param::Vignette, Param::Grayscale, Param::Sepia, Param::Grain].iter().all(|p| self.val(*p) as f64 == p.spec().default)
    }
}
#[derive(Clone)]
pub enum Item { Layer(Layer), Transition { a: Option<Layer>, b: Option<Layer>, kind: TransitionKind, p: f64, blend: Blend } }
#[derive(Clone)]
pub struct Scene { pub w: u32, pub h: u32, pub bg: [u8; 3], pub t: f64, pub items: Vec<Item> }

/// Where pictures come from.
pub trait Pictures {
    fn video(&mut self, clip: &Clip) -> Option<Frame>;
    fn still(&mut self, media: &Media) -> Option<Arc<Still>>;
}

fn text_size(c: &Clip) -> f64 {
    // Drawn once at the largest size it ever has, so growing text stays sharp.
    let k = c.anim.keys(Param::FontSize);
    k.iter().map(|k| k.v).fold(if k.is_empty() { c.values.get(Param::FontSize) } else { 0.0 }, f64::max)
}
fn text_raster(c: &Clip, text: &TextProps, w: f64, h: f64, te: &mut TextEngine) -> Option<Arc<Raster>> {
    let scale = c.anim.keys(Param::Scale).iter().map(|k| k.v).fold(c.values.get(Param::Scale), f64::max) / 100.0;
    // Beyond twice its size a title is drawn larger instead of stretched.
    let boost = if scale > 1.01 { scale.min(4.0) } else { 1.0 };
    let px = (text_size(c) / 100.0 * h).round().max(4.0) * boost;
    te.raster(text, px as f32, (w * boost) as f32)
}

/// The rectangle a clip's whole picture covers `lt` seconds into it. None when
/// there is nothing to see (empty text, missing media).
pub fn clip_rect(p: &Project, c: &Clip, lt: f64, w: f64, h: f64, te: &mut TextEngine) -> Option<Rect> {
    let v = |q: Param| c.param(q, lt);
    let (dx, dy, scale, deg) = (v(Param::X) / 100.0 * w, v(Param::Y) / 100.0 * h, v(Param::Scale) / 100.0, v(Param::Rotation));
    match &c.kind {
        ClipKind::Media { .. } => {
            let m = p.clip_media(c)?;
            let (mw, mh) = if m.width > 0 && m.height > 0 { (m.width as f64, m.height as f64) } else { (w, h) };
            let k = (w / mw).min(h / mh) * scale;
            Some(Rect { cx: w / 2.0 + dx, cy: h / 2.0 + dy, w: mw * k, h: mh * k, deg })
        }
        ClipKind::Shape { shape } => Some(Rect { cx: w / 2.0 + dx, cy: h / 2.0 + dy, w: shape.width / 100.0 * w * scale, h: shape.height / 100.0 * h * scale, deg }),
        ClipKind::Text { text } => {
            let r = text_raster(c, text, w, h, te)?;
            // `r` was drawn at the largest size; this is how big it is now.
            let k = v(Param::FontSize) / 100.0 * h / r.size as f64;
            let (bw, bh) = (r.bw as f64 * k, r.bh as f64 * k);
            let cx = match text.align { Align::Left => w * 0.07 + bw / 2.0, Align::Center => w / 2.0, Align::Right => w * 0.93 - bw / 2.0 };
            let cy = match text.anchor { Anchor::Top => h * 0.06 + bh / 2.0, Anchor::Middle => h / 2.0, Anchor::Bottom => h * 0.94 - bh / 2.0 };
            Some(Rect { cx: cx + dx, cy: cy + dy, w: bw * scale, h: bh * scale, deg })
        }
    }
}
fn layer(p: &Project, c: &Clip, lt: f64, w: f64, h: f64, te: &mut TextEngine, pics: &mut dyn Pictures) -> Option<Layer> {
    let mut vals = [0f32; Param::COUNT];
    for q in Param::ALL { vals[*q as usize] = c.param(*q, lt) as f32; }
    let opacity = (c.param(Param::Opacity, lt) / 100.0 * c.fade_at(lt)).clamp(0.0, 1.0);
    if opacity < 0.002 { return None; }
    let mut rect = clip_rect(p, c, lt, w, h, te)?;
    let src = match &c.kind {
        ClipKind::Media { .. } => {
            let m = p.clip_media(c)?;
            match m.kind { MediaKind::Video => Source::Video(pics.video(c)?), MediaKind::Image => Source::Still(pics.still(m)?), MediaKind::Audio => return None }
        }
        ClipKind::Shape { shape } => Source::Shape { color: shape.color, ellipse: shape.kind == ShapeKind::Ellipse },
        ClipKind::Text { text } => {
            let r = text_raster(c, text, w, h, te)?;
            // The picture is larger than the text block: room for outline, shadow and box.
            let (kx, ky) = (rect.w / r.bw as f64, rect.h / r.bh as f64);
            let off = ((r.w as f64 / 2.0 - r.ox as f64 - r.bw as f64 / 2.0) * kx, (r.h as f64 / 2.0 - r.oy as f64 - r.bh as f64 / 2.0) * ky);
            let (cx, cy) = rect.at(off.0, off.1);
            rect = Rect { cx, cy, w: r.w as f64 * kx, h: r.h as f64 * ky, deg: rect.deg };
            Source::Text(r)
        }
    };
    let crop = if matches!(c.kind, ClipKind::Media { .. }) {
        let g = |q: Param| vals[q as usize] as f64 / 100.0;
        let (mut l, mut t, mut r, mut b) = (g(Param::CropLeft), g(Param::CropTop), g(Param::CropRight), g(Param::CropBottom));
        if l + r > 0.98 { let k = 0.98 / (l + r); l *= k; r *= k; }
        if t + b > 0.98 { let k = 0.98 / (t + b); t *= k; b *= k; }
        [l, t, r, b]
    } else { [0.0; 4] };
    Some(Layer { key: c.id.clone(), src, rect, crop, flip: (c.flip_h, c.flip_v), opacity, blend: c.blend, vals, mask: c.mask, chroma: c.chroma })
}

/// Clips with a picture at `t`, bottom first, with the transition partner that
/// is still leaving.
pub fn visible<'a>(p: &'a Project, t: f64) -> Vec<(&'a Arc<Clip>, Option<(&'a Transition, &'a Arc<Clip>)>)> {
    let mut out = vec![];
    for tr in p.tracks.iter().rev().filter(|x| x.kind == TrackKind::Video && !x.hidden) {
        // The newest clip here; during a transition its partner is under it.
        let Some(c) = p.clips.iter().filter(|c| c.track == tr.id && c.contains(t)).max_by(|a, b| a.start.total_cmp(&b.start)) else { continue };
        let tr = p.active_transition(c).filter(|(x, _)| t < c.start + x.duration);
        out.push((c, tr));
    }
    out
}

pub fn build(p: &Project, t: f64, w: u32, h: u32, te: &mut TextEngine, pics: &mut dyn Pictures) -> Scene {
    let (fw, fh) = (w as f64, h as f64);
    let mut items = vec![];
    // From the top down, and no further than a picture that hides everything.
    for (c, tr) in visible(p, t).into_iter().rev() {
        let b = layer(p, c, t - c.start, fw, fh, te, pics);
        match tr {
            Some((x, from)) => {
                let a = layer(p, from, t - from.start, fw, fh, te, pics);
                if a.is_some() || b.is_some() { items.push(Item::Transition { a, b, kind: x.kind, p: ((t - c.start) / x.duration).clamp(0.0, 1.0), blend: c.blend }); }
            }
            None => if let Some(l) = b { let hides = l.covers(fw, fh); items.push(Item::Layer(l)); if hides { break; } }
        }
    }
    items.reverse();
    Scene { w, h, bg: p.background, t, items }
}
