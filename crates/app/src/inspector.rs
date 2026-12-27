//! The right side: everything about the selected clip, sorted into tabs.
use crate::app::*;
use crate::theme::*;
use crate::widgets::*;
use eframe::egui::{self, vec2, Align2, Color32, CursorIcon, RichText, Sense, Stroke, Ui};
use egui_phosphor::regular as i;
use kf_core::ops::RAMPS;
use kf_core::*;
use std::sync::Arc;

impl App {
    /// Two keyframes closer than this are the same one: about half a picture.
    pub fn key_reach(&self) -> f64 { 0.5 / self.set.export.fps.max(1) as f64 }
    /// The selected clips that `c`'s controls also change: same kind only.
    fn alike(&self, c: &Clip) -> Vec<String> { let k = std::mem::discriminant(&c.kind); let snd = |c: &Clip| self.p.track(&c.track).map(|t| t.kind); let s = snd(c); self.sel.iter().filter(|i| self.p.clip(i).is_some_and(|x| std::mem::discriminant(&x.kind) == k && snd(x) == s && !self.p.track(&x.track).is_some_and(|t| t.locked))).cloned().collect() }
    fn is_locked(&mut self, c: &Clip) -> bool { let l = self.p.track(&c.track).is_some_and(|t| t.locked); if l { self.say("That track is locked", true); } l }
    fn each(&mut self, c: &Clip, group: Option<&str>, f: impl Fn(&mut Clip)) { let ids = self.alike(c); if ids.is_empty() && self.is_locked(c) { return; } self.edit(group, |p| for i in &ids { if let Some(x) = p.clip_mut(i) { f(x); } }); }
}

pub fn show(a: &mut App, ui: &mut Ui, frame: &mut eframe::Frame) {
    let p = a.pal;
    egui::Panel::right("right").default_size(312.0).size_range(272.0..=440.0).show_separator_line(false).frame(egui::Frame::new().fill(p.panel)).show(ui, |ui| {
        { let b = ui.max_rect(); ui.set_clip_rect(ui.clip_rect().intersect(b)); ui.painter().vline(b.left() + 0.5, b.y_range(), Stroke::new(1.0, p.line())); }
        let Some(c) = a.clip() else { egui::ScrollArea::vertical().id_salt("insp-none").auto_shrink([false, false]).show(ui, |ui| empty(a, ui)); return };
        let kind = a.p.clip_media(&c).map(|m| m.kind);
        let on_audio = a.p.track(&c.track).is_some_and(|t| t.kind == TrackKind::Audio);
        let sound = kind.is_some_and(|k| k != MediaKind::Image) && a.p.clip_media(&c).is_some_and(|m| m.has_audio) && !c.freeze;
        egui::Frame::new().inner_margin(egui::Margin { left: 14, right: 12, top: 11, bottom: 0 }).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new(match kind { _ if c.is_text() => i::TEXT_T, None => i::SHAPES, Some(MediaKind::Image) => i::IMAGE, _ if on_audio => i::MUSIC_NOTES, _ => i::FILM_STRIP }).size(17.0).color(p.brand));
                let n = a.alike(&c).len();
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if n > 1 { ui.label(RichText::new(format!("+{} more", n - 1)).font(bold(12.0)).color(p.brand)).tip("Changes here apply to all the selected clips of this kind"); } else { ui.label(RichText::new(format!("{:.2} s", c.duration)).color(p.dim())); }
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| ui.add(egui::Label::new(RichText::new(a.p.clip_name(&c)).font(bold(14.0))).truncate()));
                });
            });
        });
        let mut tabs = vec![];
        if !on_audio { tabs.push((Pane::Main, if c.is_text() { "Text" } else if kind.is_none() { "Shape" } else { "Picture" })); tabs.push((Pane::Look, "Look")); }
        if sound { tabs.push((Pane::Sound, "Sound")); }
        if a.p.is_timed(&c) { tabs.push((Pane::Speed, "Speed")); }
        if !tabs.iter().any(|t| t.0 == a.pane) { a.pane = tabs.first().map_or(Pane::Main, |t| t.0); }
        if a.pane != Pane::Main { a.stage.crop = false; }
        egui::Frame::new().inner_margin(egui::Margin { left: 14, right: 12, top: 5, bottom: 0 }).show(ui, |ui| if let Some(t) = segments(ui, &p, a.pane, &tabs, true) { a.pane = t; });
        egui::ScrollArea::vertical().id_salt(("insp", a.pane as u8)).auto_shrink([false, false]).show(ui, |ui| egui::Frame::new().inner_margin(egui::Margin { left: 14, right: 12, top: 2, bottom: 16 }).show(ui, |ui| {
            ui.set_width(ui.available_width());
            match a.pane {
                Pane::Main if c.is_text() => { text(a, ui, &c, frame); place(a, ui, &c); }
                Pane::Main => { if c.shape().is_some() { shape(a, ui, &c); } place(a, ui, &c); if kind.is_some() { crop(a, ui, &c); mask(a, ui, &c); } fades(a, ui, &c); }
                Pane::Look => look(a, ui, &c),
                Pane::Sound => sound_pane(a, ui, &c),
                Pane::Speed => speed(a, ui, &c),
            }
        }));
    });
}

