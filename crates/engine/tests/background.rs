mod common;
use common::*;
use kf_core::*;
use kf_engine::ff::probe;
use kf_engine::jobs::*;
use kf_engine::lanes::*;
use std::time::{Duration, Instant};

fn media(p: &std::path::Path) -> Media { let i = probe(p).unwrap(); Media { id: "m".into(), name: "m".into(), kind: MediaKind::Video, path: p.into(), duration: i.duration, width: i.width, height: i.height, fps: i.fps, has_audio: i.has_audio } }
fn wait(j: &Jobs, m: &Media) -> Copy { let t = Instant::now(); loop { let c = j.copy(m, true); if !matches!(c, Copy::Waiting | Copy::Building(_)) || t.elapsed() > Duration::from_secs(60) { return c; } std::thread::sleep(Duration::from_millis(30)); } }
/// The copy's picture for second `t`, whichever piece it is in.
fn from_copy(j: &Jobs, m: &Media, t: f64) -> Want { let (path, off) = j.copy_at(m, t).unwrap_or_else(|| panic!("no piece at {t}")); Want { clip: "b".into(), path, t: (t - off).max(0.0), mode: Mode::Still, off, only: None } }
fn jobs(name: &str) -> (Jobs, std::path::PathBuf) { let d = dir().join(name); let _ = std::fs::remove_dir_all(&d); (Jobs::new(d.clone(), Some(String::from_utf8(std::process::Command::new("which").arg(ffmpeg()).output().unwrap().stdout).unwrap().trim().into()), || {}), d) }

