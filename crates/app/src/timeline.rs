//! The timeline: tools, tracks, clips, and everything done to them by hand.
use crate::app::*;
use crate::left::DragMedia;
use crate::theme::*;
use crate::widgets::*;
use eframe::egui::{self, pos2, vec2, Align2, Color32, CornerRadius, CursorIcon, Mesh, Pos2, Rect, Sense, Shape, Stroke, StrokeKind, Ui};
use egui_phosphor::regular as i;
use kf_core::ops::snap;
use kf_core::*;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;

const HEAD: f32 = 172.0;
const RULER: f32 = 27.0;
const VIDEO_H: f32 = 62.0;
const AUDIO_H: f32 = 50.0;
const GAP: f32 = 4.0;
/// Room between the window's edge and what is drawn, and before the first picture.
const EDGE: f32 = 10.0;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Act { Move, Left, Right, Roll, Slip, Slide, Keys(f64), Marquee, Playhead, RangeA, RangeB, Mark(usize) }
pub struct Drag { pub act: Act, id: String, other: String, from: Pos2, t0: f64, before: Arc<Project>, ids: HashSet<String>, snap: Vec<f64>, sel0: Vec<String>, moved: bool }
struct Film { tex: egui::TextureHandle, n: usize, cols: usize, rows: usize, times: Vec<f64>, w: f32, h: f32 }
pub struct State {
    pub zoom: f64, pub x: f64, y: f32, pub fit: bool, pub drag: Option<Drag>, line: Option<f64>, box_to: Option<Pos2>, width: f32,
    films: HashMap<PathBuf, (usize, Option<Film>)>, pub drop_at: Option<(Option<String>, f64)>, menu: Option<(String, f64)>, rename: Option<(String, String)>, first: bool,
    /// Still showing everything because nobody zoomed yet: keep it so.
    pub whole: bool,
}
impl State { /** Drops the filmstrips of all other files. */ pub fn keep_only(&mut self, keep: &HashSet<PathBuf>) { self.films.retain(|p, _| keep.contains(p)); } }
impl Default for State { fn default() -> Self { State { zoom: 50.0, x: 0.0, y: 0.0, fit: true, drag: None, line: None, box_to: None, width: 900.0, films: HashMap::new(), drop_at: None, menu: None, rename: None, first: true, whole: true } } }
impl State {
    /// The last moment in view.
    pub fn seen(&self) -> f64 { self.x + self.width as f64 / self.zoom }
    /// Zooms around a moment that stays where it is on screen.
    pub fn zoom_by(&mut self, k: f64, t: f64) { self.whole = false; let sx = (t - self.x) * self.zoom; let inside = (0.0..self.width as f64).contains(&sx); self.zoom = (self.zoom * k).clamp(0.02, 1200.0); if inside { self.x = (t - sx / self.zoom).max(0.0); } else { self.x = (t - self.width as f64 / 2.0 / self.zoom).max(0.0); } }
}
fn height(t: &Track) -> f32 { if t.kind == TrackKind::Video { VIDEO_H } else { AUDIO_H } }

pub fn show(a: &mut App, ui: &mut Ui, _frame: &mut eframe::Frame) {
    let p = a.pal;
    let want: f32 = 46.0 + RULER + a.p.tracks.iter().map(|t| height(t) + GAP).sum::<f32>() + 14.0;
    egui::Panel::bottom("timeline").resizable(true).default_size(want.clamp(250.0, 352.0)).size_range(170.0..=(ui.ctx().content_rect().height() * 0.46).clamp(200.0, 640.0)).frame(egui::Frame::new().fill(p.panel)).show(ui, |ui| {
        let all = ui.max_rect();
        ui.expand_to_include_rect(all); // or the panel shrinks to its contents
        ui.painter().hline(all.x_range(), all.top(), Stroke::new(1.0, p.line()));
        let bar = Rect::from_min_size(all.min + vec2(0.0, 1.0), vec2(all.width(), 45.0));
        tools(a, ui, bar);
        let body = Rect::from_min_max(pos2(all.left(), bar.bottom()), all.max);
        let meters = Rect::from_min_max(pos2(body.right() - 40.0, body.top() + RULER), body.max);
        let lanes = Rect::from_min_max(pos2(body.left() + HEAD + EDGE, body.top() + RULER), pos2(meters.left(), body.bottom()));
        let ruler = Rect::from_min_max(pos2(lanes.left(), body.top()), pos2(lanes.right(), lanes.top()));
        let heads = Rect::from_min_max(pos2(body.left(), lanes.top()), pos2(body.left() + HEAD, body.bottom()));
        a.tl.width = lanes.width();
        if a.tl.fit { a.tl.fit = false; a.tl.whole = true; let d = a.p.duration(); if d > 0.0 { a.tl.zoom = ((lanes.width() as f64 - 40.0) / d).clamp(0.02, if a.tl.first { 60.0 } else { 300.0 }); a.tl.x = 0.0; } a.tl.first = false; }
        scroll(a, ui, body, lanes);
        ui.painter().rect_filled(Rect::from_min_max(body.min, pos2(body.right(), lanes.top())), 0, mix(p.panel, p.panel2, 0.62));
        ui.painter().hline(body.x_range(), lanes.top() - 0.5, Stroke::new(1.0, p.line()));
        draw_ruler(a, ui, ruler);
        draw_heads(a, ui, heads, Rect::from_min_max(body.min, pos2(heads.right(), ruler.bottom() - 1.0)));
        draw_lanes(a, ui, lanes, ruler);
        draw_meters(a, ui, meters);
    });
}

fn tools(a: &mut App, ui: &mut Ui, bar: Rect) {
    let p = a.pal;
    let mut ui = ui.new_child(egui::UiBuilder::new().max_rect(bar.shrink2(vec2(EDGE, 0.0))).layout(egui::Layout::left_to_right(egui::Align::Center)));
    let ui = &mut ui;
    ui.spacing_mut().item_spacing.x = 3.0;
    for (t, ic, tip) in [(Tool::Select, i::CURSOR, "Select and move (V)"), (Tool::Blade, i::KNIFE, "Blade: click a clip to cut it (B)"), (Tool::Slip, i::ARROWS_HORIZONTAL, "Slip: drag a clip to show another part of its video (Y)"), (Tool::Slide, i::ARROWS_LEFT_RIGHT, "Slide: drag a clip between its neighbours, which adjust (U)")] {
        if button(ui, &p, ic, "", if a.tool == t { Look::On } else { Look::Quiet }, true, tip).clicked() { a.tool = t; }
    }
    let sep = |ui: &mut Ui| { ui.add_space(5.0); let (r, _) = ui.allocate_exact_size(vec2(1.0, 20.0), Sense::hover()); ui.painter().rect_filled(r, 0, p.line()); ui.add_space(5.0); };
    sep(ui);
    let has = !a.sel.is_empty(); let wide = bar.width() > 1080.0; let l = |s: &'static str| if wide { s } else { "" };
    if button(ui, &p, i::SCISSORS, l("Split"), Look::Quiet, !a.p.clips.is_empty(), "Cut at the playhead (S)").clicked() { a.split(); }
    if button(ui, &p, i::TRASH, l("Delete"), Look::Quiet, has, "Delete the selected clips (Del)").clicked() { a.delete(false); }
    if button(ui, &p, i::ARROW_LINE_LEFT, l("Delete and close gap"), Look::Quiet, has, "Delete and move later clips up (Shift+Del)").clicked() { a.delete(true); }
    sep(ui);
    if button(ui, &p, i::BOOKMARK_SIMPLE, "", Look::Quiet, true, "Marker at the playhead, again to remove it (M)").clicked() { a.add_marker(); }
    if button(ui, &p, i::MAGNET, "", if a.set.snapping { Look::On } else { Look::Quiet }, true, "Snap to edges, markers and the playhead (N). Hold Ctrl to ignore it once.").clicked() { a.set.snapping = !a.set.snapping; a.save_settings(); }
    if a.sel.len() > 1 { ui.add_space(8.0); ui.label(egui::RichText::new(format!("{} clips selected", a.sel.len())).size(12.5).color(p.dim())); }
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        ui.spacing_mut().item_spacing.x = 3.0;
        if button(ui, &p, i::ARROWS_OUT_LINE_HORIZONTAL, "", Look::Quiet, true, "Fit the whole timeline (\\)").clicked() { a.tl.fit = true; }
        if button(ui, &p, i::MAGNIFYING_GLASS_PLUS, "", Look::Quiet, true, "Zoom in (+ or Ctrl+wheel)").clicked() { let t = a.t; a.tl.zoom_by(1.4, t); }
        let o = slider(ui, &p, ui.scope_id().with("zoom"), 96.0, a.tl.zoom, 0.5, 1200.0, 0.5, true, true);
        if let Some(z) = o.value { let (k, t) = (z / a.tl.zoom, a.t); a.tl.zoom_by(k, t); }
        if button(ui, &p, i::MAGNIFYING_GLASS_MINUS, "", Look::Quiet, true, "Zoom out (-)").clicked() { let t = a.t; a.tl.zoom_by(1.0 / 1.4, t); }
    });
}

