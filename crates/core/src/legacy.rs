//! Reading project files: Kutforge 5's own, and those of Kutforge 3 and 4.
use crate::model::*;
use crate::params::*;
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::Arc;

pub const MAX_PROJECT_BYTES: u64 = 64 * 1024 * 1024;
/// Kutforge 4 filled empty parts of the picture with this colour.
pub const OLD_BACKGROUND: [u8; 3] = [0x2e, 0x2b, 0x25];

pub struct Loaded { pub project: Project, pub notes: Vec<String>, pub from_old: bool }

pub fn to_json(p: &Project) -> String {
    // A project always becomes text: never, whatever is wrong with it, an empty one in its place.
    let mut v = serde_json::to_value(p).expect("a project can be written down");
    v["format"] = json!("kutforge-project");
    v["version"] = json!(5);
    v.to_string()
}
/// Text of 64 MB can hold eight million tiny objects, and every one of them takes a hundred times
/// its size in memory. No film needs a tenth of this.
pub fn reasonable(b: &[u8]) -> bool {
    let (mut objects, mut commas, mut text, mut i) = (0u32, 0u32, false, 0);
    while i < b.len() {
        match b[i] { b'\\' if text => i += 1, b'"' => text = !text, b'{' if !text => objects += 1, b',' if !text => commas += 1, _ => {} }
        i += 1;
    }
    objects <= 1_000_000 && commas <= 8_000_000
}
/// What a project becomes on the disk, if it can be opened again from there.
pub fn to_file(p: &Project) -> Result<String, String> {
    let s = to_json(p);
    if s.len() as u64 > MAX_PROJECT_BYTES || !reasonable(s.as_bytes()) { return Err("It has become too large to be opened again. Remove clips or key points first.".into()); }
    Ok(s)
}
pub fn parse_bytes(b: &[u8]) -> Result<Loaded, String> {
    if !reasonable(b) { return Err("This project holds more than Kutforge can open.".into()); }
    let v: Value = serde_json::from_slice(b).map_err(|_| "This is not a Kutforge project file.".to_owned())?;
    parse_value(&v)
}
pub fn parse_value(v: &Value) -> Result<Loaded, String> {
    if !v.is_object() { return Err("This is not a Kutforge project file.".into()); }
    if v["format"] == "kutforge-project" {
        if v["version"].as_u64().unwrap_or(0) > 5 { return Err("This project was made with a newer Kutforge.".into()); }
        return Ok(load_v5(v));
    }
    if !v["clips"].is_array() && !v["tracks"].is_array() && !v["media"].is_array() { return Err("This is not a Kutforge project file.".into()); }
    Ok(load_v4(v))
}
fn list<'a>(v: &'a Value, k: &str) -> impl Iterator<Item = &'a Value> { v[k].as_array().into_iter().flatten() }
/// Reads each entry on its own, so one damaged entry never costs the rest.
fn items<T: serde::de::DeserializeOwned>(v: &Value, k: &str, max: usize) -> Vec<T> { list(v, k).take(max * 2).filter_map(|x| serde_json::from_value(x.clone()).ok()).collect() }
fn count(v: &Value, k: &str) -> usize { v[k].as_array().map_or(0, |a| a.len()) }

fn load_v5(v: &Value) -> Loaded {
    let d = Project::default();
    let s = |k: &str, d: String| v[k].as_str().map(str::to_owned).unwrap_or(d);
    let mut p = Project {
        name: s("name", d.name), aspect: s("aspect", d.aspect), aspect_chosen: true,
        background: serde_json::from_value(v["background"].clone()).unwrap_or([0; 3]), theme: s("theme", d.theme),
        tracks: items(v, "tracks", MAX_TRACKS_PER_KIND * 2), clips: items::<Clip>(v, "clips", MAX_CLIPS).into_iter().map(Arc::new).collect(),
        media: items::<Media>(v, "media", MAX_MEDIA).into_iter().map(Arc::new).collect(), fonts: items(v, "fonts", MAX_FONTS),
        markers: items(v, "markers", MAX_MARKERS), range: serde_json::from_value(v["range"].clone()).unwrap_or(None),
        uid: v["uid"].as_str().filter(|u| is_safe_id(u)).unwrap_or("").to_owned(),
    };
    finish(v, &mut p, false)
}
fn finish(v: &Value, p: &mut Project, from_old: bool) -> Loaded {
    let bad = count(v, "clips").saturating_sub(p.clips.len());
    let mut notes = p.sanitize();
    if bad > 0 { notes.insert(0, format!("{bad} unreadable clips")); }
    Loaded { project: std::mem::take(p), notes, from_old }
}

