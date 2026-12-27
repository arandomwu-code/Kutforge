//! The mixer: what the timeline sounds like. The preview and the export both
//! play exactly what `Mixer::render` returns.
use crate::dsp::*;
use crate::ff::{AudioReader, RATE};
use kf_core::*;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

const BLOCK: usize = 480;
/// How far sound sinks under a voice.
const DUCK_DB: f64 = -14.0;

/// Noise measured per file, kept for the session.
static PROFILES: Mutex<Option<HashMap<PathBuf, NoiseProfile>>> = Mutex::new(None);
fn profile(path: &PathBuf, dur: f64) -> Option<NoiseProfile> {
    if let Some(p) = PROFILES.lock().unwrap().get_or_insert_default().get(path) { return Some(p.clone()); }
    let mut rd = AudioReader::open(path).ok()?;
    let n = 24;
    let pieces: Vec<Vec<S>> = (0..n).map(|i| { let mut b = vec![[0.0; 2]; RATE]; rd.read(((dur - 1.0).max(0.0) * i as f64 / n as f64 * RATE as f64) as i64, &mut b); b }).collect();
    let p = noise_profile(&pieces);
    PROFILES.lock().unwrap().get_or_insert_default().insert(path.clone(), p.clone());
    Some(p)
}

/// The source in blocks, so that playing backwards or searching around does
/// not make the decoder jump for every window.
struct Blocks { rd: AudioReader, kept: Vec<(i64, Vec<S>)>, last: i64, total: i64, reversed: bool }
const CHUNK: i64 = 24_000;
impl Blocks {
    fn get(&mut self, from: i64, n: usize) -> Vec<S> {
        // Backwards, sample x is counted from the end of the part in use.
        (0..n as i64).map(|i| { let k = if self.reversed { self.total - 1 - (from + i) } else { from + i }; self.one(k) }).collect()
    }
    fn one(&mut self, k: i64) -> S {
        if k < 0 { return [0.0; 2]; }
        let b = k.div_euclid(CHUNK);
        if self.last != b {
            if let Some(i) = self.kept.iter().position(|x| x.0 == b) { let x = self.kept.remove(i); self.kept.push(x); }
            else { let mut v = vec![[0.0; 2]; CHUNK as usize]; self.rd.read(b * CHUNK, &mut v); if self.kept.len() >= 4 { self.kept.remove(0); } self.kept.push((b, v)); }
            self.last = b;
        }
        self.kept.last().unwrap().1[k.rem_euclid(CHUNK) as usize]
    }
}

enum Feed { Direct(AudioReader), Stretched { src: Blocks, st: Stretch, made: std::collections::VecDeque<S>, hop: i64 } }

/// One clip while it sounds.
struct Voice { clip: Arc<Clip>, path: PathBuf, feed: Feed, denoise: Option<Denoiser>, eq: Vec<Biquad>, comp: Option<Compressor>, /** clip-local sample that comes out next */ at: i64, sharp_start: bool, sharp_end: bool, cross_in: f64, cross_out: f64 }

fn plain(c: &Clip) -> bool { c.ramp.is_empty() && c.speed == 1.0 && !c.reversed }

/// How a clip's sound begins and ends: hard against another sound or not, and for how long it
/// is blended with the one before and after.
fn edges(p: &Project, c: &Arc<Clip>) -> (bool, bool, f64, f64) {
    // Where the same recording simply carries on, a cut needs no softening.
    let joined = |x: &Clip, y: &Clip| x.media_id() == y.media_id() && plain(x) && plain(y) && (x.end() - y.start).abs() < 1e-3 && (x.in_point + x.duration - y.in_point).abs() < 1e-3 && !x.muted && !y.muted;
    let same = |o: &&Arc<Clip>| o.track == c.track && o.id != c.id;
    let cross_out = p.clips.iter().filter(same).find_map(|o| p.active_transition(o).filter(|(_, f)| f.id == c.id).map(|(t, _)| t.duration)).unwrap_or(0.0);
    (!p.clips.iter().filter(same).any(|o| joined(o, c)), !p.clips.iter().filter(same).any(|o| joined(c, o)), p.active_transition(c).map_or(0.0, |t| t.0.duration), cross_out)
}

