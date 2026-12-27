//! The program's state and everything it does: editing with undo, playing,
//! importing, saving, exporting. The panels only call into this.
use crate::discord::{self, Discord};
use crate::files::{self, Dirs};
use crate::theme::{self, Pal};
use eframe::egui::{self, Key, Modifiers};
use kf_core::history::History;
use kf_core::settings::{PreviewQuality, Settings};
use kf_core::*;
use kf_engine::export::{self as exp, Job, Phase, Progress, Report};
use kf_engine::gpu::Compositor;
use kf_engine::jobs::Jobs;
use kf_engine::player::Player;
use kf_engine::preview::{Motion, Preview};
use kf_engine::sync::Sync;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{OnceLock, mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq, Debug)] pub enum LeftTab { Media, Text, Transitions, Captions }
#[derive(Clone, Copy, PartialEq, Debug)] pub enum Tool { Select, Blade, Slip, Slide }
#[derive(Clone, Copy, PartialEq, Debug)] pub enum Pane { Main, Look, Sound, Speed }
#[derive(Clone, Copy, PartialEq, Debug)] pub enum Dialog { None, Export, Settings, Theme, Shortcuts, Replace, Versions, Quit }
/// What takes the place of the current project once its changes are dealt with.
#[derive(Clone, PartialEq, Debug)] pub enum Next { New, Open(PathBuf), Pick, Unpack }
#[derive(Clone, Copy, PartialEq, Debug)] pub enum Saved { Never, Saving, At(Instant), Failed }

pub enum Msg {
    Imported { load: u64, media: Result<Media, String>, torn: bool, name: String, place: Option<(Option<String>, f64)> },
    Autosaved(bool),
    SettingsFailed,
    Backup(crate::backup::Report),
    Missing(u64, HashSet<String>, bool),
    Packed(Result<(PathBuf, Vec<String>), String>),
    Unpacked(Box<Result<(legacy::Loaded, PathBuf), String>>),
}
pub struct Export { pub progress: Arc<Mutex<Progress>>, pub cancel: Arc<AtomicBool>, pub result: Arc<Mutex<Option<Result<Report, String>>>>, pub began: Instant, pub set: kf_core::export::ExportSettings, pub out: PathBuf }
#[derive(Clone)] pub struct Toast { pub text: String, pub until: Instant, pub bad: bool }
impl Toast { fn time(s: &str) -> Duration { Duration::from_millis(2600 + s.len() as u64 * 45) } }

pub struct App {
    stored: Arc<Mutex<(Option<Instant>, Option<(u64, usize)>)>>,
    pub p: Arc<Project>, pub hist: History, pub rev: u64,
    pub sel: Vec<String>,
    pub t: f64,
    pub player: Player, pub prev: Late, pub tex: Option<(egui::TextureId, u64)>, pub jobs: Arc<Jobs>,
    pub set: Settings, pub dirs: Dirs, pub pal: Pal, pub ctx: egui::Context, pub rs: egui_wgpu::RenderState,
    pub tl: crate::timeline::State, pub left: crate::left::State, pub stage: crate::stage::State, pub dlg: crate::dialogs::State,
    pub tab: LeftTab, pub tool: Tool, pub pane: Pane, pub dialog: Dialog,
    pub scrubbing: bool, pub looping: bool,
    pub clipboard: Vec<(Arc<Clip>, TrackKind)>,
    pub path: Option<PathBuf>, pub saved: Saved, pub file_rev: u64,
    dirty: Option<Instant>,
    pub tx: mpsc::Sender<Msg>, rx: mpsc::Receiver<Msg>, pub importing: usize, unread: Vec<(String, String)>, torn: Vec<String>, rest: ((u64, u64), Instant), checking: bool, drawn: u8, opened: u8, loads: u64, pub next: Next,
    pub missing: HashSet<String>, checked: Instant,
    /// The files of the project, as of this change (see `let_go`).
    files: (u64, HashSet<PathBuf>),
    pub export: Option<Export>, pub done: Option<Result<Report, String>>, /** the name chosen for it */ pub wanted: Option<PathBuf>,
    pub busy: Option<(String, Arc<Mutex<(u64, u64)>>, Arc<AtomicBool>)>,
    pub toast: Option<Toast>, held: Vec<Msg>, pub leaving: bool,
    pub agreed: bool, pub agree_tick: bool,
    pub sync: Sync, skip: HashSet<String>, skip_until: Instant,
    set_dirty: Option<Instant>,
    /// The icon colour that the Start menu entry wears.
    worn: Option<kf_core::settings::IconTint>,
    pub discord: Discord,
    pub icon_tex: Option<egui::TextureHandle>,
    pub meter: [f32; 2], pub meter_hold: [(f32, Instant); 2],
    pub ffmpeg: Option<PathBuf>,
    pub exact: bool,
    pub stats: Option<Stats>, watch: Watch, plays: Vec<String>, grown: u8, warm: bool, gated: u8, #[cfg(target_os = "linux")] drops: Option<crate::drops::Drops>, pub back: crate::backup::State,
}
/// Playback measurements for `KUTFORGE_STATS=1` (development).
#[derive(Default)] pub struct Stats { pub t0: Option<Instant>, pub frames: u32, pub late: u32, pub worst: f64, last: Option<Instant> }

/// The preview, made in the background: the window appears at once, and the
/// graphics driver is done by the time somebody has agreed to the terms.
/// Whoever needs it earlier waits for it. It must not give the card any work from
/// there (`Preview::warm`): if the window changes its size at that very moment, the
/// drawing library ends the program.
pub struct Late { it: OnceLock<Preview>, job: Mutex<Option<std::thread::JoinHandle<Preview>>> }
impl Late {
    fn new(f: impl FnOnce() -> Preview + Send + 'static) -> Late { Late { it: OnceLock::new(), job: Mutex::new(Some(std::thread::spawn(f))) } }
    pub fn ready(&self) -> bool { self.it.get().is_some() || self.job.lock().unwrap().as_ref().is_none_or(|j| j.is_finished()) }
}
impl std::ops::Deref for Late { type Target = Preview; fn deref(&self) -> &Preview { self.it.get_or_init(|| self.job.lock().unwrap().take().unwrap().join().expect("the graphics driver failed")) } }
impl std::ops::DerefMut for Late { fn deref_mut(&mut self) -> &mut Preview { let _ = &**self; self.it.get_mut().unwrap() } }

impl App {
    pub fn new(cc: &eframe::CreationContext, dirs: Dirs, args: Vec<PathBuf>, #[cfg(target_os = "linux")] drops: Option<crate::drops::Drops>) -> Result<App, String> {
        #[cfg(target_os = "linux")]
        if let Some(d) = &drops { d.wake(&cc.egui_ctx); }
        let rs = cc.wgpu_render_state.clone().ok_or("no graphics")?;
        theme::fonts(&cc.egui_ctx);
        let set = files::settings(&dirs);
        let wake = { let c = cc.egui_ctx.clone(); move || c.request_repaint() };
        let ffmpeg = exp::find_ffmpeg();
        let prev = { let (d, q, i, hw, w) = (rs.device.clone(), rs.queue.clone(), rs.adapter.get_info(), set.hardware_decode, wake.clone()); Late::new(move || { let p = Preview::new(Compositor::new(d, q, &i), hw, w.clone()); w(); p }) };
        let (tx, rx) = mpsc::channel();
        let now = Instant::now();
        let mut a = App {
            p: Arc::new(Project { theme: set.default_theme.clone(), ..Default::default() }), hist: History::default(), rev: 0, sel: vec![], t: 0.0,
            player: Player::new(std::env::var_os("KUTFORGE_SILENT").is_none()), prev, tex: None, jobs: Arc::new(Jobs::new(dirs.cache.clone(), ffmpeg.clone(), wake)),
            pal: theme::resolve(&set.default_theme, &set.custom_themes), set, dirs, ctx: cc.egui_ctx.clone(), rs, tl: Default::default(), left: Default::default(), stage: Default::default(), dlg: Default::default(),
            tab: LeftTab::Media, tool: Tool::Select, pane: Pane::Main, dialog: Dialog::None, scrubbing: false, looping: false, clipboard: vec![], path: None, saved: Saved::Never, file_rev: 0, dirty: None, tx, rx, importing: 0, unread: vec![], torn: vec![], rest: ((0, 0), now), checking: false, drawn: 0, opened: 0, loads: 0, next: Next::New,
            missing: HashSet::new(), checked: now, files: (u64::MAX, HashSet::new()), export: None, done: None, wanted: None, busy: None, toast: None, held: vec![], leaving: false, agreed: false, agree_tick: false, sync: Sync::default(), skip: HashSet::new(), skip_until: now, set_dirty: None, worn: None, discord: Discord::new(), icon_tex: None,
            meter: [0.0; 2], meter_hold: [(0.0, now); 2], ffmpeg, exact: false, stats: std::env::var_os("KUTFORGE_STATS").map(|_| Stats::default()), watch: Watch::default(), plays: vec![], grown: 0, warm: false, gated: 0, #[cfg(target_os = "linux")] drops, back: Default::default(), stored: Default::default(),
        };
        if let Err(kept) = files::session_ok(&a.dirs) { a.say(&format!("Kutforge closed unexpectedly twice while opening your last project, so it starts empty. The project is kept at {}", kept.display()), true); }
        else { match files::autosaved(&a.dirs, a.set.open_file.as_deref()) { Err(kept) => a.say(&format!("Your last session could not be read, so Kutforge starts empty. It is kept at {}", kept.display()), true), Ok(None) => {}, Ok(Some((l, at))) => {
            // The last session goes on: same file, and it knows whether that is up to date.
            let was = at.filter(|_| !l.from_old).and_then(|f| Some((legacy::parse_bytes(&safety::read_limited(&f, legacy::MAX_PROJECT_BYTES).ok()?).ok()?.project, f)));
            let same = was.as_ref().is_some_and(|(p, _)| { let mut p = p.clone(); p.theme = l.project.theme.clone(); p.uid = l.project.uid.clone(); p == l.project });
            a.load(l, was.map(|w| w.1));
            if !same { a.rev += 1; }
        } } }
        if a.p.uid.is_empty() { Arc::make_mut(&mut a.p).uid = new_id(); a.backup_opened(); }
        a.pal.apply(&cc.egui_ctx);
        a.set_icon();
        a.open_args(args);
        if cfg!(debug_assertions) && std::env::var_os("KUTFORGE_AGREE").is_some() { a.agreed = true; } // automated checks only
        if a.set.export.fps == 0 { a.set.export.fps = 30; }
        Ok(a)
    }
    fn open_args(&mut self, args: Vec<PathBuf>) {
        let mut media = vec![];
        for f in args { match safety::ext_of(&f).as_str() { "kutforgeproj" | "json" => if self.unsaved() { self.next = Next::Open(f); self.dialog = Dialog::Replace; } else { self.open_path(&f) }, "kutforge" => {} _ => media.push(f) } }
        self.import(media, None);
    }

