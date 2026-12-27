//! Export: draws every frame with the same renderer as the preview and hands
//! them to ffmpeg, which runs as its own program and does the encoding.
use crate::dsp::{db, Limiter, Loudness, LOOK};
use crate::ff::{Frame, Scaler, RATE};
use crate::gpu::{Compositor, Readback};
use crate::lanes::{Hw, Lanes, Mode, Want};
use crate::mix::Mixer;
use crate::scene::*;
use crate::stills;
use crate::text::TextEngine;
use kf_core::export::*;
use kf_core::*;
use std::collections::{HashMap, HashSet, VecDeque};
use std::ffi::OsString;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

pub struct Job { pub project: Arc<Project>, pub settings: ExportSettings, pub out: PathBuf, pub ffmpeg: PathBuf, pub hw_decode: bool }
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase { Starting, Sound, Picture, Finishing }
#[derive(Clone, Debug)]
pub struct Progress { pub phase: Phase, pub done: f64, pub fps: f64, pub encoder: String }
#[derive(Debug)]
pub struct Report { pub path: PathBuf, pub bytes: u64, pub encoder: String, pub seconds: f64, /** frames taken over without drawing, frames repeated */ pub direct: usize, pub repeated: usize, /** seconds spent waiting for videos to be read, for the drawing, for the encoder, for its end */ pub waits: [f64; 4], pub frames: usize, /** files that could not be read to where they were needed: name, and from which second on */ pub short: Vec<(String, f64)> }
impl Report {
    /// Where the time went, in one line without names.
    pub fn figures(&self, set: &ExportSettings) -> String {
        let [read, draw, enc, end] = self.waits;
        format!("Export {:?} {}p {} fps {:?}: {} frames in {:.1} s ({:.0} a second) with {}; {} taken as they are, {} repeated; waited {read:.1} s for videos, {draw:.1} s for the drawing, {enc:.1} s for the encoder, {end:.1} s for the end", set.format, set.short_edge, set.fps, set.quality, self.frames, self.seconds, self.frames as f64 / self.seconds.max(0.01), if self.encoder.is_empty() { "the processor" } else { &self.encoder }, self.direct, self.repeated)
    }
}
pub const CANCELLED: &str = "cancelled";

/// ffmpeg next to the program, or where `KUTFORGE_FFMPEG` points (development).
pub fn find_ffmpeg() -> Option<PathBuf> {
    let name = if cfg!(windows) { "ffmpeg.exe" } else { "ffmpeg" };
    // (Never in the program people get: whoever can set a variable would choose what runs.)
    if cfg!(debug_assertions) { if let Some(p) = std::env::var_os("KUTFORGE_FFMPEG").map(PathBuf::from).filter(|p| p.is_file()) { return Some(p); } }
    let dir = std::env::current_exe().ok()?.parent()?.to_owned();
    [dir.join(name), dir.join("tools").join(name)].into_iter().find(|p| p.is_file())
}
pub fn command(exe: &Path, gentle: bool) -> Command {
    #[allow(unused_mut)]
    let mut c = Command::new(exe);
    // Settings of other people's scripts: this one would write a log with file names.
    c.env_remove("FFREPORT");
    // Never the folder a stranger's project was opened from: see `leave_strange_folder`.
    if let Some(d) = exe.parent().filter(|d| d.is_absolute()) { c.current_dir(d); }
    #[cfg(windows)]
    { use std::os::windows::process::CommandExt; c.creation_flags(0x0800_0000 | if gentle { 0x4000 } else { 0 }); } // no console window; below normal
    let _ = gentle;
    c
}

/// A folder for one export's scratch files, removed when it ends in any way.
struct Scratch(PathBuf);
/// Where they may lie. On many Linux systems the folder for temporary files is kept in memory, and
/// the sound of an hour takes 1.4 GB: the program's own folder on the disk comes first there.
fn places() -> Vec<PathBuf> {
    let env = |k: &str| std::env::var_os(k).map(PathBuf::from).filter(|p| p.is_absolute());
    let own = if cfg!(target_os = "linux") { env("XDG_CACHE_HOME").or_else(|| safety::home().map(|h| h.join(".cache"))).map(|c| c.join("Kutforge 5")).filter(|d| std::fs::symlink_metadata(d).is_ok_and(|m| m.is_dir())) } else { None };
    own.into_iter().chain([std::env::temp_dir()]).collect()
}
impl Scratch {
    fn new() -> Result<Scratch, String> { let mut last = String::new(); for d in places() { match Self::at(&d) { Ok(s) => return Ok(s), Err(e) => last = e } } Err(last) }
    fn at(d: &Path) -> Result<Scratch, String> { let p = d.join(format!("kutforge-export-{}", new_id())); #[allow(unused_mut)] let mut b = std::fs::DirBuilder::new();
    // The folder for temporary files is everybody's on Linux: the sound of an export is not.
    #[cfg(unix)] std::os::unix::fs::DirBuilderExt::mode(&mut b, 0o700);
    b.create(&p).map_err(|e| format!("No temporary folder could be made: {e}"))?; Ok(Scratch(p)) } }
impl Drop for Scratch { fn drop(&mut self) { let _ = std::fs::remove_dir_all(&self.0); } }

/// Scratch folders of an export that was cut short by a crash or power loss.
pub fn sweep() {
    for e in places().into_iter().filter_map(|d| std::fs::read_dir(d).ok()).flat_map(|d| d.flatten()) {
        let old = e.metadata().ok().filter(|m| m.is_dir()).and_then(|m| m.modified().ok()).and_then(|t| t.elapsed().ok()).is_some_and(|a| a > Duration::from_secs(2 * 86400));
        if old && e.file_name().to_string_lossy().starts_with("kutforge-export-k") { let _ = std::fs::remove_dir_all(e.path()); }
    }
}

