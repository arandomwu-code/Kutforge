//! Windows over the window: export, settings, shortcuts, the start agreement.
use crate::app::*;
use crate::theme::*;
use crate::widgets::*;
use eframe::egui::{self, pos2, vec2, Align2, Color32, CornerRadius, CursorIcon, Rect, RichText, Sense, Stroke, StrokeKind, Ui};
use egui_phosphor::regular as i;
use kf_core::export::*;
use kf_core::settings::CustomTheme;
use kf_core::*;
use std::sync::atomic::Ordering;

pub const SITE: &str = "https://sites.google.com/view/kutforge/home";
const TERMS_NOTICE: &str = "It works offline, so it can’t send notifications about updates to them. It is your responsibility to check our site every time before you agree.";
#[derive(Default)]
pub struct State { pub title: String, pub name: Option<String>, pub dir: Option<std::path::PathBuf>, draft: Option<CustomTheme>, tab: Tab, /** the last kind of MP4 chosen was H.265 */ hevc: bool }

#[derive(Clone, Copy, PartialEq, Default)]
enum Tab { #[default] Backups, Playback, Discord }
impl State { pub fn backups(&mut self) { self.tab = Tab::Backups; } }
/// There at once: a window that fades in is a window that is waited for.
fn at_once(id: egui::Id) -> egui::Modal { egui::Modal::new(id).area(egui::Modal::default_area(id).fade_in(false)) }
pub fn modal(p: Pal, ui: &Ui, id: &str, w: f32, close: bool, f: impl FnOnce(&mut Ui)) -> bool {
    let max = ui.ctx().content_rect().height() - 60.0;
    let r = at_once(egui::Id::unique(id)).backdrop_color(Color32::from_black_alpha(110)).frame(egui::Frame::new().fill(p.panel).corner_radius(16).stroke(Stroke::new(1.0, p.line())).inner_margin(egui::Margin::same(22)).shadow(egui::Shadow { offset: [0, 18], blur: 60, spread: 0, color: Color32::from_black_alpha(90) })).show(ui.ctx(), |ui| { ui.set_width(w); ui.set_max_height(max); f(ui); });
    close && r.should_close()
}
pub fn title(ui: &mut Ui, p: &Pal, s: &str) -> bool { ui.horizontal(|ui| { ui.label(RichText::new(s).font(egui::FontId::new(21.0, display())).color(p.brand)); ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| icon(ui, p, i::X, "Close (Esc)").clicked()).inner }).inner }

pub fn gate(a: &mut App, ui: &mut Ui) {
    crate::top::bar(a, ui, None);
    let p = a.pal; let full = ui.available_rect_before_wrap();
    ui.painter().rect_filled(full, 0, p.bg);
    let b = Rect::from_center_size(full.center(), vec2(470.0, 431.0));
    ui.painter().rect(b, 18, p.panel, Stroke::new(1.0, p.line()), StrokeKind::Inside);
    let mut u = ui.new_child(egui::UiBuilder::new().max_rect(b.shrink(28.0)));
    let ui = &mut u;
    ui.horizontal(|ui| { if let Some(t) = &a.icon_tex { ui.add(egui::Image::new(t).fit_to_exact_size(vec2(44.0, 44.0))); } ui.add_space(4.0); ui.vertical(|ui| { ui.label(RichText::new("Kutforge").font(egui::FontId::new(24.0, display())).color(p.brand)); ui.label(RichText::new(format!("Version {}", env!("CARGO_PKG_VERSION"))).size(12.0).color(p.dim())); }); });
    ui.add_space(14.0);
    ui.label(RichText::new("Before you continue").font(bold(16.0)));
    ui.label("Kutforge’s disclaimer, terms and conditions, and licence are written out in full on our site. Please open and read them before continuing.");
    ui.add_space(6.0);
    if ui.link("Disclaimer, Terms and Conditions and License").tip("Opens in your browser").clicked() { a.ctx.open_url(egui::OpenUrl::new_tab(SITE)); }
    ui.add_space(12.0);
    // Kutforge has no way to ask the site, so nobody is told by the program that the terms are new.
    egui::Frame::new().fill(p.panel2).corner_radius(10).inner_margin(egui::Margin::symmetric(14, 11)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.label(RichText::new("Kutforge can’t tell you when these terms change").font(bold(14.0)));
        ui.label(TERMS_NOTICE);
    });
    ui.add_space(12.0);
    if toggle(ui, &p, a.agree_tick, "I have read them and I agree", "") { a.agree_tick = !a.agree_tick; }
    ui.add_space(14.0);
    ui.horizontal(|ui| {
        if sized(ui, &p, "", "Decline and quit", Look::Plain, true, "", 36.0, 150.0).clicked() { a.ctx.send_viewport_cmd(egui::ViewportCommand::Close); }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| if sized(ui, &p, "", "Agree and continue", Look::Main, a.agree_tick, "", 36.0, 170.0).clicked() { a.agreed = true; });
    });
}

