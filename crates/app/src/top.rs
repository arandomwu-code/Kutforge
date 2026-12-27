//! The bar at the top: menus, project name, undo, export.
use crate::app::*;
use crate::theme::*;
use crate::widgets::*;
use eframe::egui::{self, vec2, Align, Color32, Layout, RichText, Ui};
use egui_phosphor::regular as i;
use std::time::Instant;

fn item(ui: &mut Ui, label: &str, key: &str, on: bool) -> bool {
    let r = ui.add_enabled(on, egui::Button::new(label).shortcut_text(key).min_size(vec2(236.0, 26.0)).frame_when_inactive(false));
    if r.clicked() { ui.close(); true } else { false }
}
pub const BAR: f32 = 34.0;
const WIN: f32 = 42.0;
/// Kutforge's own title bar, as in Kutforge 4: icon, name, menus, and room to
/// drag the window by. The three buttons at its end are `window_parts`.
pub fn bar(a: &mut App, ui: &mut Ui, frame: Option<&mut eframe::Frame>) {
    let p = a.pal;
    egui::Panel::top("bar").exact_size(BAR).resizable(false).show_separator_line(false).frame(egui::Frame::new().fill(p.panel2)).show(ui, |ui| {
        let b = ui.max_rect(); ui.painter().hline(b.x_range(), b.bottom() - 0.5, egui::Stroke::new(1.0, p.line()));
        let mut from = b.left() + 120.0;
        ui.horizontal_centered(|ui| {
            ui.spacing_mut().item_spacing.x = 1.0;
            ui.add_space(10.0);
            if let Some(t) = &a.icon_tex { ui.add(egui::Image::new(t).fit_to_exact_size(vec2(17.0, 17.0))); }
            ui.add_space(7.0);
            ui.label(RichText::new(kf_core::APP).font(egui::FontId::new(13.0, display())).color(p.brand));
            ui.add_space(9.0);
            if let Some(f) = frame { menus(a, ui, f); }
            from = ui.cursor().left() + 4.0;
        });
        window_parts(a, ui.ctx(), from);
    });
}
/// Minimize, maximize, close, dragging by the bar and resizing by the edges.
/// They lie above everything: a dialog must not keep anybody from closing or
/// moving the window.
fn window_parts(a: &App, ctx: &egui::Context, from: f32) {
    use egui::{pos2, Rect, Sense, Stroke, ViewportCommand as V};
    let p = a.pal; let scr = ctx.content_rect();
    let (max, full) = ctx.input(|i| (i.viewport().maximized.unwrap_or(false), i.viewport().fullscreen.unwrap_or(false)));
    let area = |id: &str, r: Rect| egui::Area::new(egui::Id::unique(id)).order(egui::Order::Tooltip).fixed_pos(r.min).constrain(false);
    let flip = || { if full { ctx.send_viewport_cmd(V::Fullscreen(false)); } else { ctx.send_viewport_cmd(V::Maximized(!max)); } };
    let drag = Rect::from_min_max(pos2(from, scr.top()), pos2(scr.right() - WIN * 3.0, scr.top() + BAR - 1.0));
    if drag.width() > 8.0 { area("win-drag", drag).show(ctx, |ui| {
        let (_, r) = ui.allocate_exact_size(drag.size(), Sense::click_and_drag());
        if r.double_clicked() { flip(); } else if r.drag_started_by(egui::PointerButton::Primary) && !full { ctx.send_viewport_cmd(V::StartDrag); }
    }); }
    let btns = Rect::from_min_max(pos2(scr.right() - WIN * 3.0, scr.top()), pos2(scr.right(), scr.top() + BAR - 1.0));
    area("win-buttons", btns).show(ctx, |ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        ui.horizontal(|ui| for (k, name) in [(0, "Minimize"), (1, if max || full { "Restore" } else { "Maximize" }), (2, "Close")] {
            let (r, resp) = ui.allocate_exact_size(vec2(WIN, BAR - 1.0), Sense::click());
            let hot = resp.hovered(); let pt = ui.painter();
            if hot { pt.rect_filled(r, 0, if k == 2 { Color32::from_rgb(0xe5, 0x48, 0x4d) } else { p.ink(if resp.is_pointer_button_down_on() { 0.14 } else { 0.08 }) }); }
            let s = Stroke::new(1.1, if hot && k == 2 { Color32::WHITE } else { p.ink(0.82) });
            // On whole pixels: thin lines stay crisp.
            let ppp = ctx.pixels_per_point(); let c = pos2((r.center().x * ppp).floor() / ppp + 0.5 / ppp, (r.center().y * ppp).floor() / ppp + 0.5 / ppp);
            match k {
                0 => { pt.hline(c.x - 5.0..=c.x + 5.0, c.y, s); }
                1 if max || full => {
                    pt.rect_stroke(Rect::from_min_max(c + vec2(-5.0, -3.0), c + vec2(3.0, 5.0)), 1, s, egui::StrokeKind::Middle);
                    pt.line_segment([c + vec2(-2.0, -5.0), c + vec2(5.0, -5.0)], s); pt.line_segment([c + vec2(5.0, -5.0), c + vec2(5.0, 2.0)], s);
                }
                1 => { pt.rect_stroke(Rect::from_center_size(c, vec2(10.0, 10.0)), 1, s, egui::StrokeKind::Middle); }
                _ => { pt.line_segment([c - vec2(5.0, 5.0), c + vec2(5.0, 5.0)], s); pt.line_segment([c + vec2(-5.0, 5.0), c + vec2(5.0, -5.0)], s); }
            }
            resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, name));
            if resp.clicked() { match k { 0 => ctx.send_viewport_cmd(V::Minimized(true)), 1 => flip(), _ => ctx.send_viewport_cmd(V::Close) } }
        });
    });
    // Without the system's frame the edges are ours too.
    if max || full { return; }
    use egui::{viewport::ResizeDirection as D, CursorIcon as C};
    const E: f32 = 5.0; const K: f32 = 14.0;
    for (id, r) in [("win-n", Rect::from_min_max(scr.min, pos2(scr.right(), scr.top() + 4.0))), ("win-s", Rect::from_min_max(pos2(scr.left(), scr.bottom() - E), scr.max)), ("win-w", Rect::from_min_max(scr.min, pos2(scr.left() + E, scr.bottom()))), ("win-e", Rect::from_min_max(pos2(scr.right() - E, scr.top()), scr.max))] {
        area(id, r).show(ctx, |ui| {
            let (_, resp) = ui.allocate_exact_size(r.size(), Sense::drag());
            let Some(q) = ctx.input(|i| i.pointer.interact_pos()).filter(|_| resp.hovered() || resp.is_pointer_button_down_on()) else { return };
            let (n, s, w, e) = (q.y < scr.top() + K, q.y > scr.bottom() - K, q.x < scr.left() + K, q.x > scr.right() - K);
            let (d, c) = match (n, s, w, e) { (true, _, true, _) => (D::NorthWest, C::ResizeNwSe), (true, _, _, true) => (D::NorthEast, C::ResizeNeSw), (_, true, true, _) => (D::SouthWest, C::ResizeNeSw), (_, true, _, true) => (D::SouthEast, C::ResizeNwSe), (true, ..) => (D::North, C::ResizeVertical), (_, true, ..) => (D::South, C::ResizeVertical), (_, _, true, _) => (D::West, C::ResizeHorizontal), _ => (D::East, C::ResizeHorizontal) };
            ctx.set_cursor_icon(c);
            if resp.is_pointer_button_down_on() && ctx.input(|i| i.pointer.primary_pressed()) { ctx.send_viewport_cmd(V::BeginResize(d)); }
        });
    }
}

