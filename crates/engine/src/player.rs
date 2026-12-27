//! Plays the timeline's sound and is the clock everything else follows: the
//! picture shows what the loudspeaker is saying. Without a sound device the
//! computer's own clock takes over.
use crate::ff::RATE;
use crate::mix::Mixer;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use kf_core::Project;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering::*};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

const RING: usize = 1 << 15;
struct Shared {
    /// Finished samples, both channels packed in one number.
    ring: Vec<AtomicU64>,
    head: AtomicUsize,
    tail: AtomicUsize,
    flush: AtomicBool,
    flush_to: AtomicUsize,
    /// Sound may flow. Off while paused.
    /// The play that sound is ready for; it runs while that is still the `turn`. (With a mere
    /// yes or no, the worker could start the sound again that a pause had just stopped.)
    run: AtomicU64, turn: AtomicU64,
    /// Waiting for a picture: silent, and time stands still.
    hold: AtomicBool,
    played: AtomicU64,
    /// Sound may run this far (in samples played) before somebody has to look at
    /// the picture again: a window that hangs must not be left behind.
    lease: AtomicU64,
    /// Nobody can see the window: sound runs without looks.
    away: AtomicBool,
    base: AtomicU64,
    rate: AtomicU32,
    /// When the device last asked for sound, how much, and how far ahead it is.
    beat: Mutex<(Instant, f64, f64)>,
    peak: [AtomicU32; 2],
    /// The last sample given out, and whether the one before was silence: stopping
    /// and starting in the middle of a wave would click.
    last: AtomicU64,
    quiet: AtomicBool,
    device: AtomicBool,
    lost: AtomicBool,
}
enum Cmd { Away(Box<dyn Fn() -> bool + Send>), Play(Arc<Project>, f64, u64), Update(Arc<Project>), Pause, Quit }

pub struct Player { sh: Arc<Shared>, tx: mpsc::Sender<Cmd>, playing: bool, at: f64 }

const FADE: usize = 144;
fn pack(s: [f32; 2]) -> u64 { (s[0].to_bits() as u64) << 32 | s[1].to_bits() as u64 }
fn unpack(v: u64) -> [f32; 2] { [f32::from_bits((v >> 32) as u32), f32::from_bits(v as u32)] }

impl Shared {
    /// The device's side. Never waits for anything.
    fn pull(&self, frames: usize, latency: f64, mut put: impl FnMut(usize, [f32; 2])) {
        if self.flush.swap(false, AcqRel) { self.tail.store(self.flush_to.load(Acquire), Release); }
        let go = self.runs() && !self.hold.load(Acquire);
        let (tail, head) = (self.tail.load(Relaxed), self.head.load(Acquire));
        let left = if self.away.load(Relaxed) { u64::MAX } else { self.lease.load(Acquire).saturating_sub(self.played.load(Acquire)) };
        let n = if go { frames.min(head.wrapping_sub(tail)).min(left.min(1 << 30) as usize) } else { 0 };
        let mut pk = [0f32; 2]; let mut last = unpack(self.last.load(Relaxed)); let fresh = self.quiet.load(Relaxed) && n > 0;
        for i in 0..n { let s = unpack(self.ring[tail.wrapping_add(i) % RING].load(Relaxed)); let g = if fresh { (i as f32 / FADE as f32).min(1.0) } else { 1.0 }; let s = [s[0] * g, s[1] * g]; pk = [pk[0].max(s[0].abs()), pk[1].max(s[1].abs())]; last = s; put(i, s); }
        for i in n..frames { let g = (1.0 - (i - n) as f32 / FADE as f32).max(0.0); put(i, [last[0] * g, last[1] * g]); }
        if n < frames { last = [0.0; 2]; }
        self.last.store(pack(last), Relaxed); if frames > 0 { self.quiet.store(n < frames, Relaxed); }
        self.tail.store(tail.wrapping_add(n), Release);
        if n > 0 { self.played.fetch_add(n as u64, AcqRel); }
        for c in 0..2 { self.peak[c].store(f32::from_bits(self.peak[c].load(Relaxed)).max(pk[c]).to_bits(), Relaxed); }
        if let Ok(mut b) = self.beat.try_lock() { *b = (Instant::now(), n as f64 / self.rate.load(Relaxed) as f64, latency); }
    }
}

