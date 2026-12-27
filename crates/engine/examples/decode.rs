//! Pure reading speed: `decode file seconds [threads]`, then the same with each kind of conversion.
use kf_engine::ff::*; use std::time::*;
fn main() {
    let a: Vec<String> = std::env::args().collect(); let secs: f64 = a[2].parse().unwrap(); let th = a.get(3).and_then(|x| x.parse().ok()).unwrap_or(2);
    let cpu = || unsafe { let mut u: libc::rusage = std::mem::zeroed(); libc::getrusage(libc::RUSAGE_SELF, &mut u); u.ru_utime.tv_sec as f64 + u.ru_utime.tv_usec as f64 / 1e6 + u.ru_stime.tv_sec as f64 + u.ru_stime.tv_usec as f64 / 1e6 };
    for what in ["read", "rough", "to 720", "to full"] {
        let mut r = VideoReader::open(std::path::Path::new(&a[1]), false, th).unwrap(); match what { "rough" => r.rough(), _ => {} } let (mut s, mut b) = (Scaler::default(), vec![]);
        let (t, c, mut n) = (Instant::now(), cpu(), 0);
        while let Ok(Some(f)) = r.next() { if f.pts > secs { break; } n += 1; match what { "read" | "rough" => {} "to full" => f.to_i420(&mut s, f.w, f.h, &mut b).unwrap(), _ => { let k = (720.0 / f.w.min(f.h) as f64).min(1.0); f.to_i420(&mut s, (f.w as f64 * k) as u32 & !1, (f.h as f64 * k) as u32 & !1, &mut b).unwrap() } } }
        println!("{what}: {:.2} ms a picture, processor {:.2} ms", t.elapsed().as_secs_f64() * 1e3 / n as f64, (cpu() - c) * 1e3 / n as f64);
    }
}
