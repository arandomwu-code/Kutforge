//! Kutforge's own controls, drawn alike everywhere.
use crate::theme::*;
use eframe::egui::{self, pos2, vec2, Align2, Color32, CornerRadius, CursorIcon, FontId, Pos2, Rect, Response, Sense, Stroke, StrokeKind, Ui, Vec2};

pub fn font(size: f32) -> FontId { FontId::proportional(size) }
pub fn bold(size: f32) -> FontId { FontId::new(size, semibold()) }

#[derive(Clone, Copy, PartialEq)]
pub enum Look { Plain, /** the one main action */ Main, /** Main, in the lettering of the name */ Hero, /** switched on */ On, /** no outline until hovered */ Quiet, Danger }

/// An icon, a label, or both, in a rounded box.
pub fn button(ui: &mut Ui, p: &Pal, icon: &str, label: &str, look: Look, enabled: bool, tip: &str) -> Response { sized(ui, p, icon, label, look, enabled, tip, 30.0, 0.0) }
#[allow(clippy::too_many_arguments)]
pub fn sized(ui: &mut Ui, p: &Pal, icon: &str, label: &str, look: Look, enabled: bool, tip: &str, h: f32, min_w: f32) -> Response {
    let (fi, ft) = (font(if label.is_empty() { h * 0.55 } else { 16.0f32.min(h * 0.55) }), match look { Look::Main => bold(13.5), Look::Hero => FontId::new(14.0, display()), _ => font(13.5) });
    let col = match look { Look::Main | Look::Hero | Look::On if enabled => p.accent_text, Look::Danger => p.danger(), _ => p.text };
    let gi = (!icon.is_empty()).then(|| ui.painter().layout_no_wrap(icon.into(), fi, col));
    let gt = (!label.is_empty()).then(|| ui.painter().layout_no_wrap(label.into(), ft, col));
    let (wi, wt) = (gi.as_ref().map_or(0.0, |g| g.size().x), gt.as_ref().map_or(0.0, |g| g.size().x));
    let inner = wi + wt + if gi.is_some() && gt.is_some() { 7.0 } else { 0.0 };
    let w = (inner + if gt.is_some() { 28.0 } else { 0.0 }).max(h).max(min_w);
    let (r, resp) = ui.allocate_exact_size(vec2(w, h), if enabled { Sense::click() } else { Sense::hover() });
    if ui.is_rect_visible(r) {
        let hot = enabled && resp.hovered(); let down = enabled && resp.is_pointer_button_down_on();
        let (fill, line) = match look {
            Look::Main | Look::Hero if !enabled => (mix(p.panel, p.text, 0.25), Color32::TRANSPARENT),
            Look::Main | Look::Hero | Look::On => (mix(p.accent, p.text, if down { 0.18 } else if hot { 0.09 } else { 0.0 }), Color32::TRANSPARENT),
            Look::Quiet => (if down { mix(p.panel, p.text, 0.13) } else if hot { p.hover() } else { Color32::TRANSPARENT }, Color32::TRANSPARENT),
            _ => (mix(p.field(), p.text, if down { 0.12 } else if hot { 0.05 } else { 0.0 }), if hot { mix(p.line(), p.text, 0.25) } else { p.line() }),
        };
        let a = if enabled { 1.0 } else { 0.45 };
        let pt = ui.painter();
        let round = CornerRadius::same((h / 2.0) as u8);
        pt.rect(r, round, fill.gamma_multiply(a), Stroke::new(1.0, line.gamma_multiply(a)), StrokeKind::Inside);
        if resp.has_focus() { pt.rect_stroke(r.expand(2.0), CornerRadius::same((h / 2.0) as u8 + 2), Stroke::new(1.5, p.accent), StrokeKind::Outside); }
        let mut x = r.center().x - inner / 2.0;
        if let Some(g) = gi { pt.galley_with_override_text_color(pos2(x, r.center().y - g.size().y / 2.0), g, col.gamma_multiply(a)); x += wi + 7.0; }
        if let Some(g) = gt { pt.galley_with_override_text_color(pos2(x, r.center().y - g.size().y / 2.0), g, col.gamma_multiply(a)); }
    }
    let name = if label.is_empty() { tip } else { label }.to_owned();
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, &name));
    let resp = if enabled { resp.on_hover_cursor(CursorIcon::PointingHand) } else { resp };
    if tip.is_empty() { resp } else { resp.tip(tip) }
}
pub fn icon(ui: &mut Ui, p: &Pal, icon: &str, tip: &str) -> Response { button(ui, p, icon, "", Look::Quiet, true, tip) }

