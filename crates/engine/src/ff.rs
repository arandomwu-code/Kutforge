//! A small safe layer over FFmpeg's libraries: open a local file, read frames
//! and sound from it. All `unsafe` of decoding lives here.
use ffmpeg_sys_next as sys;
use std::ffi::{CStr, CString};
use std::path::Path;
use std::ptr;
use std::sync::{Arc, Mutex};
use std::collections::HashMap;

pub type Res<T> = Result<T, String>;

/// Containers Kutforge opens. A file is judged by what is IN it, so a playlist
/// (HLS, concat, DASH...) dressed up as a video cannot pull in other files.
const FORMATS: &str = "mov,mp4,m4a,3gp,3g2,mj2,matroska,webm,avi,asf,flv,live_flv,mpeg,mpegts,mpegvideo,m4v,h264,hevc,ogg,mp3,wav,w64,aac,flac,aiff,amr,amrnb,amrwb,mxf,dv,caf,ac3,eac3,gif";

fn err(code: i32) -> String {
    let mut b = [0 as std::os::raw::c_char; 256];
    unsafe { sys::av_strerror(code, b.as_mut_ptr(), b.len()); CStr::from_ptr(b.as_ptr()).to_string_lossy().into_owned() }
}
fn check(code: i32) -> Res<i32> { if code < 0 { Err(err(code)) } else { Ok(code) } }
fn q2d(r: sys::AVRational) -> f64 { if r.den == 0 { 0.0 } else { r.num as f64 / r.den as f64 } }

/// Quiet by default: damaged files make FFmpeg very talkative.
fn quiet() { static ONCE: std::sync::Once = std::sync::Once::new(); ONCE.call_once(|| unsafe { sys::av_log_set_level(sys::AV_LOG_QUIET) }); }

struct Input(*mut sys::AVFormatContext, Arc<Facts>);
unsafe impl Send for Input {}
impl Drop for Input { fn drop(&mut self) { unsafe { sys::avformat_close_input(&mut self.0) } } }

impl Input {
    fn open(path: &Path) -> Res<Input> {
        quiet();
        if kf_core::safety::is_foreign_path(path) { return Err("This file is on another computer.".into()); }
        let p = CString::new(path.to_string_lossy().as_bytes()).map_err(|_| "Bad path".to_owned())?;
        unsafe {
            let mut opts: *mut sys::AVDictionary = ptr::null_mut();
            let set = |o: &mut *mut sys::AVDictionary, k: &CStr, v: &str| { let v = CString::new(v).unwrap(); sys::av_dict_set(o, k.as_ptr(), v.as_ptr(), 0); };
            set(&mut opts, c"protocol_whitelist", "file");
            set(&mut opts, c"format_whitelist", FORMATS);
            let mut c: *mut sys::AVFormatContext = ptr::null_mut();
            let r = sys::avformat_open_input(&mut c, p.as_ptr(), ptr::null(), &mut opts);
            sys::av_dict_free(&mut opts);
            check(r).map_err(|_| "Kutforge cannot read this file. It may be damaged, incomplete or in an unusual format.".to_owned())?;
            let mut me = Input(c, Default::default());
            let stamp = std::fs::metadata(path).ok().and_then(|m| Some((m.len(), m.modified().ok()?)));
            // The library decodes a stretch of every video just to work out what it is.
            // That is done once per file; from then on the answers are filled in.
            let name = CStr::from_ptr((*(*c).iformat).name).to_string_lossy();
            let known = stamp.filter(|_| ["mov", "matroska", "wav"].iter().any(|k| name.starts_with(k)));
            if let Some(f) = known.and_then(|k| FACTS.lock().unwrap().get_or_insert_default().get(path).filter(|x| x.0 == k).map(|x| x.1.clone())) {
                if f.apply(c) { me.1 = f; return Ok(me); }
            }
            check(sys::avformat_find_stream_info(c, ptr::null_mut()))?;
            me.1 = Arc::new(Facts::of(c));
            if let Some(k) = known {
                let mut g = FACTS.lock().unwrap(); let g = g.get_or_insert_default();
                if g.len() >= 512 { g.clear(); }
                g.insert(path.to_owned(), (k, me.1.clone()));
            }
            Ok(me)
        }
    }
    fn best(&self, kind: sys::AVMediaType) -> Option<usize> { if kind == sys::AVMediaType::AVMEDIA_TYPE_VIDEO { self.1.video } else { self.1.audio } }
    /// Pictures per second, as well as the file tells.
    fn rate(&self, i: usize) -> f64 { self.1.streams.get(i).map_or(0.0, |s| s.guess) }
    fn stream(&self, i: usize) -> *mut sys::AVStream { unsafe { *(*self.0).streams.add(i) } }
    /// Seconds at which this file's clock starts: source time 0.
    fn origin(&self) -> f64 { let s = unsafe { (*self.0).start_time }; if s == sys::AV_NOPTS_VALUE { 0.0 } else { s as f64 / sys::AV_TIME_BASE as f64 } }
    fn duration(&self) -> f64 {
        let d = unsafe { (*self.0).duration };
        if d == sys::AV_NOPTS_VALUE || d < 0 { return 0.0; }
        let d = d as f64 / sys::AV_TIME_BASE as f64;
        // Matroska counts from zero even when the first picture comes later.
        let name = unsafe { CStr::from_ptr((*(*self.0).iformat).name) }.to_string_lossy();
        if name.starts_with("matroska") && self.origin() > 0.0 { (d - self.origin()).max(0.0) } else { d }
    }
}