/// ffmpeg while it runs; killed if dropped early.
struct Encoder { child: Arc<Mutex<Child>>, errors: Arc<Mutex<VecDeque<String>>>, reader: Option<std::thread::JoinHandle<()>> }
impl Encoder {
    fn start(exe: &Path, args: &[OsString], gentle: bool, input: Option<Stdio>) -> Result<Encoder, String> {
        let mut child = command(exe, gentle).args(["-hide_banner", "-nostdin", "-v", "error", "-y"]).args(args).stdin(input.unwrap_or_else(Stdio::null)).stdout(Stdio::null()).stderr(Stdio::piped()).spawn().map_err(|e| format!("ffmpeg could not be started: {e}"))?;
        if !gentle { crate::power::full_speed(&child); }
        // SAFETY: only lowers the priority of our own child, before it starts its threads.
        #[cfg(unix)]
        if gentle { unsafe { libc::setpriority(libc::PRIO_PROCESS as _, child.id() as _, 10); } }
        let errors: Arc<Mutex<VecDeque<String>>> = Default::default();
        let (e, mut s) = (errors.clone(), child.stderr.take().unwrap());
        let reader = std::thread::spawn(move || {
            let (mut b, mut line) = ([0u8; 4096], vec![]);
            while let Ok(n) = s.read(&mut b) { if n == 0 { break; } for c in &b[..n] { if *c == b'\n' { let mut q = e.lock().unwrap(); if q.len() > 30 { q.pop_front(); } q.push_back(String::from_utf8_lossy(&line).chars().take(400).collect()); line.clear(); } else if line.len() < 2000 { line.push(*c); } } }
        });
        Ok(Encoder { child: Arc::new(Mutex::new(child)), errors, reader: Some(reader) })
    }
    fn kill(&self) { let _ = self.child.lock().unwrap().kill(); }
    /// Without keeping others from ending it meanwhile.
    fn wait(&self) { while let Ok(None) = { let r = self.child.lock().unwrap().try_wait(); r } { std::thread::sleep(Duration::from_millis(10)); } }
    fn message(&mut self) -> String {
        if let Some(r) = self.reader.take() { let _ = r.join(); }
        let l = self.errors.lock().unwrap();
        let all = l.iter().cloned().collect::<Vec<_>>().join("\n");
        if all.contains("No space left") || all.contains("not enough space") { return "The disk is full. Free some space or choose another folder.".into(); }
        format!("The encoder stopped with an error.\n{all}")
    }
    fn finish(mut self, cancel: &AtomicBool) -> Result<(), String> {
        loop {
            if cancel.load(Ordering::Relaxed) { self.kill(); self.wait(); return Err(CANCELLED.into()); }
            let now = self.child.lock().unwrap().try_wait();
            match now { Ok(Some(s)) if s.success() => return Ok(()), Ok(Some(_)) => return Err(self.message()), Ok(None) => std::thread::sleep(Duration::from_millis(15)), Err(e) => return Err(e.to_string()) }
        }
    }
}
impl Drop for Encoder { fn drop(&mut self) { let mut c = self.child.lock().unwrap(); if let Ok(None) = c.try_wait() { let _ = c.kill(); let _ = c.wait(); } } }

/// The way to the encoder. A frame through an ordinary pipe (64 KB) takes dozens
/// of turns between the two programs, and every turn waits for a free core.
#[cfg(windows)]
pub(crate) fn channel() -> std::io::Result<(Stdio, std::fs::File)> {
    use std::os::windows::io::{FromRawHandle, OwnedHandle};
    let (mut r, mut w) = (std::ptr::null_mut(), std::ptr::null_mut());
    // SAFETY: both handles are written by the call and owned from here on.
    unsafe {
        if windows_sys::Win32::System::Pipes::CreatePipe(&mut r, &mut w, std::ptr::null(), 1 << 20) == 0 { return Err(std::io::Error::last_os_error()); }
        Ok((Stdio::from(OwnedHandle::from_raw_handle(r as _)), std::fs::File::from(OwnedHandle::from_raw_handle(w as _))))
    }
}
#[cfg(unix)]
pub(crate) fn channel() -> std::io::Result<(Stdio, std::fs::File)> {
    use std::os::fd::{AsRawFd, OwnedFd};
    let (r, w) = std::io::pipe()?;
    #[cfg(target_os = "linux")]
    unsafe { libc::fcntl(w.as_raw_fd(), libc::F_SETPIPE_SZ, 1 << 20); }
    let _ = w.as_raw_fd();
    Ok((Stdio::from(r), std::fs::File::from(OwnedFd::from(w))))
}

fn s(v: &[&str]) -> Vec<OsString> { v.iter().map(OsString::from).collect() }