fn scroll(a: &mut App, ui: &mut Ui, body: Rect, lanes: Rect) {
    let total: f32 = a.p.tracks.iter().map(|t| height(t) + GAP).sum::<f32>() + 44.0;
    let end = a.p.duration();
    // (Not through a window or a list that lies over it.)
    if let Some(q) = ui.input(|i| i.pointer.hover_pos()).filter(|q| body.contains(*q) && ui.ctx().layer_id_at(*q).is_none_or(|l| l == ui.layer_id())) {
        let (d, z, m) = ui.input(|i| (i.smooth_scroll_delta(), i.zoom_delta(), i.modifiers));
        if z != 1.0 { let t = a.tl.x + ((q.x - lanes.left()).max(0.0) as f64) / a.tl.zoom; a.tl.zoom_by(z as f64, t); }
        else if d != egui::Vec2::ZERO {
            let sideways = m.shift || q.y < lanes.top();
            let dx = d.x + if sideways && d.x == 0.0 { d.y } else { 0.0 };
            a.tl.x -= dx as f64 / a.tl.zoom;
            if !sideways { a.tl.y -= d.y; }
        }
        if ui.input(|i| i.pointer.middle_down()) { let d = ui.input(|i| i.pointer.delta()); a.tl.x -= d.x as f64 / a.tl.zoom; a.tl.y -= d.y; }
    }
    let view = lanes.width() as f64 / a.tl.zoom;
    // Playing or stepping carries the view along.
    let moving = a.player.playing();
    // (Once the end is in sight there is nothing more to come.)
    if moving && a.tl.drag.is_none() && (a.t < a.tl.x || a.t >= a.tl.x + view * 0.96 && end > a.tl.x + view) { a.tl.x = a.t - view * 0.04; }
    a.tl.x = a.tl.x.clamp(0.0, (end + view * 0.6 - view).max(0.0).max(if end * a.tl.zoom < lanes.width() as f64 { 0.0 } else { end - view * 0.4 }));
    a.tl.y = a.tl.y.clamp(0.0, (total - lanes.height()).max(0.0));
}

fn draw_ruler(a: &mut App, ui: &mut Ui, r: Rect) {
    let p = a.pal; let pt = ui.painter().with_clip_rect(r);
    let z = a.tl.zoom; let x = |t: f64| r.left() + ((t - a.tl.x) * z) as f32;
    if let Some((s, e)) = a.p.range { let b = Rect::from_min_max(pos2(x(s), r.top()), pos2(x(e), r.bottom())); pt.rect_filled(b, 0, p.accent.gamma_multiply(0.28)); }
    let fps = a.set.export.fps as f64;
    let steps = [1.0 / fps, 5.0 / fps, 10.0 / fps, 0.5, 1.0, 2.0, 5.0, 10.0, 15.0, 30.0, 60.0, 120.0, 300.0, 600.0, 900.0, 1800.0, 3600.0, 7200.0];
    let step = steps.iter().copied().find(|s| s * z >= 74.0).unwrap_or(7200.0);
    let minor = steps.iter().copied().rev().find(|s| *s < step && s * z >= 7.0 && (step / s - (step / s).round()).abs() < 1e-6).unwrap_or(step);
    let last = a.tl.x + r.width() as f64 / z;
    let mut n = (a.tl.x / minor).floor() as i64;
    while (n as f64) * minor <= last { let q = snap_px(x(n as f64 * minor), ui); let major = ((n as f64 * minor / step) - (n as f64 * minor / step).round()).abs() < 1e-6; pt.vline(q, (r.bottom() - if major { 9.0 } else { 4.0 })..=r.bottom(), Stroke::new(1.0, if major { p.ink(0.5) } else { p.ink(0.25) })); if major { let t = n as f64 * minor; pt.text(pos2(q + 9.0, r.top() + 11.0), Align2::LEFT_CENTER, if step < 0.99 { time_fine(t) } else { time(t) }, font(11.0), p.dim()); } n += 1; }
    if let Some((s, e)) = a.p.range { for (q, l) in [(s, true), (e, false)] { let q = x(q); let w = if l { 6.0 } else { -6.0 }; pt.add(Shape::convex_polygon(vec![pos2(q, r.top() + 2.0), pos2(q + w, r.top() + 2.0), pos2(q + w * 0.5, r.center().y), pos2(q + w, r.bottom() - 2.0), pos2(q, r.bottom() - 2.0)], p.accent, Stroke::NONE)); } }
    for m in &a.p.markers { let q = x(m.t); pt.add(Shape::convex_polygon(vec![pos2(q - 5.0, r.bottom() - 13.0), pos2(q + 5.0, r.bottom() - 13.0), pos2(q + 5.0, r.bottom() - 6.0), pos2(q, r.bottom() - 1.0), pos2(q - 5.0, r.bottom() - 6.0)], Color32::from_rgb(66, 153, 225), Stroke::new(1.0, p.panel))); if !m.label.is_empty() { pt.text(pos2(q + 8.0, r.bottom() - 8.0), Align2::LEFT_CENTER, &m.label, bold(11.0), p.text); } }
}
/// A menu with something to type or to drag in it: only a click elsewhere, or one of its
/// buttons, closes it.
fn lasting_menu(r: &egui::Response, f: impl FnOnce(&mut Ui)) { egui::Popup::context_menu(r).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside).show(f); }
fn snap_px(x: f32, ui: &Ui) -> f32 { let k = ui.ctx().pixels_per_point(); (x * k).round() / k + 0.5 / k }

