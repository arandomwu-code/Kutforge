//! Editing operations. Each one leaves the project valid (`Project::check`):
//! clips on a track never overlap except the two sides of a transition.
use crate::model::*;
use crate::params::*;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

pub type OpResult<T = ()> = Result<T, &'static str>;
const FULL: &str = "This project already holds the most clips it can";

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bounds { pub prev_end: f64, pub next_start: Option<f64> }

/// Playback-speed shapes, as (position 0..1, speed).
pub const RAMPS: [(&str, &[(f64, f64)]); 6] = [
    ("Montage", &[(0.0, 1.0), (0.2, 4.0), (0.5, 0.5), (0.8, 4.0), (1.0, 1.0)]),
    ("Hero", &[(0.0, 3.0), (0.35, 0.4), (0.65, 0.4), (1.0, 3.0)]),
    ("Bullet", &[(0.0, 5.0), (0.4, 5.0), (0.5, 0.25), (0.6, 5.0), (1.0, 5.0)]),
    ("Flash in", &[(0.0, 6.0), (0.5, 1.0), (1.0, 1.0)]),
    ("Flash out", &[(0.0, 1.0), (0.5, 1.0), (1.0, 6.0)]),
    ("Slow finish", &[(0.0, 1.0), (0.6, 1.0), (1.0, 0.25)]),
];

impl Project {
    // ---------- neighbours ----------
    pub fn bounds(&self, clip: &Clip, ignore: &HashSet<String>) -> Bounds {
        let mut b = Bounds { prev_end: 0.0, next_start: None };
        for c in &self.clips {
            if c.track != clip.track || c.id == clip.id || ignore.contains(&c.id) { continue; }
            if c.start < clip.start + 0.001 { b.prev_end = b.prev_end.max(c.end()); }
            else if b.next_start.is_none_or(|n| c.start < n) { b.next_start = Some(c.start); }
        }
        b
    }
    /// First start >= `start` where `dur` seconds fit on the track.
    pub fn free_start(&self, track: &str, start: f64, dur: f64, except: Option<&str>) -> f64 {
        let mut s = start.max(0.0);
        for c in self.track_clips(track) {
            if Some(c.id.as_str()) == except { continue; }
            if s < c.end() - EPS && s + dur > c.start + EPS { s = c.end(); }
        }
        s
    }
    pub fn track_end(&self, track: &str) -> f64 { self.clips.iter().filter(|c| c.track == track).fold(0.0, |m, c| m.max(c.end())) }
    fn locked(&self, track: &str) -> bool { self.track(track).is_some_and(|t| t.locked) }
    pub fn first_track(&self, kind: TrackKind) -> Option<&Track> {
        self.tracks.iter().find(|t| t.kind == kind && !t.locked)
    }
    fn accepts(&self, track: &str, c: &Clip) -> bool {
        let Some(t) = self.track(track) else { return false };
        let kind = self.clip_media(c).map(|m| m.kind);
        match t.kind {
            TrackKind::Audio => match kind { Some(MediaKind::Audio) => true, Some(MediaKind::Video) => self.track(&c.track).is_some_and(|x| x.kind == TrackKind::Audio), _ => false },
            TrackKind::Video => kind != Some(MediaKind::Audio) && self.track(&c.track).is_some_and(|x| x.kind == TrackKind::Video),
        }
    }
    fn drop_partner(&mut self, gone: &HashSet<String>) {
        for c in &mut self.clips {
            if c.transition.as_ref().is_some_and(|t| gone.contains(&t.from)) { Arc::make_mut(c).transition = None; }
        }
    }
    /// Removes transitions whose two clips no longer line up.
    pub fn prune_transitions(&mut self) {
        let dead: Vec<String> = self.clips.iter().filter(|c| c.transition.is_some() && self.active_transition(c).is_none()).map(|c| c.id.clone()).collect();
        for id in dead { if let Some(c) = self.clip_mut(&id) { c.transition = None; } }
    }

    // ---------- adding ----------
    pub fn clip_for_media(&self, media: &Media, track: &str, start: f64) -> Clip {
        let d = if media.kind == MediaKind::Image || media.duration < MIN_CLIP { 5.0 } else { media.duration };
        Clip::new(track, ClipKind::Media { media: media.id.clone() }, start, d)
    }
    /// Puts a media item on a track. `at` None = after the last clip.
    /// Where new footage goes: the track that already holds most of it. In a
    /// new project that is the lowest one, which leaves room above for overlays.
    fn main_track(&self, kind: TrackKind) -> Option<&Track> {
        if kind == TrackKind::Audio { return self.first_track(kind); }
        let n = |t: &Track| self.clips.iter().filter(|c| c.track == t.id && c.media_id().is_some()).count();
        self.tracks.iter().filter(|t| t.kind == kind && !t.locked).max_by_key(|t| n(t))
    }
    pub fn add_media(&mut self, media_id: &str, track: Option<&str>, at: Option<f64>) -> OpResult<String> {
        let m = self.media(media_id).ok_or("That file is no longer in the project")?.clone();
        if self.clips.len() >= MAX_CLIPS { return Err(FULL); }
        let kind = if m.kind == MediaKind::Audio { TrackKind::Audio } else { TrackKind::Video };
        let tid = match track { Some(t) => t.to_owned(), None => self.main_track(kind).ok_or("Every track of that kind is locked")?.id.clone() };
        let t = self.track(&tid).ok_or("That track is gone")?;
        if t.kind != kind { return Err(if kind == TrackKind::Audio { "Sound goes on an audio track" } else { "Video and pictures go on a video track" }); }
        if t.locked { return Err("That track is locked"); }
        let mut c = self.clip_for_media(&m, &tid, 0.0);
        c.start = match at { Some(t) => self.free_start(&tid, t, c.duration, None), None => self.track_end(&tid) };
        if self.clips.is_empty() && !self.aspect_chosen && m.width > 0 && m.height > 0 { self.aspect = nearest_aspect(m.width, m.height).into(); }
        let id = c.id.clone();
        self.clips.push(Arc::new(c));
        Ok(id)
    }
    /// Adds a text or shape clip on the top video track that is free there,
    /// making a new track when every one is busy.
    pub fn add_graphic(&mut self, kind: ClipKind, at: f64, dur: f64) -> OpResult<String> {
        if self.clips.len() >= MAX_CLIPS { return Err(FULL); }
        let free = |p: &Project, t: &Track| !p.clips.iter().any(|c| c.track == t.id && c.start < at + dur - EPS && c.end() > at + EPS);
        // Only a track above every picture showing at that moment will do.
        let mut chosen = None;
        for t in self.tracks.iter().filter(|t| t.kind == TrackKind::Video) {
            if !free(self, t) { break; }
            if !t.locked { chosen = Some(t.id.clone()); }
        }
        let tid = match chosen {
            Some(t) => t,
            None => match self.add_track(TrackKind::Video) {
                Ok(t) => t,
                Err(_) => self.first_track(TrackKind::Video).ok_or("Every video track is locked")?.id.clone(),
            },
        };
        let start = self.free_start(&tid, at, dur, None);
        let c = Clip::new(&tid, kind, start, dur);
        let id = c.id.clone();
        self.clips.push(Arc::new(c));
        Ok(id)
    }