/// An encoder on a graphics card: its name in ffmpeg, whose card it is, and on
/// Linux which one where that has to be said.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct Hard { enc: &'static str, who: &'static str, node: Option<PathBuf> }
impl Hard {
    fn vaapi(&self) -> bool { self.enc.ends_with("vaapi") }
    /// Comes before everything else on ffmpeg's command line.
    fn device(&self) -> Vec<OsString> { self.node.as_ref().map_or(vec![], |n| { let mut d = OsString::from("vaapi=kf:"); d.push(n); vec!["-init_hw_device".into(), d, "-filter_hw_device".into(), "kf".into()] }) }
}
/// Hardware encoders worth trying for a format, best first.
fn hardware(f: Format) -> Vec<Hard> {
    let h = f == Format::Mp4Hevc;
    let p = |a, b| if h { b } else { a };
    if !matches!(f, Format::Mp4H264 | Format::Mp4Hevc) { return vec![]; }
    let one = |enc, who| Hard { enc, who, node: None };
    if cfg!(windows) { return vec![one(p("h264_nvenc", "hevc_nvenc"), "NVIDIA"), one(p("h264_qsv", "hevc_qsv"), "Intel"), one(p("h264_amf", "hevc_amf"), "AMD")]; }
    if cfg!(target_os = "macos") { return vec![one(p("h264_videotoolbox", "hevc_videotoolbox"), "Apple")]; }
    #[allow(unused_mut)]
    let mut v = vec![one(p("h264_nvenc", "hevc_nvenc"), "NVIDIA")];
    // Linux reaches Intel and AMD the same way, in the same order as on Windows.
    #[cfg(target_os = "linux")]
    { use crate::cards::*; let mut c = cards(); c.sort_by_key(|c| c.maker); v.extend(c.into_iter().filter(|c| c.maker != Maker::Nvidia).map(|c| Hard { enc: p("h264_vaapi", "hevc_vaapi"), who: c.maker.name(), node: Some(c.node) })); }
    v
}
type Tried = Arc<std::sync::OnceLock<bool>>;
static TRIED: Mutex<Option<HashMap<Hard, Tried>>> = Mutex::new(None);
/// Whether the encoder really works on this computer (having it in ffmpeg says nothing).
fn works(ffmpeg: &Path, enc: &Hard) -> bool {
    let t = TRIED.lock().unwrap().get_or_insert_default().entry(enc.clone()).or_default().clone();
    // Whoever comes second waits for the first one's answer.
    *t.get_or_init(|| {
        // (Some older cards cannot keep to a data rate. That has to show here.)
        let how: &[&str] = if enc.vaapi() { &["-vf", "format=nv12,hwupload", "-b:v", "5M", "-maxrate", "7M", "-bufsize", "10M"] } else { &["-pix_fmt", "nv12"] };
        let Ok(mut c) = command(ffmpeg, false).args(["-hide_banner", "-nostdin", "-v", "error"]).args(enc.device()).args(["-f", "lavfi", "-i", "color=c=gray:s=640x360:r=30:d=0.3"]).args(how).args(["-c:v", enc.enc, "-f", "null", "-"]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn() else { return false };
        let end = Instant::now() + Duration::from_secs(12);
        loop { match c.try_wait() { Ok(Some(st)) => return st.success(), Ok(None) if Instant::now() < end => std::thread::sleep(Duration::from_millis(20)), _ => { let _ = c.kill(); let _ = c.wait(); return false; } } }
    })
}
/// Finds out in the background which graphics card can encode, all candidates at
/// once, so that an export does not begin with that. Called when the export
/// window shows; does nothing the second time.
pub fn prepare(ffmpeg: &Path, set: &ExportSettings) {
    if !set.hardware { return; }
    for e in hardware(set.format) {
        if TRIED.lock().unwrap().get_or_insert_default().contains_key(&e) { continue; }
        TRIED.lock().unwrap().get_or_insert_default().entry(e.clone()).or_default();
        let f = ffmpeg.to_owned();
        let _ = std::thread::Builder::new().name("kf-try".into()).spawn(move || works(&f, &e));
    }
}
fn video_args(set: &ExportSettings, enc: Option<&Hard>, w: u32, h: u32, fps: u32) -> Vec<OsString> {
    let q = set.quality;
    let pick = |a: &'static str, b: &'static str, c: &'static str| match q { Quality::Fast => a, Quality::Balanced => b, Quality::Best => c };
    let rate = set.video_bitrate();
    let br = [("-b:v", rate), ("-maxrate", rate * 3 / 2), ("-bufsize", rate * 2)].iter().flat_map(|(k, v)| [OsString::from(k), v.to_string().into()]).collect::<Vec<_>>();
    let gop = (fps * 2).to_string();
    let cores = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4);
    let threads = if set.gentle { (cores * 3 / 4).max(1) } else { 0 }.to_string();
    let mut a: Vec<OsString> = vec![];
    match (set.format, enc) {
        (Format::Mp4H264 | Format::Mp4Hevc, Some(hard)) => {
            let e = hard.enc;
            if hard.vaapi() { a.extend(s(&["-vf", "format=nv12,hwupload"])); }
            a.extend(s(&["-c:v", e]));
            if e.ends_with("nvenc") { a.extend(s(&["-preset", pick("p1", "p4", "p6"), "-rc", "vbr"])); }
            else if e.ends_with("qsv") { a.extend(s(&["-preset", pick("veryfast", "medium", "veryslow")])); }
            else if e.ends_with("amf") { a.extend(s(&["-quality", pick("speed", "balanced", "quality"), "-rc", "vbr_peak"])); }
            // Intel counts from 1, the finest, to 7; AMD's driver reads 1 + 2 x (0 speed, 1 balanced, 2 quality).
            else if hard.vaapi() { a.extend(s(&["-compression_level", if hard.who == "Intel" { pick("7", "4", "1") } else { pick("1", "3", "5") }])); }
            a.extend(br); a.extend(s(&["-g", &gop]));
        }
        (Format::Mp4H264, None) => { a.extend(s(&["-c:v", "libx264", "-preset", pick("ultrafast", "veryfast", "slow"), "-pix_fmt", "yuv420p", "-g", &gop, "-threads", &threads])); a.extend(br); }
        (Format::Mp4Hevc, None) => { a.extend(s(&["-c:v", "libx265", "-preset", pick("ultrafast", "veryfast", "medium"), "-pix_fmt", "yuv420p", "-g", &gop, "-x265-params", &if set.gentle { format!("log-level=error:pools={threads}") } else { "log-level=error".into() }])); a.extend(br); }
        (Format::Webm, _) => {
            // One column of tiles per 512 pixels lets VP9 use several cores.
            let tiles = (w.max(1) / 512).max(1).ilog2().min(4).to_string();
            a.extend(s(&["-c:v", "libvpx-vp9", "-pix_fmt", "yuv420p", "-deadline", pick("realtime", "good", "good"), "-cpu-used", pick("8", "4", "1"), "-row-mt", "1", "-tile-columns", &tiles, "-g", &gop, "-threads", &if set.gentle { threads } else { cores.min(16).to_string() }])); a.extend(br);
        }
        (Format::MovProRes, _) => a.extend(s(&["-vf", "scale=out_color_matrix=bt709:out_range=tv:flags=accurate_rnd+full_chroma_int", "-c:v", "prores_aw", "-profile:v", pick("1", "2", "3"), "-pix_fmt", "yuv422p10le", "-vendor", "apl0", "-threads", &threads])),
        _ => {}
    }
    if set.format == Format::Mp4Hevc { a.extend(s(&["-tag:v", "hvc1"])); }
    let _ = h;
    a.extend(s(&["-colorspace", "bt709", "-color_primaries", "bt709", "-color_trc", "bt709", "-color_range", "tv"]));
    a
}
fn sound_args(f: Format) -> Vec<OsString> {
    s(match f { Format::Mp4H264 | Format::Mp4Hevc | Format::M4a => &["-c:a", "aac", "-b:a", "192k"], Format::MovProRes | Format::Wav => &["-c:a", "pcm_s16le"], Format::Webm => &["-c:a", "libopus", "-b:a", "160k"], Format::Mp3 => &["-c:a", "libmp3lame", "-b:a", "256k"], Format::Gif => &["-an"] })
}
fn container(f: Format) -> &'static str { match f { Format::Mp4H264 | Format::Mp4Hevc => "mp4", Format::MovProRes => "mov", Format::Webm => "webm", Format::Gif => "gif", Format::Mp3 => "mp3", Format::Wav => "wav", Format::M4a => "ipod" } }

type Tell<'a> = &'a mut dyn FnMut(Progress);

/// Mixes the sound into a raw file; returns the gain that was needed for -14 LUFS.
fn sound(p: &Arc<Project>, a: f64, b: f64, normalize: bool, live: bool, file: &Path, tell: &mut dyn FnMut(f64), cancel: &AtomicBool) -> Result<(), String> {
    let total = ((b - a) * RATE as f64).round() as usize;
    let io = |e: std::io::Error| if e.kind() == std::io::ErrorKind::StorageFull { "The disk is full.".to_owned() } else { e.to_string() };
    let mut w = std::io::BufWriter::with_capacity(1 << 20, std::fs::File::create(file).map_err(io)?);
    let mut m = Mixer::new(p.clone(), a);
    let mut l = Loudness::new();
    let mut buf = vec![[0.0f32; 2]; RATE / 2];
    let mut n = 0;
    while n < total {
        if cancel.load(Ordering::Relaxed) { return Err(CANCELLED.into()); }
        let k = buf.len().min(total - n);
        m.render(&mut buf[..k]);
        #[cfg(test)] if SOUND_FAILS.load(Ordering::Relaxed) && n > total / 3 { return Err("The disk is full.".into()); }
        if normalize { l.feed(&buf[..k]); }
        w.write_all(bytemuck::cast_slice(&buf[..k])).map_err(io)?;
        if live { w.flush().map_err(io)?; }
        n += k; tell(n as f64 / total as f64 * if normalize { 0.8 } else { 1.0 });
    }
    // Room to read ahead: the encoder must never meet the end of a live file.
    if live { w.write_all(&vec![0; RATE * 8 * 10]).map_err(io)?; }
    w.flush().map_err(io)?; drop(w);
    if let Some(now) = l.lufs().filter(|_| normalize) {
        let g = db((-14.0 - now).clamp(-24.0, 24.0)) as f32;
        let mut r = std::fs::File::open(file).map_err(io)?;
        let out = file.with_extension("n");
        let mut w = std::io::BufWriter::with_capacity(1 << 20, std::fs::File::create(&out).map_err(io)?);
        let mut lim = Limiter::new(0.89);
        // Piece by piece: an hour of sound is 1.4 GB.
        let mut raw = vec![[0.0f32; 2]; 1 << 16]; let mut i = 0;
        loop {
            if cancel.load(Ordering::Relaxed) { return Err(CANCELLED.into()); }
            let b: &mut [u8] = bytemuck::cast_slice_mut(&mut raw); let mut have = 0;
            while have < b.len() { let k = r.read(&mut b[have..]).map_err(io)?; if k == 0 { break; } have += k; }
            let end = have < b.len(); let tail = if end { LOOK } else { 0 };
            // What the limiter still holds back comes out after the end.
            for x in raw[..have / 8].iter().copied().chain(std::iter::repeat_n([0.0; 2], tail)) { let y = lim.run([x[0] * g, x[1] * g]); if i >= LOOK { w.write_all(bytemuck::cast_slice(&y)).map_err(io)?; } i += 1; }
            tell(0.8 + 0.2 * (i as f64 / total as f64).min(1.0));
            if end { break; }
        }
        w.flush().map_err(io)?; drop(w); drop(r);
        std::fs::rename(&out, file).map_err(io)?;
    }
    Ok(())
}

