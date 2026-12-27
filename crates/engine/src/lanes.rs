//! Lanes: one decoding thread per clip on screen (or about to be). A lane keeps
//! a window of pictures around the moment it was asked for, so stepping, small
//! seeks and playing backwards come from memory, and it always works towards
//! the NEWEST request: dragging the playhead never queues up old seeks.
use crate::ff::{Frame, VideoReader};
use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode { /** paused: just the picture asked for */ Still, /** dragging: show something quickly */ Scrub, Forward, Backward }

/// When the graphics card reads videos.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hw { Never, Always, /** only those that are hard work for the processor */ Heavy, /** exporting while the processor has nothing else to do: whoever is faster */ Faster }

/// Marks in a lane's name: reads a clip's quick copy; reads the piece that comes next.
pub const COPY: char = '\u{2}';
pub const SOON: char = '\u{3}';

struct Shared { m: Mutex<State>, cv: Condvar }
struct State {
    path: PathBuf,
    hw: Hw,
    target: f64,
    mode: Mode,
    /// Pictures by time in microseconds, one unbroken run.
    frames: BTreeMap<i64, Frame>,
    bytes: usize,
    /// The run reaches the end of the file / its first picture.
    at_end: bool,
    at_start: bool,
    /// Last picture handed out, shown while a better one is on its way.
    shown: Option<Frame>,
    error: Option<String>,
    budget: usize,
    ahead: usize,
    /// Seconds of pictures to keep ready, and what one second of them costs to
    /// read (in seconds; learnt while reading): above 1 this computer cannot.
    lead: f64,
    pace: f64,
    rev: u64,
    /// Jumps made for the present request. A damaged file may never give the
    /// picture asked for; after a few the closest one is good enough.
    jumps: u32,
    /// Nobody is asking at the moment: finish the picture at hand and rest.
    idle: bool,
    stop: bool,
    /// When the lane was last of use, and last asked for anything.
    used: Instant,
    heard: Instant,
    row: u32,
    /// The file is closed and only the picture on screen is kept.
    asleep: bool,
    /// Just woken: the pictures around the present one are to be read again.
    refill: bool,
    /// All the moments that will ever be asked for, and whether pictures that show
    /// at none of them were left out of the run.
    only: Option<Arc<[f64]>>,
    thin: bool,
}
/// A lane that nobody has needed for so long closes its file and gives its
/// memory back: a paused one, and one whose clip is no longer on screen. The
/// threads see to it themselves, because an idle window does nothing at all.
const REST: Duration = Duration::from_secs(30);
const SPARE: Duration = Duration::from_secs(8);
fn us(t: f64) -> i64 { (t * 1e6).round() as i64 }
/// Rounding in time stamps must not make the picture before a cut appear.
const TOL: i64 = 1500;
const MAX_JUMPS: u32 = 5;