fn draw_heads(a: &mut App, ui: &mut Ui, r: Rect, corner: Rect) {
    let p = a.pal;
    {
        let mut u = ui.new_child(egui::UiBuilder::new().max_rect(corner.shrink2(vec2(EDGE, 1.0))).layout(egui::Layout::left_to_right(egui::Align::Center)));
        u.spacing_mut().item_spacing.x = 4.0;
        for (k, l, tip) in [(TrackKind::Video, "Video", "Add a video track on top"), (TrackKind::Audio, "Audio", "Add an audio track")] { if sized(&mut u, &p, i::PLUS, l, Look::Quiet, true, tip, 22.0, 74.0).clicked() { a.try_edit(|p| p.add_track(k)); } }
    }
    let mut ui = ui.new_child(egui::UiBuilder::new().max_rect(r)); ui.set_clip_rect(r.intersect(ui.clip_rect()));
    let ui = &mut ui;
    let tracks = a.p.tracks.clone(); let mut y = r.top() - a.tl.y + GAP;
    let mut act: Option<(u8, String)> = None;
    for (n, t) in tracks.iter().enumerate() {
        let h = height(t); let b = Rect::from_min_size(pos2(r.left() + EDGE, y), vec2(HEAD - EDGE, h)); y += h + GAP;
        if b.bottom() < r.top() || b.top() > r.bottom() { continue; }
        let tint = track_tint(&p, n);
        ui.painter().rect_filled(b, 9, if a.set.track_color_tint { mix(p.panel, tint, if p.dark { 0.3 } else { 0.24 }) } else { mix(p.panel, p.text, 0.06) });
        let bg = ui.interact(b, ui.scope_id().with(("hd", &t.id)), Sense::click());
        lasting_menu(&bg, |ui| {
            if ui.button("Rename…").clicked() { a.tl.rename = Some((t.id.clone(), t.name.clone())); ui.close(); }
            if ui.button("Move up").clicked() { act = Some((1, t.id.clone())); ui.close(); }
            if ui.button("Move down").clicked() { act = Some((2, t.id.clone())); ui.close(); }
            if ui.button("Close all gaps").clicked() { act = Some((3, t.id.clone())); ui.close(); }
            if ui.button("Select all its clips").clicked() { act = Some((8, t.id.clone())); ui.close(); }
            ui.separator();
            let mut v = t.volume * 100.0;
            ui.horizontal(|ui| { ui.label("Track volume"); if ui.add(number(&mut v).range(0.0..=200.0).suffix("%")).changed() { let id = t.id.clone(); a.edit(Some("trackvol"), |p| p.track_mut(&id).unwrap().volume = v / 100.0); } });
            let mut d = t.duck; ui.visuals_mut().widgets.inactive.bg_stroke = Stroke::new(1.0, p.ink(0.45)); if ui.checkbox(&mut d, "Quieter while others speak").tip("Lowers this track by itself whenever another track has sound: for music under a voice").changed() { act = Some((9, t.id.clone())); }
            ui.separator();
            if ui.button("Delete track").clicked() { act = Some((4, t.id.clone())); ui.close(); }
        });
        // Name.
        let nr = Rect::from_min_size(b.min + vec2(11.0, 5.0), vec2(HEAD - EDGE - 22.0, 20.0));
        if a.tl.rename.as_ref().is_some_and(|x| x.0 == t.id) {
            let mut s = a.tl.rename.as_ref().unwrap().1.clone();
            let e = ui.put(nr, egui::TextEdit::singleline(&mut s).char_limit(60)); if !e.has_focus() && !e.lost_focus() { e.request_focus(); }
            a.tl.rename = Some((t.id.clone(), s.clone()));
            if e.lost_focus() { a.tl.rename = None; if !s.trim().is_empty() { let id = t.id.clone(); a.edit(None, |p| p.track_mut(&id).unwrap().name = s); } }
        } else {
            let mut j = egui::text::LayoutJob::simple(t.name.clone(), bold(12.5), if t.hidden || t.muted { p.dim() } else { p.text }, nr.width() - if t.duck || t.volume != 1.0 { 40.0 } else { 0.0 }); j.wrap.max_rows = 1; j.wrap.break_anywhere = true;
            let g = ui.painter().layout_job(j); ui.painter().galley(nr.min + vec2(0.0, 1.0), g, p.text);
            if t.volume != 1.0 { ui.painter().text(nr.right_center(), Align2::RIGHT_CENTER, format!("{:.0}%", t.volume * 100.0), font(11.0), p.dim()); } else if t.duck { ui.painter().text(nr.right_center(), Align2::RIGHT_CENTER, "ducks", font(11.0), p.brand); }
            if bg.double_clicked() { a.tl.rename = Some((t.id.clone(), t.name.clone())); }
        }
        // Switches.
        let by = b.bottom() - 25.0; let mut x = b.left() + 8.0;
        let video = t.kind == TrackKind::Video;
        let mut sw: Vec<(u8, &str, bool, &str)> = vec![(5, if t.muted { i::SPEAKER_SLASH } else { i::SPEAKER_HIGH }, t.muted, if t.muted { "Sound is off. Turn it on" } else { "Mute" }), (6, i::HEADPHONES, t.solo, "Solo: hear only this track")];
        if video { sw.push((7, if t.hidden { i::EYE_SLASH } else { i::EYE }, t.hidden, if t.hidden { "Hidden. Show it" } else { "Hide the picture" })); }
        sw.push((10, if t.locked { i::LOCK_SIMPLE } else { i::LOCK_SIMPLE_OPEN }, t.locked, if t.locked { "Locked. Unlock it" } else { "Lock against changes" }));
        for (k, ic, on, tip) in sw {
            let q = Rect::from_min_size(pos2(x, by), vec2(26.0, 22.0)); x += 28.0;
            let resp = ui.interact(q, ui.scope_id().with(("sw", k, &t.id)), Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
            if on { ui.painter().rect_filled(q, 11, p.accent); } else if resp.hovered() { ui.painter().rect_filled(q, 11, p.ink(0.12)); }
            ui.painter().text(q.center(), Align2::CENTER_CENTER, ic, font(14.0), if on { p.accent_text } else { p.dim() });
            resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, on, format!("{tip}, {}", t.name)));
            if resp.tip(tip).clicked() { act = Some((k, t.id.clone())); }
        }
    }
    if let Some((k, id)) = act { match k {
        1 | 2 => a.edit(None, |p| p.shift_track(&id, k == 1)), 3 => a.edit(None, |p| p.close_gaps(&id)), 4 => { a.try_edit(|p| p.remove_track(&id)); }
        8 => a.sel = a.p.track_clips(&id).iter().map(|c| c.id.clone()).collect(),
        _ => a.edit(None, |p| { let t = p.track_mut(&id).unwrap(); let b = match k { 5 => &mut t.muted, 6 => &mut t.solo, 7 => &mut t.hidden, 9 => &mut t.duck, _ => &mut t.locked }; *b = !*b; }),
    } }
}

fn draw_meters(a: &App, ui: &Ui, r: Rect) {
    let p = a.pal; let pt = ui.painter();
    let b = Rect::from_min_max(r.min + vec2(13.0, GAP), r.max - vec2(EDGE, EDGE));
    let y = |v: f32| { let d = 20.0 * v.max(1e-4).log10(); b.bottom() - ((d + 54.0) / 54.0).clamp(0.0, 1.0) * b.height() };
    for c in 0..2 {
        let x = b.left() + c as f32 * 9.0; let w = 7.0;
        pt.rect_filled(Rect::from_min_max(pos2(x, b.top()), pos2(x + w, b.bottom())), 3, mix(p.panel, p.text, 0.1));
        let v = a.meter[c]; let top = y(v);
        for (lo, hi, col) in [(0.0, 0.25, Color32::from_rgb(76, 160, 92)), (0.25, 0.7, Color32::from_rgb(214, 172, 62)), (0.7, 1.1, Color32::from_rgb(206, 74, 58))] { let (q0, q1) = (if lo == 0.0 { b.bottom() } else { y(lo) }, y(hi)); if top < q0 { pt.rect_filled(Rect::from_min_max(pos2(x, top.max(q1)), pos2(x + w, q0)), 0, col); } }
        if a.meter_hold[c].0 > 0.002 { pt.hline(x..=x + w, y(a.meter_hold[c].0), Stroke::new(1.5, p.text)); }
    }
}

