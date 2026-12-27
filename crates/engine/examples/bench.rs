//! Compositor timings without the encoder: `bench project t`.
use kf_core::*; use kf_engine::{ff::*, gpu::*, scene::*, text::TextEngine, export::want, lanes::*};
use std::{collections::HashMap, sync::Arc, time::*};
struct P<'a> { p: &'a Project, l: Lanes, t: f64 }
impl Pictures for P<'_> { fn video(&mut self, c: &Clip) -> Option<Frame> { let m = self.p.clip_media(c)?; self.l.also(&want(c, m, self.t - c.start, true)); self.l.wait(&c.id, Duration::from_secs(9)).ok() } fn still(&mut self, _: &Media) -> Option<Arc<Still>> { None } }
fn main() {
    let a: Vec<String> = std::env::args().collect(); let _: HashMap<u8, u8> = HashMap::new();
    let p = kf_core::legacy::parse_bytes(&std::fs::read(&a[1]).unwrap()).unwrap().project; let t: f64 = a[2].parse().unwrap();
    let mut te = TextEngine::new(); let mut pics = P { p: &p, l: Lanes::new(false, 256 << 20), t };
    let mut scenes = vec![]; for i in 0..6 { pics.t = t + i as f64 / 30.0; scenes.push(build(&p, pics.t, 1920, 1080, &mut te, &mut pics)); }
    for fine in [false, true] { for region in [None, Some([1200u32, 0, 720, 400])] { for nv12 in [true] {
        let mut c = Compositor::headless().unwrap(); c.fine = fine; let mut rb = Readback::new(&c, 1920, 1080, nv12, 3); let mut out = vec![];
        for k in 0..3 { rb.send(&mut c, &scenes[k], region); rb.receive(&c, &mut out).unwrap(); }
        let n = 60; let (mut s, mut r) = (Duration::ZERO, Duration::ZERO);
        for k in 0..n { let a = Instant::now(); rb.send(&mut c, &scenes[k % 6], region); s += a.elapsed(); let a = Instant::now(); rb.receive(&c, &mut out).unwrap(); r += a.elapsed(); }
        println!("{} fitted {fine} region {} : send {:.1} ms, receive {:.1} ms", c.name, region.is_some(), s.as_secs_f64() * 1e3 / n as f64, r.as_secs_f64() * 1e3 / n as f64);
    } } }
}
