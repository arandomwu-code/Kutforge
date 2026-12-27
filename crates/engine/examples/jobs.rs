//! Background work on one file: `jobs file` prints how long the waveform and filmstrip take.
use kf_core::*; use kf_engine::jobs::Jobs; use std::time::*;
fn main() {
    let f = std::path::PathBuf::from(std::env::args().nth(1).unwrap());
    let t = Instant::now(); let i = kf_engine::ff::probe(&f).unwrap(); println!("probe {:?}", t.elapsed());
    let m = Media { id: "m".into(), name: "x".into(), kind: if i.has_video { MediaKind::Video } else { MediaKind::Audio }, path: f, duration: i.duration, width: i.width, height: i.height, fps: i.fps, has_audio: i.has_audio };
    let j = Jobs::new("/tmp/jobs".into(), None, || {}); let t = Instant::now(); let (mut w, mut s, mut n) = (!i.has_audio, !i.has_video, 0);
    while !w || !s { if !w && j.wave(&m).is_some() { w = true; println!("wave {:?}", t.elapsed()); } if !s { if let Some(x) = j.strip(&m) { if x.frames.len() != n { n = x.frames.len(); println!("strip {n} pictures {:?}", t.elapsed()); s = n as f64 >= (i.duration / 2.0).ceil().min(160.0) - 1.0; } } } std::thread::sleep(Duration::from_millis(5)); }
}