/// What a thorough look at a file found out.
#[derive(Default)]
struct Facts { streams: Vec<StreamFacts>, video: Option<usize>, audio: Option<usize>, start: i64, duration: i64 }
struct StreamFacts { par: *mut sys::AVCodecParameters, avg: sys::AVRational, base: sys::AVRational, sar: sys::AVRational, start: i64, duration: i64, guess: f64 }
// SAFETY: the parameters are only read once they are made, and freed with their owner.
unsafe impl Send for StreamFacts {}
unsafe impl Sync for StreamFacts {}
impl Drop for StreamFacts { fn drop(&mut self) { unsafe { sys::avcodec_parameters_free(&mut self.par) } } }
type Known = HashMap<std::path::PathBuf, ((u64, std::time::SystemTime), Arc<Facts>)>;
static FACTS: Mutex<Option<Known>> = Mutex::new(None);
impl Facts {
    unsafe fn of(c: *mut sys::AVFormatContext) -> Facts {
        let best = |k| { let i = sys::av_find_best_stream(c, k, -1, -1, ptr::null_mut(), 0); (i >= 0).then_some(i as usize) };
        let streams = (0..(*c).nb_streams as usize).map(|i| {
            let s = *(*c).streams.add(i); let mut par = sys::avcodec_parameters_alloc();
            if sys::avcodec_parameters_copy(par, (*s).codecpar) < 0 { sys::avcodec_parameters_free(&mut par); }
            StreamFacts { par, avg: (*s).avg_frame_rate, base: (*s).r_frame_rate, sar: (*s).sample_aspect_ratio, start: (*s).start_time, duration: (*s).duration, guess: q2d(sys::av_guess_frame_rate(c, s, ptr::null_mut())) }
        }).collect();
        Facts { streams, video: best(sys::AVMediaType::AVMEDIA_TYPE_VIDEO), audio: best(sys::AVMediaType::AVMEDIA_TYPE_AUDIO), start: (*c).start_time, duration: (*c).duration }
    }
    /// Fills the answers into a file just opened. False: this is not the same file after all.
    unsafe fn apply(&self, c: *mut sys::AVFormatContext) -> bool {
        let at = |i: usize| *(*c).streams.add(i);
        if (*c).nb_streams as usize != self.streams.len() || self.streams.iter().enumerate().any(|(i, f)| f.par.is_null() || (*(*at(i)).codecpar).codec_type != (*f.par).codec_type || (*(*at(i)).codecpar).codec_id != (*f.par).codec_id) { return false; }
        for (i, f) in self.streams.iter().enumerate() {
            let s = at(i);
            if sys::avcodec_parameters_copy((*s).codecpar, f.par) < 0 { return false; }
            (*s).avg_frame_rate = f.avg; (*s).r_frame_rate = f.base; (*s).sample_aspect_ratio = f.sar; (*s).start_time = f.start; (*s).duration = f.duration;
        }
        (*c).start_time = self.start; (*c).duration = self.duration;
        true
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Probe { pub duration: f64, pub width: u32, pub height: u32, pub fps: f64, pub has_video: bool, pub has_audio: bool, pub codec: String }

unsafe fn is_cover(st: *mut sys::AVStream) -> bool { (*st).disposition & sys::AV_DISPOSITION_ATTACHED_PIC != 0 }

/// Rotation in quarter turns clockwise, from the display matrix phones write.
unsafe fn quarter_turns(st: *mut sys::AVStream) -> u8 {
    let par = (*st).codecpar;
    let sd = sys::av_packet_side_data_get((*par).coded_side_data, (*par).nb_coded_side_data, sys::AVPacketSideDataType::AV_PKT_DATA_DISPLAYMATRIX);
    if sd.is_null() || (*sd).size < 36 { return 0; }
    let a = -sys::av_display_rotation_get((*sd).data as *const i32);
    if !a.is_finite() { return 0; }
    ((a / 90.0).round() as i64).rem_euclid(4) as u8
}

pub fn probe(path: &Path) -> Res<Probe> {
    let f = Input::open(path)?;
    let mut p = Probe { duration: f.duration(), ..Default::default() };
    if let Some(i) = f.best(sys::AVMediaType::AVMEDIA_TYPE_VIDEO) {
        unsafe {
            let st = f.stream(i); let par = (*st).codecpar;
            if !is_cover(st) && (*par).width > 0 {
                p.has_video = true;
                let sar = q2d(sys::av_guess_sample_aspect_ratio(f.0, st, ptr::null_mut()));
                let sar = if sar > 0.01 && sar < 100.0 { sar } else { 1.0 };
                let (mut w, mut h) = ((*par).width as f64, (*par).height as f64);
                if sar >= 1.0 { w *= sar } else { h /= sar }
                if quarter_turns(st) % 2 == 1 { std::mem::swap(&mut w, &mut h); }
                if w > 32768.0 || h > 32768.0 { return Err("This video is too large.".into()); }
                p.width = w.round() as u32; p.height = h.round() as u32;
                let r = f.rate(i);
                p.fps = if r.is_finite() && r > 0.0 && r < 1000.0 { r } else { 30.0 };
                p.codec = CStr::from_ptr(sys::avcodec_get_name((*par).codec_id)).to_string_lossy().into_owned();
                if sys::avcodec_find_decoder((*par).codec_id).is_null() { return Err(format!("Kutforge has no decoder for this video ({}).", p.codec)); }
                if p.duration <= 0.0 { p.duration = ((*st).duration.max(0)) as f64 * q2d((*st).time_base); }
            }
        }
    }
    if let Some(i) = f.best(sys::AVMediaType::AVMEDIA_TYPE_AUDIO) {
        unsafe { let par = (*f.stream(i)).codecpar; p.has_audio = !sys::avcodec_find_decoder((*par).codec_id).is_null() && RATES.contains(&(*par).sample_rate); }
    }
    if !p.has_video && !p.has_audio { return Err("There is no video or sound in this file.".into()); }
    if p.duration <= 0.0 { return Err("This file is incomplete: it does not say how long it is.".into()); }
    Ok(p)
}

/// Sample rates that exist.
const RATES: std::ops::RangeInclusive<i32> = 1000..=768_000;

struct Codec(*mut sys::AVCodecContext);
unsafe impl Send for Codec {}
impl Drop for Codec { fn drop(&mut self) { unsafe { sys::avcodec_free_context(&mut self.0) } } }
struct Packet(*mut sys::AVPacket);
unsafe impl Send for Packet {}
impl Drop for Packet { fn drop(&mut self) { unsafe { sys::av_packet_free(&mut self.0) } } }

pub struct AvFrame(*mut sys::AVFrame);
// The frame's data is never written after decoding; the refcount is atomic.
unsafe impl Send for AvFrame {}
unsafe impl Sync for AvFrame {}
impl Drop for AvFrame { fn drop(&mut self) { unsafe { sys::av_frame_free(&mut self.0) } } }
impl AvFrame { fn new() -> AvFrame { AvFrame(unsafe { sys::av_frame_alloc() }) } }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layout { I420, I422, I444, Nv12, I420p10, P010 }
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Matrix { Bt601, Bt709, Bt2020 }
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Transfer { Sdr, Pq, Hlg }

/// A decoded picture. Cloning shares the pixels.
#[derive(Clone)]
pub struct Frame {
    av: Arc<AvFrame>,
    /// Seconds from the file's start.
    pub pts: f64,
    pub dur: f64,
    pub w: u32,
    pub h: u32,
    /// Some = YUV planes; None = premultiplied RGBA in one plane.
    pub layout: Option<Layout>,
    pub full_range: bool,
    pub matrix: Matrix,
    pub transfer: Transfer,
    pub turns: u8,
    pub bytes: usize,
    number: usize,
}
/// Every picture gets a number of its own. (Its place in memory is no name: the next one
/// can come to lie there, and was then taken for a picture already drawn.)
fn number() -> usize { static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(1); N.fetch_add(1, std::sync::atomic::Ordering::Relaxed) }
/// Files whose end could not be read, and the second from which on nothing came.
static SHORT: std::sync::Mutex<std::collections::BTreeMap<std::path::PathBuf, f64>> = std::sync::Mutex::new(std::collections::BTreeMap::new());
pub fn note_short(path: &Path, from: f64) { let mut m = SHORT.lock().unwrap_or_else(|e| e.into_inner()); if m.len() < 10_000 { let v = m.entry(path.to_owned()).or_insert(f64::INFINITY); *v = v.min(from.max(0.0)); } }
pub fn short(path: &Path) -> Option<f64> { SHORT.lock().unwrap_or_else(|e| e.into_inner()).get(path).copied() }
pub fn forget_short(path: &Path) { SHORT.lock().unwrap_or_else(|e| e.into_inner()).remove(path); }
/// Reading has ended with `r`: is there more in the file than came out of it? `last` is the time
/// stamp of the last piece that came since the last jump, `end` where that piece ends.
/// Only what is certain counts. A picture that is shorter than its sound is nothing unusual, and
/// neither is a table of contents that lists moments instead of pieces.
unsafe fn cut_off(input: &Input, path: &Path, st: usize, r: i32, last: i64, end: i64) -> bool { unsafe {
    if r != sys::AVERROR_EOF { return r != sys::AVERROR(sys::EAGAIN); }
    let s = input.stream(st);
    match CStr::from_ptr((*(*input.0).iformat).name).to_bytes() {
        // MP4 and MOV know every single piece.
        n if n.starts_with(b"mov") => { let n = sys::avformat_index_get_entries_count(s); if n < 2 { return false; } let e = sys::avformat_index_get_entry(s, n - 1); !e.is_null() && (*e).timestamp > last }
        // FLAC says how long it is.
        b"flac" => end != i64::MIN && (*s).duration > 0 && ((*s).duration - end) as f64 * q2d((*s).time_base) > 0.5,
        _ => broke_off(path),
    }
} }
const NONE: (i64, i64) = (i64::MIN, i64::MIN);
unsafe fn piece(p: *mut sys::AVPacket) -> (i64, i64) { unsafe { let (d, t) = ((*p).dts, (*p).pts); let at = if d != sys::AV_NOPTS_VALUE { d } else { t }; (at, t.max(d).saturating_add((*p).duration.max(0))) } }
/// Is this file smaller than it says of itself? (A copy that was interrupted.) MKV, WebM, AVI,
/// WAV and AIFF begin with their size, WMV and most FLV and MP3 files have it in their first piece,
/// MP4 and MOV are boxes with a size each. TS and OGG say nothing of the kind, but consist of
/// packets, and a copy hardly ever stops exactly between two of them.
pub fn broke_off(path: &Path) -> bool {
    use std::io::Read;
    let Ok(mut f) = std::fs::File::open(path) else { return false };
    let Ok(len) = f.metadata().map(|m| m.len()) else { return false };
    let mut b = vec![]; if (&mut f).take(65536).read_to_end(&mut b).is_err() || b.len() < 64 { return false; }
    let be = |i: usize| u32::from_be_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]) as u64;
    // A few bytes too many or too few are the writer's carelessness.
    let less = |size: u64| len + 4096 < size;
    let find = |w: &[u8]| b.windows(w.len()).position(|x| x == w);
    let mut read = |at: u64, n: usize| -> Option<Vec<u8>> { let mut v = vec![0; n]; std::io::Seek::seek(&mut f, std::io::SeekFrom::Start(at)).ok()?; f.read_exact(&mut v).ok()?; Some(v) };
    // Whole packets of 188 bytes, 192 with a time in front, 204 with a checksum behind.
    for (n, at) in [(188, 0), (192, 4), (204, 0)] { if (0..5).all(|i| b.get(at + i * n) == Some(&0x47)) { return len % n as u64 != 0; } }
    match &b[..4] {
        // The sound, picture or text of an FLV ends with its own length.
        b"FLV\x01" => {
            let said = [&b"\0\x08filesize\0"[..], b"\0\x08fileSize\0"].iter().find_map(|w| { let i = find(w)? + w.len(); Some(f64::from_be_bytes(b.get(i..i + 8)?.try_into().ok()?)) }).filter(|n| *n > 0.0 && *n < 1e15);
            if let Some(n) = said { return less(n as u64); }
            let Some(n) = read(len - 4, 4).map(|v| u32::from_be_bytes([v[0], v[1], v[2], v[3]]) as u64) else { return false };
            // (Some programs write no length behind the last one.)
            n != 0 && !(n > 11 && n + 13 <= len && read(len - 4 - n, 4).is_some_and(|t| matches!(t[0] & 0x1F, 8 | 9 | 18) && u32::from_be_bytes([0, t[1], t[2], t[3]]) as u64 + 11 == n))
        }
        // WMV and WMA. The size does not count if it was made while it was sent.
        [0x30, 0x26, 0xB2, 0x75] => {
            let Some(p) = find(&[0xA1, 0xDC, 0xAB, 0x8C, 0x47, 0xA9, 0xCF, 0x11, 0x8E, 0xE4, 0x00, 0xC0, 0x0C, 0x20, 0x53, 0x65]).and_then(|i| b.get(i..i + 92)) else { return false };
            p[88] & 1 == 0 && less(u64::from_le_bytes(p[40..48].try_into().unwrap()))
        }
        b"OggS" => {
            // The last page: is there as much behind its beginning as it says?
            let from = len.saturating_sub(131_072); let Some(t) = read(from, (len - from) as usize) else { return false };
            let Some(i) = t.windows(5).rposition(|w| w == b"OggS\0") else { return false }; let p = &t[i..];
            let Some(parts) = p.get(26).and_then(|n| p.get(27..27 + *n as usize)) else { return true };
            27 + parts.len() + parts.iter().map(|x| *x as usize).sum::<usize>() > p.len()
        }
        _ if matches!(&b[4..8], b"ftyp" | b"moov" | b"mdat" | b"wide" | b"free" | b"skip" | b"pnot") => {
            let mut at = 0u64;
            for _ in 0..64 {
                let Some(h) = read(at, 16.min(len - at) as usize).filter(|h| h.len() >= 8) else { return false };
                let n = match u32::from_be_bytes([h[0], h[1], h[2], h[3]]) as u64 { 0 => return false, 1 if h.len() == 16 => u64::from_be_bytes(h[8..].try_into().unwrap()), n => n };
                if n < 8 { return false; }
                at = at.saturating_add(n); if at > len { return less(at); } if at == len { return false; }
            }
            false
        }
        b"RIFF" => { let n = u32::from_le_bytes([b[4], b[5], b[6], b[7]]) as u64; n < 0xFFFF_FFFF && less(n + 8) }
        b"FORM" => less(be(4) + 8),
        [0x1A, 0x45, 0xDF, 0xA3] => {
            // Lengths there are numbers of 1 to 8 bytes; all ones means that it was not known.
            let num = |i: usize| -> Option<(u64, usize)> { let n = b.get(i)?.leading_zeros() as usize + 1; if n > 8 { return None; } let v = b.get(i..i + n)?.iter().enumerate().fold(0u64, |v, (k, x)| v << 8 | if k == 0 { (*x as u64) & ((1 << (8 - n)) - 1) } else { *x as u64 }); Some((if v == (1 << (7 * n)) - 1 { u64::MAX } else { v }, n)) };
            let Some((head, n)) = num(4) else { return false }; let at = 4 + n + head.min(4096) as usize;
            if b.get(at..at + 4) != Some(&[0x18, 0x53, 0x80, 0x67][..]) { return false; }
            num(at + 4).is_some_and(|(size, n)| size != u64::MAX && less(size.saturating_add((at + 4 + n) as u64)))
        }
        _ => {
            // Behind the tags (which can be a cover of megabytes) comes the first piece.
            let skip = if &b[..3] == b"ID3" { 10 + b[6..10].iter().fold(0u64, |v, x| v << 7 | (*x & 0x7F) as u64) } else { 0 };
            let Some(h) = read(skip, 256) else { return false };
            if h[0] != 0xFF || h[1] & 0xE0 != 0xE0 { return false; }
            let Some(x) = h.windows(4).position(|w| w == b"Xing" || w == b"Info").filter(|x| x + 16 <= h.len()) else { return false };
            // Marks: 1 = number of pieces is given, 2 = number of bytes.
            let flags = h[x + 7]; let at = x + 8 + if flags & 1 != 0 { 4 } else { 0 };
            flags & 2 != 0 && less(skip + u32::from_be_bytes([h[at], h[at + 1], h[at + 2], h[at + 3]]) as u64)
        }
    }
}
impl Frame {
    /// A small black picture, for getting the graphics driver going.
    pub fn blank(layout: Layout) -> Option<Frame> {
        let f = AvFrame::new();
        if f.0.is_null() { return None; }
        unsafe {
            (*f.0).width = 64; (*f.0).height = 64;
            (*f.0).format = match layout { Layout::Nv12 => sys::AVPixelFormat::AV_PIX_FMT_NV12, _ => sys::AVPixelFormat::AV_PIX_FMT_YUV420P } as i32;
            if sys::av_frame_get_buffer(f.0, 0) < 0 { return None; }
            for i in 0..3 { if !(*f.0).data[i].is_null() { ptr::write_bytes((*f.0).data[i], 16, (*f.0).linesize[i] as usize * if i == 0 { 64 } else { 32 }); } }
        }
        Some(Frame { av: Arc::new(f), pts: 0.0, dur: 0.1, w: 64, h: 64, layout: Some(layout), full_range: false, matrix: Matrix::Bt709, transfer: Transfer::Sdr, turns: 0, bytes: 6144, number: number() })
    }
    /// Plane data with its stride in bytes.
    pub fn plane(&self, i: usize) -> (&[u8], usize) {
        unsafe {
            let f = self.av.0;
            let stride = (*f).linesize[i];
            let h = if i == 0 || matches!(self.layout, None | Some(Layout::I422 | Layout::I444)) { self.h } else { self.h.div_ceil(2) };
            if stride <= 0 || (*f).data[i].is_null() { return (&[], 0); }
            // The last row may be shorter than its stride.
            let row = self.row_bytes(i);
            (std::slice::from_raw_parts((*f).data[i], stride as usize * (h as usize - 1) + row), stride as usize)
        }
    }
    pub fn row_bytes(&self, i: usize) -> usize {
        let (w, c) = (self.w as usize, (self.w as usize).div_ceil(2));
        match (self.layout, i) {
            (None, _) => w * 4,
            (Some(Layout::I420p10 | Layout::P010), 0) => w * 2,
            (Some(Layout::I420p10), _) => c * 2,
            (Some(Layout::P010), _) => c * 4,
            (_, 0) | (Some(Layout::I444), _) => w,
            (Some(Layout::Nv12), _) => c * 2,
            _ => c,
        }
    }
    pub fn id(&self) -> usize { self.number }
    /// Scales straight to NV12 (BT.709, limited range), the exporter's shortcut
    /// for a picture that fills the frame untouched.
    pub fn to_nv12(&self, sc: &mut Scaler, w: u32, h: u32, out: &mut Vec<u8>) -> Res<()> { sc.pack(self, w, h, false, out) }
    /// The same as three separate planes (yuv420p), which software encoders take as they are.
    pub fn to_i420(&self, sc: &mut Scaler, w: u32, h: u32, out: &mut Vec<u8>) -> Res<()> { sc.pack(self, w, h, true, out) }
    /// A small RGBA copy, at most `max` on its long side (thumbnails).
    pub fn thumbnail(&self, max: u32) -> Res<(u32, u32, Vec<u8>)> {
        let k = (max as f64 / self.w.max(self.h) as f64).min(1.0);
        let (w, h) = (((self.w as f64 * k) as u32).max(2), ((self.h as f64 * k) as u32).max(2));
        let mut out = vec![0u8; (w * h * 4) as usize];
        unsafe {
            let f = self.av.0;
            let s = sys::sws_getContext(self.w as i32, self.h as i32, std::mem::transmute::<i32, sys::AVPixelFormat>((*f).format), w as i32, h as i32, sys::AVPixelFormat::AV_PIX_FMT_RGBA, sys::SWS_AREA as i32, ptr::null_mut(), ptr::null_mut(), ptr::null());
            if s.is_null() { return Err("scaler".into()); }
            set_colour(s, self, false);
            let d = [out.as_mut_ptr(), ptr::null_mut(), ptr::null_mut(), ptr::null_mut()];
            let ds = [w as i32 * 4, 0, 0, 0];
            sys::sws_scale(s, (*f).data.as_ptr() as *const *const u8, (*f).linesize.as_ptr(), 0, self.h as i32, d.as_ptr(), ds.as_ptr());
            sys::sws_freeContext(s);
        }
        if self.turns == 0 { return Ok((w, h, out)); }
        let (rw, rh) = if self.turns % 2 == 1 { (h, w) } else { (w, h) };
        let mut r = vec![0u8; out.len()];
        for y in 0..h { for x in 0..w {
            let (dx, dy) = match self.turns { 1 => (h - 1 - y, x), 2 => (w - 1 - x, h - 1 - y), _ => (y, w - 1 - x) };
            let (a, b) = (((y * w + x) * 4) as usize, ((dy * rw + dx) * 4) as usize);
            r[b..b + 4].copy_from_slice(&out[a..a + 4]);
        } }
        Ok((rw, rh, r))
    }
    /// Whether `to_nv12` gives the same colours as the compositor would.
    pub fn is_plain_709(&self) -> bool { matches!(self.layout, Some(Layout::I420 | Layout::Nv12)) && !self.full_range && self.matrix == Matrix::Bt709 && self.transfer == Transfer::Sdr && self.turns == 0 }
}

