//! How long the first and later jumps take on a freshly opened lane: `jump file seconds…`
use kf_engine::lanes::*; use std::time::*;
fn main() {
    let a: Vec<String> = std::env::args().collect(); let mut l = Lanes::new(false, 320 << 20);
    let mut go = |t: f64| { let s = Instant::now(); l.ask(&[Want { clip: "c".into(), path: (&a[1]).into(), t, mode: Mode::Still, off: 0.0, only: None }]); let f = l.wait("c", Duration::from_secs(60)).unwrap(); println!("to {t}: {:.0} ms (picture at {:.2})", s.elapsed().as_secs_f64() * 1e3, f.pts); };
    go(0.0); for t in &a[2..] { go(t.parse().unwrap()); }
}
