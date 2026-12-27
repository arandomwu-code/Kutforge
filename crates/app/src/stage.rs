//! The picture with its handles, and the player controls under it.
use crate::app::*;
use crate::theme::*;
use crate::widgets::*;
use eframe::egui::{self, pos2, vec2, Align2, Color32, CornerRadius, CursorIcon, Pos2, Rect, RichText, Sense, Stroke, StrokeKind, Ui, Vec2};
use egui_phosphor::regular as i;
use kf_core::settings::PreviewQuality;
use kf_core::*;
use kf_engine::scene::{clip_rect, Rect as KRect};

#[derive(Clone, Copy, PartialEq, Debug)]
enum Grip { Move, Corner(i8, i8), Turn, Edge(i8, i8) }
struct Drag { grip: Grip, id: String, from: Pos2, rect: KRect, clip: std::sync::Arc<Clip>, lt: f64 }
#[derive(Default)]
pub struct State { drag: Option<Drag>, pub crop: bool, pub guides: bool, pub focus_text: bool, lines: (Option<f32>, Option<f32>), pub picture: Option<Rect>, pub pick_color: bool }
impl State { pub fn dragging(&self) -> bool { self.drag.is_some() } }

pub fn show(a: &mut App, ui: &mut Ui, frame: &mut eframe::Frame) {
    let p = a.pal;
    egui::CentralPanel::default().frame(egui::Frame::new().fill(p.stage())).show(ui, |ui| {
        let all = ui.max_rect();
        let bar = Rect::from_min_max(pos2(all.left(), all.bottom() - 52.0), all.max);
        let area = Rect::from_min_max(all.min, pos2(all.right(), bar.top()));
        let asp = aspect_by_key(&a.p.aspect);
        let k = ((area.width() - 40.0) / asp.w as f32).min((area.height() - 36.0) / asp.h as f32).max(1.0);
        let pic = Rect::from_center_size(area.center(), vec2(asp.w as f32 * k, asp.h as f32 * k));
        // On whole screen pixels, or the picture would be resampled into softness.
        let ppp = ui.ctx().pixels_per_point();
        let snap = |v: f32| (v * ppp).round() / ppp;
        let pic = Rect::from_min_size(pos2(snap(pic.left()), snap(pic.top())), vec2(snap(pic.width()), snap(pic.height())));
        a.stage.picture = Some(pic);
        let q = a.preview_scale();
        let (w, h) = ((pic.width() * ppp * q).round() as u32, (pic.height() * ppp * q).round() as u32);
        a.refresh(w.clamp(2, 3840) / 2 * 2, h.clamp(2, 3840) / 2 * 2);
        let round = CornerRadius::same(10);
        ui.painter().add(egui::Shadow { offset: [0, 6], blur: 26, spread: 0, color: Color32::from_black_alpha(90) }.as_shape(pic, round));
        ui.painter().rect_filled(pic, round, Color32::from_rgb(a.p.background[0], a.p.background[1], a.p.background[2]));
        if let Some((t, _)) = a.tex { ui.painter().add(egui::epaint::RectShape::filled(pic, round, Color32::WHITE).with_texture(t, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)))); }
        if a.stage.guides { let s = Stroke::new(1.0, Color32::from_white_alpha(110)); for k in [0.05, 0.1] { ui.painter().rect_stroke(pic.shrink2(pic.size() * k), 0, s, StrokeKind::Inside); } ui.painter().line_segment([pic.center() - vec2(12.0, 0.0), pic.center() + vec2(12.0, 0.0)], s); ui.painter().line_segment([pic.center() - vec2(0.0, 12.0), pic.center() + vec2(0.0, 12.0)], s); }
        if a.p.clips.is_empty() {
            let c = Color32::from_gray(190);
            ui.painter().text(area.center() - vec2(0.0, 14.0), Align2::CENTER_CENTER, i::FILM_SLATE, font(34.0), c.gamma_multiply(0.7));
            ui.painter().text(area.center() + vec2(0.0, 18.0), Align2::CENTER_CENTER, if a.p.media.is_empty() { "Import a video to begin" } else { "Click a file on the left to put it on the timeline" }, bold(14.0), c);
        }
        grips(a, ui, area, pic);
        if a.player.playing() && a.sync.waiting().is_some_and(|w| w.as_millis() > 200) {
            // Small and in the middle, so that nobody wonders whether it was pressed.
            let c = pic.center(); let now = ui.input(|i| i.time) as f32;
            ui.painter().circle_filled(c, 23.0, Color32::from_black_alpha(130));
            let arc: Vec<egui::Pos2> = (0..=24).map(|k| c + 12.0 * egui::Vec2::angled(now * 6.0 + k as f32 / 24.0 * 4.4)).collect();
            ui.painter().add(egui::Shape::line(arc, Stroke::new(2.6, Color32::from_white_alpha(230))));
        }
        ui.painter().rect_filled(bar, 0, p.panel);
        ui.painter().hline(bar.x_range(), bar.top(), Stroke::new(1.0, p.line()));
        let _ = frame;
        controls(a, ui, bar);
    });
}

