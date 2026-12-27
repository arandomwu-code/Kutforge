//! Plays a video the way the window does and counts what a viewer would mind:
//! `play file seconds [copies] [cut]`. Needs KUTFORGE_FFMPEG for copies.
use kf_core::*; use kf_engine::{ff::probe, gpu::Compositor, jobs::Jobs, player::Player, preview::*};
use std::{collections::HashSet, sync::Arc, time::*};
fn main() {
    let a: Vec<String> = std::env::args().collect(); let f = std::path::PathBuf::from(&a[1]); let secs: f64 = a[2].parse().unwrap();
    let on = |s: &str| a[3..].iter().any(|x| x == s);
    let i = probe(&f).unwrap(); let mut p = Project::default();
    p.media.push(Arc::new(Media { id: "m".into(), name: "m".into(), kind: MediaKind::Video, path: f, duration: i.duration, width: i.width, height: i.height, fps: i.fps, has_audio: i.has_audio }));
    if on("cut") { let n = 8; for k in 0..n { let id = p.add_media("m", None, None).unwrap(); let c = p.clip_mut(&id).unwrap(); c.in_point = (k as f64 * 7.3) % (i.duration - 3.0); c.duration = 2.0; c.start = k as f64 * 2.0; } } else { p.add_media("m", None, None).unwrap(); }
    p.check().unwrap(); let p = Arc::new(p);
    let dir = std::env::temp_dir().join("kf-play-cache"); if !on("keep") { let _ = std::fs::remove_dir_all(&dir); }
    let jobs = Jobs::new(dir, std::env::var_os("KUTFORGE_FFMPEG").map(Into::into), || {});
    let mut pv = Preview::new(Compositor::headless().unwrap(), false, || {}); pv.warm();
    let copies = on("copies"); let m = p.media[0].clone(); jobs.strip(&m); jobs.wave(&m);
    let mut pl = Player::new(false); let none = HashSet::new();
    // Import, half a second of looking, then play.
    let t0 = Instant::now(); let mut first = None; while t0.elapsed() < Duration::from_millis(500) { let s = pv.update(&p, 0.0, Motion::Still, 960, 540, copies.then_some(&jobs), &none); if s.exact && first.is_none() { first = Some(t0.elapsed()); } std::thread::sleep(Duration::from_millis(8)); }
    if let Some(x) = a[3..].iter().find_map(|x| x.strip_prefix("from=")) { let t: f64 = x.parse().unwrap(); pl.cue(p.clone(), t); } else { pl.cue(p.clone(), 0.0); } let mut sy = kf_engine::sync::Sync::default(); sy.cue();
    let t0 = Instant::now(); let (mut drawn, mut ticks, mut holds, mut held, mut late) = (0, 0, 0, Duration::ZERO, 0); let mut last = Instant::now(); let mut gaps = vec![]; let begin = pl.time(); let mut tick = Instant::now(); let mut start = None;
    while t0.elapsed().as_secs_f64() < secs {
        jobs.watching(900); let t = pl.time(); let s = pv.update(&p, t, Motion::Play, 960, 540, copies.then_some(&jobs), &none); ticks += 1;
        if s.redrawn { drawn += 1; gaps.push(last.elapsed().as_secs_f64()); last = Instant::now(); if start.is_none() { start = Some(t0.elapsed()); } } if !s.exact { late += 1; }
if sy.step(&s, &pl) == kf_engine::sync::Did::Stopped { holds += 1; } pv.cushion = sy.cushion;
        if pl.held() { held += tick.elapsed(); } tick = Instant::now();
        let left = Duration::from_millis(16).saturating_sub(last.elapsed().min(Duration::from_millis(16))).max(Duration::from_millis(3)); std::thread::sleep(left);
    }
    gaps.sort_by(f64::total_cmp); let played = pl.time() - begin; let big = gaps.iter().filter(|g| **g > 0.1).count();
    println!("first picture {:?}, first moving {:?}; in {secs} s the video advanced {played:.1} s; {drawn} pictures ({:.0} per second of {:.0}); {holds} stops, {:.1} s stopped; {big} freezes over 0.1 s, longest {:.2} s; {late} of {ticks} not exact; copy {:?}", first, start, drawn as f64 / secs, i.fps, held.as_secs_f64(), gaps.last().unwrap_or(&0.0).max(last.elapsed().as_secs_f64()), jobs.copy(&m, false));
}