impl Shared {
    /// The device's rate, with everything that counts in samples of it changed over: what was
    /// played so far becomes part of the start. Whoever asks for the time waits meanwhile.
    fn recount(&self, old: u32, new: u32) {
        let mut b = self.beat.lock().unwrap_or_else(|e| e.into_inner());
        let played = self.played.swap(0, AcqRel); let lease = self.lease.load(Acquire);
        self.base.store((f64::from_bits(self.base.load(Acquire)) + played as f64 / old as f64).to_bits(), Release);
        if lease != u64::MAX { self.lease.store((lease.saturating_sub(played) as f64 / old as f64 * new as f64) as u64, Release); }
        self.rate.store(new, Release); *b = (Instant::now(), 0.0, 0.0);
    }
}
impl Shared { fn runs(&self) -> bool { self.run.load(Acquire) == self.turn.load(Acquire) } }
/// How often the computer is asked whether another device was chosen.
const ASK: Duration = Duration::from_millis(800);

/// Changes the sample rate for devices that do not run at 48 kHz.
struct Resampler { step: f64, pos: f64, hist: Vec<[f32; 2]>, taps: Vec<[f32; TAPS]> }
const TAPS: usize = 32;
const PHASES: usize = 256;
impl Resampler {
    fn new(to: u32) -> Resampler {
        let step = RATE as f64 / to as f64;
        let cut = (1.0 / step).min(1.0) * 0.96;
        let taps = (0..=PHASES).map(|p| {
            let f = p as f64 / PHASES as f64;
            let mut t = [0f32; TAPS]; let mut sum = 0.0;
            for (i, v) in t.iter_mut().enumerate() { let x = i as f64 - (TAPS / 2 - 1) as f64 - f; let w = 0.5 + 0.5 * (std::f64::consts::PI * x / (TAPS / 2) as f64).cos(); let s = if x.abs() < 1e-9 { 1.0 } else { (std::f64::consts::PI * x * cut).sin() / (std::f64::consts::PI * x * cut) }; let y = s * w * cut; *v = y as f32; sum += y; }
            t.map(|v| v / sum as f32)
        }).collect();
        Resampler { step, pos: 0.0, hist: vec![[0.0; 2]; TAPS], taps }
    }
    fn run(&mut self, m: &mut Mixer, out: &mut Vec<[f32; 2]>, n: usize) {
        let mut b = [[0.0; 2]; 256];
        for _ in 0..n {
            while self.pos as usize + TAPS > self.hist.len() { m.render(&mut b); self.hist.extend(b); }
            let i = self.pos as usize; let t = &self.taps[((self.pos - i as f64) * PHASES as f64) as usize];
            let mut s = [0f32; 2];
            for (k, w) in t.iter().enumerate() { let h = self.hist[i + k]; s[0] += h[0] * w; s[1] += h[1] * w; }
            out.push(s); self.pos += self.step;
        }
        let k = self.pos as usize; self.hist.drain(..k); self.pos -= k as f64;
    }
}