    // ---------- moving ----------
    /// Moves clips together by `dt`, as far as their neighbours allow.
    /// `to_track` only applies to a single clip. Returns the distance moved.
    pub fn move_clips(&mut self, ids: &HashSet<String>, dt: f64, to_track: Option<&str>) -> f64 {
        let sel: Vec<Arc<Clip>> = self.clips.iter().filter(|c| ids.contains(&c.id) && !self.locked(&c.track)).cloned().collect();
        if sel.is_empty() || !dt.is_finite() { return 0.0; }
        if let (Some(to), [c]) = (to_track, sel.as_slice()) {
            if to != c.track && self.accepts(to, c) && !self.locked(to) {
                let want = (c.start + dt).max(0.0);
                if let Some(s) = self.fit_near(to, want, c.duration) {
                    let (id, old) = (c.id.clone(), c.start);
                    let m = self.clip_mut(&id).unwrap();
                    m.start = s; m.track = to.to_owned(); m.transition = None;
                    self.prune_transitions();
                    return s - old;
                }
            }
        }
        // A clip joined by a transition to one that stays behind has to leave the
        // whole overlap at once: anything less would cover its old partner.
        let (mut lo, mut hi) = (f64::NEG_INFINITY, f64::INFINITY);
        let (mut leave_right, mut leave_left) = (0.0f64, 0.0f64);
        for c in &sel {
            for o in self.clips.iter().filter(|o| o.track == c.track && !ids.contains(&o.id)) {
                let over = o.end().min(c.end()) - o.start.max(c.start);
                if o.start < c.start + 0.001 {
                    if over > EPS { leave_right = leave_right.max(over); lo = lo.max(0.0); } else { lo = lo.max(o.end() - c.start); }
                } else if over > EPS { leave_left = leave_left.max(over); hi = hi.min(0.0); } else { hi = hi.min(o.start - c.end()); }
            }
            lo = lo.max(-c.start);
        }
        let (lo, hi) = (lo.min(0.0), hi.max(0.0));
        let mut d = dt.clamp(lo, hi);
        if d > 0.0 && d < leave_right { d = if d > leave_right / 2.0 && leave_right <= hi { leave_right } else { 0.0 }; }
        if d < 0.0 && -d < leave_left { d = if -d > leave_left / 2.0 && -leave_left >= lo { -leave_left } else { 0.0 }; }
        if d.abs() < 1e-9 { return 0.0; }
        for c in &sel { let m = self.clip_mut(&c.id).unwrap(); m.start = (c.start + d).max(0.0); }
        self.prune_transitions();
        d
    }
    /// The start nearest to `want` where a clip of `dur` fits on the track.
    pub fn fit_near(&self, track: &str, want: f64, dur: f64) -> Option<f64> {
        let mut cursor = 0.0;
        let mut best: Option<f64> = None;
        let mut consider = |lo: f64, hi: f64| {
            if hi - lo < dur - EPS { return; }
            let s = want.clamp(lo, (hi - dur).max(lo));
            if best.is_none_or(|b: f64| (s - want).abs() < (b - want).abs()) { best = Some(s); }
        };
        for c in self.track_clips(track) { consider(cursor, c.start); cursor = f64::max(cursor, c.end()); }
        consider(cursor, f64::INFINITY);
        best
    }

