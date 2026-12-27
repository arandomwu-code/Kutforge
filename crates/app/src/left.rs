//! The left side: media, text and shapes, transitions, captions.
use crate::app::*;
use crate::theme::*;
use crate::widgets::*;
use eframe::egui::{self, pos2, vec2, Align2, Color32, CornerRadius, CursorIcon, Rect, RichText, Sense, Stroke, StrokeKind, Ui};
use egui_phosphor::regular as i;
use kf_core::*;
use std::collections::HashMap;

/// A media item on its way from the list to the timeline.
#[derive(Clone)] pub struct DragMedia(pub String);
#[derive(Default)]
pub struct State {
    thumbs: HashMap<String, (usize, egui::TextureHandle)>,
    demos: Option<(Pal, Vec<egui::TextureId>, Vec<kf_engine::gpu::Target>)>,
    /// How many of the samples are drawn in these colours.
    drawn: usize,
    hover: Option<(usize, std::time::Instant)>,
}

impl State { /** Drops the pictures of all other cards. */ pub fn keep_only(&mut self, keep: &std::collections::HashSet<&str>) { self.thumbs.retain(|id, _| keep.contains(id.as_str())); } }

pub fn show(a: &mut App, ui: &mut Ui, frame: &mut eframe::Frame) {
    let p = a.pal;
    egui::Panel::left("left").default_size(286.0).size_range(236.0..=420.0).show_separator_line(false).frame(egui::Frame::new().fill(mix(p.panel, p.panel2, 0.62))).show(ui, |ui| {
        { let b = ui.max_rect(); ui.set_clip_rect(ui.clip_rect().intersect(b)); ui.painter().vline(b.right() - 0.5, b.y_range(), Stroke::new(1.0, p.line())); }
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            let w = ui.available_width() / 4.0;
            for (t, ic, l) in [(LeftTab::Media, i::FILM_STRIP, "Media"), (LeftTab::Text, i::TEXT_T, "Text"), (LeftTab::Transitions, i::CIRCLES_THREE_PLUS, "Transitions"), (LeftTab::Captions, i::CLOSED_CAPTIONING, "Captions")] {
                let (r, resp) = ui.allocate_exact_size(vec2(w, 52.0), Sense::click());
                let on = a.tab == t; let c = if on { p.brand } else if resp.hovered() { p.text } else { p.dim() };
                ui.painter().text(r.center() - vec2(0.0, 8.0), Align2::CENTER_CENTER, ic, font(19.0), c);
                ui.painter().text(r.center() + vec2(0.0, 13.0), Align2::CENTER_CENTER, l, if on { bold(11.5) } else { font(11.5) }, c);
                if on { ui.painter().rect_filled(Rect::from_min_max(pos2(r.left() + 10.0, r.bottom() - 2.5), pos2(r.right() - 10.0, r.bottom())), 2, p.accent); }
                resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, on, l));
                if resp.on_hover_cursor(CursorIcon::PointingHand).clicked() { a.tab = t; }
            }
        });
        ui.painter().hline(ui.max_rect().x_range(), ui.cursor().top() - 7.0, Stroke::new(1.0, p.line()));
        egui::Frame::new().inner_margin(egui::Margin { left: 14, right: 8, top: 4, bottom: 0 }).show(ui, |ui| match a.tab {
            LeftTab::Media => media(a, ui, frame), LeftTab::Text => text(a, ui), LeftTab::Transitions => transitions(a, ui), LeftTab::Captions => captions(a, ui, frame),
        });
    });
}