/// Without speakers, Linux's sound library would write a page of complaints into the
/// system's journal at every try, which is every five seconds.
#[cfg(target_os = "linux")]
fn hush() {
    #[link(name = "asound")]
    unsafe extern "C" { fn snd_lib_error_set_handler(f: Option<unsafe extern "C" fn()>) -> std::ffi::c_int; }
    unsafe extern "C" fn nothing() {}
    // SAFETY: the function given takes no notice of what it is called with, which C allows on every system Kutforge is built for.
    unsafe { snd_lib_error_set_handler(Some(nothing)); }
}
/// Where the sound goes. Tests put pretended devices in the place of the real ones.
trait Speakers {
    /// The device the computer plays through right now. None: it is not said, because
    /// what was opened follows by itself (Linux: the sound server moves its streams).
    fn chosen(&mut self) -> Option<String>;
    /// Opens that device: what keeps the sound going, and which one it is. `ready` is told
    /// the device's rate before the first sound is asked for.
    fn open(&mut self, sh: &Arc<Shared>, ready: &mut dyn FnMut(u32)) -> Option<(Box<dyn std::any::Any>, Option<String>)>;
}
struct Real;
impl Real { fn name(d: &cpal::Device) -> Option<String> { if cfg!(windows) { d.id().ok().map(|i| i.to_string()) } else { None } } }
impl Speakers for Real {
    fn chosen(&mut self) -> Option<String> { if !cfg!(windows) { return None; } Self::name(&cpal::default_host().default_output_device()?) }
    fn open(&mut self, sh: &Arc<Shared>, ready: &mut dyn FnMut(u32)) -> Option<(Box<dyn std::any::Any>, Option<String>)> {
        let dev = cpal::default_host().default_output_device()?; let name = Self::name(&dev);
        open(sh, dev, ready).map(|s| (Box::new(s) as Box<dyn std::any::Any>, name))
    }
}
fn open(sh: &Arc<Shared>, dev: cpal::Device, ready: &mut dyn FnMut(u32)) -> Option<cpal::Stream> {
    #[cfg(target_os = "linux")] hush();
    let def = dev.default_output_config().ok()?;
    // 48 kHz if the device can, else whatever it runs at.
    let best = dev.supported_output_configs().ok()?.filter(|c| c.channels() == def.channels() && c.sample_format() == def.sample_format() && c.min_sample_rate() <= RATE as u32 && c.max_sample_rate() >= RATE as u32).map(|c| c.with_sample_rate(RATE as u32)).next().unwrap_or(def.clone());
    for cfg in [best, def] {
        let ch = cfg.channels() as usize;
        if ch == 0 { continue; }
        fn build<T: cpal::SizedSample + cpal::FromSample<f32>>(dev: &cpal::Device, cfg: &cpal::StreamConfig, ch: usize, sh: Arc<Shared>) -> Option<cpal::Stream> {
            let e = sh.clone();
            dev.build_output_stream(cfg, move |out: &mut [T], info: &cpal::OutputCallbackInfo| {
                let ts = info.timestamp();
                let lat = ts.playback.duration_since(&ts.callback).unwrap_or_default().as_secs_f64().min(0.5);
                let n = out.len() / ch;
                sh.pull(n, lat, |i, s| { let o = &mut out[i * ch..(i + 1) * ch]; if ch == 1 { o[0] = T::from_sample((s[0] + s[1]) * 0.5); } else { o[0] = T::from_sample(s[0]); o[1] = T::from_sample(s[1]); for x in &mut o[2..] { *x = T::from_sample(0.0); } } });
            }, move |x| if !matches!(x, cpal::StreamError::BufferUnderrun) { e.lost.store(true, Release) }, None).ok()
        }
        let c = cfg.config();
        let st = match cfg.sample_format() {
            cpal::SampleFormat::F32 => build::<f32>(&dev, &c, ch, sh.clone()), cpal::SampleFormat::I16 => build::<i16>(&dev, &c, ch, sh.clone()),
            cpal::SampleFormat::I32 => build::<i32>(&dev, &c, ch, sh.clone()), cpal::SampleFormat::U8 => build::<u8>(&dev, &c, ch, sh.clone()), _ => None,
        };
        if let Some(s) = st { ready(cfg.sample_rate()); if s.play().is_ok() { return Some(s); } }
    }
    None
}