#[test]
fn copies_show_the_same_pictures_at_the_same_times() {
    let (j, d) = jobs("cache1");
    let b = bars("1920x1080", 30, 10); let b2 = bars("1280x720", 25, 12);
    for (p, n, f) in [(make("slow.mp4", &["-f", "lavfi", "-i", &b, "-c:v", "libx264", "-preset", "veryfast", "-g", "300", "-bf", "2"]), 300, 30.0), (make("slowoff.mkv", &["-itsoffset", "1.5", "-f", "lavfi", "-i", &b2, "-c:v", "libx264", "-preset", "veryfast", "-g", "300"]), 300, 25.0)] {
        // Projects of Kutforge 4 do not know the frame rate.
        let m = Media { fps: 0.0, ..media(&p) };
        assert_eq!(wait(&j, &m), Copy::Ready, "{p:?}");
        let mut r = Rng(8); let mut l = Lanes::new(false, 64 << 20);
        for _ in 0..60 { let k = r.below(n) as f64; let t = (k + 0.4) / f; l.ask(&[Want { clip: "a".into(), path: p.clone(), t, mode: Mode::Still, off: 0.0, only: None }, from_copy(&j, &m, t)]); let (a, b) = (number(&l.wait("a", Duration::from_secs(9)).unwrap()), number(&l.wait("b", Duration::from_secs(9)).unwrap())); assert_eq!((a, b), (k as u32, k as u32), "{p:?} at {t}"); }
    }
    // Quick files are left alone; clearing really deletes.
    assert_eq!(wait(&j, &media(&make("g30.mp4", &["-f", "lavfi", "-i", &bars("640x360", 30, 12), "-c:v", "libx264", "-g", "30"]))), Copy::No);
    assert_eq!(j.cache_size().1, 2); std::fs::write(d.join("mine.txt"), "x").unwrap(); j.clear_copies(); assert_eq!(j.cache_size(), (1, 0), "only its own files");
}
#[test]
fn strips_and_waves_arrive() {
    let (j, _) = jobs("cache2");
    let m = media(&make("av.mp4", &["-f", "lavfi", "-i", "color=c=red:s=64x36:r=25:d=6", "-f", "lavfi", "-i", "anoisesrc=a=0.1:d=6:r=48000:seed=1", "-c:v", "libx264", "-c:a", "aac", "-b:a", "256k"]));
    let t = Instant::now();
    loop { let (s, w) = (j.strip(&m), j.wave(&m)); if s.as_ref().is_some_and(|s| !s.frames.is_empty()) && w.is_some() { let s = s.unwrap(); assert!(s.frames[0].1[0] > 200 && s.frames[0].1[1] < 60); break; } assert!(t.elapsed() < Duration::from_secs(20)); std::thread::sleep(Duration::from_millis(20)); }
}
/// Phones store upright video lying down, with a note to turn it; screen
/// recorders write a frame only when something changes.
#[test]
fn copies_of_turned_and_uneven_videos_match() {
    let (j, _) = jobs("cache3");
    let plain = make("tall0.mp4", &["-f", "lavfi", "-i", "testsrc2=s=1920x1080:r=30:d=9", "-c:v", "libx264", "-preset", "ultrafast", "-g", "300"]);
    for turn in ["90", "180", "270"] {
        let p = make(&format!("turned{turn}.mp4"), &["-display_rotation", turn, "-i", plain.to_str().unwrap(), "-c", "copy"]);
        let m = media(&p); assert_eq!(m.width > m.height, turn == "180", "{}x{}", m.width, m.height);
        assert_eq!(wait(&j, &m), Copy::Ready, "turned {turn}");
        let i = probe(&j.copy_at(&m, 0.0).unwrap().0).unwrap(); assert!((i.width as f64 / i.height as f64 - m.width as f64 / m.height as f64).abs() < 0.01, "turned {turn}: {}x{}", i.width, i.height);
        let mut l = Lanes::new(false, 64 << 20);
        for t in [0.0, 3.35, 8.9] {
            l.ask(&[Want { clip: "a".into(), path: p.clone(), t, mode: Mode::Still, off: 0.0, only: None }, from_copy(&j, &m, t)]);
            let (a, b) = (l.wait("a", Duration::from_secs(20)).unwrap().thumbnail(96).unwrap(), l.wait("b", Duration::from_secs(20)).unwrap().thumbnail(96).unwrap());
            assert_eq!((a.0, a.1), (b.0, b.1)); let d = a.2.iter().zip(&b.2).map(|(x, y)| x.abs_diff(*y) as u64).sum::<u64>() as f64 / a.2.len() as f64;
            // The same picture on its head must not pass: that is the control.
            let head = a.2.iter().zip(b.2.chunks(4).rev().flatten()).map(|(x, y)| x.abs_diff(*y) as u64).sum::<u64>() as f64 / a.2.len() as f64;
            assert!(d < 6.0 && head > 20.0, "turned {turn} at {t}: {d:.1} apart, control {head:.1}");
        }
    }
    let u = make("uneven.mkv", &["-f", "lavfi", "-i", &format!("{},select='not(mod(n\\,7))+not(mod(n\\,11))+eq(n\\,1)'", bars("1920x1080", 30, 14)), "-fps_mode", "vfr", "-c:v", "libx264", "-preset", "veryfast", "-g", "600", "-bf", "2"]);
    let um = media(&u); assert_eq!(wait(&j, &um), Copy::Ready);
    let mut l = Lanes::new(false, 64 << 20); let mut r = Rng(4);
    for _ in 0..60 {
        // Frames 0, 1, 7, 11, 14, 21, 22 …: each stays until the next one.
        let k = r.below(415) as u32; let t = (k as f64 + 0.4) / 30.0; let want = (0..=k).rev().find(|n| n % 7 == 0 || n % 11 == 0 || *n == 1).unwrap();
        l.ask(&[Want { clip: "a".into(), path: u.clone(), t, mode: Mode::Still, off: 0.0, only: None }, from_copy(&j, &um, t)]);
        let (a, b) = (number(&l.wait("a", Duration::from_secs(20)).unwrap()), number(&l.wait("b", Duration::from_secs(20)).unwrap()));
        assert_eq!((a, b), (want, want), "at {t:.3}");
    }
}