/// Photos of an export with the moment they were last needed. A slideshow of
/// hundreds must not keep them all: beyond half a gigabyte the oldest go.
#[derive(Default)]
struct Photos(HashMap<String, (Arc<Still>, f64)>);
impl Photos {
    fn add(&mut self, id: String, s: Arc<Still>, t: f64) {
        self.0.insert(id, (s, t));
        while self.0.values().map(|x| x.0.px.len()).sum::<usize>() > 512 << 20 {
            let Some(k) = self.0.iter().filter(|x| x.1.1 < t).min_by(|a, b| a.1.1.total_cmp(&b.1.1)).map(|x| x.0.clone()) else { break }; self.0.remove(&k);
        }
    }
}
/// Pictures for the exporter: always the exact one, however long it takes.
struct Exact<'a> { p: &'a Project, lanes: &'a mut Lanes, t: f64, stills: &'a mut Photos, max: u32, used: HashSet<String>, asked: HashSet<String>, error: Option<String>, waited: f64 }
impl Pictures for Exact<'_> {
    fn video(&mut self, c: &Clip) -> Option<Frame> {
        self.used.insert(c.id.clone());
        let m = self.p.clip_media(c)?;
        if !self.asked.contains(&c.id) { self.lanes.also(&want(c, m, self.t - c.start, true)); }
        let n = Instant::now(); let r = self.lanes.wait(&c.id, Duration::from_secs(60)); self.waited += n.elapsed().as_secs_f64();
        match r { Ok(f) => Some(f), Err(e) => { self.error.get_or_insert(format!("“{}”: {e}", m.name)); None } }
    }
    fn still(&mut self, m: &Media) -> Option<Arc<Still>> {
        if let Some(x) = self.stills.0.get_mut(&m.id) { x.1 = self.t; return Some(x.0.clone()); }
        match stills::load(&m.path, self.max) { Ok(s) => { let s = Arc::new(s); self.stills.add(m.id.clone(), s.clone(), self.t); Some(s) } Err(e) => { self.error.get_or_insert(format!("“{}”: {e}", m.name)); None } }
    }
}
/// The videos on screen at `t` and those that come next. Opening a file and
/// finding the first picture takes up to a second, and an export that runs at
/// ten times the speed is ten seconds further by then (`speed`).
fn coming(p: &Project, clips: &[&Arc<Clip>], only: &HashMap<String, Arc<[f64]>>, t: f64, hidden: &HashSet<String>, speed: f64) -> Vec<Want> {
    let (mut v, mut early) = (vec![], 0);
    for c in clips {
        if c.start > t + 1.5 { if early == 2 || c.start > t + (speed * 1.5).min(30.0) { break; } early += 1; }
        if c.end() <= t || hidden.contains(&c.id) { continue; }
        v.push(Want { only: only.get(&c.id).cloned(), ..want(c, p.clip_media(c).unwrap(), (t - c.start).max(0.0), true) });
    }
    v
}
/// Room to leave at the start of an MP4 or MOV for its table of contents, which
/// players want there and which is only known at the end. Without the room the
/// whole file would be written a second time. Per picture the table holds at most
/// its size (4), its delay (8), and a stretch of its own with a place (20) and a
/// mark as key frame (4); per packet of sound the same without the delay.
/// None: so long that the room would be out of proportion.
fn contents(frames: usize, fps: u32, sound: bool) -> Option<usize> {
    let n = 32_768 + frames * 40 + if sound { (frames as f64 / fps as f64 * RATE as f64 / 1024.0) as usize * 30 + 4096 } else { 0 };
    (n < 64 << 20).then_some(n)
}
/// The request for a clip `lt` seconds into it.
pub fn want(c: &Clip, m: &Media, lt: f64, moving: bool) -> Want {
    let mode = if c.freeze || !moving { Mode::Still } else if c.reversed { Mode::Backward } else { Mode::Forward };
    // Backwards, the picture is the one BEFORE the moment, not after it.
    let t = c.source_at(lt.clamp(0.0, c.duration)) - if c.reversed { 0.0025 } else { 0.0 };
    Want { clip: c.id.clone(), path: m.path.clone(), t: t.max(0.0), mode, off: 0.0, only: None }
}

enum Out { Drawn, Ready(Frame), /** a finished frame with one part still being drawn */ Patched(Frame), Again }
enum Msg { Frame(Frame), Bytes(Vec<u8>), Patch(Frame, [u32; 4], Vec<u8>), Again }
struct Writer { pipe: std::fs::File, w: u32, h: u32, nv12: bool, planar: bool, sc: Scaler, held: Vec<u8>, back: mpsc::Sender<Vec<u8>> }
impl Writer {
    /// `Ok(false)`: the encoder went away.
    fn run(mut self, rx: mpsc::Receiver<Msg>) -> Result<bool, String> {
        let (w, h) = (self.w as usize, self.h as usize);
        for m in rx {
            let mut whole = |f: &Frame, out: &mut Vec<u8>| if self.planar { f.to_i420(&mut self.sc, self.w, self.h, out) } else { f.to_nv12(&mut self.sc, self.w, self.h, out) };
            match m {
                Msg::Frame(f) => whole(&f, &mut self.held)?,
                Msg::Patch(f, b, v) => { whole(&f, &mut self.held)?; if self.planar { patch_planar(&mut self.held, w, h, b, &v); } else { patch(&mut self.held, w, h, b, &v); } let _ = self.back.send(v); }
                Msg::Bytes(v) if self.planar && self.nv12 => { self.held.resize(v.len(), 0); patch_planar(&mut self.held, w, h, [0, 0, self.w, self.h], &v); let _ = self.back.send(v); }
                Msg::Bytes(v) => { let old = std::mem::replace(&mut self.held, v); let _ = self.back.send(old); }
                Msg::Again => {}
            }
            if self.pipe.write_all(&self.held).is_err() { return Ok(false); }
        }
        Ok(true)
    }
}