fn grips(a: &mut App, ui: &mut Ui, area: Rect, pic: Rect) {
    let p = a.pal;
    let (fw, fh) = (pic.width() as f64, pic.height() as f64);
    let resp = ui.interact(area, ui.scope_id().with("stage"), Sense::click_and_drag());
    let ptr = ui.input(|i| i.pointer.hover_pos());
    let local = |q: Pos2| ((q.x - pic.left()) as f64, (q.y - pic.top()) as f64);
    let scr = |(x, y): (f64, f64)| pos2(pic.left() + x as f32, pic.top() + y as f32);
    if a.stage.pick_color {
        ui.ctx().set_cursor_icon(CursorIcon::Crosshair);
        if resp.clicked() { if let Some(q) = resp.interact_pointer_pos() { pick_color(a, local(q), (fw, fh)); } }
        return;
    }
    if resp.clicked() && a.stage.drag.is_none() {
        if let Some(q) = resp.interact_pointer_pos() { let (x, y) = local(q); let hit = a.prev.pick(&a.p.clone(), a.t, x, y, fw, fh); if hit.as_deref() != a.sel.last().map(|s| s.as_str()) { a.select(hit); a.stage.crop = false; } ui.memory_mut(|m| if let Some(f) = m.focused() { m.surrender_focus(f) }); }
    }
    if resp.double_clicked() && a.clip().is_some_and(|c| c.is_text()) { a.pane = Pane::Main; a.stage.focus_text = true; }
    // The clip being held, else the selected one if it shows right now.
    let Some(c) = a.clip().filter(|c| c.contains(a.t.min(c.end() - 1e-3)) && a.p.track(&c.track).is_some_and(|t| t.kind == TrackKind::Video && !t.locked && !t.hidden)).filter(|c| (c.start - 1e-6..=c.end()).contains(&a.t)) else { a.stage.drag = None; return };
    if a.player.playing() { return; }
    let lt = a.local(&c);
    let Some(r) = clip_rect(&a.p, &c, lt, fw, fh, &mut a.prev.te) else { return };
    let media = c.media_id().is_some();
    if !media { a.stage.crop = false; }
    let crop = a.stage.crop;
    let v = |q: Param| c.param(q, lt) / 100.0;
    let cr = if crop || media { [v(Param::CropLeft), v(Param::CropTop), v(Param::CropRight), v(Param::CropBottom)] } else { [0.0; 4] };
    // The box people see: the visible part.
    let (x0, y0, x1, y1) = (-r.w / 2.0 + r.w * cr[0], -r.h / 2.0 + r.h * cr[1], r.w / 2.0 - r.w * cr[2], r.h / 2.0 - r.h * cr[3]);
    let corner = |sx: i8, sy: i8| scr(r.at(if sx < 0 { x0 } else if sx > 0 { x1 } else { (x0 + x1) / 2.0 }, if sy < 0 { y0 } else if sy > 0 { y1 } else { (y0 + y1) / 2.0 }));
    // Above the box, or inside it where there is no room above.
    let turn = { let (tx, ty) = r.at((x0 + x1) / 2.0, y0 - 26.0); let q = scr((tx, ty)); if area.shrink(8.0).contains(q) { q } else { let (tx, ty) = r.at((x0 + x1) / 2.0, y0 + 26.0); scr((tx, ty)) } };
    let mut spots: Vec<(Grip, Pos2)> = vec![];
    if crop { for (x, y) in [(-1, -1), (0, -1), (1, -1), (1, 0), (1, 1), (0, 1), (-1, 1), (-1, 0)] { spots.push((Grip::Edge(x, y), corner(x, y))); } }
    else { for (x, y) in [(-1, -1), (1, -1), (1, 1), (-1, 1)] { spots.push((Grip::Corner(x, y), corner(x, y))); } spots.push((Grip::Turn, turn)); }
    let near = |q: Pos2| spots.iter().filter(|s| s.1.distance(q) < 12.0).min_by(|a, b| a.1.distance(q).total_cmp(&b.1.distance(q))).map(|s| s.0);
    let inside = |q: Pos2| { let (x, y) = r.local(local(q).0, local(q).1); x >= x0 && x <= x1 && y >= y0 && y <= y1 };
    let over = ptr.filter(|q| area.contains(*q)).and_then(|q| near(q).or_else(|| (!crop && inside(q)).then_some(Grip::Move)));
    if resp.drag_started() {
        let from = ui.input(|i| i.pointer.press_origin()).unwrap_or_default();
        let g = near(from).or_else(|| (!crop && inside(from)).then_some(Grip::Move));
        if let Some(grip) = g { a.hist.seal(); a.stage.drag = Some(Drag { grip, id: c.id.clone(), from, rect: r, clip: c.clone(), lt }); }
        else { let (x, y) = local(from); let hit = a.prev.pick(&a.p.clone(), a.t, x, y, fw, fh); if let Some(h) = hit { a.select(Some(h)); } }
    }
    let mut lines = (None, None);
    if let (true, Some(d), Some(q)) = (resp.dragged(), &a.stage.drag, ptr) {
        let free = ui.input(|i| i.modifiers.command);
        let (id, lt, c0, r0) = (d.id.clone(), d.lt, d.clip.clone(), d.rect);
        let delta = q - d.from;
        let mut set: Vec<(Param, f64)> = vec![];
        match d.grip {
            Grip::Move => {
                let (mut dx, mut dy) = (delta.x as f64, delta.y as f64);
                if ui.input(|i| i.modifiers.shift) { if dx.abs() > dy.abs() { dy = 0.0 } else { dx = 0.0 } }
                // Middle to middle, edge to edge.
                if !free {
                    let (hw, hh) = if r0.deg.rem_euclid(180.0) == 0.0 { (r0.w / 2.0, r0.h / 2.0) } else { (0.0, 0.0) };
                    let fit = |c: f64, half: f64, len: f64| [(len / 2.0, 0.0), (0.0, -half), (len, half)].into_iter().filter(|(_, o)| *o == 0.0 || half > 0.0).map(|(l, o)| (l, l - (c + o))).min_by(|a, b| a.1.abs().total_cmp(&b.1.abs())).filter(|x| x.1.abs() < 6.0);
                    if let Some((l, m)) = fit(r0.cx + dx, hw, fw) { dx += m; lines.0 = Some(pic.left() + l as f32); }
                    if let Some((l, m)) = fit(r0.cy + dy, hh, fh) { dy += m; lines.1 = Some(pic.top() + l as f32); }
                }
                set.push((Param::X, c0.param(Param::X, lt) + dx / fw * 100.0)); set.push((Param::Y, c0.param(Param::Y, lt) + dy / fh * 100.0));
            }
            Grip::Corner(..) => {
                let c = scr((r0.cx, r0.cy)); let k = (q.distance(c) / d.from.distance(c).max(4.0)) as f64;
                let mut s = c0.param(Param::Scale, lt) * k;
                if !free { for x in [100.0, 50.0, 200.0] { if (s - x).abs() < x * 0.015 { s = x; } } }
                set.push((Param::Scale, s.max(1.0)));
            }
            Grip::Turn => {
                let c = scr((r0.cx, r0.cy)); let ang = |v: Vec2| v.y.atan2(v.x).to_degrees() as f64;
                let mut g = c0.param(Param::Rotation, lt) + (ang(q - c) - ang(d.from - c) + 540.0).rem_euclid(360.0) - 180.0;
                if !free { let n = (g / 45.0).round() * 45.0; if (g - n).abs() < 3.0 { g = n; } }
                set.push((Param::Rotation, g));
            }
            Grip::Edge(ex, ey) => {
                let (lx, ly) = r0.local(local(q).0, local(q).1);
                let g = |q: Param| c0.param(q, lt);
                if ex < 0 { set.push((Param::CropLeft, ((lx / r0.w + 0.5) * 100.0).clamp(0.0, 95.0 - g(Param::CropRight)))); }
                if ex > 0 { set.push((Param::CropRight, ((0.5 - lx / r0.w) * 100.0).clamp(0.0, 95.0 - g(Param::CropLeft)))); }
                if ey < 0 { set.push((Param::CropTop, ((ly / r0.h + 0.5) * 100.0).clamp(0.0, 95.0 - g(Param::CropBottom)))); }
                if ey > 0 { set.push((Param::CropBottom, ((0.5 - ly / r0.h) * 100.0).clamp(0.0, 95.0 - g(Param::CropTop)))); }
            }
        }
        let tol = a.key_reach();
        a.edit(Some("stage"), |p| if let Some(c) = p.clip_mut(&id) { for (q, v) in set { c.set_param(q, lt, (v * 100.0).round() / 100.0, tol); } });
        ui.ctx().request_repaint();
    }
    a.stage.lines = lines;
    // Escape: as if nothing had been dragged. (Asked first: the window library ends the drag by itself then.)
    if a.stage.drag.is_some() && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) { let d = a.stage.drag.take().unwrap(); a.hist.seal(); if a.p.clip(&d.id).is_some_and(|c| **c != *d.clip) { a.undo(false); } }
    if resp.drag_stopped() { a.stage.drag = None; a.hist.seal(); }
    // ---- drawing ----
    if crop {
        let (hw, hh) = (r.w / 2.0, r.h / 2.0); let pt = ui.painter().with_clip_rect(pic);
        for (ax, ay, bx, by) in [(-hw, -hh, hw, y0), (-hw, y1, hw, hh), (-hw, y0, x0, y1), (x1, y0, hw, y1)] { if bx - ax > 0.01 && by - ay > 0.01 { pt.add(egui::Shape::convex_polygon([(ax, ay), (bx, ay), (bx, by), (ax, by)].map(|(x, y)| scr(r.at(x, y))).to_vec(), Color32::from_black_alpha(165), Stroke::NONE)); } }
    }
    let held = a.stage.drag.as_ref().map(|d| d.grip);
    ui.ctx().set_cursor_icon(match held.or(over) {
        Some(Grip::Move) => if held.is_some() { CursorIcon::Grabbing } else { CursorIcon::Grab }, Some(Grip::Corner(x, y) | Grip::Edge(x, y)) if x != 0 && y != 0 => if (x == y) == (r.deg.rem_euclid(180.0) < 90.0) { CursorIcon::ResizeNwSe } else { CursorIcon::ResizeNeSw },
        Some(Grip::Edge(0, _)) => CursorIcon::ResizeVertical, Some(Grip::Edge(..)) => CursorIcon::ResizeHorizontal, Some(Grip::Turn) => CursorIcon::Alias, _ => return paint(ui, area, &p, &spots, None, crop, turn, corner(0, -1), a.stage.lines, [corner(-1, -1), corner(1, -1), corner(1, 1), corner(-1, 1)], &r, scr),
    });
    paint(ui, area, &p, &spots, held.or(over), crop, turn, corner(0, -1), a.stage.lines, [corner(-1, -1), corner(1, -1), corner(1, 1), corner(-1, 1)], &r, scr);
}
#[allow(clippy::too_many_arguments)]
fn paint(ui: &Ui, area: Rect, p: &Pal, spots: &[(Grip, Pos2)], hot: Option<Grip>, crop: bool, turn: Pos2, top: Pos2, lines: (Option<f32>, Option<f32>), bx: [Pos2; 4], r: &KRect, scr: impl Fn((f64, f64)) -> Pos2) {
    let pt = ui.painter().with_clip_rect(area);
    if crop { let full = [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)].map(|(x, y)| scr(r.at(x * r.w / 2.0, y * r.h / 2.0))); dashed(&pt, &full, Stroke::new(1.0, Color32::from_white_alpha(120))); }
    // Dark under light: visible on any picture.
    dashed(&pt, &bx, Stroke::new(2.5, Color32::from_black_alpha(90)));
    dashed(&pt, &bx, Stroke::new(1.3, if crop { Color32::WHITE } else { mix(p.accent, Color32::WHITE, 0.25) }));
    if !crop { pt.line_segment([top, turn], Stroke::new(1.3, mix(p.accent, Color32::WHITE, 0.25))); }
    for (g, c) in spots { if *g == Grip::Turn { pt.circle(*c, if hot == Some(*g) { 6.5 } else { 5.5 }, p.accent, Stroke::new(2.0, Color32::WHITE)); } else { knob(&pt, *c, p, hot == Some(*g)); } }
    let s = Stroke::new(1.0, Color32::from_rgb(255, 80, 160));
    if let Some(x) = lines.0 { pt.vline(x, area.y_range(), s); } if let Some(y) = lines.1 { pt.hline(area.x_range(), y, s); }
}