/// The piece where somebody is working comes first, the seams between pieces
/// show the right picture, and what exists already is found again.
#[test]
fn pieces_start_where_the_work_is() {
    let (j, d) = jobs("cache4");
    let p = make("pieces47.mp4", &["-f", "lavfi", "-i", &bars("1280x720", 30, 47), "-c:v", "libx264", "-preset", "ultrafast", "-g", "250", "-bf", "2"]); let m = media(&p);
    let t = Instant::now(); while j.copy_at(&m, 33.0).is_none() { assert!(t.elapsed() < Duration::from_secs(30)); std::thread::sleep(Duration::from_millis(2)); }
    assert_eq!(j.copy_at(&m, 33.0).unwrap().1, 30.0); assert!(j.copy_at(&m, 5.0).is_none(), "the beginning was made first"); assert!(matches!(j.copy(&m, true), Copy::Building(x) if x < 0.5));
    assert_eq!(wait(&j, &m), Copy::Ready); assert_eq!(std::fs::read_dir(&d).unwrap().count(), 5); assert_eq!(j.cache_size().1, 1, "one video, however many pieces");
    let mut l = Lanes::new(false, 64 << 20);
    for k in [0u32, 1, 298, 299, 300, 301, 599, 600, 601, 899, 900, 1199, 1200, 1201, 1409] { for e in [0.02, 0.5, 0.9] {
        let t = (k as f64 + e) / 30.0; l.ask(&[from_copy(&j, &m, t)]); let f = l.wait("b", Duration::from_secs(9)).unwrap(); assert_eq!(number(&f), k, "at {t:.4}");
        assert!((l.current("b").0.unwrap().pts - k as f64 / 30.0).abs() < 0.002, "time of picture {k}");
    } }
    // Playing across a seam misses nothing.
    let mut last = 296; for k in 296..310 { let t = (k as f64 + 0.5) / 30.0; l.ask(&[Want { mode: Mode::Forward, ..from_copy(&j, &m, t) }]); let n = number(&l.wait("b", Duration::from_secs(9)).unwrap()); assert!(n == k && n - last <= 1); last = n; }
    drop(j); let j = Jobs::new(d.clone(), Some("/nowhere/ffmpeg".into()), || {}); let t = Instant::now(); while j.copy(&m, true) != Copy::Ready { assert!(t.elapsed() < Duration::from_secs(5), "made again"); std::thread::sleep(Duration::from_millis(5)); }
    // Work that has been told to wait does.
    let (j, d) = jobs("cache5"); for _ in 0..40 { j.watching(500); j.copy_at(&m, 0.0); std::thread::sleep(Duration::from_millis(25)); } assert_eq!(std::fs::read_dir(&d).map(|d| d.count()).unwrap_or(0), 0, "worked while somebody was watching");
}