/// A row of choices of which one is on.
pub fn segments<T: PartialEq + Copy>(ui: &mut Ui, p: &Pal, now: T, all: &[(T, &str)], full: bool) -> Option<T> {
    let mut picked = None;
    let n = all.len() as f32;
    let widths: Vec<f32> = all.iter().map(|(_, l)| ui.painter().layout_no_wrap(l.to_string(), font(13.0), p.text).size().x + 22.0).collect();
    let total = if full { ui.available_width() } else { widths.iter().sum() };
    // Too narrow for one row: wrap onto more.
    let need: f32 = widths.iter().sum();
    if full && need > total + 1.0 {
        ui.horizontal_wrapped(|ui| { ui.spacing_mut().item_spacing = vec2(5.0, 5.0); for (v, l) in all { if sized(ui, p, "", l, if *v == now { Look::On } else { Look::Plain }, true, "", 27.0, 0.0).clicked() { picked = Some(*v); } } });
        return picked;
    }
    let (r, _) = ui.allocate_exact_size(vec2(total, 29.0), Sense::hover());
    ui.painter().rect(r, CornerRadius::same(14), mix(p.panel, p.text, 0.05), Stroke::new(1.0, p.line()), StrokeKind::Inside);
    let mut x = r.left();
    for (i, (v, l)) in all.iter().enumerate() {
        let w = if full { widths[i] + (total - need) / n } else { widths[i] };
        let c = Rect::from_min_size(pos2(x, r.top()), vec2(w, r.height())); x += w;
        let resp = ui.interact(c, ui.scope_id().with(("seg", i, l)), Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
        let on = *v == now;
        if on { ui.painter().rect_filled(c.shrink(2.5), CornerRadius::same(12), p.accent); } else if resp.hovered() { ui.painter().rect_filled(c.shrink(2.5), CornerRadius::same(12), p.hover()); }
        ui.painter().text(c.center(), Align2::CENTER_CENTER, l, font(13.0), if on { p.accent_text } else { p.text });
        resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, on, *l));
        if resp.clicked() && !on { picked = Some(*v); }
    }
    picked
}

pub fn toggle(ui: &mut Ui, p: &Pal, on: bool, label: &str, hint: &str) -> bool {
    let w = ui.available_width();
    let gl = ui.painter().layout(label.into(), font(13.5), p.text, w - 48.0);
    let gh = (!hint.is_empty()).then(|| ui.painter().layout(hint.into(), font(11.5), p.dim(), w - 48.0));
    let h = (gl.size().y + gh.as_ref().map_or(0.0, |g| g.size().y + 2.0)).max(22.0) + 4.0;
    let (r, resp) = ui.allocate_exact_size(vec2(w, h), Sense::click());
    let t = ui.ctx().animate_bool(resp.id, on);
    let k = Rect::from_min_size(pos2(r.right() - 38.0, r.top() + 3.0), vec2(36.0, 20.0));
    ui.painter().rect_filled(k, CornerRadius::same(10), mix(mix(p.panel, p.text, 0.25), p.accent, t));
    ui.painter().circle_filled(pos2(egui::lerp(k.left() + 10.0..=k.right() - 10.0, t), k.center().y), 7.5, Color32::WHITE);
    let y = gl.size().y;
    ui.painter().galley(r.min + vec2(0.0, 2.0), gl, p.text);
    if let Some(g) = gh { ui.painter().galley(r.min + vec2(0.0, 4.0 + y), g, p.dim()); }
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, true, on, label));
    resp.on_hover_cursor(CursorIcon::PointingHand).clicked()
}

/// A box for a number. A comma is a decimal point for half of the world, and a unit typed
/// behind the number is no mistake.
pub fn number<N: egui::emath::Numeric>(v: &mut N) -> egui::DragValue<'_> { egui::DragValue::new(v).custom_parser(read_number) }
fn read_number(s: &str) -> Option<f64> {
    let t: String = s.trim().chars().filter(|c| !c.is_whitespace()).map(|c| match c { ',' => '.', '−' | '–' => '-', c => c }).collect();
    let n = t.char_indices().take_while(|(i, c)| c.is_ascii_digit() || *c == '.' || *i == 0 && matches!(c, '-' | '+')).count();
    t[..n].parse().ok().filter(|v: &f64| v.is_finite())
}
#[cfg(test)]
#[test]
fn numbers_as_people_type_them() { for (s, n) in [("12,5", 12.5), (" 50% ", 50.0), ("-3 dB", -3.0), ("−1.25", -1.25), ("1 000", 1000.0), (".5", 0.5), ("2x", 2.0)] { assert_eq!(read_number(s), Some(n), "{s}"); } for s in ["", "abc", "-", "1.2.3", "%", "é5"] { assert_eq!(read_number(s), None, "{s}"); } }

pub fn section(ui: &mut Ui, p: &Pal, title: &str) { ui.add_space(6.0); ui.label(egui::RichText::new(title).font(bold(12.5)).color(p.dim())); }
pub fn rule(ui: &mut Ui, p: &Pal) { ui.add_space(4.0); let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover()); ui.painter().rect_filled(r, 0, p.line()); ui.add_space(2.0); }
pub fn hint(ui: &mut Ui, p: &Pal, text: &str) { ui.label(egui::RichText::new(text).size(12.0).color(p.dim())); }