/// Under it: the project's name, undo, and what one reaches for most.
pub fn show(a: &mut App, ui: &mut Ui, frame: &mut eframe::Frame) {
    bar(a, ui, Some(frame));
    let p = a.pal;
    egui::Panel::top("top").exact_size(54.0).resizable(false).show_separator_line(false).frame(egui::Frame::new().fill(p.panel2).inner_margin(egui::Margin::symmetric(16, 0))).show(ui, |ui| {
        let b = ui.max_rect(); ui.painter().hline(b.x_range().expand(16.0), b.bottom() - 0.5, egui::Stroke::new(1.0, p.line()));
        ui.horizontal_centered(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            let wide = ui.available_width() > 1080.0;
            let mut name = a.p.name.clone();
            let r = ui.scope(|ui| {
                let f = p.field(); let ws = &mut ui.visuals_mut().widgets; for w in [&mut ws.inactive, &mut ws.hovered] { w.corner_radius = egui::CornerRadius::same(10); w.bg_fill = f; }
                ui.add_sized(vec2(if wide { 232.0 } else { 180.0 }, 33.0), egui::TextEdit::singleline(&mut name).char_limit(100).font(egui::FontId::new(15.0, display())).margin(vec2(11.0, 7.0))).tip("Project name")
            }).inner;
            if r.changed() { a.edit(Some("name"), |p| p.name = name); }
            if r.lost_focus() { a.hist.seal(); if a.p.name.trim().is_empty() { a.edit(None, |p| p.name = "My Video".into()); } }
            for (ic, tip, on, redo) in [(i::ARROW_COUNTER_CLOCKWISE, "Undo (Ctrl+Z)", a.hist.can_undo(), false), (i::ARROW_CLOCKWISE, "Redo (Ctrl+Shift+Z)", a.hist.can_redo(), true)] { if sized(ui, &p, ic, "", Look::Plain, on, tip, 32.0, 0.0).clicked() { a.undo(redo); } }
            let (st, col) = status(a);
            if !st.is_empty() { ui.add_space(2.0); ui.label(RichText::new(st).font(font(12.0)).color(col)); }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                if let Some(e) = &a.export {
                    let pr = e.progress.lock().unwrap().clone();
                    if sized(ui, &p, i::EXPORT, &format!("Exporting {:.0}%", overall(&pr) * 100.0), Look::Main, true, "Show the export", 33.0, 136.0).clicked() { a.dialog = Dialog::Export; }
                } else if sized(ui, &p, "", "Export", Look::Hero, true, "Save the finished video (Ctrl+E)", 33.0, 88.0).clicked() { a.dialog = Dialog::Export; }
                let l = |s: &'static str| if wide { s } else { "" };
                if sized(ui, &p, i::GEAR, l("Settings"), Look::Plain, true, "Settings", 32.0, 0.0).clicked() { a.dialog = Dialog::Settings; }
                if sized(ui, &p, i::KEYBOARD, l("Shortcuts"), Look::Plain, true, "Keyboard shortcuts (?)", 32.0, 0.0).clicked() { a.dialog = Dialog::Shortcuts; }
                if sized(ui, &p, i::CIRCLE_HALF, l("Theme"), Look::Plain, true, "Theme and icon colour", 32.0, 0.0).clicked() { a.dialog = Dialog::Theme; }
            });
        });
    });
}
pub fn overall(p: &kf_engine::export::Progress) -> f64 { use kf_engine::export::Phase::*; match p.phase { Starting => 0.0, Sound => p.done * 0.05, Picture => 0.05 + p.done * 0.94, Finishing => 0.99 } }

