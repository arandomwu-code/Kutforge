//! What takes long with one file: `slow file`.
use kf_engine::ff::*; use std::time::*;
fn main() { let f = std::path::PathBuf::from(std::env::args().nth(1).unwrap()); let t = Instant::now(); println!("probe {:?} {:?}", probe(&f).map(|p| p.duration), t.elapsed()); let t = Instant::now(); let Ok(mut a) = AudioReader::open(&f) else { return }; println!("open {:?}", t.elapsed());
    for at in [0i64, 4800, 9600, 48_000, 0, i64::MAX / 4, -5000] { let t = Instant::now(); let mut b = vec![[0f32; 2]; 4800]; a.read(at, &mut b); println!("{at} {:?}", t.elapsed()); } }