fn media(a: &mut App, ui: &mut Ui, frame: &mut eframe::Frame) {
    let p = a.pal;
    let w = ui.available_width() - 6.0;
    if sized(ui, &p, i::PLUS, "Import media", Look::Plain, true, "Ctrl+I, or drop files anywhere in the window", 34.0, w).clicked() { a.import_dialog(frame); }
    if a.importing > 0 { ui.horizontal(|ui| { ui.spinner(); ui.label(format!("Reading {} file{}", a.importing, if a.importing == 1 { "" } else { "s" })); }); }
    if a.p.media.is_empty() && a.importing == 0 {
        ui.add_space(26.0);
        ui.vertical_centered(|ui| { ui.label(RichText::new(i::FILM_SLATE).size(38.0).color(mix(p.panel, p.text, 0.35))); ui.add_space(4.0); ui.label(RichText::new("Drop videos, music or pictures here").font(bold(14.0))); hint(ui, &p, "Click one to put it on the timeline,\nor drag it exactly where you want it."); });
        return;
    }
    ui.add_space(2.0);
    let list = a.p.media.clone();
    let cols = if w > 330.0 { 3.0 } else { 2.0 };
    let cw = (w - 8.0 * (cols - 1.0)) / cols; let two = list.iter().any(|m| ui.painter().layout_no_wrap(m.name.clone(), font(12.0), p.text).size().x > cw - 4.0);
    let ch = cw * 0.5625 + if two { 36.0 } else { 22.0 };
    let mut act: Option<(u8, String)> = None;
    egui::ScrollArea::vertical().id_salt("media").auto_shrink([false, false]).show(ui, |ui| {
        ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
        for row in list.chunks(cols as usize) { ui.horizontal(|ui| for m in row {
            let (r, resp) = ui.allocate_exact_size(vec2(cw, ch), Sense::click_and_drag());
            if !ui.is_rect_visible(r) { continue; }
            let lost = a.missing.contains(&m.id);
            let pic = Rect::from_min_size(r.min, vec2(cw, cw * 0.5625));
            let hot = resp.hovered();
            ui.painter().rect_filled(pic, CornerRadius::same(8), if m.kind == MediaKind::Audio { track_tint(&p, 3).gamma_multiply(0.35) } else { p.stage() });
            if let Some(t) = thumb(a, &m.id) {
                // Fill the card; what is too tall or wide is cut off.
                let s = t.resolution_vec2(); let k = (pic.width() / s.x).max(pic.height() / s.y); let (ux, uy) = (pic.width() / (s.x * k) / 2.0, pic.height() / (s.y * k) / 2.0);
                egui::Image::new(&t).uv(Rect::from_min_max(pos2(0.5 - ux, 0.5 - uy), pos2(0.5 + ux, 0.5 + uy))).corner_radius(CornerRadius::same(8)).paint_at(ui, pic);
            } else { ui.painter().text(pic.center(), Align2::CENTER_CENTER, match m.kind { MediaKind::Audio => i::MUSIC_NOTES, MediaKind::Video => i::FILM_STRIP, MediaKind::Image => i::IMAGE }, font(26.0), if m.kind == MediaKind::Audio { p.dim() } else { Color32::from_gray(150) }); }
            if hot || lost { ui.painter().rect_stroke(pic, CornerRadius::same(8), Stroke::new(2.0, if lost { p.danger() } else { p.accent }), StrokeKind::Inside); }
            if m.kind != MediaKind::Image { let g = ui.painter().layout_no_wrap(time(m.duration), bold(11.0), Color32::WHITE); let b = Rect::from_min_size(pic.right_bottom() - g.size() - vec2(13.0, 9.0), g.size() + vec2(8.0, 4.0)); ui.painter().rect_filled(b, 4, Color32::from_black_alpha(170)); ui.painter().galley(b.min + vec2(4.0, 2.0), g, Color32::WHITE); }
            if lost { let b = Rect::from_min_size(pic.min + vec2(5.0, 5.0), vec2(82.0, 19.0)); ui.painter().rect_filled(b, 4, p.danger()); ui.painter().text(b.center(), Align2::CENTER_CENTER, "Missing file", bold(11.0), if p.dark { Color32::BLACK } else { Color32::WHITE }); }
            let mut job = egui::text::LayoutJob::simple(m.name.clone(), font(12.0), p.text, cw - 4.0); job.wrap.max_rows = 2; job.wrap.break_anywhere = true;
            let g = ui.painter().layout_job(job); ui.painter().galley(pos2(r.left() + 2.0, pic.bottom() + 4.0), g, p.text);
            let used = a.p.clips.iter().filter(|c| c.media_id() == Some(m.id.as_str())).count();
            resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("{}, {}", m.name, time(m.duration))));
            if resp.clicked() && !resp.double_clicked() { act = Some((if lost { 2 } else { 0 }, m.id.clone())); }
            if resp.drag_started() { resp.dnd_set_drag_payload(DragMedia(m.id.clone())); }
            resp.context_menu(|ui| {
                if ui.button("Add to the end of the timeline").clicked() { act = Some((0, m.id.clone())); ui.close(); }
                if ui.button("Add at the playhead").clicked() { act = Some((1, m.id.clone())); ui.close(); }
                ui.separator();
                if ui.button("Find this file again…").clicked() { act = Some((2, m.id.clone())); ui.close(); }
                if ui.button("Show in folder").clicked() { act = Some((3, m.id.clone())); ui.close(); }
                ui.separator();
                if ui.button(if used > 0 { format!("Remove (and {used} clip{})", if used == 1 { "" } else { "s" }) } else { "Remove from project".into() }).clicked() { act = Some((4, m.id.clone())); ui.close(); }
            });
            let dims = if m.width > 0 { format!("{} × {}", m.width, m.height) } else { "Sound".into() };
            let fps = if m.fps > 0.0 { format!(", {} fps", (m.fps * 100.0).round() / 100.0) } else { String::new() };
            if a.ctx.dragged_id().is_none() { resp.tip(format!("{}\n{dims}{fps}\n{}", m.name, if lost { "This file was moved, renamed or deleted. Click to find it." } else { "Click to add it, or drag it onto a track" })); }
        }); }
        ui.add_space(12.0);
    });
    if let Some((k, id)) = act { match k {
        0 => a.place(&id, None, None), 1 => { let t = a.t; a.place(&id, None, Some(t)); } 2 => a.relink(frame, &id),
        3 => if let Some(m) = a.p.media(&id) { crate::files::reveal(&m.path); },
        _ => { a.edit(None, |p| p.remove_media(&id)); a.prev.release(); a.say("Removed. Ctrl+Z brings it back.", false); }
    } }
}
/// The card picture of a media item, as soon as there is one.
fn thumb(a: &mut App, id: &str) -> Option<egui::TextureHandle> {
    let m = a.p.media(id)?.clone();
    let s = a.jobs.strip(&m)?;
    if s.frames.is_empty() { return a.left.thumbs.get(id).map(|x| x.1.clone()); }
    let key = s.frames.len().min(2);
    if let Some((k, t)) = a.left.thumbs.get(id) { if *k == key { return Some(t.clone()); } }
    // The brightest of the early pictures: intros often start black.
    let light = |f: &Vec<u8>| f.chunks(4).step_by(7).map(|p| p[0] as u64 + p[1] as u64 + p[2] as u64).sum::<u64>();
    let f = s.frames.iter().take(4).find(|f| light(&f.1) as usize * 7 * 4 / f.1.len() > 60).unwrap_or_else(|| s.frames.iter().max_by_key(|f| light(&f.1)).unwrap());
    let t = a.ctx.load_texture(format!("t{id}"), egui::ColorImage::from_rgba_premultiplied([s.w as usize, s.h as usize], &f.1), egui::TextureOptions::LINEAR);
    a.left.thumbs.insert(id.into(), (key, t.clone()));
    Some(t)
}

