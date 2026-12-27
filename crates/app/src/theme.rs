//! Colours. The six themes and the custom-theme recipe are Kutforge 4's.
use eframe::egui::{self, Color32, CornerRadius, FontFamily, FontId, Stroke, TextStyle};
use kf_core::settings::CustomTheme;

#[derive(Clone, Copy, PartialEq)]
pub struct Pal { pub bg: Color32, pub panel: Color32, pub panel2: Color32, pub text: Color32, pub accent: Color32, pub accent_text: Color32, pub brand: Color32, pub dark: bool }

const fn c(h: u32) -> Color32 { Color32::from_rgb((h >> 16) as u8, (h >> 8) as u8, h as u8) }
const fn p(bg: u32, panel: u32, panel2: u32, text: u32, accent: u32, at: u32, brand: u32, dark: bool) -> Pal { Pal { bg: c(bg), panel: c(panel), panel2: c(panel2), text: c(text), accent: c(accent), accent_text: c(at), brand: c(brand), dark } }
pub const THEMES: [(&str, &str, Pal); 6] = [
    ("cream", "Cream", p(0xf5ead8, 0xf9f4ed, 0xebddc5, 0x201e1d, 0xc67139, 0xfffaf2, 0x8c491a, false)),
    ("dark", "Dark", p(0x201e1d, 0x2b2724, 0x171513, 0xf5ead8, 0xc67139, 0x201e1d, 0xe2985f, true)),
    ("sage", "Sage", p(0xeef1e6, 0xf6f8f0, 0xdfe6cd, 0x201e1d, 0x6d7d51, 0xfffdf5, 0x5f6f45, false)),
    ("blue", "Blue", p(0xe9eef5, 0xf3f6fa, 0xd7e2ee, 0x201e1d, 0x4a6fa5, 0xfffdf5, 0x33547a, false)),
    ("red", "Red", p(0xf5e9e6, 0xfaf1ef, 0xecd5d0, 0x201e1d, 0xb5473a, 0xfffaf2, 0x7a2e24, false)),
    ("purple", "Purple", p(0xeee8f2, 0xf6f2f8, 0xddd0e6, 0x201e1d, 0x7a5a9e, 0xfffdf5, 0x513a6b, false)),
];

pub fn hsl(h: f64, s: f64, l: f64) -> Color32 {
    let (h, s, l) = (h.rem_euclid(360.0), s.clamp(0.0, 100.0) / 100.0, l.clamp(0.0, 100.0) / 100.0);
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s; let x = c * (1.0 - ((h / 60.0) % 2.0 - 1.0).abs()); let m = l - c / 2.0;
    let (r, g, b) = match (h / 60.0) as u32 { 0 => (c, x, 0.0), 1 => (x, c, 0.0), 2 => (0.0, c, x), 3 => (0.0, x, c), 4 => (x, 0.0, c), _ => (c, 0.0, x) };
    let q = |v: f64| ((v + m) * 255.0).round() as u8;
    Color32::from_rgb(q(r), q(g), q(b))
}
fn lum(c: Color32) -> f64 { let f = |v: u8| { let v = v as f64 / 255.0; if v <= 0.03928 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) } }; 0.2126 * f(c.r()) + 0.7152 * f(c.g()) + 0.0722 * f(c.b()) }
pub fn contrast(a: Color32, b: Color32) -> f64 { let (a, b) = (lum(a) + 0.05, lum(b) + 0.05); if a > b { a / b } else { b / a } }
/// A theme from one hue: always as balanced as the built-in ones.
pub fn derive(hue: f64, dark: bool) -> Pal {
    let accent = hsl(hue, 46.0, 48.0);
    let (ink, paper) = (c(0x201e1d), c(0xfffaf2));
    let k = |a: (f64, f64), b: (f64, f64)| { let v = if dark { a } else { b }; hsl(hue, v.0, v.1) };
    Pal { bg: k((14.0, 13.0), (40.0, 92.0)), panel: k((16.0, 16.0), (35.0, 96.0)), panel2: k((18.0, 9.0), (38.0, 87.0)), text: if dark { c(0xf5ead8) } else { ink }, accent, accent_text: if contrast(accent, ink) >= contrast(accent, paper) { ink } else { paper }, brand: k((60.0, 63.0), (60.0, 33.0)), dark }
}
pub fn resolve(key: &str, custom: &[CustomTheme]) -> Pal {
    THEMES.iter().find(|t| t.0 == key).map(|t| t.2).or_else(|| custom.iter().find(|t| t.id == key).map(|t| derive(t.hue, t.base == "dark"))).unwrap_or(THEMES[0].2)
}

pub fn mix(a: Color32, b: Color32, t: f32) -> Color32 { let f = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8; Color32::from_rgb(f(a.r(), b.r()), f(a.g(), b.g()), f(a.b(), b.b())) }

impl Pal {
    /// The text colour, thinned: 1 = full.
    pub fn ink(&self, a: f32) -> Color32 { self.text.gamma_multiply(a) }
    /// Secondary text that still reads well on every panel.
    pub fn dim(&self) -> Color32 { mix(self.panel, self.text, 0.68) }
    pub fn line(&self) -> Color32 { mix(self.panel, self.text, if self.dark { 0.16 } else { 0.14 }) }
    pub fn field(&self) -> Color32 { if self.dark { mix(self.panel2, self.panel, 0.4) } else { mix(self.panel, Color32::WHITE, 0.6) } }
    pub fn hover(&self) -> Color32 { mix(self.panel, self.text, 0.07) }
    pub fn stage(&self) -> Color32 { if self.dark { c(0x121010) } else { c(0x2a2724) } }
    pub fn danger(&self) -> Color32 { if self.dark { c(0xf0806f) } else { c(0xa8321f) } }