/// Takes the green-screen colour from the picture itself.
fn pick_color(a: &mut App, at: (f64, f64), size: (f64, f64)) {
    a.stage.pick_color = false;
    let Some(c) = a.clip() else { return };
    // The clip alone and unkeyed, small.
    let mut q = (*a.p).clone(); q.clips.retain(|x| x.id == c.id); if let Some(x) = q.clip_mut(&c.id) { x.chroma.on = false; }
    let (w, h) = (480u32, (480.0 * size.1 / size.0) as u32 / 2 * 2);
    let mut probe = kf_engine::gpu::Readback::new(&a.prev.comp, w, h, false, 1);
    struct One(Option<kf_engine::ff::Frame>, Option<std::sync::Arc<kf_engine::scene::Still>>);
    impl kf_engine::scene::Pictures for One { fn video(&mut self, _: &Clip) -> Option<kf_engine::ff::Frame> { self.0.clone() } fn still(&mut self, _: &Media) -> Option<std::sync::Arc<kf_engine::scene::Still>> { self.1.clone() } }
    let Some(m) = a.p.clip_media(&c).cloned() else { return };
    let mut one = One(None, None);
    if m.kind == MediaKind::Image { one.1 = kf_engine::stills::load(&m.path, 1920).ok().map(Into::into); }
    else { let mut l = kf_engine::lanes::Lanes::new(false, 64 << 20); l.ask(&[kf_engine::export::want(&c, &m, a.t - c.start, false)]); one.0 = l.wait(&c.id, std::time::Duration::from_secs(5)).ok(); }
    let sc = kf_engine::scene::build(&q, a.t, w, h, &mut a.prev.te, &mut one);
    let mut px = vec![]; probe.send(&mut a.prev.comp, &sc, None);
    if probe.receive(&a.prev.comp, &mut px).is_err() { return; }
    let (x, y) = ((at.0 / size.0 * w as f64) as i64, (at.1 / size.1 * h as f64) as i64);
    let mut s = [0u32; 3]; let mut n = 0;
    for yy in y - 2..=y + 2 { for xx in x - 2..=x + 2 { if xx >= 0 && yy >= 0 && xx < w as i64 && yy < h as i64 { let o = ((yy * w as i64 + xx) * 4) as usize; for k in 0..3 { s[k] += px[o + k] as u32; } n += 1; } } }
    if n == 0 { return; }
    let id = c.id.clone(); let col = s.map(|v| (v / n) as u8);
    a.edit(None, |p| if let Some(c) = p.clip_mut(&id) { c.chroma.on = true; c.chroma.color = col; });
}

