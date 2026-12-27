//! Slow work done beside the editor: waveforms, the pictures on timeline clips,
//! and smooth-preview copies. One small pool, newest wishes first.
use crate::export::command;
use crate::ff::{Matrix, Scaler, Transfer, VideoReader};
use crate::mix::{waveform, Waveform};
use crate::stills;
use kf_core::{Media, MediaKind};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

/// Small pictures through a video, evenly spaced.
pub struct Strip { pub every: f64, pub w: u32, pub h: u32, /** (time shown, RGBA) */ pub frames: Vec<(f64, Vec<u8>)> }
pub const STRIP_H: u32 = 54;

#[derive(Clone, Debug, PartialEq)]
pub enum Copy { Waiting, /** this much of it is there and in use */ Building(f32), Ready, /** the original is quick enough, or cannot be copied */ No }
/// Copies are made in pieces this long (seconds of the video), first where the
/// person is working: a jump there is quick after a second or two, not only
/// once a whole film has been gone through.
pub const PIECE: f64 = 10.0;
/// The short side of a copy, in pixels.
pub const COPY_SIZE: f64 = 720.0;
#[derive(Clone, Copy, PartialEq)] enum Bit { Missing, There, /** nothing to be had there */ Dead }
/// What is known about the copy of one video.
struct Vid { m: Media, key: String, bits: Vec<Bit>, /** a copy in one file, from before 5.4 */ whole: Option<PathBuf>, known: bool, no: bool, focus: f64, asked: u64, fails: u32 }
impl Vid {
    fn state(&self) -> Copy {
        if !self.known { return Copy::Waiting; } if self.whole.is_some() { return Copy::Ready; } if self.no { return Copy::No; }
        let n = self.bits.iter().filter(|b| **b != Bit::Missing).count();
        if n == self.bits.len() { Copy::Ready } else { Copy::Building(n as f32 / self.bits.len() as f32) }
    }
    /// The missing piece worth most: here, then onwards, then back.
    fn next(&self) -> Option<usize> {
        if !self.known || self.no || self.whole.is_some() { return None; }
        let f = (self.focus / PIECE) as usize;
        (0..self.bits.len()).filter(|k| self.bits[*k] == Bit::Missing).min_by_key(|k| if *k >= f { *k - f } else { (f - *k) * 2 + 1 })
    }
}
/// A reader that stands where the next piece begins.
struct Carry { path: PathBuf, k: usize, r: VideoReader, last: crate::ff::Frame, next: crate::ff::Frame }

type Work = Box<dyn FnOnce(&Inner) + Send>;
struct Inner { q: Mutex<(Vec<(u8, Work)>, bool)>, cv: Condvar, waves: Mutex<HashMap<PathBuf, Option<Arc<Waveform>>>>, strips: Mutex<HashMap<PathBuf, Arc<Strip>>>, copies: Mutex<HashMap<PathBuf, Vid>>, /** a piece is being made or about to be */ making: AtomicBool, carry: Mutex<Option<Carry>>, stop_copies: AtomicBool, quiet: AtomicBool, /** somebody is watching: until when (ms since `born`) */ watched: AtomicU64, born: std::time::Instant, dir: PathBuf, ffmpeg: Option<PathBuf>, wake: Box<dyn Fn() + Send + Sync> }

impl Inner {
    /// Lets playing and dragging have the computer. True = stop altogether.
    fn yield_(&self) -> bool {
        loop {
            if self.q.lock().unwrap().1 { return true; }
            if self.born.elapsed().as_millis() as u64 >= self.watched.load(Ordering::Relaxed) || self.quiet.load(Ordering::Relaxed) { return false; }
            std::thread::sleep(Duration::from_millis(60));
        }
    }
}
/// Everything here can wait: the system serves the window and the sound first.
fn step_back() {
    #[cfg(windows)]
    unsafe { use windows_sys::Win32::System::Threading::*; SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL); }
    #[cfg(target_os = "linux")]
    unsafe { libc::setpriority(libc::PRIO_PROCESS, 0, 10); }
}

pub struct Jobs(Arc<Inner>);
const MAX_CACHE: u64 = 8 << 30;

