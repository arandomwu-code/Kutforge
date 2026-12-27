//! `render project out.mp4 [short edge] [fps] [quality] [format]`: exports without the window (tests, timing).
use kf_core::export::*;
use std::path::Path;
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let l = kf_core::legacy::parse_bytes(&std::fs::read(&a[1]).unwrap()).unwrap();
    let n = |i: usize, d: u32| a.get(i).and_then(|x| x.parse().ok()).unwrap_or(d);
    let set = ExportSettings { short_edge: n(3, 1080), fps: n(4, 30), quality: match a.get(5).map(|s| s.as_str()) { Some("fast") => Quality::Fast, Some("best") => Quality::Best, _ => Quality::Balanced },
        format: match a.get(6).map(|s| s.as_str()) { Some("hevc") => Format::Mp4Hevc, Some("mov") => Format::MovProRes, Some("webm") => Format::Webm, Some("gif") => Format::Gif, Some("mp3") => Format::Mp3, Some("wav") => Format::Wav, _ => Format::Mp4H264 }, ..Default::default() };
    let job = kf_engine::export::Job { project: l.project.into(), settings: set, out: std::path::absolute(Path::new(&a[2])).unwrap(), ffmpeg: kf_engine::export::find_ffmpeg().expect("KUTFORGE_FFMPEG"), hw_decode: false };
    let mut job = job; job.settings.normalize = a.iter().any(|x| x == "loud");
    let mut last = None;
    let r = kf_engine::export::run(&job, &mut |p| if last != Some(p.phase) { last = Some(p.phase); eprintln!("{p:?}"); }, &Default::default());
    println!("{r:?}");
    if r.is_err() { std::process::exit(1); }
}
