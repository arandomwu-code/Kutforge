//! The live picture. Never waits: shows the best it has and says whether that
//! is the right one, so the clock can hold for a moment instead of drifting.
use crate::export::want;
use crate::ff::Frame;
use crate::gpu::{Compositor, Target};
use crate::jobs::{Jobs, COPY_SIZE, PIECE};
use crate::lanes::{Hw, Lanes, Mode, Want, COPY, SOON};
use crate::scene::*;
use crate::stills;
use crate::text::TextEngine;
use kf_core::*;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Motion { Still, Drag, Play }

type Stills = Arc<Mutex<HashMap<PathBuf, Option<Result<Arc<Still>, String>>>>>;
/// Photos ready in memory (a large one is 40 MB); those off screen longest go first.
const PHOTOS: usize = 256 << 20;
/// Starts reading a photo, unless that is done or under way.
fn fetch(stills: &Stills, wake: &Arc<dyn Fn() + Send + Sync>, path: &std::path::Path) {
    let mut g = stills.lock().unwrap(); if g.contains_key(path) { return; }
    g.insert(path.to_owned(), None); drop(g);
    let (s, p, w) = (stills.clone(), path.to_owned(), wake.clone());
    std::thread::spawn(move || { let r = stills::load(&p, 3840).map(Arc::new); if let Some(x) = s.lock().unwrap().get_mut(&p) { *x = Some(r); } w(); });
}
pub struct Preview {
    pub comp: Compositor,
    pub te: TextEngine,
    lanes: Lanes,
    stills: Stills,
    /// When each photo was last on screen or about to be, by `update`s.
    photo_use: HashMap<PathBuf, u64>,
    round: u64,
    target: Option<Target>,
    sig: Option<u64>,
    wake: Arc<dyn Fn() + Send + Sync>,
    /// Changes whenever the target texture is a new one.
    pub epoch: u64,
    pub drawn: u64,
    hidden: HashSet<String>,
    since: Option<std::time::Instant>,
    /// Clips whose original could not keep up while playing: they play from the copy.
    tired: HashMap<String, (std::time::Instant, bool)>,
    was: Motion,
    /// When the playhead last went somewhere else, until pictures from there are up.
    jump: Option<std::time::Instant>,
    last_t: f64,
    /// What the last `update` showed, and (for tests) pretending to be a slow computer.
    pub seen: Vec<Seen>,
    pub weak: bool,
    /// Seconds of pictures that must lie ready before playing (see `sync`).
    pub cushion: f64,
}
#[derive(Clone, Copy, Debug, Default)]
pub struct Shown { /** every video shows the picture of this very moment */ pub exact: bool, /** seconds by which the worst picture is off; infinite if there is none */ pub lag: f64, /** exact, and the next pictures are there too: playing can begin */ pub ready: bool, pub redrawn: bool }

