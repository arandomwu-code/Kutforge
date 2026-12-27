//! Clicks around in a long video and presses play at once, the way people do:
//! `click file clicks [copies=seconds of rest first] [while]`. `while`: clicks during playing.
use kf_core::*; use kf_engine::{ff::probe, gpu::Compositor, jobs::Jobs, player::Player, preview::*};
use std::{collections::HashSet, sync::Arc, time::*};
fn main() {
    let a: Vec<String> = std::env::args().collect(); let f = std::path::PathBuf::from(&a[1]); let n: usize = a[2].parse().unwrap();
    let rest: Option<f64> = a.iter().find_map(|x| x.strip_prefix("copies=")).and_then(|x| x.parse().ok()); let during = a.iter().any(|x| x == "while");
    let i = probe(&f).unwrap(); let mut p = Project::default();
    p.media.push(Arc::new(Media { id: "m".into(), name: "m".into(), kind: MediaKind::Video, path: f, duration: i.duration, width: i.width, height: i.height, fps: i.fps, has_audio: i.has_audio }));
    p.add_media("m", None, None).unwrap(); let p = Arc::new(p);
    let dir = std::env::temp_dir().join("kf-click-cache"); let _ = std::fs::remove_dir_all(&dir);
    let jobs = Jobs::new(dir, std::env::var_os("KUTFORGE_FFMPEG").map(Into::into), || {}); let j = rest.map(|_| &jobs);
    let mut pv = Preview::new(Compositor::headless().unwrap(), false, || {}); pv.warm(); let none = HashSet::new(); let mut pl = Player::new(false);
    let up = |pv: &mut Preview, t: f64, m: Motion| { let s = pv.update(&p, t, m, 960, 540, j, &none); std::thread::sleep(Duration::from_millis(5)); s };
    let t0 = Instant::now(); while t0.elapsed().as_secs_f64() < rest.unwrap_or(1.0) { up(&mut pv, 0.0, Motion::Still); }
    let (mut wait, mut worst, mut again, mut lost) = (vec![], vec![], 0, 0.0); let mut x = 12345u64; let mut frames = 0;
    let long: f64 = a.iter().find_map(|x| x.strip_prefix("play=")).and_then(|x| x.parse().ok()).unwrap_or(4.0);
    let mut sy = kf_engine::sync::Sync::default();
    for _ in 0..n {
        x ^= x << 13; x ^= x >> 7; x ^= x << 17; let t = (x % 10_000) as f64 / 10_000.0 * (i.duration - long - 1.0);
        if !during { let c = Instant::now(); while c.elapsed().as_millis() < 120 { jobs.watching(900); up(&mut pv, t, Motion::Still); } }
        let c = Instant::now(); pl.cue(p.clone(), t); sy.cue(); let (mut snd, mut off) = (None, 0f64); let mut last = t; let mut tick = Instant::now();
        while c.elapsed().as_secs_f64() < long {
            jobs.watching(900); let now = pl.time(); let was = pl.held(); let s = pv.update(&p, now, Motion::Play, 960, 540, j, &none); frames += s.redrawn as u32;
            // Sound is running: how far is the picture from it?
            if !was && now > last { off = off.max(pv.seen.iter().map(|s| (s.at - s.pts - s.dur).max(s.pts - s.at)).fold(0.0, f64::max)); }
            if sy.step(&s, &pl) == kf_engine::sync::Did::Stopped { again += 1; } pv.cushion = sy.cushion;
            if snd.is_some() && pl.held() { lost += tick.elapsed().as_secs_f64(); } if snd.is_none() && now > t { snd = Some(c.elapsed().as_secs_f64()); } tick = Instant::now(); last = now;
            std::thread::sleep(Duration::from_millis(5));
        }
        wait.push(snd.unwrap_or(9.9)); worst.push(off); if !during { pl.pause(); }
    }
    wait.sort_by(f64::total_cmp); worst.sort_by(f64::total_cmp); let ms = |v: f64| format!("{:.0} ms", v * 1e3);
    println!("  starts after {} (worst {}); picture off by {} (worst {}); {again} more waits, {:.1} s in all; {:.0} pictures/s", ms(wait[n / 2]), ms(wait[n - 1]), ms(worst[n / 2]), ms(worst[n - 1]), lost, frames as f64 / (n as f64 * long));
}