impl State {
    /// The picture on screen at `t`, if the run holds it for certain.
    fn exact(&self, t: f64) -> Option<&Frame> {
        let k = us(t) + TOL;
        match self.frames.range(..=k).next_back() {
            Some((p, f)) => {
                let last = self.frames.range(p + 1..).next().is_none();
                (!last && !self.thin || last && self.at_end || k < p + us(f.dur)).then_some(f)
            }
            // Before the first picture there is: that one is shown.
            None => if self.at_start { self.frames.values().next() } else { None },
        }
    }
    /// So many pictures are read ahead while playing.
    fn cap(&self, fd: f64) -> usize { self.ahead.max((self.lead.max(0.3) / fd).ceil() as usize).min(64) }
    fn settled(&self) -> bool { self.jumps >= MAX_JUMPS && !self.frames.is_empty() }
    fn nearest(&self, t: f64) -> Option<&Frame> { let k = us(t) + TOL; self.frames.range(..=k).next_back().or_else(|| self.frames.iter().next()).map(|x| x.1) }
    fn insert(&mut self, f: Frame) { self.bytes += f.bytes; if let Some(o) = self.frames.insert(us(f.pts), f) { self.bytes -= o.bytes; } }
    fn clear(&mut self) { self.frames.clear(); self.bytes = 0; self.at_end = false; self.at_start = false; self.thin = false; }
    /// Keeps the picture on screen, or nothing if the lane is a spare one.
    fn doze(&mut self) {
        self.asleep = true;
        let keep = if self.idle { self.shown = None; None } else { self.exact(self.target).or_else(|| self.nearest(self.target)).map(|f| us(f.pts)) };
        let (first, last) = (self.frames.keys().next().copied(), self.frames.keys().next_back().copied());
        (self.at_start, self.at_end) = (self.at_start && keep.is_some() && keep == first, self.at_end && keep.is_some() && keep == last);
        self.frames.retain(|k, _| Some(*k) == keep); self.bytes = self.frames.values().map(|f| f.bytes).sum();
    }
    /// Frees memory from the side playback is moving away from.
    fn evict(&mut self) {
        let k = us(self.target) + TOL;
        // What was just played stays as long as there is room: seeing something again
        // from a few seconds back is the most common jump of all, and must be instant.
        while self.bytes > self.budget && self.frames.len() > 3 {
            let (first, last) = (*self.frames.keys().next().unwrap(), *self.frames.keys().next_back().unwrap());
            let behind = self.frames.range(..k).count() > 2;
            let front = match self.mode { Mode::Backward => k - first > last - k && last - k < 0, _ => behind };
            let gone = if front { self.at_start = false; first } else if last > k { self.at_end = false; last } else { self.at_start = false; first };
            if let Some(f) = self.frames.remove(&gone) { self.bytes -= f.bytes; }
        }
    }
}

pub struct Lane { sh: Arc<Shared>, last_used: Instant, clip: String, off: f64 }

impl Lane {
    fn new(w: &Want, hw: Hw, budget: usize) -> Lane {
        let (clip, path) = (&w.clip, &w.path);
        let sh = Arc::new(Shared { m: Mutex::new(State { path: path.into(), hw, target: 0.0, mode: Mode::Still, frames: BTreeMap::new(), bytes: 0, at_end: false, at_start: false, shown: None, error: None, budget, ahead: 8, lead: 0.3, pace: 0.0, rev: 0, jumps: 0, idle: false, stop: false, used: Instant::now(), heard: Instant::now(), row: 0, asleep: false, refill: false, only: w.only.clone(), thin: false }), cv: Condvar::new() });
        // Small copies decode at once; a crowd of threads would only delay them.
        let light = clip.contains(COPY) || clip.contains(SOON);
        let s = sh.clone();
        let _ = std::thread::Builder::new().name("kf-lane".into()).spawn(move || worker(&s, light));
        Lane { sh, last_used: Instant::now(), clip: clip.into(), off: w.off }
    }
    fn ask(&self, t: f64, mode: Mode) {
        let mut s = self.sh.m.lock().unwrap();
        let t = t.max(0.0); let now = Instant::now(); let new = s.target != t || s.mode != mode || s.idle;
        // The window redraws now and then by itself, twice or three times. Only many
        // in a row mean that somebody moves the mouse; then the file is opened again
        // before play is pressed.
        s.row = if now - s.heard < Duration::from_millis(700) { s.row + 1 } else { 0 };
        if new || s.row >= 8 { s.used = now; if s.asleep { s.asleep = false; s.refill = true; self.sh.cv.notify_all(); } }
        s.heard = now;
        if new {
            s.idle = false; s.target = t; s.mode = mode; s.rev += 1; s.jumps = 0; self.sh.cv.notify_all(); }
    }
    /// The picture for the last request: (picture, whether it is the right one).
    fn current(&self) -> (Option<Frame>, bool) {
        let mut s = self.sh.m.lock().unwrap();
        if let Some(f) = s.exact(s.target).cloned() { s.shown = Some(f.clone()); return (Some(f), true); }
        if s.settled() { return (s.nearest(s.target).cloned(), true); }
        if s.error.is_some() { return (s.shown.clone(), true); }
        // While dragging or playing, the closest picture beats a frozen one.
        if s.mode != Mode::Still { if let Some(f) = s.nearest(s.target).filter(|f| (f.pts - s.target).abs() < 1.0).cloned() { s.shown = Some(f.clone()); return (Some(f), false); } }
        (s.shown.clone(), false)
    }
    fn wait(&self, limit: Duration) -> Result<Frame, String> {
        let end = Instant::now() + limit;
        let mut s = self.sh.m.lock().unwrap();
        loop {
            if let Some(f) = s.exact(s.target).cloned() { s.shown = Some(f.clone()); return Ok(f); }
            if s.settled() { return Ok(s.nearest(s.target).cloned().unwrap()); }
            if let Some(e) = &s.error { return s.shown.clone().ok_or_else(|| e.clone()); }
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() { return Err("A video took too long to read.".into()); }
            s = self.sh.cv.wait_timeout(s, left).unwrap().0;
        }
    }
}
impl Drop for Lane { fn drop(&mut self) { if let Ok(mut s) = self.sh.m.lock() { s.stop = true; } self.sh.cv.notify_all(); } }