/// The filmstrip of a file as one texture.
fn film<'a>(a: &'a mut App, m: &Media) -> Option<&'a Film> {
    let s = a.jobs.strip(m)?;
    let n = s.frames.len();
    if n > 0 && a.tl.films.get(&m.path).is_none_or(|f| f.0 != n) {
        let cols = (n as f32).sqrt().ceil() as usize; let rows = n.div_ceil(cols); let (w, h) = (s.w as usize, s.h as usize);
        let mut px = vec![Color32::TRANSPARENT; cols * w * rows * h];
        for (k, (_, f)) in s.frames.iter().enumerate() { let (cx, cy) = (k % cols * w, k / cols * h); for y in 0..h { for x in 0..w { let o = (y * w + x) * 4; px[(cy + y) * cols * w + cx + x] = Color32::from_rgba_premultiplied(f[o], f[o + 1], f[o + 2], f[o + 3]); } } }
        let tex = a.ctx.load_texture("film", egui::ColorImage::new([cols * w, rows * h], px), egui::TextureOptions::LINEAR);
        a.tl.films.insert(m.path.clone(), (n, Some(Film { tex, n, cols, rows, times: s.frames.iter().map(|f| f.0).collect(), w: s.w as f32, h: s.h as f32 })));
    }
    a.tl.films.get(&m.path).and_then(|f| f.1.as_ref())
}

struct Row { id: String, kind: TrackKind, y: f32, h: f32, n: usize, locked: bool }
fn rows(a: &App, top: f32) -> Vec<Row> { let mut y = top - a.tl.y + GAP; a.p.tracks.iter().enumerate().map(|(n, t)| { let r = Row { id: t.id.clone(), kind: t.kind, y, h: height(t), n, locked: t.locked }; y += r.h + GAP; r }).collect() }

fn draw_lanes(a: &mut App, ui: &mut Ui, r: Rect, ruler: Rect) {
    let p = a.pal;
    let resp = ui.interact(r, ui.scope_id().with("lanes"), Sense::click_and_drag());
    let rr = ui.interact(ruler, ui.scope_id().with("ruler"), Sense::click_and_drag());
    input(a, ui, r, ruler, &resp, &rr);
    let pt = ui.painter().with_clip_rect(r);
    let z = a.tl.zoom; let x0 = a.tl.x; let x = |t: f64| r.left() + ((t - x0) * z) as f32;
    let (t0, t1) = (x0 - 1.0 / z, x0 + (r.width() as f64 + 1.0) / z);
    let rws = rows(a, r.top());
    let ptr = ui.input(|i| i.pointer.hover_pos()).filter(|q| r.contains(*q));
    if let Some((s, e)) = a.p.range { let (l, h) = (x(s), x(e)); let c = Color32::from_black_alpha(if p.dark { 70 } else { 22 }); pt.rect_filled(Rect::from_min_max(r.min, pos2(l.max(r.left()), r.bottom())), 0, c); pt.rect_filled(Rect::from_min_max(pos2(h.min(r.right()), r.top()), r.max), 0, c); }
    let proj = a.p.clone(); let held = a.tl.drag.as_ref().map(|d| d.act);
    let mut close: Option<(String, f64, f64)> = None;
    for w in &rws {
        let b = Rect::from_min_size(pos2(r.left(), w.y), vec2(r.width(), w.h));
        if b.bottom() < r.top() || b.top() > r.bottom() { continue; }
        pt.rect_filled(b, 7, if a.set.track_color_tint { mix(p.panel, track_tint(&p, w.n), 0.07) } else { mix(p.panel, p.text, 0.025) });
        // Gaps can be closed with one click.
        if held.is_none() && a.tool == Tool::Select && !w.locked { if let Some(q) = ptr.filter(|q| b.contains(*q)) { let t = x0 + ((q.x - r.left()) as f64) / z; if let Some((s, e)) = proj.gaps(&w.id).into_iter().find(|g| t >= g.0 && t < g.1) {
            let g = Rect::from_min_max(pos2(x(s), b.top()), pos2(x(e), b.bottom())).intersect(r);
            if g.width() > 26.0 { pt.rect_filled(g.shrink(2.0), 6, p.ink(0.05)); let c = Rect::from_center_size(pos2(g.center().x, g.center().y), vec2(if g.width() > 110.0 { 88.0 } else { 24.0 }, 22.0)); let k = ui.interact(c, ui.scope_id().with(("gap", &w.id)), Sense::click()).on_hover_cursor(CursorIcon::PointingHand); pt.rect(c, 7, if k.hovered() { p.accent } else { p.panel }, Stroke::new(1.0, p.line()), StrokeKind::Inside); let col = if k.hovered() { p.accent_text } else { p.text }; if g.width() > 110.0 { pt.text(c.center(), Align2::CENTER_CENTER, "Close gap", font(12.0), col); } else { pt.text(c.center(), Align2::CENTER_CENTER, i::X, font(12.0), col); } if k.tip("Move the later clips up").clicked() { close = Some((w.id.clone(), e, e - s)); } }
        } } }
        let tr = proj.track(&w.id).unwrap();
        for c in proj.clips.iter().filter(|c| c.track == w.id && c.end() > t0 && c.start < t1) { clip(a, ui, &pt, r, &proj, c, tr, w, &x, ptr); }
    }
    if let Some((t, e, d)) = close { a.edit(None, |p| p.remove_gap(&t, e, d)); }
    // Dropping media: show where it will land.
    let load = egui::DragAndDrop::payload::<DragMedia>(ui.ctx());
    let files = ui.input(|i| !i.raw.hovered_files.is_empty());
    a.tl.drop_at = None;
    if let Some(q) = ui.input(|i| i.pointer.hover_pos().or(i.pointer.latest_pos())).filter(|q| r.contains(*q) && (load.is_some() || files || ui.input(|i| !i.raw.dropped_files.is_empty()))) {
        let m = load.as_ref().and_then(|l| a.p.media(&l.0).cloned());
        let kind = m.as_ref().map(|m| if m.kind == MediaKind::Audio { TrackKind::Audio } else { TrackKind::Video });
        let t = (x0 + ((q.x - r.left()) as f64) / z).max(0.0);
        let row = rws.iter().find(|w| q.y >= w.y && q.y < w.y + w.h + GAP).filter(|w| kind.is_none_or(|k| k == w.kind)).or_else(|| rws.iter().filter(|w| Some(w.kind) == kind).min_by(|a, b| (a.y + a.h / 2.0 - q.y).abs().total_cmp(&(b.y + b.h / 2.0 - q.y).abs())));
        if let Some(w) = row {
            let d = m.as_ref().map_or(5.0, |m| a.p.clip_for_media(m, &w.id, 0.0).duration);
            let free = !ui.input(|i| i.modifiers.command) && a.set.snapping;
            let s = if free { let pts = a.p.snap_points(&HashSet::new(), Some(a.t)); snap(t, &pts, 9.0 / z).unwrap_or(t) } else { t };
            let s = a.p.free_start(&w.id, s, d, None);
            let b = Rect::from_min_max(pos2(x(s), w.y + 1.0), pos2(x(s + d), w.y + w.h - 1.0));
            pt.rect(b, 7, p.accent.gamma_multiply(0.35), Stroke::new(2.0, p.accent), StrokeKind::Inside);
            if let Some(m) = &m { pt.with_clip_rect(b.intersect(r)).text(b.min + vec2(9.0, 13.0), Align2::LEFT_CENTER, &m.name, bold(12.0), p.text); }
            a.tl.drop_at = Some((m.is_some().then(|| w.id.clone()), s));
            if ui.input(|i| i.pointer.any_released()) { if let Some(m) = m { egui::DragAndDrop::clear_payload(ui.ctx()); let tid = w.id.clone(); a.place(&m.id, Some(&tid), Some(s)); a.tl.drop_at = None; } }
        }
    }
    if let (Some(d), Some(q)) = (a.tl.drag.as_ref().filter(|d| d.act == Act::Marquee), a.tl.box_to) { let b = Rect::from_two_pos(d.from, q); pt.rect(b, 3, p.accent.gamma_multiply(0.15), Stroke::new(1.0, p.accent), StrokeKind::Inside); }
    let all = ui.painter().with_clip_rect(Rect::from_min_max(ruler.min, r.max));
    for m in &a.p.markers { all.vline(x(m.t), r.y_range(), Stroke::new(1.0, Color32::from_rgb(66, 153, 225).gamma_multiply(0.5))); }
    if let Some(t) = a.tl.line { all.vline(snap_px(x(t), ui), r.y_range(), Stroke::new(1.5, Color32::from_rgb(255, 80, 160))); }
    if let (Tool::Blade, Some(q)) = (a.tool, ptr) { all.extend(Shape::dashed_line(&[pos2(q.x, r.top()), pos2(q.x, r.bottom())], Stroke::new(1.0, p.text), 4.0, 3.0)); }
    let px = snap_px(x(a.t), ui);
    all.vline(px, (ruler.top() + 8.0)..=r.bottom(), Stroke::new(3.0, p.panel.gamma_multiply(0.7)));
    all.vline(px, (ruler.top() + 8.0)..=r.bottom(), Stroke::new(1.5, p.danger()));
    let all = ui.painter().with_clip_rect(Rect::from_min_max(ruler.min - vec2(8.0, 0.0), r.max));
    if px >= r.left() - 1.0 { all.add(Shape::convex_polygon(vec![pos2(px - 6.5, ruler.top() + 3.0), pos2(px + 6.5, ruler.top() + 3.0), pos2(px + 6.5, ruler.top() + 11.0), pos2(px, ruler.top() + 18.0), pos2(px - 6.5, ruler.top() + 11.0)], p.danger(), Stroke::new(1.0, p.panel))); }
    // Sideways scroll bar, when there is somewhere to go.
    let (end, view) = (a.p.duration().max(1e-3), r.width() as f64 / z);
    if view < end * 1.02 || a.tl.x > 0.0 {
        let total = (end + view * 0.3).max(a.tl.x + view); let b = Rect::from_min_size(pos2(r.left() + (a.tl.x / total) as f32 * r.width(), r.bottom() - 8.0), vec2(((view / total) as f32 * r.width()).max(30.0), 6.0));
        let k = ui.interact(b.expand(3.0), ui.scope_id().with("sbar"), Sense::drag()); if k.dragged() { a.tl.x = (a.tl.x + k.drag_delta().x as f64 / r.width() as f64 * total).max(0.0); }
        pt.rect_filled(b, 3, p.ink(if k.hovered() || k.dragged() { 0.5 } else { 0.25 }));
    }
}