    // ---------- trimming ----------
    /// Moves the left edge to `to` (clamped). Content stays in place.
    pub fn trim_left(&mut self, id: &str, to: f64) -> OpResult {
        let c = self.clip(id).ok_or("No clip")?.clone();
        if self.locked(&c.track) { return Err("That track is locked"); }
        let b = self.bounds(&c, &HashSet::new());
        let partner = self.active_transition(&c).map(|(t, f)| (t.clone(), f.id.clone()));
        let mut lo = if partner.is_some() { c.start } else { b.prev_end.max(0.0) };
        if self.is_timed(&c) {
            let room = if c.reversed { self.media_len(&c) - c.in_point - c.source_len() } else { c.in_point };
            lo = lo.max(c.start - c.reach_left(room));
        }
        let mut hi = c.end() - MIN_CLIP.max(0.05);
        if let Some(n) = b.next_start { hi = hi.min(n - 0.01); }
        // Where the edge is now is always allowed, even for a clip shorter than the minimum.
        let d = to.clamp(lo.min(c.start), hi.max(c.start)) - c.start;
        self.apply_trim_left(id, d);
        self.refit_transitions(&c.track);
        self.prune_transitions();
        Ok(())
    }
    fn media_len(&self, c: &Clip) -> f64 { self.clip_media(c).map(|m| if m.duration > 0.0 { m.duration } else { MAX_TIME }).unwrap_or(MAX_TIME) }
    /// After an edge moved: a transition lasts exactly as long as its two clips overlap.
    fn refit_transitions(&mut self, track: &str) {
        let fit: Vec<(String, f64)> = self.clips.iter().filter(|c| c.track == track).filter_map(|c| {
            let t = c.transition.as_ref()?;
            let from = self.clip(&t.from).filter(|f| f.track == c.track)?;
            let over = from.end() - c.start;
            (over > EPS && over < t.duration).then(|| (c.id.clone(), over))
        }).collect();
        for (id, over) in fit { if let Some(t) = self.clip_mut(&id).and_then(|c| c.transition.as_mut()) { t.duration = over; } }
    }
    /// The shortest a clip may get: its transitions must fit side by side.
    fn min_len(&self, c: &Clip) -> f64 {
        let into = self.active_transition(c).map_or(0.0, |(t, _)| t.duration);
        let out = self.clips.iter().find_map(|o| self.active_transition(o).filter(|(_, f)| f.id == c.id).map(|(t, _)| t.duration)).unwrap_or(0.0);
        (into + out + 0.05).min(c.duration)
    }
    fn apply_trim_left(&mut self, id: &str, d: f64) {
        let timed = self.clip(id).is_some_and(|c| self.is_timed(c));
        let Some(c) = self.clip_mut(id) else { return };
        if timed && !c.reversed { c.in_point = (c.in_point + c.source_span(d)).max(0.0); }
        c.start += d;
        c.duration -= d;
        c.anim.shift(-d);
        shift_keys(&mut c.ramp, -d);
        c.clamp_fades();
    }
    /// Moves the right edge to `to` (clamped).
    pub fn trim_right(&mut self, id: &str, to: f64) -> OpResult {
        let c = self.clip(id).ok_or("No clip")?.clone();
        if self.locked(&c.track) { return Err("That track is locked"); }
        let b = self.bounds(&c, &HashSet::new());
        let next_partner = self.clips.iter().find(|o| self.active_transition(o).is_some_and(|(_, f)| f.id == c.id));
        let mut hi = if next_partner.is_some() { c.end() } else { b.next_start.unwrap_or(f64::INFINITY) };
        hi = hi.min(c.start + self.max_duration(&c));
        let mut lo = c.start + MIN_CLIP.max(0.05);
        if b.prev_end > c.start { lo = lo.max(b.prev_end + 0.01); }
        let end = to.clamp(lo.min(c.end()), hi.max(c.end()));
        self.apply_duration(id, end - c.start);
        self.refit_transitions(&c.track);
        self.prune_transitions();
        Ok(())
    }
    /// The longest the clip can be from its left edge before its source runs out.
    pub fn max_duration(&self, c: &Clip) -> f64 {
        if !self.is_timed(c) { return MAX_TIME; }
        if c.reversed { c.duration_for_source(c.in_point + c.source_len()) } else { c.duration_for_source(self.media_len(c) - c.in_point) }
    }
    fn apply_duration(&mut self, id: &str, dur: f64) {
        let timed = self.clip(id).is_some_and(|c| self.is_timed(c));
        let Some(c) = self.clip_mut(id) else { return };
        if timed && c.reversed { let used = c.source_len(); c.in_point = (c.in_point + used - c.source_span(dur)).max(0.0); }
        c.duration = dur;
        c.clamp_fades();
    }
    /// Trims an edge and moves everything after it along, leaving no gap.
    pub fn ripple_trim(&mut self, id: &str, left: bool, to: f64) -> OpResult {
        let c = self.clip(id).ok_or("No clip")?.clone();
        if self.locked(&c.track) { return Err("That track is locked"); }
        let later: Vec<String> = self.clips.iter().filter(|o| o.track == c.track && o.start > c.start && o.id != c.id).map(|o| o.id.clone()).collect();
        let d = if left {
            let room = if !self.is_timed(&c) { MAX_TIME } else if c.reversed { self.media_len(&c) - c.in_point - c.source_len() } else { c.in_point };
            let d = (to - c.start).clamp(-c.reach_left(room), c.duration - self.min_len(&c));
            self.apply_trim_left(id, d);
            if let Some(m) = self.clip_mut(id) { m.start = c.start; }
            -d
        } else {
            let end = to.clamp(c.start + self.min_len(&c), (c.start + self.max_duration(&c)).max(c.end()));
            let d = end - c.end();
            self.apply_duration(id, end - c.start);
            d
        };
        // Shrinking must not pull a later clip past this one's own partner.
        for o in later { if let Some(m) = self.clip_mut(&o) { m.start = (m.start + d).max(0.0); } }
        self.fix_overlaps(&c.track);
        self.prune_transitions();
        Ok(())
    }
    /// Pushes clips right until nothing overlaps beyond its transition.
    fn fix_overlaps(&mut self, track: &str) {
        self.prune_transitions();
        let order: Vec<String> = self.track_clips(track).iter().map(|c| c.id.clone()).collect();
        for i in 1..order.len() {
            let prev = self.clip(&order[i - 1]).unwrap().clone();
            let c = self.clip(&order[i]).unwrap().clone();
            let allowed = match self.active_transition(&c) { Some((t, f)) if f.id == prev.id => t.duration, _ => 0.0 };
            let min = prev.end() - allowed;
            if c.start < min - EPS { self.clip_mut(&order[i]).unwrap().start = min; }
        }
    }
    /// Moves the cut between two touching clips; both keep their place otherwise.
    pub fn roll(&mut self, left: &str, right: &str, to: f64) -> OpResult {
        let (a, b) = (self.clip(left).ok_or("No clip")?.clone(), self.clip(right).ok_or("No clip")?.clone());
        if a.track != b.track || (a.end() - b.start).abs() > 0.01 { return Err("These clips do not touch"); }
        if self.locked(&a.track) { return Err("That track is locked"); }
        let room = if !self.is_timed(&b) { MAX_TIME } else if b.reversed { self.media_len(&b) - b.in_point - b.source_len() } else { b.in_point };
        let lo = (a.start + self.min_len(&a)).max(b.start - b.reach_left(room));
        let hi = (b.end() - self.min_len(&b)).min(a.start + self.max_duration(&a));
        if hi < lo { return Ok(()); }
        let t = to.clamp(lo, hi);
        self.apply_duration(left, t - a.start);
        self.apply_trim_left(right, t - b.start);
        self.prune_transitions();
        Ok(())
    }
    /// Changes which part of the source shows, without moving the clip.
    pub fn slip(&mut self, id: &str, source_dt: f64) -> OpResult {
        let c = self.clip(id).ok_or("No clip")?.clone();
        if self.locked(&c.track) { return Err("That track is locked"); }
        if !self.is_timed(&c) && !c.freeze { return Err("This clip has no other part to show"); }
        let max = (self.media_len(&c) - c.source_len().max(MIN_CLIP)).max(0.0);
        self.clip_mut(id).unwrap().in_point = (c.in_point + source_dt).clamp(0.0, max);
        Ok(())
    }
    /// Moves a clip between its two touching neighbours, which grow and shrink to match.
    pub fn slide(&mut self, id: &str, dt: f64) -> OpResult {
        let c = self.clip(id).ok_or("No clip")?.clone();
        if self.locked(&c.track) { return Err("That track is locked"); }
        let row = self.track_clips(&c.track);
        let i = row.iter().position(|x| x.id == c.id).unwrap();
        let prev = i.checked_sub(1).and_then(|j| row.get(j)).filter(|p| (p.end() - c.start).abs() < 0.01).map(|x| (*x).clone());
        let next = row.get(i + 1).filter(|n| (n.start - c.end()).abs() < 0.01).map(|x| (*x).clone());
        let (Some(p), Some(n)) = (prev, next) else { return Err("Slide needs a clip touching on both sides") };
        let room = if !self.is_timed(&n) { MAX_TIME } else if n.reversed { self.media_len(&n) - n.in_point - n.source_len() } else { n.in_point };
        let lo = (self.min_len(&p) - p.duration).max(-n.reach_left(room));
        let hi = (n.duration - self.min_len(&n)).min(p.start + self.max_duration(&p) - p.end());
        let d = dt.clamp(lo.min(0.0), hi.max(0.0));
        self.apply_duration(&p.id, p.duration + d);
        self.clip_mut(id).unwrap().start = c.start + d;
        self.apply_trim_left(&n.id, d);
        self.prune_transitions();
        Ok(())
    }