enum Job { /** the next picture */ Next, /** read on to the target, dropping what lies between */ Catch, /** jump */ Reset(f64), Back { from: f64, to: f64 } }
enum Found { Run(Vec<Frame>, bool), End, Moved }

fn worker(sh: &Shared, light: bool) {
    let (path, hw) = { let s = sh.m.lock().unwrap(); (s.path.clone(), s.hw) };
    let far = matches!(hw, Hw::Always | Hw::Faster);
    let hw = match hw { Hw::Never => false, Hw::Always => true, Hw::Heavy => crate::ff::CARDS && !VideoReader::easy(&path), Hw::Faster => crate::ff::CARDS && !VideoReader::quick(&path) };
    let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4).min(if light { 2 } else { 12 });
    let mut rd = match VideoReader::open(&path, hw, threads) { Ok(r) => r, Err(e) => { sh.m.lock().unwrap().error = Some(e); sh.cv.notify_all(); return; } };
    let mut hw = rd.is_hw();
    // (Elsewhere without a card too, so that it can be tested.)
    let lag = if far && (hw || cfg!(not(windows))) { 4 } else { 0 };
    rd.overlap(lag);
    // Time of the last picture that came out of the decoder.
    let mut pos = f64::NEG_INFINITY;
    let mut fails = 0;
    loop {
        // ---- decide what to do next ----
        let job = {
            let mut s = sh.m.lock().unwrap();
            loop {
                if s.stop { return; }
                if let Some(j) = plan(&s, &rd, pos) {
                    if !matches!(j, Job::Next) && s.exact(s.target).is_none() { s.jumps += 1; if s.jumps == MAX_JUMPS { sh.cv.notify_all(); } }
                    break j;
                }
                let left = if s.idle { SPARE } else { REST }.saturating_sub(s.used.elapsed());
                if !left.is_zero() { s = sh.cv.wait_timeout(s, left).unwrap().0; continue; }
                s.doze(); let spare = s.idle; drop(s); drop(rd);
                // A paused window needs no link to the graphics card's decoder either.
                if !spare && hw { crate::ff::forget_card(); }
                crate::give_back();
                s = sh.m.lock().unwrap();
                while s.asleep && !s.stop { s = sh.cv.wait(s).unwrap(); }
                if s.stop { return; }
                drop(s);
                rd = match VideoReader::open(&path, hw, threads) { Ok(r) => r, Err(e) => { sh.m.lock().unwrap().error = Some(e); sh.cv.notify_all(); return; } };
                rd.overlap(lag);
                pos = f64::NAN;
                s = sh.m.lock().unwrap();
            }
        };
        // ---- do it, without holding the lock while decoding ----
        let (plain, began) = (matches!(job, Job::Next), Instant::now());
        let mut thin = false; let only = if plain { sh.m.lock().unwrap().only.clone() } else { None };
        if !plain { rd.only(None); }
        let step = match job {
            Job::Next => { rd.hurry_to(f64::NEG_INFINITY); thin = rd.only(only.as_ref()); rd.next().map(|f| (f.into_iter().collect::<Vec<_>>(), None)) }
            Job::Catch | Job::Reset(_) => {
                let seek = if let Job::Reset(t) = job { Some(t) } else { None };
                match go_to(sh, &mut rd, seek) {
                    Ok(Found::Run(f, first)) => Ok((f, Some(first))),
                    Ok(Found::End) => Ok((vec![], None)),
                    // The person moved on: look at the new request.
                    Ok(Found::Moved) => { sh.m.lock().unwrap().clear(); pos = f64::NAN; continue; }
                    Err(e) => Err(e),
                }
            }
            Job::Back { from, to } => match backfill(sh, &mut rd, from, to) { Ok(()) => { pos = f64::NAN; continue; } Err(e) => Err(e) },
        };
        let mut s = sh.m.lock().unwrap();
        if let (true, Ok((got, _))) = (plain, &step) { if let Some(f) = got.first() { let p = began.elapsed().as_secs_f64() / f.dur.max(0.004); s.pace += (p.min(4.0) - s.pace) * 0.12; } }
        match step {
            // Pictures were left out that may have been the right ones: once more, with all.
            Ok(_) if (thin || s.thin) && rd.uneven() => { s.clear(); pos = f64::NAN; }
            Ok((got, reset)) if !got.is_empty() => {
                fails = 0;
                s.thin |= thin;
                if let Some(first) = reset { s.clear(); s.at_start = first; s.refill = false; }
                for f in got { pos = f.pts; s.insert(f); }
                s.evict();
            }
            Ok(_) => { pos = f64::INFINITY; s.at_end = true; if s.frames.is_empty() { s.error = Some("No picture could be read from this video.".into()); } }
            Err(e) => {
                fails += 1;
                if rd.is_hw() {
                    // The graphics card gave up on this file: carry on without it.
                    drop(s); crate::ff::forget_card();
                    match VideoReader::open(&path, false, threads) { Ok(r) => { rd = r; hw = false; } Err(e) => { sh.m.lock().unwrap().error = Some(e); sh.cv.notify_all(); return; } }
                    sh.m.lock().unwrap().clear(); pos = f64::NEG_INFINITY;
                    continue;
                }
                if fails > 5 { s.error = Some(e); sh.cv.notify_all(); return; }
                pos = f64::NAN; s.at_end = true;
            }
        }
        drop(s);
        sh.cv.notify_all();
    }
}