impl Jobs {
    /// `wake` is called whenever something new can be shown.
    pub fn new(dir: PathBuf, ffmpeg: Option<PathBuf>, wake: impl Fn() + Send + Sync + 'static) -> Jobs {
        let i = Arc::new(Inner { q: Mutex::new((vec![], false)), cv: Condvar::new(), waves: Default::default(), strips: Default::default(), copies: Default::default(), making: AtomicBool::new(false), carry: Default::default(), stop_copies: AtomicBool::new(false), quiet: AtomicBool::new(false), watched: AtomicU64::new(0), born: std::time::Instant::now(), dir, ffmpeg, wake: Box::new(wake) });
        // Two on a small computer; a big one fills thirty imported clips sooner.
        let workers = (std::thread::available_parallelism().map_or(4, |n| n.get()) / 2).clamp(2, 4);
        for n in 0..workers {
            let i = i.clone();
            // Only the first worker takes copies, so waveforms never wait for one.
            let _ = std::thread::Builder::new().name("kf-jobs".into()).spawn(move || { step_back(); loop {
                let w = { let mut q = i.q.lock().unwrap(); loop { if q.1 { return; } let pick = q.0.iter().enumerate().filter(|(_, w)| n == 0 || w.0 > 0).max_by_key(|(k, w)| (w.0, *k)).map(|x| x.0); if let Some(k) = pick { break q.0.remove(k).1; } q = i.cv.wait(q).unwrap(); } };
                w(&i);
            } });
        }
        Jobs(i)
    }
    fn add(&self, rank: u8, w: Work) { self.0.q.lock().unwrap().0.push((rank, w)); self.0.cv.notify_all(); }
    /// Peaks of a file, asked for the first time they are needed.
    pub fn wave(&self, m: &Media) -> Option<Arc<Waveform>> {
        if !m.has_audio { return None; }
        let mut g = self.0.waves.lock().unwrap();
        if let Some(w) = g.get(&m.path) { return w.clone(); }
        g.insert(m.path.clone(), None); drop(g);
        let (p, d) = (m.path.clone(), m.duration);
        self.add(2, Box::new(move |i| {
            let keep = keep_at(i, &p, d, "wave");
            let w = keep.as_deref().and_then(load_wave).or_else(|| { let w = waveform(&p, d, &|| i.yield_()).ok()?; if let Some(f) = &keep { let _ = kf_core::safety::atomic_write(f, &save_wave(&w)); } Some(w) });
            if let Some(w) = w { i.waves.lock().unwrap().insert(p, Some(Arc::new(w))); (i.wake)(); }
        }));
        None
    }
    pub fn strip(&self, m: &Media) -> Option<Arc<Strip>> {
        if m.kind == MediaKind::Audio { return None; }
        let mut g = self.0.strips.lock().unwrap();
        if let Some(s) = g.get(&m.path) { return Some(s.clone()); }
        g.insert(m.path.clone(), Arc::new(Strip { every: 1.0, w: 0, h: 0, frames: vec![] })); drop(g);
        let (p, d, k) = (m.path.clone(), m.duration, m.kind);
        self.add(3, Box::new(move |i| {
            let set = |s: Strip| { i.strips.lock().unwrap().insert(p.clone(), Arc::new(s)); (i.wake)(); };
            if k == MediaKind::Image {
                if let Ok(s) = stills::load(&p, 256) { set(Strip { every: 1e9, w: s.w, h: s.h, frames: vec![(0.0, s.px)] }); }
            } else {
                let keep = keep_at(i, &p, d, "strip");
                if let Some(s) = keep.as_deref().and_then(load_strip) { set(s); return; }
                if let (Ok(Some(s)), Some(f)) = (strip(&p, d, &|s| set(s), &|| i.yield_()), &keep) { let _ = kf_core::safety::atomic_write(f, &save_strip(&s)); }
            }
        }));
        None
    }
    /// The state of a video's smooth-preview copy; asks for one if it would help.
    pub fn copy(&self, m: &Media, wanted: bool) -> Copy {
        if m.kind != MediaKind::Video { return Copy::No; }
        if let Some(v) = self.0.copies.lock().unwrap().get(&m.path) { return v.state(); }
        if wanted { self.copy_at(m, 0.0); }
        if wanted && self.0.ffmpeg.is_some() { Copy::Waiting } else { Copy::No }
    }
    /// The piece of the copy that shows second `t` of the video: its file and the
    /// second it starts at. Pieces near the last `t` asked for are made first.
    pub fn copy_at(&self, m: &Media, t: f64) -> Option<(PathBuf, f64)> {
        if m.kind != MediaKind::Video || self.0.ffmpeg.is_none() { return None; }
        let i = &self.0; let mut g = i.copies.lock().unwrap(); let now = i.born.elapsed().as_millis() as u64;
        if let Some(v) = g.get_mut(&m.path) {
            v.focus = t; v.asked = now;
            if let Some(w) = &v.whole { return Some((w.clone(), 0.0)); }
            // The same small tolerance as when a picture is chosen.
            let k = ((t + 0.0015) / PIECE) as usize;
            return (v.bits.get(k) == Some(&Bit::There)).then(|| (i.dir.join(piece(&v.key, k)), k as f64 * PIECE));
        }
        g.insert(m.path.clone(), Vid { m: m.clone(), key: String::new(), bits: vec![], whole: None, known: false, no: false, focus: t, asked: now, fails: 0 });
        drop(g);
        let m = m.clone();
        self.add(1, Box::new(move |i| { survey(i, &m); build_next(i); (i.wake)(); }));
        None
    }
    pub fn building(&self) -> Option<(usize, f32)> {
        let g = self.0.copies.lock().unwrap(); let (mut n, mut sum) = (0, 0.0);
        for v in g.values() { match v.state() { Copy::Waiting => n += 1, Copy::Building(p) => { n += 1; sum += p; } _ => {} } }
        (n > 0).then(|| (n, sum / n as f32))
    }
    /// Called while a video plays, the playhead moves or a picture is awaited:
    /// running work waits until `ms` after.
    pub fn watching(&self, ms: u64) { self.0.watched.fetch_max(self.0.born.elapsed().as_millis() as u64 + ms, Ordering::Relaxed); }
    /// While exporting: running copy builds stop and wait.
    pub fn quiet(&self, on: bool) { self.0.quiet.store(on, Ordering::Relaxed); }
    pub fn cache_size(&self) -> (u64, usize) { let mut s = (0, 0); let mut seen = std::collections::HashSet::new(); if let Ok(d) = std::fs::read_dir(&self.0.dir) { for e in d.flatten() { if let Ok(m) = e.metadata() { if m.is_file() { s.0 += m.len(); let n = e.file_name().to_string_lossy().into_owned(); if n.ends_with(".mp4") && is_copy_name(&n) && !seen.contains(&n[..40]) { seen.insert(n[..40].to_owned()); s.1 += 1; } } } } } s }
    /// No copies wanted: the one in the making stops. What lies on disk stays.
    pub fn stop_copies(&self) { self.0.stop_copies.store(true, Ordering::Relaxed); self.0.copies.lock().unwrap().clear(); *self.0.carry.lock().unwrap() = None; }
    /// Forgets and deletes every copy. The caller must have let go of the files.
    pub fn clear_copies(&self) {
        self.stop_copies();
        if let Ok(d) = std::fs::read_dir(&self.0.dir) { for e in d.flatten() { if is_copy_name(&e.file_name().to_string_lossy()) { let _ = std::fs::remove_file(e.path()); } } }
    }
    /// Files that left the project: their waveforms, filmstrips and half-made
    /// copies go too. What lies on disk stays, so bringing one back is quick.
    pub fn keep_only(&self, keep: &std::collections::HashSet<&Path>) {
        let i = &self.0;
        i.waves.lock().unwrap().retain(|p, _| keep.contains(p.as_path())); i.strips.lock().unwrap().retain(|p, _| keep.contains(p.as_path())); i.copies.lock().unwrap().retain(|p, _| keep.contains(p.as_path()));
        let mut c = i.carry.lock().unwrap(); if c.as_ref().is_some_and(|c| !keep.contains(c.path.as_path())) { *c = None; }
    }
    pub fn forget(&self, path: &Path) { self.0.waves.lock().unwrap().remove(path); self.0.strips.lock().unwrap().remove(path); self.0.copies.lock().unwrap().remove(path); }
}
impl Drop for Jobs { fn drop(&mut self) { self.0.q.lock().unwrap().1 = true; self.0.cv.notify_all(); } }