    // ---------- cutting ----------
    /// Cuts one clip in two and returns the id of the right-hand piece. The clip after it
    /// then follows that piece.
    fn cut(&mut self, c: &Arc<Clip>, t: f64) -> String {
        let cut = t - c.start;
        let timed = self.is_timed(c);
        let (total, first) = (c.source_len(), c.source_span(cut));
        let mut right = (**c).clone();
        right.id = new_id();
        right.start = t;
        right.duration = c.duration - cut;
        right.fade_in = 0.0;
        right.transition = None;
        right.anim.shift(-cut);
        shift_keys(&mut right.ramp, -cut);
        if timed && !c.reversed { right.in_point = c.in_point + first; }
        right.clamp_fades();
        let left = self.clip_mut(&c.id).unwrap();
        if timed && c.reversed { left.in_point = c.in_point + total - first; }
        left.duration = cut;
        left.fade_out = 0.0;
        left.clamp_fades();
        let n = right.id.clone();
        for o in &mut self.clips { if o.transition.as_ref().is_some_and(|t| t.from == c.id) { if let Some(t) = Arc::make_mut(o).transition.as_mut() { t.from = n.clone(); } } }
        self.clips.push(Arc::new(right));
        n
    }
    /// Cuts clips at `t`. Only clips in `only` (None = every clip on an
    /// unlocked track). Returns the ids of the right-hand pieces.
    pub fn split(&mut self, t: f64, only: Option<&HashSet<String>>) -> OpResult<Vec<String>> {
        let mut out = vec![];
        let hit: Vec<Arc<Clip>> = self.clips.iter().filter(|c| {
            only.is_none_or(|o| o.contains(&c.id)) && !self.locked(&c.track) && t > c.start + 0.03 && t < c.end() - 0.03
        }).cloned().collect();
        let blocks = |c: &Clip| self.clips.iter().any(|o| o.id != c.id && o.track == c.track && t > o.start - 0.03 && t < o.end() + 0.03);
        let n = hit.len(); let hit: Vec<_> = hit.into_iter().filter(|c| !blocks(c)).collect();
        let blocked = hit.len() < n;
        // All or nothing: some tracks cut and others not would be the worst.
        if self.clips.len() + hit.len() > MAX_CLIPS { return Err(FULL); }
        for c in hit { out.push(self.cut(&c, t)); }
        self.prune_transitions();
        if out.is_empty() { return Err(if blocked { "Move the playhead out of the transition to cut here" } else { "Move the playhead over a clip to cut it" }); }
        Ok(out)
    }
    fn close_hole(&mut self, gone: &Clip) {
        let b = self.bounds(gone, &HashSet::new());
        let shift = match b.next_start { None => return, Some(n) => gone.duration.min(n - b.prev_end).max(0.0) };
        for c in &mut self.clips { if c.track == gone.track && c.start > gone.start { let m = Arc::make_mut(c); m.start = (m.start - shift).max(0.0); } }
    }
    pub fn delete(&mut self, ids: &HashSet<String>, ripple: bool) -> usize {
        let mut gone: Vec<Arc<Clip>> = self.clips.iter().filter(|c| ids.contains(&c.id) && !self.locked(&c.track)).cloned().collect();
        gone.sort_by(|a, b| a.start.total_cmp(&b.start));
        for g in &gone {
            // Earlier removals may have moved this one.
            let Some(now) = self.clip(&g.id).cloned() else { continue };
            self.clips.retain(|c| c.id != g.id);
            self.drop_partner(&HashSet::from([g.id.clone()]));
            if ripple { self.close_hole(&now); }
        }
        self.prune_transitions();
        gone.len()
    }
    /// Removes a stretch of time from every unlocked track and closes it.
    pub fn delete_range(&mut self, a: f64, b: f64) -> OpResult {
        if b - a < 0.02 { return Err("Mark a longer part first"); }
        let before = self.clips.clone();
        // Exactly there on every track, or what follows would no longer fit together. In the
        // middle of a transition the first clip ends and the second begins at that moment.
        for t in [a, b] {
            let mixed: Vec<String> = self.clips.iter().filter(|c| !self.locked(&c.track) && self.active_transition(c).is_some_and(|(_, f)| t > c.start && t < f.end())).map(|c| c.id.clone()).collect();
            for id in mixed {
                let y = self.clip(&id).unwrap().clone(); let x = self.active_transition(&y).unwrap().1.clone();
                let rest = self.cut(&x, t); self.clips.retain(|c| c.id != rest);
                self.cut(&y, t); self.clips.retain(|c| c.id != y.id);
            }
            let hit: Vec<Arc<Clip>> = self.clips.iter().filter(|c| !self.locked(&c.track) && t > c.start + EPS && t < c.end() - EPS).cloned().collect();
            for c in hit { self.cut(&c, t); }
        }
        // What is left over before and after is no clip any more when it is this short.
        let inside: HashSet<String> = self.clips.iter().filter(|c| !self.locked(&c.track) && (c.start >= a - EPS && c.end() <= b + EPS || c.duration < MIN_CLIP && ((c.end() - a).abs() < EPS || (c.start - b).abs() < EPS))).map(|c| c.id.clone()).collect();
        self.clips.retain(|c| !inside.contains(&c.id));
        self.drop_partner(&inside);
        let locked: HashSet<String> = self.tracks.iter().filter(|t| t.locked).map(|t| t.id.clone()).collect();
        if self.clips.len() > MAX_CLIPS { self.clips = before; return Err(FULL); }
        // Markers go along, or they would point at something else.
        self.markers.retain(|m| m.t < a + EPS || m.t > b - EPS);
        for m in &mut self.markers { if m.t > b - EPS { m.t = (m.t - (b - a)).max(0.0); } }
        for c in &mut self.clips { if !locked.contains(&c.track) && c.start >= b - EPS { let m = Arc::make_mut(c); m.start = (m.start - (b - a)).max(0.0); } }
        let tracks: Vec<String> = self.tracks.iter().filter(|t| !t.locked).map(|t| t.id.clone()).collect();
        for t in tracks { self.fix_overlaps(&t); }
        self.prune_transitions();
        Ok(())
    }
    pub fn close_gaps(&mut self, track: &str) {
        if self.locked(track) { return; }
        let ids: Vec<String> = self.track_clips(track).iter().map(|c| c.id.clone()).collect();
        let mut cursor = 0.0;
        for id in ids {
            let over = { let c = self.clip(&id).unwrap(); self.active_transition(c).map(|(t, _)| t.duration).unwrap_or(0.0) };
            // Work the new start out first: moving a clip breaks the overlap test above.
            let c = self.clip_mut(&id).unwrap();
            let old = c.start;
            c.start = cursor - over;
            let d = c.start - old;
            cursor = c.end();
            // Its transition partner is the next clip in the loop: carry it along.
            let next: Vec<String> = self.clips.iter().filter(|o| o.transition.as_ref().is_some_and(|t| t.from == id)).map(|o| o.id.clone()).collect();
            for n in next { if let Some(m) = self.clip_mut(&n) { m.start += d; } }
        }
        self.prune_transitions();
    }
    /// Closes the empty space ending at `gap_end`.
    pub fn remove_gap(&mut self, track: &str, gap_end: f64, gap: f64) {
        if self.locked(track) { return; }
        for c in &mut self.clips { if c.track == track && c.start >= gap_end - 0.0005 { let m = Arc::make_mut(c); m.start = (m.start - gap).max(0.0); } }
    }
    pub fn gaps(&self, track: &str) -> Vec<(f64, f64)> {
        let mut out = vec![]; let mut cursor: f64 = 0.0;
        for c in self.track_clips(track) { if c.start - cursor > 0.02 { out.push((cursor, c.start)); } cursor = cursor.max(c.end()); }
        out
    }
    /// Nudges clips; does nothing if one of them would hit a neighbour.
    pub fn nudge(&mut self, ids: &HashSet<String>, dt: f64) -> bool {
        let before = self.clone();
        let d = self.move_clips(ids, dt, None);
        if (d - dt).abs() > 1e-6 { *self = before; return false; }
        true
    }

