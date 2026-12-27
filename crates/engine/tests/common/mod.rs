#![allow(dead_code)]
use kf_engine::ff::{Frame, Layout};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;

pub fn ffmpeg() -> String { ["KUTFORGE_FFMPEG", "KF_FFMPEG"].iter().find_map(|k| std::env::var(k).ok()).unwrap_or_else(|| "ffmpeg".into()) }
static MAKING: Mutex<()> = Mutex::new(());
pub fn dir() -> PathBuf { let d = std::env::temp_dir().join("kf5-media"); std::fs::create_dir_all(&d).unwrap(); d }
/// Makes a media file once and reuses it in later runs.
pub fn make(name: &str, args: &[&str]) -> PathBuf {
    let _g = MAKING.lock().unwrap_or_else(|e| e.into_inner());
    let out = dir().join(name);
    if out.exists() { return out; }
    let tmp = dir().join(format!("tmp-{name}"));
    let o = Command::new(ffmpeg()).args(["-v", "error", "-y"]).args(args).arg(&tmp).output().unwrap();
    assert!(o.status.success(), "{name}: {}", String::from_utf8_lossy(&o.stderr));
    std::fs::rename(&tmp, &out).unwrap();
    out
}
/// A picture whose frame number is written in 12 light and dark bars.
pub fn bars(size: &str, fps: u32, secs: u32) -> String {
    format!("color=c=black:s={size}:r={fps}:d={secs},format=yuv420p,geq=lum='if(mod(floor(N/pow(2,floor(X/W*12))),2),200,50)':cb=128:cr=128")
}
pub fn number(f: &Frame) -> u32 {
    let (d, st) = f.plane(0);
    let (w, h) = (f.w as usize, f.h as usize);
    let wide = matches!(f.layout, Some(Layout::I420p10 | Layout::P010));
    (0..12).map(|b| {
        let x = (w * (2 * b + 1)) / 24; let y = h / 2;
        let v = match f.layout { None => d[y * st + x * 4] as u32, _ if wide => { let i = y * st + x * 2; let v = u16::from_le_bytes([d[i], d[i + 1]]) as u32; if f.layout == Some(Layout::P010) { v >> 8 } else { v >> 2 } } _ => d[y * st + x] as u32 };
        u32::from(v > 125) << b
    }).sum()
}
pub struct Rng(pub u64);
impl Rng {
    pub fn n(&mut self) -> u64 { self.0 ^= self.0 << 13; self.0 ^= self.0 >> 7; self.0 ^= self.0 << 17; self.0 }
    pub fn below(&mut self, n: usize) -> usize { (self.n() % n.max(1) as u64) as usize }
    pub fn f(&mut self, a: f64, b: f64) -> f64 { a + (b - a) * (self.n() % 1_000_000) as f64 / 1e6 }
}
pub fn exists(p: &Path) -> bool { p.exists() }