fn empty(a: &mut App, ui: &mut Ui) {
    let p = a.pal;
    egui::Frame::new().inner_margin(egui::Margin { left: 14, right: 12, top: 12, bottom: 0 }).show(ui, |ui| {
        ui.label(RichText::new("Project").font(bold(14.0)));
        hint(ui, &p, "Select a clip to change it. These settings are for the whole video.");
        section(ui, &p, "Picture shape");
        let now = a.p.aspect.clone();
        let opts: Vec<(usize, &str)> = ASPECTS.iter().enumerate().map(|(i, x)| (i, x.key)).collect();
        if let Some(i) = segments(ui, &p, ASPECTS.iter().position(|x| x.key == now).unwrap_or(0), &opts, true) { a.edit(None, |p| { p.aspect = ASPECTS[i].key.into(); p.aspect_chosen = true; }); }
        section(ui, &p, "Background");
        ui.horizontal(|ui| { let mut c = a.p.background; if color(ui, &mut c, "Fills whatever no clip covers").changed() { a.edit(Some("bg"), |p| p.background = c); } hint(ui, &p, "Shown where no clip covers the frame"); });
        rule(ui, &p);
        let (n, d) = (a.p.clips.len(), a.p.duration());
        hint(ui, &p, &format!("{n} clip{} · {} long", if n == 1 { "" } else { "s" }, time(d)));
    });
}

/// One animatable value: name, slider, number, keyframe diamond.
fn param(a: &mut App, ui: &mut Ui, c: &Arc<Clip>, q: Param) { param_as(a, ui, c, q, None, None) }
fn param_as(a: &mut App, ui: &mut Ui, c: &Arc<Clip>, q: Param, name: Option<&str>, range: Option<(f64, f64)>) {
    let p = a.pal; let s = q.spec();
    let lt = a.local(c); let v = c.param(q, lt);
    let keys = c.anim.keys(q); let on = !keys.is_empty(); let reach = a.key_reach();
    let at = keys.iter().position(|k| (k.t - lt).abs() <= reach);
    let name = name.unwrap_or(s.label);
    let id = ui.scope_id().with((s.key, &c.id));
    // The slider covers the useful part; the number box takes the rest.
    let (lo, hi) = range.unwrap_or(match q { Param::X | Param::Y => (-100.0, 100.0), Param::Scale => (10.0, 400.0), Param::Rotation => (-180.0, 180.0), Param::MaskW | Param::MaskH => (1.0, 150.0), Param::MaskRotation => (-180.0, 180.0), _ => (s.min, s.max) });
    let mut set = None; let mut seal = false;
    ui.push_id(id, |ui| {
        ui.spacing_mut().item_spacing.y = 1.0;
        ui.horizontal(|ui| {
            ui.set_height(26.0);
            ui.label(RichText::new(name).size(13.0));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                // ◆
                let (r, resp) = ui.allocate_exact_size(vec2(22.0, 22.0), Sense::click());
                let col = if at.is_some() { p.accent } else if on { mix(p.panel, p.accent, 0.7) } else if resp.hovered() { p.text } else { mix(p.panel, p.text, 0.42) };
                ui.painter().text(r.center(), Align2::CENTER_CENTER, if at.is_some() { egui_phosphor::fill::DIAMOND } else { i::DIAMOND }, egui::FontId::new(15.0, if at.is_some() { fill_icons() } else { egui::FontFamily::Proportional }), col);
                let tip = if at.is_some() { "Remove this keyframe" } else if on { "Add a keyframe here" } else { "Animate: add a keyframe at the playhead, move on, change the value" };
                resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("{tip}: {name}")));
                if resp.tip(tip).on_hover_cursor(CursorIcon::PointingHand).clicked() {
                    a.hist.seal();
                    a.each(c, None, |x| {
                        let v = x.param(q, lt);
                        if at.is_some() { if let Some(k) = x.anim.0.get_mut(&q) { k.retain(|k| (k.t - lt).abs() > reach); if k.is_empty() { x.anim.0.remove(&q); x.values.set(q, v); } } }
                        else { put_key(x.anim.0.entry(q).or_default(), lt, v, reach); }
                    });
                }
                if on {
                    let (prev, next) = (keys.iter().rev().find(|k| k.t < lt - reach).map(|k| k.t), keys.iter().find(|k| k.t > lt + reach).map(|k| k.t));
                    for (ic, t, tip) in [(i::CARET_RIGHT, next, "Next keyframe"), (i::CARET_LEFT, prev, "Previous keyframe")] { let (r, resp) = ui.allocate_exact_size(vec2(16.0, 22.0), Sense::click()); ui.painter().text(r.center(), Align2::CENTER_CENTER, ic, font(13.0), if t.is_none() { p.line() } else if resp.hovered() { p.accent } else { p.text }); if let (true, Some(t)) = (resp.tip(tip).clicked(), t) { a.seek(c.start + t.clamp(0.0, c.duration)); } }
                }
                let mut n = v; let dec = if s.step < 1.0 { if s.step < 0.1 { 2 } else { 1 } } else { 0 };
                let r = ui.add_sized(vec2(62.0, 21.0), number(&mut n).range(s.min..=s.max).speed(s.step).max_decimals(dec).suffix(s.unit));
                if r.changed() { set = Some(n); }
                if r.drag_started() || r.gained_focus() { seal = true; }
            });
        });
        let zero = s.default.clamp(lo, hi);
        let w = ui.available_width();
        let o = slider(ui, &p, id.with("s"), w, v, lo, hi, zero, q == Param::Scale, true);
        if o.started { seal = true; }
        if let Some(x) = o.value { set = Some((x / s.step).round() * s.step); }
        if o.reset { set = Some(s.default); seal = true; }
        if let Some(k) = at.filter(|k| k + 1 < keys.len()) {
            let e = keys[k].ease;
            ui.horizontal(|ui| { ui.label(RichText::new("To the next keyframe").size(11.5).color(p.dim())); ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| egui::ComboBox::from_id_salt("ease").selected_text(Ease::ALL.iter().find(|x| x.0 == e).unwrap().1).width(96.0).show_ui(ui, |ui| for (x, l) in Ease::ALL { if ui.selectable_label(x == e, l).clicked() { a.each(c, None, |c| if let Some(k) = c.anim.0.get_mut(&q) { for k in k.iter_mut().filter(|k| (k.t - lt).abs() <= reach) { k.ease = x; } }); } })); });
        }
    });
    if seal { a.hist.seal(); }
    if let Some(x) = set { a.each(c, Some(&format!("{}{}", s.key, c.id)), |c| c.set_param(q, lt, x, reach)); }
    ui.add_space(3.0);
}
/// A value that is not animatable.
#[allow(clippy::too_many_arguments)]
fn plain(a: &mut App, ui: &mut Ui, c: &Arc<Clip>, name: &str, v: f64, lo: f64, hi: f64, zero: f64, unit: &str, f: impl Fn(&mut Clip, f64)) {
    let p = a.pal; let id = ui.scope_id().with((name, &c.id));
    let mut set = None;
    ui.push_id(id, |ui| {
        ui.spacing_mut().item_spacing.y = 1.0;
        ui.horizontal(|ui| { ui.set_height(26.0); ui.label(RichText::new(name).size(13.0)); ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| { let mut n = v; let r = ui.add_sized(vec2(62.0, 21.0), number(&mut n).range(lo..=hi).speed((hi - lo) / 200.0).max_decimals(if hi - lo < 10.0 { 2 } else { 0 }).suffix(unit)); if r.changed() { set = Some(n); } if r.drag_started() || r.gained_focus() { a.hist.seal(); } }); });
        let w = ui.available_width(); let o = slider(ui, &p, id.with("s"), w, v, lo, hi, zero, false, true);
        if o.started { a.hist.seal(); } if o.value.is_some() { set = o.value; } if o.reset { set = Some(zero); }
    });
    if let Some(x) = set { let x = if hi - lo < 10.0 { (x * 100.0).round() / 100.0 } else { x.round() }; a.each(c, Some(&format!("{name}{}", c.id)), |c| f(c, x)); }
    ui.add_space(3.0);
}
fn head(ui: &mut Ui, p: &Pal, title: &str, reset: bool) -> bool {
    rule(ui, p);
    ui.horizontal(|ui| { ui.label(RichText::new(title).font(bold(13.0)).color(p.text)); ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| reset && ui.add(egui::Button::new(RichText::new("Reset").size(12.0).color(p.brand)).frame(false)).on_hover_cursor(CursorIcon::PointingHand).clicked()).inner }).inner
}
fn differs(c: &Clip, v: &[Param]) -> bool { v.iter().any(|q| c.values.get(*q) != q.spec().default || c.anim.is_animated(*q)) }
fn reset(a: &mut App, c: &Arc<Clip>, v: &[Param]) { a.each(c, None, |c| for q in v { c.values.set(*q, q.spec().default); c.anim.0.remove(q); }); }