    // ---------- copies ----------
    pub fn duplicate(&mut self, ids: &HashSet<String>) -> Vec<String> {
        let mut sel: Vec<Arc<Clip>> = self.clips.iter().filter(|c| ids.contains(&c.id) && !self.locked(&c.track)).cloned().collect();
        sel.sort_by(|a, b| a.start.total_cmp(&b.start));
        let (first, last) = sel.iter().fold((f64::INFINITY, 0.0f64), |m, c| (m.0.min(c.start), m.1.max(c.end())));
        self.put_together(sel.iter().map(|c| ((**c).clone(), c.track.clone(), c.start + last - first)).collect())
    }
    /// Adds clips where they are wanted, or all of them later by the same time if one of the
    /// places is taken: picture and sound stay together.
    fn put_together(&mut self, mut v: Vec<(Clip, String, f64)>) -> Vec<String> {
        v.truncate(MAX_CLIPS.saturating_sub(self.clips.len()));
        let mut by = 0.0;
        let rows: HashMap<&str, Vec<(f64, f64)>> = v.iter().map(|x| x.1.as_str()).collect::<HashSet<_>>().into_iter().map(|t| (t, self.track_clips(t).iter().map(|c| (c.start, c.end())).collect())).collect();
        // Every round moves past at least one clip that is in the way. Where there are only small
        // gaps for a long time, they go to the end.
        for n in 0.. {
            if n == 200 { by = self.duration() - v.iter().fold(f64::INFINITY, |m, x| m.min(x.2)); break; }
            let more = v.iter().map(|(c, t, at)| {
                // (`free_start`, without collecting the track again for every clip.)
                let mut s = (at + by).max(0.0); for (a, b) in &rows[t.as_str()] { if *a >= s + c.duration { break; } if s < *b - EPS && s + c.duration > *a + EPS { s = *b; } }
                s - (at + by)
            }).fold(0.0, f64::max);
            if more <= EPS { break; }
            by += more;
        }
        v.sort_by(|a, b| a.2.total_cmp(&b.2));
        let new: HashMap<String, (String, String)> = v.iter().map(|(c, t, _)| (c.id.clone(), (new_id(), t.clone()))).collect();
        let mut out = vec![];
        for (c, t, at) in v {
            // A hundred hours are the end of the timeline.
            if at + by > MAX_TIME { continue; }
            let mut n = c; n.id = new[&n.id].0.clone();
            // A transition comes along if the clip before it does; without it the two would no
            // longer overlap, and everything after them would be too late.
            n.transition = n.transition.take().and_then(|x| new.get(&x.from).filter(|f| f.1 == t && out.contains(&f.0)).map(|f| Transition { from: f.0.clone(), ..x }));
            n.start = at + by; n.track = t;
            // (Two that lay on different tracks can have come to the same one.)
            if self.active_transition(&n).is_none() { n.transition = None; n.start = self.free_start(&n.track, at + by, n.duration, None); }
            out.push(n.id.clone()); self.clips.push(Arc::new(n));
        }
        out
    }
    /// Pastes clips so the earliest starts at `at`, on their own tracks when
    /// those still exist.
    pub fn paste(&mut self, clips: &[Arc<Clip>], at: f64) -> Vec<String> {
        let v: Vec<_> = clips.iter().map(|c| (c.clone(), match self.track(&c.track) { Some(t) => t.kind, None if self.clip_media(c).is_some_and(|m| m.kind == MediaKind::Audio) => TrackKind::Audio, None => TrackKind::Video })).collect();
        self.paste_as(&v, at)
    }
    /// With the kind of track each came from, which may be gone by now: the sound of a video
    /// that was detached from it stays sound.
    pub fn paste_as(&mut self, clips: &[(Arc<Clip>, TrackKind)], at: f64) -> Vec<String> {
        let first = clips.iter().fold(f64::INFINITY, |m, c| m.min(c.0.start));
        let mut v = vec![];
        for (c, kind) in clips {
            if c.media_id().is_some_and(|m| self.media(m).is_none()) { continue; }
            let tid = match self.track(&c.track) { Some(t) if !t.locked => t.id.clone(), _ => match self.first_track(*kind) { Some(t) => t.id.clone(), None => continue } };
            v.push(((**c).clone(), tid, at + c.start - first));
        }
        self.put_together(v)
    }
    pub fn detach_audio(&mut self, id: &str) -> OpResult<String> {
        let c = self.clip(id).ok_or("No clip")?.clone();
        let m = self.clip_media(&c).ok_or("This clip has no sound")?;
        if m.kind != MediaKind::Video || !m.has_audio || c.freeze { return Err("This clip has no sound to detach"); }
        if self.clips.len() >= MAX_CLIPS { return Err(FULL); }
        if self.track(&c.track).is_some_and(|t| t.kind == TrackKind::Audio) { return Err("This sound is already on its own track"); }
        let free = |p: &Project, t: &Track| !p.clips.iter().any(|o| o.track == t.id && o.start < c.end() - EPS && o.end() > c.start + EPS);
        let tid = match self.tracks.iter().find(|t| t.kind == TrackKind::Audio && !t.locked && free(self, t)) {
            Some(t) => t.id.clone(),
            None => self.add_track(TrackKind::Audio)?,
        };
        let mut n = Clip::new(&tid, c.kind.clone(), c.start, c.duration);
        n.in_point = c.in_point; n.speed = c.speed; n.ramp = c.ramp.clone(); n.reversed = c.reversed; n.audio = c.audio;
        n.fade_in = c.fade_in; n.fade_out = c.fade_out;
        for p in [Param::Volume, Param::Pan] {
            n.values.set(p, c.values.get(p));
            if let Some(k) = c.anim.0.get(&p) { n.anim.0.insert(p, k.clone()); }
        }
        let nid = n.id.clone();
        self.clips.push(Arc::new(n));
        self.clip_mut(id).unwrap().muted = true;
        Ok(nid)
    }

