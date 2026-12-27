//! Every number of a clip that can be animated. One table drives the inspector
//! sliders, the keyframes, saving and the limits applied to a loaded file.
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::collections::BTreeMap;

macro_rules! params {
    ($( $id:ident = $key:literal, $label:literal, $min:literal, $max:literal, $def:literal, $step:literal, $unit:literal; )*) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
        #[repr(u8)]
        pub enum Param { $( $id ),* }
        impl Param {
            pub const ALL: &'static [Param] = &[ $( Param::$id ),* ];
            pub fn spec(self) -> ParamSpec {
                match self { $( Param::$id => ParamSpec { key: $key, label: $label, min: $min, max: $max, default: $def, step: $step, unit: $unit } ),* }
            }
        }
    };
}

#[derive(Clone, Copy, Debug)]
pub struct ParamSpec {
    pub key: &'static str,
    pub label: &'static str,
    pub min: f64,
    pub max: f64,
    pub default: f64,
    pub step: f64,
    pub unit: &'static str,
}

params! {
    // key, label, min, max, default, step, unit
    X = "x", "Position X", -200.0, 200.0, 0.0, 0.1, "%";
    Y = "y", "Position Y", -200.0, 200.0, 0.0, 0.1, "%";
    Scale = "scale", "Size", 1.0, 2000.0, 100.0, 0.5, "%";
    Rotation = "rotation", "Rotation", -3600.0, 3600.0, 0.0, 0.5, "°";
    Opacity = "opacity", "Opacity", 0.0, 100.0, 100.0, 1.0, "%";
    CropLeft = "cropLeft", "Left", 0.0, 90.0, 0.0, 0.5, "%";
    CropTop = "cropTop", "Top", 0.0, 90.0, 0.0, 0.5, "%";
    CropRight = "cropRight", "Right", 0.0, 90.0, 0.0, 0.5, "%";
    CropBottom = "cropBottom", "Bottom", 0.0, 90.0, 0.0, 0.5, "%";
    Radius = "radius", "Rounded corners", 0.0, 100.0, 0.0, 1.0, "%";
    Exposure = "exposure", "Exposure", -3.0, 3.0, 0.0, 0.05, " EV";
    Brightness = "brightness", "Brightness", 0.0, 200.0, 100.0, 1.0, "%";
    Contrast = "contrast", "Contrast", 0.0, 200.0, 100.0, 1.0, "%";
    Saturation = "saturation", "Saturation", 0.0, 200.0, 100.0, 1.0, "%";
    Temperature = "temperature", "Temperature", -100.0, 100.0, 0.0, 1.0, "";
    Tint = "tint", "Tint", -100.0, 100.0, 0.0, 1.0, "";
    Highlights = "highlights", "Highlights", -100.0, 100.0, 0.0, 1.0, "";
    Shadows = "shadows", "Shadows", -100.0, 100.0, 0.0, 1.0, "";
    Hue = "hue", "Hue", -180.0, 180.0, 0.0, 1.0, "°";
    Blur = "blur", "Blur", 0.0, 50.0, 0.0, 0.25, "";
    Sharpen = "sharpen", "Sharpen", 0.0, 100.0, 0.0, 1.0, "%";
    Vignette = "vignette", "Vignette", 0.0, 100.0, 0.0, 1.0, "%";
    Grayscale = "grayscale", "Black & white", 0.0, 100.0, 0.0, 1.0, "%";
    Sepia = "sepia", "Sepia", 0.0, 100.0, 0.0, 1.0, "%";
    Grain = "grain", "Film grain", 0.0, 100.0, 0.0, 1.0, "%";
    MaskX = "maskX", "Mask X", -100.0, 100.0, 0.0, 0.5, "%";
    MaskY = "maskY", "Mask Y", -100.0, 100.0, 0.0, 0.5, "%";
    MaskW = "maskW", "Mask width", 1.0, 300.0, 60.0, 0.5, "%";
    MaskH = "maskH", "Mask height", 1.0, 300.0, 60.0, 0.5, "%";
    MaskRotation = "maskRotation", "Mask rotation", -360.0, 360.0, 0.0, 0.5, "°";
    MaskFeather = "maskFeather", "Feather", 0.0, 100.0, 5.0, 0.5, "%";
    Volume = "volume", "Volume", 0.0, 200.0, 100.0, 1.0, "%";
    Pan = "pan", "Left / right", -100.0, 100.0, 0.0, 1.0, "";
    FontSize = "fontSize", "Text size", 1.0, 40.0, 7.0, 0.25, "%";
}

