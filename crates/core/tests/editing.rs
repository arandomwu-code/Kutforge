use kf_core::ops::*;
use kf_core::*;
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;

struct Rng(u64);
impl Rng {
    fn n(&mut self) -> u64 { self.0 ^= self.0 << 13; self.0 ^= self.0 >> 7; self.0 ^= self.0 << 17; self.0 }
    fn below(&mut self, n: usize) -> usize { (self.n() % n.max(1) as u64) as usize }
    fn f(&mut self, a: f64, b: f64) -> f64 { a + (b - a) * (self.n() % 1_000_000) as f64 / 1e6 }
}
fn media(id: &str, kind: MediaKind, d: f64) -> Arc<Media> {
    let ext = match kind { MediaKind::Video => "mp4", MediaKind::Audio => "mp3", MediaKind::Image => "png" };
    Arc::new(Media { id: id.into(), name: format!("{id}.{ext}"), kind, path: PathBuf::from(format!("/m/{id}.{ext}")), duration: d, width: 1920, height: 1080, fps: 30.0, has_audio: kind != MediaKind::Image })
}
fn project() -> Project {
    let mut p = Project::default();
    p.media = vec![media("v1", MediaKind::Video, 20.0), media("v2", MediaKind::Video, 7.3), media("a1", MediaKind::Audio, 30.0), media("i1", MediaKind::Image, 0.0)];
    p
}
fn set(ids: &[&str]) -> HashSet<String> { ids.iter().map(|s| s.to_string()).collect() }

/// What the timeline shows at `t` on a track: (media, source time, picture-affecting values).
fn shows(p: &Project, track: &str, t: f64) -> Vec<(String, f64, f64, f64)> {
    let mut v: Vec<_> = p.clips.iter().filter(|c| c.track == track && c.contains(t)).map(|c| {
        let l = t - c.start;
        (c.media_id().unwrap_or("-").to_owned(), c.source_at(l), c.param(Param::X, l), c.param(Param::Opacity, l))
    }).collect();
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    v
}
fn rows(p: &Project) -> String { p.tracks.iter().flat_map(|t| p.track_clips(&t.id).into_iter().map(move |c| format!("{} {} {:.4}-{:.4} in {:.3} src {:.3} rev {} tr {:?}\n", t.name, c.id, c.start, c.end(), c.in_point, c.source_len(), c.reversed, c.transition))).collect() }
fn same(a: &[(String, f64, f64, f64)], b: &[(String, f64, f64, f64)]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(x, y)| x.0 == y.0 && (x.1 - y.1).abs() < 2e-3 && (x.2 - y.2).abs() < 1e-3 && (x.3 - y.3).abs() < 1e-3)
}

#[test]
fn random_editing_never_breaks_the_timeline() {
    let n: u64 = std::env::var("KF_SEEDS").ok().and_then(|s| s.parse().ok()).unwrap_or(1500);
    for seed in 1..=n {
        let mut r = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
        let mut p = project();
        let mut undo = history::History::default();
        for step in 0..250 {
            let ids: Vec<String> = p.clips.iter().map(|c| c.id.clone()).collect();
            let id = ids.get(r.below(ids.len())).cloned().unwrap_or_default();
            let t = r.f(0.0, p.duration() + 2.0);
            let before = p.clone();
            undo.push(&p, None);
            let op = r.below(27);
            match op {
                0 | 1 | 2 => { let m = ["v1", "v2", "a1", "i1"][r.below(4)]; let at = if r.below(2) == 0 { Some(t) } else { None }; let _ = p.add_media(m, None, at); }
                3 => { let _ = p.add_graphic(if r.below(2) == 0 { ClipKind::Text { text: TextProps::default() } } else { ClipKind::Shape { shape: ShapeProps::default() } }, t, r.f(0.5, 5.0)); }
                4 | 5 => { let mut s = set(&[&id]); if r.below(3) == 0 { if let Some(x) = ids.get(r.below(ids.len())) { s.insert(x.clone()); } } let to = p.tracks[r.below(p.tracks.len())].id.clone(); p.move_clips(&s, r.f(-10.0, 10.0), if r.below(2) == 0 { Some(&to) } else { None }); }
                6 => { let _ = p.trim_left(&id, t); }
                7 => { let _ = p.trim_right(&id, t); }
                8 => { let _ = p.ripple_trim(&id, r.below(2) == 0, t); }
                9 | 10 => { let _ = p.split(t, if r.below(2) == 0 { None } else { Some(set(&[&id])) }.as_ref()); }
                11 => { p.delete(&set(&[&id]), r.below(2) == 0); }
                12 => { let _ = p.set_speed(&id, r.f(0.1, 9.0)); }
                13 => { let _ = p.set_ramp_shape(&id, RAMPS[r.below(RAMPS.len())].1); }
                14 => { let _ = p.toggle_reverse(&id); }
                15 => { let _ = p.freeze_frame(&id, t, 1.5); }
                16 | 17 | 18 => { let k = TransitionKind::ALL[r.below(26)].0; let _ = p.set_transition(&id, if r.below(5) == 0 { None } else { Some((k, r.f(0.05, 3.0))) }); }
                19 => { let tr = p.tracks[r.below(p.tracks.len())].id.clone(); p.close_gaps(&tr); }
                20 => { p.duplicate(&set(&[&id])); }
                21 => { let _ = p.detach_audio(&id); }
                22 => { let _ = p.slip(&id, r.f(-5.0, 5.0)); }
                23 => { let _ = p.slide(&id, r.f(-2.0, 2.0)); }
                24 => { if let Some(prev) = p.previous_clip(&id).map(|c| c.id.clone()) { let _ = p.roll(&prev, &id, t); } }
                25 => { let a = r.f(0.0, p.duration()); let _ = p.delete_range(a, a + r.f(0.1, 3.0)); }
                _ => { let sel: Vec<_> = p.clips.iter().filter(|_| r.below(3) == 0).cloned().collect(); p.paste(&sel, t); }
            }
            if let Err(e) = p.check() {                 panic!("seed {seed} step {step} op {op} id {id} t {t}: {e}\nbefore\n{}after\n{}", rows(&before), rows(&p));  }
            // Saving and opening gives the same project back.
            if step % 25 == 0 {
                let l = legacy::parse_bytes(legacy::to_json(&p).as_bytes()).unwrap();
                assert!(l.notes.is_empty(), "{:?}", l.notes);
                assert_eq!(l.project.clips.len(), p.clips.len());
                l.project.check().unwrap();
                for tr in &p.tracks { for _ in 0..5 { let t = r.f(0.0, p.duration() + 0.1); let (a, b) = (shows(&p, &tr.id, t), shows(&l.project, &tr.id, t)); assert!(same(&a, &b), "seed {seed} step {step} t {t}\n{a:?}\n{b:?}\n{}\n{}", rows(&p), rows(&l.project)); } }
            }
            if r.below(10) == 0 { let now = p.clone(); assert!(undo.undo(&mut p)); assert_eq!(p, before); assert!(undo.redo(&mut p)); assert_eq!(p, now); }
        }
    }
}