    // ---------- editing ----------
    /// Changes the project and remembers how it was. `group`: changes with the
    /// same name in a row (one slider drag) are undone together.
    pub fn edit<R>(&mut self, group: Option<&str>, f: impl FnOnce(&mut Project) -> R) -> R {
        let before = self.p.clone();
        let r = f(Arc::make_mut(&mut self.p));
        if *before != *self.p { self.hist.push(&before, group); self.changed(); } else { self.p = before; }
        r
    }
    /// `edit` for operations that can say no: shows why.
    pub fn try_edit<R>(&mut self, f: impl FnOnce(&mut Project) -> Result<R, &'static str>) -> Option<R> {
        match self.edit(None, f) { Ok(r) => Some(r), Err(e) => { self.say(e, true); None } }
    }
    pub fn changed(&mut self) {
        self.rev += 1;
        self.dirty = Some(Instant::now());
        let ids: HashSet<&str> = self.p.clips.iter().map(|c| c.id.as_str()).collect();
        self.sel.retain(|s| ids.contains(s.as_str()));
        self.player.update(self.p.clone());
        let end = self.p.duration();
        if !self.player.playing() && self.t > end { self.t = end; }
        self.ctx.request_repaint();
    }
    pub fn undo(&mut self, redo: bool) {
        let p = Arc::make_mut(&mut self.p);
        let (theme, uid) = (p.theme.clone(), p.uid.clone());
        let ok = if redo { self.hist.redo(p) } else { self.hist.undo(p) };
        // The look of the program is not part of the edit.
        p.theme = theme; p.uid = uid;
        if ok { self.changed(); }
    }
    pub fn selected(&self) -> HashSet<String> { self.sel.iter().cloned().collect() }
    /// The clip the inspector shows.
    pub fn clip(&self) -> Option<Arc<Clip>> { self.sel.last().and_then(|i| self.p.clip(i)).cloned() }
    pub fn select(&mut self, id: Option<String>) { self.sel = id.into_iter().collect(); }
    /// Seconds from the clip's start to the playhead, kept inside the clip.
    pub fn local(&self, c: &Clip) -> f64 { (self.t - c.start).clamp(0.0, c.duration) }

    pub fn split(&mut self) {
        let t = self.t; let only = (!self.sel.is_empty()).then(|| self.selected());
        // With nothing under the playhead selected, everything there is cut.
        let only = only.filter(|s| self.p.clips.iter().any(|c| s.contains(&c.id) && c.start < t && c.end() > t));
        if let Some(r) = self.try_edit(|p| p.split(t, only.as_ref())) { if only.is_some() { self.sel = r; } }
    }
    pub fn delete(&mut self, ripple: bool) {
        if self.sel.is_empty() { return; }
        let s = self.selected();
        let n = self.edit(None, |p| p.delete(&s, ripple));
        if n == 0 { self.say("That track is locked", true); }
    }
    pub fn copy(&mut self) { let s = self.selected(); let v: Vec<_> = self.p.clips.iter().filter(|c| s.contains(&c.id)).cloned().collect(); if v.is_empty() { return; }
        // Ctrl+V only reaches a program when there is something to paste: the names of the clips.
        let names: Vec<String> = v.iter().map(|c| self.p.clip_media(c).map(|m| m.name.clone()).or_else(|| c.text().map(|t| t.content.clone())).unwrap_or_else(|| "Shape".into())).collect();
        self.ctx.copy_text(names.join("\n")); self.clipboard = v.into_iter().map(|c| { let k = self.p.track(&c.track).map_or(TrackKind::Video, |t| t.kind); (c, k) }).collect();
    }
    pub fn paste(&mut self) { let (c, t) = (self.clipboard.clone(), self.t); if c.is_empty() { return; } let ids = self.edit(None, |p| p.paste_as(&c, t)); if ids.is_empty() { self.say("There is no unlocked track to paste on", true); } else { self.sel = ids; } }
    pub fn duplicate(&mut self) { let s = self.selected(); let ids = self.edit(None, |p| p.duplicate(&s)); if !ids.is_empty() { self.sel = ids; } }
    pub fn mark_range(&mut self, end: bool) {
        let (t, d) = (self.t, self.p.duration());
        self.edit(None, |p| { let (a, b) = p.range.unwrap_or((0.0, d)); p.range = Some(if end { (if a >= t { 0.0 } else { a }, t) } else { (t, if b <= t { d.max(t + 0.1) } else { b }) }).filter(|(a, b)| b - a > 0.05); });
    }
    pub fn add_marker(&mut self) { let t = self.t; self.edit(None, |p| if let Some(i) = p.markers.iter().position(|m| (m.t - t).abs() < 0.02) { p.markers.remove(i); } else if p.markers.len() < MAX_MARKERS { p.markers.push(Marker { t, label: String::new(), color: 0 }); p.markers.sort_by(|a, b| a.t.total_cmp(&b.t)); }); }

    // ---------- playing ----------
    pub fn play(&mut self) {
        let (a, b) = if self.looping { self.p.export_range() } else { (0.0, self.p.duration()) };
        if b <= 0.0 { return; }
        if self.t >= b - 0.02 || self.t < a { self.t = a; }
        self.watch = Watch::default(); self.cue(self.t);
        if let Some(s) = &mut self.stats { *s = Stats::default(); }
    }
    /// Sound and picture start together: the sound is ready and waits until the
    /// pictures of this moment and the next ones are there (see `refresh`).
    fn cue(&mut self, t: f64) { self.sync.cue(); self.watch.cued = Some(Instant::now()); self.jobs.watching(900); self.player.cue(self.p.clone(), t); self.ctx.request_repaint(); }
    pub fn pause(&mut self) { self.note_playback(); self.sync.reset(); self.player.pause(); self.t = self.player.time().min(self.p.duration()); }
    pub fn toggle_play(&mut self) { if self.player.playing() { self.pause() } else { self.play() } }
    pub fn seek(&mut self, t: f64) {
        self.t = t.clamp(0.0, self.p.duration().max(0.0));
        self.jobs.watching(350);
        if self.player.playing() { self.cue(self.t); }
        self.hist.seal();
        self.ctx.request_repaint();
    }
    /// One picture on or back, on the frame grid of the export.
    pub fn step(&mut self, n: f64) { self.pause_if(); let f = self.set.export.fps as f64; let k = (self.t * f + 1e-4).floor() + n; self.seek(k / f + 1e-6); }
    fn pause_if(&mut self) { if self.player.playing() { self.pause(); } }
    pub fn jump_edit(&mut self, forward: bool) {
        let mut v: Vec<f64> = self.p.clips.iter().flat_map(|c| [c.start, c.end()]).chain(self.p.markers.iter().map(|m| m.t)).chain([0.0]).collect();
        v.sort_by(f64::total_cmp);
        let t = self.t;
        let n = if forward { v.into_iter().find(|x| *x > t + 0.002) } else { v.into_iter().rev().find(|x| *x < t - 0.002) };
        if let Some(n) = n { self.seek(n); }
    }

