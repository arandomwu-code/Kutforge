//! Makes every preview copy of a video, nothing else running: `copies file`.
use kf_core::*; use kf_engine::{ff::probe, jobs::*}; use std::time::*;
fn main() {
    let f = std::path::PathBuf::from(std::env::args().nth(1).unwrap()); let i = probe(&f).unwrap();
    let m = Media { id: "m".into(), name: "m".into(), kind: MediaKind::Video, path: f, duration: i.duration, width: i.width, height: i.height, fps: i.fps, has_audio: i.has_audio };
    let dir = std::env::temp_dir().join(format!("kf-copies-{}", std::process::id())); let _ = std::fs::remove_dir_all(&dir);
    let j = Jobs::new(dir.clone(), std::env::var_os("KUTFORGE_FFMPEG").map(Into::into), || {}); let t = Instant::now(); let mut first = None;
    loop { let s = j.copy(&m, true); match s { Copy::Building(p) if p > 0.0 && first.is_none() => first = Some(t.elapsed()), Copy::Ready => break, Copy::No => { println!("needs none"); break } _ => {} } if t.elapsed().as_secs() > 300 { break; } std::thread::sleep(Duration::from_millis(10)); }
    let mut u: libc::rusage = unsafe { std::mem::zeroed() }; let mut sec = |w| unsafe { libc::getrusage(w, &mut u); u.ru_utime.tv_sec as f64 + u.ru_utime.tv_usec as f64 / 1e6 + u.ru_stime.tv_sec as f64 + u.ru_stime.tv_usec as f64 / 1e6 };
    println!("first {:.1} s, all {:.1} s; processor: ours {:.1} s, encoder {:.1} s; {} MB", first.unwrap_or_default().as_secs_f64(), t.elapsed().as_secs_f64(), sec(libc::RUSAGE_SELF), sec(libc::RUSAGE_CHILDREN), j.cache_size().0 >> 20);
    if std::env::args().nth(2).is_some() { println!("{}", dir.display()); } else { let _ = std::fs::remove_dir_all(dir); }
}