pub fn show(a: &mut App, ui: &mut Ui, frame: &mut eframe::Frame) {
    match a.dialog {
        Dialog::Export => export(a, ui, frame), Dialog::Settings => settings(a, ui, frame, false), Dialog::Theme => settings(a, ui, frame, true), Dialog::Versions => crate::backup::versions(a, ui), Dialog::Shortcuts => shortcuts(a, ui),
        Dialog::Replace => {
            let p = a.pal; let mut act = 0;
            let c = modal(p, ui, "new", 400.0, true, |ui| {
                if title(ui, &p, if a.next == Next::New { "Start a new project?" } else { "Open another project?" }) { act = 3; }
                ui.label("The current project has changes that are not in a project file yet.");
                ui.add_space(12.0);
                ui.horizontal(|ui| { if sized(ui, &p, "", if a.path.is_some() { "Save first" } else { "Save first…" }, Look::Main, true, "", 34.0, 118.0).clicked() { act = 1; } if sized(ui, &p, "", "Don’t save", Look::Danger, true, "", 34.0, 104.0).clicked() { act = 2; } if sized(ui, &p, "", "Cancel", Look::Plain, true, "", 34.0, 88.0).clicked() { act = 3; } });
            });
            match act { 1 => if a.save(frame, false) { let n = a.next.clone(); a.go(n, frame); }, 2 => { let n = a.next.clone(); a.go(n, frame); } 3 => a.dialog = Dialog::None, _ => if c { a.dialog = Dialog::None; } }
        }
        Dialog::Quit => {
            let p = a.pal; let mut act = 0; let film = a.export.is_some();
            // It has ended meanwhile: nothing is lost any more.
            if !film && a.busy.is_none() { a.dialog = if a.done.is_some() { Dialog::Export } else { Dialog::None }; return; }
            let c = modal(p, ui, "quit", 400.0, true, |ui| {
                if title(ui, &p, if film { "Stop the export and quit?" } else { "Stop and quit?" }) { act = 1; }
                ui.label(if film { "Your video is still being made. If you quit now, the unfinished file is deleted." } else { "The project is still being packed or unpacked. If you quit now, the unfinished files are deleted." });
                ui.add_space(12.0);
                ui.horizontal(|ui| { if sized(ui, &p, "", if film { "Keep exporting" } else { "Carry on" }, Look::Main, true, "", 34.0, 134.0).clicked() { act = 1; } if sized(ui, &p, "", "Stop and quit", Look::Danger, true, "", 34.0, 124.0).clicked() { act = 2; } });
            });
            if act == 2 { a.leaving = true; a.ctx.send_viewport_cmd(egui::ViewportCommand::Close); } else if act == 1 || c { a.dialog = if film { Dialog::Export } else { Dialog::None }; }
        }
        _ => {}
    }
    if let Some((what, n, stop)) = a.busy.clone() {
        let p = a.pal; let (d, t) = *n.lock().unwrap();
        modal(p, ui, "busy", 360.0, false, |ui| { ui.label(RichText::new(&what).font(bold(15.0))); progress(ui, &p, d as f32 / t.max(1) as f32); ui.horizontal(|ui| { hint(ui, &p, &format!("{} of {}", bytes(d), bytes(t))); ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| if button(ui, &p, "", "Stop", Look::Plain, true, "").clicked() { stop.store(true, Ordering::Relaxed); }); }); });
    }
    if let Some(t) = a.toast.clone() {
        let p = a.pal; let scr = ui.ctx().content_rect();
        egui::Area::new(egui::Id::unique("toast")).order(egui::Order::Tooltip).anchor(Align2::CENTER_BOTTOM, vec2(0.0, -22.0)).interactable(true).show(ui.ctx(), |ui| {
            let r = egui::Frame::new().fill(if t.bad { mix(p.stage(), p.danger(), 0.25) } else { p.stage() }).corner_radius(11).inner_margin(egui::Margin::symmetric(16, 10)).stroke(Stroke::new(1.0, Color32::from_white_alpha(35))).show(ui, |ui| { ui.set_max_width(scr.width().min(680.0) - 60.0); ui.horizontal(|ui| { ui.label(RichText::new(if t.bad { i::WARNING } else { i::CHECK_CIRCLE }).size(17.0).color(if t.bad { Color32::from_rgb(255, 170, 120) } else { Color32::from_rgb(140, 215, 150) })); ui.add(egui::Label::new(RichText::new(&t.text).color(Color32::WHITE)).wrap()); }); });
            if r.response.interact(Sense::click()).clicked() { a.toast = None; }
        });
    }
}
fn progress(ui: &mut Ui, p: &Pal, v: f32) { let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 10.0), Sense::hover()); ui.painter().rect_filled(r, 5, mix(p.panel, p.text, 0.13)); let mut f = r; f.set_width((r.width() * v.clamp(0.0, 1.0)).max(10.0)); ui.painter().rect_filled(f, 5, p.accent); }

