//! Titles: turns a text clip into a picture. Shaping (ligatures, right-to-left,
//! emoji, fonts for other scripts) comes from cosmic-text.
use cosmic_text::{fontdb, Align as CAlign, Attrs, Buffer, CacheKeyFlags, Family, FontSystem, LetterSpacing, Metrics, Shaping, Style, Weight, Wrap};
use kf_core::{Align, Font, TextProps};
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::Arc;
use swash::scale::{image::Content, Render, ScaleContext, Source, StrikeWith};
use swash::zeno::{Angle, Format, Join, Stroke, Transform, Vector};

/// Premultiplied RGBA. `ox, oy, bw, bh`: where the block of text itself (without
/// shadow, outline and box around it) lies in the picture.
pub struct Raster { pub id: u64, pub w: u32, pub h: u32, pub ox: f32, pub oy: f32, pub bw: f32, pub bh: f32, pub lines: u32, pub size: f32, pub px: Vec<u8> }

/// A collection says itself how many fonts it holds, and the reader makes room
/// for all of them at once: a false number would ask for gigabytes.
fn plausible(d: &[u8]) -> bool {
    if d.len() < 12 { return false; }
    let n = u32::from_be_bytes([d[8], d[9], d[10], d[11]]) as usize;
    &d[..4] != b"ttcf" || (n <= 64 && 12 + n * 4 <= d.len())
}
/// A font that came with the project.
struct Custom { name: String, path: std::path::PathBuf, data: Option<Arc<Vec<u8>>>, few: Vec<fontdb::ID>, all: Vec<fontdb::ID>, bytes: u64 }
/// For every new combination of font, bold and italic the shaping library opens each
/// font file it knows, hundreds of them. So it knows only our own fonts, the project's
/// and those in use (`few`). Only text with a letter that these lack gets to see `all`.
pub struct TextEngine { few: FontSystem, all: Option<FontSystem>, ctx: ScaleContext, cache: HashMap<u64, (Arc<Raster>, u64)>, tick: u64, /** families of this computer that cannot be drawn with */ broken: std::collections::HashSet<String>, /** fonts put aside, not told yet */ fell: Vec<String>, custom: HashMap<String, Custom> }
/// The weight to ask for: one this family has. Asked for another (bold, in a family that
/// has no bold), the library takes a different family that has it. Bold is then drawn by hand.
fn weight(db: &fontdb::Database, fam: Family, want: Weight, style: Style) -> (Weight, Option<fontdb::ID>) {
    let Some(id) = db.query(&fontdb::Query { families: &[fam], weight: want, style, ..Default::default() }) else { return (want, None) };
    let Some(own) = db.face(id).map(|f| f.weight).filter(|w| *w != want) else { return (want, Some(id)) };
    // (An upright bold serves for a bold italic: it can be slanted.)
    let name = db.family_name(&fam); if db.faces().any(|f| f.weight == want && f.families.iter().any(|x| x.0 == name)) { return (want, Some(id)); }
    let bends = db.with_face_data(id, |d, i| swash::FontRef::from_index(d, i as usize).and_then(|f| f.variations().find_by_tag(swash::Tag::from_be_bytes(*b"wght"))).is_some_and(|v| (v.min_value()..=v.max_value()).contains(&(want.0 as f32)))).unwrap_or(false);
    (if bends { want } else { own }, Some(id))
}
#[cfg(test)] thread_local! { static BREAKS: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) }; }
fn system(db: fontdb::Database) -> FontSystem { FontSystem::new_with_locale_and_db("en-US".into(), db) }

const MAX_SIDE: usize = 8192;
/// Text wraps at this share of the frame's width.
pub const WRAP: f32 = 0.86;