    /// Brings the picture up to date. Called once per window frame.
    pub fn refresh(&mut self, w: u32, h: u32) {
        // Without a graphics card motion is drawn smaller; once things rest, sharp.
        if self.rest.0 != (self.rev, self.t.to_bits()) || !self.exact || self.player.playing() || self.scrubbing { self.rest = ((self.rev, self.t.to_bits()), Instant::now()); if self.prev.comp.software { self.ctx.request_repaint_after(Duration::from_millis(270)); } }
        let playing = self.player.playing();
        let (a, b) = if self.looping { self.p.export_range() } else { (0.0, self.p.duration()) };
        if playing {
            self.t = self.player.time();
            if self.t >= b { if self.looping && b - a > 0.1 { self.t = a; self.cue(a); } else { self.note_playback(); self.sync.reset(); self.player.pause(); self.t = b; } }
        }
        let playing = self.player.playing();
        let motion = if playing { Motion::Play } else if self.scrubbing { Motion::Drag } else { Motion::Still };
        // At the very end the last picture stays instead of an empty frame.
        let t = if self.t >= self.p.duration() - 1e-6 { (self.t - 0.004).max(0.0) } else { self.t };
        if Instant::now() > self.skip_until { self.skip.clear(); }
        let bad = self.prev.te.sync_fonts(&self.p.fonts);
        if !bad.is_empty() { self.say(&format!("This font could not be read: {}", bad.join(", ")), true); }
        let jobs = self.set.preview_proxy.then(|| self.jobs.clone());
        // While cropping, the whole picture shows; the stage dims what is cut off.
        let mut q = self.p.clone();
        if self.stage.crop && !playing { if let Some(c) = self.sel.last().cloned() { if let Some(c) = Arc::make_mut(&mut q).clip_mut(&c) { for k in [Param::CropLeft, Param::CropRight, Param::CropTop, Param::CropBottom, Param::Radius] { c.values.set(k, 0.0); c.anim.0.remove(&k); } } } }
        let s = self.prev.update(&q, t, motion, w, h, jobs.as_deref(), &self.skip);
        self.exact = s.exact;
        // Making copies and the like must not slow down what is being waited for.
        if motion != Motion::Still { self.jobs.watching(900); } else if !s.exact { self.jobs.watching(150); }
        if playing {
            self.watch.tick(s.redrawn, self.player.held());
            // Rather a short wait than sound running away from the picture.
            self.sync.step(&s, &self.player); self.prev.cushion = self.sync.cushion;
            // A picture that will not come at all must not stop everything for good.
            if self.sync.waiting().is_some_and(|w| w.as_secs() >= 8) { self.skip = self.p.clips.iter().filter(|c| c.contains(t)).map(|c| c.id.clone()).collect(); self.skip_until = Instant::now() + Duration::from_secs(30); }
            self.ctx.request_repaint();
            if let Some(st) = &mut self.stats {
                let now = Instant::now(); st.t0.get_or_insert(now); st.frames += 1; if !s.exact { st.late += 1; }
                if let Some(l) = st.last { st.worst = st.worst.max((now - l).as_secs_f64()); } st.last = Some(now);
                if st.frames % 120 == 0 { eprintln!("stats: {:.1} fps, {} not exact, worst gap {:.0} ms, t {:.2}, drawn {}, lanes {:?}", st.frames as f64 / st.t0.unwrap().elapsed().as_secs_f64(), st.late, st.worst * 1e3, self.t, self.prev.drawn, self.prev.lanes()); st.worst = 0.0; }
            }
        } else if !s.exact { self.ctx.request_repaint_after(Duration::from_millis(if self.prev.comp.software { 40 } else { 8 })); }
        let Some(tex) = self.prev.texture() else { return };
        let mut r = self.rs.renderer.write();
        match self.tex {
            Some((id, e)) if e != self.prev.epoch => { r.update_egui_texture_from_wgpu_texture(&self.rs.device, &tex.view, eframe::wgpu::FilterMode::Linear, id); self.tex = Some((id, self.prev.epoch)); }
            Some(_) => {}
            None => { let id = r.register_native_texture(&self.rs.device, &tex.view, eframe::wgpu::FilterMode::Linear); self.tex = Some((id, self.prev.epoch)); }
        }
    }
    pub fn preview_scale(&self) -> f32 { match self.set.preview_quality { PreviewQuality::Auto => if self.prev.comp.software && self.rest.1.elapsed() < Duration::from_millis(250) { 0.6 } else { 1.0 }, PreviewQuality::Full => 1.0, PreviewQuality::Half => 0.5, PreviewQuality::Quarter => 0.25 } }

    // ---------- files in ----------
    pub fn import_dialog(&mut self, frame: &eframe::Frame) {
        let all: Vec<&str> = safety::VIDEO_EXT.iter().chain(safety::AUDIO_EXT).chain(safety::IMAGE_EXT).copied().collect();
        if let Some(v) = rfd::FileDialog::new().set_parent(frame).set_title("Import media").add_filter("Video, sound and pictures", &all).pick_files() { self.import(v, None); }
    }
    /// Reads files in the background and adds them to the project.
    pub fn import(&mut self, files: Vec<PathBuf>, place: Option<(Option<String>, f64)>) {
        let mut later = place; let mut work = vec![];
        if self.importing == 0 { self.unread.clear(); self.torn.clear(); }
        for f in files.into_iter().take(500) {
            let name = f.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            if let Some(m) = self.p.media.iter().find(|m| m.path == f).cloned() { if let Some((tr, t)) = later.clone() { self.place(&m.id, tr.as_deref(), Some(t)); } else { self.say(&format!("{name} is already in the project"), false); } continue; }
            let Some(kind) = safety::media_kind(&f).filter(|_| safety::is_safe_path(&f)) else { self.not_read(name, if f.to_str().is_none() { "Its name or folder has characters Kutforge cannot read. Rename it first." } else { "Kutforge cannot use this kind of file." }.into()); continue };
            self.importing += 1;
            work.push((f, name, kind, later.clone()));
            // Several files dropped at once land one after the other.
            if later.is_some() { later = Some((later.unwrap().0, f64::MAX)); }
        }
        if work.is_empty() { return; }
        // A few at a time, and handed over in the order they were picked.
        let (tx, ctx, load) = (self.tx.clone(), self.ctx.clone(), self.loads);
        std::thread::spawn(move || for few in work.chunks(4) {
            let got: Vec<Result<Media, String>> = std::thread::scope(|s| { let t: Vec<_> = few.iter().map(|(f, name, kind, _)| s.spawn(move || read_media(f, name, *kind))).collect(); t.into_iter().map(|t| t.join().unwrap_or_else(|_| Err("This file could not be read".into()))).collect() });
            for (media, (f, name, _, place)) in got.into_iter().zip(few) { let torn = media.is_ok() && kf_engine::ff::broke_off(f); let _ = tx.send(Msg::Imported { load, media, torn, name: name.clone(), place: place.clone() }); }
            ctx.request_repaint();
        });
    }
    /// One message for all files that did not work, not one that hides the last.
    fn not_read(&mut self, name: String, why: String) { self.unread.push((name, why)); self.say(&import_news(&self.unread, &self.torn), true); }
    /// It can be used, but is it all there? Better said now than after the export.
    fn torn(&mut self, name: String) { self.torn.push(name); self.say(&import_news(&self.unread, &self.torn), true); }
    pub fn place(&mut self, media: &str, track: Option<&str>, at: Option<f64>) {
        let at = at.filter(|t| *t < 1e8);
        if let Some(id) = self.try_edit(|p| p.add_media(media, track, at)) { self.select(Some(id)); if self.tl.whole && self.p.duration() > self.tl.seen() { self.tl.fit = true; } }
    }
    pub fn caption_dialog(&mut self, frame: &eframe::Frame) {
        let Some(f) = rfd::FileDialog::new().set_parent(frame).set_title("Import captions").add_filter("Captions", &["srt", "vtt"]).pick_file() else { return };
        let Ok(b) = safety::read_limited(&f, 5 << 20) else { return self.say("That captions file could not be read", true) };
        let r = captions::parse(&String::from_utf8_lossy(&b));
        if let Some(n) = self.try_edit(|p| p.add_captions(&r.cues)) {
            let mut s = format!("Added {n} caption{} on a new track", if n == 1 { "" } else { "s" });
            if r.skipped > 0 { s += &format!(", {} unreadable one{} left out", r.skipped, if r.skipped == 1 { "" } else { "s" }); }
            if r.truncated > 0 { s += &format!(", {} beyond the limit of {} left out", r.truncated, captions::MAX_CUES); }
            self.say(&s, false);
        }
    }
    pub fn font_dialog(&mut self, frame: &eframe::Frame) -> Option<String> {
        let f = rfd::FileDialog::new().set_parent(frame).set_title("Import a font").add_filter("Font", safety::FONT_EXT).pick_file()?;
        if !safety::is_safe_path(&f) || !safety::is_font(&f) { self.say("That font cannot be used", true); return None; }
        if let Some(x) = self.p.fonts.iter().find(|x| x.path == f) { return Some(x.id.clone()); }
        let font = Font { id: new_id(), name: f.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default(), path: f };
        let bad = self.prev.te.sync_fonts(std::slice::from_ref(&font));
        if !bad.is_empty() { self.say("That font file is damaged or in an unsupported format", true); return None; }
        let id = font.id.clone();
        self.edit(None, |p| if p.fonts.len() < MAX_FONTS { p.fonts.push(font) });
        Some(id)
    }