impl Voice {
    fn new(p: &Project, c: &Arc<Clip>, at: i64) -> Option<Voice> {
        let m = p.clip_media(c)?;
        let rd = match AudioReader::open(&m.path) { Ok(r) => r, Err(e) => { if e != crate::ff::SILENT { crate::ff::note_short(&m.path, 0.0); } return None } };
        let a = &c.audio;
        let denoise = if a.denoise { profile(&m.path, m.duration).map(|x| Denoiser::new(x, a.denoise_strength / 100.0)) } else { None };
        let mut eq = vec![];
        if a.low_cut { eq.push(Biquad::high_pass(85.0, 0.707)); }
        if a.eq_low != 0.0 { eq.push(Biquad::shelf(140.0, a.eq_low, false)); }
        if a.eq_mid != 0.0 { eq.push(Biquad::peak(1200.0, 0.6, a.eq_mid)); }
        if a.eq_high != 0.0 { eq.push(Biquad::shelf(6000.0, a.eq_high, true)); }
        let (sharp_start, sharp_end, cross_in, cross_out) = edges(p, c);
        let mut v = Voice {
            sharp_start, sharp_end, cross_in, cross_out,
            feed: if plain(c) { Feed::Direct(rd) } else { Feed::Stretched { src: Blocks { rd, kept: vec![], last: i64::MIN, total: ((c.in_point * 2.0 + c.source_len()) * RATE as f64) as i64, reversed: c.reversed }, st: Stretch::new(), made: Default::default(), hop: 0 } },
            denoise, eq, comp: a.compress.then(|| Compressor::new(a.compress_amount / 100.0)), at, clip: c.clone(), path: m.path.clone(),
        };
        // Run the filters in, so starting in the middle sounds like having played up to it.
        let run = 4096 + if v.denoise.is_some() { 4096 } else { 0 };
        if at > 0 || v.denoise.is_some() {
            let from = (at - run).max(if v.denoise.is_some() { -(DENOISE_DELAY as i64) } else { 0 });
            v.start(from);
            let mut b = vec![[0.0; 2]; (at - from).max(0) as usize];
            v.at = from; v.raw(&mut b);
        } else { v.start(at); }
        v.at = at;
        Some(v)
    }
    fn start(&mut self, at: i64) { if let Feed::Stretched { hop, .. } = &mut self.feed { *hop = at.div_euclid(STRETCH_HOP as i64) - 1; } self.at = at; }
    /// Source sound for the next samples, filtered but without volume.
    fn raw(&mut self, out: &mut [S]) {
        let c = &self.clip;
        let ahead = if self.denoise.is_some() { DENOISE_DELAY as i64 } else { 0 };
        let at = self.at + ahead;
        match &mut self.feed {
            Feed::Direct(rd) => rd.read((c.in_point * RATE as f64).round() as i64 + at, out),
            Feed::Stretched { src, st, made, hop } => {
                while made.len() < out.len() + STRETCH_HOP * 2 && (*hop + 1) * (STRETCH_HOP as i64) < at + out.len() as i64 {
                    let first = made.is_empty() && *hop * (STRETCH_HOP as i64) < at;
                    *hop += 1;
                    let t = *hop * STRETCH_HOP as i64;
                    let want = ((c.in_point + c.source_span(t as f64 / RATE as f64)) * RATE as f64).round() as i64;
                    let mut n = st.next(want, &mut |a, n| src.get(a, n));
                    // The first piece may begin before the moment wanted.
                    if first && t < at { let cut = ((at - t) as usize).min(n.len()); n.drain(..cut); }
                    made.extend(n);
                }
                for s in out.iter_mut() { *s = made.pop_front().unwrap_or([0.0; 2]); }
            }
        }
        if let Some(d) = &mut self.denoise { for s in out.iter_mut() { *s = d.run(*s); } }
        for f in &mut self.eq { for s in out.iter_mut() { f.run(s); } }
        if let Some(k) = &mut self.comp { for s in out.iter_mut() { k.run(s); } }
        self.at += out.len() as i64;
    }
    fn gain(&self, n: i64) -> S {
        let c = &self.clip;
        let t = n as f64 / RATE as f64;
        let mut g = c.param(Param::Volume, t) / 100.0 * c.fade_at(t);
        let left = c.duration - t;
        // Two milliseconds take the click out of a hard cut.
        if self.sharp_start && t < 0.002 { g *= (t / 0.002).max(0.0); }
        if self.sharp_end && left < 0.002 { g *= (left / 0.002).max(0.0); }
        if t < self.cross_in { g *= (t / self.cross_in * std::f64::consts::FRAC_PI_2).sin(); }
        if left < self.cross_out { g *= (left / self.cross_out * std::f64::consts::FRAC_PI_2).max(0.0).sin(); }
        let p = c.param(Param::Pan, t) / 100.0;
        [(g * (1.0 - p.max(0.0))) as f32, (g * (1.0 + p.min(0.0))) as f32]
    }
}