fn worker(sh: Arc<Shared>, rx: mpsc::Receiver<Cmd>, mut out: Option<Box<dyn Speakers>>) {
    let mut stream = out.as_mut().and_then(|o| o.open(&sh, &mut |r| sh.rate.store(r, Release)));
    sh.device.store(stream.is_some(), Release);
    let mut mix: Option<(Mixer, Resampler)> = None;
    let mut buf = vec![];
    let mut fake = Instant::now();
    let mut away: Option<Box<dyn Fn() -> bool + Send>> = None;
    let mut retry = Instant::now();
    let mut asked = Instant::now();
    // The project being heard, and how soon to try again: a Bluetooth device that has
    // just been chosen can need a moment.
    let mut heard: Option<Arc<Project>> = None;
    let mut soon = 0;
    let mut turn = 0;
    loop {
        let wait = if mix.is_some() { Duration::from_millis(8) } else { Duration::from_millis(250) };
        let mut cmd = rx.recv_timeout(wait).ok();
        while let Some(c) = cmd {
            match c {
                Cmd::Quit => return, Cmd::Away(f) => away = Some(f),
                Cmd::Pause => { mix = None; }
                Cmd::Update(p) => if let Some((m, _)) = &mut mix { heard = Some(p.clone()); m.update(p); },
                Cmd::Play(p, t, n) => { turn = n; heard = Some(p.clone()); mix = Some((Mixer::new(p, t), Resampler::new(sh.rate.load(Acquire)))); fake = Instant::now(); sh.flush_to.store(sh.head.load(Acquire), Release); sh.flush.store(true, Release); sh.played.store(0, Release); }
            }
            cmd = rx.try_recv().ok();
        }
        if let Some(out) = &mut out {
            // Headphones or a Bluetooth device were chosen while the old one goes on working:
            // nobody says so, it has to be asked.
            let moved = asked.elapsed() > ASK && { asked = Instant::now(); stream.as_ref().is_some_and(|s| s.1.is_some()) && out.chosen().is_some_and(|c| stream.as_ref().is_some_and(|s| s.1.as_ref() != Some(&c))) };
            // Or they were pulled out, and the old one is gone.
            let lost = sh.lost.swap(false, AcqRel);
            if moved || lost { soon = 10; }
            if moved || lost || (stream.is_none() && retry.elapsed() > if soon > 0 { ASK } else { Duration::from_secs(5) }) {
                soon = if soon > 0 { soon - 1 } else { 0 };
                retry = Instant::now(); drop(stream.take()); sh.lost.store(false, Release);
                stream = out.open(&sh, &mut |new| {
                    let old = sh.rate.load(Acquire); if new == old { return; }
                    // What lies ready was made for the old rate.
                    sh.recount(old, new);
                    if let (Some((m, r)), Some(p)) = (&mut mix, &heard) { *m = Mixer::new(p.clone(), f64::from_bits(sh.base.load(Acquire))); *r = Resampler::new(new); sh.flush_to.store(sh.head.load(Acquire), Release); sh.flush.store(true, Release); }
                });
                if stream.is_some() { soon = 0; } fake = Instant::now();
                sh.device.store(stream.is_some(), Release);
            }
        }
        if let (Some(f), true) = (&away, mix.is_some()) { sh.away.store(f(), Relaxed); }
        let rate = sh.rate.load(Acquire) as usize;
        if let Some((m, r)) = &mut mix {
            // About a seventh of a second ahead: edits are heard at once.
            let tail = if sh.flush.load(Acquire) { sh.flush_to.load(Acquire) } else { sh.tail.load(Acquire) };
            let head = sh.head.load(Relaxed);
            let have = head.wrapping_sub(tail);
            let want = (rate / 7).min(RING - 1024);
            if have < want {
                buf.clear();
                if rate == RATE { buf.resize(want - have, [0.0; 2]); m.render(&mut buf); } else { r.run(m, &mut buf, want - have); }
                for (i, s) in buf.iter().enumerate() { sh.ring[head.wrapping_add(i) % RING].store(pack(*s), Relaxed); }
                sh.head.store(head.wrapping_add(buf.len()), Release);
                sh.run.store(turn, Release);
            }
        }
        if stream.is_none() {
            // Nobody asks for sound: take it at the speed it would play.
            let n = (fake.elapsed().as_secs_f64() * rate as f64) as usize;
            if n > 0 { fake += Duration::from_secs_f64(n as f64 / rate as f64); sh.pull(n.min(rate / 5), 0.0, |_, _| {}); }
        }
    }
}

