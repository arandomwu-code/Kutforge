//! The project: tracks, clips, media and what a clip looks like at a moment.
use crate::params::*;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// Never fails: serde refuses a path that is no text, and then nothing of the project would be saved.
fn as_text<S: serde::Serializer>(p: &std::path::Path, s: S) -> Result<S::Ok, S::Error> { s.serialize_str(&p.to_string_lossy()) }
use std::sync::Arc;

pub const MAX_TRACKS_PER_KIND: usize = 24;
pub const MAX_CLIPS: usize = 5000;
pub const MAX_MEDIA: usize = 2000;
pub const MAX_FONTS: usize = 200;
pub const MAX_MARKERS: usize = 1000;
pub const MIN_CLIP: f64 = 0.02;
pub const MAX_TIME: f64 = 360_000.0;
pub const MIN_SPEED: f64 = 0.1;
pub const MAX_SPEED: f64 = 16.0;
pub const MAX_TRANSITION: f64 = 5.0;
pub const MAX_TEXT: usize = 2000;
/// Clips closer than this count as touching.
pub const EPS: f64 = 1e-4;

pub fn new_id() -> String {
    let mut b = [0u8; 9];
    if getrandom::fill(&mut b).is_err() {
        use std::sync::atomic::{AtomicU64, Ordering};
        static N: AtomicU64 = AtomicU64::new(1);
        let n = N.fetch_add(1, Ordering::Relaxed) ^ (std::process::id() as u64) << 40;
        b[..8].copy_from_slice(&n.to_le_bytes());
    }
    const C: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut s = String::from("k");
    for c in b.chunks(3) {
        let n = (c[0] as usize) << 16 | (c[1] as usize) << 8 | c[2] as usize;
        for i in 0..4 { s.push(C[n >> (18 - 6 * i) & 63] as char); }
    }
    s
}

