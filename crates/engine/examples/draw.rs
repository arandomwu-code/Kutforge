//! Time to draw one preview picture: `draw project [w h]`
use kf_engine::{gpu::*, preview::*};
use std::time::*;
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let p = kf_core::legacy::parse_bytes(&std::fs::read(&a[1]).unwrap()).unwrap().project;
    for n in 1..=p.tracks.iter().filter(|t| t.kind == kf_core::TrackKind::Video).count() {
        let mut q = p.clone(); let keep: Vec<String> = q.tracks.iter().filter(|t| t.kind == kf_core::TrackKind::Video).rev().take(n).map(|t| t.id.clone()).collect(); q.clips.retain(|c| keep.contains(&c.track));
        let mut v = Preview::new(Compositor::headless().unwrap(), false, || {}); let no = Default::default();
        let mut t = 1.0; let mut spent = Duration::ZERO; let mut k = 0;
        while k < 60 { let s = Instant::now(); let r = v.update(&q, t, Motion::Play, 468, 264, None, &no); let _ = v.comp.device.poll(wgpu::PollType::wait_indefinitely()); if r.exact { if k > 9 { spent += s.elapsed(); } k += 1; t += 1.0 / 30.0; } else { std::thread::sleep(Duration::from_millis(5)); } }
        println!("{n} layers: {:.1} ms a picture (quick {})", spent.as_secs_f64() * 1e3 / 50.0, v.comp.quick);
    }
}