    pub fn apply(&self, ctx: &egui::Context) {
        let me = *self;
        ctx.set_theme(if me.dark { egui::Theme::Dark } else { egui::Theme::Light });
        // The title bar too.
        ctx.send_viewport_cmd(egui::ViewportCommand::SetTheme(if me.dark { egui::SystemTheme::Dark } else { egui::SystemTheme::Light }));
        ctx.all_styles_mut(move |s| {
            let v = &mut s.visuals;
            *v = if me.dark { egui::Visuals::dark() } else { egui::Visuals::light() };
            v.override_text_color = Some(me.text);
            v.panel_fill = me.panel; v.window_fill = me.panel; v.extreme_bg_color = me.field(); v.text_edit_bg_color = Some(me.field()); v.faint_bg_color = me.hover();
            v.window_stroke = Stroke::new(1.0, me.line()); v.window_corner_radius = CornerRadius::same(14); v.menu_corner_radius = CornerRadius::same(14);
            v.selection.bg_fill = mix(me.panel, me.accent, 0.45); v.selection.stroke = Stroke::new(1.0, me.text);
            v.hyperlink_color = me.brand; v.slider_trailing_fill = true;
            v.popup_shadow = egui::Shadow { offset: [0, 6], blur: 22, spread: 0, color: Color32::from_black_alpha(if me.dark { 120 } else { 45 }) };
            v.window_shadow = egui::Shadow { offset: [0, 14], blur: 44, spread: 0, color: Color32::from_black_alpha(if me.dark { 150 } else { 70 }) };
            let r = CornerRadius::same(13);
            let w = &mut v.widgets;
            for (x, fill, line) in [(&mut w.noninteractive, me.panel, me.line()), (&mut w.inactive, me.field(), me.line()), (&mut w.hovered, mix(me.field(), me.text, 0.06), mix(me.line(), me.text, 0.25)), (&mut w.active, mix(me.field(), me.accent, 0.25), me.accent), (&mut w.open, mix(me.field(), me.text, 0.06), me.line())] {
                x.bg_fill = fill; x.weak_bg_fill = fill; x.bg_stroke = Stroke::new(1.0, line); x.fg_stroke = Stroke::new(1.2, me.text); x.corner_radius = r; x.expansion = 0.0;
            }
            let sp = &mut s.spacing;
            sp.item_spacing = egui::vec2(8.0, 7.0); sp.button_padding = egui::vec2(11.0, 5.0); sp.interact_size = egui::vec2(30.0, 28.0); sp.menu_margin = egui::Margin::same(6);
            sp.scroll = egui::style::ScrollStyle { bar_width: 8.0, floating: true, floating_width: 4.0, floating_allocated_width: 6.0, ..Default::default() };
            s.interaction.tooltip_delay = 0.45;
            s.interaction.selectable_labels = false;
            s.animation_time = 0.05;
            for (k, z) in [(TextStyle::Body, 13.5), (TextStyle::Button, 13.5), (TextStyle::Small, 11.5), (TextStyle::Heading, 18.0)] { s.text_styles.insert(k, FontId::new(z, FontFamily::Proportional)); }
        });
    }
}

pub fn semibold() -> FontFamily { FontFamily::Name("semibold".into()) }
pub fn display() -> FontFamily { FontFamily::Name("display".into()) }
pub fn fill_icons() -> FontFamily { FontFamily::Name("fill".into()) }
pub fn fonts(ctx: &egui::Context) {
    use std::sync::Arc;
    let mut f = egui::FontDefinitions::default();
    let mut add = |n: &str, b: &'static [u8]| { f.font_data.insert(n.into(), Arc::new(egui::FontData::from_static(b))); };
    add("ui", include_bytes!("../assets/ui-regular.ttf")); add("ui-semibold", include_bytes!("../assets/ui-semibold.ttf")); add("caprasimo", include_bytes!("../../engine/assets/Caprasimo.ttf"));
    egui_phosphor::add_to_fonts(&mut f, egui_phosphor::Variant::Regular);
    f.font_data.insert("phosphor-fill".into(), Arc::new(egui_phosphor::Variant::Fill.font_data()));
    let base = f.families[&FontFamily::Proportional].clone();
    let with = |first: &str| { let mut v = vec![first.to_owned()]; v.extend(base.iter().cloned()); v };
    f.families.insert(FontFamily::Proportional, with("ui"));
    f.families.insert(semibold(), with("ui-semibold"));
    f.families.insert(display(), with("caprasimo"));
    f.families.insert(fill_icons(), with("phosphor-fill"));
    ctx.set_fonts(f);
}

/// The colour a track is known by.
pub fn track_tint(p: &Pal, index: usize) -> Color32 {
    const HUES: [f64; 8] = [355.0, 145.0, 25.0, 195.0, 265.0, 325.0, 55.0, 205.0];
    hsl(HUES[index % 8], if p.dark { 32.0 } else { 45.0 }, if p.dark { 42.0 } else { 58.0 })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn text_is_readable_in_every_theme() {
        let mut all: Vec<Pal> = THEMES.iter().map(|t| t.2).collect();
        for h in 0..36 { all.push(derive(h as f64 * 10.0, false)); all.push(derive(h as f64 * 10.0, true)); }
        for p in all {
            for b in [p.bg, p.panel, p.panel2, p.field()] { assert!(contrast(p.text, b) > 7.0); }
            for b in [p.panel, p.bg, p.panel2] { assert!(contrast(p.dim(), b) > 4.0, "{}", contrast(p.dim(), b)); }
            assert!(contrast(p.accent_text, p.accent) > 3.0, "{:?} {}", p.accent, contrast(p.accent_text, p.accent));
        }
    }
}