pub fn is_safe_id(s: &str) -> bool {
    !s.is_empty() && s.len() <= 128 && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TrackKind { Video, Audio }

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MediaKind { Video, Audio, Image }

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Media {
    pub id: String,
    pub name: String,
    pub kind: MediaKind,
    #[serde(serialize_with = "as_text")]
    pub path: PathBuf,
    #[serde(default)]
    pub duration: f64,
    #[serde(default)]
    pub width: u32,
    #[serde(default)]
    pub height: u32,
    #[serde(default)]
    pub fps: f64,
    #[serde(default)]
    pub has_audio: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Font {
    pub id: String,
    pub name: String,
    #[serde(serialize_with = "as_text")]
    pub path: PathBuf,
}

fn one() -> f64 { 1.0 }

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Track {
    pub id: String,
    pub kind: TrackKind,
    pub name: String,
    #[serde(default)]
    pub muted: bool,
    #[serde(default)]
    pub solo: bool,
    #[serde(default)]
    pub locked: bool,
    #[serde(default)]
    pub hidden: bool,
    #[serde(default = "one")]
    pub volume: f64,
    /// Gets quieter by itself while other tracks have sound (music under a voice).
    #[serde(default)]
    pub duck: bool,
}

impl Track {
    pub fn new(kind: TrackKind, name: impl Into<String>) -> Self {
        Track { id: new_id(), kind, name: name.into(), muted: false, solo: false, locked: false, hidden: false, volume: 1.0, duck: false }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Blend {
    #[default]
    Normal,
    Multiply,
    Screen,
    Overlay,
    Add,
    Darken,
    Lighten,
    SoftLight,
    HardLight,
    Difference,
}
impl Blend {
    pub const ALL: [(Blend, &'static str); 10] = [
        (Blend::Normal, "Normal"), (Blend::Multiply, "Multiply"), (Blend::Screen, "Screen"), (Blend::Overlay, "Overlay"),
        (Blend::Add, "Add"), (Blend::Darken, "Darken"), (Blend::Lighten, "Lighten"), (Blend::SoftLight, "Soft light"),
        (Blend::HardLight, "Hard light"), (Blend::Difference, "Difference"),
    ];
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TransitionKind {
    #[default]
    Crossfade,
    DipBlack,
    DipWhite,
    WipeLeft,
    WipeRight,
    WipeUp,
    WipeDown,
    SlideLeft,
    SlideRight,
    PushLeft,
    PushRight,
    PushUp,
    PushDown,
    Circle,
    CircleClose,
    Clock,
    Diamond,
    Blinds,
    Zoom,
    ZoomBlur,
    Spin,
    WhipPan,
    Blur,
    Dissolve,
    Pixelate,
    Glitch,
}
impl TransitionKind {
    pub const ALL: [(TransitionKind, &'static str); 26] = {
        use TransitionKind::*;
        [
            (Crossfade, "Crossfade"), (DipBlack, "Dip to black"), (DipWhite, "Dip to white"), (Dissolve, "Dissolve"),
            (WipeLeft, "Wipe left"), (WipeRight, "Wipe right"), (WipeUp, "Wipe up"), (WipeDown, "Wipe down"),
            (SlideLeft, "Slide left"), (SlideRight, "Slide right"), (PushLeft, "Push left"), (PushRight, "Push right"),
            (PushUp, "Push up"), (PushDown, "Push down"), (Circle, "Circle"), (CircleClose, "Circle close"),
            (Clock, "Clock"), (Diamond, "Diamond"), (Blinds, "Blinds"), (Zoom, "Zoom"),
            (ZoomBlur, "Zoom blur"), (Spin, "Spin"), (WhipPan, "Whip pan"), (Blur, "Blur"),
            (Pixelate, "Pixelate"), (Glitch, "Glitch"),
        ]
    };
    pub fn label(self) -> &'static str { Self::ALL.iter().find(|x| x.0 == self).map(|x| x.1).unwrap_or("") }
}

/// A transition into this clip from the clip right before it on the track.
/// The two clips overlap by `duration`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Transition {
    pub kind: TransitionKind,
    pub duration: f64,
    pub from: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum MaskShape { #[default] None, Rectangle, Ellipse }

#[derive(Clone, Copy, Debug, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Mask { pub shape: MaskShape, pub invert: bool }

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ChromaKey {
    pub on: bool,
    pub color: [u8; 3],
    pub similarity: f64,
    pub softness: f64,
    pub spill: f64,
}
impl Default for ChromaKey {
    fn default() -> Self { ChromaKey { on: false, color: [0, 190, 60], similarity: 40.0, softness: 12.0, spill: 60.0 } }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct AudioFx {
    pub denoise: bool,
    pub denoise_strength: f64,
    pub eq_low: f64,
    pub eq_mid: f64,
    pub eq_high: f64,
    pub low_cut: bool,
    pub compress: bool,
    pub compress_amount: f64,
}
impl Default for AudioFx {
    fn default() -> Self { AudioFx { denoise: false, denoise_strength: 40.0, eq_low: 0.0, eq_mid: 0.0, eq_high: 0.0, low_cut: false, compress: false, compress_amount: 50.0 } }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Align { Left, #[default] Center, Right }
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Anchor { Top, Middle, #[default] Bottom }

pub const BUILTIN_FONTS: [(&str, &str); 5] = [
    ("figtree", "Figtree (Sans)"), ("caprasimo", "Caprasimo (Display)"), ("sans", "Sans Serif"), ("serif", "Serif"), ("mono", "Monospace"),
];

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TextProps {
    pub content: String,
    pub font: String,
    pub bold: bool,
    pub italic: bool,
    pub color: [u8; 3],
    pub align: Align,
    pub anchor: Anchor,
    pub bg: bool,
    pub bg_color: [u8; 3],
    pub bg_opacity: f64,
    pub bg_radius: f64,
    pub outline: f64,
    pub outline_color: [u8; 3],
    pub shadow: f64,
    pub shadow_color: [u8; 3],
    pub letter_spacing: f64,
    pub line_height: f64,
}
impl Default for TextProps {
    fn default() -> Self {
        TextProps {
            content: "Text".into(), font: "figtree".into(), bold: false, italic: false, color: [255; 3],
            align: Align::Center, anchor: Anchor::Bottom, bg: false, bg_color: [0; 3], bg_opacity: 55.0, bg_radius: 0.0,
            outline: 0.0, outline_color: [0; 3], shadow: 0.0, shadow_color: [0; 3], letter_spacing: 0.0, line_height: 1.28,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ShapeKind { #[default] Rectangle, Ellipse }

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ShapeProps {
    pub kind: ShapeKind,
    pub color: [u8; 3],
    /// Percent of the frame.
    pub width: f64,
    pub height: f64,
}
impl Default for ShapeProps {
    fn default() -> Self { ShapeProps { kind: ShapeKind::Rectangle, color: [198, 113, 57], width: 40.0, height: 20.0 } }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", tag = "type")]
pub enum ClipKind {
    #[serde(rename_all = "camelCase")]
    Media { media: String },
    Text { text: TextProps },
    Shape { shape: ShapeProps },
}

fn is_false(b: &bool) -> bool { !*b }
fn is_def<T: Default + PartialEq>(v: &T) -> bool { *v == T::default() }

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Clip {
    pub id: String,
    pub track: String,
    #[serde(flatten)]
    pub kind: ClipKind,
    pub start: f64,
    /// Length on the TIMELINE. Source used = the speed integrated over it.
    pub duration: f64,
    #[serde(default)]
    pub in_point: f64,
    #[serde(default = "one")]
    pub speed: f64,
    /// Speed over time (keys in clip-local seconds, value = speed). Empty = `speed`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ramp: Vec<Key>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub reversed: bool,
    /// Shows the one picture at `in_point`.
    #[serde(default, skip_serializing_if = "is_false")]
    pub freeze: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub muted: bool,
    #[serde(default, skip_serializing_if = "is_def")]
    pub values: Values,
    #[serde(default, skip_serializing_if = "is_def")]
    pub anim: Anim,
    #[serde(default, skip_serializing_if = "is_def")]
    pub blend: Blend,
    #[serde(default, skip_serializing_if = "is_false")]
    pub flip_h: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub flip_v: bool,
    #[serde(default)]
    pub fade_in: f64,
    #[serde(default)]
    pub fade_out: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transition: Option<Transition>,
    #[serde(default, skip_serializing_if = "is_def")]
    pub mask: Mask,
    #[serde(default, skip_serializing_if = "is_def")]
    pub chroma: ChromaKey,
    #[serde(default, skip_serializing_if = "is_def")]
    pub audio: AudioFx,
}

impl Clip {
    pub fn new(track: &str, kind: ClipKind, start: f64, duration: f64) -> Clip {
        Clip {
            id: new_id(), track: track.into(), kind, start, duration, in_point: 0.0, speed: 1.0, ramp: vec![], reversed: false, freeze: false,
            muted: false, values: Values::default(), anim: Anim::default(), blend: Blend::Normal, flip_h: false, flip_v: false,
            fade_in: 0.0, fade_out: 0.0, transition: None, mask: Mask::default(), chroma: ChromaKey::default(), audio: AudioFx::default(),
        }
    }
    pub fn end(&self) -> f64 { self.start + self.duration }
    pub fn contains(&self, t: f64) -> bool { t >= self.start - 1e-9 && t < self.end() - 1e-9 }
    pub fn media_id(&self) -> Option<&str> { if let ClipKind::Media { media } = &self.kind { Some(media) } else { None } }
    pub fn text(&self) -> Option<&TextProps> { if let ClipKind::Text { text } = &self.kind { Some(text) } else { None } }
    pub fn text_mut(&mut self) -> Option<&mut TextProps> { if let ClipKind::Text { text } = &mut self.kind { Some(text) } else { None } }
    pub fn shape(&self) -> Option<&ShapeProps> { if let ClipKind::Shape { shape } = &self.kind { Some(shape) } else { None } }
    pub fn shape_mut(&mut self) -> Option<&mut ShapeProps> { if let ClipKind::Shape { shape } = &mut self.kind { Some(shape) } else { None } }
    pub fn is_text(&self) -> bool { matches!(self.kind, ClipKind::Text { .. }) }

    /// A parameter at `t` seconds into the clip, keyframes included.
    pub fn param(&self, p: Param, t: f64) -> f64 {
        match self.anim.0.get(&p) {
            Some(keys) => eval_keys(keys, t).unwrap_or_else(|| self.values.get(p)),
            None => self.values.get(p),
        }
    }
    /// Sets a parameter the way the editor does: on an animated one it writes a
    /// keyframe at `t`, otherwise it changes the plain value.
    pub fn set_param(&mut self, p: Param, t: f64, v: f64, tolerance: f64) {
        let v = p.clamp(v);
        match self.anim.0.get_mut(&p) {
            Some(keys) if !keys.is_empty() => put_key(keys, t, v, tolerance),
            _ => self.values.set(p, v),
        }
    }

    pub fn speed_at(&self, t: f64) -> f64 { eval_keys(&self.ramp, t).unwrap_or(self.speed).clamp(MIN_SPEED, MAX_SPEED) }

    /// Source seconds played between the clip's start and `t` (negative before it).
    pub fn source_span(&self, t: f64) -> f64 {
        if self.freeze { return 0.0; }
        if self.ramp.is_empty() { return self.speed.clamp(MIN_SPEED, MAX_SPEED) * t; }
        self.ramp_integral(t) - self.ramp_integral(0.0)
    }
    /// Integral of the speed from the first key to `t`. Between keys the curve
    /// is an ease (a cubic at most), which 3-point Gauss integrates exactly on
    /// each half.
    fn ramp_integral(&self, t: f64) -> f64 {
        let k = &self.ramp;
        let first = k[0];
        if t <= first.t { return self.speed_at(first.t) * (t - first.t); }
        let mut acc = 0.0;
        for i in 0..k.len() {
            let a = k[i].t;
            let b = k.get(i + 1).map(|n| n.t).unwrap_or(f64::INFINITY);
            let hi = t.min(b);
            if hi <= a { break; }
            if !b.is_finite() { acc += self.speed_at(a + 1e-12) * (hi - a); break; }
            let mid = (a + b) / 2.0;
            for (lo, up) in [(a, hi.min(mid)), (mid, hi)] {
                if up <= lo { continue; }
                let (c, h) = ((lo + up) / 2.0, (up - lo) / 2.0);
                let g = 0.774_596_669_241_483_4;
                acc += h * (5.0 * self.speed_at(c - g * h) + 8.0 * self.speed_at(c) + 5.0 * self.speed_at(c + g * h)) / 9.0;
            }
        }
        acc
    }
    pub fn source_len(&self) -> f64 { self.source_span(self.duration) }
    /// The source time shown `t` seconds into the clip.
    pub fn source_at(&self, t: f64) -> f64 {
        if self.freeze { return self.in_point; }
        if self.reversed { (self.in_point + self.source_len() - self.source_span(t)).max(self.in_point) } else { self.in_point + self.source_span(t) }
    }
    /// The longest this clip can be on the timeline if it may use `avail`
    /// seconds of source from its start.
    pub fn duration_for_source(&self, avail: f64) -> f64 {
        if self.freeze { return MAX_TIME; }
        if avail <= 0.0 { return 0.0; }
        if self.ramp.is_empty() { return avail / self.speed.clamp(MIN_SPEED, MAX_SPEED); }
        let (mut lo, mut hi) = (0.0, avail / MIN_SPEED);
        for _ in 0..60 { let m = (lo + hi) / 2.0; if self.source_span(m) <= avail { lo = m } else { hi = m } }
        lo
    }

    /// How far the left edge can move out before using `room` seconds of source.
    pub fn reach_left(&self, room: f64) -> f64 {
        if self.freeze { return MAX_TIME; }
        if room <= 0.0 { return 0.0; }
        if self.ramp.is_empty() { return room / self.speed.clamp(MIN_SPEED, MAX_SPEED); }
        let (mut lo, mut hi) = (0.0, room / MIN_SPEED);
        for _ in 0..60 { let m = (lo + hi) / 2.0; if -self.source_span(-m) <= room { lo = m } else { hi = m } }
        lo
    }

    /// 1 inside the clip, sinking to 0 over the fades.
    pub fn fade_at(&self, t: f64) -> f64 {
        let mut a: f64 = 1.0;
        if self.fade_in > 0.0 && t < self.fade_in { a = a.min(t / self.fade_in); }
        let left = self.duration - t;
        if self.fade_out > 0.0 && left < self.fade_out { a = a.min(left / self.fade_out); }
        a.clamp(0.0, 1.0)
    }
    /// Mirrors the picture (`side`: left and right, otherwise top and bottom). What a crop
    /// hides goes to the other side with it, and the same part stays in sight.
    pub fn mirror(&mut self, side: bool, on: bool) {
        let (now, a, b) = if side { (&mut self.flip_h, Param::CropLeft, Param::CropRight) } else { (&mut self.flip_v, Param::CropTop, Param::CropBottom) };
        if *now == on { return; } *now = on;
        let (x, y) = (self.values.get(a), self.values.get(b)); self.values.set(a, y); self.values.set(b, x);
        let (x, y) = (self.anim.0.remove(&a), self.anim.0.remove(&b)); if let Some(k) = y { self.anim.0.insert(a, k); } if let Some(k) = x { self.anim.0.insert(b, k); }
    }
    pub fn clamp_fades(&mut self) {
        let d = self.duration.max(0.01);
        self.fade_in = self.fade_in.clamp(0.0, d);
        self.fade_out = self.fade_out.clamp(0.0, d);
        let sum = self.fade_in + self.fade_out;
        // The margin keeps a saved project exactly the same when it is opened again.
        if sum > d + 1e-9 { let k = d / sum; self.fade_in *= k; self.fade_out *= k; }
    }

    pub fn sanitize(&mut self) {
        let fin = |v: f64, lo: f64, hi: f64, d: f64| if v.is_finite() { v.clamp(lo, hi) } else { d };
        self.start = fin(self.start, 0.0, MAX_TIME, 0.0);
        self.duration = fin(self.duration, MIN_CLIP, MAX_TIME, 1.0);
        self.in_point = fin(self.in_point, 0.0, MAX_TIME, 0.0);
        self.speed = fin(self.speed, MIN_SPEED, MAX_SPEED, 1.0);
        sanitize_keys(&mut self.ramp, MIN_SPEED, MAX_SPEED);
        self.anim.sanitize();
        self.fade_in = fin(self.fade_in, 0.0, MAX_TIME, 0.0);
        self.fade_out = fin(self.fade_out, 0.0, MAX_TIME, 0.0);
        self.clamp_fades();
        let c = &mut self.chroma;
        c.similarity = fin(c.similarity, 0.0, 100.0, 40.0);
        c.softness = fin(c.softness, 0.0, 100.0, 12.0);
        c.spill = fin(c.spill, 0.0, 100.0, 60.0);
        let a = &mut self.audio;
        a.denoise_strength = fin(a.denoise_strength, 0.0, 100.0, 40.0);
        a.compress_amount = fin(a.compress_amount, 0.0, 100.0, 50.0);
        for v in [&mut a.eq_low, &mut a.eq_mid, &mut a.eq_high] { *v = fin(*v, -18.0, 18.0, 0.0); }
        if let Some(t) = &mut self.transition {
            t.duration = fin(t.duration, 0.0, MAX_TRANSITION, 0.0);
            if t.duration <= 0.0 || !is_safe_id(&t.from) { self.transition = None; }
        }
        match &mut self.kind {
            ClipKind::Media { .. } => {}
            ClipKind::Text { text: t } => {
                if t.content.chars().count() > MAX_TEXT { t.content = t.content.chars().take(MAX_TEXT).collect(); }
                t.bg_opacity = fin(t.bg_opacity, 0.0, 100.0, 55.0);
                t.bg_radius = fin(t.bg_radius, 0.0, 100.0, 0.0);
                t.outline = fin(t.outline, 0.0, 100.0, 0.0);
                t.shadow = fin(t.shadow, 0.0, 100.0, 0.0);
                t.letter_spacing = fin(t.letter_spacing, -20.0, 100.0, 0.0);
                t.line_height = fin(t.line_height, 0.7, 3.0, 1.28);
                self.freeze = false; self.reversed = false; self.ramp.clear(); self.speed = 1.0; self.transition = None;
            }
            ClipKind::Shape { shape: s } => {
                s.width = fin(s.width, 0.5, 200.0, 40.0);
                s.height = fin(s.height, 0.5, 200.0, 20.0);
                self.freeze = false; self.reversed = false; self.ramp.clear(); self.speed = 1.0; self.transition = None;
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Marker { pub t: f64, #[serde(default)] pub label: String, #[serde(default)] pub color: u8 }

pub struct Aspect { pub key: &'static str, pub label: &'static str, pub w: u32, pub h: u32 }
pub const ASPECTS: [Aspect; 7] = [
    Aspect { key: "16:9", label: "16:9  Widescreen", w: 16, h: 9 },
    Aspect { key: "9:16", label: "9:16  Vertical", w: 9, h: 16 },
    Aspect { key: "1:1", label: "1:1  Square", w: 1, h: 1 },
    Aspect { key: "4:5", label: "4:5  Portrait", w: 4, h: 5 },
    Aspect { key: "4:3", label: "4:3  Classic", w: 4, h: 3 },
    Aspect { key: "3:4", label: "3:4  Portrait classic", w: 3, h: 4 },
    Aspect { key: "21:9", label: "21:9  Cinematic", w: 21, h: 9 },
];
pub fn aspect_by_key(k: &str) -> &'static Aspect { ASPECTS.iter().find(|a| a.key == k).unwrap_or(&ASPECTS[0]) }
pub fn nearest_aspect(w: u32, h: u32) -> &'static str {
    if w == 0 || h == 0 { return "16:9"; }
    let r = w as f64 / h as f64;
    ASPECTS.iter().min_by(|a, b| (a.w as f64 / a.h as f64 - r).abs().total_cmp(&(b.w as f64 / b.h as f64 - r).abs())).unwrap().key
}
/// Frame size for a short edge (1080 = "1080p") in an aspect; both sides even.
pub fn frame_size(aspect: &str, short: u32) -> (u32, u32) {
    let a = aspect_by_key(aspect);
    let (l, s) = (a.w.max(a.h) as f64, a.w.min(a.h) as f64);
    let short = (short / 2 * 2).max(2);
    let long = ((short as f64 * l / s) / 2.0).round() as u32 * 2;
    if a.w >= a.h { (long, short) } else { (short, long) }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Project {
    pub name: String,
    pub aspect: String,
    /// True once a person (or a saved file) chose the aspect: never auto-detected again.
    pub aspect_chosen: bool,
    pub background: [u8; 3],
    pub theme: String,
    /// Top of the picture first, like the timeline shows them.
    pub tracks: Vec<Track>,
    pub clips: Vec<Arc<Clip>>,
    pub media: Vec<Arc<Media>>,
    pub fonts: Vec<Font>,
    pub markers: Vec<Marker>,
    /// Only this part is exported when set.
    pub range: Option<(f64, f64)>,
    /// Which project this is, whatever it is called and wherever it lies: its
    /// backups are found by it. Empty in files from before 5.3.
    #[serde(default)]
    pub uid: String,
}

impl Default for Project {
    fn default() -> Self {
        Project {
            name: "My Video".into(), aspect: "16:9".into(), aspect_chosen: false, background: [0, 0, 0], theme: "cream".into(),
            tracks: vec![Track::new(TrackKind::Video, "Video 2"), Track::new(TrackKind::Video, "Video 1"), Track::new(TrackKind::Audio, "Audio 1")],
            clips: vec![], media: vec![], fonts: vec![], markers: vec![], range: None, uid: String::new(),
        }
    }
}

impl Project {
    pub fn clip(&self, id: &str) -> Option<&Arc<Clip>> { self.clips.iter().find(|c| c.id == id) }
    pub fn clip_mut(&mut self, id: &str) -> Option<&mut Clip> { self.clips.iter_mut().find(|c| c.id == id).map(Arc::make_mut) }
    pub fn track(&self, id: &str) -> Option<&Track> { self.tracks.iter().find(|t| t.id == id) }
    pub fn track_mut(&mut self, id: &str) -> Option<&mut Track> { self.tracks.iter_mut().find(|t| t.id == id) }
    pub fn media(&self, id: &str) -> Option<&Arc<Media>> { self.media.iter().find(|m| m.id == id) }
    pub fn clip_media(&self, c: &Clip) -> Option<&Arc<Media>> { self.media(c.media_id()?) }
    pub fn duration(&self) -> f64 { self.clips.iter().fold(0.0, |m, c| m.max(c.end())) }
    /// Clips of a track in time order.
    pub fn track_clips(&self, track: &str) -> Vec<&Arc<Clip>> {
        let mut v: Vec<_> = self.clips.iter().filter(|c| c.track == track).collect();
        v.sort_by(|a, b| a.start.total_cmp(&b.start));
        v
    }
    /// Whether the clip has a file that plays (video or sound, not a still).
    pub fn is_timed(&self, c: &Clip) -> bool { !c.freeze && self.clip_media(c).is_some_and(|m| m.kind != MediaKind::Image) }
    pub fn clip_name(&self, c: &Clip) -> String {
        match &c.kind {
            ClipKind::Media { .. } => self.clip_media(c).map(|m| m.name.clone()).unwrap_or_else(|| "Missing".into()),
            ClipKind::Text { text } => { let l: String = text.content.lines().next().unwrap_or("").chars().take(60).collect(); if l.trim().is_empty() { "Text".into() } else { l } }
            ClipKind::Shape { shape } => match shape.kind { ShapeKind::Rectangle => "Rectangle".into(), ShapeKind::Ellipse => "Ellipse".into() },
        }
    }
    /// The part of the timeline an export covers.
    pub fn export_range(&self) -> (f64, f64) {
        let d = self.duration();
        match self.range { Some((a, b)) if b.min(d) - a > 0.01 => (a.max(0.0), b.min(d)), _ => (0.0, d) }
    }
    pub fn has_solo(&self) -> bool { self.tracks.iter().any(|t| t.solo) }
    pub fn track_audible(&self, t: &Track) -> bool { !t.muted && (!self.has_solo() || t.solo) }
    pub fn clip_audible(&self, c: &Clip) -> bool {
        !c.muted && !c.freeze
            && self.clip_media(c).is_some_and(|m| m.has_audio && m.kind != MediaKind::Image)
            && self.track(&c.track).is_some_and(|t| self.track_audible(t))
            && (c.values.get(Param::Volume) > 0.0 || c.anim.is_animated(Param::Volume))
    }
    pub fn has_sound(&self) -> bool { self.clips.iter().any(|c| self.clip_audible(c)) }

    /// The transition into `c`, if it is really in effect: the clip before it
    /// is still its partner and still overlaps it.
    pub fn active_transition<'a>(&'a self, c: &'a Clip) -> Option<(&'a Transition, &'a Arc<Clip>)> {
        let tr = c.transition.as_ref()?;
        let from = self.clip(&tr.from)?;
        if from.track != c.track || !matches!(c.kind, ClipKind::Media { .. }) || !matches!(from.kind, ClipKind::Media { .. }) { return None; }
        if (from.end() - tr.duration - c.start).abs() > 0.02 { return None; }
        Some((tr, from))
    }

    /// Everything that must always hold. Used by tests after every operation.
    pub fn check(&self) -> Result<(), String> {
        use std::collections::HashSet;
        let mut ids = HashSet::new();
        for c in &self.clips {
            if !ids.insert(&c.id) { return Err(format!("duplicate clip id {}", c.id)); }
            if !(c.start.is_finite() && c.duration.is_finite() && c.in_point.is_finite()) { return Err("non-finite time".into()); }
            if c.start < -EPS || c.duration < MIN_CLIP - EPS { return Err(format!("bad time {} {}", c.start, c.duration)); }
            if c.in_point < -EPS { return Err("negative in point".into()); }
            let t = self.track(&c.track).ok_or("clip on a missing track")?;
            let media = c.media_id().map(|m| self.media(m).ok_or("clip with missing media")).transpose()?;
            let audio_only = media.is_some_and(|m| m.kind == MediaKind::Audio);
            if audio_only && t.kind != TrackKind::Audio { return Err("sound on a video track".into()); }
            if t.kind == TrackKind::Audio && !media.is_some_and(|m| m.kind != MediaKind::Image) { return Err("picture on an audio track".into()); }
            if let Some(m) = media {
                if self.is_timed(c) && m.duration > 0.0 && c.in_point + c.source_len() > m.duration + 0.05 {
                    return Err(format!("clip runs past its source: {} + {} > {}", c.in_point, c.source_len(), m.duration));
                }
            }
            if c.fade_in + c.fade_out > c.duration + 1e-6 { return Err("fades longer than the clip".into()); }
        }
        for t in &self.tracks {
            let v = self.track_clips(&t.id);
            for w in v.windows(2) {
                let over = w[0].end() - w[1].start;
                let allowed = match self.active_transition(w[1]) { Some((tr, from)) if from.id == w[0].id => tr.duration + 0.001, _ => 0.002 };
                if over > allowed { return Err(format!("clips overlap by {over:.4} (allowed {allowed:.4})")); }
            }
            for w in v.windows(3) { if w[0].end() - w[2].start > 0.002 { return Err("three clips overlap".into()); } }
        }
        if !self.tracks.iter().any(|t| t.kind == TrackKind::Video) || !self.tracks.iter().any(|t| t.kind == TrackKind::Audio) { return Err("missing a track kind".into()); }
        Ok(())
    }
}