unsafe fn set_colour(s: *mut sys::SwsContext, f: &Frame, _out709: bool) {
    let m = |m: Matrix| sys::sws_getCoefficients(match m { Matrix::Bt601 => sys::SWS_CS_ITU601, Matrix::Bt709 => sys::SWS_CS_ITU709, Matrix::Bt2020 => sys::SWS_CS_BT2020 });
    sys::sws_setColorspaceDetails(s, m(f.matrix), f.full_range as i32, m(Matrix::Bt709), 1, 0, 1 << 16, 1 << 16);
}

/// Reuses one software scaler while sizes stay the same.
#[derive(Default)]
pub struct Scaler { ctx: Option<(ScalerPtr, (u32, u32, i32, u32, u32, bool))> }
struct ScalerPtr(*mut sys::SwsContext);
unsafe impl Send for ScalerPtr {}
impl Drop for ScalerPtr { fn drop(&mut self) { unsafe { sys::sws_freeContext(self.0) } } }
impl Scaler {
    fn pack(&mut self, f: &Frame, w: u32, h: u32, planar: bool, out: &mut Vec<u8>) -> Res<()> {
        let (wu, hu) = (w as usize, h as usize);
        out.resize(wu * hu + wu.div_ceil(2) * 2 * hu.div_ceil(2), 0);
        if f.w == w && f.h == h && w % 2 == 0 && matches!(f.layout, Some(Layout::I420 | Layout::Nv12)) {
            let (y, uv) = out.split_at_mut(wu * hu);
            let (s, st) = f.plane(0);
            for (d, s) in y.chunks_exact_mut(wu).zip(s.chunks(st)) { d.copy_from_slice(&s[..wu]); }
            if planar {
                let (du, dv) = uv.split_at_mut(wu / 2 * (hu.div_ceil(2)));
                if f.layout == Some(Layout::Nv12) { let (s, st) = f.plane(1); for ((du, dv), s) in du.chunks_exact_mut(wu / 2).zip(dv.chunks_exact_mut(wu / 2)).zip(s.chunks(st)) { for ((u, v), s) in du.iter_mut().zip(dv).zip(s.chunks_exact(2)) { *u = s[0]; *v = s[1]; } } }
                else { for (d, i) in [(du, 1), (dv, 2)] { let (s, st) = f.plane(i); for (d, s) in d.chunks_exact_mut(wu / 2).zip(s.chunks(st)) { d.copy_from_slice(&s[..wu / 2]); } } }
            } else if f.layout == Some(Layout::Nv12) {
                let (s, st) = f.plane(1);
                for (d, s) in uv.chunks_exact_mut(wu).zip(s.chunks(st)) { d.copy_from_slice(&s[..wu]); }
            } else {
                let ((u, us), (v, vs)) = (f.plane(1), f.plane(2));
                for ((d, u), v) in uv.chunks_exact_mut(wu).zip(u.chunks(us)).zip(v.chunks(vs)) {
                    for ((d, u), v) in d.chunks_exact_mut(2).zip(&u[..wu / 2]).zip(&v[..wu / 2]) { d[0] = *u; d[1] = *v; }
                }
            }
            return Ok(());
        }
        unsafe {
            let fmt = (*f.av.0).format; let key = (f.w, f.h, fmt, w, h, planar);
            if self.ctx.as_ref().is_none_or(|c| c.1 != key) {
                self.ctx = None;
                let s = sys::sws_getContext(f.w as i32, f.h as i32, std::mem::transmute::<i32, sys::AVPixelFormat>(fmt), w as i32, h as i32, if planar { sys::AVPixelFormat::AV_PIX_FMT_YUV420P } else { sys::AVPixelFormat::AV_PIX_FMT_NV12 }, sys::SWS_BICUBIC as i32, ptr::null_mut(), ptr::null_mut(), ptr::null());
                if s.is_null() { return Err("The picture could not be scaled.".into()); }
                let c = sys::sws_getCoefficients(sys::SWS_CS_ITU709);
                sys::sws_setColorspaceDetails(s, c, 0, c, 0, 0, 1 << 16, 1 << 16);
                self.ctx = Some((ScalerPtr(s), key));
            }
            let s = self.ctx.as_ref().unwrap().0.0;
            let (y, uv) = out.split_at_mut(wu * hu);
            let half = w.div_ceil(2) as i32;
            let (d, ds) = if planar { let n = half as usize * hu.div_ceil(2); let (u, v) = uv.split_at_mut(n); ([y.as_mut_ptr(), u.as_mut_ptr(), v.as_mut_ptr(), ptr::null_mut()], [w as i32, half, half, 0]) }
                else { ([y.as_mut_ptr(), uv.as_mut_ptr(), ptr::null_mut(), ptr::null_mut()], [w as i32, half * 2, 0, 0]) };
            sys::sws_scale(s, (*f.av.0).data.as_ptr() as *const *const u8, (*f.av.0).linesize.as_ptr(), 0, f.h as i32, d.as_ptr(), ds.as_ptr());
        }
        Ok(())
    }
}

