//! Sound processing, all in Rust so the preview and the export sound the same.
use crate::ff::RATE;
use realfft::{num_complex::Complex, ComplexToReal, RealFftPlanner, RealToComplex};
use std::f64::consts::PI;
use std::sync::Arc;

pub type S = [f32; 2];
pub fn db(x: f64) -> f64 { 10f64.powf(x / 20.0) }

#[derive(Clone, Default)]
pub struct Biquad { b: [f64; 3], a: [f64; 2], z: [[f64; 2]; 2] }
impl Biquad {
    fn new(b: [f64; 3], a: [f64; 3]) -> Biquad { Biquad { b: b.map(|x| x / a[0]), a: [a[1] / a[0], a[2] / a[0]], z: [[0.0; 2]; 2] } }
    fn w(f: f64) -> (f64, f64) { (2.0 * PI * f / RATE as f64).sin_cos() }
    pub fn peak(f: f64, q: f64, g: f64) -> Biquad { let (s, c) = Self::w(f); let a = 10f64.powf(g / 40.0); let al = s / (2.0 * q); Self::new([1.0 + al * a, -2.0 * c, 1.0 - al * a], [1.0 + al / a, -2.0 * c, 1.0 - al / a]) }
    pub fn shelf(f: f64, g: f64, high: bool) -> Biquad {
        let (s, c) = Self::w(f); let a = 10f64.powf(g / 40.0); let al = s / 2.0 * 2f64.sqrt(); let r = 2.0 * a.sqrt() * al; let k = if high { -1.0 } else { 1.0 };
        Self::new([a * ((a + 1.0) - k * (a - 1.0) * c + r), k * 2.0 * a * ((a - 1.0) - k * (a + 1.0) * c), a * ((a + 1.0) - k * (a - 1.0) * c - r)],
                  [(a + 1.0) + k * (a - 1.0) * c + r, -k * 2.0 * ((a - 1.0) + k * (a + 1.0) * c), (a + 1.0) + k * (a - 1.0) * c - r])
    }
    pub fn high_pass(f: f64, q: f64) -> Biquad { let (s, c) = Self::w(f); let al = s / (2.0 * q); Self::new([(1.0 + c) / 2.0, -(1.0 + c), (1.0 + c) / 2.0], [1.0 + al, -2.0 * c, 1.0 - al]) }
    pub fn run(&mut self, s: &mut S) {
        for ch in 0..2 {
            let x = s[ch] as f64; let z = &mut self.z[ch];
            let y = self.b[0] * x + z[0];
            z[0] = self.b[1] * x - self.a[0] * y + z[1];
            z[1] = self.b[2] * x - self.a[1] * y;
            s[ch] = y as f32;
        }
    }
}

/// Evens out loud and quiet parts. `amount` 0..1.
#[derive(Clone)]
pub struct Compressor { env: f64, th: f64, ratio: f64, make: f64, at: f64, rl: f64 }
impl Compressor {
    pub fn new(amount: f64) -> Compressor {
        let (th, ratio) = (-10.0 - 24.0 * amount, 2.0 + 3.0 * amount);
        let k = |ms: f64| (-1.0 / (ms / 1000.0 * RATE as f64)).exp();
        // Gives back about half of what a -12 dB voice loses.
        Compressor { env: -120.0, th, ratio, make: ((-12.0 - th) * (1.0 - 1.0 / ratio) * 0.6).max(0.0), at: k(8.0), rl: k(160.0) }
    }
    pub fn run(&mut self, s: &mut S) {
        let l = 20.0 * (s[0].abs().max(s[1].abs()) as f64 + 1e-9).log10();
        let k = if l > self.env { self.at } else { self.rl };
        self.env = l + (self.env - l) * k;
        // Soft knee, 6 dB wide.
        let o = self.env - self.th;
        let cut = if o <= -3.0 { 0.0 } else if o < 3.0 { (o + 3.0).powi(2) / 12.0 } else { o } * (1.0 - 1.0 / self.ratio);
        let g = db(self.make - cut) as f32;
        s[0] *= g; s[1] *= g;
    }
}

