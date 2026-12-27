//! Opens files in every way the program does: `peek file…` (run it under strace).
use kf_core::*; use kf_engine::lanes::*; use std::time::Duration;
fn main() {
    let dir = std::env::temp_dir().join(format!("kfpeek-{}", std::process::id())); std::fs::create_dir_all(&dir).unwrap();
    for f in std::env::args().skip(1) {
        let p = std::path::PathBuf::from(&f); let mut said = vec![];
        if !safety::is_safe_path(&p) { println!("{f}: refused path"); continue; }
        let i = kf_engine::ff::probe(&p); said.push(match &i { Ok(i) => format!("probe {}x{} {:.1}s sound {}", i.width, i.height, i.duration, i.has_audio), Err(e) => format!("no: {e}") });
        let mut l = Lanes::new(false, 32 << 20); l.ask(&[Want { clip: "c".into(), path: p.clone(), t: 0.1, mode: Mode::Still, off: 0.0, only: None }]); said.push(l.wait("c", Duration::from_secs(8)).map_or("no picture".into(), |x| format!("picture {}x{}", x.w, x.h)));
        said.push(kf_engine::stills::load(&p, 500).map_or("no still".into(), |_| "still".into()));
        let j = kf_engine::jobs::Jobs::new(dir.clone(), None, || {}); let m = Media { id: "m".into(), name: "x".into(), kind: MediaKind::Video, path: p.clone(), duration: 3.0, width: 64, height: 64, fps: 25.0, has_audio: true };
        for _ in 0..12 { let _ = j.strip(&m); let _ = j.wave(&m); std::thread::sleep(Duration::from_millis(25)); }
        let mut te = kf_engine::text::TextEngine::new(); let bad = te.sync_fonts(&[Font { id: "f".into(), name: "f".into(), path: p.clone() }]); said.push(if bad.is_empty() { "font".into() } else { "no font".into() });
        println!("{f}: {}", said.join(", "));
    }
    let _ = std::fs::remove_dir_all(&dir);
}