fn plan(s: &State, rd: &VideoReader, pos: f64) -> Option<Job> {
    if s.idle { return None; }
    let t = s.target;
    let (lo, hi) = match (s.frames.values().next(), s.frames.values().next_back()) { (Some(a), Some(b)) => (a.pts, b.pts), _ => return Some(Job::Reset(t)) };
    let here = (pos - hi).abs() < 1e-6;
    let fd = rd.frame_dur();
    if s.exact(t).is_none() {
        if s.settled() { return None; }
        // (A hair before the newest one it is already the one to show, and only the
        // next can tell for how long. Without that hair nobody would fetch the next.)
        let beyond = us(t) + TOL >= us(hi);
        // Something was left out just there.
        if s.thin && t >= lo && !beyond { return Some(Job::Reset(t)); }
        if beyond {
            if s.at_end { return None; }
            // An export wants every moment of its list: nothing to skip by jumping.
            if s.only.is_some() && here && t - hi < 1.0 { return Some(Job::Next); }
            // Reading on is faster than seeking unless a key frame lies between.
            // Only a few pictures on it always is: a jump would throw away all there are.
            let on = t - hi < fd * 4.0 || match rd.key_before(t) { Some(k) => k <= hi + fd * 0.5, None => t - hi < 1.0 };
            // Behind while playing: skip what nobody will see any more, at once.
            let late = if s.mode == Mode::Forward { 3.0 * fd } else { 0.5 };
            return Some(match (on && here, t - hi > late) { (false, _) => Job::Reset(t), (true, true) => Job::Catch, (true, false) => Job::Next });
        }
        if s.at_start { return None; }
        let span = back_span(s, fd);
        if lo - t < 1.0 { return Some(Job::Back { from: (t - span * 0.6).max(0.0), to: lo }); }
        return Some(Job::Reset(t));
    }
    match s.mode {
        Mode::Forward if !s.at_end => {
            let k = us(t) + TOL;
            let ahead = s.frames.range(k..).count();
            // All that will be asked for is there.
            if s.only.as_ref().and_then(|l| l.last()).is_some_and(|l| us(*l) + TOL < us(hi)) { return None; }
            if ahead >= s.cap(fd) || (s.bytes > s.budget && ahead > 2) { return None; }
            Some(if here { Job::Next } else { Job::Reset(t) })
        }
        Mode::Still if s.refill && !here && !s.at_end => Some(Job::Reset(t)),
        // Resting: the next few pictures too, so that pressing play starts at once.
        Mode::Still if here && !s.at_end && s.bytes < s.budget && s.frames.range(us(t) + TOL..).count() < 8 => Some(Job::Next),
        Mode::Backward if !s.at_start => {
            let span = back_span(s, fd);
            (t - lo < span * 0.4).then(|| Job::Back { from: (lo - span).max(0.0), to: lo })
        }
        _ => None,
    }
}
/// Seconds of pictures that fit in half the lane's memory.
fn back_span(s: &State, fd: f64) -> f64 {
    let b = s.frames.values().next().map(|f| f.bytes).unwrap_or(3 << 20).max(1);
    ((s.budget / 2 / b) as f64).clamp(4.0, 60.0) * fd
}