/// Look-ahead limiter: nothing above `ceiling` gets out, nothing below is touched.
pub struct Limiter { ceil: f32, buf: Vec<S>, gains: Vec<f32>, i: usize, gain: f32, rel: f32 }
pub const LOOK: usize = 240;
impl Limiter {
    pub fn new(ceiling: f32) -> Limiter { Limiter { ceil: ceiling, buf: vec![[0.0; 2]; LOOK], gains: vec![1.0; LOOK], i: 0, gain: 1.0, rel: 1.0 / (0.12 * RATE as f32) } }
    /// In goes sample n, out comes sample n - LOOK.
    pub fn run(&mut self, s: S) -> S {
        let p = s[0].abs().max(s[1].abs());
        let need = if p > self.ceil { self.ceil / p } else { 1.0 };
        let out = self.buf[self.i];
        self.buf[self.i] = s; self.gains[self.i] = need;
        self.i = (self.i + 1) % LOOK;
        // Walk down so the gain has arrived when the peak comes out.
        if need < self.gain || self.gain < 1.0 {
            let mut g = (self.gain + (1.0 - self.gain) * self.rel * 8.0).min(1.0);
            for k in 0..LOOK { let n = self.gains[(self.i + k) % LOOK]; if n < 1.0 { let slope = (1.0 - n) / LOOK as f32; g = g.min(n + slope * k as f32); } }
            self.gain = g;
        }
        let g = self.gain;
        [(out[0] * g).clamp(-self.ceil, self.ceil), (out[1] * g).clamp(-self.ceil, self.ceil)]
    }
}

/// Integrated loudness, ITU-R BS.1770 (what "LUFS" means).
pub struct Loudness { f: [Biquad; 2], sum: f64, n: usize, blocks: Vec<f64> }
impl Default for Loudness { fn default() -> Self { Self::new() } }
impl Loudness {
    pub fn new() -> Loudness {
        // The standard's 48 kHz coefficients.
        let a = Biquad { b: [1.53512485958697, -2.69169618940638, 1.19839281085285], a: [-1.69065929318241, 0.73248077421585], z: [[0.0; 2]; 2] };
        let b = Biquad { b: [1.0, -2.0, 1.0], a: [-1.99004745483398, 0.99007225036621], z: [[0.0; 2]; 2] };
        Loudness { f: [a, b], sum: 0.0, n: 0, blocks: vec![] }
    }
    pub fn feed(&mut self, x: &[S]) {
        for s in x {
            let mut s = *s; self.f[0].run(&mut s); self.f[1].run(&mut s);
            self.sum += (s[0] as f64).powi(2) + (s[1] as f64).powi(2); self.n += 1;
            if self.n == RATE / 10 { self.blocks.push(self.sum / self.n as f64); self.sum = 0.0; self.n = 0; }
        }
    }
    pub fn lufs(&self) -> Option<f64> {
        let w: Vec<f64> = self.blocks.windows(4).map(|b| b.iter().sum::<f64>() / 4.0).collect();
        let l = |p: f64| -0.691 + 10.0 * p.max(1e-20).log10();
        let mean = |v: &[f64]| v.iter().sum::<f64>() / v.len() as f64;
        let a: Vec<f64> = w.into_iter().filter(|p| l(*p) > -70.0).collect();
        if a.is_empty() { return None; }
        let gate = l(mean(&a)) - 10.0;
        let b: Vec<f64> = a.into_iter().filter(|p| l(*p) > gate).collect();
        (!b.is_empty()).then(|| l(mean(&b)))
    }
}

const FFT: usize = 1024;
const HOP: usize = 256;
/// Steady background noise per frequency band, measured from the recording.
pub type NoiseProfile = Arc<Vec<f32>>;
struct Fft { fwd: Arc<dyn RealToComplex<f32>>, inv: Arc<dyn ComplexToReal<f32>>, win: Vec<f32> }
impl Fft { fn new() -> Fft { let mut p = RealFftPlanner::new(); Fft { fwd: p.plan_fft_forward(FFT), inv: p.plan_fft_inverse(FFT), win: (0..FFT).map(|i| (0.5 - 0.5 * (2.0 * std::f32::consts::PI * i as f32 / FFT as f32).cos()).sqrt()).collect() } } }