    // ---------- projects ----------
    pub fn loads(&self) -> u64 { self.loads }
    pub fn load(&mut self, mut l: legacy::Loaded, path: Option<PathBuf>) {
        // Files from before 5.3 do not say which project they are: the place they lie does.
        if l.project.uid.is_empty() { l.project.uid = path.as_ref().map_or_else(new_id, |f| format!("at-{}", kf_core::backups::mark(&f.to_string_lossy()))); }
        // A copy made in a file manager is a project of its own: the two would push each other's backups out.
        if let Some(f) = &path { if let Some(own) = kf_core::backups::copy_id(&l.project.uid, f, &self.set.homes, &self.set.recent) { l.project.uid = own; } kf_core::backups::settle(&mut self.set.homes, &l.project.uid, f); }
        self.player.pause();
        if self.prev.ready() { self.prev.release(); }
        self.loads += 1;
        // Files still being read and the name of the next export belong to the project that goes.
        self.importing = 0; self.held.clear(); self.dlg.name = None; self.dlg.dir = None; self.done = None;
        self.p = Arc::new(l.project); self.hist.clear(); self.sel.clear(); self.t = 0.0; self.rev += 1; self.file_rev = self.rev; self.path = path; self.set.open_file = self.path.clone(); self.save_settings();
        self.dirty = Some(Instant::now());
        self.tl = Default::default();
        self.pal = theme::resolve(&self.p.theme, &self.set.custom_themes); self.pal.apply(&self.ctx);
        self.backup_opened();
        self.missing.clear(); self.check_missing(l.notes.is_empty());
        if !l.notes.is_empty() { self.say(&format!("Parts of this project could not be used: {}", l.notes.join(", ")), true); }
    }
    pub fn open_path(&mut self, f: &Path) {
        match safety::read_limited(f, legacy::MAX_PROJECT_BYTES).map_err(|_| "That project could not be read".to_owned()).and_then(|b| legacy::parse_bytes(&b)) {
            // An old file is opened, never overwritten: saving asks for a new name.
            Ok(l) => {
                // A backup is opened as a copy too: saving must not change it.
                let copy = self.is_backup(f); let p = (!l.from_old && !copy).then(|| f.to_owned());
                // And it is a project of its own: its backups must not push out those of the first.
                let mut l = l; if copy { l.project.uid = new_id(); }
                self.load(l, p); if !copy { self.set.add_recent(f); } self.save_settings();
                if copy { self.rev += 1; }
            }
            Err(e) => self.say(&e, true),
        }
    }
    /// Every way to another project goes through here, so that no work is lost.
    pub fn replace(&mut self, n: Next, frame: &eframe::Frame) { if self.unsaved() { self.next = n; self.dialog = Dialog::Replace; } else { self.go(n, frame); } }
    pub fn go(&mut self, n: Next, frame: &eframe::Frame) {
        self.dialog = Dialog::None;
        match n { Next::New => self.new_project(), Next::Open(f) => self.open_path(&f), Next::Pick => self.open_dialog(frame), Next::Unpack => self.unpack(frame) }
    }
    fn open_dialog(&mut self, frame: &eframe::Frame) { if let Some(f) = rfd::FileDialog::new().set_parent(frame).set_title("Open project").add_filter("Kutforge project", &["kutforgeproj", "json"]).pick_file() { self.open_path(&f); } }
    pub fn new_project(&mut self) { let l = legacy::Loaded { project: Project { theme: self.set.default_theme.clone(), ..Default::default() }, notes: vec![], from_old: false }; self.load(l, None); }
    pub fn unsaved(&self) -> bool { self.rev != self.file_rev && !(self.p.clips.is_empty() && self.p.media.is_empty()) }
    pub fn save(&mut self, frame: &eframe::Frame, new_name: bool) -> bool {
        let f = match (&self.path, new_name) {
            (Some(p), false) => p.clone(),
            _ => match rfd::FileDialog::new().set_parent(frame).set_title("Save project").set_file_name(format!("{}.kutforgeproj", safety::file_stem(&self.p.name))).add_filter("Kutforge project", &["kutforgeproj"]).save_file() { Some(f) => safety::with_ext(&f, "kutforgeproj"), None => return false },
        };
        // A copy under another name is a project of its own from here on.
        let other = self.path.as_ref().is_some_and(|p| *p != f); let was = self.p.uid.clone();
        if other { Arc::make_mut(&mut self.p).uid = new_id(); }
        let r = safety::check_output(&f, "kutforgeproj", &self.dirs.own()).and_then(|_| legacy::to_file(&self.p).map_err(|e| format!("The project could not be saved. {e}"))).and_then(|s| safety::atomic_write(&f, s.as_bytes()).map_err(|e| format!("The project could not be saved: {e}")));
        match r { Ok(()) => { self.set.add_recent(&f); kf_core::backups::settle(&mut self.set.homes, &self.p.uid, &f); self.save_settings(); self.path = Some(f); self.set.open_file = self.path.clone(); self.file_rev = self.rev; self.dirty = Some(Instant::now()); if other { self.backup_opened(); } self.say("Project saved", false); true } Err(e) => { if other { Arc::make_mut(&mut self.p).uid = was; } self.say(&e, true); false } }
    }
    fn autosave(&mut self) {
        self.dirty = None; self.saved = Saved::Saving;
        let (p, at, f, tx, ctx) = (self.p.clone(), self.path.clone(), self.dirs.autosave(), self.tx.clone(), self.ctx.clone());
        let turn = files::Turn::take();
        std::thread::spawn(move || { let ok = turn.write(&f, || files::session(&p, at.as_deref())); let _ = tx.send(Msg::Autosaved(ok)); ctx.request_repaint(); });
    }
    /// Writes a small file without making the window wait: a disk that has to
    /// wake up or a virus scanner can take a good part of a second.
    fn write_beside(&self, f: PathBuf, text: impl FnOnce() -> String + Send + 'static, failed: Option<Msg>) {
        let (turn, tx, ctx) = (files::Turn::take(), self.tx.clone(), self.ctx.clone());
        std::thread::spawn(move || if !turn.write(&f, text) { if let Some(m) = failed { let _ = tx.send(m); ctx.request_repaint(); } });
    }
    /// What Kutforge keeps for quick previews: looked up beside the window, at most once a second.
    pub fn stored(&self) -> Option<(u64, usize)> {
        let mut g = self.stored.lock().unwrap();
        if g.0.is_none_or(|t| t.elapsed() > Duration::from_secs(1)) {
            g.0 = Some(Instant::now());
            let (j, s, ctx) = (self.jobs.clone(), self.stored.clone(), self.ctx.clone());
            std::thread::spawn(move || { let n = j.cache_size(); let mut g = s.lock().unwrap(); if g.1 != Some(n) { g.1 = Some(n); ctx.request_repaint(); } });
        }
        self.ctx.request_repaint_after(Duration::from_millis(1050));
        g.1
    }
    pub fn save_settings(&mut self) { self.set_dirty = Some(Instant::now()); }
    /// Looks for the media files, in the background: a sleeping or unplugged
    /// drive can take seconds to answer. `tell`: say so when some are gone.
    pub fn check_missing(&mut self, tell: bool) {
        self.checked = Instant::now();
        if std::mem::replace(&mut self.checking, true) && !tell { return; }
        let (v, load, tx, ctx) = (self.p.media.clone(), self.loads, self.tx.clone(), self.ctx.clone());
        std::thread::spawn(move || { let m = v.iter().filter(|m| safety::is_foreign_path(&m.path) || !m.path.is_file()).map(|m| m.id.clone()).collect(); let _ = tx.send(Msg::Missing(load, m, tell)); ctx.request_repaint(); });
    }
    /// Points a media entry at its file's new place, and its lost neighbours too.
    pub fn relink(&mut self, frame: &eframe::Frame, id: &str) {
        let Some(m) = self.p.media(id).cloned() else { return };
        let ext = safety::ext_of(&m.path);
        let Some(f) = rfd::FileDialog::new().set_parent(frame).set_title(format!("Find “{}”", m.name)).add_filter("The missing file", &[ext.as_str()]).pick_file() else { return };
        if !safety::is_safe_path(&f) || safety::media_kind(&f) != Some(m.kind) { return self.say("That is a different kind of file", true); }
        let dir = f.parent().map(Path::to_owned).unwrap_or_default();
        let lost = self.missing.clone();
        let mut n = 1;
        self.edit(None, |p| for x in &mut p.media {
            if x.id == id { Arc::make_mut(x).path = f.clone(); }
            else if lost.contains(&x.id) { if let Some(q) = Some(dir.join(safety::name_of(&x.path))).filter(|q| q.is_file()) { Arc::make_mut(x).path = q; n += 1; } }
        });
        self.prev.release(); self.missing.remove(id); self.check_missing(false);
        self.say(&if n == 1 { "Found it".to_owned() } else { format!("Found {n} files") }, false);
    }
    pub fn pack(&mut self, frame: &eframe::Frame) {
        if self.busy.is_some() { return; }
        let Some(f) = rfd::FileDialog::new().set_parent(frame).set_title("Save project with all its media").set_file_name(format!("{}.kutforge", safety::file_stem(&self.p.name))).add_filter("Kutforge package", &["kutforge"]).save_file() else { return };
        let f = safety::with_ext(&f, "kutforge");
        if let Err(e) = safety::check_output(&f, "kutforge", &self.dirs.own()) { return self.say(&e, true); }
        let (p, tx, ctx) = (self.p.clone(), self.tx.clone(), self.ctx.clone());
        let (n, stop) = self.start_busy("Packing the project");
        std::thread::spawn(move || { let r = package::write(&p, &f, &mut |a, b| { *n.lock().unwrap() = (a, b); ctx.request_repaint(); !stop.load(Ordering::Relaxed) }).map(|s| (f, s)); let _ = tx.send(Msg::Packed(r)); ctx.request_repaint(); });
    }
    fn unpack(&mut self, frame: &eframe::Frame) {
        if self.busy.is_some() { return; }
        let Some(f) = rfd::FileDialog::new().set_parent(frame).set_title("Open a project package").add_filter("Kutforge package", &["kutforge"]).pick_file() else { return };
        let Some(d) = rfd::FileDialog::new().set_parent(frame).set_title("Choose where its files should go").pick_folder() else { return };
        let (tx, ctx) = (self.tx.clone(), self.ctx.clone());
        let (n, stop) = self.start_busy("Unpacking the project");
        std::thread::spawn(move || { let r = package::read(&f, &d, &mut |a, b| { *n.lock().unwrap() = (a, b); ctx.request_repaint(); !stop.load(Ordering::Relaxed) }); let _ = tx.send(Msg::Unpacked(Box::new(r))); ctx.request_repaint(); });
    }
    fn start_busy(&mut self, s: &str) -> (Arc<Mutex<(u64, u64)>>, Arc<AtomicBool>) { let (n, stop) = (Arc::new(Mutex::new((0, 1))), Arc::new(AtomicBool::new(false))); self.busy = Some((s.into(), n.clone(), stop.clone())); (n, stop) }