fn is_copy_name(n: &str) -> bool { let s = n.trim_start_matches('.').split('.').next().unwrap_or(""); s.len() == 40 && s.bytes().all(|b| b.is_ascii_hexdigit()) }

/// The name under which something made from this very file is kept.
fn key_of(p: &Path) -> Option<String> {
    let meta = std::fs::metadata(p).ok()?;
    let stamp = meta.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_millis()).unwrap_or(0);
    Some(Sha256::digest(format!("2|{}|{}|{stamp}", p.display(), meta.len())).iter().take(20).map(|b| format!("{b:02x}")).collect())
}
/// Waveforms and filmstrips of long files are kept, so that a project opens at once.
fn keep_at(i: &Inner, p: &Path, dur: f64, ext: &str) -> Option<PathBuf> { if dur < 60.0 { return None; } let k = key_of(p)?; std::fs::create_dir_all(&i.dir).ok()?; Some(i.dir.join(format!("{k}.{ext}"))) }
fn kept(f: &Path, magic: &[u8; 4]) -> Option<Vec<u8>> { let v = kf_core::safety::read_limited(f, 64 << 20).ok()?; (v.len() > 16 && &v[..4] == magic).then_some(v) }
fn save_wave(w: &Waveform) -> Vec<u8> { let mut v = b"KFW1\0\0\0\0".to_vec(); v.extend(w.per_second.to_le_bytes()); v.extend(&w.peaks); v }
fn load_wave(f: &Path) -> Option<Waveform> { let v = kept(f, b"KFW1")?; let r = f64::from_le_bytes(v[8..16].try_into().ok()?); (r == crate::mix::WAVE_RATE as f64).then(|| Waveform { per_second: r, peaks: v[16..].to_vec() }) }
fn save_strip(s: &Strip) -> Vec<u8> { let mut v = b"KFS1".to_vec(); for x in [s.w, s.h, s.frames.len() as u32] { v.extend(x.to_le_bytes()); } v.extend(s.every.to_le_bytes()); for (t, px) in &s.frames { v.extend(t.to_le_bytes()); v.extend(px); } v }
fn load_strip(f: &Path) -> Option<Strip> {
    let v = kept(f, b"KFS1")?;
    let n = |o: usize| u32::from_le_bytes(v[o..o + 4].try_into().unwrap());
    let (w, h, c) = (n(4), n(8), n(12) as usize);
    if w == 0 || h == 0 || w > 4096 || h > 4096 || c == 0 || c > 160 { return None; }
    let one = 8 + (w * h * 4) as usize;
    if v.len() != 24 + one * c { return None; }
    let d = |o: usize| f64::from_le_bytes(v[o..o + 8].try_into().unwrap());
    let frames: Vec<_> = v[24..].chunks_exact(one).map(|c| (f64::from_le_bytes(c[..8].try_into().unwrap()), c[8..].to_vec())).collect();
    (d(16).is_finite() && d(16) > 0.0 && frames.iter().all(|f| f.0.is_finite()) && frames.windows(2).all(|p| p[0].0 <= p[1].0)).then_some(Strip { every: d(16), w, h, frames })
}