impl Param {
    pub const COUNT: usize = Param::ALL.len();
    pub fn from_key(k: &str) -> Option<Param> {
        Param::ALL.iter().copied().find(|p| p.spec().key == k)
    }
    pub fn clamp(self, v: f64) -> f64 {
        let s = self.spec();
        if v.is_finite() { v.clamp(s.min, s.max) } else { s.default }
    }
}

impl Serialize for Param {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> { s.serialize_str(self.spec().key) }
}

/// How a value travels from one keyframe to the next.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Ease {
    #[default]
    Linear,
    In,
    Out,
    InOut,
    Hold,
}

impl Ease {
    pub const ALL: [(Ease, &'static str); 5] = [
        (Ease::Linear, "Even"),
        (Ease::InOut, "Smooth"),
        (Ease::In, "Speed up"),
        (Ease::Out, "Slow down"),
        (Ease::Hold, "Jump"),
    ];
    pub fn apply(self, x: f64) -> f64 {
        let x = x.clamp(0.0, 1.0);
        match self {
            Ease::Linear => x,
            Ease::In => x * x * x,
            Ease::Out => 1.0 - (1.0 - x).powi(3),
            Ease::InOut => {
                if x < 0.5 { 4.0 * x * x * x } else { 1.0 - (-2.0 * x + 2.0).powi(3) / 2.0 }
            }
            Ease::Hold => 0.0,
        }
    }
}

/// A keyframe. `t` is seconds from the clip's own start. Keys may lie outside
/// the clip: trimming or cutting never destroys an animation, so dragging the
/// edge back out brings it back exactly.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Key {
    pub t: f64,
    pub v: f64,
    #[serde(default)]
    pub ease: Ease,
}

pub const MAX_KEYS: usize = 500;
pub const KEY_EPS: f64 = 1e-4;

/// Value of a sorted key list at `t`. None when there are no keys.
pub fn eval_keys(keys: &[Key], t: f64) -> Option<f64> {
    let first = keys.first()?;
    if t <= first.t { return Some(first.v); }
    let i = keys.partition_point(|k| k.t <= t);
    if i >= keys.len() { return Some(keys[keys.len() - 1].v); }
    let (a, b) = (keys[i - 1], keys[i]);
    let span = b.t - a.t;
    if span <= 1e-9 { return Some(b.v); }
    Some(a.v + (b.v - a.v) * a.ease.apply((t - a.t) / span))
}

/// Adds a key at `t` or replaces the value of the one already there.
pub fn put_key(keys: &mut Vec<Key>, t: f64, v: f64, tolerance: f64) {
    if let Some(k) = keys.iter_mut().find(|k| (k.t - t).abs() <= tolerance) { k.v = v; return; }
    if keys.len() >= MAX_KEYS { return; }
    let i = keys.partition_point(|k| k.t < t);
    let ease = if i > 0 { keys[i - 1].ease } else { Ease::Linear };
    keys.insert(i, Key { t, v, ease });
}

pub fn shift_keys(keys: &mut [Key], dt: f64) { for k in keys { k.t += dt; } }

pub fn sanitize_keys(keys: &mut Vec<Key>, lo: f64, hi: f64) {
    keys.retain(|k| k.t.is_finite() && k.v.is_finite() && k.t.abs() < 1e6);
    for k in keys.iter_mut() { k.v = k.v.clamp(lo, hi); }
    keys.sort_by(|a, b| a.t.total_cmp(&b.t));
    keys.dedup_by(|b, a| (b.t - a.t).abs() < KEY_EPS);
    keys.truncate(MAX_KEYS);
}

/// The base value of every parameter. Saved as `{ "key": value }` holding only
/// what differs from the default.
#[derive(Clone, Debug, PartialEq)]
pub struct Values([f64; Param::COUNT]);