#[test]
fn cutting_changes_nothing_you_can_see() {
    let mut r = Rng(77);
    for round in 0..200 {
        let mut p = project();
        let id = p.add_media("v1", None, Some(1.0)).unwrap();
        p.trim_left(&id, 3.0).unwrap(); p.trim_right(&id, 17.0).unwrap();
        match round % 4 { 1 => p.set_speed(&id, r.f(0.3, 4.0)).unwrap(), 2 => p.set_ramp_shape(&id, RAMPS[r.below(6)].1).unwrap(), _ => {} }
        if round % 3 == 0 { p.toggle_reverse(&id).unwrap(); }
        let c = p.clip_mut(&id).unwrap();
        for p in [Param::X, Param::Opacity] { c.anim.0.insert(p, (0..4).map(|i| Key { t: i as f64 * 1.7 + 0.2, v: r.f(0.0, 100.0), ease: Ease::ALL[r.below(5)].0 }).collect()); }
        let (tr, s, e) = (c.track.clone(), c.start, c.end());
        let before = p.clone();
        for _ in 0..3 { let t = r.f(s, e); let _ = p.split(t, None); }
        p.check().unwrap();
        for i in 0..200 { let t = s + (e - s) * (i as f64 + 0.5) / 200.0; let (a, b) = (shows(&before, &tr, t), shows(&p, &tr, t)); assert!(same(&a, &b), "round {round} t {t}: {a:?} vs {b:?}"); }
    }
}

#[test]
fn trimming_out_and_back_restores_the_animation() {
    let mut p = project();
    let id = p.add_media("v1", None, Some(0.0)).unwrap();
    p.clip_mut(&id).unwrap().anim.0.insert(Param::Scale, vec![Key { t: 1.0, v: 50.0, ease: Ease::InOut }, Key { t: 4.0, v: 200.0, ease: Ease::Linear }]);
    let before = p.clone();
    p.trim_left(&id, 6.0).unwrap(); p.trim_right(&id, 9.0).unwrap();
    assert!((p.clip(&id).unwrap().in_point - 6.0).abs() < 1e-9);
    p.trim_left(&id, 0.0).unwrap(); p.trim_right(&id, 20.0).unwrap();
    let (a, b) = (before.clip(&id).unwrap(), p.clip(&id).unwrap());
    for i in 0..100 { let t = i as f64 / 5.0; assert!((a.param(Param::Scale, t) - b.param(Param::Scale, t)).abs() < 1e-9); assert!((a.source_at(t) - b.source_at(t)).abs() < 1e-9); }
}

#[test]
fn speed_ramp_plays_exactly_its_source() {
    let mut p = project();
    let id = p.add_media("v1", None, Some(0.0)).unwrap();
    for (n, shape) in RAMPS {
        p.set_ramp_shape(&id, shape).unwrap();
        let c = p.clip(&id).unwrap();
        assert!((c.source_len() - 20.0).abs() < 1e-3, "{n}: {}", c.source_len());
        // The closed form agrees with adding up small steps.
        let n = 200_000; let dt = c.duration / n as f64;
        let sum: f64 = (0..n).map(|i| c.speed_at((i as f64 + 0.5) * dt) * dt).sum();
        assert!((sum - c.source_len()).abs() < 1e-4, "{sum} {}", c.source_len());
        let mut last = -1.0;
        for i in 0..500 { let s = c.source_at(c.duration * i as f64 / 500.0); assert!(s > last); last = s; }
    }
    p.set_speed(&id, 1.0).unwrap();
    assert!((p.clip(&id).unwrap().duration - 20.0).abs() < 1e-6);
}