pub struct Mixer { p: Arc<Project>, voices: Vec<Voice>, at: i64, lim: Limiter, fifo: std::collections::VecDeque<S>, duck: f64, /** clips whose sound could not be opened, and the file they had */ dumb: HashMap<String, PathBuf>, /** everything is turned up or down by this (export loudness) */ pub gain: f32 }
impl Mixer {
    pub fn new(p: Arc<Project>, t: f64) -> Mixer {
        let mut m = Mixer { p, voices: vec![], at: 0, lim: Limiter::new(0.89), fifo: Default::default(), duck: 0.0, dumb: HashMap::new(), gain: 1.0 };
        m.seek(t);
        m
    }
    pub fn seek(&mut self, t: f64) {
        self.at = (t.max(0.0) * RATE as f64).round() as i64;
        self.voices.clear(); self.fifo.clear(); self.lim = Limiter::new(0.89);
        self.duck = 0.0;
        // Fill the limiter's look-ahead.
        let mut b = [[0.0; 2]; LOOK];
        self.block(&mut b);
        for s in b { self.lim.run(s); }
    }
    /// The project changed while playing: keep what still fits.
    pub fn update(&mut self, p: Arc<Project>) {
        self.voices.retain(|v| p.clip(&v.clip.id).is_some_and(|c| Arc::ptr_eq(c, &v.clip) || **c == *v.clip) && p.clip_media(&v.clip).is_some_and(|m| m.path == v.path));
        // A neighbour or a transition may have come or gone.
        for v in &mut self.voices { (v.sharp_start, v.sharp_end, v.cross_in, v.cross_out) = edges(&p, &v.clip); }
        self.dumb.retain(|id, f| p.clip(id).and_then(|c| p.clip_media(c)).is_some_and(|m| m.path == *f));
        self.p = p;
    }
    pub fn position(&self) -> f64 { (self.at - LOOK as i64 - self.fifo.len() as i64) as f64 / RATE as f64 }