impl Default for Values {
    fn default() -> Self {
        let mut v = [0.0; Param::COUNT];
        for p in Param::ALL { v[*p as usize] = p.spec().default; }
        Values(v)
    }
}
impl Values {
    pub fn get(&self, p: Param) -> f64 { self.0[p as usize] }
    pub fn set(&mut self, p: Param, v: f64) { self.0[p as usize] = p.clamp(v); }
}
impl Serialize for Values {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let m: BTreeMap<&str, f64> = Param::ALL.iter().filter(|p| self.get(**p) != p.spec().default).map(|p| (p.spec().key, self.get(*p))).collect();
        m.serialize(s)
    }
}
impl<'de> Deserialize<'de> for Values {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let m = BTreeMap::<String, serde_json::Value>::deserialize(d)?;
        let mut out = Values::default();
        for (k, v) in m {
            if let (Some(p), Some(v)) = (Param::from_key(&k), v.as_f64()) { out.set(p, v); }
        }
        Ok(out)
    }
}

/// Keyframes per parameter. Unknown names in a file are ignored.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Anim(pub BTreeMap<Param, Vec<Key>>);

impl Anim {
    pub fn keys(&self, p: Param) -> &[Key] { self.0.get(&p).map(|v| v.as_slice()).unwrap_or(&[]) }
    pub fn is_animated(&self, p: Param) -> bool { !self.keys(p).is_empty() }
    pub fn is_empty(&self) -> bool { self.0.values().all(|k| k.is_empty()) }
    pub fn shift(&mut self, dt: f64) { for k in self.0.values_mut() { shift_keys(k, dt); } }
    pub fn sanitize(&mut self) {
        for (p, k) in self.0.iter_mut() { let s = p.spec(); sanitize_keys(k, s.min, s.max); }
        self.0.retain(|_, k| !k.is_empty());
    }
}
impl Serialize for Anim {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> { self.0.serialize(s) }
}
impl<'de> Deserialize<'de> for Anim {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let m = BTreeMap::<String, serde_json::Value>::deserialize(d)?;
        let mut out = Anim::default();
        for (k, v) in m {
            if let (Some(p), Ok(keys)) = (Param::from_key(&k), serde_json::from_value::<Vec<Key>>(v)) { out.0.insert(p, keys); }
        }
        out.sanitize();
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn k(t: f64, v: f64, ease: Ease) -> Key { Key { t, v, ease } }

    #[test]
    fn keys_interpolate_clamp_and_hold() {
        let ks = [k(1.0, 10.0, Ease::Linear), k(3.0, 30.0, Ease::Hold), k(5.0, 0.0, Ease::Linear)];
        assert_eq!(eval_keys(&ks, 0.0), Some(10.0));
        assert_eq!(eval_keys(&ks, 2.0), Some(20.0));
        assert_eq!(eval_keys(&ks, 4.99), Some(30.0));
        assert_eq!(eval_keys(&ks, 5.0), Some(0.0));
        assert_eq!(eval_keys(&ks, 99.0), Some(0.0));
        assert_eq!(eval_keys(&[], 1.0), None);
    }
    #[test]
    fn eases_start_at_0_end_at_1_and_never_go_back() {
        for (e, _) in Ease::ALL {
            if e == Ease::Hold { continue; }
            assert!(e.apply(0.0).abs() < 1e-12 && (e.apply(1.0) - 1.0).abs() < 1e-12);
            let mut last = 0.0;
            for i in 0..=100 { let v = e.apply(i as f64 / 100.0); assert!(v >= last - 1e-12); last = v; }
        }
    }
    #[test]
    fn hostile_values_are_clamped_or_dropped() {
        let v: Values = serde_json::from_str(r#"{"opacity":9e99,"scale":-5,"nope":1,"blur":"x"}"#).unwrap();
        assert_eq!(v.get(Param::Opacity), 100.0);
        assert_eq!(v.get(Param::Scale), 1.0);
        assert_eq!(v.get(Param::Blur), 0.0);
        let a: Anim = serde_json::from_str(r#"{"opacity":[{"t":2,"v":900},{"t":1,"v":-4},{"t":1,"v":5}],"zz":[{"t":0,"v":0}],"x":"bad"}"#).unwrap();
        assert_eq!(a.keys(Param::Opacity).len(), 2);
        assert_eq!(a.keys(Param::Opacity)[0].v, 0.0);
        assert_eq!(a.keys(Param::Opacity)[1].v, 100.0);
        assert!(!a.is_animated(Param::X));
    }
}