/// Listens to pieces of a recording and takes, per band, the level it sinks to
/// between words: that is the noise.
pub fn noise_profile(pieces: &[Vec<S>]) -> NoiseProfile {
    let f = Fft::new();
    let mut hist: Vec<Vec<f32>> = vec![vec![]; FFT / 2 + 1];
    let mut spec = f.fwd.make_output_vec();
    for p in pieces { for w in p.windows(FFT).step_by(FFT / 2) {
        let mut t: Vec<f32> = w.iter().zip(&f.win).map(|(s, w)| (s[0] + s[1]) * 0.5 * w).collect();
        if t.iter().all(|x| x.abs() < 1e-7) { continue; }
        let _ = f.fwd.process(&mut t, &mut spec);
        for (h, c) in hist.iter_mut().zip(&spec) { h.push(c.norm_sqr()); }
    } }
    // A quiet percentile of noise lies below its mean; 3 puts it back.
    let raw: Vec<f32> = hist.iter_mut().map(|h| if h.is_empty() { 0.0 } else { let k = h.len() * 15 / 100; *h.select_nth_unstable_by(k, |a, b| a.total_cmp(b)).1 * 3.0 }).collect();
    Arc::new((0..raw.len()).map(|i| { let (a, b) = (i.saturating_sub(2), (i + 3).min(raw.len())); raw[a..b].iter().sum::<f32>() / (b - a) as f32 }).collect())
}

/// Spectral noise removal. Delays the sound by `DENOISE_DELAY` samples.
pub struct Denoiser { f: Fft, prof: NoiseProfile, over: f32, floor: f32, inb: [Vec<f32>; 2], out: [Vec<f32>; 2], gain: Vec<f32>, fill: usize, ready: std::collections::VecDeque<S> }
pub const DENOISE_DELAY: usize = FFT;
impl Denoiser {
    pub fn new(prof: NoiseProfile, strength: f64) -> Denoiser {
        let s = strength.clamp(0.0, 1.0) as f32;
        Denoiser { f: Fft::new(), prof, over: 1.5 + 6.0 * s, floor: db((-4.0 - 26.0 * s) as f64) as f32, inb: [vec![0.0; FFT], vec![0.0; FFT]], out: [vec![0.0; FFT], vec![0.0; FFT]], gain: vec![1.0; FFT / 2 + 1], fill: 0, ready: std::iter::repeat_n([0.0; 2], HOP).collect() }
    }
    pub fn run(&mut self, s: S) -> S {
        for ch in 0..2 { self.inb[ch][FFT - HOP + self.fill] = s[ch]; }
        self.fill += 1;
        if self.fill == HOP { self.fill = 0; self.block(); }
        self.ready.pop_front().unwrap_or([0.0; 2])
    }
    fn block(&mut self) {
        let mut sp: [Vec<Complex<f32>>; 2] = [self.f.fwd.make_output_vec(), self.f.fwd.make_output_vec()];
        for ch in 0..2 { let mut t: Vec<f32> = self.inb[ch].iter().zip(&self.f.win).map(|(a, w)| a * w).collect(); let _ = self.f.fwd.process(&mut t, &mut sp[ch]); }
        let n = self.gain.len();
        let raw: Vec<f32> = (0..n).map(|i| { let p = (sp[0][i].norm_sqr() + sp[1][i].norm_sqr()) * 0.5; if p <= 0.0 { self.floor } else { (1.0 - self.over * self.prof.get(i).copied().unwrap_or(0.0) / p).max(0.0).sqrt().max(self.floor) } }).collect();
        for i in 0..n {
            // Neighbouring bands and moments move together: no "musical" chirps.
            let (a, b) = (i.saturating_sub(1), (i + 2).min(n));
            let g = raw[a..b].iter().sum::<f32>() / (b - a) as f32;
            self.gain[i] = if g > self.gain[i] { g * 0.7 + self.gain[i] * 0.3 } else { g * 0.35 + self.gain[i] * 0.65 };
        }
        for ch in 0..2 {
            for (c, g) in sp[ch].iter_mut().zip(&self.gain) { *c *= *g; }
            sp[ch][0].im = 0.0; sp[ch][n - 1].im = 0.0;
            let mut t = vec![0.0; FFT];
            let _ = self.f.inv.process(&mut sp[ch], &mut t);
            // Four root-Hann windows squared overlap to 2.
            for i in 0..FFT { self.out[ch][i] += t[i] * self.f.win[i] / (FFT as f32 * 2.0); }
        }
        for i in 0..HOP { self.ready.push_back([self.out[0][i], self.out[1][i]]); }
        for ch in 0..2 { self.out[ch].copy_within(HOP.., 0); self.out[ch][FFT - HOP..].fill(0.0); self.inb[ch].copy_within(HOP.., 0); }
    }
}