/// Lays an NV12 rectangle into a whole NV12 frame.
pub fn patch(dst: &mut [u8], w: usize, h: usize, [x, y, pw, ph]: [u32; 4], src: &[u8]) {
    let (x, y, pw, ph) = (x as usize, y as usize, pw as usize, ph as usize);
    for r in 0..ph { dst[(y + r) * w + x..][..pw].copy_from_slice(&src[r * pw..][..pw]); }
    let (d, s) = (&mut dst[w * h..], &src[pw * ph..]);
    for r in 0..ph / 2 { d[(y / 2 + r) * w + x..][..pw].copy_from_slice(&s[r * pw..][..pw]); }
}
/// The same into a frame of three planes.
pub fn patch_planar(dst: &mut [u8], w: usize, h: usize, [x, y, pw, ph]: [u32; 4], src: &[u8]) {
    let (x, y, pw, ph) = (x as usize, y as usize, pw as usize, ph as usize);
    let (cw, ch) = (w.div_ceil(2), h.div_ceil(2));
    for r in 0..ph { dst[(y + r) * w + x..][..pw].copy_from_slice(&src[r * pw..][..pw]); }
    let (u, v) = dst[w * h..].split_at_mut(cw * ch);
    let half = pw.div_ceil(2);
    for r in 0..ph.div_ceil(2) {
        let o = (y / 2 + r) * cw + x / 2;
        for ((s, u), v) in src[pw * ph + r * half * 2..][..half * 2].chunks_exact(2).zip(&mut u[o..o + half]).zip(&mut v[o..o + half]) { *u = s[0]; *v = s[1]; }
    }
}
/// The even-edged box around everything drawn over the bottom picture, if it is
/// small enough to be worth drawing alone.
pub fn over_box(items: &[Item], w: u32, h: u32) -> Option<[u32; 4]> {
    let mut b = [f64::MAX, f64::MAX, 0.0, 0.0];
    for i in items { let Item::Layer(l) = i else { return None }; let r = l.reach(); b = [b[0].min(r[0]), b[1].min(r[1]), b[2].max(r[2]), b[3].max(r[3])]; }
    let (x0, y0) = ((b[0].max(0.0) as u32).min(w) / 2 * 2, (b[1].max(0.0) as u32).min(h) / 2 * 2);
    let (x1, y1) = ((b[2].clamp(0.0, w as f64).ceil() as u32).div_ceil(2) * 2, (b[3].clamp(0.0, h as f64).ceil() as u32).div_ceil(2) * 2);
    let (pw, ph) = (x1.min(w).saturating_sub(x0), y1.min(h).saturating_sub(y0));
    // Entirely off the frame still has to be a valid (tiny) box.
    if pw < 2 || ph < 2 { return Some([0, 0, 2, 2]); }
    (pw as u64 * ph as u64 * 10 < w as u64 * h as u64 * 7).then_some([x0, y0, pw, ph])
}

pub fn run(job: &Job, tell: Tell, cancel: &AtomicBool) -> Result<Report, String> {
    let begun = Instant::now();
    let _awake = crate::power::Awake::new();
    let p = &job.project;
    let mut set = job.settings.clone(); set.sanitize();
    let (a, b) = p.export_range();
    if b - a < 0.001 { return Err("There is nothing on the timeline to export.".into()); }
    if b - a > MAX_SECONDS { return Err("The timeline is longer than the 7 hours Kutforge can export.".into()); }
    if set.format == Format::Gif && b - a > MAX_GIF_SECONDS { return Err("A GIF can be at most 60 seconds. Mark a shorter part to export, or choose MP4.".into()); }
    for m in &p.media { if p.clips.iter().any(|c| c.media_id() == Some(m.id.as_str())) && (safety::is_foreign_path(&m.path) || !m.path.is_file()) { return Err(format!("“{}” is missing. Find the file again, or remove it from the timeline.", m.name)); } }
    for m in &p.media { crate::ff::forget_short(&m.path); }
    let scratch = Scratch::new()?;
    let say = |tell: &mut dyn FnMut(Progress), phase, done, fps, e: &str| tell(Progress { phase, done, fps, encoder: e.into() });
    say(tell, Phase::Starting, 0.0, 0.0, "");
    let has_sound = set.format.has_audio() && p.has_sound();
    if !set.format.has_video() && !has_sound { return Err("There is no sound on the timeline to export.".into()); }
    let raw = scratch.0.join("sound.f32");
    // The sound is mixed while the pictures are drawn, and the encoder reads it as
    // it grows. Only a set loudness needs all of it first, to be measured.
    let live = has_sound && set.format.has_video() && !set.normalize;
    if has_sound && !live { sound(p, a, b, set.normalize, false, &raw, &mut |d| say(tell, Phase::Sound, d, 0.0, ""), cancel)?; }
    let mixing = if live {
        std::fs::File::create(&raw).map_err(|e| e.to_string())?;
        let m = Arc::new(Mixing::default());
        let (p, raw, m2) = (p.clone(), raw.clone(), m.clone());
        let h = std::thread::Builder::new().name("kf-sound".into()).spawn(move || {
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| sound(&p, a, b, false, true, &raw, &mut |_| {}, &m2.stop))).unwrap_or_else(|_| Err("The sound could not be mixed.".into()));
            if let Err(e) = r { *m2.failed.lock().unwrap() = Some(e); }
        }).map_err(|e| e.to_string())?;
        Some(MixingGuard(m, Some(h)))
    } else { None };
    let part = safety::temp_sibling(&job.out);
    let clean = |r: Result<Report, String>| { if r.is_err() { let _ = std::fs::remove_file(&part); } r };
    let mut snd: Vec<OsString> = vec![];
    if has_sound {
        if live { snd.extend(s(&["-follow", "1", "-t", &format!("{:.6}", ((b - a) * RATE as f64).round() / RATE as f64)])); }
        snd.extend(s(&["-f", "f32le", "-ar", "48000", "-ac", "2", "-i"])); snd.push(raw.clone().into());
    }
    let done = |enc: &str, st: Drew| -> Result<Report, String> {
        let bytes = std::fs::metadata(&part).map_err(|e| e.to_string())?.len();
        if bytes == 0 { return Err("The encoder produced an empty file.".into()); }
        // Hours of work: if the name is taken (a player has the old file open), it gets another.
        let path = safety::put_or_beside(&part, &job.out).map_err(|e| format!("The finished file could not be put in place: {e}"))?;
        Ok(Report { path, bytes, short: missed(p, a, b), encoder: enc.into(), seconds: begun.elapsed().as_secs_f64(), direct: st.direct, repeated: st.repeated, waits: st.waits, frames: st.frames })
    };
    if !set.format.has_video() {
        let mut args = snd; args.extend(sound_args(set.format)); args.extend(s(&["-map_metadata", "-1", "-f", container(set.format)])); args.push(part.clone().into());
        say(tell, Phase::Finishing, 0.99, 0.0, "");
        return clean(Encoder::start(&job.ffmpeg, &args, set.gentle, None).and_then(|e| e.finish(cancel)).and_then(|_| done("", Drew::default())));
    }
    let hw = if set.hardware { hardware(set.format).into_iter().find(|e| works(&job.ffmpeg, e)) } else { None };
    let tries: Vec<Option<&Hard>> = if hw.is_some() { vec![hw.as_ref(), None] } else { vec![None] };
    let mut last = String::new();
    let sound_failed = || mixing.as_ref().and_then(|m| m.0.failed.lock().unwrap().clone());
    for enc in tries {
        let label = enc.map(|e| format!("{} graphics card", e.who)).unwrap_or_default();
        let (slot, ended) = (Mutex::new(None::<Arc<Mutex<Child>>>), Ended::default());
        let r = std::thread::scope(|sc| {
            // An encoder that no longer moves cannot be asked to stop: it is ended,
            // whatever the threads that feed it are waiting for.
            let (slot, flag) = (&slot, ended.0.clone());
            let over = || cancel.load(Ordering::Relaxed) || sound_failed().is_some();
            sc.spawn(move || while !flag.load(Ordering::Relaxed) { if over() { if let Some(c) = &*slot.lock().unwrap() { let _ = c.lock().unwrap().kill(); } } std::thread::sleep(Duration::from_millis(15)); });
            let _end = ended;
            picture(job, &set, a, b, enc, &label, &snd, has_sound, &part, &scratch.0, tell, cancel, slot)
        });
        match r {
            Ok(st) => return clean(done(&label, st)),
            Err(_) if cancel.load(Ordering::Relaxed) => return clean(Err(CANCELLED.into())),
            Err(_) if sound_failed().is_some() => return clean(Err(sound_failed().unwrap())),
            // Only a failing encoder is worth a second try on the processor.
            Err((e, true)) if e != CANCELLED => { let _ = std::fs::remove_file(&part); last = e; }
            Err((e, _)) => return clean(Err(e)),
        }
    }
    clean(Err(last))
}