#[test]
fn transitions_overlap_and_ripple_like_before() {
    let mut p = project();
    let (a, b, c) = (p.add_media("v1", None, None).unwrap(), p.add_media("v2", None, None).unwrap(), p.add_media("i1", None, None).unwrap());
    p.set_transition(&b, Some((TransitionKind::Crossfade, 1.0))).unwrap();
    let s = |p: &Project, i: &str| p.clip(i).unwrap().start;
    assert!((s(&p, &b) - 19.0).abs() < 1e-9 && (s(&p, &c) - 26.3).abs() < 1e-9);
    assert!(p.active_transition(p.clip(&b).unwrap()).is_some());
    p.set_transition(&b, None).unwrap();
    assert!((s(&p, &b) - 20.0).abs() < 1e-9 && (s(&p, &c) - 27.3).abs() < 1e-9);
    p.set_transition(&b, Some((TransitionKind::Spin, 99.0))).unwrap();
    p.check().unwrap();
    // Cutting the first clip hands the transition to its right-hand piece.
    let right = p.split(5.0, Some(&set(&[&a]))).unwrap();
    assert_eq!(p.clip(&b).unwrap().transition.as_ref().unwrap().from, right[0]);
    assert!(p.split(p.clip(&b).unwrap().start + 0.5, None).is_err());
    assert!(p.set_transition(&a, Some((TransitionKind::Blur, 1.0))).is_err());
}

#[test]
fn locked_tracks_stay_put() {
    let mut p = project();
    let id = p.add_media("v1", None, None).unwrap();
    let t = p.clip(&id).unwrap().track.clone();
    p.track_mut(&t).unwrap().locked = true;
    let before = p.clone();
    let _ = p.trim_left(&id, 5.0); let _ = p.trim_right(&id, 5.0); let _ = p.split(5.0, None); p.delete(&set(&[&id]), true);
    p.move_clips(&set(&[&id]), 3.0, None); let _ = p.set_speed(&id, 2.0); let _ = p.toggle_reverse(&id); let _ = p.slip(&id, 1.0); p.close_gaps(&t);
    let _ = p.ripple_trim(&id, true, 4.0); let _ = p.set_transition(&id, None); p.duplicate(&set(&[&id])); let _ = p.freeze_frame(&id, 4.0, 1.0); let _ = p.delete_range(1.0, 5.0);
    assert_eq!(p, before);
}

const V4: &str = r##"{"projectName":"Old one","aspect":"9:16","theme":"dark","media":[
 {"id":"m1","name":"a.mp4","type":"video","path":"/m/a.mp4","duration":20,"width":1920,"height":1080,"hasAudio":true,"thumb":"data:image/png;base64,AA=="},
 {"id":"m2","name":"evil","type":"video","path":"//host/share/a.mp4","duration":20},
 {"id":"m3","name":"p","type":"image","path":"/m/p.png","width":100,"height":50}],
 "fonts":[{"id":"f1","name":"X","family":"X","path":"/f/x.ttf"}],
 "tracks":[{"id":"v2","type":"video","name":"Video 2"},{"id":"v1","type":"video","name":"Video 1","muted":true},{"id":"a1","type":"audio","name":"Audio 1"}],
 "clips":[
 {"id":"c1","trackId":"v1","mediaId":"m1","start":0,"duration":5,"inPoint":2,"speed":2,"volume":1.5,"filters":{"brightness":120,"blur":3},"fadeIn":1,"fadeOut":0.5,"opacity":100,"rotation":0,"blendMode":"screen","crop":{"left":10,"right":0,"top":0,"bottom":0},"layout":{"scale":150,"x":5,"y":-5},"denoise":{"enabled":true,"strength":70}},
 {"id":"c2","trackId":"v1","mediaId":"m3","start":4,"duration":5,"transitionIn":{"type":"wipeleft","duration":1,"fromClipId":"c1"}},
 {"id":"t1","trackId":"v2","type":"text","mediaId":null,"start":1,"duration":4,"text":{"content":"Hi","fontId":"f1","fontSize":9,"color":"#ff0080","align":"left","anchor":"top","bg":true,"bgColor":"#102030","bgOpacity":40,"keyframes":{"offsetX":[{"t":0,"v":-10},{"t":2,"v":10}],"offsetY":[],"fontSize":[],"opacity":[]}}},
 {"id":"x1","trackId":"nope","mediaId":"m1","start":0,"duration":5},
 {"id":"x2","trackId":"v1","mediaId":"m2","start":50,"duration":5},
 {"id":"a b;","trackId":"v1","mediaId":"m1","start":60,"duration":5},
 {"id":"x3","trackId":"a1","mediaId":"m1","start":0,"duration":500,"speed":-4,"inPoint":-3}]}"##;

#[test]
fn opens_kutforge_4_projects() {
    let l = legacy::parse_bytes(V4.as_bytes()).unwrap();
    let p = &l.project;
    p.check().unwrap();
    assert!(l.from_old);
    assert_eq!((p.name.as_str(), p.aspect.as_str(), p.theme.as_str(), p.background), ("Old one", "9:16", "dark", legacy::OLD_BACKGROUND));
    assert_eq!(p.media.len(), 2, "the network path must be refused");
    assert_eq!(p.clips.len(), 4);
    let c = p.clip("c1").unwrap();
    assert_eq!((c.in_point, c.speed, c.fade_in, c.fade_out, c.blend), (2.0, 2.0, 1.0, 0.5, Blend::Normal));
    for (q, v) in [(Param::Volume, 150.0), (Param::Brightness, 120.0), (Param::Blur, 3.0), (Param::CropLeft, 10.0)] { assert_eq!(c.values.get(q), v); }
    assert!(c.audio.denoise && c.audio.denoise_strength == 70.0);
    let (tr, from) = p.active_transition(p.clip("c2").unwrap()).unwrap();
    assert_eq!((tr.kind, tr.duration, from.id.as_str()), (TransitionKind::WipeLeft, 1.0, "c1"));
    let t = p.clip("t1").unwrap(); let x = t.text().unwrap();
    assert_eq!((x.content.as_str(), x.font.as_str(), x.color, x.align, x.anchor, x.bg, x.bg_color), ("Hi", "f1", [255, 0, 128], Align::Left, Anchor::Top, true, [16, 32, 48]));
    assert_eq!(t.param(Param::X, 1.0), 0.0);
    assert_eq!(t.values.get(Param::FontSize), 9.0);
    let x3 = p.clip("x3").unwrap();
    assert!(x3.speed == 0.1 && x3.in_point == 0.0 && x3.source_len() <= 20.001);
    assert!(p.track("v1").unwrap().muted);
}