    // ---------- speed ----------
    /// Gives the clip a new speed (or ramp) while it keeps showing the same
    /// part of its source. Later clips move along so nothing is cut or covered.
    fn respeed(&mut self, id: &str, f: impl FnOnce(&mut Clip, f64)) -> OpResult {
        let c = self.clip(id).ok_or("No clip")?.clone();
        if self.locked(&c.track) { return Err("That track is locked"); }
        if !self.is_timed(&c) { return Err("Only video and sound have a speed"); }
        let used = c.source_len();
        // Key points stay on the pictures they were set on.
        let marks: Vec<(Param, Vec<f64>)> = c.anim.0.iter().map(|(p, k)| (*p, k.iter().map(|k| if (0.0..=c.duration).contains(&k.t) { c.source_span(k.t) } else { f64::NAN }).collect())).collect();
        let m = self.clip_mut(id).unwrap();
        f(m, used);
        m.duration = m.duration.clamp(MIN_CLIP, MAX_TIME);
        // A clip too short for the new speed plays a little slower instead of
        // asking for more source than it had.
        if m.source_len() > used + 1e-6 {
            if m.duration <= MIN_CLIP + 1e-9 { m.ramp.clear(); m.speed = (used / m.duration).clamp(MIN_SPEED, MAX_SPEED); }
            else { m.duration = m.duration_for_source(used).max(MIN_CLIP); }
        }
        m.clamp_fades();
        let d = m.duration - c.duration;
        for (p, at) in marks {
            let new: Vec<f64> = at.iter().zip(c.anim.keys(p)).map(|(s, k)| if s.is_finite() { m.duration_for_source(*s).min(m.duration) } else if k.t < 0.0 { k.t * m.duration / c.duration } else { k.t + d }).collect();
            if let Some(keys) = m.anim.0.get_mut(&p) { for (k, t) in keys.iter_mut().zip(new) { k.t = t; } }
        }
        for o in &mut self.clips { if o.track == c.track && o.id != c.id && o.start > c.start { let x = Arc::make_mut(o); x.start = (x.start + d).max(0.0); } }
        self.shrink_transitions(&c.track);
        self.fix_overlaps(&c.track);
        self.prune_transitions();
        Ok(())
    }
    /// A clip that got shorter than its transition drops the transition.
    fn shrink_transitions(&mut self, track: &str) {
        let into = |c: &Clip| c.transition.as_ref().map_or(0.0, |t| t.duration);
        let bad: Vec<String> = self.clips.iter().filter(|c| c.track == track && c.transition.as_ref().is_some_and(|t| {
            t.duration > c.duration - 0.001 || self.clip(&t.from).is_none_or(|f| t.duration + into(f) > f.duration - 0.001)
        })).map(|c| c.id.clone()).collect();
        for id in bad { self.clip_mut(&id).unwrap().transition = None; }
    }
    pub fn set_speed(&mut self, id: &str, speed: f64) -> OpResult {
        if !speed.is_finite() { return Err("Not a speed"); }
        let v = speed.clamp(MIN_SPEED, MAX_SPEED);
        self.respeed(id, |c, used| {
            c.ramp.clear(); c.speed = v; c.duration = used / v;
        })
    }
    pub fn set_ramp_shape(&mut self, id: &str, shape: &[(f64, f64)]) -> OpResult {
        if shape.len() < 2 { return Err("Not a speed curve"); }
        self.respeed(id, |c, used| {
            c.speed = 1.0;
            c.ramp = shape.iter().map(|(u, v)| Key { t: *u, v: v.clamp(MIN_SPEED, MAX_SPEED), ease: Ease::InOut }).collect();
            c.duration = 1.0;
            let avg = c.source_len().max(1e-6);
            let d = used / avg;
            for k in &mut c.ramp { k.t *= d; }
            c.duration = d;
        })
    }
    /// Moves one point of the speed curve. The clip keeps its source, so its
    /// length follows and the points keep their places along it.
    pub fn set_ramp_point(&mut self, id: &str, index: usize, speed: f64) -> OpResult {
        let c = self.clip(id).ok_or("No clip")?.clone();
        if index >= c.ramp.len() { return Err("No such point"); }
        let shape: Vec<(f64, f64)> = c.ramp.iter().enumerate().map(|(i, k)| (k.t / c.duration, if i == index { speed } else { k.v })).collect();
        self.set_ramp_shape(id, &shape)
    }
    pub fn toggle_reverse(&mut self, id: &str) -> OpResult {
        let c = self.clip(id).ok_or("No clip")?;
        if self.locked(&c.track) { return Err("That track is locked"); }
        if !self.is_timed(c) { return Err("Only video and sound can play backwards"); }
        let m = self.clip_mut(id).unwrap();
        // Mirror the curve so slow parts stay on the same pictures.
        let d = m.duration;
        if !m.ramp.is_empty() {
            let old = m.ramp.clone();
            m.ramp = old.iter().enumerate().rev().map(|(i, k)| Key { t: d - k.t, v: k.v, ease: if i > 0 { mirror(old[i - 1].ease) } else { Ease::InOut } }).collect();
        }
        m.reversed = !m.reversed;
        Ok(())
    }
    /// Cuts at `t` and holds that picture for `hold` seconds.
    pub fn freeze_frame(&mut self, id: &str, t: f64, hold: f64) -> OpResult<String> {
        let c = self.clip(id).ok_or("No clip")?.clone();
        let m = self.clip_media(&c).ok_or("Only video can be frozen")?;
        if m.kind != MediaKind::Video || c.freeze || self.track(&c.track).is_some_and(|x| x.kind != TrackKind::Video) { return Err("Only video can be frozen"); }
        // The piece after it and the still picture.
        if self.clips.len() + 2 > MAX_CLIPS { return Err(FULL); }
        let right = self.split(t, Some(&HashSet::from([id.to_owned()])))?;
        let src = c.source_at(t - c.start).min((self.media_len(&c) - MIN_CLIP).max(0.0));
        for o in &mut self.clips { if o.track == c.track && o.start >= t - EPS { Arc::make_mut(o).start += hold; } }
        let mut f = self.clip(&right[0]).unwrap().as_ref().clone();
        f.id = new_id(); f.start = t; f.duration = hold; f.in_point = src; f.freeze = true; f.reversed = false; f.ramp.clear(); f.speed = 1.0;
        f.fade_in = 0.0; f.fade_out = 0.0; f.transition = None;
        for p in Param::ALL { let v = c.param(*p, t - c.start); f.values.set(*p, v); }
        f.anim = Anim::default();
        let fid = f.id.clone();
        self.clips.push(Arc::new(f));
        self.prune_transitions();
        Ok(fid)
    }