/// Which files gave less than the film needed of them (a copy that broke off, a drive that went
/// away): there a picture stands still or the sound is missing, and somebody has to be told.
fn missed(p: &Project, a: f64, b: f64) -> Vec<(String, f64)> {
    let mut v: Vec<(String, f64)> = vec![]; let mut now: std::collections::HashMap<&PathBuf, Option<f64>> = Default::default();
    for c in &p.clips {
        let (Some(m), Some(t)) = (p.clip_media(c), p.track(&c.track)) else { continue };
        if c.end() <= a || c.start >= b || !(t.kind == TrackKind::Video && !t.hidden || p.clip_audible(c)) { continue; }
        // TS and OGG say nowhere how long they are. If there is less now than when they were
        // imported, something has been cut off since.
        let from = crate::ff::short(&m.path).or_else(|| *now.entry(&m.path).or_insert_with(|| { if !matches!(safety::ext_of(&m.path).as_str(), "ts" | "mts" | "m2ts" | "ogg" | "oga" | "ogv" | "opus") { return None; } crate::ff::probe(&m.path).ok().map(|x| x.duration).filter(|d| *d > 0.0 && d + 1.0 < m.duration) }));
        let Some(from) = from else { continue };
        let last = [a, b].map(|t| c.source_at((t - c.start).clamp(0.0, c.duration))).into_iter().fold(0.0, f64::max);
        if last > from + 0.25 && !v.iter().any(|x| x.0 == m.name) { v.push((m.name.clone(), from)); }
    }
    v
}

/// Says so when it goes, however that happens.
#[derive(Default)]
struct Ended(Arc<AtomicBool>);
impl Drop for Ended { fn drop(&mut self) { self.0.store(true, Ordering::Relaxed); } }
/// The sound being mixed beside the pictures.
#[derive(Default)]
struct Mixing { stop: AtomicBool, failed: Mutex<Option<String>> }
struct MixingGuard(Arc<Mixing>, Option<std::thread::JoinHandle<()>>);
impl Drop for MixingGuard { fn drop(&mut self) { self.0.stop.store(true, Ordering::Relaxed); if let Some(h) = self.1.take() { let _ = h.join(); } } }
#[cfg(test)] static SOUND_FAILS: AtomicBool = AtomicBool::new(false);

#[derive(Default)]
struct Drew { direct: usize, repeated: usize, waits: [f64; 4], frames: usize }