    // ---------- export ----------
    pub fn start_export(&mut self, out: PathBuf) {
        let ext = self.set.export.format.ext();
        if let Err(e) = safety::check_output(&out, ext, &self.dirs.own()) { return self.say(&e, true); }
        if self.p.media.iter().any(|m| m.path == out) { return self.say("That file is part of this project. Choose another name.", true); }
        let Some(ffmpeg) = self.ffmpeg.clone() else { return self.say("ffmpeg is missing from Kutforge's folder. Install Kutforge again to export.", true) };
        self.pause_if(); self.save_settings();
        let job = Job { project: self.p.clone(), settings: self.set.export.clone(), out: out.clone(), ffmpeg, hw_decode: self.set.hardware_decode };
        let progress = Arc::new(Mutex::new(Progress { phase: Phase::Starting, done: 0.0, fps: 0.0, encoder: String::new() }));
        let (cancel, result) = (Arc::new(AtomicBool::new(false)), Arc::new(Mutex::new(None)));
        self.jobs.quiet(true);
        let (pr, ca, re, ctx) = (progress.clone(), cancel.clone(), result.clone(), self.ctx.clone());
        std::thread::spawn(move || {
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| exp::run(&job, &mut |p| { *pr.lock().unwrap() = p; ctx.request_repaint(); }, &ca))).unwrap_or_else(|_| Err("The export stopped because of an internal error.".into()));
            *re.lock().unwrap() = Some(r); ctx.request_repaint();
        });
        self.done = None;
        self.export = Some(Export { progress, cancel, result, began: Instant::now(), set: self.set.export.clone(), out });
    }

    pub fn say(&mut self, s: &str, bad: bool) { self.toast = Some(Toast { text: s.into(), until: Instant::now() + Toast::time(s), bad }); self.ctx.request_repaint(); }
    pub fn set_icon(&mut self) {
        let px = crate::icon::picture(&self.set.app_icon_tint);
        self.icon_tex = Some(self.ctx.load_texture("icon", egui::ColorImage::from_rgba_unmultiplied([256, 256], &px), egui::TextureOptions { mipmap_mode: Some(egui::TextureFilter::Linear), ..egui::TextureOptions::LINEAR }));
        self.ctx.send_viewport_cmd(egui::ViewportCommand::Icon(Some(Arc::new(crate::icon::window(&self.set.app_icon_tint)))));
    }
    pub fn use_theme(&mut self, key: &str) { Arc::make_mut(&mut self.p).theme = key.into(); self.dirty = Some(Instant::now()); self.pal = theme::resolve(key, &self.set.custom_themes); self.pal.apply(&self.ctx); }

    fn messages(&mut self) {
        // While something is dragged, every move starts from the project as it was before: what
        // came in meanwhile would be gone again. It waits until the mouse lets go.
        let dragging = self.tl.drag.is_some() || self.stage.dragging();
        if !dragging { let v = std::mem::take(&mut self.held); for m in v { self.message(m); } }
        while let Ok(m) = self.rx.try_recv() { if dragging && matches!(m, Msg::Imported { .. }) { self.held.push(m); } else { self.message(m); } }
        if self.export.as_ref().is_some_and(|e| e.result.lock().unwrap().is_some()) {
            let e = self.export.take().unwrap(); let r = e.result.lock().unwrap().take().unwrap();
            self.jobs.quiet(false); kf_engine::give_back_soon();
            if let Ok(x) = &r { let l = x.figures(&e.set); self.note(l); }
            // (Something to be told about the finished film: not in a line that goes by.)
            match &r { Err(x) if x == exp::CANCELLED => self.say("Export stopped", false), _ => { if self.dialog != Dialog::Export { match &r { Ok(x) if x.short.is_empty() && x.path == e.out => self.say("Export finished", false), _ => self.dialog = Dialog::Export } } self.wanted = Some(e.out); self.done = Some(r); } }
        }
    }
    fn message(&mut self, m: Msg) {
        match m {
            // Read for a project that is no longer open.
            Msg::Imported { load, .. } if load != self.loads => {}
            Msg::Imported { media: Ok(m), torn, name, place, .. } => {
                self.importing = self.importing.saturating_sub(1);
                if self.p.media.len() >= MAX_MEDIA { self.say("This project already holds the most files it can", true); return; }
                self.jobs.strip(&m); self.jobs.wave(&m);
                let id = m.id.clone();
                self.edit(Some("import"), |p| p.media.push(Arc::new(m)));
                if let Some((tr, t)) = place { self.place(&id, tr.as_deref(), Some(t)); }
                if torn { self.torn(name); }
            }
            Msg::Imported { media: Err(e), name, .. } => { self.importing = self.importing.saturating_sub(1); self.not_read(name, e); }
            Msg::Missing(load, m, tell) => {
                self.checking = false;
                if load != self.loads { return; }
                if m.len() < self.missing.len() { self.prev.release(); }
                let n = m.len(); self.missing = m;
                if tell && n > 0 { self.say(&if n == 1 { "One media file is missing. Click it to find it again.".to_owned() } else { format!("{n} media files are missing. Click one to find it again.") }, true); }
            }
            Msg::Backup(r) => self.backup_done(r),
            Msg::SettingsFailed => self.say("Your settings could not be saved", true),
            // A full or sleeping disk: once more in half a minute, edited or not.
            Msg::Autosaved(ok) => { self.saved = if ok { Saved::At(Instant::now()) } else { Saved::Failed }; if !ok && self.dirty.is_none() { self.dirty = Some(Instant::now() + Duration::from_secs(30)); } }
            Msg::Packed(r) => { self.busy = None; match r { Ok((_, s)) if s.is_empty() => self.say("Package saved", false), Ok((_, s)) => self.say(&format!("Package saved without these missing files: {}", s.join(", ")), true), Err(e) => self.say(&e, e != "Cancelled.") } }
            Msg::Unpacked(r) => { self.busy = None; match *r { Ok((mut l, f)) => { l.project.uid.clear(); self.load(l, Some(f.clone())); self.set.add_recent(&f); self.save_settings(); } Err(e) => self.say(&e, e != "Cancelled.") } }
        }
    }
    fn keys(&mut self, ctx: &egui::Context, frame: &eframe::Frame) {
        if self.dialog != Dialog::None || self.busy.is_some() { if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) && self.busy.is_none() { self.dialog = Dialog::None; } return; }
        // In the middle of a drag no other change: it would be undone by the next move of the
        // mouse. (Escape ends the drag, see `timeline`.)
        if self.tl.drag.is_some() || self.stage.dragging() { return; }
        let typing = ctx.egui_wants_keyboard_input();
        let cmd = Modifiers::COMMAND; let shift = Modifiers::SHIFT;
        let hit = |m: Modifiers, k: Key| ctx.input_mut(|i| i.consume_key(m, k));
        // The longer combinations first: egui's plain ones would swallow them.
        if hit(cmd | shift, Key::S) { self.save(frame, true); } else if hit(cmd, Key::S) { self.save(frame, false); }
        if hit(cmd, Key::O) { self.replace(Next::Pick, frame); }
        if hit(cmd, Key::N) { self.replace(Next::New, frame); }
        if hit(cmd, Key::I) { self.import_dialog(frame); }
        if hit(cmd, Key::E) { self.dialog = Dialog::Export; }
        if typing { return; }
        if hit(cmd | shift, Key::Z) || hit(cmd, Key::Y) { self.undo(true); } else if hit(cmd, Key::Z) { self.undo(false); }
        let (copy, cut, paste) = ctx.input(|i| i.events.iter().fold((false, false, false), |a, e| match e { egui::Event::Copy => (true, a.1, a.2), egui::Event::Cut => (a.0, true, a.2), egui::Event::Paste(_) | egui::Event::PasteImage(_) => (a.0, a.1, true), _ => a }));
        if copy || cut { self.copy(); } if cut { self.delete(false); }
        if paste || hit(cmd, Key::V) { self.paste(); }
        if hit(cmd, Key::D) { self.duplicate(); }
        if hit(cmd, Key::A) { self.sel = self.p.clips.iter().map(|c| c.id.clone()).collect(); }
        let f = 1.0 / self.set.export.fps as f64;
        for (k, s) in [(Key::ArrowLeft, -1.0), (Key::ArrowRight, 1.0)] {
            if hit(Modifiers::ALT | shift, k) { self.nudge(s); } else if hit(Modifiers::ALT, k) { self.nudge(s * f); }
            else if hit(cmd, k) { self.seek(self.t + 5.0 * s); } else if hit(shift, k) { self.seek(self.t + s); } else if hit(Modifiers::NONE, k) { self.step(s); }
        }
        if hit(Modifiers::NONE, Key::ArrowUp) { self.jump_edit(false); } if hit(Modifiers::NONE, Key::ArrowDown) { self.jump_edit(true); }
        if hit(Modifiers::NONE, Key::Space) { self.toggle_play(); }
        if hit(shift, Key::Delete) || hit(shift, Key::Backspace) { self.delete(true); } else if hit(Modifiers::NONE, Key::Delete) || hit(Modifiers::NONE, Key::Backspace) { self.delete(false); }
        if hit(Modifiers::NONE, Key::S) { self.split(); }
        if hit(Modifiers::NONE, Key::M) { self.add_marker(); }
        if hit(Modifiers::NONE, Key::I) { self.mark_range(false); } if hit(Modifiers::NONE, Key::O) { self.mark_range(true); }
        if hit(Modifiers::NONE, Key::X) { self.edit(None, |p| p.range = None); }
        for (k, t) in [(Key::V, Tool::Select), (Key::B, Tool::Blade), (Key::Y, Tool::Slip), (Key::U, Tool::Slide)] { if hit(Modifiers::NONE, k) { self.tool = t; } }
        if hit(Modifiers::NONE, Key::N) { self.set.snapping = !self.set.snapping; self.save_settings(); let on = self.set.snapping; self.say(if on { "Snapping on" } else { "Snapping off" }, false); }
        if hit(Modifiers::NONE, Key::Home) { self.seek(0.0); } if hit(Modifiers::NONE, Key::End) { let d = self.p.duration(); self.seek(d); }
        if hit(Modifiers::NONE, Key::Plus) || hit(Modifiers::NONE, Key::Equals) || hit(shift, Key::Plus) { self.tl.zoom_by(1.25, self.t); } if hit(Modifiers::NONE, Key::Minus) { self.tl.zoom_by(0.8, self.t); }
        if hit(shift, Key::Z) || hit(Modifiers::NONE, Key::Backslash) { self.tl.fit = true; }
        if hit(shift, Key::Questionmark) || hit(Modifiers::NONE, Key::Questionmark) || hit(Modifiers::NONE, Key::F1) { self.dialog = Dialog::Shortcuts; }
        if hit(Modifiers::NONE, Key::F11) { let f = ctx.input(|i| i.viewport().fullscreen.unwrap_or(false)); ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(!f)); }
        // (An open menu closes first.)
        if !egui::Popup::is_any_open(ctx) && hit(Modifiers::NONE, Key::Escape) { self.sel.clear(); self.stage.crop = false; self.tool = Tool::Select; }
    }
    fn nudge(&mut self, dt: f64) { let s = self.selected(); if !s.is_empty() { self.edit(Some("nudge"), |p| p.nudge(&s, dt)); } }

    /// Files that left the project take everything made from them along:
    /// filmstrips, waveforms, cards, copies in the making.
    fn let_go(&mut self) {
        if self.files.0 == self.rev { return; }
        let now: HashSet<PathBuf> = self.p.media.iter().map(|m| m.path.clone()).collect();
        if self.files.1.iter().any(|f| !now.contains(f)) {
            self.jobs.keep_only(&now.iter().map(|p| p.as_path()).collect()); self.tl.keep_only(&now);
            let ids: HashSet<&str> = self.p.media.iter().map(|m| m.id.as_str()).collect(); self.left.keep_only(&ids);
            if self.prev.ready() { self.prev.release(); }
            if !self.p.media.iter().any(|m| m.kind == MediaKind::Video) { kf_engine::ff::forget_card(); }
            kf_engine::give_back_soon();
        }
        self.files = (self.rev, now);
    }
    fn upkeep(&mut self, ctx: &egui::Context) {
        self.messages();
        self.let_go();
        if !self.warm && self.prev.ready() { self.warm = true; self.prev.warm(); }
        // Two dozen drawn frames: the graphics driver is fine.
        if self.drawn < 24 && self.prev.ready() { self.drawn += 1; ctx.request_repaint(); if self.drawn == 24 { self.dirs.graphics_fine(kf_engine::gpu::WAY.load(Ordering::Relaxed)); } }
        if let Some(d) = self.dirty { let e = d.elapsed(); if e > Duration::from_secs(1) && self.tl.drag.is_none() { self.autosave(); } else { ctx.request_repaint_after(Duration::from_millis(1050).saturating_sub(e)); } }
        self.backup_tick();
        if self.agreed && self.set_dirty.is_none() && self.worn.as_ref() != Some(&self.set.app_icon_tint) { self.worn = Some(self.set.app_icon_tint.clone()); crate::shortcut::sync(&self.dirs.data, &self.set.app_icon_tint); }
        if let Some(d) = self.set_dirty { if d.elapsed() > Duration::from_millis(300) { self.set_dirty = None; let (f, set) = (self.dirs.settings(), self.set.clone()); self.write_beside(f, move || set.text(), Some(Msg::SettingsFailed)); } else { ctx.request_repaint_after(Duration::from_millis(320)); } }
        // Behind the agreement nobody can read what there is to say: its time begins afterwards.
        if !self.agreed { if let Some(t) = &mut self.toast { t.until = Instant::now() + Toast::time(&t.text); } }
        if self.toast.as_ref().is_some_and(|t| Instant::now() > t.until) { self.toast = None; }
        if let Some(t) = &self.toast { ctx.request_repaint_after(t.until.saturating_duration_since(Instant::now())); }
        // Files can come and go while another program is in front.
        if self.checked.elapsed() > Duration::from_secs(5) && ctx.input(|i| i.focused) && !self.player.playing() { self.check_missing(false); }
        let title = format!("{}{} - {}", self.p.name, if self.unsaved() { " •" } else { "" }, kf_core::APP);
        if self.dlg.title != title { self.dlg.title = title.clone(); ctx.send_viewport_cmd(egui::ViewportCommand::Title(title)); }
        self.discord.set(discord::State { on: self.set.discord_presence_enabled, exporting: self.export.is_some() });
        // Meters fall slowly, as people are used to.
        let pk = self.player.peaks(); let dt = ctx.input(|i| i.stable_dt).min(0.1);
        for c in 0..2 { self.meter[c] = (self.meter[c] * 0.02f32.powf(dt)).max(pk[c]); if self.meter[c] < 0.001 { self.meter[c] = 0.0; } if pk[c] >= self.meter_hold[c].0 || self.meter_hold[c].1.elapsed() > Duration::from_millis(1200) { self.meter_hold[c] = (self.meter[c], Instant::now()); } }
        if self.meter != [0.0; 2] { ctx.request_repaint_after(Duration::from_millis(30)); }
    }
}