/// Decodes towards the newest request, from where the reader is or (with
/// `seek`) from a key frame before it. Follows the request while it moves;
/// while the playhead is being dragged it shows pictures along the way.
fn go_to(sh: &Shared, rd: &mut VideoReader, seek: Option<f64>) -> Result<Found, String> {
    let asked = { let s = sh.m.lock().unwrap(); s.target };
    let mut from = seek.unwrap_or(f64::INFINITY);
    for _ in 0..6 {
        if seek.is_some() { rd.seek(from)?; }
        let origin = from <= 0.0;
        let mut prev: Option<Frame> = None;
        let mut shown = Instant::now();
        loop {
            let (t, mode) = { let s = sh.m.lock().unwrap(); if s.stop || s.idle { return Ok(Found::Moved); } (s.target, s.mode) };
            rd.hurry_to(t);
            if mode == Mode::Scrub && shown.elapsed() > Duration::from_millis(30) { rd.show_one(); }
            let Some(f) = rd.next()? else { return Ok(match prev { Some(p) => Found::Run(vec![p], origin && rd.count == 1), None if seek.is_none() => Found::End, None => break }) };
            let n = rd.count;
            let tol = TOL as f64 / 1e6;
            if f.pts > t + tol {
                if let Some(p) = prev {
                    // Skipped pictures may lie between if the target moved back.
                    if t != asked && f.pts - p.pts > rd.frame_dur() * 1.5 { return Ok(Found::Moved); }
                    return Ok(Found::Run(vec![p, f], origin && n == 2));
                }
                if origin { return Ok(Found::Run(vec![f], true)); }
                if t != asked || seek.is_none() { return Ok(Found::Moved); }
                break; // landed too late: the index was off, start earlier
            }
            if t + tol < f.pts + f.dur { return Ok(Found::Run(vec![f], origin && n == 1)); }
            // A jump further ahead: seeking beats decoding all the way there.
            if t != asked && t > f.pts + 1.0 && rd.key_before(t).is_some_and(|k| k > f.pts + 0.2) { return Ok(Found::Moved); }
            if mode == Mode::Scrub && shown.elapsed() > Duration::from_millis(30) {
                shown = Instant::now();
                let mut s = sh.m.lock().unwrap(); s.shown = Some(f.clone()); drop(s);
                sh.cv.notify_all();
            }
            prev = Some(f);
        }
        if origin || seek.is_none() { break; }
        from = (from - 1.0 - (asked - from) * 3.0).max(0.0);
    }
    Ok(Found::End)
}