#[allow(clippy::too_many_arguments)]
fn clip(a: &mut App, ui: &Ui, pt0: &egui::Painter, r: Rect, proj: &Project, c: &Arc<Clip>, tr: &Track, w: &Row, x: &dyn Fn(f64) -> f32, ptr: Option<Pos2>) {
    let p = a.pal;
    let on = a.sel.contains(&c.id);
    let b = Rect::from_min_max(pos2(x(c.start), w.y + 1.0), pos2(x(c.end()).max(x(c.start) + 2.0), w.y + w.h - 1.0));
    let vis = b.intersect(r); if vis.width() <= 0.0 { return; }
    let round = CornerRadius::same(if b.width() > 14.0 { 6 } else { 2 });
    let tint = track_tint(&p, w.n);
    let media = proj.clip_media(c).cloned();
    let lost = media.as_ref().is_some_and(|m| a.missing.contains(&m.id));
    let base = if lost { mix(p.panel, p.danger(), 0.35) } else if c.is_text() { mix(p.panel, Color32::from_rgb(120, 90, 200), if p.dark { 0.42 } else { 0.24 }) } else if c.shape().is_some() { mix(p.panel, Color32::from_rgb(60, 150, 170), if p.dark { 0.42 } else { 0.26 }) } else { mix(p.panel, tint, if p.dark { 0.42 } else { 0.3 }) };
    let faded = tr.hidden || (tr.muted && tr.kind == TrackKind::Audio) || c.muted && tr.kind == TrackKind::Audio;
    let al = if faded { 0.45 } else { 1.0 };
    let pt = pt0.with_clip_rect(vis);
    pt.rect_filled(b, round, base.gamma_multiply(al));
    let title = 17.0;
    let wide = b.width() > 24.0;
    let z = a.tl.zoom;
    if let (Some(m), true) = (&media, wide && !lost) {
        let video = tr.kind == TrackKind::Video;
        let has_wave = m.has_audio && !c.freeze;
        let film_h = if has_wave { b.height() - title - 15.0 } else { b.height() - title - 1.0 };
        if video { if let Some(f) = film(a, m) {
            // One picture after another, each from its own moment.
            let tw = (film_h * f.w / f.h).max(8.0); let y0 = b.top() + title;
            let mut mesh = Mesh::with_texture(f.tex.id());
            let mut k = ((vis.left() - b.left()) / tw).floor().max(0.0);
            while b.left() + k * tw < vis.right() {
                let q = Rect::from_min_size(pos2(b.left() + k * tw, y0), vec2(tw, film_h));
                let lt = (((k + 0.5) * tw) as f64 / z).min(c.duration); let st = c.source_at(lt);
                let n = f.times.partition_point(|t| *t <= st + 1e-6).saturating_sub(1).min(f.n - 1);
                let (cx, cy) = ((n % f.cols) as f32, (n / f.cols) as f32);
                let e = 0.5; let (uw, uh) = (f.cols as f32 * f.w, f.rows as f32 * f.h);
                let cut = ((b.right() - q.left()) / tw).min(1.0);
                mesh.add_rect_with_uv(Rect::from_min_size(q.min, vec2(tw * cut, film_h)), Rect::from_min_max(pos2((cx * f.w + e) / uw, (cy * f.h + e) / uh), pos2((cx * f.w + e + (f.w - 2.0 * e) * cut) / uw, ((cy + 1.0) * f.h - e) / uh)), Color32::WHITE.gamma_multiply(al));
                k += 1.0;
            }
            pt.add(Shape::mesh(mesh));
        } }
        if has_wave { if let Some(wv) = a.jobs.wave(m) {
            let (top, bot) = if video { (b.bottom() - 14.0, b.bottom() - 2.0) } else { (b.top() + title, b.bottom() - 3.0) };
            let vol = (c.values.get(Param::Volume) / 100.0) as f32;
            let col = if video { mix(base, p.text, 0.55) } else { mix(base, p.text, 0.62) }.gamma_multiply(if c.muted { 0.35 } else { al });
            let mid = (top + bot) / 2.0; let half = (bot - top) / 2.0;
            let px = 1.0 / ui.ctx().pixels_per_point().min(2.0);
            let mut mesh = Mesh::default();
            let (l, rr) = (vis.left().max(b.left() + 1.0), vis.right().min(b.right() - 1.0));
            let mut q = (l / px).floor() * px;
            let at = |q: f32| { let lt = ((q - b.left()) as f64 / z).clamp(0.0, c.duration); (c.source_at(lt) * wv.per_second).max(0.0) as usize };
            while q < rr {
                let (i0, i1) = { let (s, e) = (at(q), at(q + px)); (s.min(e), s.max(e).max(s.min(e) + 1)) };
                if i0 < wv.peaks.len() {
                    let v = wv.peaks[i0..i1.min(wv.peaks.len())].iter().copied().max().unwrap_or(0) as f32 / 255.0 * vol.sqrt().min(1.4);
                    let h = (v.min(1.0) * half).max(0.4);
                    let rct = if video { Rect::from_min_max(pos2(q, bot - h * 2.0), pos2(q + px, bot)) } else { Rect::from_min_max(pos2(q, mid - h), pos2(q + px, mid + h)) };
                    mesh.add_colored_rect(rct, col);
                }
                q += px;
            }
            pt.add(Shape::mesh(mesh));
        } }
    }
    // Fades as slopes.
    for (f, left) in [(c.fade_in, true), (c.fade_out, false)] { if f > 0.02 { let fx = (f * z) as f32; let (e, i0) = if left { (b.left(), b.left() + fx) } else { (b.right(), b.right() - fx) }; pt.add(Shape::convex_polygon(vec![pos2(e, b.top()), pos2(i0, b.top()), pos2(e, b.bottom())], Color32::from_black_alpha(80), Stroke::NONE)); pt.line_segment([pos2(e, b.bottom()), pos2(i0, b.top())], Stroke::new(1.0, Color32::from_white_alpha(170))); } }
    if let Some((t, _)) = proj.active_transition(c) {
        let q = Rect::from_min_size(b.min, vec2((t.duration * z) as f32, b.height()));
        pt.rect(q, 4, p.accent.gamma_multiply(0.5), Stroke::new(1.0, p.accent), StrokeKind::Inside); pt.line_segment([q.left_bottom(), q.right_top()], Stroke::new(1.0, Color32::from_white_alpha(200)));
    }
    if wide {
        let mut s = proj.clip_name(c); let mut tag = String::new();
        if c.freeze { tag += &format!("{} ", i::SNOWFLAKE); } if c.reversed { tag += &format!("{} ", i::REWIND); } if !c.ramp.is_empty() { tag += &format!("{} ", i::WAVE_SINE); } else if c.speed != 1.0 { tag += &format!("{:.2}x ", c.speed).replace("0x ", "x ").replace(".0x", "x"); }
        if c.muted && tr.kind == TrackKind::Video && media.as_ref().is_some_and(|m| m.has_audio) { tag += &format!("{} ", i::SPEAKER_SLASH); }
        if lost { s = format!("Missing: {s}"); }
        // The name stays in view while its clip runs off to the left.
        let nx = b.left().max(r.left()) + 7.0;
        let mut j = egui::text::LayoutJob::simple(format!("{tag}{s}"), bold(11.5), p.text.gamma_multiply(if faded { 0.6 } else { 1.0 }), (b.right() - nx - 5.0).max(1.0)); j.wrap.max_rows = 1; j.wrap.break_anywhere = true;
        let g = pt.layout_job(j); pt.galley(pos2(nx, b.top() + 1.5), g, p.text);
    }
    let hot = ptr.is_some_and(|q| b.contains(q)) && a.tl.drag.is_none();
    if on || hot { pt0.rect_stroke(b, round, Stroke::new(if on { 2.0 } else { 1.0 }, if on { p.accent } else { p.ink(0.5) }), StrokeKind::Inside); }
    if tr.locked { let mut q = vis.left() - (vis.left() - b.left()) % 12.0 - b.height(); while q < vis.right() { pt.line_segment([pos2(q, b.bottom()), pos2(q + b.height(), b.top())], Stroke::new(1.0, p.ink(0.13))); q += 12.0; } }
    if on { for t in key_times(c) { let q = pos2(x(c.start + t), b.bottom() - 7.0); if q.x < b.left() - 1.0 || q.x > b.right() + 1.0 { continue; } let s = 4.5; pt0.add(Shape::convex_polygon(vec![q - vec2(0.0, s), q + vec2(s, 0.0), q + vec2(0.0, s), q - vec2(s, 0.0)], if (a.t - c.start - t).abs() < a.key_reach() { p.accent } else { Color32::WHITE }, Stroke::new(1.3, p.accent))); } }
}
/// Every moment at which the clip has a keyframe.
fn key_times(c: &Clip) -> Vec<f64> { let mut v: Vec<f64> = c.anim.0.values().flatten().map(|k| k.t).filter(|t| (-1e-6..=c.duration + 1e-6).contains(t)).collect(); v.sort_by(f64::total_cmp); v.dedup_by(|a, b| (*a - *b).abs() < 1e-3); v }