impl Default for TextEngine { fn default() -> Self { Self::new() } }
/// The computer's fonts and our own. Looking through hundreds of font files takes
/// a while, so it happens once, beside the start of the program.
pub fn installed() -> &'static (fontdb::Database, Vec<String>) {
    static ALL: std::sync::OnceLock<(fontdb::Database, Vec<String>)> = std::sync::OnceLock::new();
    ALL.get_or_init(|| {
        let mut db = fontdb::Database::new();
        db.load_system_fonts();
        own(&mut db);
        let mut families: Vec<String> = db.faces().filter_map(|f| f.families.first().map(|x| x.0.clone())).filter(|n| !n.starts_with('.') && n.len() <= 100).collect();
        families.sort_by_key(|s| s.to_lowercase());
        families.dedup();
        // The generic names, pointed at what the machine really has.
        let pick = |names: &[&str]| names.iter().find(|n| families.iter().any(|f| f == *n)).map(|s| s.to_string()).unwrap_or_else(|| "Figtree".into());
        db.set_sans_serif_family(pick(&["Arial", "Helvetica", "Liberation Sans", "DejaVu Sans", "Noto Sans"]));
        db.set_serif_family(pick(&["Georgia", "Times New Roman", "Liberation Serif", "DejaVu Serif", "Noto Serif"]));
        db.set_monospace_family(pick(&["Courier New", "Consolas", "Liberation Mono", "DejaVu Sans Mono"]));
        (db, families)
    })
}

fn own(db: &mut fontdb::Database) { for f in [&include_bytes!("../assets/Figtree.ttf")[..], include_bytes!("../assets/Figtree-Italic.ttf"), include_bytes!("../assets/Caprasimo.ttf")] { db.load_font_source(fontdb::Source::Binary(Arc::new(f))); } }

