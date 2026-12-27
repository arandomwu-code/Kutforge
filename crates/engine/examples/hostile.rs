//! Feeds damaged and invented files to everything that reads them:
//! `hostile media|swap|image|font dir seconds seed`. With libraries built with
//! AddressSanitizer any wrong memory access stops it.
use kf_core::*;
use std::{path::*, time::*};
struct Rng(u64);
impl Rng { fn next(&mut self) -> u64 { self.0 ^= self.0 << 13; self.0 ^= self.0 >> 7; self.0 ^= self.0 << 17; self.0 } fn below(&mut self, n: usize) -> usize { (self.next() % n.max(1) as u64) as usize } }
fn mutate(r: &mut Rng, src: &[u8]) -> Vec<u8> {
    let mut v = src.to_vec(); if v.is_empty() { return v; }
    let odd: [u32; 10] = [0, 1, 0xFFFF_FFFF, 0x7FFF_FFFF, 0x8000_0000, 0xFFFF, 0x10000, 0xFF, 2, 0x4000_0000];
    for _ in 0..1 + r.below(12) {
        // Most of a format's traps are in its first and last few kilobytes.
        let n = v.len(); let at = match r.below(4) { 0 => r.below(n), 1 => n - 1 - r.below(n.min(4096)), _ => r.below(n.min(2048)) };
        match r.below(8) {
            0..=2 => v[at] ^= 1 << r.below(8), 3 => v[at] = r.next() as u8,
            4 => { let x = odd[r.below(10)]; let b = if r.below(2) == 0 { x.to_be_bytes() } else { x.to_le_bytes() }; for (i, b) in b.iter().enumerate() { if at + i < n { v[at + i] = *b; } } }
            5 => { let l = 1 + r.below(64); let e = (at + l).min(n); v.drain(at..e); if v.is_empty() { return v; } }
            6 => { let l = (1 + r.below(200)).min(n - at); let c: Vec<u8> = v[at..at + l].to_vec(); let p = r.below(n); v.splice(p..p, c); }
            _ => { if r.below(6) == 0 { v.truncate(at.max(16).min(n)); } }
        }
    }
    v
}
fn media(p: &Path) -> u32 {
    let mut n = 0;
    let Ok(i) = kf_engine::ff::probe(p) else { return 0 };
    if i.has_video { if let Ok(mut v) = kf_engine::ff::VideoReader::open(p, false, 2) {
        for _ in 0..12 { match v.next() { Ok(Some(f)) => { n += 1; let mut o = vec![]; if f.layout.is_some() { let _ = f.to_nv12(&mut Default::default(), 160, 90, &mut o); let _ = f.to_i420(&mut Default::default(), f.w.min(4096) / 2 * 2, f.h.min(4096) / 2 * 2, &mut o); } let _ = f.thumbnail(96); } _ => break } }
        for t in [i.duration * 0.5, 0.0, i.duration * 2.0, 1e9] { if v.seek(t).is_ok() { v.hurry_to(t); let _ = v.next(); } let _ = v.key_before(t); }
        v.keys_only(); if v.seek(0.3).is_ok() { let _ = v.next(); }
    } }
    if i.has_audio { if let Ok(mut a) = kf_engine::ff::AudioReader::open(p) { let mut b = vec![[0f32; 2]; 4800]; for at in [0i64, 4800, 9600, 48_000, 0, i64::MAX / 4, -5000] { a.read(at, &mut b); n += 1; } } }
    n
}
fn twist(r: &mut Rng, v: &mut serde_json::Value, left: &mut u32) {
    use serde_json::*;
    if *left == 0 { return; }
    let odd = |r: &mut Rng| -> Value { match r.below(16) { 0 => json!(-1), 1 => json!(1e308), 2 => json!(-1e308), 3 => json!(1e-308), 4 => json!(0), 5 => Value::Null, 6 => json!("x".repeat(5000)), 7 => json!(18446744073709551615u64), 8 => json!(true), 9 => json!([]), 10 => json!({}), 11 => json!("../../../etc/passwd"), 12 => json!("\u{0}\u{202e}"), 13 => json!((r.next() % 100000) as f64 / 1000.0), 14 => json!(-((r.next() % 100000) as f64) / 100.0), _ => json!(9007199254740993i64) } };
    match v {
        Value::Object(o) => { let keys: Vec<String> = o.keys().cloned().collect(); if keys.is_empty() { return; } let k = keys[r.below(keys.len())].clone();
            match r.below(14) { 0 => { o.remove(&k); *left -= 1; } 1 => { o.insert(k, odd(r)); *left -= 1; } _ => twist(r, o.get_mut(&k).unwrap(), left) } }
        Value::Array(a) => { if a.is_empty() { return; } let i = r.below(a.len()); match r.below(12) { 0 => { let c = a[i].clone(); a.push(c); *left -= 1; } 1 => { a.remove(i); *left -= 1; } 2 => { let j = r.below(a.len()); a.swap(i, j); *left -= 1; } _ => twist(r, &mut a[i], left) } }
        _ => { *v = odd(r); *left -= 1; }
    }
}
/// Every kind of thing a project can hold, so that everything gets twisted.
fn rich(r: &mut Rng) -> Project {
    let mut p = Project::default(); let dir = Path::new("/tmp/seeds/media");
    for (i, (f, k, w, a)) in [("h264.mp4", MediaKind::Video, 128, true), ("p4444.mov", MediaKind::Video, 128, true), ("a.flac", MediaKind::Audio, 0, true)].into_iter().enumerate() { p.media.push(Media { id: format!("m{i}"), name: f.into(), kind: k, path: dir.join(f), duration: 0.5, width: w, height: w * 3 / 4, fps: 25.0, has_audio: a }.into()); }
    p.media.push(Media { id: "m3".into(), name: "i".into(), kind: MediaKind::Image, path: "/tmp/seeds/image/i.png".into(), duration: 5.0, width: 128, height: 96, fps: 0.0, has_audio: false }.into());
    for i in 0..10 { let id = format!("m{}", r.below(4)); let _ = p.add_media(&id, None, if r.below(3) == 0 { Some(r.below(3000) as f64 / 1000.0) } else { None }); if i % 4 == 3 { let k = ClipKind::Text { text: TextProps { outline: 20.0, shadow: 30.0, bg: true, ..Default::default() } }; let _ = p.add_graphic(k, r.below(2000) as f64 / 1000.0, 1.0); } }
    let _ = p.add_graphic(ClipKind::Shape { shape: ShapeProps::default() }, 0.2, 1.0);
    let ids: Vec<String> = p.clips.iter().map(|c| c.id.clone()).collect();
    for id in &ids {
        let _ = match r.below(6) { 0 => p.set_speed(id, 0.3 + r.below(30) as f64 / 10.0).is_ok(), 1 => p.set_ramp_shape(id, kf_core::ops::RAMPS[r.below(kf_core::ops::RAMPS.len())].1).is_ok(), 2 => p.toggle_reverse(id).is_ok(), 3 => p.freeze_frame(id, 0.2, 0.5).is_ok(), _ => false };
        let kinds = TransitionKind::ALL; let _ = p.set_transition(id, Some((kinds[r.below(kinds.len())].0, 0.1)));
        if let Some(c) = p.clip_mut(id) {
            for &q in Param::ALL { let s = q.spec(); if r.below(3) == 0 { c.values.set(q, s.min + (s.max - s.min) * r.below(100) as f64 / 100.0); } if r.below(8) == 0 { put_key(c.anim.0.entry(q).or_default(), 0.0, s.default, 0.01); put_key(c.anim.0.entry(q).or_default(), 0.2, s.max, 0.01); } }
            c.chroma.on = r.below(3) == 0; c.mask.shape = [MaskShape::None, MaskShape::Ellipse, MaskShape::Rectangle][r.below(3)]; c.blend = Blend::ALL[r.below(10)].0; c.audio.denoise = r.below(3) == 0; c.audio.compress = r.below(3) == 0; c.audio.eq_low = 6.0; c.fade_in = 0.1;
        }
    }
    p.markers.push(Marker { t: 1.0, label: "x".into(), color: Default::default() }); p.range = Some((0.1, 1.0));
    p
}
struct Pics<'a> { l: &'a mut kf_engine::lanes::Lanes, p: &'a Project, t: f64 }
impl kf_engine::scene::Pictures for Pics<'_> {
    fn video(&mut self, c: &Clip) -> Option<kf_engine::ff::Frame> { let m = self.p.clip_media(c)?; self.l.also(&kf_engine::export::want(c, m, self.t - c.start, true)); self.l.wait(&c.id, Duration::from_secs(20)).ok() }
    fn still(&mut self, m: &Media) -> Option<std::sync::Arc<kf_engine::scene::Still>> { kf_engine::stills::load(&m.path, 512).ok().map(Into::into) }
}
/// Twisted projects, opened, checked, drawn and heard.
fn projects(secs: f64, seed: u64) {
    let mut r = Rng(seed * 77 + 5); let t0 = Instant::now(); let (mut n, mut opened, mut slow) = (0u64, 0u64, Duration::ZERO);
    let old: Vec<u8> = std::fs::read("/home/claude/work/old.kutforgeproj").unwrap_or_default();
    let mut comp = kf_engine::gpu::Compositor::headless().unwrap(); let mut rb = kf_engine::gpu::Readback::new(&comp, 160, 90, true, 1); let mut te = kf_engine::text::TextEngine::new();
    while t0.elapsed().as_secs_f64() < secs {
        let src = if r.below(4) == 0 { old.clone() } else { kf_core::legacy::to_json(&rich(&mut r)).into_bytes() };
        let mut v: serde_json::Value = serde_json::from_slice(&src).unwrap(); let mut left = if n % 10 == 0 { 0 } else { 1 + r.below(8) as u32 }; let mut tries = 0; while left > 0 && tries < 500 { twist(&mut r, &mut v, &mut left); tries += 1; }
        let b = v.to_string(); std::fs::write(format!("/tmp/kfproject-{seed}.json"), &b).unwrap();
        let t = Instant::now(); n += 1;
        let Ok(l) = kf_core::legacy::parse_bytes(b.as_bytes()) else { continue }; opened += 1;
        let p = l.project; if let Err(e) = p.check() { panic!("opened but wrong: {e}"); }
        let again = kf_core::legacy::parse_bytes(kf_core::legacy::to_json(&p).as_bytes()).expect("its own file"); assert!(again.project == p || p.duration() > MAX_TIME, "saving and opening changed the project");
        te.sync_fonts(&p.fonts);
        let mut lanes = kf_engine::lanes::Lanes::new(false, 64 << 20); let d = p.duration().min(4.0);
        for k in 0..3 { let t = d * (k as f64 + 0.3) / 3.0; let mut pics = Pics { l: &mut lanes, p: &p, t }; let sc = kf_engine::scene::build(&p, t, 160, 90, &mut te, &mut pics); let _ = kf_engine::gpu::Compositor::signature(&sc); rb.send(&mut comp, &sc, None); let mut o = vec![]; rb.receive(&comp, &mut o).unwrap(); }
        let mut m = kf_engine::mix::Mixer::new(p.clone().into(), d * 0.3); let mut o = vec![[0f32; 2]; 9600]; m.render(&mut o); assert!(o.iter().flatten().all(|v| v.is_finite() && v.abs() < 8.0), "wild sound");
        if t.elapsed() > slow { slow = t.elapsed(); if slow > Duration::from_secs(4) { let _ = std::fs::write(format!("/tmp/kfproject-slow-{n}.json"), &b); } }
    }
    println!("project: {n} files, {opened} opened, drawn and heard, slowest {slow:?}, nothing broke");
}
fn main() {
    let a: Vec<String> = std::env::args().collect(); let (kind, dir, secs, seed) = (a[1].as_str(), PathBuf::from(&a[2]), a[3].parse::<f64>().unwrap(), a[4].parse::<u64>().unwrap());
    if kind == "project" { projects(secs, seed); return; }
    let seeds: Vec<(String, Vec<u8>)> = std::fs::read_dir(&dir).unwrap().flatten().filter(|e| e.path().is_file()).map(|e| (e.file_name().to_string_lossy().into_owned(), std::fs::read(e.path()).unwrap())).collect();
    let mut r = Rng(seed * 0x9E37_79B9 + 1); let t0 = Instant::now(); let (mut k, mut alive, mut slow) = (0, 0u64, (Duration::ZERO, 0));
    let tmp = std::env::temp_dir().join(format!("kfhostile-{seed}-{}", std::process::id())); std::fs::create_dir_all(&tmp).unwrap();
    let mut te = kf_engine::text::TextEngine::new();
    while t0.elapsed().as_secs_f64() < secs {
        let (name, src) = &seeds[r.below(seeds.len())]; let v = if k < seeds.len() { src.clone() } else { mutate(&mut r, src) };
        // Kept until the next one, so that a crash leaves its cause behind.
        let p = tmp.join(name); std::fs::write(&p, &v).unwrap();
        std::fs::write(tmp.join("last.txt"), format!("{k} {name}")).unwrap();
        let t = Instant::now();
        match kind {
            // A known file swapped for another one of the same name, size and date.
            "swap" => {
                let (_, first) = &seeds[r.below(seeds.len())]; std::fs::write(&p, first).unwrap(); let when = std::fs::metadata(&p).unwrap().modified().unwrap(); let _ = kf_engine::ff::probe(&p);
                let mut v = v.clone(); v.resize(first.len(), r.next() as u8); std::fs::write(&p, &v).unwrap(); std::fs::File::options().append(true).open(&p).unwrap().set_modified(when).unwrap();
                alive += (media(&p) > 0) as u64;
            }
            "media" => alive += (media(&p) > 0) as u64,
            // Read as an export does: several pictures at once, most of them left out.
            "export" => {
                use kf_engine::lanes::*;
                let step = 0.01 + r.below(290) as f64 * 0.001; let from = r.below(3000) as f64 * 0.001; let only: std::sync::Arc<[f64]> = (0..25).map(|i| from + i as f64 * step).collect();
                let mut l = Lanes::new(true, 48 << 20);
                for t in only.iter() { l.ask(&[Want { clip: "c".into(), path: p.clone(), t: *t, mode: Mode::Forward, off: 0.0, only: Some(only.clone()) }]); match l.wait("c", Duration::from_secs(30)) { Ok(f) => { let mut o = vec![]; let _ = f.to_nv12(&mut Default::default(), 64, 64, &mut o); alive += 1; } Err(e) => { if e.contains("too long") { let _ = std::fs::copy(&p, format!("/tmp/stuck-{seed}-{k}-{name}")); println!("STUCK {name} at {t} of {from}+{step}"); } break; } } }
            }
            "image" => alive += (kf_engine::stills::size(&p).is_ok() as u64) & (kf_engine::stills::load(&p, 2000).is_ok() as u64),
            "font" => {
                te.sync_fonts(&[Font { id: format!("f{k}"), name: "x".into(), path: p.clone() }]);
                let mut c = Clip::new("t", ClipKind::Text { text: TextProps { content: "Àb fi 🎬 مرحبا\nxyz".into(), font: format!("f{k}"), bold: r.below(2) == 0, italic: r.below(2) == 0, ..Default::default() } }, 0.0, 1.0);
                if let Some(t) = c.text_mut() { t.outline = 30.0; }
                let mut q = Project::default(); let tr = q.tracks[0].id.clone(); c.track = tr; q.fonts = vec![Font { id: format!("f{k}"), name: "x".into(), path: p.clone() }]; q.clips.push(c.into());
                struct No; impl kf_engine::scene::Pictures for No { fn video(&mut self, _: &Clip) -> Option<kf_engine::ff::Frame> { None } fn still(&mut self, _: &Media) -> Option<std::sync::Arc<kf_engine::scene::Still>> { None } }
                alive += (kf_engine::scene::build(&q, 0.5, 640, 360, &mut te, &mut No).items.len() > 0) as u64;
            }
            _ => panic!("what?"),
        }
        let d = t.elapsed(); if d > slow.0 { slow = (d, k); if d > Duration::from_secs(3) { let _ = std::fs::copy(&p, tmp.join(format!("slow-{k}-{name}"))); } }
        k += 1;
    }
    println!("{kind}: {k} files in {:.0} s, {alive} still gave something, slowest {:?} (no {}), nothing broke; in {}", t0.elapsed().as_secs_f64(), slow.0, slow.1, tmp.display());
}