fn export(a: &mut App, ui: &mut Ui, frame: &mut eframe::Frame) {
    let p = a.pal; let mut go = None; let mut close = false;
    if let Some(e) = &a.export {
        let pr = e.progress.lock().unwrap().clone(); let v = crate::top::overall(&pr); let spent = e.began.elapsed().as_secs_f64(); let stop = e.cancel.clone();
        let c = modal(p, ui, "export", 420.0, true, |ui| {
            if title(ui, &p, "Exporting") { close = true; }
            ui.add_space(4.0); progress(ui, &p, v as f32); ui.add_space(2.0);
            use kf_engine::export::Phase::*;
            let what = match pr.phase { Starting => "Getting ready", Sound => "Mixing the sound", Picture => "Drawing and encoding", Finishing => "Finishing the file" };
            let left = if v > 0.04 && spent > 2.0 { format!(" · about {} left", time((spent / v * (1.0 - v)).ceil())) } else { String::new() };
            ui.label(RichText::new(format!("{:.0}%  {what}{left}", v * 100.0)).font(bold(13.5)));
            if pr.fps > 0.0 { hint(ui, &p, &format!("{:.0} frames per second{}", pr.fps, if pr.encoder.is_empty() { String::new() } else { format!(" · using the {}", pr.encoder) })); }
            ui.add_space(12.0);
            ui.horizontal(|ui| { if sized(ui, &p, "", "Keep editing", Look::Plain, true, "The export carries on; it uses the project as it was when you started it", 34.0, 124.0).clicked() { close = true; } if sized(ui, &p, "", if stop.load(Ordering::Relaxed) { "Stopping…" } else { "Stop export" }, Look::Danger, !stop.load(Ordering::Relaxed), "", 34.0, 116.0).clicked() { stop.store(true, Ordering::Relaxed); } });
        });
        if c || close { a.dialog = Dialog::None; }
        return;
    }
    if let Some(f) = &a.ffmpeg { kf_engine::export::prepare(f, &a.set.export); }
    if let Some(r) = a.done.take() {
        let mut keep = true; let mut show = None; let named = a.wanted.clone();
        let c = modal(p, ui, "export", 420.0, true, |ui| match &r {
            Ok(x) => {
                if title(ui, &p, if x.path.extension().is_some_and(|e| ["mp3", "wav", "m4a"].iter().any(|s| e.eq_ignore_ascii_case(s))) { "Your sound is ready" } else { "Your video is ready" }) { keep = false; }
                ui.label(RichText::new(x.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()).font(bold(14.0)));
                hint(ui, &p, &format!("{} · made in {}{}", bytes(x.bytes), time(x.seconds.max(1.0)), if x.encoder.is_empty() { String::new() } else { format!(" with the {}", x.encoder) }));
                if named.as_ref().is_some_and(|n| *n != x.path) { ui.add_space(4.0); ui.label("The name you chose was in use by another program, so the file got the next free one."); }
                if !x.short.is_empty() {
                    ui.add_space(6.0);
                    ui.horizontal(|ui| { ui.label(RichText::new(i::WARNING).size(16.0).color(p.danger())); ui.label(RichText::new("Please watch it before you use it").font(bold(13.5))); });
                    for (n, from) in x.short.iter().take(4) { ui.label(if *from < 0.05 { format!("“{n}” could not be read. Its sound or picture is missing.") } else { format!("“{n}” could not be read after {}. From there on the picture stands still or the sound is missing.", time(*from)) }); }
                    if x.short.len() > 4 { ui.label(format!("And {} more files.", x.short.len() - 4)); }
                    hint(ui, &p, "The file may be damaged or only partly copied, or its drive was unplugged.");
                }
                ui.add_space(12.0);
                ui.horizontal(|ui| { if sized(ui, &p, i::FOLDER_OPEN, "Show in folder", Look::Main, true, "", 34.0, 150.0).clicked() { show = Some(x.path.clone()); } if sized(ui, &p, "", "Done", Look::Plain, true, "", 34.0, 80.0).clicked() { keep = false; } });
            }
            Err(e) => {
                if title(ui, &p, "The export did not work") { keep = false; }
                let (h, d) = e.split_once('\n').unwrap_or((e, ""));
                ui.label(h);
                if !d.trim().is_empty() { egui::CollapsingHeader::new("Details").show(ui, |ui| egui::ScrollArea::vertical().max_height(160.0).show(ui, |ui| ui.add(egui::Label::new(RichText::new(d).monospace().size(11.0)).selectable(true)))); }
                ui.add_space(12.0);
                if sized(ui, &p, "", "Back", Look::Main, true, "", 34.0, 90.0).clicked() { keep = false; }
            }
        });
        if let Some(f) = show { crate::files::reveal(&f); }
        if c { a.dialog = Dialog::None; } else if keep { a.done = Some(r); } else if r.is_ok() { a.dialog = Dialog::None; }
        return;
    }
    let (s0, s1) = a.p.export_range(); let len = s1 - s0; let sound = a.p.has_sound();
    let mut set = a.set.export.clone(); let was = set.clone();
    let mut name = a.dlg.name.clone().unwrap_or_else(|| safety::file_stem(&a.p.name));
    // The chosen one, the project's own, that for videos; none if nothing can be written anywhere.
    let dir = a.dlg.dir.clone().filter(|d| d.is_dir()).or_else(|| a.path.as_ref().and_then(|p| p.parent().map(|p| p.to_owned())).filter(|d| safety::takes_files(d))).or_else(safety::videos_dir).unwrap_or_default();
    let mut pick = false;
    let c = modal(p, ui, "export", 540.0, true, |ui| {
        if title(ui, &p, "Export") { close = true; }
        egui::ScrollArea::vertical().max_height(ui.available_height() - 60.0).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 6.0;
            section(ui, &p, "Name and folder");
            ui.horizontal(|ui| {
                let e = ui.add_sized(vec2(250.0, 31.0), egui::TextEdit::singleline(&mut name).char_limit(100).margin(vec2(9.0, 6.0)).align(Align2::LEFT_CENTER)); if e.changed() { a.dlg.name = Some(name.clone()); }
                ui.label(RichText::new(format!(".{}", set.format.ext())).color(p.dim()));
                let d = if dir.as_os_str().is_empty() { "Choose a folder".to_owned() } else { dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| dir.display().to_string()) };
                let d: String = if d.chars().count() > 20 { d.chars().take(19).chain(['…']).collect() } else { d };
                if sized(ui, &p, i::FOLDER, &d, Look::Plain, true, &if dir.as_os_str().is_empty() { "Where the video is saved".to_owned() } else { format!("Saved in {}. Click to change.", dir.display()) }, 31.0, 0.0).clicked() { pick = true; }
            });
            section(ui, &p, "Format");
            let f: Vec<(Format, &str)> = Format::SHOWN.iter().map(|f| (*f, f.label())).collect();
            // Both kinds of MP4 are one file type; which one it was is still known on coming back.
            if set.format.is_mp4() { a.dlg.hevc = set.format == Format::Mp4Hevc; }
            let mp4 = |hevc| if hevc { Format::Mp4Hevc } else { Format::Mp4H264 };
            if let Some(f) = segments(ui, &p, if set.format.is_mp4() { Format::Mp4H264 } else { set.format }, &f, true) { set.format = if f.is_mp4() { mp4(a.dlg.hevc) } else { f }; }
            hint(ui, &p, set.format.hint());
            if set.format.is_mp4() {
                section(ui, &p, "Compression");
                if let Some(f) = segments(ui, &p, set.format, &[(Format::Mp4H264, "H.264"), (Format::Mp4Hevc, "H.265")], true) { set.format = f; }
                hint(ui, &p, set.format.codec_hint());
            }
            if set.format.has_video() {
                let gif = set.format == Format::Gif;
                if !gif {
                    section(ui, &p, "Size");
                    if let Some(x) = segments(ui, &p, set.short_edge, &SHORT_EDGES, true) { set.short_edge = x; }
                    section(ui, &p, "Frames per second");
                    let f: Vec<(u32, String)> = FPS.iter().map(|f| (*f, f.to_string())).collect(); let f: Vec<(u32, &str)> = f.iter().map(|x| (x.0, x.1.as_str())).collect();
                    if let Some(x) = segments(ui, &p, set.fps, &f, true) { set.fps = x; }
                    // More than the footage has only makes the export slower.
                    let top = a.p.clips.iter().filter_map(|c| a.p.clip_media(c)).filter(|m| m.kind == MediaKind::Video).map(|m| m.fps).fold(0.0, f64::max);
                    if top > 0.0 && set.fps as f64 > top + 1.0 { hint(ui, &p, &format!("Your footage has {} frames per second. More than that takes longer and looks the same.", (top * 100.0).round() / 100.0)); }
                    section(ui, &p, "Quality");
                    if let Some(x) = segments(ui, &p, set.quality, &[(Quality::Fast, "Fast"), (Quality::Balanced, "Balanced"), (Quality::Best, "Best")], true) { set.quality = x; }
                    hint(ui, &p, set.quality.hint(set.format));
                }
                rule(ui, &p);
                if set.format.is_mp4() && toggle(ui, &p, set.hardware, "Use the graphics card to encode", "Much faster when the card supports it; Kutforge checks by itself") { set.hardware = !set.hardware; }
            } else { rule(ui, &p); }
            if set.format.has_audio() && sound && toggle(ui, &p, set.normalize, "Bring loudness to -14 LUFS", "The level YouTube, Spotify and others play at") { set.normalize = !set.normalize; }
            if toggle(ui, &p, set.gentle, "Leave some of the computer free", "Slower, but other programs stay quick") { set.gentle = !set.gentle; }
            ui.add_space(4.0);
        });
        rule(ui, &p);
        let (w, h, fps) = set.frame(&a.p.aspect);
        let too = if len <= 0.0 { Some("Put something on the timeline first.") } else if len > MAX_SECONDS { Some("The timeline is longer than the 7 hours Kutforge can export.") } else if set.format == Format::Gif && len > MAX_GIF_SECONDS { Some("A GIF can be at most 60 seconds. Mark a shorter part with I and O.") } else if !set.format.has_video() && !sound { Some("There is no sound on the timeline.") } else if a.p.clips.iter().any(|c| c.media_id().is_some_and(|m| a.missing.contains(m))) { Some("Some media files are missing. Find them first.") } else if name.trim().is_empty() { Some("Give the file a name.") } else { None };
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.set_width(ui.available_width() - 150.0);
                match too { Some(t) => { ui.label(RichText::new(t).color(p.danger())); } None => {
                    let size = if set.format.has_video() { format!("{w} × {h}, {fps} fps · ") } else { String::new() };
                    ui.label(RichText::new(format!("{size}{}", time(len))).font(bold(13.0)));
                    hint(ui, &p, &format!("Up to about {}{}{}", bytes(set.estimate_bytes(len, &a.p.aspect, sound && set.format.has_audio())), if a.p.range.is_some() { " · only the marked range" } else { "" }, if !sound && set.format.has_audio() { " · no sound on the timeline" } else { "" }));
                } }
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| if sized(ui, &p, i::EXPORT, "Export", Look::Main, too.is_none(), "", 38.0, 128.0).clicked() { go = Some(()); });
        });
    });
    if set != was { a.set.export = set.clone(); a.save_settings(); }
    // Nowhere to put it yet: that is asked for first.
    if dir.as_os_str().is_empty() && go.take().is_some() { pick = true; a.say("Choose a folder for the video first.", false); }
    if pick { if let Some(d) = rfd::FileDialog::new().set_parent(frame).set_title("Save the video in").set_directory(&dir).pick_folder() { a.dlg.dir = Some(d); } }
    if go.is_some() {
        // Never silently over an earlier export.
        let stem = safety::file_stem(&name); let ext = set.format.ext();
        let out = (1..1000).map(|n| dir.join(if n == 1 { format!("{stem}.{ext}") } else { format!("{stem} ({n}).{ext}") })).find(|f| !f.exists());
        if let Some(f) = out { a.start_export(f); }
    }
    if c || close { a.dialog = Dialog::None; }
}