/// Whatever reads the video - the original, a copy, one handing over to the other,
/// a computer that cannot keep up - a picture that claims to be right IS right.
/// (Once a lane that nobody asked any more still said so: the picture stood still
/// while the sound ran on.)
#[test]
fn a_picture_that_claims_to_be_right_is_right() {
    use kf_engine::{gpu::Compositor, preview::*};
    let (j, _) = jobs("cache6");
    let f = make("claims.mp4", &["-f", "lavfi", "-i", &bars("1280x720", 30, 32), "-c:v", "libx264", "-preset", "ultrafast", "-g", "250", "-bf", "2"]); let m = media(&f);
    let mut p = Project::default(); p.media.push(m.clone().into());
    for (k, i) in [(0, 0.0), (1, 17.0), (2, 8.5), (3, 26.0)] { let id = p.add_media("m", None, None).unwrap(); let c = p.clip_mut(&id).unwrap(); c.in_point = i; c.duration = 2.5; c.start = k as f64 * 2.5; }
    p.check().unwrap(); assert_eq!(wait(&j, &m), Copy::Ready);
    let mut v = Preview::new(Compositor::headless().unwrap(), false, || {}); let none = Default::default(); let mut n = 0; let mut r = Rng(3); let mut from_exact = 0;
    let look = |v: &Preview, n: &mut u32| for s in &v.seen { if s.exact { *n += 1; assert!(s.pts <= s.at + 0.003 && s.at < s.pts + s.dur + 0.003, "{s:?}"); } };
    for round in 0..9 {
        let t0 = r.below(900) as f64 / 100.0; let t = Instant::now();
        while !v.update(&p, t0, Motion::Still, 160, 90, Some(&j), &none).exact { look(&v, &mut n); assert!(t.elapsed() < Duration::from_secs(20)); std::thread::sleep(Duration::from_millis(3)); }
        look(&v, &mut n);
        let c = Instant::now(); while c.elapsed().as_secs_f64() < 0.9 {
            // Now and then the computer turns out too slow, and recovers.
            v.weak = match round % 3 { 0 => false, 1 => true, _ => (c.elapsed().as_millis() / 200) % 2 == 1 };
            if v.update(&p, (t0 + c.elapsed().as_secs_f64()).min(9.9), Motion::Play, 160, 90, Some(&j), &none).exact { from_exact += 1; } look(&v, &mut n); std::thread::sleep(Duration::from_millis(4));
        }
    }
    assert!(n > 300 && from_exact > 200, "{n} {from_exact}");
}
/// The promise: while sound is heard, the picture is that of the same moment.
/// Clicking about in a video that is slow to jump in, without a copy, across cuts,
/// while other programs take the processor away - it may wait, never drift.
#[test]
fn sound_never_runs_without_its_picture() {
    use kf_engine::{gpu::Compositor, player::Player, preview::*, sync::*}; use std::sync::{atomic::{AtomicBool, Ordering}, Arc};
    let (j, _) = jobs("cache7");
    let f = make("claims.mp4", &["-f", "lavfi", "-i", &bars("1280x720", 30, 32), "-c:v", "libx264", "-preset", "ultrafast", "-g", "250", "-bf", "2"]); let m = media(&f);
    let mut p = Project::default(); p.media.push(m.clone().into());
    for (k, i) in [(0, 0.0), (1, 17.0), (2, 8.5), (3, 26.0)] { let id = p.add_media("m", None, None).unwrap(); let c = p.clip_mut(&id).unwrap(); c.in_point = i; c.duration = 2.5; c.start = k as f64 * 2.5; }
    p.check().unwrap(); let p = Arc::new(p); let none = Default::default();
    let stop = Arc::new(AtomicBool::new(false));
    let hogs: Vec<_> = (0..3).map(|n| { let s = stop.clone(); std::thread::spawn(move || { let mut r = Rng(n + 5); while !s.load(Ordering::Relaxed) { let t = Instant::now(); let d = Duration::from_millis(50 + r.below(400) as u64); while t.elapsed() < d { std::hint::spin_loop(); } std::thread::sleep(Duration::from_millis(100 + r.below(600) as u64)); } }) }).collect();
    let mut v = Preview::new(Compositor::headless().unwrap(), false, || {}); let mut pl = Player::new(false); let mut s = Sync::default(); let mut r = Rng(12);
    let (mut looks, mut off, mut twice, mut step, mut moved) = (0, 0, 0, 0f64, 0.0);
    for round in 0..12 {
        let copies = (round % 3 == 2).then_some(&j); let t = r.below(700) as f64 / 100.0;
        // Every other time without a pause: a click while it plays.
        if round % 2 == 0 { pl.pause(); for _ in 0..10 { v.update(&p, t, Motion::Still, 160, 90, copies, &none); std::thread::sleep(Duration::from_millis(5)); } }
        pl.cue(p.clone(), t); s.cue(); let c = Instant::now(); let (mut last, mut was) = (t, false);
        while c.elapsed().as_secs_f64() < 2.0 {
            let now = pl.time().min(9.9); let heard = !pl.held() && now > last; let x = v.update(&p, now, Motion::Play, 160, 90, copies, &none);
            if heard { looks += 1; moved += now - last; assert!(!v.seen.is_empty()); step = step.max(now - last);
                let bad = v.seen.iter().any(|q| (q.at - q.pts - q.dur).max(q.pts - q.at) > SLACK); off += bad as u32; twice += (bad && was) as u32; was = bad; }
            last = now; s.step(&x, &pl); v.cushion = s.cushion; std::thread::sleep(Duration::from_millis(4));
        }
    }
    stop.store(true, Ordering::Relaxed); for h in hogs { h.join().unwrap(); }
    assert!(looks > 300 && moved > 6.0, "hardly played: {looks} looks, {moved:.1} s");
    // A look that finds the picture behind stops the sound at once: no second one does.
    assert!(twice == 0, "the sound ran on without its picture ({twice} of {looks} looks)");
    assert!(off <= 4, "had to stop {off} times in {moved:.0} s: started too early");
    // And if the window itself hangs, sound does not run away from it.
    assert!(step < LEASH + 0.05, "{step:.2} s of sound between two looks");
}