#[allow(clippy::too_many_arguments)]
fn picture(job: &Job, set: &ExportSettings, a: f64, b: f64, enc: Option<&Hard>, label: &str, snd: &[OsString], has_sound: bool, part: &Path, scratch: &Path, tell: Tell, cancel: &AtomicBool, slot: &Mutex<Option<Arc<Mutex<Child>>>>) -> Result<Drew, (String, bool)> {
    let p = &*job.project;
    let (w, h, fps) = set.frame(&p.aspect);
    let frames = (((b - a) * fps as f64) - 1e-6).ceil().max(1.0) as usize;
    let nv12 = !matches!(set.format, Format::MovProRes | Format::Gif);
    // What the encoder works with inside: no conversion on its side.
    let planar = nv12 && enc.is_none();
    let gif = set.format == Format::Gif;
    let mine = |e: String| (e, false);
    let mut args = enc.map(|e| e.device()).unwrap_or_default();
    args.extend(s(&["-f", "rawvideo", "-pix_fmt", if planar { "yuv420p" } else if nv12 { "nv12" } else { "rgba" }, "-video_size", &format!("{w}x{h}"), "-framerate", &fps.to_string()]));
    if nv12 { args.extend(s(&["-color_range", "tv", "-colorspace", "bt709", "-color_primaries", "bt709", "-color_trc", "bt709"])); }
    args.extend(s(&["-i", "pipe:0"]));
    let (loops, pal) = (scratch.join("gif.mkv"), scratch.join("palette.png"));
    if gif { args.extend(s(&["-map", "0:v", "-c:v", "libx264rgb", "-qp", "0", "-preset", "ultrafast", "-pix_fmt", "rgb24", "-f", "matroska"])); args.push(loops.clone().into());
        // The colours are counted on the way: a second reading would take as long again.
        args.extend(s(&["-map", "0:v", "-vf", "palettegen=stats_mode=diff"])); args.push(pal.clone().into()); }
    else {
        args.extend(snd.iter().cloned());
        args.extend(s(&["-map", "0:v"])); if has_sound { args.extend(s(&["-map", "1:a"])); }
        args.extend(video_args(set, enc, w, h, fps));
        if has_sound { args.extend(sound_args(set.format)); }
        args.extend(s(&["-map_metadata", "-1"]));
        if matches!(set.format, Format::Mp4H264 | Format::Mp4Hevc | Format::MovProRes) { match contents(frames, fps, has_sound) { Some(n) => args.extend(s(&["-moov_size", &n.to_string()])), None => args.extend(s(&["-movflags", "+faststart"])) } }
        args.extend(s(&["-f", container(set.format)])); args.push(part.into());
    }
    let (theirs, pipe) = channel().map_err(|e| (format!("No connection to the encoder could be made: {e}"), false))?;
    let mut ff = Encoder::start(&job.ffmpeg, &args, set.gentle, Some(theirs)).map_err(|e| (e, false))?;
    *slot.lock().unwrap() = Some(ff.child.clone());
    // The writer packs and sends frames on its own thread: decoding, drawing,
    // packing and encoding all overlap.
    let (tx, rx) = mpsc::sync_channel::<Msg>(3);
    let (back, spare) = mpsc::channel::<Vec<u8>>();
    let writer = std::thread::Builder::new().name("kf-writer".into()).spawn(move || Writer { pipe, w, h, nv12, planar, sc: Scaler::default(), held: vec![], back }.run(rx)).map_err(|e| (e.to_string(), false))?;

    // With the encoder on the graphics card the processor is free, and reads ordinary
    // videos faster than the card can hand them over.
    let mut lanes = Lanes::with(match (job.hw_decode, enc) { (false, _) => Hw::Never, (true, Some(_)) => Hw::Faster, _ => Hw::Always }, 768 << 20);
    let mut te = TextEngine::new(); te.sync_fonts(&p.fonts);
    let mut kept = Photos::default();
    let mut queue: VecDeque<Out> = VecDeque::new();
    let (mut sig, mut hidden, mut direct, mut repeated) = (None, HashSet::<String>::new(), 0, 0);
    let (t0, mut told) = (Instant::now(), Instant::now());
    let mut fail: Option<(String, bool)> = None;
    let mut clips: Vec<&Arc<Clip>> = p.clips.iter().filter(|c| p.clip_media(c).is_some_and(|m| m.kind == MediaKind::Video) && p.track(&c.track).is_some_and(|t| t.kind == TrackKind::Video && !t.hidden)).collect();
    clips.sort_by(|a, b| a.start.total_cmp(&b.start));
    let max_still = w.max(h) * 2;
    // Which moments of each video will be asked for: the rest need not be read.
    let only: HashMap<String, Arc<[f64]>> = clips.iter().filter(|c| !c.reversed && !c.freeze).map(|c| {
        let m = p.clip_media(c).unwrap(); let at = |i: usize| a + i as f64 / fps as f64 + 1e-6;
        let from = (((c.start - a) * fps as f64).floor().max(0.0) as usize).saturating_sub(1);
        // (Transitions hold a clip's first and last picture.)
        let span = (from..frames).map(at).skip_while(|t| *t < c.start).take_while(|t| *t < c.end()).map(|t| t - c.start);
        (c.id.clone(), span.chain([c.duration]).map(|t| want(c, m, t, true).t).collect())
    }).collect();
    // The first videos open while the graphics driver starts.
    lanes.ask(&coming(p, &clips, &only, a + 1e-6, &hidden, 0.0));
    let mut comp = Compositor::headless().map_err(mine)?;
    comp.fine = true;
    let mut rb = Readback::new(&comp, w, h, nv12, 3);
    let mut waits = [0.0; 4];
    let push = |o: Out, rb: &mut Readback, comp: &Compositor, waits: &mut [f64; 4]| -> Result<(), (String, bool)> {
        let mut fetch = || -> Result<([u32; 4], Vec<u8>), (String, bool)> { let mut v = spare.try_recv().unwrap_or_default(); let n = Instant::now(); let b = rb.receive(comp, &mut v).map_err(|e| (e, false))?; waits[1] += n.elapsed().as_secs_f64(); Ok((b, v)) };
        let m = match o { Out::Drawn => Msg::Bytes(fetch()?.1), Out::Ready(f) => Msg::Frame(f), Out::Patched(f) => { let (b, v) = fetch()?; Msg::Patch(f, b, v) } Out::Again => Msg::Again };
        let n = Instant::now(); let r = tx.send(m); waits[2] += n.elapsed().as_secs_f64();
        r.map_err(|_| (String::new(), true))
    };
    for i in 0..frames {
        if cancel.load(Ordering::Relaxed) { fail = Some((CANCELLED.into(), false)); break; }
        // The middle of the frame's own time would favour neither neighbour, but
        // cuts lie on frame starts: a hair after the start is always inside.
        let t = a + i as f64 / fps as f64 + 1e-6;
        let wants = coming(p, &clips, &only, t, &hidden, if i < 30 { 0.0 } else { (t - a) / t0.elapsed().as_secs_f64() });
        lanes.ask(&wants);
        let mut ex = Exact { p, lanes: &mut lanes, t, stills: &mut kept, max: max_still, used: HashSet::new(), asked: wants.iter().map(|w| w.clip.clone()).collect(), error: None, waited: 0.0 };
        let scene = build(p, t, w, h, &mut te, &mut ex);
        if let Some(e) = ex.error { fail = Some((e, false)); break; }
        waits[0] += ex.waited;
        let used = ex.used;
        hidden = clips.iter().filter(|c| c.contains(t) && !used.contains(&c.id)).map(|c| c.id.clone()).collect();
        let now = Compositor::signature(&scene);
        let out = if sig == Some(now) { repeated += 1; Out::Again } else {
            // A video that fills the frame untouched comes straight from the
            // decoder; only what lies over it needs drawing.
            let base = match scene.items.first() {
                Some(Item::Layer(l)) if nv12 && w % 2 == 0 && h % 2 == 0 && l.untouched(w as f64, h as f64) => match &l.src { Source::Video(f) if f.is_plain_709() && ((f.w, f.h) == (w, h) || comp.software) => Some(f.clone()), _ => None },
                _ => None,
            };
            let part = if base.is_some() && scene.items.len() > 1 { over_box(&scene.items[1..], w, h) } else { None };
            let ready = match base {
                Some(f) if scene.items.len() == 1 || part.is_some() => Some(f),
                _ => None,
            };
            match (ready, part) {
                (Some(v), None) => { direct += 1; Out::Ready(v) }
                (ready, part) => {
                    while rb.full() { let o = queue.pop_front().unwrap(); if let Err(e) = push(o, &mut rb, &comp, &mut waits) { fail = Some(e); break; } }
                    if fail.is_some() { break; }
                    rb.send(&mut comp, &scene, part);
                    match ready { Some(v) => Out::Patched(v), None => Out::Drawn }
                }
            }
        };
        sig = Some(now);
        queue.push_back(out);
        while queue.len() > 6 || queue.front().is_some_and(|o| !matches!(o, Out::Drawn | Out::Patched(_))) { let o = queue.pop_front().unwrap(); if let Err(e) = push(o, &mut rb, &comp, &mut waits) { fail = Some(e); break; } }
        if fail.is_some() { break; }
        if told.elapsed() > Duration::from_millis(200) { told = Instant::now(); tell(Progress { phase: Phase::Picture, done: i as f64 / frames as f64 * 0.99, fps: i as f64 / t0.elapsed().as_secs_f64(), encoder: label.into() }); }
    }
    while fail.is_none() { let Some(o) = queue.pop_front() else { break }; if let Err(e) = push(o, &mut rb, &comp, &mut waits) { fail = Some(e); } }
    drop(tx);
    if fail.is_some() { ff.kill(); }
    let written = match writer.join().unwrap_or(Ok(false)) { Ok(w) => w, Err(e) => { fail.get_or_insert((e, false)); false } };
    if let Some((e, encoder)) = fail { return Err(if encoder { ff.wait(); (ff.message(), true) } else { (e, false) }); }
    if !written { ff.wait(); return Err((ff.message(), true)); }
    tell(Progress { phase: Phase::Finishing, done: 0.99, fps: 0.0, encoder: label.into() });
    let n = Instant::now();
    ff.finish(cancel).map_err(|e| (e, true))?;
    if gif {
        let mut x = s(&["-i"]); x.push(loops.into()); x.push("-i".into()); x.push(pal.into()); x.extend(s(&["-lavfi", "paletteuse=dither=sierra2_4a:diff_mode=rectangle", "-loop", "0", "-f", "gif"])); x.push(part.into());
        Encoder::start(&job.ffmpeg, &x, set.gentle, None).and_then(|e| e.finish(cancel)).map_err(mine)?;
    }
    waits[3] = n.elapsed().as_secs_f64();
    Ok(Drew { direct, repeated, waits, frames })
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    /// A colour over a wave file, 8 seconds.
    fn job(ffmpeg: PathBuf, d: &Path) -> Job {
        let wav = d.join("tone.wav"); let n = 48_000u32 * 8;
        let mut v = b"RIFF".to_vec(); v.extend((36 + n * 2).to_le_bytes()); v.extend(b"WAVEfmt "); v.extend(16u32.to_le_bytes()); v.extend([1, 0, 1, 0]); v.extend(48_000u32.to_le_bytes()); v.extend(96_000u32.to_le_bytes()); v.extend([2, 0, 16, 0]); v.extend(b"data"); v.extend((n * 2).to_le_bytes());
        for i in 0..n { v.extend((((i as f64 * 0.05).sin() * 9000.0) as i16).to_le_bytes()); }
        std::fs::write(&wav, v).unwrap();
        let mut p = Project::default();
        p.media.push(Arc::new(Media { id: "a".into(), name: "a".into(), kind: MediaKind::Audio, path: wav, duration: 8.0, width: 0, height: 0, fps: 0.0, has_audio: true }));
        p.add_media("a", None, Some(0.0)).unwrap(); p.add_graphic(ClipKind::Shape { shape: ShapeProps::default() }, 0.0, 8.0).unwrap();
        Job { project: Arc::new(p), settings: ExportSettings { short_edge: 480, quality: Quality::Fast, hardware: false, ..Default::default() }, out: d.join("o.mp4"), ffmpeg, hw_decode: false }
    }
    fn folder(n: &str) -> PathBuf { let d = std::env::temp_dir().join(format!("kf-exp-{n}-{}", std::process::id())); let _ = std::fs::remove_dir_all(&d); std::fs::create_dir_all(&d).unwrap(); d }
    #[test]
    fn every_card_is_asked_in_its_own_way() {
        let set = |f, q| ExportSettings { format: f, quality: q, ..Default::default() };
        let line = |h: &Hard, f, q| video_args(&set(f, q), Some(h), 1920, 1080, 30).iter().map(|x| x.to_string_lossy().into_owned()).collect::<Vec<_>>().join(" ");
        let v = |who| Hard { enc: "h264_vaapi", who, node: Some("/dev/dri/renderD129".into()) };
        assert_eq!(v("AMD").device(), s(&["-init_hw_device", "vaapi=kf:/dev/dri/renderD129", "-filter_hw_device", "kf"]));
        for (who, q, n) in [("Intel", Quality::Best, "1"), ("Intel", Quality::Fast, "7"), ("AMD", Quality::Best, "5"), ("AMD", Quality::Fast, "1")] { let l = line(&v(who), Format::Mp4H264, q); assert!(l.starts_with(&format!("-vf format=nv12,hwupload -c:v h264_vaapi -compression_level {n} -b:v ")), "{l}"); }
        let n = Hard { enc: "hevc_nvenc", who: "NVIDIA", node: None }; assert!(n.device().is_empty()); assert!(line(&n, Format::Mp4Hevc, Quality::Balanced).starts_with("-c:v hevc_nvenc -preset p4 -rc vbr -b:v "));
        assert!(hardware(Format::Webm).is_empty()); assert_eq!(hardware(Format::Mp4H264)[0].enc, "h264_nvenc");
    }
    fn left(d: &Path) -> Vec<String> { std::fs::read_dir(d).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).filter(|n| n != "tone.wav" && n != "stuck.sh").collect() }
    #[test]
    fn a_failing_or_stuck_part_ends_the_export() {
        let Some(ff) = std::env::var_os("KUTFORGE_FFMPEG").or_else(|| std::env::var_os("KF_FFMPEG")).map(PathBuf::from).filter(|f| f.is_file()) else { return };
        let d = folder("sound"); let j = job(ff, &d); let go = AtomicBool::new(false);
        // The sound stops part of the way: its reason is told, quickly, and nothing stays.
        SOUND_FAILS.store(true, Ordering::Relaxed);
        let t = Instant::now(); let e = run(&j, &mut |_| {}, &go).unwrap_err();
        SOUND_FAILS.store(false, Ordering::Relaxed);
        assert_eq!(e, "The disk is full."); assert!(t.elapsed() < Duration::from_secs(20)); assert!(left(&d).is_empty(), "{:?}", left(&d));
        // The same export, left alone.
        assert!(run(&j, &mut |_| {}, &go).unwrap().bytes > 1000);
        // An encoder that takes nothing and says nothing can still be stopped.
        let d = folder("stuck"); let sh = d.join("stuck.sh"); std::fs::write(&sh, "#!/bin/sh\nexec sleep 600\n").unwrap();
        { use std::os::unix::fs::PermissionsExt; std::fs::set_permissions(&sh, std::fs::Permissions::from_mode(0o755)).unwrap(); }
        let j = job(sh, &d); let stop = AtomicBool::new(false); let t = Instant::now();
        std::thread::scope(|s| { s.spawn(|| { std::thread::sleep(Duration::from_millis(1500)); stop.store(true, Ordering::Relaxed); }); assert_eq!(run(&j, &mut |_| {}, &stop).unwrap_err(), CANCELLED); });
        assert!(t.elapsed() < Duration::from_secs(6), "{:?}", t.elapsed()); assert!(left(&d).is_empty());
    }
}