/// Settings and Theme are the same window with something else in it.
fn settings(a: &mut App, ui: &mut Ui, frame: &mut eframe::Frame, theme: bool) {
    let p = a.pal; let mut close = false;
    let mut b = std::mem::take(&mut a.dlg);
    let ctx = ui.ctx().clone();
    let max = ctx.content_rect().height() - 60.0;
    let r = at_once(egui::Id::unique("settings")).backdrop_color(Color32::from_black_alpha(110)).frame(egui::Frame::new().fill(p.panel).corner_radius(16).stroke(Stroke::new(1.0, p.line())).inner_margin(egui::Margin::same(22))).show(&ctx, |ui| {
        ui.set_width(500.0); ui.set_max_height(max);
        if title(ui, &p, if theme { "Theme" } else { "Settings" }) { close = true; }
        ui.add_space(2.0);
        if !theme { if let Some(t) = segments(ui, &p, b.tab, &[(Tab::Backups, "Backups"), (Tab::Playback, "Playback"), (Tab::Discord, "Discord")], true) { b.tab = t; } ui.add_space(4.0); }
        egui::ScrollArea::vertical().id_salt((theme, b.tab as u8)).max_height(ui.available_height()).min_scrolled_height(452.0).show(ui, |ui| { ui.set_min_height(if theme { 410.0 } else { 451.0 }); match b.tab {
            _ if theme => appearance(a, ui, &mut b), Tab::Playback => playback(a, ui), Tab::Backups => crate::backup::settings(a, ui, frame),
            Tab::Discord => {
                let on = a.set.discord_presence_enabled;
                if toggle(ui, &p, on, "Show “Editing a video” on Discord", if !on { "Never sends project or file names" } else if a.discord.linked.load(Ordering::Relaxed) { "Connected to Discord" } else { "Waiting for the Discord app…" }) { a.set.discord_presence_enabled = !on; a.save_settings(); }
                if on { hint(ui, &p, "Discord shows how long Kutforge has been open."); }
            }
        } });
    });
    let t = std::mem::take(&mut a.dlg.title); if !t.is_empty() { b.title = t; }
    a.dlg = b;
    if (close || r.should_close()) && a.dialog == if theme { Dialog::Theme } else { Dialog::Settings } { a.dialog = Dialog::None; a.dlg.draft = None; }
}
fn appearance(a: &mut App, ui: &mut Ui, b: &mut State) {
    let p = a.pal;
    section(ui, &p, "Colours");
    let custom = a.set.custom_themes.clone(); let now = a.p.theme.clone();
    let all: Vec<(String, String, bool)> = THEMES.iter().map(|t| (t.0.to_owned(), t.1.to_owned(), false)).chain(custom.iter().map(|t| (t.id.clone(), t.name.clone(), true))).collect();
    let w = (ui.available_width() - 16.0) / 3.0;
    let mut act: Option<(u8, String)> = None;
    for row in all.chunks(3) { ui.horizontal(|ui| for (k, l, mine) in row {
        let q = resolve(k, &custom); let on = now == *k;
        let (r, resp) = ui.allocate_exact_size(vec2(w, 58.0), Sense::click());
        ui.painter().rect(r, 10, q.panel, Stroke::new(if on { 2.5 } else { 1.0 }, if on { p.accent } else { p.line() }), StrokeKind::Inside);
        ui.painter().rect_filled(Rect::from_min_size(r.min + vec2(10.0, 9.0), vec2(26.0, 14.0)), 4, q.panel2); ui.painter().rect_filled(Rect::from_min_size(r.min + vec2(40.0, 9.0), vec2(26.0, 14.0)), 4, q.accent);
        let g = ui.painter().layout_no_wrap(l.chars().take(16).collect(), bold(12.5), q.text); ui.painter().galley(pos2(r.left() + 10.0, r.bottom() - 25.0), g, q.text);
        if a.set.default_theme == *k { ui.painter().text(r.right_top() + vec2(-10.0, 15.0), Align2::RIGHT_CENTER, egui_phosphor::fill::STAR, egui::FontId::new(13.0, fill_icons()), q.brand); }
        resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, on, l));
        resp.context_menu(|ui| { if ui.button("Use for new projects").clicked() { act = Some((1, k.clone())); ui.close(); } if *mine { if ui.button("Edit…").clicked() { act = Some((2, k.clone())); ui.close(); } if ui.button("Delete").clicked() { act = Some((3, k.clone())); ui.close(); } } });
        if resp.tip(if *mine { "Click to use. Right-click to edit, delete or make it the default." } else { "Click to use. Right-click to make it the default for new projects." }).on_hover_cursor(CursorIcon::PointingHand).clicked() { act = Some((0, k.clone())); }
    }); }
    if let Some((k, id)) = act { match k {
        0 => a.use_theme(&id), 1 => { a.set.default_theme = id; a.save_settings(); } 2 => b.draft = custom.into_iter().find(|t| t.id == id),
        _ => { a.set.custom_themes.retain(|t| t.id != id); if a.set.default_theme == id { a.set.default_theme = "cream".into(); } if now == id { a.use_theme("cream"); } a.save_settings(); }
    } }
    if let Some(d) = &mut b.draft {
        ui.add_space(4.0);
        let mut done = 0;
        egui::Frame::new().fill(mix(p.panel, p.text, 0.045)).corner_radius(10).inner_margin(egui::Margin::same(12)).show(ui, |ui| {
            ui.horizontal(|ui| { ui.add_sized(vec2(210.0, 29.0), egui::TextEdit::singleline(&mut d.name).char_limit(60).hint_text("Name").margin(vec2(8.0, 6.0))); if let Some(v) = segments(ui, &p, d.base == "dark", &[(false, "Light"), (true, "Dark")], false) { d.base = if v { "dark" } else { "light" }.into(); } });
            ui.horizontal(|ui| { ui.spacing_mut().item_spacing.x = 5.0; for h in [0, 24, 45, 80, 140, 170, 195, 216, 245, 268, 310, 340] { let (r, resp) = ui.allocate_exact_size(vec2(27.0, 27.0), Sense::click()); ui.painter().circle(r.center(), 11.5, hsl(h as f64, 46.0, 48.0), Stroke::new(2.5, if (d.hue - h as f64).abs() < 1.0 { p.text } else { Color32::TRANSPARENT })); if resp.clicked() { d.hue = h as f64; } } });
            let w = ui.available_width(); if let Some(v) = slider(ui, &p, ui.scope_id().with("hue"), w, d.hue, 0.0, 359.0, 0.0, false, true).value { d.hue = v; }
            let q = derive(d.hue, d.base == "dark"); let (r, _) = ui.allocate_exact_size(vec2(w, 40.0), Sense::hover()); ui.painter().rect_filled(r, 8, q.panel); ui.painter().rect_filled(Rect::from_min_size(r.min, vec2(90.0, 40.0)), CornerRadius { nw: 8, sw: 8, ..Default::default() }, q.panel2); ui.painter().text(r.min + vec2(104.0, 20.0), Align2::LEFT_CENTER, "How it will look", font(13.0), q.text); let bt = Rect::from_min_size(pos2(r.right() - 92.0, r.top() + 7.0), vec2(82.0, 26.0)); ui.painter().rect_filled(bt, 7, q.accent); ui.painter().text(bt.center(), Align2::CENTER_CENTER, "Button", bold(12.5), q.accent_text);
            ui.horizontal(|ui| { if button(ui, &p, "", "Save theme", Look::Main, true, "").clicked() { done = 1; } if button(ui, &p, "", "Cancel", Look::Plain, true, "").clicked() { done = 2; } });
        });
        if done == 1 { let d = b.draft.take().unwrap(); let id = d.id.clone(); if let Some(x) = a.set.custom_themes.iter_mut().find(|t| t.id == id) { *x = d; } else { a.set.custom_themes.push(d); } a.set.sanitize(); a.save_settings(); a.use_theme(&id); } else if done == 2 { b.draft = None; }
    } else if a.set.custom_themes.len() < 30 && button(ui, &p, i::PLUS, "Make your own theme", Look::Plain, true, "").clicked() { b.draft = Some(CustomTheme { id: new_id(), name: "My theme".into(), hue: 216.0, base: "dark".into() }); }
    ui.add_space(4.0);
    if toggle(ui, &p, a.set.track_color_tint, "Colour each track", "") { a.set.track_color_tint = !a.set.track_color_tint; a.save_settings(); }
    section(ui, &p, "App icon colour");
    ui.horizontal(|ui| {
        if let Some(t) = &a.icon_tex { ui.add(egui::Image::new(t).fit_to_exact_size(vec2(58.0, 58.0))); }
        ui.vertical(|ui| {
            let mut t = a.set.app_icon_tint.clone(); let was = t.clone();
            ui.horizontal(|ui| { ui.spacing_mut().item_spacing.x = 4.0; for (id, l, c) in crate::icon::choices() { let (r, resp) = ui.allocate_exact_size(vec2(25.0, 25.0), Sense::click()); ui.painter().circle(r.center(), 10.5, c, Stroke::new(2.5, if t.theme == id { p.text } else { Color32::TRANSPARENT })); if resp.tip(l).on_hover_cursor(CursorIcon::PointingHand).clicked() { t = kf_core::settings::IconTint { theme: id.into(), hue: 0, sat: 100 }; } } });
            for (l, v, lo, hi, z) in [("Shade", &mut t.hue, -180, 180, 0), ("Strength", &mut t.sat, 0, 150, 100)] { ui.horizontal(|ui| { ui.add_sized(vec2(58.0, 18.0), egui::Label::new(RichText::new(l).size(12.0)).halign(egui::Align::LEFT)); if let Some(x) = slider(ui, &p, ui.scope_id().with(l), 230.0, *v as f64, lo as f64, hi as f64, z as f64, false, true).value { *v = x.round() as i32; } }); }
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 5.0;
                if sized(ui, &p, i::DICE_FIVE, "Random", Look::Plain, true, "", 25.0, 0.0).clicked() { let b = new_id(); let n = b.bytes().fold(7u32, |a, c| a.wrapping_mul(31).wrapping_add(c as u32)); t.hue = (n % 361) as i32 - 180; t.sat = 80 + (n / 361 % 60) as i32; }
                if t != Default::default() && sized(ui, &p, "", "Back to red", Look::Quiet, true, "", 25.0, 0.0).clicked() { t = Default::default(); }
            });
            if t != was { a.set.app_icon_tint = t; a.set_icon(); a.save_settings(); }
        });
    });
}
fn playback(a: &mut App, ui: &mut Ui) {
    let p = a.pal;
    if toggle(ui, &p, a.set.preview_proxy, "Smooth preview copies", "Makes a small, quick-to-jump copy of long or 4K videos for the preview. Exports always use the original.") { a.set.preview_proxy = !a.set.preview_proxy; a.save_settings(); a.prev.release(); if !a.set.preview_proxy { a.jobs.stop_copies(); } }
    let stored = a.stored(); let (n, files) = stored.unwrap_or_default();
    ui.horizontal(|ui| {
        if let Some((k, v)) = a.jobs.building() { hint(ui, &p, &format!("Preparing {k} video{}… {:.0}%", if k == 1 { "" } else { "s" }, v * 100.0)); a.ctx.request_repaint_after(std::time::Duration::from_millis(500)); } else { hint(ui, &p, &if stored.is_none() { "Looking…".to_owned() } else if n == 0 { "Nothing stored".to_owned() } else { format!("{files} cop{}, {} with waveforms and filmstrips", if files == 1 { "y" } else { "ies" }, bytes(n)) }); }
        // The preview lets go of the files first, then they are deleted.
        if n > 0 && ui.link("Delete them").clicked() { a.prev.release(); let j = a.jobs.clone(); std::thread::spawn(move || { std::thread::sleep(std::time::Duration::from_millis(400)); j.clear_copies(); }); }
    });
    rule(ui, &p);
    if toggle(ui, &p, a.set.hardware_decode, "Let the graphics card read videos", "Turn off if the preview shows broken pictures") { a.set.hardware_decode = !a.set.hardware_decode; a.prev.set_hw(a.set.hardware_decode); a.save_settings(); }
    rule(ui, &p);
    section(ui, &p, "This computer");
    hint(ui, &p, &format!("Graphics: {}{}", a.prev.comp.name, if a.prev.comp.software { " (no graphics card in use; the preview is drawn smaller to stay quick)" } else { "" }));
    hint(ui, &p, if a.player.has_device() { "Sound: ready" } else { "Sound: no speakers or headphones found" });
    ui.add_space(4.0);
    if button(ui, &p, i::CLIPBOARD_TEXT, "Copy a speed report", Look::Plain, true, "Puts figures about the last plays and exports on the clipboard: sizes and speeds, no names").clicked() { let r = a.playback_report(); a.ctx.copy_text(r); a.say("Copied. Paste it anywhere.", false); }
    hint(ui, &p, if a.ffmpeg.is_some() { "Export: ready" } else { "Export: ffmpeg is missing from Kutforge’s folder" });
}
fn shortcuts(a: &mut App, ui: &mut Ui) {
    let p = a.pal; let mut close = false;
    const L: [(&str, &[(&str, &str)]); 4] = [
        ("Playing", &[("Play or pause", "Space"), ("One frame", "← →"), ("One second", "Shift + ← →"), ("Five seconds", "Ctrl + ← →"), ("Previous or next cut", "↑ ↓"), ("Start or end", "Home  End")]),
        ("Cutting", &[("Split at the playhead", "S"), ("Delete", "Del"), ("Delete and close the gap", "Shift + Del"), ("Copy, cut, paste", "Ctrl + C  X  V"), ("Duplicate", "Ctrl + D"), ("Nudge a frame, a second", "Alt + ←,  Alt + Shift + ←"), ("Undo, redo", "Ctrl + Z,  Ctrl + Shift + Z")]),
        ("Timeline", &[("Select, blade, slip, slide", "V  B  Y  U"), ("Trim and move the rest along", "Shift + drag an edge"), ("Move the cut between two clips", if cfg!(windows) { "Alt + drag the edge" } else { "Alt or Ctrl + Shift + drag it" }), ("Ignore snapping", "Ctrl while dragging"), ("Snapping on or off", "N"), ("Marker", "M"), ("Range start, end, clear", "I  O  X"), ("Zoom", "+  -  or Ctrl + wheel"), ("Fit everything", "\\")]),
        ("Project", &[("New, open", "Ctrl + N,  Ctrl + O"), ("Save, save as", "Ctrl + S,  Ctrl + Shift + S"), ("Import media", "Ctrl + I"), ("Export", "Ctrl + E"), ("This list", "?")]),
    ];
    let c = modal(p, ui, "keys", 720.0, true, |ui| {
        if title(ui, &p, "Keyboard shortcuts") { close = true; }
        egui::ScrollArea::vertical().max_height(ui.available_height()).show(ui, |ui| { ui.spacing_mut().item_spacing.x = 30.0; ui.columns(2, |cols| for (n, (h, v)) in L.iter().enumerate() {
            let ui = &mut cols[n % 2]; ui.spacing_mut().item_spacing.x = 6.0; section(ui, &p, h);
            for (l, k) in *v { ui.horizontal(|ui| { ui.set_height(23.0); ui.label(RichText::new(*l).size(13.0)); ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| { ui.add_space(8.0); ui.label(RichText::new(*k).font(bold(12.5)).color(p.brand)); }); }); }
        }); });
    });
    if c || close { a.dialog = Dialog::None; }
}