pub struct VideoReader {
    input: Input, codec: Codec, pkt: Packet, st: usize, tb: f64, origin: f64, frame_dur: f64, /** pictures come at uneven times */ uneven: bool, /** times of the pictures read but not shown yet */ seen: Vec<f64>, /** where a hurry was going */ aim: f64, turns: u8, sent_eof: bool, done: bool,
    hw: bool, sws: Option<ScalerPtr>, last_pts: f64, skip_until: f64, keys: bool,
    /** the newest picture before `aim`, not yet fetched from the graphics card */ kept: Option<AvFrame>, /** the one after it */ then: Option<AvFrame>, /** show the next one, wanted or not */ peek: bool, /** pictures that came out since the last jump */ pub count: usize,
    /** while reading on: so many pictures are begun before the first one is fetched */ lag: usize, begun: std::collections::VecDeque<AvFrame>, trouble: Option<String>,
    /** the only moments anybody will ask for, in order */ only: Option<Arc<[f64]>>, /** the newest picture passed over because of that */ over: Option<AvFrame>,
    path: std::path::PathBuf, /** time stamps of the last piece read since the last jump: its own and that of its end */ piece: (i64, i64), cut: bool,
}

/// One link to the graphics card for all videos: making one takes a tenth of a
/// second and more, which every cut to another file would pay again.
struct Card(*mut sys::AVBufferRef);
unsafe impl Send for Card {}
static CARD: std::sync::Mutex<Option<Card>> = std::sync::Mutex::new(None);
/// Whether graphics cards can read videos on this system.
pub const CARDS: bool = cfg!(any(windows, target_os = "linux"));
#[cfg(not(target_os = "linux"))]
unsafe fn link(d: &mut *mut sys::AVBufferRef) -> bool { unsafe { sys::av_hwdevice_ctx_create(d, sys::AVHWDeviceType::AV_HWDEVICE_TYPE_D3D11VA, ptr::null(), ptr::null_mut(), 0) >= 0 } }
/// The first card that answers: AMD and Intel through VA-API, NVIDIA through its own driver.
#[cfg(target_os = "linux")]
unsafe fn link(d: &mut *mut sys::AVBufferRef) -> bool {
    use crate::cards::*;
    cards().iter().any(|c| {
        let (kind, node) = if c.maker == Maker::Nvidia { (sys::AVHWDeviceType::AV_HWDEVICE_TYPE_CUDA, None) } else { (sys::AVHWDeviceType::AV_HWDEVICE_TYPE_VAAPI, std::ffi::CString::new(c.node.to_string_lossy().as_bytes()).ok()) };
        // SAFETY: the name outlives the call; `d` is written only when it works.
        unsafe { sys::av_hwdevice_ctx_create(d, kind, node.as_ref().map_or(ptr::null(), |n| n.as_ptr()), ptr::null_mut(), 0) >= 0 }
    })
}
fn card() -> *mut sys::AVBufferRef {
    let mut g = CARD.lock().unwrap_or_else(|e| e.into_inner());
    unsafe {
        if g.is_none() { let mut d: *mut sys::AVBufferRef = ptr::null_mut(); if link(&mut d) { *g = Some(Card(d)); } }
        g.as_ref().map_or(ptr::null_mut(), |c| sys::av_buffer_ref(c.0))
    }
}
/// After a failure: the next video gets a new link (a driver may have restarted).
pub fn forget_card() { if let Some(mut c) = CARD.lock().unwrap_or_else(|e| e.into_inner()).take() { unsafe { sys::av_buffer_unref(&mut c.0); } } }
/// How much work showing a video is, in 1080p H.264 pictures per second.
pub fn effort(w: u32, h: u32, fps: f64, codec: f64) -> f64 { w as f64 * h as f64 / (1920.0 * 1080.0) * if fps > 0.0 { fps } else { 30.0 } * codec }
/// What this computer's processor can decode, in the same measure (carefully).
pub fn capacity() -> f64 { std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4).min(16) as f64 * 60.0 }