impl TextEngine {
    pub fn new() -> TextEngine {
        let mut db = fontdb::Database::new(); own(&mut db);
        TextEngine { few: system(db), all: None, ctx: ScaleContext::new(), cache: HashMap::new(), tick: 0, custom: HashMap::new(), broken: Default::default(), fell: vec![] }
    }
    /// Fonts installed on this computer.
    pub fn families(&self) -> &'static [String] { &installed().1 }
    /// Whether the few fonts are enough for this family; fetches it if need be.
    fn few_have(&mut self, name: &str) -> bool {
        let there = |db: &fontdb::Database| db.faces().any(|f| f.families.iter().any(|x| x.0 == name));
        if matches!(name, "Figtree" | "Caprasimo") { return !self.custom.values().any(|c| c.name == name); }
        let mine = self.custom.values().any(|c| c.name == name);
        // The same name twice: which one counts is decided among all, always alike.
        if mine { return !there(&installed().0); }
        if there(self.few.db()) { return true; }
        let new: Vec<_> = installed().0.faces().filter(|f| f.families.iter().any(|x| x.0 == name)).cloned().collect();
        if new.is_empty() { return false; }
        // A few families at a time; the library forgets its lists with the system.
        let mut db = self.few.db().clone(); for f in new { db.push_face_info(f); } self.few = system(db);
        true
    }
    fn all(&mut self) {
        if self.all.is_some() { return; }
        let mut db = installed().0.clone();
        // Opened once now instead of again for every combination.
        let ids: Vec<_> = db.faces().map(|f| f.id).collect();
        // SAFETY: the same the library does with each font it draws: read-only views of font files in the system's folders.
        for i in ids { unsafe { db.make_shared_face_data(i); } }
        for c in self.custom.values_mut() { if let Some(d) = &c.data { c.all = db.load_font_source(fontdb::Source::Binary(d.clone())).to_vec(); } }
        self.all = Some(system(db));
    }
    /// Loads a project's own font files. Returns the names that did not work.
    pub fn sync_fonts(&mut self, fonts: &[Font]) -> Vec<String> {
        // Fonts of a project that is gone, or whose file changed place, go first.
        let gone: Vec<String> = self.custom.iter().filter(|(id, c)| !fonts.iter().any(|f| f.id == **id && f.path == c.path)).map(|(id, _)| id.clone()).collect();
        for id in &gone { if let Some(c) = self.custom.remove(id) { for i in c.few { self.few.db_mut().remove_face(i); } if let Some(a) = &mut self.all { for i in c.all { a.db_mut().remove_face(i); } } } }
        if !gone.is_empty() { self.cache.clear(); }
        // Those that brought the drawing down since the last time are told here too.
        let mut bad = std::mem::take(&mut self.fell);
        for f in fonts {
            if self.custom.contains_key(&f.id) { continue; }
            // All fonts of a project together: enough for any film, not enough to fill the memory.
            let room = (400u64 << 20).saturating_sub(self.custom.values().map(|c| c.bytes).sum());
            let mut c = Custom { name: String::new(), path: f.path.clone(), data: None, few: vec![], all: vec![], bytes: 0 };
            if let Some(d) = kf_core::safety::read_limited(&f.path, (30 << 20).min(room)).ok().filter(|d| plausible(d)) {
                c.bytes = d.len() as u64;
                let d = Arc::new(d);
                c.few = self.few.db_mut().load_font_source(fontdb::Source::Binary(d.clone())).to_vec();
                if let Some(a) = &mut self.all { c.all = a.db_mut().load_font_source(fontdb::Source::Binary(d.clone())).to_vec(); }
                c.data = Some(d);
                c.name = c.few.first().and_then(|i| self.few.db().face(*i)).and_then(|f| f.families.first()).map(|x| x.0.clone()).unwrap_or_default();
            }
            if c.name.is_empty() { bad.push(f.name.clone()); }
            self.custom.insert(f.id.clone(), c); self.cache.clear();
        }
        bad
    }
    fn family<'a>(&'a self, id: &'a str) -> Family<'a> {
        match id {
            "figtree" => Family::Name("Figtree"), "caprasimo" => Family::Name("Caprasimo"), "sans" => Family::SansSerif, "serif" => Family::Serif, "mono" => Family::Monospace,
            _ => match id.strip_prefix("sys:") { Some(n) => Family::Name(n), None => match self.custom.get(id) { Some(c) if !c.name.is_empty() => Family::Name(&c.name), _ => Family::Name("Figtree") } },
        }
    }
    /// Bytes of finished pictures it keeps.
    pub fn held(&self) -> usize { self.cache.values().map(|v| v.0.px.len()).sum() }
    /// The text at `size` pixels, wrapped for a frame `frame_w` wide.
    pub fn raster(&mut self, t: &TextProps, size: f32, frame_w: f32) -> Option<Arc<Raster>> {
        if t.content.trim().is_empty() { return None; }
        let size = size.clamp(4.0, 2000.0);
        let mut h = std::collections::hash_map::DefaultHasher::new();
        serde_json::to_string(t).unwrap_or_default().hash(&mut h);
        (size.to_bits(), frame_w.to_bits()).hash(&mut h);
        let id = h.finish();
        self.tick += 1;
        if let Some((r, used)) = self.cache.get_mut(&id) { *used = self.tick; return Some(r.clone()); }
        let r = Arc::new(self.draw(t, size, frame_w, id)?);
        // Not too many and not too large, but always those that stand together in one picture.
        while self.cache.len() >= 64 || self.cache.len() > 8 && self.held() > 96 << 20 {
            let Some(k) = self.cache.iter().min_by_key(|(_, v)| v.1).map(|(k, _)| *k) else { break }; self.cache.remove(&k);
        }
        self.cache.insert(id, (r.clone(), self.tick));
        Some(r)
    }
    /// A damaged font can bring the library down that lays the letters out. It then goes
    /// aside, and the text is drawn without it.
    fn draw(&mut self, t: &TextProps, size: f32, frame_w: f32, id: u64) -> Option<Raster> {
        for turn in 0..3 {
            if let Ok(r) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| self.draw_once(t, size, frame_w, id))) { return r; }
            // First the font the text asks for; if that was not it, one that stood in for a missing letter.
            let own = self.custom.contains_key(&t.font);
            if turn == 0 && !own { let n = self.name_of(&t.font); self.broken.insert(n); }
            for (k, c) in self.custom.iter_mut().filter(|(k, c)| c.data.is_some() && (turn > 0 || own && **k == t.font)) { self.fell.push(c.path.file_stem().map_or_else(|| k.clone(), |s| s.to_string_lossy().into_owned())); c.data = None; c.name.clear(); c.bytes = 0; }
            self.afresh();
        }
        None
    }
    /// Everything the library remembers, new: it was left in the middle of something.
    fn afresh(&mut self) {
        let mut db = fontdb::Database::new(); own(&mut db);
        for c in self.custom.values_mut() { c.all.clear(); c.few = c.data.as_ref().map(|d| db.load_font_source(fontdb::Source::Binary(d.clone())).to_vec()).unwrap_or_default(); }
        self.few = system(db); self.all = None; self.ctx = ScaleContext::new(); self.cache.clear();
    }
    fn name_of(&self, font: &str) -> String { match self.family(font) { Family::Name(n) => n.to_owned(), f => installed().0.family_name(&f).to_owned() } }
    fn draw_once(&mut self, t: &TextProps, size: f32, frame_w: f32, id: u64) -> Option<Raster> {
        #[cfg(test)] if BREAKS.with(|b| b.borrow().as_deref().is_some_and(|b| self.custom.values().any(|c| c.data.is_some() && c.path.ends_with(b)) || self.name_of(&t.font) == b && !self.broken.contains(b))) { panic!("test"); }
        let name = Some(self.name_of(&t.font)).filter(|n| !self.broken.contains(n)).unwrap_or_else(|| "Figtree".into());
        if self.few_have(&name) { if let Ok(r) = self.draw_with(t, size, frame_w, id, &name, false) { return r; } }
        self.all();
        self.draw_with(t, size, frame_w, id, &name, true).unwrap_or(None)
    }
    /// `Err`: this family lacks a letter.
    fn draw_with(&mut self, t: &TextProps, size: f32, frame_w: f32, id: u64, name: &str, all: bool) -> Result<Option<Raster>, ()> {
        let fs = if all { self.all.as_mut().ok_or(())? } else { &mut self.few };
        let line = (size * t.line_height as f32).round().max(1.0);
        let mut buf = Buffer::new(fs, Metrics::new(size, line));
        // Among all fonts the general names stay general: what stands in for a missing letter depends on it.
        let fam = match t.font.as_str() { "mono" if all => Family::Monospace, "serif" if all => Family::Serif, "sans" if all => Family::SansSerif, _ => Family::Name(name) };
        let style = if t.italic { Style::Italic } else { Style::Normal };
        let mut at = Attrs::new().family(fam).style(style);
        let want = if t.bold { Weight::BOLD } else { Weight::NORMAL }; let (own, face) = weight(fs.db(), fam, want, style);
        at = at.weight(own);
        at.letter_spacing_opt = (t.letter_spacing != 0.0).then_some(LetterSpacing(t.letter_spacing as f32 / 100.0));
        buf.set_wrap(Wrap::WordOrGlyph);
        buf.set_size(Some(frame_w * WRAP), None);
        let align = match t.align { Align::Left => CAlign::Left, Align::Center => CAlign::Center, Align::Right => CAlign::Right };
        let text: String = t.content.split('\n').take(60).collect::<Vec<_>>().join("\n");
        if !all || own == want { buf.set_text(&text, &at, Shaping::Advanced, Some(align)); } else {
            // Words that need another font anyway get it in the weight that was asked for.
            let has = |w: &str| face.is_some_and(|id| fs.db().with_face_data(id, |d, i| swash::FontRef::from_index(d, i as usize).is_some_and(|r| { let m = r.charmap(); w.chars().all(|c| c.is_whitespace() || m.map(c) != 0) })).unwrap_or(false));
            let words: Vec<(&str, Attrs)> = text.split_inclusive(char::is_whitespace).map(|w| (w, if has(w) { at.clone() } else { at.clone().weight(want) })).collect();
            buf.set_rich_text(words, &at, Shaping::Advanced, Some(align));
        }
        buf.shape_until_scroll(fs, false);
        // (A letter borrowed from another font in use would depend on what is in use.)
        if !all && buf.layout_runs().any(|r| r.glyphs.iter().any(|g| g.glyph_id == 0 || !fs.db().face(g.font_id).is_some_and(|f| f.families.iter().any(|x| x.0 == name)))) { return Err(()); }
        let (mut left, mut right, mut bottom) = (f32::MAX, 0.0f32, 0.0f32);
        let mut lines = 0;
        for r in buf.layout_runs() {
            lines += 1;
            bottom = bottom.max(r.line_top + r.line_height);
            for g in r.glyphs { left = left.min(g.x); right = right.max(g.x + g.w); }
        }
        if right <= left { return Ok(None); }
        let (bw, bh) = (right - left, bottom);
        let outline = size * t.outline as f32 / 100.0 * 0.4;
        let shadow = size * t.shadow as f32 / 100.0 * 0.35;
        let (px, py) = if t.bg { (size * 0.5, size * 0.32) } else { (0.0, 0.0) };
        // Room for italics, tall accents, outline and shadow.
        let pad = (size * 0.35 + outline).max(shadow * 2.2 + outline).ceil();
        let (mx, my) = (pad.max(px + 2.0), pad.max(py + 2.0));
        let (w, h) = ((bw + 2.0 * mx).ceil() as usize, (bh + 2.0 * my).ceil() as usize);
        if w > MAX_SIDE || h > MAX_SIDE {
            // Bigger than a texture can be: draw smaller, it is stretched back.
            let k = (MAX_SIDE as f32 - 64.0) / w.max(h) as f32;
            if size * k < 4.0 || k > 0.999 { return Ok(None); }
            return self.draw_with(t, size * k, frame_w * k, id, name, all);
        }
        let (mut fill, mut stroke) = (vec![0u8; w * h], if outline > 0.2 { vec![0u8; w * h] } else { vec![] });
        let mut colour: Vec<(i32, i32, u32, u32, Vec<u8>)> = vec![];
        let runs: Vec<(f32, Vec<cosmic_text::LayoutGlyph>)> = buf.layout_runs().map(|r| (r.line_y, r.glyphs.to_vec())).collect();
        for (line_y, glyphs) in runs {
            for g in glyphs {
                let (x, y) = (mx - left + g.x + g.font_size * g.x_offset, my + line_y - g.font_size * g.y_offset + g.y);
                let Some(font) = fs.get_font(g.font_id, g.font_weight) else { continue };
                let fr = font.as_swash();
                let wght = swash::Tag::from_be_bytes(*b"wght");
                let var = fr.variations().find_by_tag(wght);
                let mut b = self.ctx.builder(fr).size(g.font_size).hint(false);
                if let Some(v) = var { b = b.normalized_coords(fr.variations().normalized_coords([(wght, (g.font_weight.0 as f32).clamp(v.min_value(), v.max_value()))])); }
                let mut sc = b.build();
                // A family without a bold: thicken it.
                let face = fs.db().face(g.font_id);
                let fake_bold = t.bold && var.is_none() && face.is_some_and(|f| f.weight.0 < 600);
                let slant = g.cache_key_flags.contains(CacheKeyFlags::FAKE_ITALIC).then(|| Transform::skew(Angle::from_degrees(14.0), Angle::from_degrees(0.0)));
                if !near(&mut sc, g.glyph_id) { continue; }
                let (ix, iy) = (x.floor(), y.floor());
                let off = Vector::new(x - ix, iy - y);
                let mut srcs = vec![Source::ColorOutline(0), Source::ColorBitmap(StrikeWith::BestFit), Source::Outline];
                if sc.has_color_bitmaps() && !small_picture(font.data(), face.map_or(0, |f| f.index), g.glyph_id, g.font_size) { srcs.remove(1); }
                if let Some(im) = Render::new(&srcs).format(Format::Alpha).offset(off).transform(slant).embolden(if fake_bold { size / 30.0 } else { 0.0 }).render(&mut sc, g.glyph_id) {
                    let (gx, gy) = (ix as i32 + im.placement.left, iy as i32 - im.placement.top);
                    match im.content {
                        Content::Mask => blit(&mut fill, w, h, gx, gy, im.placement.width, im.placement.height, &im.data),
                        Content::Color => colour.push((gx, gy, im.placement.width, im.placement.height, im.data)),
                        Content::SubpixelMask => {}
                    }
                }
                if !stroke.is_empty() {
                    if let Some(im) = Render::new(&[Source::Outline]).format(Format::Alpha).offset(off).transform(slant).style({ let mut s = Stroke::new(outline * 2.0 + if fake_bold { size / 30.0 } else { 0.0 }); s.join(Join::Round); s }).render(&mut sc, g.glyph_id) {
                        blit(&mut stroke, w, h, ix as i32 + im.placement.left, iy as i32 - im.placement.top, im.placement.width, im.placement.height, &im.data);
                    }
                }
            }
        }
        let mut px_out = vec![0f32; w * h * 4];
        if t.bg {
            let a = t.bg_opacity as f32 / 100.0;
            let (x0, y0, x1, y1) = (mx - px, my - py, mx + bw + px, my + bh + py);
            let r = t.bg_radius as f32 / 100.0 * (x1 - x0).min(y1 - y0) / 2.0;
            let (cx, cy, hw, hh) = ((x0 + x1) / 2.0, (y0 + y1) / 2.0, (x1 - x0) / 2.0, (y1 - y0) / 2.0);
            let c = t.bg_color.map(|v| v as f32 / 255.0);
            for yy in 0..h { for xx in 0..w {
                let (dx, dy) = ((xx as f32 + 0.5 - cx).abs() - hw + r, (yy as f32 + 0.5 - cy).abs() - hh + r);
                let d = dx.max(0.0).hypot(dy.max(0.0)) + dx.max(dy).min(0.0) - r;
                let cov = (0.5 - d).clamp(0.0, 1.0) * a;
                if cov > 0.0 { over(&mut px_out[(yy * w + xx) * 4..], c, cov); }
            } }
        }
        if shadow > 0.2 {
            let mut m: Vec<f32> = (0..w * h).map(|i| fill[i].max(stroke.get(i).copied().unwrap_or(0)) as f32 / 255.0).collect();
            for (gx, gy, gw, gh, d) in &colour { for yy in 0..*gh as i32 { for xx in 0..*gw as i32 { let (x, y) = (gx + xx, gy + yy); if x >= 0 && y >= 0 && (x as usize) < w && (y as usize) < h { let i = y as usize * w + x as usize; m[i] = m[i].max(d[((yy * *gw as i32 + xx) * 4 + 3) as usize] as f32 / 255.0); } } } }
            let r = (shadow * 0.35).round().max(1.0) as usize;
            for _ in 0..3 { box_blur(&mut m, w, h, r); }
            let (dx, dy) = ((shadow * 0.35) as usize, (shadow * 0.5) as usize);
            let c = t.shadow_color.map(|v| v as f32 / 255.0);
            for y in dy..h { for x in dx..w { let a = m[(y - dy) * w + x - dx] * 0.85; if a > 0.002 { over(&mut px_out[(y * w + x) * 4..], c, a); } } }
        }
        if !stroke.is_empty() { let c = t.outline_color.map(|v| v as f32 / 255.0); for i in 0..w * h { let a = stroke[i].max(fill[i]); if a > 0 { over(&mut px_out[i * 4..], c, a as f32 / 255.0); } } }
        let c = t.color.map(|v| v as f32 / 255.0);
        for i in 0..w * h { if fill[i] > 0 { over(&mut px_out[i * 4..], c, fill[i] as f32 / 255.0); } }
        for (gx, gy, gw, gh, d) in &colour { for yy in 0..*gh as i32 { for xx in 0..*gw as i32 {
            let (x, y) = (gx + xx, gy + yy);
            if x < 0 || y < 0 || x as usize >= w || y as usize >= h { continue; }
            let s = &d[((yy * *gw as i32 + xx) * 4) as usize..][..4];
            over(&mut px_out[(y as usize * w + x as usize) * 4..], [s[0] as f32 / 255.0, s[1] as f32 / 255.0, s[2] as f32 / 255.0], s[3] as f32 / 255.0);
        } } }
        let px = px_out.iter().map(|v| (v * 255.0 + 0.5) as u8).collect();
        Ok(Some(Raster { id, w: w as u32, h: h as u32, ox: mx, oy: my, bw, bh, lines, size, px }))
    }
}
/// Can the drawing library handle the outlines of this letter? Points far away (a damaged font)
/// run over in its sums, and it then goes on for ever and fills the memory.
fn near(sc: &mut swash::scale::Scaler, glyph: u16) -> bool {
    const FAR: f32 = MAX_SIDE as f32; const LONG: f32 = 512.0 * FAR;
    let fits = |o: &swash::scale::outline::Outline| {
        let (mut last, mut long) = (o.points().first().copied().unwrap_or_default(), 0.0);
        o.points().iter().all(|p| { long += (p.x - last.x).abs() + (p.y - last.y).abs(); last = *p; p.x.abs() < FAR && p.y.abs() < FAR && long < LONG })
    };
    sc.scale_color_outline(glyph).is_none_or(|o| fits(&o)) && sc.scale_outline(glyph).is_none_or(|o| fits(&o))
}
/// A letter that is a picture (an emoji) gets as much room as the font says it needs. Is that sane,
/// in every size the font has it?
fn small_picture(font: &[u8], index: u32, glyph: u16, size: f32) -> bool {
    use skrifa::bitmap::{BitmapData, BitmapFormat, BitmapStrikes};
    let Ok(f) = skrifa::FontRef::from_index(font, index) else { return false };
    let mut some = false;
    [BitmapFormat::Sbix, BitmapFormat::Cbdt].into_iter().filter_map(|k| BitmapStrikes::with_format(&f, k)).flat_map(|s| s.iter().filter_map(|s| Some((s.ppem(), s.get(skrifa::GlyphId::from(glyph))?))).collect::<Vec<_>>()).all(|(ppem, g)| {
        some = true;
        let side = match g.data { BitmapData::Png(d) => d.get(16..24).map_or(u32::MAX, |d| u32::from_be_bytes([d[0], d[1], d[2], d[3]]).max(u32::from_be_bytes([d[4], d[5], d[6], d[7]]))), _ => g.width.max(g.height) };
        side <= 4096 && side as f32 * size / ppem.max(1.0) <= MAX_SIDE as f32
    }) && some
}
/// Straight colour over a premultiplied pixel.
fn over(d: &mut [f32], c: [f32; 3], a: f32) { for i in 0..3 { d[i] = c[i] * a + d[i] * (1.0 - a); } d[3] = a + d[3] * (1.0 - a); }
fn blit(dst: &mut [u8], w: usize, h: usize, gx: i32, gy: i32, gw: u32, gh: u32, src: &[u8]) {
    for y in 0..gh as i32 { let dy = gy + y; if dy < 0 || dy as usize >= h { continue; } for x in 0..gw as i32 { let dx = gx + x; if dx < 0 || dx as usize >= w { continue; } let d = &mut dst[dy as usize * w + dx as usize]; let s = src[(y * gw as i32 + x) as usize]; *d = (*d).max(s); } }
}
fn box_blur(m: &mut [f32], w: usize, h: usize, r: usize) {
    let k = 1.0 / (2 * r + 1) as f32;
    let mut line = vec![0f32; w.max(h)];
    let mut run = |get: &dyn Fn(usize) -> usize, n: usize, m: &mut [f32]| {
        for (i, v) in line[..n].iter_mut().enumerate() { *v = m[get(i)]; }
        let mut s: f32 = line[..(r + 1).min(n)].iter().sum();
        for i in 0..n { m[get(i)] = s * k; if i + r + 1 < n { s += line[i + r + 1]; } if i >= r { s -= line[i - r]; } }
    };
    for y in 0..h { run(&|x| y * w + x, w, m); }
    for x in 0..w { run(&|y| y * w + x, h, m); }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_font_that_breaks_the_library_goes_aside() {
        let d = std::env::temp_dir().join(format!("kf-breaks-{}", std::process::id())); std::fs::create_dir_all(&d).unwrap(); let f = d.join("evil.ttf"); std::fs::write(&f, include_bytes!("../assets/Caprasimo.ttf")).unwrap();
        let fonts = [Font { id: "x".into(), name: "x".into(), path: f }]; let mut e = TextEngine::new(); assert!(e.sync_fonts(&fonts).is_empty());
        let t = |font: &str| TextProps { content: "Hamburg".into(), font: font.into(), ..Default::default() }; let plain = e.raster(&t("figtree"), 30.0, 900.0).unwrap().px.clone(); assert!(e.raster(&t("x"), 30.0, 900.0).unwrap().px != plain);
        // The chosen font; then one that only stands by for missing letters; then one of the computer's own.
        BREAKS.with(|b| *b.borrow_mut() = Some("evil.ttf".into()));
        for ask in ["x", "figtree"] { e = TextEngine::new(); e.sync_fonts(&fonts); assert!(e.raster(&t(ask), 30.0, 900.0).unwrap().px == plain, "{ask}"); assert_eq!(e.sync_fonts(&fonts), ["evil"]); assert!(e.sync_fonts(&fonts).is_empty()); assert!(e.raster(&t(ask), 31.0, 900.0).is_some()); }
        BREAKS.with(|b| *b.borrow_mut() = Some("Caprasimo".into())); e = TextEngine::new(); assert!(e.raster(&t("caprasimo"), 30.0, 900.0).unwrap().px == plain); assert!(e.fell.is_empty());
        BREAKS.with(|b| *b.borrow_mut() = None); std::fs::remove_dir_all(d).unwrap();
    }
    /// A damaged font whose letters reach very far: it once froze the program and filled the memory.
    #[test]
    fn letters_that_reach_too_far_are_left_out() {
        let d = std::env::temp_dir().join(format!("kf-far-{}", std::process::id())); std::fs::create_dir_all(&d).unwrap(); let f = d.join("far.ttf"); std::fs::write(&f, include_bytes!("../tests/data/far.ttf")).unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut e = TextEngine::new(); assert!(e.sync_fonts(&[Font { id: "x".into(), name: "x".into(), path: f }]).is_empty());
            for outline in [0.0, 40.0] { for size in [30.0, 300.0, 1000.0] {
                let r = e.raster(&TextProps { content: "Hi".into(), font: "x".into(), outline, ..Default::default() }, size, 1e5).unwrap();
                assert!(r.px.chunks(4).any(|p| p[3] == 255), "the i is still there"); assert!(e.fell.is_empty(), "the library broke down over it");
            } }
            std::fs::remove_dir_all(d).unwrap(); tx.send(()).unwrap();
        });
        assert_eq!(rx.recv_timeout(std::time::Duration::from_secs(60)), Ok(()));
        // An ordinary letter is drawn however big it is.
        let mut e = TextEngine::new(); assert!(e.raster(&TextProps { content: "W".into(), font: "caprasimo".into(), ..Default::default() }, 6000.0, 1e6).unwrap().px.chunks(4).any(|p| p[3] == 255));
    }
    /// (`one-emoji.ttf` is one picture out of Noto Color Emoji, SIL Open Font License.)
    #[test]
    fn letters_that_are_pictures_of_a_false_size_are_left_out() {
        let good = include_bytes!("../tests/data/one-emoji.ttf"); let png = good.windows(4).position(|w| w == b"IHDR").unwrap() + 4;
        assert!(small_picture(good, 0, 1, 300.0)); assert!(!small_picture(good, 0, 0, 300.0));
        let d = std::env::temp_dir().join(format!("kf-pics-{}", std::process::id())); std::fs::create_dir_all(&d).unwrap();
        for (i, (w, h)) in [(136u32, 128u32), (60_000, 60_000), (u32::MAX, 1), (1, u32::MAX), (4097, 4)].into_iter().enumerate() {
            let mut f = good.to_vec(); f[png..png + 4].copy_from_slice(&w.to_be_bytes()); f[png + 4..png + 8].copy_from_slice(&h.to_be_bytes());
            assert_eq!(small_picture(&f, 0, 1, 300.0), i == 0, "{w}x{h}");
            let p = d.join(format!("{i}.ttf")); std::fs::write(&p, f).unwrap(); let mut e = TextEngine::new(); e.sync_fonts(&[Font { id: "x".into(), name: "x".into(), path: p }]); assert_eq!(e.custom["x"].name, "Noto Color Emoji");
            let r = e.raster(&TextProps { content: "\u{1F600}".into(), font: "x".into(), ..Default::default() }, 300.0, 1900.0);
            if i == 0 { assert!(r.unwrap().px.chunks(4).any(|p| p[3] == 255 && p[0] > p[2] + 50), "a yellow face"); }
        }
        std::fs::remove_dir_all(d).unwrap();
    }
    /// Whatever is chosen, a family that has the letters draws them itself.
    #[test]
    fn a_title_keeps_its_font() {
        let mut e = TextEngine::new(); let (mut n, mut odd) = (0, 0);
        let fams: Vec<String> = ["figtree", "caprasimo", "sans", "serif", "mono"].iter().map(|s| s.to_string()).chain(e.families().iter().map(|f| format!("sys:{f}"))).collect();
        for f in fams { for (bold, italic) in [(false, false), (true, false), (false, true), (true, true)] {
            let t = TextProps { content: "Hamburg".into(), font: f.clone(), bold, italic, ..Default::default() };
            let name = match e.family(&t.font) { Family::Name(n) => n.to_owned(), g => installed().0.family_name(&g).to_owned() };
            assert!(e.few_have(&name), "{name}");
            let has = installed().0.faces().filter(|x| x.families.iter().any(|y| y.0 == name)).all(|x| installed().0.with_face_data(x.id, |d, i| swash::FontRef::from_index(d, i as usize).is_some_and(|r| "Hamburg".chars().all(|c| r.charmap().map(c) != 0))).unwrap_or(false));
            if !has { odd += 1; continue; }
            n += 1; assert!(e.draw_with(&t, 30.0, 900.0, 0, &name, false).is_ok_and(|r| r.is_some()), "{name} bold {bold} italic {italic} is drawn with another font");
            e.all(); let (a, b) = (e.draw_with(&t, 30.0, 900.0, 0, &name, false).unwrap().unwrap(), e.draw_with(&t, 30.0, 900.0, 0, &name, true).unwrap().unwrap()); assert!(a.px == b.px && a.w == b.w, "{name} differs among all fonts");
        } }
        println!("{n} titles; {odd} in fonts without these letters"); assert!(n > 12);
    }
}