const E: Ease = Ease::Out;
fn keys(v: &[(f64, f64, Ease)]) -> Vec<Key> { v.iter().map(|(t, v, ease)| Key { t: *t, v: *v, ease: *ease }).collect() }
/// Ready-made titles: a name, how the sample looks, and what it sets.
type Preset = (&'static str, &'static str, fn(&mut Clip));
const TITLES: [Preset; 10] = [
    ("Plain text", "Text", |_| {}),
    ("Headline", "Headline", |c| { c.values.set(Param::FontSize, 15.0); let t = c.text_mut().unwrap(); t.content = "Headline".into(); t.font = "caprasimo".into(); t.anchor = Anchor::Middle; t.shadow = 35.0; }),
    ("Lower third", "Name", |c| { c.values.set(Param::FontSize, 5.5); let t = c.text_mut().unwrap(); t.content = "Name\nWhat they do".into(); t.align = Align::Left; t.bold = true; t.bg = true; t.bg_opacity = 80.0; t.bg_radius = 12.0; c.anim.0.insert(Param::X, keys(&[(0.0, -45.0, E), (0.6, 0.0, Ease::Linear)])); c.fade_in = 0.3; c.fade_out = 0.3; }),
    ("Subtitle", "Subtitle", |c| { c.values.set(Param::FontSize, 5.5); let t = c.text_mut().unwrap(); t.content = "Subtitle".into(); t.outline = 22.0; t.bold = true; }),
    ("Pop in", "Pop!", |c| { c.values.set(Param::FontSize, 13.0); let t = c.text_mut().unwrap(); t.content = "Pop!".into(); t.anchor = Anchor::Middle; t.bold = true; t.outline = 30.0; c.anim.0.insert(Param::Scale, keys(&[(0.0, 20.0, E), (0.22, 118.0, Ease::InOut), (0.38, 100.0, Ease::Linear)])); c.fade_in = 0.1; }),
    ("Slide up", "Slide", |c| { c.values.set(Param::FontSize, 10.0); let t = c.text_mut().unwrap(); t.content = "Slide up".into(); t.anchor = Anchor::Middle; t.bold = true; c.anim.0.insert(Param::Y, keys(&[(0.0, 14.0, E), (0.6, 0.0, Ease::Linear)])); c.fade_in = 0.4; c.fade_out = 0.4; }),
    ("Slow zoom", "Zoom", |c| { c.values.set(Param::FontSize, 11.0); let t = c.text_mut().unwrap(); t.content = "Slow zoom".into(); t.anchor = Anchor::Middle; t.font = "serif".into(); c.anim.0.insert(Param::Scale, keys(&[(0.0, 100.0, Ease::Linear), (4.0, 125.0, Ease::Linear)])); c.fade_in = 0.8; c.fade_out = 0.8; }),
    ("Neon", "Neon", |c| { c.values.set(Param::FontSize, 13.0); let t = c.text_mut().unwrap(); t.content = "Neon".into(); t.anchor = Anchor::Middle; t.bold = true; t.color = [255, 235, 240]; t.shadow = 100.0; t.shadow_color = [255, 30, 80]; t.outline = 12.0; t.outline_color = [255, 50, 95]; }),
    ("Label", "Label", |c| { c.values.set(Param::FontSize, 5.0); let t = c.text_mut().unwrap(); t.content = "Label".into(); t.anchor = Anchor::Top; t.align = Align::Left; t.bold = true; t.color = [32, 30, 29]; t.bg = true; t.bg_color = [255, 214, 74]; t.bg_opacity = 100.0; t.bg_radius = 25.0; }),
    ("Credits", "Credits", |c| { c.duration = 10.0; c.values.set(Param::FontSize, 5.5); let t = c.text_mut().unwrap(); t.content = "Directed by\nYour Name\n\nMusic\nTheir Name\n\nThank you\nfor watching".into(); t.anchor = Anchor::Middle; t.line_height = 1.5; c.anim.0.insert(Param::Y, keys(&[(0.0, 90.0, Ease::Linear), (10.0, -90.0, Ease::Linear)])); }),
];
fn text(a: &mut App, ui: &mut Ui) {
    let p = a.pal; let w = ui.available_width() - 6.0;
    egui::ScrollArea::vertical().id_salt("text").auto_shrink([false, false]).show(ui, |ui| {
        hint(ui, &p, "Click one to add it at the playhead.");
        ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
        let cw = (w - 8.0) / 2.0;
        for row in TITLES.chunks(2) { ui.horizontal(|ui| for (name, sample, f) in row {
            let (r, resp) = ui.allocate_exact_size(vec2(cw, 80.0), Sense::click());
            let pic = Rect::from_min_size(r.min, vec2(cw, 58.0));
            ui.painter().rect_filled(pic, 8, p.stage());
            let (f1, col) = match *name { "Headline" => (egui::FontId::new(20.0, display()), Color32::WHITE), "Slow zoom" => (font(17.0), Color32::WHITE), "Label" => (bold(13.0), Color32::from_rgb(32, 30, 29)), "Neon" => (bold(20.0), Color32::from_rgb(255, 90, 125)), "Credits" => (font(12.0), Color32::WHITE), "Plain text" => (font(17.0), Color32::WHITE), _ => (bold(16.0), Color32::WHITE) };
            let at = match *name { "Lower third" => pic.left_bottom() + vec2(30.0, -15.0), "Subtitle" | "Plain text" => pic.center_bottom() - vec2(0.0, 15.0), "Label" => pic.left_top() + vec2(32.0, 15.0), _ => pic.center() };
            if matches!(*name, "Lower third" | "Label") { let g = ui.painter().layout_no_wrap(sample.to_string(), f1.clone(), col); ui.painter().rect_filled(Rect::from_center_size(at, g.size() + vec2(12.0, 6.0)), 4, if *name == "Label" { Color32::from_rgb(255, 214, 74) } else { Color32::from_black_alpha(200) }); }
            ui.painter().text(at, Align2::CENTER_CENTER, sample, f1, col);
            if resp.hovered() { ui.painter().rect_stroke(pic, 8, Stroke::new(2.0, p.accent), StrokeKind::Inside); }
            ui.painter().text(pos2(r.left() + 2.0, pic.bottom() + 11.0), Align2::LEFT_CENTER, name, font(12.0), p.text);
            resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, *name));
            // (A double click means one, not two.)
            let resp = resp.on_hover_cursor(CursorIcon::PointingHand);
            if resp.clicked() && !resp.double_clicked() {
                let t = a.t;
                let id = a.try_edit(|p| { let id = p.add_graphic(ClipKind::Text { text: TextProps::default() }, t, 4.0)?; f(p.clip_mut(&id).unwrap()); let c = p.clip(&id).unwrap().clone(); let s = p.free_start(&c.track, c.start, c.duration, Some(&id)); p.clip_mut(&id).unwrap().start = s; Ok(id) });
                if let Some(id) = id { a.select(Some(id)); a.pane = Pane::Main; a.stage.focus_text = true; }
            }
        }); }
        section(ui, &p, "Shapes");
        ui.horizontal(|ui| for (k, ic, l) in [(ShapeKind::Rectangle, i::RECTANGLE, "Rectangle"), (ShapeKind::Ellipse, i::CIRCLE, "Ellipse")] {
            if sized(ui, &p, ic, l, Look::Plain, true, "Add at the playhead", 32.0, cw).clicked() { let t = a.t; if let Some(id) = a.try_edit(|p| p.add_graphic(ClipKind::Shape { shape: ShapeProps { kind: k, ..Default::default() } }, t, 4.0)) { a.select(Some(id)); a.pane = Pane::Main; } }
        });
        ui.add_space(12.0);
    });
}