/// `size`: one picture in 1080p H.264 pictures; `bits`: its data; `capacity`: of this computer.
fn quick_enough(size: f64, bits: f64, capacity: f64) -> bool { let seconds = size / capacity + bits / (150e6 * capacity / 60.0); seconds < 1.0 / 300.0 }

unsafe extern "C" fn pick_card(c: *mut sys::AVCodecContext, mut f: *const sys::AVPixelFormat) -> sys::AVPixelFormat {
    let first = f;
    let kind = if (*c).hw_device_ctx.is_null() { sys::AVHWDeviceType::AV_HWDEVICE_TYPE_NONE } else { (*((*(*c).hw_device_ctx).data as *const sys::AVHWDeviceContext)).type_ };
    let want = match kind { sys::AVHWDeviceType::AV_HWDEVICE_TYPE_D3D11VA => sys::AVPixelFormat::AV_PIX_FMT_D3D11, sys::AVHWDeviceType::AV_HWDEVICE_TYPE_VAAPI => sys::AVPixelFormat::AV_PIX_FMT_VAAPI, sys::AVHWDeviceType::AV_HWDEVICE_TYPE_CUDA => sys::AVPixelFormat::AV_PIX_FMT_CUDA, _ => sys::AVPixelFormat::AV_PIX_FMT_NONE };
    while *f != sys::AVPixelFormat::AV_PIX_FMT_NONE { if *f == want { return *f; } f = f.add(1); }
    // Not offered for this stream: the last entry is always the software format.
    let mut l = first;
    while *l.add(1) != sys::AVPixelFormat::AV_PIX_FMT_NONE { l = l.add(1); }
    *l
}

impl VideoReader {
    /// `hw`: let the graphics card decode if it can (Windows and Linux). Falls back by itself.
    pub fn open(path: &Path, hw: bool, threads: usize) -> Res<VideoReader> {
        let input = Input::open(path)?;
        let st = input.best(sys::AVMediaType::AVMEDIA_TYPE_VIDEO).ok_or("There is no video in this file.")?;
        unsafe {
            let s = input.stream(st);
            for i in 0..(*input.0).nb_streams as usize { if i != st { (*input.stream(i)).discard = sys::AVDiscard::AVDISCARD_ALL; } }
            let dec = sys::avcodec_find_decoder((*(*s).codecpar).codec_id);
            if dec.is_null() { return Err("Kutforge has no decoder for this video.".into()); }
            let codec = Codec(sys::avcodec_alloc_context3(dec));
            check(sys::avcodec_parameters_to_context(codec.0, (*s).codecpar))?;
            (*codec.0).pkt_timebase = (*s).time_base;
            (*codec.0).thread_count = threads.clamp(1, 16) as i32;
            let mut on = false;
            if hw && CARDS {
                let dev = card();
                if !dev.is_null() {
                    (*codec.0).hw_device_ctx = dev; // freed with the codec
                    (*codec.0).get_format = Some(pick_card);
                    (*codec.0).extra_hw_frames = 4;
                    on = true;
                }
            }
            check(sys::avcodec_open2(codec.0, dec, ptr::null_mut()))?;
            let fps = input.rate(st);
            let frame_dur = if fps.is_finite() && fps > 0.5 && fps < 1000.0 { 1.0 / fps } else { 1.0 / 30.0 };
            let (avg, base) = (q2d((*s).avg_frame_rate), q2d((*s).r_frame_rate));
            let uneven = !(avg > 0.0 && base > 0.0 && (avg / base - 1.0).abs() < 0.01);
            let (tb, origin, turns) = (q2d((*s).time_base), input.origin(), quarter_turns(s));
            // Matroska reads its table of contents when it first jumps. Without it
            // nobody can tell how far away a key frame is.
            if CStr::from_ptr((*(*input.0).iformat).name).to_bytes().starts_with(b"matroska") { sys::av_seek_frame(input.0, st as i32, (*s).start_time.max(0), sys::AVSEEK_FLAG_BACKWARD); }
            Ok(VideoReader { input, codec, pkt: Packet(sys::av_packet_alloc()), st, tb, origin, frame_dur, uneven, seen: vec![], aim: 0.0, turns, sent_eof: false, done: false, hw: on, sws: None, last_pts: f64::NEG_INFINITY, skip_until: f64::NEG_INFINITY, keys: false, kept: None, then: None, peek: false, count: 0, lag: 0, begun: Default::default(), trouble: None, only: None, over: None, path: path.to_owned(), piece: NONE, cut: false })
        }
    }
    pub fn frame_dur(&self) -> f64 { self.frame_dur }
    /// Whether the processor manages this video easily. Then it is the better
    /// choice: it jumps faster, because nothing has to come back from the card.
    pub fn easy(path: &Path) -> bool {
        let Ok(i) = Input::open(path) else { return true }; let Some(st) = i.best(sys::AVMediaType::AVMEDIA_TYPE_VIDEO) else { return true };
        unsafe {
            let c = (*i.stream(st)).codecpar; let fps = i.rate(st);
            let k = match (*c).codec_id { sys::AVCodecID::AV_CODEC_ID_HEVC => 1.7, sys::AVCodecID::AV_CODEC_ID_AV1 => 1.7, sys::AVCodecID::AV_CODEC_ID_VP9 => 1.3, _ => 1.0 };
            effort((*c).width.max(0) as u32, (*c).height.max(0) as u32, fps, k) < capacity() * 0.25
        }
    }
    /// Whether the processor, with nothing else to do, reads this video at least as
    /// fast as a graphics card gives its pictures back (some 300 a second). Footage
    /// with a high data rate takes longer: about a second per 150 Mbit and core.
    pub fn quick(path: &Path) -> bool {
        let Ok(i) = Input::open(path) else { return true }; let Some(st) = i.best(sys::AVMediaType::AVMEDIA_TYPE_VIDEO) else { return true };
        unsafe {
            let c = (*i.stream(st)).codecpar; let fps = i.rate(st); let fps = if fps > 0.0 && fps < 1000.0 { fps } else { 30.0 };
            let k = match (*c).codec_id { sys::AVCodecID::AV_CODEC_ID_HEVC => 1.7, sys::AVCodecID::AV_CODEC_ID_AV1 => 1.7, sys::AVCodecID::AV_CODEC_ID_VP9 => 1.3, _ => 1.0 };
            quick_enough(effort((*c).width.max(0) as u32, (*c).height.max(0) as u32, 1.0, k), (*c).bit_rate.max(0) as f64 / fps, capacity())
        }
    }
    pub fn size(&self) -> (u32, u32) { unsafe { let c = self.codec.0; ((*c).width.max(0) as u32, (*c).height.max(0) as u32) } }
    /// Time of the key frame a seek to `t` would start from, if the file has an index.
    pub fn key_before(&self, t: f64) -> Option<f64> {
        unsafe {
            let s = self.input.stream(self.st);
            let ts = ((t + self.origin) / self.tb).round() as i64;
            let i = sys::av_index_search_timestamp(s, ts, sys::AVSEEK_FLAG_BACKWARD);
            if i < 0 { return None; }
            let e = sys::avformat_index_get_entry(s, i);
            if e.is_null() { None } else { Some((*e).timestamp as f64 * self.tb - self.origin) }
        }
    }
    /// Goes to a key frame at or before `t`.
    pub fn seek(&mut self, t: f64) -> Res<()> {
        self.piece = NONE;
        unsafe {
            let ts = ((t.max(0.0) + self.origin) / self.tb).floor() as i64;
            // Broadcast formats have no table of contents: their start is byte 0.
            let loose = (*(*self.input.0).iformat).flags & sys::AVFMT_TS_DISCONT != 0;
            let mut r = if t <= 0.0 && loose { -1 } else { sys::av_seek_frame(self.input.0, self.st as i32, ts, sys::AVSEEK_FLAG_BACKWARD) };
            if r < 0 { r = sys::av_seek_frame(self.input.0, self.st as i32, 0, sys::AVSEEK_FLAG_BACKWARD | sys::AVSEEK_FLAG_BYTE); }
            check(r)?;
            sys::avcodec_flush_buffers(self.codec.0);
        }
        self.sent_eof = false; self.done = false; self.last_pts = f64::NEG_INFINITY; self.skip_until = f64::NEG_INFINITY; self.seen.clear(); self.kept = None; self.then = None; self.peek = false; self.count = 0; self.begun.clear(); self.trouble = None; self.over = None;
        Ok(())
    }
    /// Pictures well before `t` that no other picture needs may be skipped.
    pub fn hurry_to(&mut self, t: f64) { self.aim = t; self.peek = false; self.skip_until = if self.uneven { f64::NEG_INFINITY } else { t - 4.0 * self.frame_dur }; }