/// A slider whose value sits at `v` between `lo` and `hi`; `zero` is where the
/// coloured part starts. Double-click asks for the default.
pub struct Slid { pub value: Option<f64>, pub reset: bool, pub started: bool }
pub fn slider(ui: &mut Ui, p: &Pal, id: egui::Id, w: f32, v: f64, lo: f64, hi: f64, zero: f64, log: bool, enabled: bool) -> Slid {
    let (r, _) = ui.allocate_exact_size(vec2(w, 20.0), Sense::hover());
    let resp = ui.interact(r.expand2(vec2(4.0, 2.0)), id, if enabled { Sense::click_and_drag() } else { Sense::hover() });
    let to = |v: f64| if log { ((v.max(lo) / lo).ln() / (hi / lo).ln()) as f32 } else { ((v - lo) / (hi - lo)) as f32 };
    let from = |x: f32| { let x = x.clamp(0.0, 1.0) as f64; if log { lo * (hi / lo).powf(x) } else { lo + (hi - lo) * x } };
    let (a, b) = (r.left() + 7.0, r.right() - 7.0);
    let px = |v: f64| egui::lerp(a..=b, to(v).clamp(0.0, 1.0));
    let mut out = Slid { value: None, reset: resp.double_clicked(), started: resp.drag_started() || resp.clicked() };
    if (resp.dragged() || resp.clicked()) && !out.reset { if let Some(q) = resp.interact_pointer_pos() {
        let mut x = (q.x - a) / (b - a);
        // The default is easy to hit.
        if (x - to(zero)).abs() < 4.0 / (b - a) && !ui.input(|i| i.modifiers.shift) { x = to(zero); }
        out.value = Some(from(x));
    } }
    if resp.has_focus() { let d = ui.input(|i| i.key_pressed(egui::Key::ArrowRight) as i32 - i.key_pressed(egui::Key::ArrowLeft) as i32); if d != 0 { out.value = Some(from(to(v) + d as f32 * 0.01)); out.started = true; } }
    let al = if enabled { 1.0 } else { 0.4 };
    let y = r.center().y;
    ui.painter().rect_filled(Rect::from_min_max(pos2(a - 2.0, y - 2.0), pos2(b + 2.0, y + 2.0)), CornerRadius::same(2), mix(p.panel, p.text, 0.17));
    let (z, k) = (px(zero.clamp(lo, hi)), px(v));
    ui.painter().rect_filled(Rect::from_min_max(pos2(z.min(k), y - 2.0), pos2(z.max(k), y + 2.0)), CornerRadius::same(2), p.accent.gamma_multiply(al));
    let hot = resp.hovered() || resp.dragged() || resp.has_focus();
    ui.painter().circle(pos2(k, y), if hot { 7.5 } else { 6.5 }, if p.dark { mix(p.accent, Color32::WHITE, 0.15) } else { Color32::WHITE }.gamma_multiply(al), Stroke::new(2.0, p.accent.gamma_multiply(al)));
    resp.widget_info(|| egui::WidgetInfo::slider(enabled, v, "value"));
    out
}

pub fn color(ui: &mut Ui, c: &mut [u8; 3], tip: &str) -> Response {
    let mut k = *c;
    let r = ui.color_edit_button_srgb(&mut k).tip(tip);
    // White on a light panel would otherwise be invisible.
    let line = ui.visuals().text_color().gamma_multiply(0.35); ui.painter().rect_stroke(r.rect, 6, Stroke::new(1.0, line), egui::StrokeKind::Inside);
    if r.changed() { *c = k; }
    r
}

/// A dashed frame, as around a selected picture.
pub fn dashed(pt: &egui::Painter, pts: &[Pos2], s: Stroke) { let mut v = pts.to_vec(); v.push(pts[0]); pt.extend(egui::Shape::dashed_line(&v, s, 5.0, 4.0)); }
pub fn knob(pt: &egui::Painter, c: Pos2, p: &Pal, hot: bool) { let r = if hot { 7.0 } else { 6.0 }; pt.rect(Rect::from_center_size(c, Vec2::splat(r * 2.0)), CornerRadius::same(3), p.accent, Stroke::new(2.0, Color32::WHITE), StrokeKind::Inside); }

pub fn time(t: f64) -> String { let t = t.max(0.0); let s = t as u64; if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) } else { format!("{}:{:02}", s / 60, s % 60) } }
/// With hundredths, for the playhead.
pub fn time_fine(t: f64) -> String { let t = (t.max(0.0) * 100.0 + 1e-6).floor() / 100.0; format!("{}.{:02}", time(t), ((t.fract()) * 100.0).round() as u32 % 100) }
pub fn bytes(n: u64) -> String { let n = n as f64; if n > 1e9 { format!("{:.1} GB", n / 1e9) } else if n > 1e6 { format!("{:.0} MB", n / 1e6) } else { format!("{:.0} KB", (n / 1e3).max(1.0)) } }

/// A short explanation while the mouse rests on something.
pub trait Tip { fn tip(self, text: impl Into<egui::WidgetText>) -> Self; }
impl Tip for egui::Response {
    /// egui keeps an open tip up while the mouse stays where it is, even when a dialog has opened over the button.
    fn tip(self, text: impl Into<egui::WidgetText>) -> Self { if self.hovered() { self.on_hover_text(text) } else { self } }
}