    // ---------- transitions ----------
    pub fn previous_clip(&self, id: &str) -> Option<&Arc<Clip>> {
        let c = self.clip(id)?;
        self.track_clips(&c.track).into_iter().filter(|o| o.start < c.start - 0.0005).next_back()
    }
    pub fn max_transition(&self, id: &str) -> f64 {
        let (Some(c), Some(p)) = (self.clip(id), self.previous_clip(id)) else { return 0.0 };
        // Leave room for the transitions on the other ends of both clips.
        let out = self.clips.iter().find_map(|o| self.active_transition(o).filter(|(_, f)| f.id == c.id).map(|(t, _)| t.duration)).unwrap_or(0.0);
        let into = self.active_transition(p).map(|(t, _)| t.duration).unwrap_or(0.0);
        (p.duration - into).min(c.duration - out).min(MAX_TRANSITION) - 0.05
    }
    /// Sets (or with None removes) the transition into a clip, overlapping it
    /// with the clip before and moving later clips along.
    pub fn set_transition(&mut self, id: &str, want: Option<(TransitionKind, f64)>) -> OpResult {
        let c = self.clip(id).ok_or("No clip")?.clone();
        if self.locked(&c.track) { return Err("That track is locked"); }
        let prev = self.previous_clip(id).ok_or("A transition needs another clip right before this one")?.clone();
        if want.is_some() && !(matches!(c.kind, ClipKind::Media { .. }) && matches!(prev.kind, ClipKind::Media { .. })) { return Err("Transitions work between videos and pictures"); }
        if want.is_some() && c.start - prev.end() > 0.05 { return Err("Close the gap before this clip first"); }
        let had = self.active_transition(&c).is_some();
        if want.is_none() && !had { self.clip_mut(id).unwrap().transition = None; return Ok(()); }
        let d = want.map(|(_, d)| if d.is_finite() { d } else { 0.5 }.min(self.max_transition(id))).unwrap_or(0.0);
        if want.is_some() && d < 0.04 { return Err("These clips are too short for a transition"); }
        let start = prev.end() - d;
        let delta = start - c.start;
        for o in &mut self.clips { if o.track == c.track && o.id != c.id && o.start >= c.start - 0.0005 && o.id != prev.id { let m = Arc::make_mut(o); m.start = (m.start + delta).max(0.0); } }
        let m = self.clip_mut(id).unwrap();
        m.start = start;
        m.transition = want.map(|(kind, _)| Transition { kind, duration: d, from: prev.id.clone() });
        self.prune_transitions();
        Ok(())
    }

    // ---------- tracks ----------
    pub fn add_track(&mut self, kind: TrackKind) -> OpResult<String> {
        let n = self.tracks.iter().filter(|t| t.kind == kind).count();
        if n >= MAX_TRACKS_PER_KIND { return Err("That is the most tracks a project can have"); }
        let word = if kind == TrackKind::Video { "Video" } else { "Audio" };
        let num = 1 + self.tracks.iter().filter(|t| t.kind == kind).filter_map(|t| t.name.strip_prefix(word)?.trim().parse::<u32>().ok()).filter(|n| *n < 100_000).max().unwrap_or(0);
        let t = Track::new(kind, format!("{word} {num}"));
        let id = t.id.clone();
        // New video goes on top of the picture, new sound at the bottom.
        if kind == TrackKind::Video { self.tracks.insert(0, t); } else { self.tracks.push(t); }
        Ok(id)
    }
    pub fn remove_track(&mut self, id: &str) -> OpResult {
        let k = self.track(id).ok_or("No track")?.kind;
        if self.locked(id) { return Err("That track is locked"); }
        if self.tracks.iter().filter(|t| t.kind == k).count() <= 1 { return Err("A project needs at least one video and one audio track"); }
        self.tracks.retain(|t| t.id != id);
        self.clips.retain(|c| c.track != id);
        Ok(())
    }
    /// Moves a track one place up or down among tracks of its kind.
    pub fn shift_track(&mut self, id: &str, up: bool) {
        let Some(i) = self.tracks.iter().position(|t| t.id == id) else { return };
        let k = self.tracks[i].kind;
        let j = if up { (0..i).rev().find(|j| self.tracks[*j].kind == k) } else { (i + 1..self.tracks.len()).find(|j| self.tracks[*j].kind == k) };
        if let Some(j) = j { self.tracks.swap(i, j); }
    }
    pub fn remove_media(&mut self, id: &str) {
        let gone: HashSet<String> = self.clips.iter().filter(|c| c.media_id() == Some(id)).map(|c| c.id.clone()).collect();
        self.clips.retain(|c| !gone.contains(&c.id));
        self.drop_partner(&gone);
        self.media.retain(|m| m.id != id);
    }

    // ---------- captions ----------
    pub fn add_captions(&mut self, cues: &[crate::captions::Cue]) -> OpResult<usize> {
        if cues.is_empty() { return Err("No captions were found in that file"); }
        let tid = self.add_track(TrackKind::Video)?;
        let names: HashSet<String> = self.tracks.iter().map(|t| t.name.clone()).collect();
        let mut name = "Captions".to_owned(); let mut n = 2;
        while names.contains(&name) { name = format!("Captions {n}"); n += 1; }
        self.track_mut(&tid).unwrap().name = name;
        // One at a time: a caption ends when the next begins, and what is said at the same
        // moment stands in one.
        let mut line: Vec<crate::captions::Cue> = vec![];
        for q in cues {
            let q = crate::captions::Cue { start: q.start.max(0.0), ..q.clone() };
            match line.last_mut() {
                Some(l) if q.start - l.start < 0.1 => { l.text = format!("{}\n{}", l.text, q.text).chars().take(MAX_TEXT).collect(); l.end = l.end.max(q.end); continue }
                Some(l) => l.end = l.end.min(q.start),
                None => {}
            }
            line.push(q);
        }
        let mut added = 0;
        for q in line {
            if self.clips.len() >= MAX_CLIPS { break; }
            let c = Clip::new(&tid, ClipKind::Text { text: TextProps { content: q.text, ..Default::default() } }, q.start, (q.end - q.start).max(0.1));
            added += 1;
            self.clips.push(Arc::new(c));
        }
        Ok(added)
    }

    // ---------- snapping ----------
    /// Times other things line up with: clip edges, markers, the playhead, 0.
    pub fn snap_points(&self, except: &HashSet<String>, playhead: Option<f64>) -> Vec<f64> {
        let mut v = vec![0.0];
        v.extend(playhead);
        v.extend(self.markers.iter().map(|m| m.t));
        if let Some((a, b)) = self.range { v.push(a); v.push(b); }
        for c in &self.clips { if !except.contains(&c.id) { v.push(c.start); v.push(c.end()); } }
        v
    }