/// Reads [from, to) and joins it to the front of the run.
fn backfill(sh: &Shared, rd: &mut VideoReader, from: f64, to: f64) -> Result<(), String> {
    rd.seek(from)?;
    rd.hurry_to(from);
    let mut got: Vec<Frame> = vec![];
    let origin = from <= 0.0; let mut first = true; let mut at_start = false;
    loop {
        let Some(f) = rd.next()? else { break };
        if first {
            first = false;
            // Landed too late (loose index): start further back.
            if f.pts > from + 1.5e-3 && !origin { rd.seek((from - 2.0).max(0.0))?; rd.hurry_to(from); continue; }
            at_start = origin;
        }
        if f.pts >= to - 1e-6 { break; }
        // Keep the picture that is on screen at `from` too.
        while got.first().is_some_and(|a| a.pts + a.dur <= from + 1e-6) && got.len() == 1 && f.pts <= from { got.clear(); }
        if f.pts + f.dur > from - 1e-6 || got.is_empty() { got.push(f); }
        let s = sh.m.lock().unwrap();
        if s.stop { return Ok(()); }
        // The person has gone somewhere else entirely: do not finish this.
        if s.target > to + 1.0 || s.target < from - 1.0 { return Ok(()); }
    }
    let mut s = sh.m.lock().unwrap();
    // Nothing before `to`: what the run starts with is the first picture there is.
    if got.is_empty() { at_start = true; }
    for f in got { s.insert(f); }
    if at_start { s.at_start = true; }
    s.evict();
    drop(s);
    sh.cv.notify_all();
    Ok(())
}

/// What the preview or the exporter wants from one clip right now.
#[derive(Clone, Debug)]
pub struct Want { pub clip: String, pub path: PathBuf, pub t: f64, pub mode: Mode, /** the second of the video at which this file starts (pieces of a copy) */ pub off: f64, /** an export knows all the moments it will ask for */ pub only: Option<Arc<[f64]>> }

