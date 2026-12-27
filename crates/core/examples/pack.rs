//! Packs and unpacks a project around one file: `pack file folder`.
use kf_core::*; use std::{sync::Arc, time::*, path::*};
fn main() {
    let a: Vec<String> = std::env::args().collect(); let d = PathBuf::from(&a[2]); std::fs::create_dir_all(&d).unwrap(); let mut p = Project::default();
    p.media.push(Arc::new(Media { id: "m".into(), name: "m".into(), kind: MediaKind::Video, path: PathBuf::from(&a[1]), duration: 9.0, width: 64, height: 64, fps: 30.0, has_audio: true }));
    let mb = std::fs::metadata(&a[1]).unwrap().len() as f64 / 1e6; let o = d.join("p.kutforge"); let t = Instant::now();
    package::write(&p, &o, &mut |_, _| true).unwrap(); let w = t.elapsed().as_secs_f64(); let t = Instant::now(); package::read(&o, &d, &mut |_, _| true).unwrap(); let r = t.elapsed().as_secs_f64();
    println!("packed {:.0} MB/s, unpacked {:.0} MB/s", mb / w, mb / r); let _ = std::fs::remove_dir_all(d);
}