/// What a viewer would have noticed since playing began.
#[derive(Default)] pub struct Watch { began: Option<Instant>, shown: u32, last: Option<Instant>, worst: f64, breaks: u32, stops: u32, held: bool, stopped: f64, tick: Option<Instant>, /** pressed play or clicked elsewhere, and nothing moves yet */ cued: Option<Instant>, starts: Vec<f64> }
impl Watch {
    fn tick(&mut self, new: bool, held: bool) {
        let now = Instant::now(); self.began.get_or_insert(now);
        if let Some(c) = self.cued { if held { return; } self.starts.push((now - c).as_secs_f64()); self.cued = None; self.last = None; self.tick = None; }
        if new { if let Some(l) = self.last { let g = (now - l).as_secs_f64(); self.worst = self.worst.max(g); if g > 0.1 { self.breaks += 1; } } self.last = Some(now); self.shown += 1; }
        if held { if !self.held { self.stops += 1; } if let Some(t) = self.tick { self.stopped += (now - t).as_secs_f64(); } }
        self.held = held; self.tick = Some(now);
    }
}
impl App {
    /// Keeps the figures of the last plays in a small text file, so that a
    /// stutter can be explained. Sizes and rates only, no names.
    fn note_playback(&mut self) {
        let w = std::mem::take(&mut self.watch); let Some(b) = w.began else { return }; let s = b.elapsed().as_secs_f64(); if s < 1.0 { return; }
        let v: Vec<String> = self.p.clips.iter().filter(|c| c.contains(self.t)).filter_map(|c| self.p.clip_media(c)).filter(|m| m.kind == MediaKind::Video).map(|m| format!("{}x{} {:.0} fps ({})", m.width, m.height, m.fps, match self.jobs.copy(m, false) { kf_engine::jobs::Copy::Ready => "copy ready".to_owned(), kf_engine::jobs::Copy::Building(p) => format!("{:.0}% copied", p * 100.0), kf_engine::jobs::Copy::No => "original only".to_owned(), _ => "copy on its way".to_owned() })).collect();
        self.note(format!("Played {s:.1} s: {:.0} frames per second, {} breaks over 0.1 s, longest {:.2} s, {} stops ({:.1} s), started after {} ms; at the end: {}", w.shown as f64 / s, w.breaks, w.worst, w.stops, w.stopped, w.starts.iter().take(12).map(|s| format!("{:.0}", s * 1e3)).collect::<Vec<_>>().join(", "), if v.is_empty() { "no video".into() } else { v.join(" + ") }));
    }
    fn note(&mut self, line: String) {
        self.plays.push(line);
        if self.plays.len() > 30 { self.plays.remove(0); }
        let (f, r) = (self.dirs.data.join("playback.txt"), self.playback_report()); self.write_beside(f, move || r, None);
    }
    pub fn playback_report(&self) -> String {
        format!("Kutforge {}\nGraphics: {}{}\nProcessor threads: {}\nGraphics card reads heavy videos: {}\nPreview copies: {}\n\n{}\n", env!("CARGO_PKG_VERSION"), self.prev.comp.name, if self.prev.comp.software { " (software)" } else { "" }, std::thread::available_parallelism().map(|n| n.get()).unwrap_or(0), self.set.hardware_decode, self.set.preview_proxy, if self.plays.is_empty() { "Nothing was played or exported yet.".into() } else { self.plays.join("\n") })
    }
}