/// Which picture a clip shows (`pts`) and which moment of its video is due (`at`).
#[derive(Clone, Debug)] pub struct Seen { pub clip: String, pub at: f64, pub pts: f64, pub dur: f64, pub exact: bool }
struct Live<'a> { seen: Vec<Seen>, photos: Vec<PathBuf>, p: &'a Project, lanes: &'a mut Lanes, asked: HashSet<String>, stills: &'a Stills, wake: &'a Arc<dyn Fn() + Send + Sync>, t: f64, motion: Motion, exact: bool, lag: f64, ready: bool, need: f64, used: HashSet<String>, jobs: Option<&'a Jobs>, heavy: bool, /** no original is still on its way */ sharper: bool, skip: &'a HashSet<String> }
impl Pictures for Live<'_> {
    fn video(&mut self, c: &Clip) -> Option<Frame> {
        self.used.insert(c.id.clone());
        let m = self.p.clip_media(c)?;
        if !self.asked.contains(&c.id) && !self.asked.contains(&copy_key(&c.id)) { for w in wishes(c, m, self.t - c.start, self.motion, self.jobs, self.heavy) { self.lanes.also(&w); self.asked.insert(w.clip); } }
        // The sharp original if it is there, else the quick copy.
        let k = copy_key(&c.id);
        let (o, oe) = self.lanes.current(&c.id); let (q, qe) = self.lanes.current(&k);
        // Only a lane that was asked for THIS moment can have the right picture: one
        // left alone still says "right", about the moment it was last asked for.
        let (has_o, has_q) = (self.asked.contains(&c.id), self.asked.contains(&k));
        let (oe, qe) = (oe && has_o, qe && has_q);
        let at = c.source_at((self.t - c.start).clamp(0.0, c.duration));
        let near = |f: &Option<Frame>| f.as_ref().map_or(f64::INFINITY, |f| (f.pts - at).abs());
        let (f, exact) = if oe && o.is_some() { (o, true) } else if qe && q.is_some() { if has_o && self.motion == Motion::Still { self.sharper = false; } (q, true) } else if near(&q) < near(&o) { (q, false) } else { (o, oe) };
        if let Some(f) = &f { self.seen.push(Seen { clip: c.id.clone(), at, pts: f.pts, dur: f.dur, exact }); }
        let need = self.need * c.speed_at(self.t - c.start).abs().max(1.0);
        let go = oe && self.lanes.primed(&c.id, need) || qe && self.lanes.primed(&k, need);
        if !go && !c.reversed && !c.freeze && c.end() - self.t > 0.1 && !self.skip.contains(&c.id) { self.ready = false; }
        if !exact && !self.skip.contains(&c.id) {
            self.exact = false;
            let speed = c.speed_at(self.t - c.start).max(1.0);
            self.lag = self.lag.max(f.as_ref().map_or(f64::INFINITY, |f| (at - f.pts - f.dur).max(f.pts - at).max(0.0) / speed));
        }
        f
    }
    fn still(&mut self, m: &Media) -> Option<Arc<Still>> {
        self.photos.push(m.path.clone());
        let g = self.stills.lock().unwrap();
        match g.get(&m.path) {
            Some(Some(Ok(s))) => Some(s.clone()),
            Some(Some(Err(_))) => None,
            Some(None) => { self.exact = false; self.ready = false; self.lag = f64::INFINITY; None }
            None => {
                drop(g); fetch(self.stills, self.wake, &m.path);
                self.exact = false; self.ready = false; self.lag = f64::INFINITY;
                None
            }
        }
    }
}
/// The lane that reads a clip's copy.
fn copy_key(id: &str) -> String { format!("{id}{COPY}") }
/// What to read for one clip. Jumping about uses the small copy, a resting
/// picture is always the original, and playing uses the original unless this
/// computer cannot manage (`heavy`): then the copy, which every computer can.
fn wishes(c: &Clip, m: &Media, lt: f64, motion: Motion, jobs: Option<&Jobs>, heavy: bool) -> Vec<Want> {
    let mut w = want(c, m, lt.max(0.0), motion == Motion::Play);
    if motion == Motion::Drag && !c.freeze { w.mode = Mode::Scrub; }
    let copy = jobs.and_then(|j| j.copy_at(m, w.t)).map(|(path, off)| Want { clip: copy_key(&c.id), path, t: (w.t - off).max(0.0), mode: w.mode, off, only: None });
    match copy { None => vec![w], Some(q) if motion == Motion::Drag || motion == Motion::Play && heavy => vec![q], Some(q) => vec![w, q] }
}

impl Preview {
    pub fn new(comp: Compositor, hw: bool, wake: impl Fn() + Send + Sync + 'static) -> Preview {
        Preview { comp, te: TextEngine::new(), lanes: Lanes::with(if hw { Hw::Heavy } else { Hw::Never }, 320 << 20), stills: Default::default(), photo_use: HashMap::new(), round: 0, target: None, sig: None, wake: Arc::new(wake), epoch: 0, drawn: 0, hidden: HashSet::new(), since: None, tired: HashMap::new(), was: Motion::Still, jump: None, last_t: f64::NAN, seen: vec![], weak: false, cushion: 0.1 }
    }
    /// Draws a few tiny pictures nobody sees: drivers finish building their
    /// programs on first use, which would otherwise delay the first real one.
    /// On the thread that draws the window, never beside it: see `Late` in the app.
    pub fn warm(&mut self) {
        let to = self.comp.target(64, 64);
        let c = Clip::new("t", ClipKind::Shape { shape: ShapeProps::default() }, 0.0, 1.0);
        let p = Project { clips: vec![Arc::new(c.clone())], tracks: vec![Track { id: "t".into(), ..Track::new(TrackKind::Video, "t") }], ..Default::default() };
        struct No; impl Pictures for No { fn video(&mut self, _: &Clip) -> Option<Frame> { None } fn still(&mut self, _: &Media) -> Option<Arc<Still>> { None } }
        let mut sc = build(&p, 0.5, 64, 64, &mut self.te, &mut No);
        self.comp.draw(&sc, &to, None);
        for l in [crate::ff::Layout::I420, crate::ff::Layout::Nv12] {
            if let (Some(f), Some(Item::Layer(x))) = (Frame::blank(l), sc.items.first_mut()) { x.src = Source::Video(f); self.comp.draw(&sc, &to, None); }
        }
        let _ = self.comp.device.poll(wgpu::PollType::wait_indefinitely());
        self.comp.forget();
    }
    pub fn set_hw(&mut self, hw: bool) { self.lanes.set_hw(if hw { Hw::Heavy } else { Hw::Never }); }
    /// Lets go of every open file.
    pub fn release(&mut self) { self.lanes.clear(); self.stills.lock().unwrap().clear(); self.comp.forget(); self.sig = None; }
    pub fn texture(&self) -> Option<&Target> { self.target.as_ref() }
    pub fn error(&self, clip: &str) -> Option<String> { self.lanes.error(clip) }
    pub fn lanes(&self) -> (usize, usize) { (self.lanes.count(), self.lanes.bytes()) }