enum Hit { Clip(Arc<Clip>, Act), Empty(#[allow(dead_code)] Option<String>) }
fn hit(a: &App, q: Pos2, r: Rect, m: egui::Modifiers) -> Hit {
    let z = a.tl.zoom; let t = a.tl.x + ((q.x - r.left()) as f64) / z;
    let Some(w) = rows(a, r.top()).into_iter().find(|w| q.y >= w.y && q.y < w.y + w.h) else { return Hit::Empty(None) };
    let sx = |t: f64| r.left() + ((t - a.tl.x) * z) as f32;
    // The later clip lies on top where two overlap in a transition.
    let reach = 5.0 / z;
    let mut v: Vec<&Arc<Clip>> = a.p.clips.iter().filter(|c| c.track == w.id && t >= c.start - reach && t < c.end() + reach).collect();
    v.sort_by(|x, y| { let inn = |c: &Clip| t >= c.start && t < c.end(); inn(y).cmp(&inn(x)).then(y.start.total_cmp(&x.start)) });
    let Some(c) = v.first().copied() else { return Hit::Empty(Some(w.id)) };
    if a.sel.contains(&c.id) && q.y > w.y + w.h - 14.0 { if let Some(k) = key_times(c).into_iter().find(|k| (sx(c.start + k) - q.x).abs() < 6.0) { return Hit::Clip(c.clone(), Act::Keys(k)); } }
    match a.tool { Tool::Slip => return Hit::Clip(c.clone(), Act::Slip), Tool::Slide => return Hit::Clip(c.clone(), Act::Slide), _ => {} }
    let (l, e) = (sx(c.start), sx(c.end())); let grab = ((e - l) / 4.0).clamp(2.0, 8.0);
    let act = if q.x < l + grab { Act::Left } else if q.x > e - grab { Act::Right } else { Act::Move };
    // Alt on a shared edge moves the cut itself.
    // (On many Linux desktops Alt and dragging moves the whole window.)
    if act != Act::Move && (m.alt || m.command && m.shift) { let o = a.p.clips.iter().find(|o| o.track == c.track && o.id != c.id && if act == Act::Left { (o.end() - c.start).abs() < 0.01 } else { (o.start - c.end()).abs() < 0.01 }); if o.is_some() { return Hit::Clip(c.clone(), Act::Roll); } }
    Hit::Clip(c.clone(), act)
}

fn input(a: &mut App, ui: &mut Ui, r: Rect, ruler: Rect, resp: &egui::Response, rr: &egui::Response) {
    let z = a.tl.zoom; let m = ui.input(|i| i.modifiers);
    let t_at = |q: Pos2, x: f64| (x + ((q.x - r.left()) as f64) / z).max(0.0);
    let ptr = ui.input(|i| i.pointer.hover_pos());
    let press = ui.input(|i| i.pointer.press_origin()).unwrap_or_default();
    // ---- ruler: playhead, range ends, markers ----
    if rr.drag_started() || rr.clicked() {
        let q = if rr.clicked() { rr.interact_pointer_pos().unwrap_or(press) } else { press };
        let sx = |t: f64| r.left() + ((t - a.tl.x) * z) as f32;
        let mark = a.p.markers.iter().position(|k| (sx(k.t) - q.x).abs() < 6.0 && q.y > ruler.bottom() - 15.0);
        let edge = a.p.range.and_then(|(s, e)| if (sx(s) - q.x).abs() < 7.0 { Some(Act::RangeA) } else if (sx(e) - q.x).abs() < 7.0 { Some(Act::RangeB) } else { None });
        if rr.clicked() { if let Some(k) = mark { let t = a.p.markers[k].t; a.seek(t); } else { let t = t_at(q, a.tl.x); a.seek(t); } }
        else { let act = mark.map(Act::Mark).or(edge).unwrap_or(Act::Playhead); begin(a, act, String::new(), String::new(), q, t_at(q, a.tl.x), HashSet::new()); }
    }
    lasting_menu(rr, |ui| {
        let t = a.t;
        if ui.button("Marker at the playhead").clicked() { a.add_marker(); ui.close(); }
        if let Some(k) = a.p.markers.iter().position(|m| (m.t - t).abs() < 0.02) { let mut s = a.p.markers[k].label.clone(); ui.horizontal(|ui| { ui.label("Name"); if ui.add(egui::TextEdit::singleline(&mut s).desired_width(120.0).char_limit(60)).changed() { a.edit(Some("marker"), |p| p.markers[k].label = s); } }); }
        if !a.p.markers.is_empty() && ui.button("Remove all markers").clicked() { a.edit(None, |p| p.markers.clear()); ui.close(); }
        ui.separator();
        if ui.button("Range starts at the playhead").clicked() { a.mark_range(false); ui.close(); }
        if ui.button("Range ends at the playhead").clicked() { a.mark_range(true); ui.close(); }
        if a.p.range.is_some() && ui.button("Clear range").clicked() { a.edit(None, |p| p.range = None); ui.close(); }
    });
    // ---- lanes ----
    if let Some(q) = ptr.filter(|q| r.contains(*q) && a.tl.drag.is_none() && ui.ctx().dragged_id().is_none()) {
        let cur = match hit(a, q, r, m) { _ if a.tool == Tool::Blade => CursorIcon::Crosshair, Hit::Clip(_, Act::Left | Act::Right) => CursorIcon::ResizeHorizontal, Hit::Clip(_, Act::Roll) => CursorIcon::ResizeColumn, Hit::Clip(_, Act::Slip | Act::Slide) => CursorIcon::AllScroll, Hit::Clip(_, Act::Keys(_)) => CursorIcon::ResizeHorizontal, Hit::Clip(..) => CursorIcon::Grab, _ => CursorIcon::Default };
        if resp.hovered() { ui.ctx().set_cursor_icon(cur); }
    }
    if resp.clicked() { if let Some(q) = resp.interact_pointer_pos() {
        ui.memory_mut(|m| if let Some(f) = m.focused() { m.surrender_focus(f) });
        match hit(a, q, r, m) {
            Hit::Clip(c, _) if a.tool == Tool::Blade => { let t = blade_time(a, t_at(q, a.tl.x), m); let ids = if m.shift { None } else { Some(HashSet::from([c.id.clone()])) }; a.try_edit(|p| p.split(t, ids.as_ref())); }
            Hit::Clip(c, Act::Keys(k)) => a.seek(c.start + k),
            Hit::Clip(c, _) => if m.command || m.shift { if a.sel.contains(&c.id) { a.sel.retain(|s| *s != c.id); } else { a.sel.push(c.id.clone()); } } else { a.select(Some(c.id.clone())); },
            Hit::Empty(_) => { a.sel.clear(); a.stage.crop = false; let t = t_at(q, a.tl.x); a.seek(t); }
        }
    } }
    if resp.double_clicked() { if let Some(Hit::Clip(c, Act::Move)) = resp.interact_pointer_pos().map(|q| hit(a, q, r, m)) { if !c.contains(a.t) { a.seek(c.start + 1e-6); } if c.is_text() { a.pane = Pane::Main; a.stage.focus_text = true; } } }
    if resp.drag_started_by(egui::PointerButton::Primary) {
        match hit(a, press, r, m) {
            Hit::Clip(c, _) if a.p.track(&c.track).is_some_and(|t| t.locked) => a.say("That track is locked", true),
            Hit::Clip(_, _) if a.tool == Tool::Blade => {}
            Hit::Clip(c, act) => {
                if !a.sel.contains(&c.id) { if m.shift || m.command { a.sel.push(c.id.clone()); } else { a.select(Some(c.id.clone())); } } else { a.sel.retain(|s| *s != c.id); a.sel.push(c.id.clone()); }
                let mut other = String::new(); let mut id = c.id.clone();
                if act == Act::Roll { let t = t_at(press, a.tl.x); let left = (t - c.start).abs() < (c.end() - t).abs(); if let Some(o) = a.p.clips.iter().find(|o| o.track == c.track && o.id != c.id && if left { (o.end() - c.start).abs() < 0.01 } else { (o.start - c.end()).abs() < 0.01 }) { if left { other = c.id.clone(); id = o.id.clone(); } else { other = o.id.clone(); } } }
                let ids = if act == Act::Move { a.selected() } else { HashSet::from([c.id.clone()]) };
                begin(a, act, id, other, press, t_at(press, a.tl.x), ids);
            }
            Hit::Empty(_) => begin(a, Act::Marquee, String::new(), String::new(), press, t_at(press, a.tl.x), HashSet::new()),
        }
    }
    if resp.secondary_clicked() { if let Some(q) = resp.interact_pointer_pos() { a.tl.menu = match hit(a, q, r, m) { Hit::Clip(c, _) => { if !a.sel.contains(&c.id) { a.select(Some(c.id.clone())); } Some((c.id.clone(), t_at(q, a.tl.x))) } _ => None }; } }
    resp.context_menu(|ui| clip_menu(a, ui));
    // ---- dragging ----
    if a.tl.drag.is_some() {
        if let Some(q) = ui.input(|i| i.pointer.latest_pos()) {
            // Near the edges the timeline moves along.
            let k = if q.x > r.right() - 24.0 { (q.x - r.right() + 24.0).min(60.0) } else if q.x < r.left() + 12.0 && a.tl.x > 0.0 { (q.x - r.left() - 12.0).max(-60.0) } else { 0.0 };
            if k != 0.0 { a.tl.x = (a.tl.x + k as f64 * 8.0 * ui.input(|i| i.stable_dt.min(0.05)) as f64 / z).max(0.0); ui.ctx().request_repaint(); }
            step(a, q, r, m, z);
        }
        if ui.input(|i| i.pointer.any_released() || !i.pointer.any_down()) { finish(a); }
        else if ui.input(|i| i.key_pressed(egui::Key::Escape)) { let d = a.tl.drag.take().unwrap(); a.p = d.before; a.scrubbing = false; a.tl.line = None; a.changed(); }
    }
}
fn blade_time(a: &App, t: f64, m: egui::Modifiers) -> f64 { if m.command || !a.set.snapping { t } else { snap(t, &[a.t], 7.0 / a.tl.zoom).unwrap_or(t) } }
fn begin(a: &mut App, act: Act, id: String, other: String, from: Pos2, t0: f64, ids: HashSet<String>) {
    let mut ex = ids.clone(); if !id.is_empty() { ex.insert(id.clone()); } if !other.is_empty() { ex.insert(other.clone()); }
    let mut pts = a.p.snap_points(&ex, (act != Act::Playhead).then_some(a.t));
    if act == Act::RangeA || act == Act::RangeB { if let Some((s, e)) = a.p.range { pts.retain(|t| *t != s && *t != e); } }
    if act == Act::Playhead { a.scrubbing = true; if a.player.playing() { a.pause(); } }
    a.hist.seal();
    a.tl.drag = Some(Drag { act, id, other, from, t0, before: a.p.clone(), ids, snap: pts, sel0: a.sel.clone(), moved: false });
}
fn step(a: &mut App, q: Pos2, r: Rect, m: egui::Modifiers, z: f64) {
    let Some(mut d) = a.tl.drag.take() else { return };
    let t = (a.tl.x + ((q.x - r.left()) as f64) / z).max(0.0);
    let dt = t - d.t0; let reach = 8.0 / z;
    let want_snap = a.set.snapping && !m.command;
    let near = |t: f64| if want_snap { snap(t, &d.snap, reach) } else { None };
    if (q - d.from).length() > 3.0 { d.moved = true; }
    a.tl.line = None;
    if d.act == Act::Playhead { let s = if m.shift { near(t) } else { None }; a.seek(s.unwrap_or(t)); a.tl.drag = Some(d); return; }
    if !d.moved { a.tl.drag = Some(d); return; }
    if d.act == Act::Marquee {
        a.tl.box_to = Some(q);
        let b = Rect::from_two_pos(d.from, q); let (s, e) = { let f = |x: f32| a.tl.x + ((x - r.left()) as f64) / z; (f(b.left()), f(b.right())) };
        let rs = rows(a, r.top()); let hit: Vec<String> = a.p.clips.iter().filter(|c| c.start < e && c.end() > s && rs.iter().any(|w| w.id == c.track && w.y < b.bottom() && w.y + w.h > b.top())).map(|c| c.id.clone()).collect();
        a.sel = if m.shift || m.command { let mut v = d.sel0.clone(); v.extend(hit.into_iter().filter(|h| !d.sel0.contains(h))); v } else { hit };
        a.tl.drag = Some(d); return;
    }
    let mut p = (*d.before).clone(); let mut line = None;
    let c0 = d.before.clip(&d.id).cloned();
    match (d.act, &c0) {
        (Act::Move, Some(c)) => {
            let mut dt = dt;
            // Whichever edge is closer to something decides.
            let g: Vec<&Arc<Clip>> = d.before.clips.iter().filter(|x| d.ids.contains(&x.id)).collect();
            let best = g.iter().take(200).flat_map(|x| [x.start, x.end()]).filter_map(|e| near(e + dt).map(|s| (s - e - dt, s))).min_by(|a, b| a.0.abs().total_cmp(&b.0.abs()));
            if let Some((o, s)) = best { dt += o; line = Some(s); }
            let to = if d.ids.len() == 1 { rows(a, r.top()).into_iter().find(|w| q.y >= w.y - GAP && q.y < w.y + w.h).filter(|w| w.id != c.track).map(|w| w.id) } else { None };
            let got = p.move_clips(&d.ids, dt, to.as_deref());
            if (got - dt).abs() > 1e-6 { line = None; }
        }
        (Act::Left | Act::Right, Some(c)) => {
            let left = d.act == Act::Left; let mut e = if left { c.start } else { c.end() } + dt;
            if let Some(s) = near(e) { e = s; line = Some(s); }
            // Shift: later clips follow, no gap opens. Others in the selection trim along.
            if m.shift { let _ = p.ripple_trim(&d.id, left, e); } else if left { let _ = p.trim_left(&d.id, e); } else { let _ = p.trim_right(&d.id, e); }
            if let Some(n) = p.clip(&d.id) { if !m.shift && (if left { n.start } else { n.end() } - e).abs() > 1e-6 { line = None; } }
        }
        (Act::Roll, Some(c)) => { let mut e = c.end() + dt; if let Some(s) = near(e) { e = s; line = Some(s); } let _ = p.roll(&d.id, &d.other, e); }
        (Act::Slip, Some(c)) => { let k = c.speed_at(d.t0 - c.start) * if c.reversed { -1.0 } else { 1.0 }; let _ = p.slip(&d.id, -dt * k); }
        (Act::Slide, Some(_)) => { if let Err(e) = p.slide(&d.id, dt) { a.say(e, true); } }
        (Act::Keys(k), Some(c)) => { let mut e = c.start + k + dt; if let Some(s) = near(e) { e = s; line = Some(s); } let n = (e - c.start).clamp(0.0, c.duration); if let Some(x) = p.clip_mut(&d.id) { for v in x.anim.0.values_mut() { let on: Vec<Key> = v.iter().filter(|q| (q.t - k).abs() < 1e-3).copied().collect(); if on.is_empty() { continue; } v.retain(|q| (q.t - k).abs() >= 1e-3 && (q.t - n).abs() >= 1e-3); for mut q in on { q.t = n; let i = v.partition_point(|x| x.t < n); v.insert(i, q); } } } }
        (Act::RangeA, _) => if let Some((_, e)) = p.range { p.range = Some((near(t).unwrap_or(t).min(e - 0.1).max(0.0), e)); },
        (Act::RangeB, _) => if let Some((s, _)) = p.range { p.range = Some((s, near(t).unwrap_or(t).max(s + 0.1))); },
        (Act::Mark(i), _) => { let v = near(t).unwrap_or(t); if let Some(k) = p.markers.get_mut(i) { k.t = v; } }
        _ => {}
    }
    a.tl.line = line;
    if p != *a.p { a.p = Arc::new(p); a.rev += 1; a.ctx.request_repaint(); }
    // Slipping shows what the clip will start with.
    a.tl.drag = Some(d);
}
fn finish(a: &mut App) {
    let Some(d) = a.tl.drag.take() else { return };
    a.scrubbing = false; a.tl.line = None; a.tl.box_to = None;
    if *d.before != *a.p {
        if let Act::Mark(_) = d.act { Arc::make_mut(&mut a.p).markers.sort_by(|a, b| a.t.total_cmp(&b.t)); }
        a.hist.push(&d.before, None); a.hist.seal(); a.changed();
    }
}
fn clip_menu(a: &mut App, ui: &mut Ui) {
    let Some((id, at)) = a.tl.menu.clone() else { if ui.add_enabled(!a.clipboard.is_empty(), egui::Button::new("Paste at playhead").shortcut_text("Ctrl+V")).clicked() { a.paste(); ui.close(); } return };
    let Some(c) = a.p.clip(&id).cloned() else { ui.close(); return };
    let m = a.p.clip_media(&c).cloned(); let on_video = a.p.track(&c.track).is_some_and(|t| t.kind == TrackKind::Video);
    let b = |ui: &mut Ui, l: &str, k: &str, on: bool| { let r = ui.add_enabled(on, egui::Button::new(l).shortcut_text(k).min_size(vec2(210.0, 25.0)).frame_when_inactive(false)).clicked(); if r { ui.close(); } r };
    let inside = a.t > c.start + 0.03 && a.t < c.end() - 0.03;
    if b(ui, "Split at playhead", "S", inside) { a.split(); }
    if b(ui, "Split here", "", at > c.start + 0.03 && at < c.end() - 0.03) { let s = HashSet::from([id.clone()]); a.try_edit(|p| p.split(at, Some(&s))); }
    ui.separator();
    if b(ui, "Copy", "Ctrl+C", true) { a.copy(); } if b(ui, "Cut", "Ctrl+X", true) { a.copy(); a.delete(false); } if b(ui, "Duplicate", "Ctrl+D", true) { a.duplicate(); }
    ui.separator();
    if let Some(m) = &m {
        if m.has_audio && !c.freeze { if b(ui, if c.muted { "Unmute" } else { "Mute" }, "", true) { let s = a.selected(); let v = !c.muted; a.edit(None, |p| for i in s { if let Some(c) = p.clip_mut(&i) { c.muted = v; } }); } }
        if m.kind == MediaKind::Video && on_video && m.has_audio && !c.freeze && b(ui, "Detach audio", "", !c.muted) { if let Some(n) = a.try_edit(|p| p.detach_audio(&id)) { a.select(Some(n)); } }
        if m.kind == MediaKind::Video && on_video && !c.freeze && b(ui, "Freeze this picture for 2 s", "", inside) { let t = a.t; if let Some(n) = a.try_edit(|p| p.freeze_frame(&id, t, 2.0)) { a.select(Some(n)); } }
        if a.p.is_timed(&c) && b(ui, if c.reversed { "Play forwards" } else { "Play backwards" }, "", true) { a.try_edit(|p| p.toggle_reverse(&id)); }
        if b(ui, "Show file in folder", "", true) { crate::files::reveal(&m.path); }
        ui.separator();
    }
    if b(ui, "Delete", "Del", true) { a.delete(false); } if b(ui, "Delete and close the gap", "Shift+Del", true) { a.delete(true); }
}
