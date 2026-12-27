//! The Neon icon in the colours of Kutforge 4's picker.
use eframe::egui::{Color32, IconData};
use kf_core::settings::IconTint;

const THEMES: [(&str, &str, Option<[f64; 3]>); 10] = [
    ("original", "Original", None), ("blue", "Blue", Some([218.0, 192.0, 1.0])), ("teal", "Teal", Some([188.0, 158.0, 1.0])), ("green", "Green", Some([145.0, 92.0, 1.0])), ("gold", "Gold", Some([40.0, 56.0, 1.0])),
    ("orange", "Orange", Some([10.0, 42.0, 1.0])), ("red", "Red", Some([352.0, 16.0, 1.0])), ("pink", "Pink", Some([322.0, 346.0, 1.0])), ("purple", "Purple", Some([262.0, 305.0, 1.0])), ("silver", "Silver", Some([220.0, 220.0, 0.0])),
];
pub fn choices() -> impl Iterator<Item = (&'static str, &'static str, Color32)> { THEMES.iter().map(|(id, l, t)| (*id, *l, match t { None => Color32::from_rgb(0x7a, 0x4c, 0xff), Some([_, _, 0.0]) => Color32::from_gray(170), Some([a, _, _]) => crate::theme::hsl(*a, 85.0, 58.0) })) }

fn wrap(d: f64) -> f64 { (d + 540.0).rem_euclid(360.0) - 180.0 }
fn map(px: &mut [u8], th: Option<[f64; 3]>, hue: f64, sat: f64) {
    let (r, g, b) = (px[0] as f64 / 255.0, px[1] as f64 / 255.0, px[2] as f64 / 255.0);
    let (mx, mn) = (r.max(g).max(b), r.min(g).min(b));
    let (l, d) = ((mx + mn) / 2.0, mx - mn);
    let (mut h, mut s) = (0.0, 0.0);
    if d > 0.0 { s = if l > 0.5 { d / (2.0 - mx - mn) } else { d / (mx + mn) }; h = 60.0 * if mx == r { (g - b) / d + if g < b { 6.0 } else { 0.0 } } else if mx == g { (b - r) / d + 2.0 } else { (r - g) / d + 4.0 }; }
    if let Some([a, z, mult]) = th {
        // The artwork's hues lie around 228; its cooler edge light becomes the second colour.
        let mut nh = a + (wrap(h - 228.0) / 64.0).clamp(-1.2, 1.2) * wrap(z - a);
        if s > 0.3 && (170.0..236.0).contains(&h) { let x = ((236.0 - h) / 36.0).clamp(0.0, 1.0); nh += wrap(z - nh) * x * x * (3.0 - 2.0 * x); }
        h = nh; s *= mult;
    }
    let (h, s) = ((h + hue).rem_euclid(360.0), (s * sat).clamp(0.0, 1.0));
    let a = s * l.min(1.0 - l);
    let f = |n: f64| { let k = (n + h / 30.0) % 12.0; ((l - a * (k - 3.0).min(9.0 - k).clamp(-1.0, 1.0)) * 255.0).round() as u8 };
    px[0] = f(0.0); px[1] = f(8.0); px[2] = f(4.0);
}
/// 256 x 256 RGBA.
pub fn picture(t: &IconTint) -> Vec<u8> {
    // Asked for several times at the start alone.
    static LAST: std::sync::Mutex<Option<(IconTint, Vec<u8>)>> = std::sync::Mutex::new(None);
    if let Some((_, v)) = LAST.lock().unwrap().as_ref().filter(|x| x.0 == *t) { return v.clone(); }
    let v = paint(t); *LAST.lock().unwrap() = Some((t.clone(), v.clone())); v
}
fn paint(t: &IconTint) -> Vec<u8> {
    let mut v = image::load_from_memory(include_bytes!("../assets/neon256.png")).map(|i| i.into_rgba8().into_raw()).unwrap_or_else(|_| vec![0; 256 * 256 * 4]);
    let th = THEMES.iter().find(|x| x.0 == t.theme).and_then(|x| x.2);
    if th.is_none() && t.hue == 0 && t.sat == 100 { return v; }
    let mut seen = std::collections::HashMap::new();
    for p in v.chunks_exact_mut(4) { if p[3] == 0 { continue; } let k = [p[0], p[1], p[2]]; let q = *seen.entry(k).or_insert_with(|| { let mut c = k; map(&mut c, th, t.hue as f64, t.sat as f64 / 100.0); c }); p[..3].copy_from_slice(&q); }
    v
}
pub fn window(t: &IconTint) -> IconData { IconData { rgba: picture(t), width: 256, height: 256 } }

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn colours_change_and_shape_stays() {
        let t = |s: &str| picture(&IconTint { theme: s.into(), hue: 0, sat: 100 });
        let (o, r, b) = (t("original"), t("red"), t("blue"));
        assert!(o.chunks(4).zip(r.chunks(4)).all(|(a, b)| a[3] == b[3]));
        let sum = |v: &[u8], c: usize| v.chunks(4).map(|p| p[c] as u64).sum::<u64>();
        assert!(sum(&r, 0) > sum(&r, 2) * 2 && sum(&b, 2) > sum(&b, 0) * 2);
        assert_eq!(t("silver").chunks(4).filter(|p| p[0].abs_diff(p[2]) > 2).count(), 0);
    }
}