/// Linux: when the window was last drawn, and when the program last had its turn
/// without being drawn. Most Linux desktops do not say that a window is minimized
/// or on another workspace; they only stop asking for pictures.
#[cfg(target_os = "linux")]
mod unseen {
    use std::sync::{atomic::{AtomicU64, Ordering::Relaxed}, OnceLock};
    use std::time::Instant;
    static DRAWN: AtomicU64 = AtomicU64::new(0);
    static TURN: AtomicU64 = AtomicU64::new(0);
    fn now() -> u64 { static T: OnceLock<Instant> = OnceLock::new(); T.get_or_init(Instant::now).elapsed().as_millis() as u64 + 1 }
    pub fn drawn() { DRAWN.store(now(), Relaxed); }
    pub fn turn() { TURN.store(now(), Relaxed); }
    /// Not drawn for a while although the program is alive. (If it hangs, sound waits for it.)
    pub fn away() -> bool { let n = now(); n.saturating_sub(DRAWN.load(Relaxed)) > 400 && n.saturating_sub(TURN.load(Relaxed)) < 900 }
}

#[cfg(target_os = "linux")]
impl App { fn seen(&self, ctx: &egui::Context) { unseen::turn(); if self.player.playing() { ctx.request_repaint_after(Duration::from_millis(100)); } } }
impl eframe::App for App {
    /// Runs before every drawing, and also while the window is minimized and nothing is drawn.
    fn logic(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        // An export of an hour should not end with a slip of the mouse.
        if ctx.input(|i| i.viewport().close_requested()) && !self.leaving && (self.export.as_ref().is_some_and(|e| e.result.lock().unwrap().is_none()) || self.busy.is_some()) {
            use egui::ViewportCommand as V; self.dialog = Dialog::Quit; for c in [V::CancelClose, V::Minimized(false), V::Focus] { ctx.send_viewport_cmd(c); } ctx.request_repaint();
        }
        #[cfg(target_os = "linux")]
        self.seen(ctx);
    }
    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        // Minimized, the window is not drawn, and nobody misses a picture: sound goes on.
        #[cfg(windows)]
        if self.grown == 0 {
            use raw_window_handle::{HasWindowHandle, RawWindowHandle};
            if let Ok(RawWindowHandle::Win32(h)) = frame.window_handle().map(|h| h.as_raw()) {
                let h = h.hwnd.get();
                // SAFETY: only asks the system about a handle; one that is gone answers no.
                self.player.when_away(move || unsafe { windows_sys::Win32::UI::WindowsAndMessaging::IsIconic(h as _) != 0 });
            }
        }
        #[cfg(target_os = "linux")]
        { unseen::drawn(); if self.grown == 0 { self.player.when_away(unseen::away); } }
        // Asked once more now that the window is on screen: some systems ignore it before.
        if self.grown < 3 { self.grown += 1; if self.grown == 3 && !ctx.input(|i| i.viewport().maximized.unwrap_or(false)) { ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(true)); } ctx.request_repaint(); }
        let mut lap = Laps::new(self.stats.is_some());
        self.upkeep(&ctx);
        if !self.agreed {
            // Opened, read and waiting: being closed here says nothing about the project.
            if self.gated == 0 { self.gated = 1; files::session_waits(&self.dirs); }
            crate::dialogs::gate(self, ui); return;
        }
        if self.gated == 1 { self.gated = 2; files::session_starts(&self.dirs); }
        self.keys(&ctx, frame); lap.note("upkeep");
        // The player's space bar must not also press whatever has the focus.
        crate::top::show(self, ui, frame); lap.note("top");
        crate::timeline::show(self, ui, frame); lap.note("timeline");
        crate::left::show(self, ui, frame); lap.note("left");
        crate::inspector::show(self, ui, frame); lap.note("inspector");
        crate::stage::show(self, ui, frame); lap.note("stage");
        crate::dialogs::show(self, ui, frame); lap.note("dialogs");
        // The last session is on screen and nothing fell over.
        crate::left::warm(self);
        if self.opened < 24 { self.opened += 1; ctx.request_repaint(); if self.opened == 24 { files::session_opened(&self.dirs); } }
        // Files dropped anywhere else join the media list.
        let dropped: Vec<PathBuf> = ctx.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_owned()).filter(|f| !f.as_os_str().is_empty()).collect());
        if !dropped.is_empty() {
            let place = self.tl.drop_at.take();
            let (proj, media): (Vec<_>, Vec<_>) = dropped.into_iter().partition(|f| safety::ext_of(f) == "kutforgeproj");
            if let Some(f) = proj.first() { self.replace(Next::Open(f.clone()), frame); }
            self.import(media, place);
        }
    }
    /// A clipboard can hold a whole book or worse, and laying it out took seconds
    /// and gigabytes before the text was cut to size. No field takes more than this.
    fn raw_input_hook(&mut self, _ctx: &egui::Context, i: &mut egui::RawInput) {
        #[cfg(target_os = "linux")]
        if let Some(d) = &self.drops { d.feed(_ctx.zoom_factor(), i); }
        for e in &mut i.events { if let egui::Event::Paste(s) | egui::Event::Text(s) | egui::Event::Ime(egui::ImeEvent::Commit(s)) = e { shorten(s); } }
    }
    fn clear_color(&self, _: &egui::Visuals) -> [f32; 4] { self.pal.panel.to_normalized_gamma_f32() }
    fn persist_egui_memory(&self) -> bool { false }
    fn on_exit(&mut self) {
        #[cfg(target_os = "linux")]
        if let Some(d) = &mut self.drops { d.stop(); }
        self.dirs.graphics_fine(kf_engine::gpu::WAY.load(Ordering::Relaxed)); files::session_opened(&self.dirs);
        self.player.pause();
        if let Some(e) = &self.export { e.cancel.store(true, Ordering::Relaxed); for _ in 0..200 { if e.result.lock().unwrap().is_some() { break; } std::thread::sleep(Duration::from_millis(10)); } }
        // A half-packed or half-unpacked project goes too.
        if let Some((_, _, stop)) = &self.busy { stop.store(true, Ordering::Relaxed); let t = Instant::now(); while t.elapsed() < Duration::from_secs(8) { if let Ok(Msg::Packed(_) | Msg::Unpacked(_)) = self.rx.recv_timeout(Duration::from_millis(50)) { break; } } }
        files::Turn::take().write(&self.dirs.autosave(), || files::session(&self.p, self.path.as_deref()));
        files::Turn::take().write(&self.dirs.settings(), || self.set.text());
    }
}