fn status(a: &App) -> (String, Color32) {
    let d = a.pal.dim();
    match a.saved {
        Saved::Never => (String::new(), d), Saved::Saving => ("Saving…".into(), d), Saved::Failed => ("Autosave failed".into(), a.pal.danger()),
        Saved::At(t) => { let s = Instant::now().duration_since(t).as_secs(); a.ctx.request_repaint_after(std::time::Duration::from_secs(20)); (if s < 60 { "Autosaved just now".into() } else if s < 3600 { format!("Autosaved {}m ago", s / 60) } else { format!("Autosaved {}h ago", s / 3600) }, d) }
    }
}

fn menus(a: &mut App, ui: &mut Ui, frame: &mut eframe::Frame) {
    ui.style_mut().visuals.widgets.inactive.weak_bg_fill = Color32::TRANSPARENT;
    ui.style_mut().visuals.widgets.inactive.bg_stroke = egui::Stroke::NONE;
    ui.spacing_mut().button_padding = vec2(9.0, 4.0);
    ui.style_mut().text_styles.insert(egui::TextStyle::Button, font(12.5));
    let has = !a.sel.is_empty();
    ui.menu_button("File", |ui| {
        if item(ui, "New project", "Ctrl+N", true) { a.replace(Next::New, frame); }
        if item(ui, "Open project…", "Ctrl+O", true) { a.replace(Next::Pick, frame); }
        ui.menu_button("Open recent", |ui| {
            let v = a.set.recent.clone();
            if v.is_empty() { ui.add_enabled(false, egui::Button::new("Nothing yet")); }
            for f in v { let n = f.file_stem().map(|s| s.to_string_lossy().trim_end_matches(".kutforgeproj").to_owned()).unwrap_or_default(); if ui.add(egui::Button::new(n).min_size(vec2(200.0, 26.0)).frame_when_inactive(false)).tip(f.display().to_string()).clicked() { ui.close(); if f.is_file() { a.replace(Next::Open(f), frame); } else { a.set.recent.retain(|x| *x != f); a.save_settings(); a.say("That project is no longer there", true); } } }
            if !a.set.recent.is_empty() { ui.separator(); if item(ui, "Clear this list", "", true) { a.set.recent.clear(); a.save_settings(); } }
        });
        ui.separator();
        if item(ui, "Save project", "Ctrl+S", true) { a.save(frame, false); }
        if item(ui, "Save project as…", "Ctrl+Shift+S", true) { a.save(frame, true); }
        if item(ui, "Older versions…", "", true) { a.dialog = Dialog::Versions; }
        ui.separator();
        if item(ui, "Save with all media (package)…", "", a.busy.is_none()) { a.pack(frame); }
        if item(ui, "Open a package…", "", a.busy.is_none()) { a.replace(Next::Unpack, frame); }
        ui.separator();
        if item(ui, "Import media…", "Ctrl+I", true) { a.import_dialog(frame); }
        if item(ui, "Export…", "Ctrl+E", true) { a.dialog = Dialog::Export; }
        ui.separator();
        if item(ui, "Quit", "", true) { a.ctx.send_viewport_cmd(egui::ViewportCommand::Close); }
    });
    ui.menu_button("Edit", |ui| {
        if item(ui, "Undo", "Ctrl+Z", a.hist.can_undo()) { a.undo(false); }
        if item(ui, "Redo", "Ctrl+Shift+Z", a.hist.can_redo()) { a.undo(true); }
        ui.separator();
        if item(ui, "Cut", "Ctrl+X", has) { a.copy(); a.delete(false); }
        if item(ui, "Copy", "Ctrl+C", has) { a.copy(); }
        if item(ui, "Paste at playhead", "Ctrl+V", !a.clipboard.is_empty()) { a.paste(); }
        if item(ui, "Duplicate", "Ctrl+D", has) { a.duplicate(); }
        if item(ui, "Select all", "Ctrl+A", !a.p.clips.is_empty()) { a.sel = a.p.clips.iter().map(|c| c.id.clone()).collect(); }
        ui.separator();
        if item(ui, "Split at playhead", "S", true) { a.split(); }
        if item(ui, "Delete", "Del", has) { a.delete(false); }
        if item(ui, "Delete and close the gap", "Shift+Del", has) { a.delete(true); }
        ui.separator();
        if item(ui, "Mark start of range", "I", true) { a.mark_range(false); }
        if item(ui, "Mark end of range", "O", true) { a.mark_range(true); }
        let r = a.p.range;
        if item(ui, "Cut the range out of every track", "", r.is_some()) { if let Some((x, y)) = r { a.try_edit(|p| { p.delete_range(x, y)?; p.range = None; Ok(()) }); a.seek(x); } }
        if item(ui, "Clear range", "X", r.is_some()) { a.edit(None, |p| p.range = None); }
    });
    ui.menu_button("View", |ui| {
        if item(ui, "Zoom in", "+", true) { a.tl.zoom_by(1.25, a.t); }
        if item(ui, "Zoom out", "-", true) { a.tl.zoom_by(0.8, a.t); }
        if item(ui, "Fit the whole timeline", "\\", true) { a.tl.fit = true; }
        ui.separator();
        let full = a.ctx.input(|i| i.viewport().fullscreen.unwrap_or(false));
        if item(ui, if full { "Leave full screen" } else { "Full screen" }, "F11", true) { a.ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(!full)); }
        if item(ui, if a.stage.guides { "Hide safe-area guides" } else { "Show safe-area guides" }, "", true) { a.stage.guides = !a.stage.guides; }
    });
    ui.menu_button("Help", |ui| {
        if item(ui, "Keyboard shortcuts", "?", true) { a.dialog = Dialog::Shortcuts; }
        if item(ui, "Kutforge website", "", true) { a.ctx.open_url(egui::OpenUrl::new_tab(crate::dialogs::SITE)); }
        ui.separator();
        ui.add_enabled(false, egui::Button::new(format!("Kutforge {}", env!("CARGO_PKG_VERSION"))).frame(false));
    });
}