/// All open lanes. Lanes move from clip to clip when they read the same file,
/// so a cut inside one recording does not reopen it.
pub struct Lanes { lanes: Vec<Lane>, hw: Hw, budget: usize, keep: usize, spare: u64 }
impl Lanes {
    pub fn new(hw: bool, total_budget: usize) -> Lanes { Self::with(if hw { Hw::Always } else { Hw::Never }, total_budget) }
    pub fn with(hw: Hw, total_budget: usize) -> Lanes { Lanes { lanes: vec![], hw, budget: total_budget, keep: 4, spare: 0 } }
    pub fn set_hw(&mut self, hw: Hw) { if self.hw != hw { self.hw = hw; self.lanes.clear(); } }
    pub fn clear(&mut self) { self.lanes.clear(); }
    /// One more request for the moment last asked for.
    pub fn also(&mut self, w: &Want) {
        if let Some(l) = self.lanes.iter().find(|l| l.clip == w.clip) { l.ask(w.t, w.mode); return; }
        let l = Lane::new(w, self.hw, 64 << 20); l.ask(w.t, w.mode); self.lanes.push(l);
    }
    /// Sends the requests out and drops lanes nobody has needed for a while.
    pub fn ask(&mut self, wants: &[Want]) {
        let now = Instant::now();
        let taken: Vec<&str> = wants.iter().map(|w| w.clip.as_str()).collect();
        for w in wants {
            let i = self.lanes.iter().position(|l| l.clip == w.clip && l.sh.m.lock().unwrap().path == w.path).or_else(|| {
                // The free lane on this file that is nearest to where we need to be.
                self.lanes.iter().enumerate().filter(|(_, l)| !taken.contains(&l.clip.as_str())).filter_map(|(i, l)| {
                    let s = l.sh.m.lock().unwrap();
                    (s.path == w.path && s.error.is_none()).then_some((i, (s.target - w.t).abs()))
                }).min_by(|a, b| a.1.total_cmp(&b.1)).map(|x| x.0)
            });
            let i = match i { Some(i) => i, None => { self.lanes.push(Lane::new(w, self.hw, 64 << 20)); self.lanes.len() - 1 } };
            // The clip used to read another file: that lane lets go of it, and its
            // picture stays up until the new one has its own.
            if let Some(o) = (0..self.lanes.len()).find(|o| *o != i && self.lanes[*o].clip == w.clip) {
                let by = self.lanes[o].off - w.off;
                let f = self.lanes[o].sh.m.lock().unwrap().shown.clone().map(|mut f| { f.pts += by; f });
                { let mut s = self.lanes[i].sh.m.lock().unwrap(); if s.shown.is_none() { s.shown = f; } }
                self.spare += 1; self.lanes[o].clip = format!("\u{1}{}", self.spare);
            }
            let l = &mut self.lanes[i];
            if l.clip != w.clip { l.clip = w.clip.clone(); }
            l.last_used = now; l.off = w.off;
            { let mut s = l.sh.m.lock().unwrap(); if s.only.as_ref().map(Arc::as_ptr) != w.only.as_ref().map(Arc::as_ptr) { s.only = w.only.clone(); } }
            l.ask(w.t, w.mode);
        }
        // Spare lanes are kept a little while for quick returns, at rest.
        for l in self.lanes.iter().filter(|l| l.last_used != now) { l.sh.m.lock().unwrap().idle = true; }
        let mut spare: Vec<(Instant, String)> = self.lanes.iter().filter(|l| l.last_used != now).map(|l| (l.last_used, l.clip.clone())).collect();
        spare.sort();
        let extra = spare.len().saturating_sub(self.keep);
        let old: Vec<String> = spare.into_iter().enumerate().filter(|(i, (t, _))| *i < extra || now.duration_since(*t) > Duration::from_secs(8)).map(|(_, x)| x.1).collect();
        self.lanes.retain(|l| !old.contains(&l.clip));
        let share = (self.budget / self.lanes.len().max(1)).clamp(24 << 20, 512 << 20);
        for l in &self.lanes { l.sh.m.lock().unwrap().budget = share; }
    }
    pub fn current(&self, clip: &str) -> (Option<Frame>, bool) { self.lanes.iter().find(|l| l.clip == clip).map(|l| { let (f, e) = l.current(); (f.map(|mut f| { f.pts += l.off; f }), e) }).unwrap_or((None, false)) }
    pub fn wait(&self, clip: &str, limit: Duration) -> Result<Frame, String> { self.lanes.iter().find(|l| l.clip == clip).ok_or("no lane")?.wait(limit) }
    /// Whether this clip has a lane, and how many pictures it holds beyond the moment asked for.
    pub fn ahead(&self, clip: &str) -> Option<usize> { self.lanes.iter().find(|l| l.clip == clip).map(|l| { let s = l.sh.m.lock().unwrap(); if s.at_end { 99 } else { s.frames.range(us(s.target) + TOL..).count() } }) }
    /// Whether playing can begin and then go on: enough pictures lie ready for how
    /// hard reading this video turns out to be. `need`: at least so many seconds.
    pub fn primed(&self, clip: &str, need: f64) -> bool {
        self.lanes.iter().find(|l| l.clip == clip).is_some_and(|l| {
            let mut s = l.sh.m.lock().unwrap();
            let need = need.max(if s.pace < 0.6 { 0.0 } else if s.pace < 0.85 { 0.25 } else { 0.6 });
            // More than a lane keeps by itself: let it.
            if need + 0.1 > s.lead { s.lead = need + 0.1; l.sh.cv.notify_all(); }
            let k = us(s.target) + TOL; let n = s.frames.range(k..).count();
            let fd = s.frames.values().next_back().map_or(0.04, |f| f.dur.max(0.004));
            s.at_end || s.error.is_some() || n >= s.cap(fd) || n > 2 && s.bytes > s.budget || n > 2 && s.frames.keys().next_back().is_some_and(|l| (l - k) as f64 / 1e6 >= need)
        })
    }
    /// Whether this clip's lane has the picture for second `t` of its file in memory.
    pub fn holds(&self, clip: &str, t: f64) -> bool { self.lanes.iter().find(|l| l.clip == clip).is_some_and(|l| l.sh.m.lock().unwrap().exact((t - l.off).max(0.0)).is_some()) }
    pub fn error(&self, clip: &str) -> Option<String> { self.lanes.iter().find(|l| l.clip == clip).and_then(|l| l.sh.m.lock().unwrap().error.clone()) }
    pub fn count(&self) -> usize { self.lanes.len() }
    /// How many of the lanes have closed their file.
    pub fn asleep(&self) -> usize { self.lanes.iter().filter(|l| l.sh.m.lock().unwrap().asleep).count() }
    pub fn bytes(&self) -> usize { self.lanes.iter().map(|l| l.sh.m.lock().unwrap().bytes).sum() }
}

/// Test helper: which lane holds how many pictures.
pub fn stats(l: &Lanes) -> HashMap<String, usize> { l.lanes.iter().map(|x| (x.clip.clone(), x.sh.m.lock().unwrap().frames.len())).collect() }