/// The visible part of a cropped, resized, turned old clip must land on the same spot.
#[test]
fn old_crops_look_the_same() {
    let mut r = Rng(99);
    for _ in 0..500 {
        let (l, t, rr, b) = (r.below(45) as f64, r.below(45) as f64, r.below(45) as f64, r.below(45) as f64);
        let (s, x, y, deg) = (20.0 + r.below(300) as f64, r.below(80) as f64 - 40.0, r.below(80) as f64 - 40.0, r.below(360) as f64 - 180.0);
        let j = V4.replace(r#""crop":{"left":10,"right":0,"top":0,"bottom":0},"layout":{"scale":150,"x":5,"y":-5}"#, &format!(r#""crop":{{"left":{l},"right":{rr},"top":{t},"bottom":{b}}},"layout":{{"scale":{s},"x":{x},"y":{y}}}"#)).replacen("\"rotation\":0", &format!("\"rotation\":{deg}"), 1);
        let p = legacy::parse_bytes(j.as_bytes()).unwrap().project; let c = p.clip("c1").unwrap(); let v = |q| c.values.get(q);
        let (w, h, mw, mh) = (1080.0, 1920.0, 1920.0, 1080.0);
        // What 4.3.3 did, from its layoutRectFor.
        let (cw, ch) = (mw * (1.0 - (l + rr) / 100.0), mh * (1.0 - (t + b) / 100.0)); let k: f64 = f64::min(w / cw, h / ch) * s / 100.0;
        let old = (w / 2.0 + x / 100.0 * w, h / 2.0 + y / 100.0 * h, cw * k, ch * k);
        let k = f64::min(w / mw, h / mh) * v(Param::Scale) / 100.0; let (sn, cs) = v(Param::Rotation).to_radians().sin_cos();
        let (ox, oy) = ((l - rr) / 200.0 * mw * k, (t - b) / 200.0 * mh * k);
        let new = (w / 2.0 + v(Param::X) / 100.0 * w + ox * cs - oy * sn, h / 2.0 + v(Param::Y) / 100.0 * h + ox * sn + oy * cs, cw * k, ch * k);
        assert_eq!(v(Param::Rotation), deg);
        for (a, b) in [(old.0, new.0), (old.1, new.1), (old.2, new.2), (old.3, new.3)] { assert!((a - b).abs() < 0.01, "{old:?} {new:?} {l} {t} {rr} {b} {s} {x} {y} {deg}"); }
    }
}

#[test]
fn damaged_and_hostile_projects_never_panic() {
    let mut r = Rng(4242);
    let good5 = { let mut p = project(); let a = p.add_media("v1", None, None).unwrap(); p.add_media("v2", None, None).unwrap(); p.set_ramp_shape(&a, RAMPS[0].1).unwrap(); p.add_graphic(ClipKind::Text { text: TextProps::default() }, 1.0, 3.0).unwrap(); legacy::to_json(&p) };
    for src in [V4, &good5] {
        let v: serde_json::Value = serde_json::from_str(src).unwrap();
        for _ in 0..4000 {
            let mut m = v.clone();
            for _ in 0..1 + r.below(6) { mutate(&mut m, &mut r); }
            if let Ok(l) = legacy::parse_value(&m) { if let Err(e) = l.project.check() { panic!("{e}: {m}"); } let _ = legacy::to_json(&l.project); }
        }
        for _ in 0..2000 { let mut b = src.as_bytes().to_vec(); for _ in 0..4 { let i = r.below(b.len()); b[i] = r.n() as u8; } let _ = legacy::parse_bytes(&b); }
    }
    for junk in ["", "null", "[]", "{}", "1", "{\"clips\":{}}", "{\"format\":\"kutforge-project\",\"version\":99}"] { assert!(legacy::parse_bytes(junk.as_bytes()).is_err(), "{junk}"); }
    assert!(legacy::parse_bytes(("[".repeat(100_000)).as_bytes()).is_err());
}
fn mutate(v: &mut serde_json::Value, r: &mut Rng) {
    use serde_json::{json, Value};
    let bad = || [json!(null), json!(-1e308), json!(1e308), json!(0), json!(-5), json!("x"), json!([]), json!({}), json!(true), json!(1e-300), json!("../../etc/passwd"), json!([[1, 2]]), json!("__proto__"), json!(3.7)];
    match v {
        Value::Object(m) if !m.is_empty() => { let k = m.keys().nth(r.below(m.len())).unwrap().clone(); if r.below(4) == 0 { m[&k] = bad()[r.below(14)].clone(); } else if r.below(30) == 0 { m.remove(&k); } else { mutate(&mut m[&k], r); } }
        Value::Array(a) if !a.is_empty() => { let i = r.below(a.len()); if r.below(12) == 0 { let x = a[i].clone(); a.push(x); } else { mutate(&mut a[i], r); } }
        x => *x = bad()[r.below(14)].clone(),
    }
}

#[test]
fn packages_round_trip_and_refuse_tampering() {
    let d = std::env::temp_dir().join(new_id()); std::fs::create_dir_all(&d).unwrap();
    let mut p = Project { name: "Trip: one/two".into(), ..Default::default() };
    for (i, (n, k)) in [("a.mp4", MediaKind::Video), ("b.png", MediaKind::Image)].iter().enumerate() {
        std::fs::write(d.join(n), vec![i as u8 + 1; 3_000_000 + i]).unwrap();
        p.media.push(Arc::new(Media { id: format!("m{i}"), name: n.to_string(), kind: *k, path: d.join(n), duration: 9.0, width: 10, height: 10, fps: 30.0, has_audio: false }));
    }
    p.media.push(Arc::new(Media { id: "gone".into(), name: "g.mp4".into(), kind: MediaKind::Video, path: d.join("g.mp4"), duration: 9.0, width: 10, height: 10, fps: 30.0, has_audio: false }));
    p.add_media("m0", None, None).unwrap(); p.add_media("m1", None, None).unwrap();
    let pkg = d.join("x.kutforge");
    assert_eq!(package::write(&p, &pkg, &mut |_, _| true).unwrap(), vec!["g.mp4"]);
    let bytes = std::fs::read(&pkg).unwrap();
    assert!(!bytes.windows(d.to_string_lossy().len()).any(|w| w == d.to_string_lossy().as_bytes()), "no local path may leave the computer");
    let out = d.join("out"); std::fs::create_dir(&out).unwrap();
    let (l, f) = package::read(&pkg, &out, &mut |_, _| true).unwrap();
    assert_eq!((l.project.clips.len(), l.project.media.len()), (2, 2));
    assert_eq!(std::fs::read(&l.project.media[0].path).unwrap(), vec![1u8; 3_000_000]);
    assert!(legacy::parse_bytes(&std::fs::read(f).unwrap()).is_ok());
    let n0 = std::fs::read_dir(&out).unwrap().count();
    let mut r = Rng(9);
    for i in 0..60 {
        let mut b = bytes.clone();
        match i % 3 { 0 => { let k = r.below(b.len()); b[k] ^= 1 << r.below(8); } 1 => { let k = r.below(b.len()); b.truncate(k); } _ => b.extend([0; 5]) }
        let q = d.join("bad.kutforge"); std::fs::write(&q, &b).unwrap();
        // A flipped bit inside the manifest text may still be valid; it must then unpack cleanly.
        let _ = package::read(&q, &out, &mut |_, _| true).map(|(l, _)| l.project.check().unwrap());
    }
    let extra = std::fs::read_dir(&out).unwrap().count() - n0;
    assert!(extra <= 2, "failed unpacks must clean up ({extra})");
    // Names that try to climb out of the folder.
    let man = br#"{"format":"kutforge-package","version":1,"project":{"clips":[]},"entries":[{"kind":"media","name":"..\\..\\../../up.mp4","size":1,"refs":["m"]}]}"#;
    let mut b = b"KFPKG\x01\x00\x00".to_vec(); b.extend((man.len() as u32).to_le_bytes()); b.extend(man); b.push(7);
    b.extend({ use sha2::Digest; sha2::Sha256::digest([7u8]) }); b.extend(b"KFPKEND\x00");
    std::fs::write(d.join("e.kutforge"), &b).unwrap();
    let o2 = d.join("o2"); std::fs::create_dir(&o2).unwrap();
    let (_, f) = package::read(&d.join("e.kutforge"), &o2, &mut |_, _| true).unwrap();
    assert!(f.parent().unwrap().join("001_up.mp4").exists());
    std::fs::remove_dir_all(d).unwrap();
}

#[test]
fn settings_survive_damage_and_old_files() {
    let s = settings::Settings::from_value(&serde_json::json!({"defaultTheme":"dark","trackColorTint":"no","customThemes":[{"id":"t1","name":" Mine ","hue":725,"base":"dark"},{"id":"<x>","name":"b","hue":1,"base":"dark"},5],"appIcon":"classic","appIconTint":{"theme":"teal","hue":5,"sat":90},"discordPresenceEnabled":true,"discordDisplayMode":"custom","discordCustomHours":5000,"recent":["//evil/x"]}));
    assert_eq!((s.default_theme.as_str(), s.track_color_tint, s.custom_themes.len(), s.custom_themes[0].hue, s.custom_themes[0].name.as_str()), ("dark", true, 1, 5.0, "Mine"));
    assert_eq!((s.app_icon_tint.theme.as_str(), s.app_icon_tint.hue, s.discord_presence_enabled, s.recent.len()), ("teal", 5, true, 0));
    // Hours chosen in an older version are gone, not kept.
    assert!(!serde_json::to_string(&s).unwrap().contains("ours"));
}

/// Linux allows file names that are no text. One of them must cost neither the project nor the settings.
#[cfg(unix)]
#[test]
fn a_name_that_is_no_text_costs_nothing_else() {
    use std::os::unix::ffi::OsStrExt; let odd = std::path::PathBuf::from(std::ffi::OsStr::from_bytes(b"/home/me/caf\xe9.mp4"));
    let mut p = Project { name: "Kept".into(), ..Default::default() };
    p.media.push(std::sync::Arc::new(Media { id: "a".into(), name: "a".into(), kind: MediaKind::Video, path: odd.clone(), duration: 5.0, width: 640, height: 360, fps: 30.0, has_audio: true })); p.add_media("a", None, Some(0.0)).unwrap();
    let t = legacy::to_json(&p); assert!(t.contains("\"Kept\"") && t.contains("caf\u{fffd}.mp4"), "{t}");
    let mut s = settings::Settings::default(); s.recent = vec![odd.clone(), "/home/me/good.kutforgeproj".into()]; s.open_file = Some(odd.with_extension("kutforgeproj")); s.add_recent(&odd);
    let t = s.text(); assert!(t.contains("good.kutforgeproj") && !t.contains("caf"), "{t}");
}

/// Cutting a stretch out of every track: before it nothing moves, after it everything moves by
/// exactly its length, whatever lies at its edges (it once left the picture where it was and
/// moved the sound when an edge lay in a transition).
#[test]
fn a_range_goes_out_of_every_track_alike() {
    let mut r = Rng(4242); let (mut edges, mut looked) = (0, 0);
    for round in 0..3000 {
        let mut p = project(); let v = p.tracks.iter().filter(|t| t.kind == TrackKind::Video).map(|t| t.id.clone()).collect::<Vec<_>>();
        for t in &v { for _ in 0..5 { let id = p.add_media(["v1", "v2", "i1"][r.below(3)], Some(t), None).unwrap(); let _ = p.set_speed(&id, r.f(0.5, 3.0)); if r.below(3) == 0 { let _ = p.toggle_reverse(&id); } if r.below(2) == 0 { let _ = p.set_transition(&id, Some((TransitionKind::Crossfade, r.f(0.2, 2.0)))); } } }
        p.add_media("a1", None, Some(0.0)).unwrap();
        if r.below(4) == 0 { let t = r.below(p.tracks.len()); p.tracks[t].locked = true; }
        let mixed: Vec<(f64, f64)> = p.clips.iter().filter_map(|c| p.active_transition(c).map(|(_, f)| (c.start, f.end()))).collect();
        let a = if !mixed.is_empty() && r.below(2) == 0 { let m = mixed[r.below(mixed.len())]; r.f(m.0 - 0.05, m.1 + 0.05) } else { r.f(0.0, p.duration()) }.max(0.0); let b = a + r.f(0.03, 9.0);
        edges += usize::from(mixed.iter().any(|m| m.0 < a && a < m.1 || m.0 < b && b < m.1));
        let was = p.clone(); p.delete_range(a, b).unwrap(); p.check().unwrap();
        for t in &was.tracks {
            for i in 0..60 {
                let x = was.duration() * (i as f64 + 0.37) / 60.0;
                // (Next to an edge a piece may be too short to keep; a transition there is gone.)
                if (x - a).abs() < 0.021 || (x - b).abs() < 0.021 || x > a && x < b && !t.locked { continue; }
                if !t.locked && mixed.iter().any(|m| (m.0 < a && a < m.1 || m.0 < b && b < m.1) && x > m.0 - 0.01 && x < m.1 + 0.01) { continue; }
                let y = if x > b && !t.locked { x - (b - a) } else { x };
                // (A photo is the same at any moment of it.)
                let see = |p: &Project, at| shows(p, &t.id, at).into_iter().map(|s| if s.0 == "i1" { ("i1".to_owned(), 0.0, s.2, s.3) } else { s }).collect::<Vec<_>>();
                let (o, n) = (see(&was, x), see(&p, y)); looked += 1;
                assert!(same(&o, &n), "round {round} {} range {a:.3}-{b:.3} at {x:.3}: {o:?} became {n:?}\n{}\n{}", t.name, rows(&was), rows(&p));
            }
        }
    }
    assert!(edges > 800 && looked > 200_000, "{edges} {looked}");
}
/// Key points stay on their pictures when a clip gets another speed, evenly or along a curve.
#[test]
fn key_points_stay_on_their_pictures() {
    for back in [false, true] { for (name, shape) in RAMPS {
        let mut p = project(); let id = p.add_media("v1", None, None).unwrap(); if back { p.toggle_reverse(&id).unwrap(); }
        p.clip_mut(&id).unwrap().anim.0.insert(Param::Opacity, [2.0, 14.0, 18.0].map(|t| Key { t, v: 50.0, ease: Ease::Linear }).to_vec());
        let look = |p: &Project| { let c = p.clip(&id).unwrap(); c.anim.keys(Param::Opacity).iter().map(|k| { assert!(k.t >= 0.0 && k.t <= c.duration); c.source_at(k.t) }).collect::<Vec<_>>() };
        let was = look(&p); let near = |v: Vec<f64>, n: &str| assert!(v.iter().zip(&was).all(|(a, b)| (a - b).abs() < 1e-3), "{name} {n}: {v:?} not {was:?}");
        p.set_ramp_shape(&id, shape).unwrap(); near(look(&p), "curve"); p.set_ramp_point(&id, 1, 0.7).unwrap(); near(look(&p), "point");
        p.set_speed(&id, 2.5).unwrap(); near(look(&p), "fast"); p.set_speed(&id, 1.0).unwrap(); near(look(&p), "normal");
        let c = p.clip(&id).unwrap(); assert!(c.anim.keys(Param::Opacity).iter().zip([2.0, 14.0, 18.0]).all(|(k, t)| (k.t - t).abs() < 1e-3));
    } }
}
#[test]
fn nothing_is_half_done_at_the_limit() {
    let full = |n: usize| { let mut p = project(); let (v, w) = (p.tracks[1].id.clone(), p.tracks[0].id.clone()); for i in 0..n { let mut c = Clip::new(&v, ClipKind::Media { media: "v1".into() }, i as f64, 1.0); c.id = format!("c{i}"); p.clips.push(Arc::new(c)); } let mut c = Clip::new(&w, ClipKind::Media { media: "v1".into() }, 5.0, 5.0); c.id = "top".into(); p.clips.push(Arc::new(c)); p };
    let mut p = full(MAX_CLIPS - 2); let was = p.clone(); assert!(p.split(5.5, None).is_err()); assert_eq!(p, was);
    assert!(p.freeze_frame("c5", 5.5, 2.0).is_err()); assert_eq!(p, was);
    let mut p = full(MAX_CLIPS - 1); let was = p.clone(); assert!(p.detach_audio("c5").is_err() && p.delete_range(6.2, 6.4).is_err()); assert_eq!(p, was);
}
#[test]
fn captions_with_odd_lines_and_captions_at_once() {
    let c = captions::parse("1\n00:00:01,000 --> 00:00:02,000\nfirst\n \t\n2\n00:00:03,000 --> 00:00:04,000\nsecond\n"); assert_eq!(c.cues.iter().map(|c| c.text.as_str()).collect::<Vec<_>>(), ["first", "second"]);
    let c = captions::parse("WEBVTT\n\n00:01.000 --> 00:02.000\nTom &amp; Jerry &lt;3&nbsp;x &amp;lt;\n"); assert_eq!(c.cues[0].text, "Tom & Jerry <3 x &lt;");
    assert_eq!(captions::parse("1\n00:00:01,000 --> 00:00:02,000\nR&amp;B\n").cues[0].text, "R&amp;B");
    let two = [captions::Cue { start: 0.0, end: 1.0, text: "a\n\n \nb".into() }]; assert_eq!(captions::parse(&captions::to_srt(&two)).cues[0].text, "a\nb");
    let cue = |a: f64, b: f64, t: &str| captions::Cue { start: a, end: b, text: t.into() };
    let mut p = Project::default(); p.add_captions(&[cue(0.0, 10.0, "long"), cue(1.0, 3.0, "short"), cue(4.0, 6.0, "Ann"), cue(4.0, 7.0, "Ben"), cue(10.0, 12.0, "next")]).unwrap(); p.check().unwrap();
    assert_eq!(p.clips.iter().map(|c| (c.start, c.end(), c.text().unwrap().content.as_str())).collect::<Vec<_>>(), [(0.0, 1.0, "long"), (1.0, 3.0, "short"), (4.0, 7.0, "Ann\nBen"), (10.0, 12.0, "next")]);
}
/// A project made on Windows and opened on Linux, or the other way round: nothing can be found
/// there, but nothing is lost either.
#[test]
fn a_project_from_the_other_system_keeps_everything() {
    let (far, bad) = if cfg!(windows) { ("/home/me/Vidéos/2026 12:30 \"a\"?/v1.mp4", ["//evil/x/v1.mp4", "/home/me//evil/v1.mp4"]) } else { ("C:\\Videos\\été\\v1.mp4", ["\\\\evil\\x\\v1.mp4", "C:\\x\\..\\\\evil\\v1.mp4"]) };
    let mut p = project(); p.add_media("v1", None, None).unwrap(); let at = |f: &str| { let mut p = p.clone(); Arc::make_mut(&mut p.media[0]).path = f.into(); legacy::parse_bytes(legacy::to_json(&p).as_bytes()).unwrap() };
    let l = at(far); assert!(l.notes.is_empty(), "{:?}", l.notes); assert_eq!((l.project.clips.len(), l.project.media[0].path.to_str().unwrap()), (1, far)); assert_eq!(safety::name_of(&l.project.media[0].path), "v1.mp4");
    for b in bad { let l = at(b); assert!(l.project.clips.is_empty() && l.project.media.len() == 3, "{b}"); }
}
/// Eight million tiny objects would take five gigabytes.
#[test]
fn a_project_of_nothing_but_crumbs_is_refused() {
    for (a, b, n) in [(r#"{"format":"kutforge-project","version":5,"clips":["#, r#"{"a":0},"#, 1_000_001), (r#"{"clips":[{"id":["#, "0,", 8_000_001)] { let mut s = a.to_owned(); for _ in 0..n { s += b; } s += "0]}"; assert!(legacy::parse_bytes(s.as_bytes()).is_err()); assert!(!legacy::reasonable(s.as_bytes())); }
    // What stands in a text does not count.
    let mut p = project(); let id = p.add_graphic(ClipKind::Text { text: TextProps { content: "{\"\\,".repeat(400), ..Default::default() } }, 0.0, 1.0).unwrap(); for _ in 0..1000 { p.duplicate(&set(&[&id])); }
    assert!(legacy::to_file(&p).is_ok());
    // A project that could not be opened again is not written.
    let c = p.clip_mut(&id).unwrap(); for q in &Param::ALL[..12] { let s = q.spec(); c.anim.0.insert(*q, (0..MAX_KEYS).map(|i| Key { t: i as f64 / 3.0, v: s.min, ease: Ease::InOut }).collect()); }
    for _ in 0..400 { p.duplicate(&set(&[&id])); } assert!(legacy::to_file(&p).is_err());
}
/// A video and the sound that was detached from it stay together when they are copied, and the
/// sound stays sound.
#[test]
fn copies_of_several_clips_stay_together() {
    let build = || { let mut p = project(); let v = p.add_media("v2", None, None).unwrap(); let s = p.detach_audio(&v).unwrap(); p.add_media("v1", None, None).unwrap(); (p, v, s) };
    let at = |p: &Project, ids: &[String]| ids.iter().map(|i| p.clip(i).unwrap().start).collect::<Vec<_>>();
    let (mut p, v, s) = build(); let n = p.duplicate(&set(&[&v, &s])); p.check().unwrap(); let t = at(&p, &n); assert_eq!(n.len(), 2); assert!((t[0] - t[1]).abs() < 1e-9 && t[0] >= 27.3 - 1e-6, "{t:?}");
    let (mut p, v, s) = build(); let both: Vec<_> = [&v, &s].iter().map(|i| p.clip(i).unwrap().clone()).collect(); let n = p.paste(&both, 2.0); p.check().unwrap(); let t = at(&p, &n); assert!((t[0] - t[1]).abs() < 1e-9 && t[0] >= 27.3 - 1e-6, "{t:?}");
    // With its track locked, sound does not come back as a picture.
    let (mut p, _, s) = build(); let sound = p.clip(&s).unwrap().clone(); for t in &mut p.tracks { if t.kind == TrackKind::Audio { t.locked = true; } } let n = p.clips.len();
    assert!(p.paste(&[sound], 40.0).is_empty()); assert_eq!(p.clips.len(), n); let a = p.tracks.iter().find(|t| t.kind == TrackKind::Audio).unwrap().id.clone(); p.add_track(TrackKind::Audio).unwrap(); assert_eq!(p.remove_track(&a), Err("That track is locked"));
    // With its track gone it does not either.
    let (mut p, _, s) = build(); let sound = p.clip(&s).unwrap().clone(); let gone = sound.track.clone(); p.add_track(TrackKind::Audio).unwrap(); p.remove_track(&gone).unwrap(); let n = p.paste_as(&[(sound, TrackKind::Audio)], 1.0); assert_eq!(p.track(&p.clip(&n[0]).unwrap().track).unwrap().kind, TrackKind::Audio);
    // Clips that are blended into each other stay so, and everything after them stays with its sound.
    let mut p = project(); let a = p.add_media("v2", None, None).unwrap(); let b = p.add_media("v1", None, None).unwrap(); let c = p.add_media("v2", None, None).unwrap(); p.set_transition(&b, Some((TransitionKind::Crossfade, 1.0))).unwrap(); let all: Vec<String> = [&a, &b, &c].iter().map(|i| p.detach_audio(i).unwrap()).chain([a.clone(), b.clone(), c.clone()]).collect();
    let n = p.duplicate(&all.iter().cloned().collect()); p.check().unwrap(); assert_eq!(n.len(), 6); let end = p.duration(); assert!((end - 2.0 * 33.6).abs() < 1e-6, "{end}");
    let row = |k: TrackKind| { let mut v: Vec<f64> = n.iter().map(|i| p.clip(i).unwrap()).filter(|c| p.track(&c.track).unwrap().kind == k).map(|c| c.start).collect(); v.sort_by(f64::total_cmp); v }; assert_eq!(row(TrackKind::Video), row(TrackKind::Audio)); assert_eq!(n.iter().filter(|i| p.active_transition(p.clip(i).unwrap()).is_some()).count(), 1);
    // Only the second of the two: it comes without.
    let n = p.duplicate(&set(&[&n[0]])); p.check().unwrap(); assert!(p.clip(&n[0]).unwrap().transition.is_none());
    // Room only between many small gaps: quickly, and all of them.
    let mut p = project(); let t = p.tracks[1].id.clone(); for i in 0..3000 { let mut c = Clip::new(&t, ClipKind::Media { media: "v1".into() }, i as f64 * 1.5, 1.0); c.id = format!("c{i}"); p.clips.push(Arc::new(c)); }
    let some: Vec<_> = (0..1000).map(|i| { let mut c = (*p.clips[i * 2]).clone(); c.duration = 0.4 + (i % 7) as f64 * 0.1; Arc::new(c) }).collect(); let b = std::time::Instant::now(); assert_eq!(p.paste(&some, 0.2).len(), 1000); p.check().unwrap(); assert!(b.elapsed().as_secs() < 20, "{:?}", b.elapsed());
}
#[test]
fn mirroring_keeps_the_same_part_in_sight() {
    let mut p = project(); let id = p.add_media("v1", None, None).unwrap(); let c = p.clip_mut(&id).unwrap(); let was = c.clone();
    c.values.set(Param::CropLeft, 25.0); c.values.set(Param::CropTop, 10.0); c.anim.0.insert(Param::CropRight, vec![Key { t: 1.0, v: 5.0, ease: Ease::Linear }]); let full = c.clone();
    c.mirror(true, true); assert!(c.flip_h && !c.flip_v); assert_eq!((c.values.get(Param::CropRight), c.values.get(Param::CropLeft), c.values.get(Param::CropTop)), (25.0, 0.0, 10.0)); assert_eq!(c.anim.keys(Param::CropLeft).len(), 1); assert!(c.anim.keys(Param::CropRight).is_empty());
    c.mirror(true, true); c.mirror(false, true); assert_eq!(c.values.get(Param::CropBottom), 10.0); c.mirror(true, false); c.mirror(false, false); assert_eq!(*c, full); let mut d = was.clone(); d.mirror(true, true); d.mirror(true, false); assert_eq!(d, was);
}
#[test]
fn markers_go_along_with_a_cut() {
    let mut p = project(); p.add_media("v1", None, None).unwrap(); for t in [1.0, 5.0, 6.0, 8.0, 12.0] { p.markers.push(Marker { t, label: String::new(), color: 0 }); }
    p.delete_range(5.0, 8.0).unwrap(); assert_eq!(p.markers.iter().map(|m| m.t).collect::<Vec<_>>(), [1.0, 5.0, 5.0, 9.0]);
}
/// Found by twisting projects: a transition that no longer was one stayed until the next saving.
#[test]
fn what_is_opened_is_what_is_saved() {
    let p = legacy::parse_bytes(include_bytes!("twisted-transition.json")).unwrap().project;
    assert!(p.clips.iter().all(|c| c.transition.is_none() || p.active_transition(c).is_some())); assert_eq!(legacy::parse_bytes(legacy::to_json(&p).as_bytes()).unwrap().project, p);
}