fn transitions(a: &mut App, ui: &mut Ui) {
    let p = a.pal; let w = ui.available_width() - 6.0;
    let target = a.clip().filter(|c| a.p.previous_clip(&c.id).is_some());
    let now = target.as_ref().and_then(|c| a.p.active_transition(c).map(|(t, _)| (t.kind, t.duration)));
    match (&target, &now) {
        (None, _) => hint(ui, &p, "Select a clip that has another one right before it, then choose how the first turns into the second."),
        (Some(c), Some((k, d))) => {
            let (id, d, k) = (c.id.clone(), *d, *k);
            ui.horizontal(|ui| { ui.label(RichText::new(format!("{} into this clip", k.label())).font(bold(13.0))); ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| if icon(ui, &p, i::TRASH, "Remove the transition").clicked() { a.try_edit(|p| p.set_transition(&id, None)); }); });
            let max = a.p.max_transition(&id).max(0.1);
            ui.horizontal(|ui| {
                let s = slider(ui, &p, ui.scope_id().with("trd"), w - 58.0, d, 0.04, max, 0.04, false, true);
                if s.started { a.hist.seal(); }
                if let Some(v) = s.value { a.edit(Some("transition length"), |p| { let _ = p.set_transition(&id, Some((k, v))); }); }
                ui.label(format!("{d:.2} s"));
            });
        }
        _ => hint(ui, &p, "Choose how the clip before turns into the selected one."),
    }
    ui.add_space(4.0);
    let mut hovered = None;
    egui::ScrollArea::vertical().id_salt("trans").auto_shrink([false, false]).show(ui, |ui| {
        ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
        let cols = 3; let cw = (w - 16.0) / 3.0;
        for (r0, row) in TransitionKind::ALL.chunks(cols).enumerate() { ui.horizontal(|ui| for (c0, (k, l)) in row.iter().enumerate() {
            let n = r0 * cols + c0;
            let (r, resp) = ui.allocate_exact_size(vec2(cw, cw * 0.5625 + 19.0), Sense::click());
            let pic = Rect::from_min_size(r.min, vec2(cw, cw * 0.5625));
            if let Some(d) = a.left.demos.as_ref().filter(|_| n < a.left.drawn) { egui::Image::new((d.1[n], vec2(96.0, 54.0))).corner_radius(CornerRadius::same(6)).paint_at(ui, pic); } else { ui.painter().rect_filled(pic, 6, p.stage()); }
            let on = now.is_some_and(|x| x.0 == *k);
            if on || resp.hovered() { ui.painter().rect_stroke(pic, 6, Stroke::new(if on { 2.5 } else { 1.5 }, p.accent), StrokeKind::Outside); }
            ui.painter().text(pos2(pic.center().x, pic.bottom() + 9.0), Align2::CENTER_CENTER, l, if on { bold(11.0) } else { font(11.0) }, if target.is_some() { p.text } else { p.dim() });
            resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, on, *l));
            if resp.hovered() { hovered = Some(n); }
            if resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                if let Some(c) = &target { let (id, d) = (c.id.clone(), now.map_or(0.7, |x| x.1)); a.try_edit(|p| p.set_transition(&id, Some((*k, d)))); } else { a.say("Select a clip that has another one right before it", true); }
            }
        }); }
        ui.add_space(12.0);
    });
    // Only the one under the pointer moves.
    let was = a.left.hover;
    a.left.hover = hovered.map(|n| was.filter(|h| h.0 == n).unwrap_or((n, std::time::Instant::now())));
    if let Some((n, _)) = was { if hovered != Some(n) { demo(a, n, 0.45); } }
    if let Some((n, t)) = a.left.hover { let x = t.elapsed().as_secs_f64() % 1.7 / 1.1; demo(a, n, x.min(0.9999)); a.ctx.request_repaint(); }
}
/// Little samples drawn by the real renderer in the colours of the theme.
fn demos(a: &mut App) {
    if a.left.demos.as_ref().is_some_and(|d| d.0 == a.pal) { return; }
    let old = a.left.demos.take();
    let n = TransitionKind::ALL.len();
    let (ids, t) = match old { Some(d) => (d.1, d.2), None => {
        let t: Vec<_> = (0..n).map(|_| a.prev.comp.target(192, 108)).collect();
        let mut r = a.rs.renderer.write();
        (t.iter().map(|t| r.register_native_texture(&a.rs.device, &t.view, eframe::wgpu::FilterMode::Linear)).collect(), t)
    } };
    a.left.demos = Some((a.pal, ids, t)); a.left.drawn = 0;
}
/// Draws the samples of the transitions before anybody looks at them, a few with
/// each drawing of the window: all at once the window would stand still.
pub fn warm(a: &mut App) {
    let seen = a.tab == LeftTab::Transitions;
    if !seen && (!a.prev.ready() || a.player.playing() || a.export.is_some()) { return; }
    let now = std::time::Instant::now(); demos(a);
    let n = TransitionKind::ALL.len(); if a.left.drawn >= n { return; }
    while a.left.drawn < n && now.elapsed().as_millis() < if seen { 8 } else { 3 } { demo(a, a.left.drawn, 0.45); a.left.drawn += 1; }
    a.ctx.request_repaint();
}
fn demo(a: &mut App, n: usize, x: f64) {
    use kf_engine::scene::*;
    let Some(d) = &a.left.demos else { return };
    let mut vals = [0f32; Param::COUNT]; for q in Param::ALL { vals[*q as usize] = q.spec().default as f32; }
    let c = |c: Color32| [c.r(), c.g(), c.b()];
    let lay = |key: &str, col: [u8; 3], r: (f64, f64, f64, f64), e: bool| Layer { key: key.into(), src: Source::Shape { color: col, ellipse: e }, rect: Rect { cx: r.0, cy: r.1, w: r.2, h: r.3, deg: 0.0 }, crop: [0.0; 4], flip: (false, false), opacity: 1.0, blend: Blend::Normal, vals, mask: Mask::default(), chroma: ChromaKey::default() };
    let full = (96.0, 54.0, 192.0, 108.0);
    let s = Scene { w: 192, h: 108, bg: [0; 3], t: x, items: vec![Item::Transition { a: Some(lay("a", c(mix(d.0.accent, d.0.stage(), 0.25)), full, false)), b: Some(lay("b", c(mix(d.0.panel2, d.0.text, 0.18)), full, false)), kind: TransitionKind::ALL[n].0, p: x, blend: Blend::Normal }] };
    a.prev.comp.draw(&s, &d.2[n], None);
}