    /// Brings the picture for `t` into the texture (`w` x `h`). `jobs`: use
    /// smooth-preview copies. `skip`: clips not worth waiting for.
    pub fn update(&mut self, p: &Project, t: f64, motion: Motion, w: u32, h: u32, jobs: Option<&Jobs>, skip: &HashSet<String>) -> Shown {
        let (mut wants, mut photos) = (vec![], vec![]);
        // Everything on screen together must stay well within what can be decoded.
        let now = std::time::Instant::now();
        if motion == Motion::Play && self.was != Motion::Play { self.tired.clear(); }
        self.was = motion;
        let sum: f64 = p.clips.iter().filter(|c| c.start <= t && c.end() > t && !self.hidden.contains(&c.id)).filter_map(|c| p.clip_media(c).filter(|m| m.kind == MediaKind::Video).map(|m| crate::ff::effort(m.width, m.height, m.fps, 1.2) * c.speed_at(t - c.start).abs().max(0.1))).sum();
        let too_much = self.weak || sum > crate::ff::capacity() * 0.7;
        if !((t - self.last_t).abs() < 0.3) { self.jump = Some(now); }
        self.last_t = t;
        // Right after a jump the quick copies have the computer to themselves; the
        // originals follow when those are up.
        let first = self.jump.is_some_and(|j| j.elapsed().as_millis() < 500);
        let small = w.min(h) as f64 <= COPY_SIZE * 1.1;
        let mut held_back = HashSet::new();
        let ahead = if motion == Motion::Play { 1.5 } else { 0.4 };
        for c in &p.clips {
            if c.start > t + ahead || c.end() <= t || self.hidden.contains(&c.id) { continue; }
            let Some(m) = p.clip_media(c) else { continue };
            if !p.track(&c.track).is_some_and(|x| x.kind == TrackKind::Video && !x.hidden) { continue; }
            // A photo that is about to come up is read before its moment.
            if m.kind == MediaKind::Image && c.start > t { fetch(&self.stills, &self.wake, &m.path); photos.push(m.path.clone()); }
            if m.kind != MediaKind::Video { continue; }
            // A clip about to start gets its first pictures ready.
            let soon = c.start > t;
            let heavy = too_much || self.tired.get(&c.id).is_some_and(|x| x.1);
            let both = wishes(c, m, t - c.start, motion, jobs, heavy); let copy = both.iter().find(|q| q.clip != c.id).map(|q| q.t + q.off); let has_copy = copy.is_some();
            for mut q in both {
                if first && has_copy && q.clip == c.id && !self.lanes.holds(&c.id, q.t) { held_back.insert(c.id.clone()); continue; }
                // Moving pictures no larger than the copy look the same from it, for a
                // fraction of the work. The original only bridges until it is there.
                if let (true, Some(at)) = (small && motion == Motion::Play && q.clip == c.id, copy) { if soon || self.lanes.holds(&copy_key(&c.id), at) || !self.lanes.holds(&c.id, q.t) { continue; } }
                if soon && motion != Motion::Play { q.mode = Mode::Still; }
                // Once the original runs smoothly nobody needs the copy.
                if motion == Motion::Play && !soon && !heavy && !small && q.clip != c.id && self.lanes.ahead(&c.id).is_some_and(|n| n >= 4) { continue; }
                // The next piece of a copy is opened before it is needed.
                if let (Some(j), true) = (jobs, motion == Motion::Play && q.clip != c.id && !c.reversed && q.t > PIECE - 1.5) { let at = q.off + PIECE; if c.source_at(c.duration) > at { if let Some((path, off)) = j.copy_at(m, at).filter(|x| x.1 == at) { wants.push((c.start + 0.1, Want { clip: format!("{}{SOON}", c.id), path, t: 0.0, mode: Mode::Still, off, only: None })); } } }
                wants.push((c.start, q));
            }
        }
        wants.sort_by(|a, b| a.0.total_cmp(&b.0));
        wants.truncate(48);
        let wants: Vec<Want> = wants.into_iter().map(|x| x.1).collect();
        self.lanes.ask(&wants);
        let mut live = Live { photos, p, lanes: &mut self.lanes, asked: wants.iter().map(|w| w.clip.clone()).collect(), seen: vec![], stills: &self.stills, wake: &self.wake, t, motion, exact: true, lag: 0.0, ready: true, need: self.cushion, used: HashSet::new(), jobs, heavy: too_much, sharper: motion != Motion::Still || held_back.is_empty(), skip };
        let scene = build(p, t, w.max(2), h.max(2), &mut self.te, &mut live);
        let mut out = Shown { exact: live.exact, lag: live.lag, ready: live.exact && live.ready, redrawn: false };
        // A cut is close: playing may only begin if it can also go on after it.
        if out.ready && motion == Motion::Play { for q in wants.iter().filter(|q| !q.clip.ends_with(SOON)) {
            let id = q.clip.trim_end_matches(COPY); let k = copy_key(id);
            let near = p.clip(id).is_some_and(|c| c.start > t && c.start < t + 0.5 && !skip.contains(id));
            if near && !wants.iter().filter(|w| w.clip == id || w.clip == k).any(|w| live.lanes.holds(&w.clip, w.t + w.off) || live.lanes.error(&w.clip).is_some()) { out.ready = false; }
        } }
        self.seen = live.seen; let photos = live.photos; let used = live.used; if out.ready { self.jump = None; } let sharp = live.sharper;
        self.sort_photos(p, photos);
        // An original that has fallen behind for a while leaves the playing to the copy.
        if motion == Motion::Play { for c in p.clips.iter().filter(|c| c.contains(t) && used.contains(&c.id)) {
            let slow = self.lanes.ahead(&c.id) == Some(0);
            let e = self.tired.entry(c.id.clone()).or_insert((now, false));
            if !slow { e.0 = now; } else if now.duration_since(e.0).as_millis() > 1500 { e.1 = true; }
        } }
        self.hidden = p.clips.iter().filter(|c| c.contains(t) && !used.contains(&c.id) && p.active_transition(c).is_none()).filter(|c| p.clip_media(c).is_some_and(|m| m.kind == MediaKind::Video)).map(|c| c.id.clone()).collect();
        // After a jump the layers arrive one by one. They change together, not
        // piecemeal, unless one takes long; and drawing leaves decoding alone.
        if out.exact || motion != Motion::Still { self.since = None; }
        else if self.target.is_some() && self.since.get_or_insert_with(std::time::Instant::now).elapsed().as_millis() < 250 { return out; }
        // Only now: until there is something to draw, the old picture stays.
        if self.target.as_ref().is_none_or(|x| (x.w, x.h) != (w.max(2), h.max(2))) { self.target = Some(self.comp.target(w.max(2), h.max(2))); self.epoch += 1; self.sig = None; }
        let quick = self.comp.software && motion != Motion::Still;
        if quick != self.comp.quick { self.comp.quick = quick; self.sig = None; }
        let sig = Compositor::signature(&scene);
        if self.sig != Some(sig) { self.sig = Some(sig); let tgt = self.target.as_ref().unwrap(); self.comp.draw(&scene, tgt, None); self.drawn += 1; out.redrawn = true; }
        // The sharp picture replaces the quick one as soon as it is there.
        out.exact &= sharp;
        out
    }
    /// Lets go of photos that left the project, and of the ones unseen longest
    /// once they take up too much together.
    fn sort_photos(&mut self, p: &Project, now: Vec<PathBuf>) {
        self.round += 1; for n in now { self.photo_use.insert(n, self.round); }
        let mut g = self.stills.lock().unwrap(); if g.is_empty() { self.photo_use.clear(); return; }
        g.retain(|k, _| p.media.iter().any(|m| m.path == *k)); self.photo_use.retain(|k, _| g.contains_key(k));
        let size = |v: &Option<Result<Arc<Still>, String>>| match v { Some(Ok(s)) => s.px.len(), _ => 0 };
        let mut sum: usize = g.values().map(size).sum();
        while sum > PHOTOS {
            let Some((k, n)) = g.iter().filter(|(k, v)| size(v) > 0 && self.photo_use.get(*k) != Some(&self.round)).min_by_key(|(k, _)| self.photo_use.get(*k).copied().unwrap_or(0)).map(|(k, v)| (k.clone(), size(v))) else { break };
            g.remove(&k); sum -= n;
        }
    }
    /// Photos in memory, and their bytes.
    pub fn photos(&self) -> (usize, usize) { let g = self.stills.lock().unwrap(); let v: Vec<usize> = g.values().filter_map(|v| match v { Some(Ok(s)) => Some(s.px.len()), _ => None }).collect(); (v.len(), v.iter().sum()) }
    /// The topmost clip under a point of the frame (in the frame's own pixels).
    pub fn pick(&mut self, p: &Project, t: f64, x: f64, y: f64, w: f64, h: f64) -> Option<String> {
        for (c, _) in visible(p, t).into_iter().rev() {
            if let Some(r) = clip_rect(p, c, t - c.start, w, h, &mut self.te) { if r.hit(x, y) { return Some(c.id.clone()); } }
        }
        None
    }
}