fn controls(a: &mut App, ui: &mut Ui, bar: Rect) {
    let p = a.pal;
    let mut mid = ui.new_child(egui::UiBuilder::new().max_rect(Rect::from_center_size(bar.center(), vec2(330.0, 40.0))).layout(egui::Layout::left_to_right(egui::Align::Center)));
    mid.spacing_mut().item_spacing.x = 5.0;
    let narrow = bar.width() < 640.0;
    let parts = if narrow { 210.0 } else { 268.0 };
    mid.add_space((330.0 - parts) / 2.0);
    if icon(&mut mid, &p, i::SKIP_BACK, "Previous cut or marker (Up)").clicked() { a.jump_edit(false); }
    if !narrow && icon(&mut mid, &p, i::REWIND, "Back 5 seconds (Ctrl+Left)").clicked() { let t = a.t; a.seek(t - 5.0); }
    if icon(&mut mid, &p, i::CARET_LEFT, "One frame back (Left)").clicked() { a.step(-1.0); }
    let playing = a.player.playing();
    let (r, resp) = mid.allocate_exact_size(vec2(42.0, 42.0), Sense::click());
    mid.painter().circle_filled(r.center(), if resp.hovered() { 21.0 } else { 20.0 }, if resp.is_pointer_button_down_on() { mix(p.accent, p.text, 0.2) } else { p.accent });
    mid.painter().text(r.center() + vec2(if playing { 0.0 } else { 1.0 }, 0.0), Align2::CENTER_CENTER, if playing { egui_phosphor::fill::PAUSE } else { egui_phosphor::fill::PLAY }, egui::FontId::new(19.0, fill_icons()), p.accent_text);
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, if playing { "Pause" } else { "Play" }));
    if resp.tip("Play or pause (Space)").on_hover_cursor(CursorIcon::PointingHand).clicked() { a.toggle_play(); }
    if icon(&mut mid, &p, i::CARET_RIGHT, "One frame forward (Right)").clicked() { a.step(1.0); }
    if !narrow && icon(&mut mid, &p, i::FAST_FORWARD, "Forward 5 seconds (Ctrl+Right)").clicked() { let t = a.t; a.seek(t + 5.0); }
    if icon(&mut mid, &p, i::SKIP_FORWARD, "Next cut or marker (Down)").clicked() { a.jump_edit(true); }

    let mut l = ui.new_child(egui::UiBuilder::new().max_rect(Rect::from_min_max(bar.min + vec2(18.0, 0.0), pos2(bar.center().x - parts / 2.0, bar.bottom()))).layout(egui::Layout::left_to_right(egui::Align::Center)));
    let tm = RichText::new(format!("{} ", time_fine(a.t))).font(bold(14.0));
    l.spacing_mut().item_spacing.x = 0.0;
    l.add(egui::Label::new(tm)); let whole = l.painter().layout_no_wrap(format!("/ {}", time_fine(a.p.duration())), font(13.0), p.dim());
    // Half a number says nothing: in a narrow window only the time you are at is shown.
    if whole.size().x <= l.available_width() { l.label(whole); }
    let mut r = ui.new_child(egui::UiBuilder::new().max_rect(Rect::from_min_max(pos2(bar.center().x + parts / 2.0, bar.top()), bar.max - vec2(16.0, 0.0))).layout(egui::Layout::right_to_left(egui::Align::Center)));
    r.spacing_mut().item_spacing.x = 4.0;
    let q = [(PreviewQuality::Auto, "Auto"), (PreviewQuality::Full, "Full"), (PreviewQuality::Half, "Half"), (PreviewQuality::Quarter, "Quarter")];
    let now = a.p.aspect.clone();
    egui::ComboBox::from_id_salt("aspect").selected_text(now.clone()).width(68.0).show_ui(&mut r, |ui| for x in &ASPECTS { if ui.selectable_label(x.key == now, x.label).clicked() { a.edit(None, |p| { p.aspect = x.key.into(); p.aspect_chosen = true; }); } }).response.tip("Shape of the picture");
    if bar.width() > 760.0 { egui::ComboBox::from_id_salt("pq").selected_text(q.iter().find(|x| x.0 == a.set.preview_quality).unwrap().1).width(72.0).show_ui(&mut r, |ui| for (v, s) in q { if ui.selectable_label(a.set.preview_quality == v, s).clicked() { a.set.preview_quality = v; a.save_settings(); } }).response.tip("Preview sharpness. Lower it if playback stutters; the export is always full quality."); }
    if bar.width() > 430.0 && button(&mut r, &p, i::REPEAT, "", if a.looping { Look::On } else { Look::Quiet }, true, "Play in a loop").clicked() { a.looping = !a.looping; if a.player.playing() { a.play(); } }
}