fn shorten(s: &mut String) {
    // Nothing that cannot be seen, except line ends and tabs.
    if s.chars().any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t')) { *s = s.chars().filter(|c| !c.is_control() || matches!(c, '\n' | '\r' | '\t')).take(MAX_TEXT).collect(); }
    if s.len() > MAX_TEXT { if let Some((n, _)) = s.char_indices().nth(MAX_TEXT) { s.truncate(n); s.shrink_to_fit(); } } }
#[cfg(test)]
#[test]
fn a_giant_paste_is_cut() {
    for (s, n) in [("🎬é".repeat(3_000_000), MAX_TEXT), ("ab".into(), 2), ("a\u{1}\u{1b}\nb\t".into(), 4), ("\u{7}".repeat(9_000), 0), (String::new(), 0), ("x".repeat(MAX_TEXT), MAX_TEXT), ("ü".repeat(MAX_TEXT), MAX_TEXT)] { let mut t = s; shorten(&mut t); assert_eq!(t.chars().count(), n); assert!(t.capacity() <= MAX_TEXT * 4 + 16); }
}
/// With KUTFORGE_STATS: what each part of the window costs, every 60 drawings.
struct Laps(Option<Instant>);
static LAPS: Mutex<(u32, Vec<(&str, Duration, Duration)>)> = Mutex::new((0, vec![]));
impl Laps {
    fn new(on: bool) -> Laps { Laps(on.then(Instant::now)) }
    fn note(&mut self, what: &'static str) {
        let Some(t) = &mut self.0 else { return };
        let d = t.elapsed(); *t = Instant::now();
        let mut g = LAPS.lock().unwrap();
        match g.1.iter_mut().find(|x| x.0 == what) { Some(x) => { x.1 += d; x.2 = x.2.max(d); } None => g.1.push((what, d, d)) }
        if what == "dialogs" { g.0 += 1; if g.0 == 60 { eprintln!("window: {}", g.1.iter().map(|x| format!("{} {:.2} ({:.1})", x.0, x.1.as_secs_f64() * 1e3 / 60.0, x.2.as_secs_f64() * 1e3)).collect::<Vec<_>>().join(", ")); *g = (0, vec![]); } }
    }
}

fn read_media(f: &Path, name: &str, kind: MediaKind) -> Result<Media, String> {
    let m = match kind {
        MediaKind::Image => kf_engine::stills::size(f).map(|(w, h)| Media { id: new_id(), name: name.into(), kind, path: f.into(), duration: 5.0, width: w, height: h, fps: 0.0, has_audio: false }),
        _ => kf_engine::ff::probe(f).map(|i| Media { id: new_id(), name: name.into(), kind: if i.has_video { MediaKind::Video } else { MediaKind::Audio }, path: f.into(), duration: i.duration, width: i.width, height: i.height, fps: i.fps, has_audio: i.has_audio }),
    }?;
    if safety::media_kind(&m.path) == Some(m.kind) { Ok(m) } else { Err("There is no picture in this video file. Rename it to an audio type (such as .m4a) to use its sound.".into()) }
}
/// One message for all files of an import: a later one must not hide an earlier one.
fn import_news(unread: &[(String, String)], torn: &[String]) -> String {
    let names = |v: Vec<&String>| format!("{}{}", v.iter().take(4).map(|x| x.chars().take(40).collect::<String>()).collect::<Vec<_>>().join(", "), if v.len() > 4 { " …" } else { "" });
    let a = match unread { [] => String::new(), [(n, why)] => format!("{n}: {why}"), v => format!("{} files could not be used: {}", v.len(), names(v.iter().map(|x| &x.0).collect())) };
    let b = match torn { [] => String::new(), [n] => format!("“{n}” breaks off in the middle. Perhaps it was not copied completely."), v => format!("{} files break off in the middle. Perhaps they were not copied completely: {}", v.len(), names(v.iter().collect())) };
    [a, b].into_iter().filter(|x| !x.is_empty()).collect::<Vec<_>>().join("\n")
}
#[cfg(test)]
mod news {
    #[test]
    fn an_import_tells_of_every_kind_of_trouble_at_once() {
        let u = vec![("a.wmv".to_owned(), "No length.".to_owned())]; let t = |n: usize| (0..n).map(|i| format!("{i}.ts")).collect::<Vec<_>>();
        let s = super::import_news(&u, &t(1)); assert!(s.starts_with("a.wmv: No length.\n“0.ts” breaks off")); assert_eq!(super::import_news(&u, &[]), "a.wmv: No length.");
        assert!(super::import_news(&[], &t(6)).ends_with("0.ts, 1.ts, 2.ts, 3.ts …")); assert!(super::import_news(&[u[0].clone(), u[0].clone()], &[]).starts_with("2 files could not be used: a.wmv, a.wmv"));
    }
}