    /// Gives the very next picture although it lies before the one being hurried to.
    pub fn show_one(&mut self) { self.peek = true; }

    /// The next picture in showing order; None at the end. After `hurry_to`, the
    /// pictures before that moment are passed over: only the one on screen then
    /// is made ready, which with a graphics card means one slow copy, not hundreds.
    pub fn next(&mut self) -> Res<Option<Frame>> {
        loop {
            let raw = match self.then.take() { Some(r) => Some(r), None => self.raw()? };
            let Some(raw) = raw else { return match self.kept.take().or_else(|| self.over.take()) { Some(k) => self.give(k), None => Ok(None) } };
            let at = self.time_of(&raw);
            let fast = self.aim.is_finite() && !self.peek && !self.keys;
            // (The last one of all is kept: it stays on screen after its time.)
            if !self.aim.is_finite() && self.useless(at) { self.count += 1; self.over = Some(raw); continue; }
            self.over = None;
            if at > self.aim + 0.0015 || !fast {
                if let Some(k) = self.kept.take() { self.then = Some(raw); return self.give(k); }
                return self.give(raw);
            }
            // It still shows at that moment: nothing newer needs to be looked at.
            if !self.uneven && at + self.frame_dur > self.aim + 0.0015 { if self.kept.take().is_some() { self.count += 1; } return self.give(raw); }
            if self.kept.replace(raw).is_some() { self.count += 1; }
        }
    }
    /// The graphics card works on several pictures at a time, but only if it is given
    /// them. Fetching each one before asking for the next would leave it idle between.
    /// Costs memory on the card, so only the exporter asks for it, before the first picture.
    pub fn overlap(&mut self, n: usize) { self.lag = n; unsafe { (*self.codec.0).extra_hw_frames += n as i32; } }
    /// While reading on, leaves out pictures that are on screen at none of these
    /// moments: every second one of 60 when 30 are exported. They are not fetched
    /// from the graphics card, and those that no other picture needs not even decoded.
    /// Only for videos with even times; `uneven` tells when that turns out wrong.
    pub fn only(&mut self, list: Option<&Arc<[f64]>>) -> bool {
        self.only = if self.uneven || self.keys { None } else { list.filter(|l| l.len() > 1 && (l[l.len() - 1] - l[0]) / (l.len() - 1) as f64 > self.frame_dur * 1.05).cloned() };
        self.only.is_some()
    }
    pub fn uneven(&self) -> bool { self.uneven }
    fn useless(&self, at: f64) -> bool {
        // A moment belongs to the picture that began up to 1.5 ms after it (see lanes);
        // one more millisecond on either side for files that round their times.
        let Some(l) = &self.only else { return false }; let i = l.partition_point(|t| t + 0.0015 < at - 0.001);
        // Beyond the last moment nothing is skipped, or the search would go on to the end of the file.
        l.get(i).is_some_and(|t| t + 0.0015 >= at + self.frame_dur + 0.001)
    }
    fn raw(&mut self) -> Res<Option<AvFrame>> {
        if !self.aim.is_finite() && !self.keys && self.trouble.is_none() {
            while self.begun.len() < self.lag { match self.decode() { Ok(Some(f)) => self.begun.push_back(f), Ok(None) => break, Err(e) => { self.trouble = Some(e); break } } }
        }
        if let Some(f) = self.begun.pop_front() { return Ok(Some(f)); }
        if let Some(e) = self.trouble.take() { return Err(e); }
        self.decode()
    }
    fn give(&mut self, raw: AvFrame) -> Res<Option<Frame>> { self.count += 1; self.finish(raw).map(Some) }
    fn time_of(&self, raw: &AvFrame) -> f64 { let ts = unsafe { (*raw.0).best_effort_timestamp }; if ts == sys::AV_NOPTS_VALUE { if self.last_pts.is_finite() { self.last_pts + self.frame_dur } else { 0.0 } } else { ts as f64 * self.tb - self.origin } }

    fn ended(&mut self) { self.done = true; if std::mem::take(&mut self.cut) { note_short(&self.path, if self.last_pts.is_finite() { self.last_pts + self.frame_dur } else { 0.0 }); } }
    /// The next picture as the decoder leaves it.
    fn decode(&mut self) -> Res<Option<AvFrame>> {
        if self.done { return Ok(None); }
        let raw = AvFrame::new();
        let mut bad = 0;
        unsafe {
            loop {
                let r = sys::avcodec_receive_frame(self.codec.0, raw.0);
                if r >= 0 { break; }
                if r == sys::AVERROR_EOF { self.ended(); return Ok(None); }
                if r != sys::AVERROR(sys::EAGAIN) { bad += 1; if bad > 200 { return Err(err(r)); } }
                if self.sent_eof { if r != sys::AVERROR(sys::EAGAIN) { continue; } self.ended(); return Ok(None); }
                sys::av_packet_unref(self.pkt.0);
                let r = sys::av_read_frame(self.input.0, self.pkt.0);
                if r < 0 { self.cut = cut_off(&self.input, &self.path, self.st, r, self.piece.0, self.piece.1); sys::avcodec_send_packet(self.codec.0, ptr::null()); self.sent_eof = true; continue; }
                if (*self.pkt.0).stream_index as usize != self.st { continue; }
                self.piece = piece(self.pkt.0);
                let p = (*self.pkt.0).pts;
                let at = p as f64 * self.tb - self.origin;
                let early = p != sys::AV_NOPTS_VALUE && (at < self.skip_until || !self.aim.is_finite() && self.useless(at));
                if p != sys::AV_NOPTS_VALUE && !self.keys && !self.uneven { self.seen.push(at); }
                (*self.codec.0).skip_frame = if self.keys { sys::AVDiscard::AVDISCARD_NONKEY } else if early { sys::AVDiscard::AVDISCARD_NONREF } else { sys::AVDiscard::AVDISCARD_DEFAULT };
                // A damaged packet is dropped; the decoder carries on with the next.
                if sys::avcodec_send_packet(self.codec.0, self.pkt.0) < 0 { bad += 1; if bad > 2000 { return Err("This video is too damaged to play.".into()); } }
                // A key frame stands alone: no need to feed the decoder until its queue is full.
                else if self.keys { sys::avcodec_send_packet(self.codec.0, ptr::null()); self.sent_eof = true; }
            }
        }
        let before = self.last_pts;
        let now = self.time_of(&raw);
        // A stamp made up here must not be made up again from the next one.
        if unsafe { (*raw.0).best_effort_timestamp } == sys::AV_NOPTS_VALUE { unsafe { (*raw.0).best_effort_timestamp = ((now + self.origin) / self.tb).round() as i64; } }
        self.last_pts = now;
        if !self.keys && !self.uneven && self.gap(before, now) {
            // The file said its pictures come evenly, but they do not. Then one that
            // was skipped may be the one to show: go back and skip nothing.
            self.uneven = true; self.seen = vec![]; self.only = None;
            if self.skip_until.is_finite() { let t = self.aim; self.seek(t)?; return self.decode(); }
        }
        Ok(Some(raw))
    }
    /// Whether pictures are missing or crowded between two that were shown. By the
    /// time one is shown, every earlier one has been read, skipped or not.
    fn gap(&mut self, before: f64, now: f64) -> bool {
        let e = self.frame_dur * 0.01;
        let mut v: Vec<f64> = self.seen.iter().copied().filter(|t| *t <= now + e && *t >= before - e).collect();
        self.seen.retain(|t| *t > now + e);
        // Before the first one shown there is only what a jump into the middle leaves unusable.
        if !before.is_finite() { return false; }
        v.push(before); v.push(now); v.sort_by(f64::total_cmp); v.dedup_by(|b, a| *b - *a < 1e-6);
        v.windows(2).any(|w| { let d = (w[1] - w[0]) / self.frame_dur; !(0.45..=1.55).contains(&d) })
    }