fn captions(a: &mut App, ui: &mut Ui, frame: &mut eframe::Frame) {
    let p = a.pal; let w = ui.available_width() - 6.0;
    // Captions are the text clips of tracks named "Captions".
    let tracks: Vec<String> = a.p.tracks.iter().filter(|t| t.name.starts_with("Captions")).map(|t| t.id.clone()).collect();
    let mut v: Vec<_> = a.p.clips.iter().filter(|c| c.is_text() && tracks.contains(&c.track)).cloned().collect();
    v.sort_by(|a, b| a.start.total_cmp(&b.start));
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        let h = (w - 8.0) / 2.0;
        if sized(ui, &p, i::DOWNLOAD_SIMPLE, "Import…", Look::Plain, true, "Read an .srt or .vtt file", 32.0, h).clicked() { a.caption_dialog(frame); }
        if sized(ui, &p, i::PLUS, "New line", Look::Plain, true, "Add a caption at the playhead", 32.0, h).clicked() { new_caption(a, tracks.first().cloned()); }
    });
    if v.is_empty() { ui.add_space(8.0); hint(ui, &p, "Import a subtitle file (.srt or .vtt) that another program made, or write the lines yourself. Every line becomes a text clip on its own Captions track, so you can move, restyle and correct each one."); return; }
    ui.horizontal(|ui| {
        ui.set_max_width(w);
        hint(ui, &p, &if v.len() == 1 { "1 line".into() } else { format!("{} lines", v.len()) });
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.link("Save as .srt…").clicked() {
                let cues: Vec<_> = v.iter().map(|c| captions::Cue { start: c.start, end: c.end(), text: c.text().unwrap().content.clone() }).collect();
                if let Some(f) = rfd::FileDialog::new().set_parent(frame).set_file_name(format!("{}.srt", safety::file_stem(&a.p.name))).add_filter("Captions", &["srt"]).save_file() { let f = safety::with_ext(&f, "srt"); let r = safety::check_output(&f, "srt", &a.dirs.own()).and_then(|_| safety::atomic_write(&f, captions::to_srt(&cues).as_bytes()).map_err(|e| e.to_string())); match r { Ok(()) => a.say("Captions saved", false), Err(e) => a.say(&e, true) } }
            }
            if ui.link("Match style").tip("Gives every caption the look of the selected one").clicked() { same_style(a, &v); }
        });
    });
    let mut seek = None;
    egui::ScrollArea::vertical().id_salt("caps").auto_shrink([false, false]).show_rows(ui, 58.0, v.len(), |ui, range| for c in &v[range] {
        let on = a.sel.contains(&c.id); let live = c.contains(a.t);
        let (r, resp) = ui.allocate_exact_size(vec2(w, 58.0), Sense::click());
        ui.painter().rect_filled(r, 8, if live { mix(p.panel, p.accent, 0.18) } else { mix(p.panel, p.text, 0.035) });
        if on { ui.painter().rect_stroke(r, 8, Stroke::new(1.5, p.accent), StrokeKind::Inside); }
        ui.painter().text(r.min + vec2(9.0, 11.0), Align2::LEFT_CENTER, format!("{}  –  {}", time_fine(c.start), time_fine(c.end())), font(11.0), p.dim());
        let mut s = c.text().unwrap().content.clone();
        // Longer ones are scrolled inside their card.
        let b = Rect::from_min_max(r.min + vec2(9.0, 20.0), r.max - vec2(4.0, 3.0));
        let mut u = ui.new_child(egui::UiBuilder::new().id_salt(("capbox", &c.id)).max_rect(b)); u.set_clip_rect(b.intersect(ui.clip_rect()));
        let e = egui::ScrollArea::vertical().id_salt("in").max_height(b.height()).min_scrolled_height(b.height()).show(&mut u, |ui| ui.add(egui::TextEdit::multiline(&mut s).id_salt(&c.id).desired_rows(2).desired_width(f32::INFINITY).font(font(13.0)).frame(egui::Frame::NONE).margin(vec2(0.0, 1.0)))).inner;
        if e.changed() && a.p.track(&c.track).is_some_and(|t| t.locked) { a.say("That track is locked", true); } else if e.changed() { let id = c.id.clone(); a.edit(Some(&format!("cap{id}")), |p| if let Some(t) = p.clip_mut(&id).and_then(|c| c.text_mut()) { t.content = s.chars().take(MAX_TEXT).collect(); }); }
        if resp.clicked() || e.gained_focus() { seek = Some((c.id.clone(), c.start)); }
    });
    if let Some((id, t)) = seek { a.select(Some(id)); a.seek(t + 0.001); }
}
fn new_caption(a: &mut App, track: Option<String>) {
    let t = a.t;
    let id = a.try_edit(|p| {
        if track.as_ref().and_then(|t| p.track(t)).is_some_and(|t| t.locked) { return Err("That track is locked"); }
        let tr = match track { Some(t) => t, None => { let t = p.add_track(TrackKind::Video)?; p.track_mut(&t).unwrap().name = "Captions".into(); t } };
        // In the look of the line before, between its neighbours.
        let like = p.track_clips(&tr).iter().rev().find(|c| c.start <= t && c.is_text()).map(|c| (***c).clone());
        let start = p.free_start(&tr, t, 0.3, None);
        let room = p.track_clips(&tr).iter().find(|c| c.start >= start).map_or(2.0, |c| (c.start - start).min(2.0));
        let mut c = like.unwrap_or_else(|| { let mut c = Clip::new(&tr, ClipKind::Text { text: TextProps { outline: 22.0, bold: true, ..Default::default() } }, 0.0, 2.0); c.values.set(Param::FontSize, 5.5); c });
        c.id = new_id(); c.start = start; c.duration = room; c.anim = Anim::default(); c.text_mut().unwrap().content = "New caption".into(); c.clamp_fades();
        let id = c.id.clone(); p.clips.push(std::sync::Arc::new(c)); Ok(id)
    });
    if let Some(id) = id { a.select(Some(id)); a.pane = Pane::Main; a.stage.focus_text = true; }
}
fn same_style(a: &mut App, v: &[std::sync::Arc<Clip>]) {
    let Some(m) = a.clip().filter(|c| c.is_text()) else { return a.say("Select the caption whose look you like first", true) };
    let ids: Vec<String> = v.iter().filter(|c| !a.p.track(&c.track).is_some_and(|t| t.locked)).map(|c| c.id.clone()).collect();
    if ids.is_empty() { return a.say("That track is locked", true); }
    a.edit(None, |p| for id in ids { if let Some(c) = p.clip_mut(&id) { let s = c.text().unwrap().content.clone(); c.kind = m.kind.clone(); c.text_mut().unwrap().content = s; c.values = m.values.clone(); c.fade_in = m.fade_in; c.fade_out = m.fade_out; c.clamp_fades(); } });
    a.say("Every caption now looks like the selected one", false);
}