    /// Makes a loaded project safe: every number in range, every reference
    /// real, nothing overlapping. Returns what had to be left out.
    pub fn sanitize(&mut self) -> Vec<String> {
        let mut notes = vec![];
        self.name = self.name.chars().filter(|c| !c.is_control()).take(100).collect();
        if self.name.trim().is_empty() { self.name = "My Video".into(); }
        if !ASPECTS.iter().any(|a| a.key == self.aspect) { self.aspect = "16:9".into(); }
        if !is_safe_id(&self.theme) || self.theme.len() > 64 { self.theme = "cream".into(); }
        let mut seen = HashSet::new();
        let n = self.media.len();
        self.media.retain(|m| is_safe_id(&m.id) && seen.insert(m.id.clone()) && (crate::safety::is_safe_path(&m.path) || crate::safety::is_foreign_path(&m.path)) && crate::safety::media_kind(&m.path) == Some(m.kind));
        self.media.truncate(MAX_MEDIA);
        if self.media.len() < n { notes.push(format!("{} media entries", n - self.media.len())); }
        for m in &mut self.media {
            let m = Arc::make_mut(m);
            m.name = m.name.chars().filter(|c| !c.is_control()).take(255).collect();
            if m.name.is_empty() { m.name = crate::safety::name_of(&m.path); }
            m.duration = if m.duration.is_finite() && m.duration >= 0.001 { m.duration.min(1e6) } else { 0.0 };
            m.fps = if m.fps.is_finite() { m.fps.clamp(0.0, 1000.0) } else { 0.0 };
            m.width = m.width.min(32768); m.height = m.height.min(32768);
        }
        seen.clear();
        self.fonts.retain(|f| is_safe_id(&f.id) && seen.insert(f.id.clone()) && (crate::safety::is_safe_path(&f.path) || crate::safety::is_foreign_path(&f.path)) && crate::safety::is_font(&f.path));
        self.fonts.truncate(MAX_FONTS);
        for f in &mut self.fonts { f.name = f.name.chars().filter(|c| !c.is_control()).take(120).collect(); }
        let fonts: HashSet<String> = self.fonts.iter().map(|f| f.id.clone()).chain(BUILTIN_FONTS.iter().map(|b| b.0.to_owned())).collect();
        seen.clear();
        let (mut v, mut a) = (0, 0);
        let n = self.tracks.len();
        self.tracks.retain(|t| {
            let c = if t.kind == TrackKind::Video { &mut v } else { &mut a };
            if !is_safe_id(&t.id) || *c >= MAX_TRACKS_PER_KIND || !seen.insert(t.id.clone()) { return false; }
            *c += 1; true
        });
        if self.tracks.len() < n { notes.push(format!("{} tracks", n - self.tracks.len())); }
        for t in &mut self.tracks { t.name = t.name.chars().filter(|c| !c.is_control()).take(120).collect(); t.volume = if t.volume.is_finite() { t.volume.clamp(0.0, 2.0) } else { 1.0 }; }
        if v == 0 { self.tracks.insert(0, Track::new(TrackKind::Video, "Video 1")); }
        if a == 0 { self.tracks.push(Track::new(TrackKind::Audio, "Audio 1")); }
        // Sound tracks always sit under the pictures.
        self.tracks.sort_by_key(|t| t.kind == TrackKind::Audio);
        seen.clear();
        let kinds: HashMap<String, TrackKind> = self.tracks.iter().map(|t| (t.id.clone(), t.kind)).collect();
        let media: HashMap<String, Arc<Media>> = self.media.iter().map(|m| (m.id.clone(), m.clone())).collect();
        let n = self.clips.len();
        self.clips.retain(|c| {
            let Some(tk) = kinds.get(&c.track) else { return false };
            let ok = match c.media_id().map(|m| media.get(m)) {
                Some(None) => false,
                Some(Some(m)) => (*tk == TrackKind::Audio) == (m.kind == MediaKind::Audio) || (*tk == TrackKind::Audio && m.kind == MediaKind::Video),
                None => *tk == TrackKind::Video,
            };
            ok && is_safe_id(&c.id) && seen.insert(c.id.clone())
        });
        self.clips.truncate(MAX_CLIPS);
        if self.clips.len() < n { notes.push(format!("{} clips", n - self.clips.len())); }
        for c in &mut self.clips {
            let c = Arc::make_mut(c);
            c.sanitize();
            if let Some(t) = c.text_mut() {
                // "sys:" = a font installed on the computer, by name.
                let installed = t.font.strip_prefix("sys:").is_some_and(|n| !n.is_empty() && n.len() <= 100 && !n.chars().any(char::is_control));
                if !installed && !fonts.contains(&t.font) { t.font = "figtree".into(); }
            }
            if let Some(m) = c.media_id().and_then(|m| media.get(m)) {
                if m.kind != MediaKind::Video { c.freeze = false; }
                if m.kind == MediaKind::Image { c.speed = 1.0; c.ramp.clear(); c.reversed = false; }
                if m.kind != MediaKind::Image && m.duration > 0.0 {
                    // Slowed clips may show less of the file than the shortest clip lasts.
                    c.in_point = c.in_point.min((m.duration - MIN_CLIP * MIN_SPEED).max(0.0));
                    if !c.freeze {
                        let over = c.in_point + c.source_len() - m.duration;
                        if over > 1e-6 { c.duration = c.duration_for_source(m.duration - c.in_point).max(MIN_CLIP); c.clamp_fades(); c.in_point = c.in_point.min((m.duration - c.source_len()).max(0.0)); }
                    }
                }
            }
        }
        self.shrink_all_transitions();
        let tracks: Vec<String> = self.tracks.iter().map(|t| t.id.clone()).collect();
        for t in &tracks { self.fix_overlaps(t); }
        // Two transitions may still cover the same moment of a short clip.
        for t in &tracks {
            let row: Vec<String> = self.track_clips(t).iter().map(|c| c.id.clone()).collect();
            for w in row.windows(3) {
                let clash = { let (a, c) = (self.clip(&w[0]).unwrap(), self.clip(&w[2]).unwrap()); a.end() - c.start > 0.002 };
                if clash { self.clip_mut(&w[2]).unwrap().transition = None; self.fix_overlaps(t); }
            }
        }
        // (Moving clips apart can have ended a transition further on.)
        self.prune_transitions();
        self.markers.retain(|m| m.t.is_finite() && m.t >= 0.0 && m.t < MAX_TIME);
        self.markers.truncate(MAX_MARKERS);
        for m in &mut self.markers { m.label = m.label.chars().filter(|c| !c.is_control()).take(80).collect(); }
        self.markers.sort_by(|a, b| a.t.total_cmp(&b.t));
        self.range = self.range.filter(|(a, b)| a.is_finite() && b.is_finite() && *a >= 0.0 && b > a);
        notes
    }
    fn shrink_all_transitions(&mut self) { let t: Vec<String> = self.tracks.iter().map(|t| t.id.clone()).collect(); for t in t { self.shrink_transitions(&t); } }
}

fn mirror(e: Ease) -> Ease { match e { Ease::In => Ease::Out, Ease::Out => Ease::In, x => x } }

/// The snap point nearest to `t` within `reach`.
pub fn snap(t: f64, points: &[f64], reach: f64) -> Option<f64> {
    points.iter().copied().filter(|p| (p - t).abs() <= reach).min_by(|a, b| (a - t).abs().total_cmp(&(b - t).abs()))
}