/// Plays a source at another speed without changing its pitch (WSOLA): short
/// windows are laid over each other where the waveforms match best.
pub struct Stretch { prev: Option<i64>, tail: Vec<S>, win: Vec<f32> }
const W: usize = 1920;
pub const STRETCH_HOP: usize = W / 2;
const SEEK: i64 = 480;
impl Default for Stretch { fn default() -> Self { Self::new() } }
impl Stretch {
    pub fn new() -> Stretch { Stretch { prev: None, tail: vec![[0.0; 2]; STRETCH_HOP], win: (0..W).map(|i| 0.5 - 0.5 * (2.0 * std::f32::consts::PI * (i as f32 + 0.5) / W as f32).cos()).collect() } }
    /// The next `STRETCH_HOP` samples, whose source should be around `want`.
    /// `get(from, n)` reads the source.
    pub fn next(&mut self, want: i64, get: &mut dyn FnMut(i64, usize) -> Vec<S>) -> Vec<S> {
        let pos = match self.prev {
            None => want,
            Some(p) => {
                let natural = p + STRETCH_HOP as i64;
                if (natural - want).abs() <= 2 { natural } else {
                    let a = get(natural, STRETCH_HOP); let b = get(want - SEEK, STRETCH_HOP + 2 * SEEK as usize);
                    let m = |v: &[S]| v.iter().map(|s| s[0] + s[1]).collect::<Vec<f32>>();
                    let (a, b) = (m(&a), m(&b));
                    let score = |o: usize, st: usize| { let (mut x, mut e) = (0f32, 1e-6f32); let mut i = 0; while i < STRETCH_HOP { let v = b[o + i]; x += a[i] * v; e += v * v; i += st; } x / e.sqrt() };
                    let mut best = (f32::MIN, SEEK as usize);
                    for o in (0..=2 * SEEK as usize).step_by(8) { let s = score(o, 8); if s > best.0 { best = (s, o); } }
                    let c = best.1; best.0 = f32::MIN;
                    for o in c.saturating_sub(8)..=(c + 8).min(2 * SEEK as usize) { let s = score(o, 2); if s > best.0 { best = (s, o); } }
                    want - SEEK + best.1 as i64
                }
            }
        };
        let w = get(pos, W);
        let first = self.prev.is_none();
        self.prev = Some(pos);
        let mut out = Vec::with_capacity(STRETCH_HOP);
        for i in 0..STRETCH_HOP { let g = if first { 1.0 } else { self.win[i] }; out.push([self.tail[i][0] + w[i][0] * g, self.tail[i][1] + w[i][1] * g]); }
        for i in 0..STRETCH_HOP { let g = self.win[STRETCH_HOP + i]; self.tail[i] = [w[STRETCH_HOP + i][0] * g, w[STRETCH_HOP + i][1] * g]; }
        out
    }
}