fn num(v: &Value, k: &str, d: f64) -> f64 { v[k].as_f64().filter(|n| n.is_finite()).unwrap_or(d) }
fn flag(v: &Value, k: &str) -> bool { v[k].as_bool().unwrap_or(false) }
pub fn hex(s: Option<&str>, d: [u8; 3]) -> [u8; 3] {
    let Some(h) = s.and_then(|s| s.strip_prefix('#')).filter(|h| h.len() == 6 && h.is_ascii()) else { return d };
    let p = |i: usize| u8::from_str_radix(&h[i..i + 2], 16);
    match (p(0), p(2), p(4)) { (Ok(r), Ok(g), Ok(b)) => [r, g, b], _ => d }
}

fn load_v4(v: &Value) -> Loaded {
    let mut p = Project { tracks: vec![], aspect_chosen: true, background: OLD_BACKGROUND, ..Default::default() };
    if let Some(n) = v["projectName"].as_str() { p.name = n.into(); }
    if let Some(n) = v["aspect"].as_str() { p.aspect = n.into(); }
    if let Some(n) = v["theme"].as_str() { p.theme = n.into(); }
    for m in list(v, "media").take(MAX_MEDIA) {
        let kind = match m["type"].as_str() { Some("video") => MediaKind::Video, Some("audio") => MediaKind::Audio, Some("image") => MediaKind::Image, _ => continue };
        let (Some(id), Some(path)) = (m["id"].as_str(), m["path"].as_str()) else { continue };
        p.media.push(Arc::new(Media {
            id: id.into(), name: m["name"].as_str().unwrap_or("").into(), kind, path: PathBuf::from(path), duration: num(m, "duration", 0.0),
            width: num(m, "width", 0.0).clamp(0.0, 32768.0) as u32, height: num(m, "height", 0.0).clamp(0.0, 32768.0) as u32, fps: 0.0,
            // Older files did not say whether a video has sound: assume it may.
            has_audio: kind == MediaKind::Audio || (kind == MediaKind::Video && m["hasAudio"].as_bool().unwrap_or(true)),
        }));
    }
    for f in list(v, "fonts").take(MAX_FONTS) {
        if let (Some(id), Some(n), Some(path)) = (f["id"].as_str(), f["name"].as_str(), f["path"].as_str()) { p.fonts.push(Font { id: id.into(), name: n.into(), path: PathBuf::from(path) }); }
    }
    for t in list(v, "tracks").take(64) {
        let kind = match t["type"].as_str() { Some("video") => TrackKind::Video, Some("audio") => TrackKind::Audio, _ => continue };
        let Some(id) = t["id"].as_str() else { continue };
        let mut n = Track::new(kind, t["name"].as_str().unwrap_or(if kind == TrackKind::Video { "Video" } else { "Audio" }));
        n.id = id.into(); n.muted = flag(t, "muted");
        p.tracks.push(n);
    }
    for c in list(v, "clips").take(MAX_CLIPS * 2) { if let Some(c) = clip_v4(c) { p.clips.push(Arc::new(c)); } }
    recrop(&mut p);
    // The old bottom video track ignored blend modes; keep it looking the same.
    if let Some(base) = p.tracks.iter().rev().find(|t| t.kind == TrackKind::Video).map(|t| t.id.clone()) {
        for c in &mut p.clips { if c.track == base && c.blend != Blend::Normal { Arc::make_mut(c).blend = Blend::Normal; } }
    }
    finish(v, &mut p, true)
}