    /// Mixes the next samples, before the limiter.
    fn block(&mut self, out: &mut [S]) {
        let (a, b) = (self.at, self.at + out.len() as i64);
        let s = |t: f64| (t * RATE as f64).round() as i64;
        out.fill([0.0; 2]);
        self.voices.retain(|v| s(v.clip.end()) > a);
        let p = self.p.clone();
        for c in &p.clips {
            if s(c.start) < b && s(c.end()) > a && p.clip_audible(c) && !self.voices.iter().any(|v| v.clip.id == c.id) && !self.dumb.contains_key(&c.id) {
                let local = (a - s(c.start)).max(0);
                match Voice::new(&p, c, local) { Some(v) => self.voices.push(v),
                    // Looking again in every block would take longer than the sound does.
                    None => { self.dumb.insert(c.id.clone(), p.clip_media(c).map(|m| m.path.clone()).unwrap_or_default()); } }
            }
        }
        let any_duck = p.tracks.iter().any(|t| t.duck);
        let mut lead = 0f32;
        let mut under = vec![[0.0f32; 2]; if any_duck { out.len() } else { 0 }];
        for v in &mut self.voices {
            if !p.clip_audible(&v.clip) { continue; }
            let Some(tr) = p.track(&v.clip.track) else { continue };
            let (cs, ce) = (s(v.clip.start), s(v.clip.end()));
            let (x, y) = (a.max(cs), b.min(ce));
            if y <= x { continue; }
            let mut buf = vec![[0.0; 2]; (y - x) as usize];
            v.at = x - cs;
            v.raw(&mut buf);
            let dst = if tr.duck { &mut under } else { &mut *out };
            let tv = tr.volume as f32;
            for (k, part) in buf.chunks(32).enumerate() {
                let n = x - cs + k as i64 * 32;
                let (g0, g1) = (v.gain(n), v.gain(n + part.len() as i64));
                for (i, sm) in part.iter().enumerate() {
                    let f = i as f32 / part.len() as f32;
                    let d = &mut dst[(x - a) as usize + k * 32 + i];
                    for ch in 0..2 { let val = sm[ch] * (g0[ch] + (g1[ch] - g0[ch]) * f) * tv; d[ch] += val; if !tr.duck { lead = lead.max(val.abs()); } }
                }
            }
        }
        if any_duck {
            // -40 dB of anything else counts as somebody speaking.
            let want = if lead > 0.01 { DUCK_DB } else { 0.0 };
            let k = 1.0 - (-(out.len() as f64) / RATE as f64 / if want < self.duck { 0.09 } else { 0.55 }).exp();
            let next = self.duck + (want - self.duck) * k;
            let (g0, g1) = (db(self.duck) as f32, db(next) as f32);
            let n = out.len() as f32;
            for (i, (o, u)) in out.iter_mut().zip(&under).enumerate() { let g = g0 + (g1 - g0) * i as f32 / n; o[0] += u[0] * g; o[1] += u[1] * g; }
            self.duck = next;
        }
        self.at = b;
    }
    pub fn render(&mut self, out: &mut [S]) {
        let mut n = 0;
        while n < out.len() {
            if self.fifo.is_empty() {
                let mut b = [[0.0; 2]; BLOCK];
                self.block(&mut b);
                for s in b { let g = self.gain; let o = self.lim.run([s[0] * g, s[1] * g]); self.fifo.push_back(o); }
            }
            while n < out.len() { let Some(s) = self.fifo.pop_front() else { break }; out[n] = s; n += 1; }
        }
    }
}

/// Peaks of a file for the timeline: `per_second` values from 0 to 255.
pub struct Waveform { pub per_second: f64, pub peaks: Vec<u8> }
pub const WAVE_RATE: usize = 100;
pub fn waveform(path: &std::path::Path, dur: f64, stop: &dyn Fn() -> bool) -> Result<Waveform, String> {
    let mut rd = AudioReader::open(path)?;
    let n = RATE / WAVE_RATE;
    let total = ((dur * WAVE_RATE as f64).ceil() as usize).clamp(1, 100 * 3600 * WAVE_RATE);
    let mut b = vec![[0.0f32; 2]; n * 50];
    let mut peaks = Vec::with_capacity(total);
    let mut pos = 0i64;
    while peaks.len() < total {
        if stop() { return Err("stopped".into()); }
        rd.read(pos, &mut b); pos += b.len() as i64;
        // Square root: quiet speech stays visible.
        for c in b.chunks(n) { let p = c.iter().fold(0f32, |m, s| m.max(s[0].abs()).max(s[1].abs())); peaks.push((p.min(1.0).sqrt() * 255.0) as u8); }
    }
    peaks.truncate(total);
    Ok(Waveform { per_second: WAVE_RATE as f64, peaks })
}