    fn finish(&mut self, raw: AvFrame) -> Res<Frame> {
        use sys::AVPixelFormat::*;
        unsafe {
            let pts = self.time_of(&raw);
            // With uneven times only the NEXT picture says how long this one lasts
            // (the file's own durations follow decoding order, not showing order).
            let dur = if self.uneven { 0.0 } else { self.frame_dur };
            let mut f = raw;
            if !(*f.0).hw_frames_ctx.is_null() {
                let sw = AvFrame::new();
                check(sys::av_hwframe_transfer_data(sw.0, f.0, 0))?;
                sys::av_frame_copy_props(sw.0, f.0);
                f = sw;
            }
            let (w, h) = ((*f.0).width, (*f.0).height);
            if w <= 0 || h <= 0 || w > 16384 || h > 16384 { return Err("This video has an unusable size.".into()); }
            let fmt: sys::AVPixelFormat = std::mem::transmute((*f.0).format);
            let layout = match fmt {
                AV_PIX_FMT_YUV420P | AV_PIX_FMT_YUVJ420P => Some(Layout::I420), AV_PIX_FMT_YUV422P | AV_PIX_FMT_YUVJ422P => Some(Layout::I422),
                AV_PIX_FMT_YUV444P | AV_PIX_FMT_YUVJ444P => Some(Layout::I444), AV_PIX_FMT_NV12 => Some(Layout::Nv12),
                AV_PIX_FMT_YUV420P10LE => Some(Layout::I420p10), AV_PIX_FMT_P010LE => Some(Layout::P010), _ => None,
            };
            let desc = sys::av_pix_fmt_desc_get(fmt);
            if desc.is_null() { return Err("Unknown picture format.".into()); }
            let flags = (*desc).flags;
            let (alpha, rgb) = (flags & sys::AV_PIX_FMT_FLAG_ALPHA as u64 != 0, flags & sys::AV_PIX_FMT_FLAG_RGB as u64 != 0);
            let matrix = match (*f.0).colorspace {
                sys::AVColorSpace::AVCOL_SPC_BT709 => Matrix::Bt709,
                sys::AVColorSpace::AVCOL_SPC_BT2020_NCL | sys::AVColorSpace::AVCOL_SPC_BT2020_CL => Matrix::Bt2020,
                sys::AVColorSpace::AVCOL_SPC_SMPTE170M | sys::AVColorSpace::AVCOL_SPC_BT470BG | sys::AVColorSpace::AVCOL_SPC_FCC => Matrix::Bt601,
                _ => if h >= 720 || w >= 1280 { Matrix::Bt709 } else { Matrix::Bt601 },
            };
            let transfer = match (*f.0).color_trc { sys::AVColorTransferCharacteristic::AVCOL_TRC_SMPTE2084 => Transfer::Pq, sys::AVColorTransferCharacteristic::AVCOL_TRC_ARIB_STD_B67 => Transfer::Hlg, _ => Transfer::Sdr };
            let jpeg = matches!(fmt, AV_PIX_FMT_YUVJ420P | AV_PIX_FMT_YUVJ422P | AV_PIX_FMT_YUVJ444P);
            let mut full = (*f.0).color_range == sys::AVColorRange::AVCOL_RANGE_JPEG || jpeg;
            let mut layout = layout;
            if layout.is_none() {
                // Rare formats: see-through and RGB ones become RGBA, the rest 10-bit YUV.
                let to = if alpha || rgb { AV_PIX_FMT_RGBA } else { AV_PIX_FMT_YUV420P10LE };
                let s = sys::sws_getCachedContext(self.sws.take().map(|s| { let p = s.0; std::mem::forget(s); p }).unwrap_or(ptr::null_mut()), w, h, fmt, w, h, to, sys::SWS_BILINEAR as i32, ptr::null_mut(), ptr::null_mut(), ptr::null());
                if s.is_null() { return Err("Unsupported picture format.".into()); }
                let c = sys::sws_getCoefficients(match matrix { Matrix::Bt601 => sys::SWS_CS_ITU601, Matrix::Bt709 => sys::SWS_CS_ITU709, Matrix::Bt2020 => sys::SWS_CS_BT2020 });
                sys::sws_setColorspaceDetails(s, c, full as i32, c, if to == AV_PIX_FMT_RGBA { 1 } else { full as i32 }, 0, 1 << 16, 1 << 16);
                self.sws = Some(ScalerPtr(s));
                let o = AvFrame::new();
                (*o.0).format = to as i32; (*o.0).width = w; (*o.0).height = h;
                check(sys::av_frame_get_buffer(o.0, 0))?;
                sys::sws_scale(s, (*f.0).data.as_ptr() as *const *const u8, (*f.0).linesize.as_ptr(), 0, h, (*o.0).data.as_ptr(), (*o.0).linesize.as_ptr());
                if alpha {
                    let st = (*o.0).linesize[0] as usize;
                    for y in 0..h as usize { crate::stills::premultiply(std::slice::from_raw_parts_mut((*o.0).data[0].add(y * st), w as usize * 4)); }
                }
                f = o;
                if to == AV_PIX_FMT_RGBA { full = true } else { layout = Some(Layout::I420p10) }
            }
            // Upside-down pictures (some AVIs) have negative strides: straighten them.
            if (*f.0).linesize[0] < 0 {
                let o = AvFrame::new();
                (*o.0).format = (*f.0).format; (*o.0).width = w; (*o.0).height = h;
                check(sys::av_frame_get_buffer(o.0, 0))?; check(sys::av_frame_copy(o.0, f.0))?;
                f = o;
            }
            let px = w as usize * h as usize;
            let bytes = match layout { None => px * 4, Some(Layout::I420 | Layout::Nv12) => px * 3 / 2, Some(Layout::I422) => px * 2, _ => px * 3 };
            Ok(Frame { av: Arc::new(f), pts, dur, w: w as u32, h: h as u32, layout, full_range: full, matrix, transfer, turns: self.turns, bytes, number: number() })
        }
    }
    pub fn is_hw(&self) -> bool { self.hw }
    /// For thumbnails: leaves out the smoothing of block edges, a fifth of the work.
    pub fn rough(&mut self) { unsafe { (*self.codec.0).skip_loop_filter = sys::AVDiscard::AVDISCARD_ALL; } }
    /// Only key frames, and one per `seek`: for filmstrips.
    pub fn keys_only(&mut self) { self.keys = true; unsafe { (*self.codec.0).skip_frame = sys::AVDiscard::AVDISCARD_NONKEY; (*self.input.stream(self.st)).discard = sys::AVDiscard::AVDISCARD_NONKEY; } self.skip_until = f64::NEG_INFINITY; }
}

/// 48 kHz stereo.
pub const RATE: usize = 48_000;

/// Reads a file's sound as 48 kHz stereo floats, from any position.
pub const SILENT: &str = "There is no sound in this file.";
pub struct AudioReader { input: Input, codec: Codec, pkt: Packet, swr: Swr, st: usize, tb: f64, origin: f64, frame: AvFrame, sent_eof: bool, done: bool, /** source sample index of the next sample in `buf` */ at: i64, buf: Vec<[f32; 2]>, off: usize, skip_to: Option<i64>, path: std::path::PathBuf, piece: (i64, i64), cut: bool, last_fmt: (i32, i32, i32), early: f64 }
struct Swr(*mut sys::SwrContext);
unsafe impl Send for Swr {}
impl Drop for Swr { fn drop(&mut self) { unsafe { sys::swr_free(&mut self.0) } } }