/// The old app fitted what a crop left over into the frame and turned it about
/// its own middle. Here a crop only hides edges. Same picture, other numbers.
fn recrop(p: &mut Project) {
    let a = aspect_by_key(&p.aspect); let (fw, fh) = (a.w as f64, a.h as f64);
    let size: std::collections::HashMap<String, (f64, f64)> = p.media.iter().map(|m| (m.id.clone(), if m.width > 0 && m.height > 0 { (m.width as f64, m.height as f64) } else { (fw, fh) })).collect();
    for c in &mut p.clips {
        let g = |q: Param| c.values.get(q);
        let e = [Param::CropLeft, Param::CropTop, Param::CropRight, Param::CropBottom].map(|q| g(q).clamp(0.0, 95.0) / 100.0);
        let Some((mw, mh)) = c.media_id().and_then(|m| size.get(m)).copied().filter(|_| e.iter().any(|v| *v > 0.0)) else { continue };
        let (cw, ch) = ((mw * (1.0 - e[0] - e[2])).max(1.0), (mh * (1.0 - e[1] - e[3])).max(1.0));
        let scale = g(Param::Scale) * (fw / cw).min(fh / ch) / (fw / mw).min(fh / mh);
        let k = (fw / mw).min(fh / mh) * scale / 100.0;
        // From the middle of the whole picture to the middle of what is left.
        let (ox, oy) = ((e[0] - e[2]) / 2.0 * mw * k, (e[1] - e[3]) / 2.0 * mh * k);
        let (sn, cs) = g(Param::Rotation).to_radians().sin_cos();
        let (x, y) = (g(Param::X) - (ox * cs - oy * sn) / fw * 100.0, g(Param::Y) - (ox * sn + oy * cs) / fh * 100.0);
        let v = &mut Arc::make_mut(c).values;
        v.set(Param::Scale, scale); v.set(Param::X, x); v.set(Param::Y, y);
    }
}
fn clip_v4(c: &Value) -> Option<Clip> {
    let id = c["id"].as_str()?;
    let kind = if c["type"] == "text" {
        let t = &c["text"]; let d = TextProps::default();
        ClipKind::Text { text: TextProps {
            content: t["content"].as_str().unwrap_or("Text").into(), font: t["fontId"].as_str().unwrap_or("figtree").into(),
            bold: flag(t, "bold"), italic: flag(t, "italic"), color: hex(t["color"].as_str(), d.color),
            align: match t["align"].as_str() { Some("left") => Align::Left, Some("right") => Align::Right, _ => Align::Center },
            anchor: match t["anchor"].as_str() { Some("top") => Anchor::Top, Some("middle") => Anchor::Middle, _ => Anchor::Bottom },
            bg: flag(t, "bg"), bg_color: hex(t["bgColor"].as_str(), d.bg_color), bg_opacity: num(t, "bgOpacity", 55.0), ..d
        } }
    } else { ClipKind::Media { media: c["mediaId"].as_str()?.into() } };
    let mut n = Clip::new(c["track"].as_str().or(c["trackId"].as_str())?, kind, c["start"].as_f64()?, c["duration"].as_f64()?);
    n.id = id.into();
    n.in_point = num(c, "inPoint", 0.0);
    n.speed = num(c, "speed", 1.0);
    n.muted = flag(c, "muted");
    n.fade_in = num(c, "fadeIn", 0.0);
    n.fade_out = num(c, "fadeOut", 0.0);
    n.values.set(Param::Volume, num(c, "volume", 1.0) * 100.0);
    let f = &c["filters"];
    for (p, k) in [(Param::Brightness, "brightness"), (Param::Contrast, "contrast"), (Param::Saturation, "saturation"), (Param::Blur, "blur"), (Param::Grayscale, "grayscale"), (Param::Sepia, "sepia"), (Param::Vignette, "vignette")] {
        n.values.set(p, num(f, k, p.spec().default));
    }
    if n.is_text() {
        let t = &c["text"];
        for (p, k) in [(Param::X, "offsetX"), (Param::Y, "offsetY"), (Param::FontSize, "fontSize"), (Param::Opacity, "opacity")] {
            n.values.set(p, num(t, k, p.spec().default));
            let keys: Vec<Key> = list(&t["keyframes"], k).filter_map(|x| Some(Key { t: x["t"].as_f64()?, v: x["v"].as_f64()?, ease: Ease::Linear })).take(MAX_KEYS).collect();
            if !keys.is_empty() { n.anim.0.insert(p, keys); }
        }
    } else {
        for (p, k) in [(Param::CropLeft, "left"), (Param::CropTop, "top"), (Param::CropRight, "right"), (Param::CropBottom, "bottom")] { n.values.set(p, num(&c["crop"], k, 0.0)); }
        for (p, k) in [(Param::Scale, "scale"), (Param::X, "x"), (Param::Y, "y")] { n.values.set(p, num(&c["layout"], k, p.spec().default)); }
        n.values.set(Param::Opacity, num(c, "opacity", 100.0));
        n.values.set(Param::Rotation, num(c, "rotation", 0.0));
        n.blend = match c["blendMode"].as_str() { Some("multiply") => Blend::Multiply, Some("screen") => Blend::Screen, Some("overlay") => Blend::Overlay, Some("add") => Blend::Add, _ => Blend::Normal };
        n.audio.denoise = flag(&c["denoise"], "enabled");
        n.audio.denoise_strength = num(&c["denoise"], "strength", 40.0);
        let t = &c["transitionIn"];
        if let (Some(from), Some(k)) = (t["fromClipId"].as_str(), t["type"].as_str()) {
            let kind = match k {
                "fade" | "dissolve" => Some(TransitionKind::Crossfade), "wipeleft" => Some(TransitionKind::WipeLeft), "wiperight" => Some(TransitionKind::WipeRight),
                "slideleft" => Some(TransitionKind::SlideLeft), "slideright" => Some(TransitionKind::SlideRight), "circleopen" => Some(TransitionKind::Circle), _ => None,
            };
            if let Some(kind) = kind { n.transition = Some(Transition { kind, duration: num(t, "duration", 0.0), from: from.into() }); }
        }
    }
    Some(n)
}