fn strip(p: &Path, dur: f64, set: &dyn Fn(Strip), stop: &dyn Fn() -> bool) -> Result<Option<Strip>, String> {
    let n = (dur / 2.0).ceil().clamp(1.0, 160.0);
    let every = dur / n;
    let mut r = VideoReader::open(p, false, 1)?;
    r.keys_only(); r.rough();
    let mut out: Vec<(f64, Vec<u8>)> = vec![]; let (mut w, mut h) = (0, 0);
    // Coarse first, then the gaps: a long film fills in evenly.
    let n = n as usize;
    let mut order: Vec<usize> = vec![]; let mut step = n.next_power_of_two();
    while step >= 1 { let mut i = 0; while i < n { if !order.contains(&i) { order.push(i); } i += step; } step /= 2; }
    let mut shown = 4;
    for (k, i) in order.iter().enumerate() {
        if stop() { return Ok(None); }
        let t = (*i as f64 + if *i == 0 { 0.1 } else { 0.0 }) * every;
        if r.seek(t).is_err() { continue; }
        // The first picture is often black: a later one speaks for the clip.
        if let Ok(Some(f)) = r.next() { if let Ok((a, b, px)) = f.thumbnail(STRIP_H * f.w.max(f.h) / f.h.min(f.w).max(1)) { if w == 0 { (w, h) = (a, b); } if (a, b) == (w, h) { out.push((*i as f64 * every, px)); } } }
        if k + 1 == shown || k + 1 == n { shown *= 3; let mut v = out.clone(); v.sort_by(|a, b| a.0.total_cmp(&b.0)); set(Strip { every, w, h, frames: v }); }
    }
    out.sort_by(|a, b| a.0.total_cmp(&b.0));
    Ok((!out.is_empty()).then_some(Strip { every, w, h, frames: out }))
}