fn place(a: &mut App, ui: &mut Ui, c: &Arc<Clip>) {
    let p = a.pal;
    let v = [Param::Scale, Param::X, Param::Y, Param::Rotation, Param::Opacity];
    if head(ui, &p, "Size and position", differs(c, &v) || c.flip_h || c.flip_v) { reset(a, c, &v); a.each(c, None, |c| { c.mirror(true, false); c.mirror(false, false); }); }
    if c.media_id().is_some() {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 5.0;
            if sized(ui, &p, "", "Fit", Look::Plain, true, "Show the whole picture", 26.0, 48.0).clicked() { reset(a, c, &[Param::Scale, Param::X, Param::Y]); }
            if sized(ui, &p, "", "Fill", Look::Plain, true, "Cover the whole frame", 26.0, 48.0).clicked() { let (w, h) = frame_size(&a.p.aspect, 1080); if let Some(m) = a.p.clip_media(c).filter(|m| m.width > 0) { let (x, y) = (w as f64 / m.width as f64, h as f64 / m.height as f64); let k = x.max(y) / x.min(y) * 100.0; reset(a, c, &[Param::Scale, Param::X, Param::Y]); a.each(c, None, |c| c.values.set(Param::Scale, k)); } }
            if sized(ui, &p, i::ARROW_CLOCKWISE, "", Look::Plain, true, "Turn a quarter", 26.0, 30.0).clicked() { let lt = a.local(c); let r = a.key_reach(); a.each(c, None, |c| { let v = c.param(Param::Rotation, lt) + 90.0; c.set_param(Param::Rotation, lt, if v > 180.0 { v - 360.0 } else { v }, r); }); }
            if sized(ui, &p, i::FLIP_HORIZONTAL, "", if c.flip_h { Look::On } else { Look::Plain }, true, "Mirror left and right", 26.0, 30.0).clicked() { let v = !c.flip_h; a.each(c, None, |c| c.mirror(true, v)); }
            if sized(ui, &p, i::FLIP_VERTICAL, "", if c.flip_v { Look::On } else { Look::Plain }, true, "Mirror top and bottom", 26.0, 30.0).clicked() { let v = !c.flip_v; a.each(c, None, |c| c.mirror(false, v)); }
        });
        ui.add_space(3.0);
    }
    for q in v { param(a, ui, c, q); }
}
fn crop(a: &mut App, ui: &mut Ui, c: &Arc<Clip>) {
    let p = a.pal; let v = [Param::CropLeft, Param::CropRight, Param::CropTop, Param::CropBottom];
    if head(ui, &p, "Crop", differs(c, &v) || differs(c, &[Param::Radius])) { reset(a, c, &v); reset(a, c, &[Param::Radius]); }
    let w = ui.available_width();
    if sized(ui, &p, i::CROP, if a.stage.crop { "Done cropping" } else { "Crop on the picture" }, if a.stage.crop { Look::On } else { Look::Plain }, true, "Drag the edges in the preview", 29.0, w).clicked() { a.stage.crop = !a.stage.crop; }
    egui::CollapsingHeader::new(RichText::new("Exact values").size(12.5)).id_salt("cropv").show(ui, |ui| for q in v { param(a, ui, c, q); });
    param(a, ui, c, Param::Radius);
}
fn mask(a: &mut App, ui: &mut Ui, c: &Arc<Clip>) {
    let p = a.pal;
    let _ = head(ui, &p, "Mask", false);
    if let Some(s) = segments(ui, &p, c.mask.shape, &[(MaskShape::None, "None"), (MaskShape::Rectangle, "Rectangle"), (MaskShape::Ellipse, "Ellipse")], true) { a.each(c, None, |c| c.mask.shape = s); }
    if c.mask.shape == MaskShape::None { return; }
    ui.add_space(3.0);
    if toggle(ui, &p, c.mask.invert, "Hide the inside instead", "") { let v = !c.mask.invert; a.each(c, None, |c| c.mask.invert = v); }
    for q in [Param::MaskX, Param::MaskY, Param::MaskW, Param::MaskH, Param::MaskFeather, Param::MaskRotation] { param(a, ui, c, q); }
}
fn fades(a: &mut App, ui: &mut Ui, c: &Arc<Clip>) {
    let p = a.pal;
    if head(ui, &p, "Fade", c.fade_in > 0.0 || c.fade_out > 0.0) { a.each(c, None, |c| { c.fade_in = 0.0; c.fade_out = 0.0; }); }
    let m = (c.duration / 2.0).clamp(0.1, 5.0);
    plain(a, ui, c, "Fade in", c.fade_in, 0.0, m, 0.0, " s", |c, v| { c.fade_in = v; c.clamp_fades(); });
    plain(a, ui, c, "Fade out", c.fade_out, 0.0, m, 0.0, " s", |c, v| { c.fade_out = v; c.clamp_fades(); });
}
fn look(a: &mut App, ui: &mut Ui, c: &Arc<Clip>) {
    let p = a.pal; let media = c.media_id().is_some();
    let light = [Param::Exposure, Param::Brightness, Param::Contrast, Param::Highlights, Param::Shadows];
    let col = [Param::Saturation, Param::Temperature, Param::Tint, Param::Hue];
    let fx = [Param::Blur, Param::Sharpen, Param::Vignette, Param::Grain, Param::Grayscale, Param::Sepia];
    if media {
        let _ = head(ui, &p, "Quick looks", false);
        let looks: [(&str, &[(Param, f64)]); 8] = [
            ("None", &[]), ("Vivid", &[(Param::Saturation, 135.0), (Param::Contrast, 110.0)]), ("Warm", &[(Param::Temperature, 35.0), (Param::Saturation, 108.0)]), ("Cool", &[(Param::Temperature, -35.0), (Param::Contrast, 105.0)]),
            ("Film", &[(Param::Contrast, 92.0), (Param::Saturation, 85.0), (Param::Temperature, 12.0), (Param::Shadows, 22.0), (Param::Grain, 22.0), (Param::Vignette, 25.0)]), ("Noir", &[(Param::Grayscale, 100.0), (Param::Contrast, 130.0), (Param::Vignette, 45.0)]), ("Faded", &[(Param::Contrast, 78.0), (Param::Saturation, 72.0), (Param::Shadows, 35.0)]), ("Night", &[(Param::Exposure, -0.8), (Param::Temperature, -45.0), (Param::Saturation, 75.0), (Param::Vignette, 35.0)]),
        ];
        let all: Vec<Param> = light.iter().chain(&col).chain(&fx).copied().collect();
        let is = |v: &[(Param, f64)]| all.iter().all(|q| c.values.get(*q) == v.iter().find(|x| x.0 == *q).map_or(q.spec().default, |x| x.1) && !c.anim.is_animated(*q));
        let now = looks.iter().position(|l| is(l.1)).unwrap_or(99);
        let o: Vec<(usize, &str)> = looks.iter().enumerate().map(|(i, l)| (i, l.0)).collect();
        if let Some(n) = segments(ui, &p, now, &o, true) { let v = looks[n].1; let all = all.clone(); a.each(c, None, |c| { for q in &all { c.values.set(*q, q.spec().default); c.anim.0.remove(q); } for (q, x) in v { c.values.set(*q, *x); } }); }
    }
    if head(ui, &p, "Light", differs(c, &light)) { reset(a, c, &light); } for q in light { param(a, ui, c, q); }
    if head(ui, &p, "Colour", differs(c, &col)) { reset(a, c, &col); } for q in col { param(a, ui, c, q); }
    if head(ui, &p, "Effects", differs(c, &fx)) { reset(a, c, &fx); } for q in fx { param(a, ui, c, q); }
    let _ = head(ui, &p, "Blend with what is below", false);
    egui::ComboBox::from_id_salt("blend").width(ui.available_width() - 8.0).selected_text(Blend::ALL.iter().find(|b| b.0 == c.blend).unwrap().1).show_ui(ui, |ui| for (b, l) in Blend::ALL { if ui.selectable_label(b == c.blend, l).clicked() { a.each(c, None, |c| c.blend = b); } });
    if media {
        let k = c.chroma;
        if head(ui, &p, "Green screen", k != ChromaKey::default()) { a.each(c, None, |c| c.chroma = ChromaKey::default()); }
        if toggle(ui, &p, k.on, "Remove a background colour", "Works best on an evenly lit green or blue screen") { a.each(c, None, |c| c.chroma.on = !k.on); }
        if k.on {
            ui.horizontal(|ui| {
                let mut col = k.color; if color(ui, &mut col, "The colour to remove").changed() { a.each(c, Some("key"), |c| c.chroma.color = col); }
                if button(ui, &p, i::EYEDROPPER, if a.stage.pick_color { "Click the background…" } else { "Pick from the picture" }, if a.stage.pick_color { Look::On } else { Look::Plain }, true, "").clicked() { a.stage.pick_color = !a.stage.pick_color; }
            });
            ui.add_space(3.0);
            plain(a, ui, c, "How much to remove", k.similarity, 0.0, 100.0, 40.0, "%", |c, v| c.chroma.similarity = v);
            plain(a, ui, c, "Soft edge", k.softness, 0.0, 100.0, 12.0, "%", |c, v| c.chroma.softness = v);
            plain(a, ui, c, "Remove colour cast", k.spill, 0.0, 100.0, 60.0, "%", |c, v| c.chroma.spill = v);
        }
    }
}
fn sound_pane(a: &mut App, ui: &mut Ui, c: &Arc<Clip>) {
    let p = a.pal; let x = c.audio;
    if a.p.track(&c.track).is_some_and(|t| t.kind == TrackKind::Video) { let w = ui.available_width(); ui.add_space(5.0); let ok = !c.muted; if sized(ui, &p, i::ARROW_LINE_DOWN, "Move sound to its own track", Look::Plain, ok, "Detach audio", 29.0, w).clicked() { let id = c.id.clone(); if let Some(n) = a.try_edit(|p| p.detach_audio(&id)) { a.select(Some(n)); return; } } }
    let v = [Param::Volume, Param::Pan];
    if head(ui, &p, "Volume", differs(c, &v)) { reset(a, c, &v); }
    if toggle(ui, &p, c.muted, "Mute", "") { let m = !c.muted; a.each(c, None, |c| c.muted = m); }
    for q in v { param(a, ui, c, q); }
    fades(a, ui, c);
    let _ = head(ui, &p, "Clean up", false);
    if toggle(ui, &p, x.denoise, "Remove background noise", "Hiss, hum, fans, air conditioning") { a.each(c, None, |c| c.audio.denoise = !x.denoise); }
    if x.denoise { plain(a, ui, c, "Strength", x.denoise_strength, 0.0, 100.0, 40.0, "%", |c, v| c.audio.denoise_strength = v); }
    if toggle(ui, &p, x.low_cut, "Cut rumble", "Wind and handling noise below 85 Hz") { a.each(c, None, |c| c.audio.low_cut = !x.low_cut); }
    if toggle(ui, &p, x.compress, "Even out the level", "Quiet parts louder, loud parts softer (compressor)") { a.each(c, None, |c| c.audio.compress = !x.compress); }
    if x.compress { plain(a, ui, c, "Amount", x.compress_amount, 0.0, 100.0, 50.0, "%", |c, v| c.audio.compress_amount = v); }
    if head(ui, &p, "Equalizer", x.eq_low != 0.0 || x.eq_mid != 0.0 || x.eq_high != 0.0) { a.each(c, None, |c| { c.audio.eq_low = 0.0; c.audio.eq_mid = 0.0; c.audio.eq_high = 0.0; }); }
    ui.horizontal(|ui| { ui.spacing_mut().item_spacing.x = 5.0; for (l, v) in [("Voice", (-4.0, 3.0, 3.0)), ("Bass", (6.0, 0.0, 0.0)), ("Bright", (0.0, 0.0, 5.0)), ("Phone", (-18.0, 8.0, -18.0))] { let on = (x.eq_low, x.eq_mid, x.eq_high) == v; if sized(ui, &p, "", l, if on { Look::On } else { Look::Plain }, true, "", 25.0, 0.0).clicked() { a.each(c, None, |c| (c.audio.eq_low, c.audio.eq_mid, c.audio.eq_high) = if on { (0.0, 0.0, 0.0) } else { v }); } } });
    ui.add_space(3.0);
    plain(a, ui, c, "Bass", x.eq_low, -18.0, 18.0, 0.0, " dB", |c, v| c.audio.eq_low = v);
    plain(a, ui, c, "Middle", x.eq_mid, -18.0, 18.0, 0.0, " dB", |c, v| c.audio.eq_mid = v);
    plain(a, ui, c, "Treble", x.eq_high, -18.0, 18.0, 0.0, " dB", |c, v| c.audio.eq_high = v);
}
fn speed(a: &mut App, ui: &mut Ui, c: &Arc<Clip>) {
    let p = a.pal; let id = c.id.clone();
    // All that are selected, like everywhere else in this panel; those that cannot (photos) are passed over.
    let ids: Vec<String> = { let v = a.alike(c); if v.is_empty() { vec![id.clone()] } else { v.into_iter().filter(|i| a.p.clip(i).is_some_and(|x| a.p.is_timed(x))).collect() } };
    let all = |a: &mut App, f: &dyn Fn(&mut Project, &str) -> kf_core::ops::OpResult| { a.try_edit(|p| { for i in &ids { f(p, i)?; } Ok(()) }); };
    let _ = head(ui, &p, "Speed", false);
    let ramp = !c.ramp.is_empty();
    let opts = [(0.25, "0.25x"), (0.5, "0.5x"), (1.0, "1x"), (1.5, "1.5x"), (2.0, "2x"), (4.0, "4x")];
    if let Some(v) = segments(ui, &p, if ramp { -1.0 } else { c.speed }, &opts, true) { all(a, &|p, i| p.set_speed(i, v)); }
    ui.add_space(4.0);
    if !ramp {
        let s = c.speed; let mut set = None;
        ui.horizontal(|ui| { let w = ui.available_width() - 72.0; let o = slider(ui, &p, ui.scope_id().with("spd"), w, s, 0.1, 10.0, 1.0, true, true); if o.started { a.hist.seal(); } set = o.value.map(|v| (v * 20.0).round() / 20.0).or(if o.reset { Some(1.0) } else { None }); let mut n = s; if ui.add_sized(vec2(62.0, 22.0), number(&mut n).range(MIN_SPEED..=MAX_SPEED).speed(0.01).max_decimals(2).suffix("x")).changed() { set = Some(n); } });
        if let Some(v) = set { a.edit(Some("speed"), |p| for i in &ids { let _ = p.set_speed(i, v.max(0.1)); }); }
    }
    hint(ui, &p, "Voices keep their pitch. The clips after this one move along.");
    let _ = head(ui, &p, "Speed curve", false);
    let o: Vec<(usize, &str)> = std::iter::once((99, "Even")).chain(RAMPS.iter().enumerate().map(|(i, r)| (i, r.0))).collect();
    let shape: Vec<(f64, f64)> = c.ramp.iter().map(|k| (k.t / c.duration, k.v)).collect();
    let now = if !ramp { 99 } else { RAMPS.iter().position(|r| r.1.len() == shape.len() && r.1.iter().zip(&shape).all(|(a, b)| (a.0 - b.0).abs() < 0.01 && (a.1 - b.1).abs() < 0.01)).unwrap_or(98) };
    if let Some(n) = segments(ui, &p, now, &o, true) { if n == 99 { all(a, &|p, i| p.set_speed(i, 1.0)); } else { all(a, &|p, i| p.set_ramp_shape(i, RAMPS[n].1)); } }
    if ramp { ui.add_space(5.0); curve(a, ui, c); hint(ui, &p, "Drag the dots: up is faster, down is slower."); }
    let _ = head(ui, &p, "More", false);
    let video = a.p.clip_media(c).is_some_and(|m| m.kind == MediaKind::Video) && a.p.track(&c.track).is_some_and(|t| t.kind == TrackKind::Video);
    if toggle(ui, &p, c.reversed, "Play backwards", "") { let on = !c.reversed; all(a, &|p, i| if p.clip(i).is_some_and(|c| c.reversed != on) { p.toggle_reverse(i) } else { Ok(()) }); }
    if video { ui.add_space(3.0); let w = ui.available_width(); let t = a.t; let ok = t > c.start + 0.03 && t < c.end() - 0.03; if sized(ui, &p, i::SNOWFLAKE, "Freeze this picture for 2 s", Look::Plain, ok, if ok { "Holds the picture at the playhead" } else { "Put the playhead inside the clip" }, 30.0, w).clicked() { if let Some(n) = a.try_edit(|p| p.freeze_frame(&id, t, 2.0)) { a.select(Some(n)); } } }
}
fn curve(a: &mut App, ui: &mut Ui, c: &Arc<Clip>) {
    let p = a.pal;
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 104.0), Sense::hover());
    ui.painter().rect_filled(r, 8, mix(p.panel, p.text, 0.05));
    let r = r.shrink2(vec2(10.0, 10.0));
    // Logarithmic: half and double speed lie equally far from normal.
    let (lo, hi) = (0.1f64.ln(), 10f64.ln());
    let y = |v: f64| r.bottom() - ((v.ln() - lo) / (hi - lo)) as f32 * r.height();
    let x = |t: f64| r.left() + (t / c.duration) as f32 * r.width();
    for (v, l) in [(1.0, "1x"), (4.0, "4x"), (0.25, "¼x")] { ui.painter().hline(r.x_range(), y(v), Stroke::new(1.0, p.line())); ui.painter().text(egui::pos2(r.right(), y(v) - 1.0), Align2::RIGHT_BOTTOM, l, font(10.0), p.dim()); }
    let pts: Vec<_> = (0..=100).map(|i| { let t = c.duration * i as f64 / 100.0; egui::pos2(x(t), y(c.speed_at(t))) }).collect();
    ui.painter().line(pts, Stroke::new(2.0, p.accent));
    ui.painter().vline(x(a.local(c)), r.y_range(), Stroke::new(1.0, p.ink(0.5)));
    let mut set = None;
    for (n, k) in c.ramp.iter().enumerate() {
        if k.t < -0.01 || k.t > c.duration + 0.01 { continue; }
        let q = egui::pos2(x(k.t), y(k.v));
        let resp = ui.interact(egui::Rect::from_center_size(q, egui::Vec2::splat(20.0)), ui.scope_id().with(("rk", n)), Sense::drag()).on_hover_cursor(CursorIcon::ResizeVertical);
        ui.painter().circle(q, if resp.hovered() || resp.dragged() { 6.5 } else { 5.0 }, p.accent, Stroke::new(2.0, if p.dark { p.panel } else { Color32::WHITE }));
        if resp.drag_started() { a.hist.seal(); }
        if let (true, Some(m)) = (resp.dragged(), resp.interact_pointer_pos()) { set = Some((n, (lo + (r.bottom() - m.y) as f64 / r.height() as f64 * (hi - lo)).exp())); }
        resp.tip(format!("{:.2}x", k.v));
    }
    if let Some((n, v)) = set { let id = c.id.clone(); a.edit(Some("curve"), |p| { let _ = p.set_ramp_point(&id, n, v); }); }
}
fn shape(a: &mut App, ui: &mut Ui, c: &Arc<Clip>) {
    let p = a.pal; let s = *c.shape().unwrap();
    let _ = head(ui, &p, "Shape", false);
    if let Some(k) = segments(ui, &p, s.kind, &[(ShapeKind::Rectangle, "Rectangle"), (ShapeKind::Ellipse, "Ellipse")], true) { a.each(c, None, |c| c.shape_mut().unwrap().kind = k); }
    ui.horizontal(|ui| { ui.label("Colour"); let mut k = s.color; if color(ui, &mut k, "Colour").changed() { a.each(c, Some("shapec"), |c| c.shape_mut().unwrap().color = k); } });
    plain(a, ui, c, "Width", s.width, 0.5, 200.0, 40.0, "%", |c, v| c.shape_mut().unwrap().width = v.max(0.5));
    plain(a, ui, c, "Height", s.height, 0.5, 200.0, 20.0, "%", |c, v| c.shape_mut().unwrap().height = v.max(0.5));
    if s.kind == ShapeKind::Rectangle { param(a, ui, c, Param::Radius); }
}
fn text(a: &mut App, ui: &mut Ui, c: &Arc<Clip>, frame: &mut eframe::Frame) {
    let p = a.pal; let t = c.text().unwrap().clone();
    ui.add_space(6.0);
    let mut s = t.content.clone();
    let r = ui.add(egui::TextEdit::multiline(&mut s).id_salt("content").desired_rows(3).desired_width(f32::INFINITY).font(font(14.0)).margin(vec2(9.0, 7.0)).hint_text("Your text"));
    if a.stage.focus_text { a.stage.focus_text = false; r.request_focus(); let id = r.id; if let Some(mut st) = egui::TextEdit::load_state(ui.ctx(), id) { let n = s.chars().count(); st.cursor.set_char_range(Some(egui::text::CCursorRange::two(egui::text::CCursor::new(0), egui::text::CCursor::new(n)))); st.store(ui.ctx(), id); } }
    if r.changed() && !a.is_locked(c) { let s: String = s.chars().take(MAX_TEXT).collect(); a.edit(Some(&format!("text{}", c.id)), |p| if let Some(t) = p.clip_mut(&c.id).and_then(|c| c.text_mut()) { t.content = s; }); }
    ui.add_space(3.0);
    let name = font_name(a, &t.font);
    let mut pick: Option<String> = None;
    ui.horizontal(|ui| {
        let w = ui.available_width() - 38.0;
        egui::ComboBox::from_id_salt("font").width(w).height(380.0).selected_text(egui::RichText::new(name)).show_ui(ui, |ui| {
            for (id, l) in BUILTIN_FONTS { if ui.selectable_label(t.font == id, l).clicked() { pick = Some(id.into()); } }
            if !a.p.fonts.is_empty() { ui.separator(); for f in &a.p.fonts { if ui.selectable_label(t.font == f.id, &f.name).clicked() { pick = Some(f.id.clone()); } } }
            ui.separator();
            // Hundreds of names: only those in sight are drawn.
            let size = vec2(ui.available_width(), 26.0);
            for f in a.prev.te.families() {
                let (r, _) = ui.allocate_exact_size(size, Sense::hover()); if !ui.is_rect_visible(r) { continue; }
                let mut u = ui.new_child(egui::UiBuilder::new().id_salt(f).max_rect(r).layout(egui::Layout::top_down_justified(egui::Align::LEFT)));
                if u.add(egui::Button::selectable(t.font.strip_prefix("sys:") == Some(f), f).truncate()).clicked() { pick = Some(format!("sys:{f}")); u.close(); }
            }
        });
        if icon(ui, &p, i::PLUS, "Import a font file").clicked() { pick = a.font_dialog(frame); }
    });
    if let Some(f) = pick { a.each(c, None, |c| if let Some(t) = c.text_mut() { t.font = f.clone(); }); }
    let set = |a: &mut App, g: Option<&str>, f: &dyn Fn(&mut TextProps)| a.each(c, g, |c| if let Some(t) = c.text_mut() { f(t) });
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        let mut k = t.color; if color(ui, &mut k, "Text colour").changed() { set(a, Some("tcol"), &|t| t.color = k); }
        ui.add_space(2.0);
        if sized(ui, &p, i::TEXT_B, "", if t.bold { Look::On } else { Look::Plain }, true, "Bold", 28.0, 30.0).clicked() { set(a, None, &|t| t.bold = !t.bold); }
        if sized(ui, &p, i::TEXT_ITALIC, "", if t.italic { Look::On } else { Look::Plain }, true, "Italic", 28.0, 30.0).clicked() { set(a, None, &|t| t.italic = !t.italic); }
        ui.add_space(4.0);
        for (v, ic, l) in [(Align::Left, i::TEXT_ALIGN_LEFT, "Left"), (Align::Center, i::TEXT_ALIGN_CENTER, "Centre"), (Align::Right, i::TEXT_ALIGN_RIGHT, "Right")] { if sized(ui, &p, ic, "", if t.align == v { Look::On } else { Look::Plain }, true, l, 28.0, 30.0).clicked() { a.each(c, None, |c| { c.text_mut().unwrap().align = v; if !c.anim.is_animated(Param::X) { c.values.set(Param::X, 0.0); } }); } }
    });
    ui.add_space(3.0);
    if let Some(v) = segments(ui, &p, t.anchor, &[(Anchor::Top, "Top"), (Anchor::Middle, "Middle"), (Anchor::Bottom, "Bottom")], true) { a.each(c, None, |c| { c.text_mut().unwrap().anchor = v; if !c.anim.is_animated(Param::Y) { c.values.set(Param::Y, 0.0); } }); }
    ui.add_space(4.0);
    param(a, ui, c, Param::FontSize);
    egui::CollapsingHeader::new(RichText::new("Spacing").size(12.5)).id_salt("sp").show(ui, |ui| { plain(a, ui, c, "Between letters", t.letter_spacing, -20.0, 100.0, 0.0, "%", |c, v| c.text_mut().unwrap().letter_spacing = v); plain(a, ui, c, "Between lines", t.line_height, 0.7, 3.0, 1.28, "", |c, v| c.text_mut().unwrap().line_height = v); });
    let _ = head(ui, &p, "Outline, shadow and box", false);
    plain(a, ui, c, "Outline", t.outline, 0.0, 100.0, 0.0, "%", |c, v| c.text_mut().unwrap().outline = v);
    if t.outline > 0.0 { ui.horizontal(|ui| { hint(ui, &p, "Outline colour"); let mut k = t.outline_color; if color(ui, &mut k, "Outline colour").changed() { a.each(c, Some("ocol"), |c| c.text_mut().unwrap().outline_color = k); } }); }
    plain(a, ui, c, "Shadow", t.shadow, 0.0, 100.0, 0.0, "%", |c, v| c.text_mut().unwrap().shadow = v);
    if t.shadow > 0.0 { ui.horizontal(|ui| { hint(ui, &p, "Shadow colour"); let mut k = t.shadow_color; if color(ui, &mut k, "Shadow colour").changed() { a.each(c, Some("scol"), |c| c.text_mut().unwrap().shadow_color = k); } }); }
    if toggle(ui, &p, t.bg, "Box behind the text", "") { a.each(c, None, |c| c.text_mut().unwrap().bg = !t.bg); }
    if t.bg {
        ui.horizontal(|ui| { hint(ui, &p, "Box colour"); let mut k = t.bg_color; if color(ui, &mut k, "Box colour").changed() { a.each(c, Some("bcol"), |c| c.text_mut().unwrap().bg_color = k); } });
        plain(a, ui, c, "Box opacity", t.bg_opacity, 0.0, 100.0, 55.0, "%", |c, v| c.text_mut().unwrap().bg_opacity = v);
        plain(a, ui, c, "Round corners", t.bg_radius, 0.0, 100.0, 0.0, "%", |c, v| c.text_mut().unwrap().bg_radius = v);
    }
    fades(a, ui, c);
}
fn font_name(a: &App, id: &str) -> String { BUILTIN_FONTS.iter().find(|b| b.0 == id).map(|b| b.1.to_owned()).or_else(|| id.strip_prefix("sys:").map(str::to_owned)).or_else(|| a.p.fonts.iter().find(|f| f.id == id).map(|f| f.name.clone())).unwrap_or_else(|| "Figtree (Sans)".into()) }