impl Player {
    /// `sound: false` = never touch a device (tests).
    pub fn new(sound: bool) -> Player { Self::with(move || sound.then(|| Box::new(Real) as Box<dyn Speakers>)) }
    fn with(out: impl FnOnce() -> Option<Box<dyn Speakers>> + Send + 'static) -> Player {
        let sh = Arc::new(Shared {
            ring: (0..RING).map(|_| AtomicU64::new(0)).collect(), head: AtomicUsize::new(0), tail: AtomicUsize::new(0), flush: AtomicBool::new(false), flush_to: AtomicUsize::new(0), run: AtomicU64::new(0), turn: AtomicU64::new(1), hold: AtomicBool::new(false),
            played: AtomicU64::new(0), lease: AtomicU64::new(u64::MAX), away: AtomicBool::new(false), base: AtomicU64::new(0), rate: AtomicU32::new(RATE as u32), beat: Mutex::new((Instant::now(), 0.0, 0.0)), peak: [AtomicU32::new(0), AtomicU32::new(0)], last: AtomicU64::new(0), quiet: AtomicBool::new(true), device: AtomicBool::new(false), lost: AtomicBool::new(false),
        });
        let (tx, rx) = mpsc::channel();
        let s = sh.clone();
        let _ = std::thread::Builder::new().name("kf-sound".into()).spawn(move || worker(s, rx, out()));
        Player { sh, tx, playing: false, at: 0.0 }
    }
    pub fn play(&mut self, p: Arc<Project>, t: f64) { self.start(p, t, false); }
    /// Like `play`, but the sound waits for `hold(false)`: it is ready to go, and
    /// starts together with the picture.
    pub fn cue(&mut self, p: Arc<Project>, t: f64) { self.start(p, t, true); }
    fn start(&mut self, p: Arc<Project>, t: f64, wait: bool) {
        let turn = self.sh.turn.fetch_add(1, AcqRel) + 1; self.sh.hold.store(wait, Release);
        self.sh.lease.store(if wait { 0 } else { u64::MAX }, Release);
        self.sh.played.store(0, Release); self.sh.base.store(t.to_bits(), Release);
        self.at = t; self.playing = true;
        let _ = self.tx.send(Cmd::Play(p, t, turn));
    }
    pub fn pause(&mut self) { if self.playing { self.at = self.time(); self.playing = false; self.sh.turn.fetch_add(1, AcqRel); self.sh.hold.store(false, Release); let _ = self.tx.send(Cmd::Pause); } }
    pub fn update(&self, p: Arc<Project>) { if self.playing { let _ = self.tx.send(Cmd::Update(p)); } }
    /// The picture has been looked at and is right: sound may run for `secs` more.
    pub fn allow(&self, secs: f64) { let _one = self.sh.beat.lock().unwrap_or_else(|e| e.into_inner()); self.sh.lease.store(self.sh.played.load(Acquire) + (secs * self.sh.rate.load(Acquire) as f64) as u64, Release); }
    /// How to find out (from another thread) that the window cannot be seen.
    pub fn when_away(&self, f: impl Fn() -> bool + Send + 'static) { let _ = self.tx.send(Cmd::Away(Box::new(f))); }
    /// Stops time (and sound) while a picture is not ready yet.
    pub fn hold(&self, on: bool) { self.sh.hold.store(on, Release); }
    pub fn held(&self) -> bool { self.sh.hold.load(Acquire) }
    pub fn playing(&self) -> bool { self.playing }
    /// What is being heard right now.
    pub fn time(&mut self) -> f64 {
        if !self.playing { return self.at; }
        let beat = self.sh.beat.lock().unwrap_or_else(|e| e.into_inner());
        let base = f64::from_bits(self.sh.base.load(Acquire));
        let played = self.sh.played.load(Acquire) as f64 / self.sh.rate.load(Acquire) as f64;
        if !self.sh.runs() || self.sh.flush.load(Acquire) { return self.at; }
        let (when, len, lat) = *beat; drop(beat);
        // The device takes sound in gulps: between them the clock runs on by itself.
        let t = base + played - len + when.elapsed().as_secs_f64().min(len) - lat;
        // Never backwards.
        self.at = t.max(self.at).max(base);
        self.at
    }
    pub fn has_device(&self) -> bool { self.sh.device.load(Acquire) }
    /// Loudest sample per channel since the last call.
    pub fn peaks(&self) -> [f32; 2] { [0, 1].map(|c| f32::from_bits(self.sh.peak[c].swap(0, Relaxed))) }
}
impl Drop for Player { fn drop(&mut self) { let _ = self.tx.send(Cmd::Quit); } }

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn clock_runs_at_real_speed_and_holds() {
        let mut p = Player::new(false);
        p.play(Arc::new(Project::default()), 3.0);
        std::thread::sleep(Duration::from_millis(100));
        let (a, t0) = (p.time(), Instant::now()); let mut last = a;
        while t0.elapsed() < Duration::from_millis(1000) { let t = p.time(); assert!(t >= last); assert!(t - last < 0.06, "jump {}", t - last); last = t; std::thread::sleep(Duration::from_millis(3)); }
        let run = (p.time() - a) / t0.elapsed().as_secs_f64(); assert!((run - 1.0).abs() < 0.06, "{run}");
        p.hold(true); std::thread::sleep(Duration::from_millis(60)); let h = p.time(); std::thread::sleep(Duration::from_millis(200)); assert!((p.time() - h).abs() < 0.02);
        p.hold(false); std::thread::sleep(Duration::from_millis(200)); assert!(p.time() > h + 0.1);
        p.pause(); let q = p.time(); std::thread::sleep(Duration::from_millis(50)); assert_eq!(q, p.time());
        p.play(Arc::new(Project::default()), 1.0); assert!(p.time() < 1.1);
    }
    /// A pretended computer: which device is chosen, and whether that one can be opened.
    struct Desk { chosen: &'static str, works: bool, opened: Vec<&'static str>, now: Option<Arc<AtomicBool>> }
    struct Fake(Arc<Mutex<Desk>>);
    struct Runs(Arc<AtomicBool>, Option<std::thread::JoinHandle<()>>);
    impl Drop for Runs { fn drop(&mut self) { self.0.store(false, Release); let _ = self.1.take().unwrap().join(); } }
    fn rate_of(n: &str) -> u32 { if n == "bluetooth" { 44100 } else { 48000 } }
    impl Speakers for Fake {
        fn chosen(&mut self) -> Option<String> { Some(self.0.lock().unwrap().chosen.into()) }
        fn open(&mut self, sh: &Arc<Shared>, ready: &mut dyn FnMut(u32)) -> Option<(Box<dyn std::any::Any>, Option<String>)> {
            let mut d = self.0.lock().unwrap(); if !d.works { return None; } let n = d.chosen; d.opened.push(n);
            assert!(d.now.as_ref().is_none_or(|x| !x.load(Acquire)), "two devices at once");
            let on = Arc::new(AtomicBool::new(true)); d.now = Some(on.clone()); let (sh, go, rate) = (sh.clone(), on.clone(), rate_of(n)); ready(rate);
            let t = std::thread::spawn(move || { let (t0, mut done) = (Instant::now(), 0usize); while go.load(Acquire) { let due = (t0.elapsed().as_secs_f64() * rate as f64) as usize; sh.pull(due - done, 0.0, |_, _| {}); done = due; std::thread::sleep(Duration::from_millis(5)); } });
            Some((Box::new(Runs(on, Some(t))), Some(n.into())))
        }
    }
    /// Another device is chosen while the old one goes on working: sound moves over, and time
    /// neither jumps nor stops, although the new one counts at another rate.
    #[test]
    fn sound_follows_the_chosen_device() {
        let desk = Arc::new(Mutex::new(Desk { chosen: "speakers", works: true, opened: vec![], now: None })); let d = desk.clone();
        let mut p = Player::with(move || Some(Box::new(Fake(d)) as Box<dyn Speakers>)); p.play(Arc::new(Project::default()), 100.0);
        let run = |p: &mut Player, secs: f64| { let (a, t0) = (p.time(), Instant::now()); let mut last = a; while t0.elapsed().as_secs_f64() < secs { let t = p.time(); assert!(t >= last && t - last < 0.35, "from {last} to {t}"); last = t; std::thread::sleep(Duration::from_millis(3)); } let (got, want) = (p.time() - a, t0.elapsed().as_secs_f64()); assert!((got - want).abs() < 0.3, "{got} s in {want} s"); };
        run(&mut p, 2.0); assert_eq!(desk.lock().unwrap().opened, ["speakers"]);
        desk.lock().unwrap().chosen = "bluetooth"; run(&mut p, 2.5); assert_eq!(desk.lock().unwrap().opened, ["speakers", "bluetooth"]);
        desk.lock().unwrap().chosen = "speakers"; run(&mut p, 2.5); assert_eq!(desk.lock().unwrap().opened, ["speakers", "bluetooth", "speakers"]);
        // Chosen, but not awake yet: tried again soon, and time goes on meanwhile.
        { let mut d = desk.lock().unwrap(); d.chosen = "bluetooth"; d.works = false; } run(&mut p, 2.0); assert!(!p.has_device());
        desk.lock().unwrap().works = true; run(&mut p, 1.5); assert!(p.has_device()); assert_eq!(desk.lock().unwrap().opened.last(), Some(&"bluetooth"));
        // Paused, too: ready before the next play.
        p.pause(); desk.lock().unwrap().chosen = "speakers"; std::thread::sleep(Duration::from_millis(1500)); assert_eq!(desk.lock().unwrap().opened.last(), Some(&"speakers")); p.play(Arc::new(Project::default()), 5.0); assert!((p.time() - 5.0).abs() < 0.1); run(&mut p, 0.5);
    }
    /// The worker can be in the middle of mixing when pause is pressed: what it has ready then
    /// must not start the sound again.
    #[test]
    fn a_pause_stays_a_pause() {
        let mut p = Player::new(false); p.play(Arc::new(Project::default()), 5.0); std::thread::sleep(Duration::from_millis(150)); let before = p.sh.turn.load(Acquire); assert!(p.sh.runs());
        p.pause(); p.sh.run.store(before, Release); let a = p.sh.played.load(Acquire); p.sh.pull(480, 0.0, |_, s| assert_eq!(s, [0.0; 2])); assert_eq!(p.sh.played.load(Acquire), a);
        p.play(Arc::new(Project::default()), 9.0); p.sh.run.store(before, Release); assert!(!p.sh.runs() || p.time() >= 9.0); std::thread::sleep(Duration::from_millis(300)); assert!(p.sh.runs() && p.time() > 9.05);
    }
    #[test]
    fn resampler_keeps_pitch_and_level() {
        use kf_core::*;
        let d = std::env::temp_dir().join("kf5-media"); std::fs::create_dir_all(&d).unwrap(); let f = d.join("rs.wav");
        // A 1 kHz sine as a hand-made WAV file.
        let n = 48000 * 3u32; let mut w = b"RIFF".to_vec(); w.extend((36 + n * 2).to_le_bytes()); w.extend(b"WAVEfmt "); w.extend(16u32.to_le_bytes()); w.extend(1u16.to_le_bytes()); w.extend(1u16.to_le_bytes()); w.extend(48000u32.to_le_bytes()); w.extend(96000u32.to_le_bytes()); w.extend(2u16.to_le_bytes()); w.extend(16u16.to_le_bytes()); w.extend(b"data"); w.extend((n * 2).to_le_bytes());
        for i in 0..n { w.extend((((i as f64 * 1000.0 / 48000.0 * std::f64::consts::TAU).sin() * 9830.0) as i16).to_le_bytes()); }
        std::fs::write(&f, w).unwrap();
        let mut p = Project::default(); p.media.push(Arc::new(Media { id: "a".into(), name: "a".into(), kind: MediaKind::Audio, path: f, duration: 3.0, width: 0, height: 0, fps: 0.0, has_audio: true })); p.add_media("a", None, None).unwrap();
        for rate in [44100u32, 96000, 22050] {
            let mut m = Mixer::new(Arc::new(p.clone()), 0.0); let mut r = Resampler::new(rate); let mut o = vec![];
            for _ in 0..20 { r.run(&mut m, &mut o, rate as usize / 10); }
            let o = &o[rate as usize / 2..]; let z = o.windows(2).filter(|w| w[0][0] <= 0.0 && w[1][0] > 0.0).count() as f64 * rate as f64 / o.len() as f64;
            let rms = (o.iter().map(|s| (s[0] as f64).powi(2)).sum::<f64>() / o.len() as f64).sqrt();
            assert!((z - 1000.0).abs() < 2.0 && (rms - 0.3 / 2f64.sqrt()).abs() < 0.004, "{rate}: {z} Hz {rms}");
        }
    }
}