/// Worth a copy: a jump decodes from the last key frame, and here that is slow.
fn slow_to_seek(m: &Media) -> bool {
    let Ok(r) = VideoReader::open(&m.path, false, 1) else { return false };
    let mut gaps: Vec<f64> = vec![];
    for i in 1..12 { let t = m.duration * i as f64 / 12.0; if let Some(k) = r.key_before(t) { gaps.push(t - k); } }
    // The average distance to a key frame is half the gap between them.
    let gap = if gaps.is_empty() { 2.0 } else { gaps.iter().sum::<f64>() / gaps.len() as f64 * 2.0 };
    // From the file, not the project: those of Kutforge 4 do not say.
    let (w, h) = if m.width > 0 && m.height > 0 { (m.width, m.height) } else { r.size() };
    let px = w as f64 * h as f64;
    gap * (1.0 / r.frame_dur()).clamp(1.0, 240.0) * px / (1920.0 * 1080.0) >= 30.0f64.max(crate::ff::capacity() * 0.1) && px <= 140e6 && m.duration <= 6.0 * 3600.0
}
fn piece(key: &str, k: usize) -> String { format!("{key}.{k:05}.mp4") }
/// Finds out whether a video needs a copy and which pieces exist already.
fn survey(i: &Inner, m: &Media) {
    let key = key_of(&m.path).unwrap_or_default();
    let touch = |f: &Path| { let _ = std::fs::File::options().append(true).open(f).and_then(|f| f.set_modified(std::time::SystemTime::now())); };
    let whole = Some(i.dir.join(format!("{key}.mp4"))).filter(|f| f.is_file()); if let Some(w) = &whole { touch(w); }
    let no = key.is_empty() || whole.is_none() && !slow_to_seek(m);
    let mut bits = vec![Bit::Missing; ((m.duration / PIECE).ceil() as usize).max(1)];
    if !no && whole.is_none() { for (k, b) in bits.iter_mut().enumerate() { let f = i.dir.join(piece(&key, k)); if f.is_file() { touch(&f); *b = Bit::There; } } }
    if let Some(v) = i.copies.lock().unwrap().get_mut(&m.path) { v.key = key; v.whole = whole; v.no = no; v.bits = bits; v.known = true; }
}
/// Queues the next piece, if there is one to make and none is under way.
fn build_next(i: &Inner) {
    if !i.copies.lock().unwrap().values().any(|v| v.next().is_some()) { *i.carry.lock().unwrap() = None; return; }
    if i.making.swap(true, Ordering::AcqRel) { return; }
    i.q.lock().unwrap().0.push((0, Box::new(|i: &Inner| {
        // An export has the machine to itself.
        while i.quiet.load(Ordering::Relaxed) { if i.q.lock().unwrap().1 { return; } std::thread::sleep(Duration::from_millis(200)); }
        if i.yield_() { return; }
        // Only now: where the person is by this time counts.
        let pick = i.copies.lock().unwrap().values().filter_map(|v| v.next().map(|k| (v.asked, k, v.m.clone(), v.key.clone()))).max_by_key(|x| x.0);
        if let Some((_, k, m, key)) = pick {
            let r = build_piece(i, &m, &key, k);
            if let Some(v) = i.copies.lock().unwrap().get_mut(&m.path).filter(|v| v.key == key) { match r {
                Some(true) => v.bits[k] = Bit::There,
                Some(false) => { v.bits[k] = Bit::Dead; v.fails += 1; if v.fails > 3 && !v.bits.contains(&Bit::There) { v.no = true; } }
                None => {}
            } }
            (i.wake)();
        }
        i.making.store(false, Ordering::Release);
        build_next(i);
    })));
    i.cv.notify_all();
}
/// `Some(true)`: it is there. `Some(false)`: cannot be made. `None`: told to stop.
fn build_piece(i: &Inner, m: &Media, key: &str, k: usize) -> Option<bool> {
    if std::fs::create_dir_all(&i.dir).is_err() { return Some(false); }
    // Room: what was used longest ago goes first, but nothing of the videos in use.
    let mine: Vec<String> = i.copies.lock().unwrap().values().map(|v| v.key.clone()).filter(|k| k.len() == 40).collect();
    let mut all: Vec<_> = std::fs::read_dir(&i.dir).ok()?.flatten().filter(|e| is_copy_name(&e.file_name().to_string_lossy())).filter_map(|e| { let m = e.metadata().ok()?; Some((m.modified().ok()?, m.len(), e.path())) }).collect();
    all.sort();
    let mut sum: u64 = all.iter().map(|x| x.1).sum();
    for (_, n, p) in &all { if sum <= MAX_CACHE { break; } if mine.iter().any(|k| p.file_name().is_some_and(|f| f.to_string_lossy().starts_with(k.as_str()))) { continue; } if std::fs::remove_file(p).is_ok() { sum -= n; } }
    if sum > MAX_CACHE { return Some(false); }
    let part = i.dir.join(format!(".{key}.{}.part", kf_core::new_id()));
    let n = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4);
    i.stop_copies.store(false, Ordering::Relaxed);
    let done = encode_piece(i, m, k, &part, &(n * 3 / 4).clamp(1, 12).to_string());
    match done {
        Ok(true) if std::fs::rename(&part, i.dir.join(piece(key, k))).is_ok() => Some(true),
        Ok(false) => { let _ = std::fs::remove_file(&part); None }
        _ => { let _ = std::fs::remove_file(&part); Some(false) }
    }
}
/// Kutforge reads the video itself and hands bare pictures to ffmpeg. That
/// program never sees the file: it is larger and older than the libraries here,
/// and a video from a stranger could aim at any of its hundreds of readers.
/// `Ok(false)`: told to stop.
fn encode_piece(i: &Inner, m: &Media, nth: usize, part: &Path, threads: &str) -> Result<bool, String> {
    use std::io::Write;
    let (from, to) = (nth as f64 * PIECE, (nth + 1) as f64 * PIECE);
    // Straight on from the piece before, or a jump to the picture on screen at `from`.
    let carry = i.carry.lock().unwrap().take().filter(|c| c.path == m.path && c.k == nth);
    let (mut r, mut f, mut then) = match carry {
        Some(c) if c.next.pts <= from + 0.0015 => (c.r, c.next, None),
        Some(c) => (c.r, c.last, Some(c.next)),
        None => { let mut r = VideoReader::open(&m.path, false, threads.parse().unwrap_or(2))?; if nth > 0 { r.seek(from)?; r.hurry_to(from); } let f = r.next()?.ok_or("empty")?; (r, f, None) }
    };
    if f.pts >= to { return Err("nothing there".into()); }
    if f.layout.is_none() { return Err("not a plain video".into()); }
    let k = (COPY_SIZE / f.w.min(f.h) as f64).min(1.0);
    let even = |v: u32| ((v as f64 * k / 2.0).round() as u32 * 2).max(2);
    let (w, h) = (even(f.w), even(f.h));
    let turned = f.turns % 2 == 1;
    let (ow, oh) = if turned { (h, w) } else { (w, h) };
    let (space, trc, prim) = (match f.matrix { Matrix::Bt601 => "smpte170m", Matrix::Bt709 => "bt709", Matrix::Bt2020 => "bt2020nc" }, match f.transfer { Transfer::Sdr => "bt709", Transfer::Pq => "smpte2084", Transfer::Hlg => "arib-std-b67" }, match f.matrix { Matrix::Bt601 => "smpte170m", Matrix::Bt709 => "bt709", Matrix::Bt2020 => "bt2020" });
    let range = if f.full_range { "pc" } else { "tv" };
    let (theirs, pipe) = crate::export::channel().map_err(|e| e.to_string())?;
    let mut c = command(i.ffmpeg.as_ref().ok_or("no encoder")?, true)
        .args(["-hide_banner", "-nostdin", "-v", "error", "-y", "-f", "matroska", "-color_range", range, "-i", "pipe:0", "-map", "0:v:0", "-c:v", "libx264", "-preset", "ultrafast", "-tune", "fastdecode", "-crf", "24", "-g", "6", "-keyint_min", "6", "-sc_threshold", "0", "-bf", "0", "-pix_fmt", "yuv420p",
            "-fps_mode", "passthrough", "-enc_time_base", "demux", "-copyts", "-colorspace", space, "-color_primaries", prim, "-color_trc", trc, "-color_range", range, "-threads", threads, "-movflags", "+faststart", "-map_metadata", "-1", "-f", "mp4"]).arg(part)
        .stdin(theirs).stdout(Stdio::null()).stderr(Stdio::null()).spawn().map_err(|e| e.to_string())?;
    let mut rest = None;
    // Reading on one thread, shrinking and handing over on another: both take
    // about as long, and neither waits for the other.
    let mut feed = || -> Result<bool, String> { std::thread::scope(|sc| {
        let (tx, rx) = std::sync::mpsc::sync_channel::<(u64, crate::ff::Frame)>(4);
        let pipe = &pipe;
        let sender = std::thread::Builder::new().name("kf-copy".into()).spawn_scoped(sc, move || -> Result<(), String> {
            step_back();
            let gone = |_: std::io::Error| "the encoder stopped".to_owned();
            let mut out = std::io::BufWriter::with_capacity(1 << 20, pipe);
            out.write_all(&bare_mkv(ow, oh)).map_err(gone)?;
            let (mut sc, mut a, mut b) = (Scaler::default(), vec![], vec![]);
            for (at, f) in rx {
                f.to_i420(&mut sc, w, h, &mut a)?;
                let px = if f.turns == 0 { &a } else { turn(&a, w as usize, h as usize, f.turns, &mut b); &b };
                out.write_all(&bare_block(at, px.len())).map_err(gone)?; out.write_all(px).map_err(gone)?;
            }
            out.flush().map_err(gone)
        }).map_err(|e| e.to_string())?;
        let mut read = || -> Result<bool, String> {
            let mut last = None::<u64>;
            loop {
                if i.yield_() || i.stop_copies.load(Ordering::Relaxed) || i.quiet.load(Ordering::Relaxed) { return Ok(false); }
                // The first picture starts at zero, or the copy's clock would start later than the file's.
                let us10 = if last.is_none() { 0 } else { ((f.pts - from).max(0.0) * 1e5).round() as u64 };
                if last.is_none_or(|l| us10 > l) {
                    // Refused: the other side stopped, and says why itself.
                    if tx.send((us10, f.clone())).is_err() { return Ok(true); }
                    last = Some(us10);
                }
                let n = match then.take() { Some(n) => Some(n), None => loop { match r.next()? { Some(n) if n.layout.is_none() => {} x => break x } } };
                match n { Some(n) if n.pts >= to - 1e-6 => { rest = Some(n); break; } Some(n) => f = n, None => break }
            }
            Ok(true)
        };
        let done = read();
        drop(tx);
        sender.join().map_err(|_| "the copy stopped".to_owned())?.and(done)
    }) };
    let fed = feed();
    drop(pipe);
    if !matches!(fed, Ok(true)) { let _ = c.kill(); }
    let ok = c.wait().map_err(|e| e.to_string())?.success();
    if let (Some(next), true) = (rest, ok) { *i.carry.lock().unwrap() = Some(Carry { path: m.path.clone(), k: nth + 1, r, last: f, next }); }
    match fed { Ok(true) if !ok => Err("the encoder failed".into()), x => x }
}
/// A quarter, half or three-quarter turn clockwise of a planar picture.
fn turn(src: &[u8], w: usize, h: usize, turns: u8, out: &mut Vec<u8>) {
    out.resize(src.len(), 0);
    let mut o = 0;
    for (pw, ph) in [(w, h), (w / 2, h / 2), (w / 2, h / 2)] {
        let (s, d) = (&src[o..o + pw * ph], &mut out[o..o + pw * ph]);
        match turns {
            1 => for (y, r) in d.chunks_exact_mut(ph).enumerate() { for (x, v) in r.iter_mut().enumerate() { *v = s[(ph - 1 - x) * pw + y]; } },
            2 => for (v, s) in d.iter_mut().zip(s.iter().rev()) { *v = *s; },
            _ => for (y, r) in d.chunks_exact_mut(ph).enumerate() { for (x, v) in r.iter_mut().enumerate() { *v = s[x * pw + pw - 1 - y]; } },
        }
        o += pw * ph;
    }
}
/// The smallest Matroska stream there is: bare pictures, each with its own time
/// (videos from phones and screen recorders do not tick evenly).
fn el(id: &[u8], body: &[u8]) -> Vec<u8> { let mut v = id.to_vec(); v.push(0x08); v.extend(&(body.len() as u64).to_be_bytes()[4..]); v.extend(body); v }
fn num(id: &[u8], n: u64) -> Vec<u8> { el(id, &n.to_be_bytes()) }
fn bare_mkv(w: u32, h: u32) -> Vec<u8> {
    let mut v = el(&[0x1A, 0x45, 0xDF, 0xA3], &[el(&[0x42, 0x82], b"matroska"), num(&[0x42, 0x87], 4), num(&[0x42, 0x85], 2)].concat());
    v.extend([0x18, 0x53, 0x80, 0x67, 0x01, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF]);
    v.extend(el(&[0x15, 0x49, 0xA9, 0x66], &[num(&[0x2A, 0xD7, 0xB1], 10_000), el(&[0x4D, 0x80], b"Kutforge"), el(&[0x57, 0x41], b"Kutforge")].concat()));
    let video = el(&[0xE0], &[num(&[0xB0], w as u64), num(&[0xBA], h as u64), el(&[0x2E, 0xB5, 0x24], b"I420")].concat());
    v.extend(el(&[0x16, 0x54, 0xAE, 0x6B], &el(&[0xAE], &[num(&[0xD7], 1), num(&[0x73, 0xC5], 1), num(&[0x83], 1), el(&[0x86], b"V_UNCOMPRESSED"), video].concat())));
    v
}
fn bare_block(at: u64, len: usize) -> Vec<u8> {
    let time = num(&[0xE7], at);
    let mut v = vec![0x1F, 0x43, 0xB6, 0x75, 0x08]; v.extend(&((time.len() + 6 + 4 + len) as u64).to_be_bytes()[4..]);
    v.extend(time); v.extend([0xA3, 0x08]); v.extend(&((4 + len) as u64).to_be_bytes()[4..]); v.extend([0x81, 0, 0, 0x80]);
    v
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn damaged_cache_files_are_ignored() {
        let f = std::env::temp_dir().join(format!("kf-cache-{}", std::process::id()));
        let s = save_strip(&Strip { every: 2.0, w: 4, h: 2, frames: vec![(0.0, vec![7; 32]), (2.0, vec![8; 32])] });
        let w = save_wave(&Waveform { per_second: crate::mix::WAVE_RATE as f64, peaks: vec![9; 50] });
        std::fs::write(&f, &s).unwrap(); assert_eq!(load_strip(&f).unwrap().frames.len(), 2);
        std::fs::write(&f, &w).unwrap(); assert_eq!(load_wave(&f).unwrap().peaks.len(), 50);
        let mut x = 88172645463325252u64; let mut r = |n: usize| { x ^= x << 13; x ^= x >> 7; x ^= x << 17; (x % n as u64) as usize };
        for n in 0..s.len() { std::fs::write(&f, &s[..n]).unwrap(); assert!(load_strip(&f).is_none()); }
        for n in 0..24 { std::fs::write(&f, &w[..n.min(16)]).unwrap(); assert!(load_wave(&f).is_none()); }
        for i in 0..8000 { let mut v = if i % 2 == 0 { s.clone() } else { w.clone() }; for _ in 0..1 + r(5) { let k = r(28); v[k] = [0, 255, 127, 128, 1][r(5)]; } std::fs::write(&f, v).unwrap(); if let Some(s) = load_strip(&f) { assert!(s.frames.iter().all(|f| f.1.len() == (s.w * s.h * 4) as usize)); } load_wave(&f); }
        let _ = std::fs::remove_file(f);
    }
}