impl AudioReader {
    pub fn open(path: &Path) -> Res<AudioReader> {
        let input = Input::open(path)?;
        let st = input.best(sys::AVMediaType::AVMEDIA_TYPE_AUDIO).ok_or(SILENT)?;
        unsafe {
            let s = input.stream(st);
            for i in 0..(*input.0).nb_streams as usize { if i != st { (*input.stream(i)).discard = sys::AVDiscard::AVDISCARD_ALL; } }
            let dec = sys::avcodec_find_decoder((*(*s).codecpar).codec_id);
            if dec.is_null() { return Err("Kutforge has no decoder for this sound.".into()); }
            let codec = Codec(sys::avcodec_alloc_context3(dec));
            check(sys::avcodec_parameters_to_context(codec.0, (*s).codecpar))?;
            (*codec.0).pkt_timebase = (*s).time_base;
            check(sys::avcodec_open2(codec.0, dec, ptr::null_mut()))?;
            let (tb, origin) = (q2d((*s).time_base), input.origin());
            Ok(AudioReader { input, codec, pkt: Packet(sys::av_packet_alloc()), swr: Swr(ptr::null_mut()), st, tb, origin, frame: AvFrame::new(), sent_eof: false, done: false, at: 0, buf: vec![], off: 0, skip_to: None, path: path.to_owned(), piece: NONE, cut: false, last_fmt: (-1, 0, 0), early: 0.0 })
        }
    }
    unsafe fn setup(&mut self) -> Res<()> {
        let f = self.frame.0;
        let ch = (*f).ch_layout.nb_channels;
        let key = ((*f).format, (*f).sample_rate, ch);
        if key == self.last_fmt { return Ok(()); }
        // A made-up rate (2 GHz) would have the resampler build filters for seconds.
        if ch < 1 || !RATES.contains(&(*f).sample_rate) { return Err("Unusable sound format.".into()); }
        sys::swr_free(&mut self.swr.0);
        let mut out: sys::AVChannelLayout = std::mem::zeroed();
        sys::av_channel_layout_default(&mut out, 2);
        let mut inl: sys::AVChannelLayout = std::mem::zeroed();
        if (*f).ch_layout.order == sys::AVChannelOrder::AV_CHANNEL_ORDER_UNSPEC { sys::av_channel_layout_default(&mut inl, ch); } else { sys::av_channel_layout_copy(&mut inl, &(*f).ch_layout); }
        check(sys::swr_alloc_set_opts2(&mut self.swr.0, &out, sys::AVSampleFormat::AV_SAMPLE_FMT_FLT, RATE as i32, &inl, std::mem::transmute::<i32, sys::AVSampleFormat>((*f).format), (*f).sample_rate, 0, ptr::null_mut()))?;
        if ch == 1 {
            // Mono plays at full level in both ears, not 3 dB down.
            let m = [1.0f64, 1.0];
            check(sys::swr_set_matrix(self.swr.0, m.as_ptr(), 1))?;
        }
        check(sys::swr_init(self.swr.0))?;
        self.last_fmt = key;
        Ok(())
    }
    /// Decodes one more piece into `buf`. False at the end.
    fn fill(&mut self) -> Res<bool> {
        if self.done { return Ok(false); }
        self.buf.clear(); self.off = 0;
        let mut bad = 0;
        unsafe {
            loop {
                let r = sys::avcodec_receive_frame(self.codec.0, self.frame.0);
                if r >= 0 { break; }
                if r == sys::AVERROR_EOF || (self.sent_eof && r == sys::AVERROR(sys::EAGAIN)) { self.done = true; if std::mem::take(&mut self.cut) { note_short(&self.path, self.at as f64 / RATE as f64); } return Ok(false); }
                if r != sys::AVERROR(sys::EAGAIN) { bad += 1; if bad > 2000 { self.done = true; return Ok(false); } }
                if self.sent_eof { continue; }
                sys::av_packet_unref(self.pkt.0);
                let r = sys::av_read_frame(self.input.0, self.pkt.0);
                if r < 0 { self.cut = cut_off(&self.input, &self.path, self.st, r, self.piece.0, self.piece.1); sys::avcodec_send_packet(self.codec.0, ptr::null()); self.sent_eof = true; continue; }
                if (*self.pkt.0).stream_index as usize != self.st { continue; }
                self.piece = piece(self.pkt.0);
                if sys::avcodec_send_packet(self.codec.0, self.pkt.0) < 0 { bad += 1; if bad > 2000 { self.done = true; return Ok(false); } }
            }
            self.setup()?;
            let f = self.frame.0;
            let n = sys::swr_get_out_samples(self.swr.0, (*f).nb_samples).max(0) as usize;
            self.buf.resize(n, [0.0; 2]);
            let mut o = [self.buf.as_mut_ptr() as *mut u8];
            let got = check(sys::swr_convert(self.swr.0, o.as_mut_ptr(), n as i32, (*f).extended_data as *mut *const u8, (*f).nb_samples))?;
            self.buf.truncate(got as usize);
            for s in &mut self.buf { for v in s { if !v.is_finite() { *v = 0.0; } } }
            let ts = (*f).best_effort_timestamp;
            if let Some(want) = self.skip_to.take() {
                // First piece after a seek: line up with the sample asked for.
                let here = if ts == sys::AV_NOPTS_VALUE { want } else { ((ts as f64 * self.tb - self.origin) * RATE as f64).round() as i64 };
                let here = if self.early == f64::MAX && (here - self.at).abs() < RATE as i64 / 10 { self.at } else { here };
                if here > want && self.early < 10.0 && want as f64 / RATE as f64 > 0.08 + self.early {
                    // The file's index overshot: go back further and try again.
                    self.early = self.early * 3.0 + 0.5;
                    self.jump(want);
                    return Ok(true);
                }
                self.at = here;
                if here > want { let gap = ((here - want) as usize).min(RATE * 600); let mut v = vec![[0.0; 2]; gap]; v.append(&mut self.buf); self.buf = v; self.at = want; }
                else if here < want {
                    let cut = (want - here) as usize;
                    // Early enough: from here on the pieces simply follow each other.
                    if cut >= self.buf.len() { self.at += self.buf.len() as i64; self.buf.clear(); self.skip_to = Some(want); self.early = f64::MAX; }
                    else { self.off = cut; self.at = want; }
                }
            } else if ts != sys::AV_NOPTS_VALUE {
                // Holes in the sound stay holes, or it would slide out of sync.
                let here = ((ts as f64 * self.tb - self.origin) * RATE as f64).round() as i64;
                let gap = here - self.at;
                if gap > RATE as i64 / 10 && gap < RATE as i64 * 600 { let mut v = vec![[0.0; 2]; gap as usize]; v.append(&mut self.buf); self.buf = v; }
            }
        }
        Ok(true)
    }
    /// Fills `out` from source sample `pos`; silence outside the file.
    pub fn read(&mut self, pos: i64, out: &mut [[f32; 2]]) {
        let mut n = 0;
        while (pos + n as i64) < 0 && n < out.len() { out[n] = [0.0; 2]; n += 1; }
        if n == out.len() { return; }
        let want = pos + n as i64;
        let near = !self.done && want >= self.at && want - self.at < RATE as i64 / 2;
        if self.at != want || self.last_fmt.0 < 0 {
            if near && self.last_fmt.0 >= 0 {
                while self.at < want {
                    if self.off >= self.buf.len() { match self.fill() { Ok(true) => continue, _ => break } }
                    let k = ((want - self.at) as usize).min(self.buf.len() - self.off);
                    self.off += k; self.at += k as i64;
                }
            } else { self.seek(want); }
        }
        while n < out.len() {
            if self.off >= self.buf.len() { match self.fill() { Ok(true) => continue, _ => break } }
            let k = (out.len() - n).min(self.buf.len() - self.off);
            out[n..n + k].copy_from_slice(&self.buf[self.off..self.off + k]);
            n += k; self.off += k; self.at += k as i64;
        }
        for s in &mut out[n..] { *s = [0.0; 2]; }
        if n < out.len() { self.at = pos + out.len() as i64; }
    }
    fn seek(&mut self, sample: i64) { self.early = 0.0; self.jump(sample); }
    fn jump(&mut self, sample: i64) {
        self.piece = NONE;
        // Start a little early: MP3 and AAC need a run-up to sound right.
        let t = (sample as f64 / RATE as f64 - 0.08 - self.early).max(0.0);
        unsafe {
            let ts = ((t + self.origin) / self.tb).floor() as i64;
            if sys::av_seek_frame(self.input.0, self.st as i32, ts, sys::AVSEEK_FLAG_BACKWARD) < 0 { sys::av_seek_frame(self.input.0, self.st as i32, 0, sys::AVSEEK_FLAG_BACKWARD | sys::AVSEEK_FLAG_BYTE); }
            sys::avcodec_flush_buffers(self.codec.0);
            if !self.swr.0.is_null() { sys::swr_close(self.swr.0); sys::swr_init(self.swr.0); }
        }
        self.sent_eof = false; self.done = false; self.buf.clear(); self.off = 0; self.at = sample; self.skip_to = Some(sample);
    }
}

#[cfg(test)]
mod speed_tests {
    use super::*;
    #[test]
    fn who_reads_a_video() {
        // 1080p H.264 at 12 Mbit/s and 30 a second; the same in 4K HEVC.
        let (hd, uhd) = (effort(1920, 1080, 1.0, 1.0), effort(3840, 2160, 1.0, 1.7));
        for (threads, a, b) in [(2.0, false, false), (4.0, false, false), (8.0, true, false), (16.0, true, false)] { let c = threads * 60.0; assert_eq!((quick_enough(hd, 0.4e6, c), quick_enough(uhd, 1.0e6, c)), (a, b), "{threads}"); }
        // A camera's 400 Mbit/s at 25 a second is hard work whatever its size.
        assert!(!quick_enough(hd, 16e6, 480.0));
    }
}
