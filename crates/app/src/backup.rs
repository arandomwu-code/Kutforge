//! "Back up locally": older versions of the project at intervals, and the way
//! back to them. The rules about files are in `kf_core::backups`.
use crate::app::*;
use crate::theme::*;
use crate::widgets::*;
use eframe::egui::{self, vec2, Align, Layout, RichText, Sense, Stroke, StrokeKind, Ui};
use egui_phosphor::regular as i;
use kf_core::backups::{self, Stamp};
use kf_core::*;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// One version as the window shows it.
#[derive(Clone)] pub struct Version { pub file: backups::Entry, pub clips: usize, pub length: f64 }
pub struct State {
    pub list: Vec<Version>, read: bool,
    /// The change that the newest version holds.
    rev: Option<u64>,
    running: bool, wrong: Option<String>,
    /// Since when to count while there is no version yet, and when to try again.
    since: Instant, again: Instant,
}
impl Default for State { fn default() -> Self { let n = Instant::now(); State { list: vec![], read: false, rev: None, running: false, wrong: None, since: n, again: n } } }
/// What a background run found: which opening of a project it was for, the
/// change it saved, what came of it, whether a person asked, and the versions now.
pub struct Report { load: u64, rev: Option<u64>, result: Result<bool, String>, asked: bool, list: Vec<Version> }

fn look(root: &std::path::Path, uid: &str, known: &[Version]) -> Vec<Version> {
    backups::list(root, uid).into_iter().map(|e| known.iter().find(|k| k.file == e).cloned().unwrap_or_else(|| { let p = backups::open(&e.path).map(|l| l.project).unwrap_or_default(); Version { clips: p.clips.len(), length: p.duration(), file: e } })).collect()
}
/// "Today 14:05", "Yesterday 9:30", "Sun 20 Dec, 18:00".
pub fn when(t: Stamp, now: Stamp) -> String {
    let c = format!("{}:{:02}", t.hour, t.min);
    match now.days() - t.days() {
        0 => format!("Today {c}"), 1 => format!("Yesterday {c}"),
        // Day 0 of `days` was a Wednesday, 1 March of year 0.
        _ => format!("{} {} {}{}, {c}", ["Wed", "Thu", "Fri", "Sat", "Sun", "Mon", "Tue"][(t.days() - 1).rem_euclid(7) as usize], t.day, ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"][t.month as usize - 1], if t.year == now.year { String::new() } else { format!(" {}", t.year) }),
    }
}

impl App {
    pub fn backup_root(&self) -> PathBuf { self.set.backup_dir.as_ref().map(|d| d.join("Kutforge backups")).unwrap_or_else(|| self.dirs.data.join("backups")) }
    /// A file that is itself a version is only ever read.
    pub fn is_backup(&self, f: &std::path::Path) -> bool { f.starts_with(self.backup_root()) || f.starts_with(self.dirs.data.join("backups")) }
    /// Another project is on the table: find out which versions it has.
    pub fn backup_opened(&mut self) { self.back = State::default(); self.backup_run(false, false); }
    /// `write`: make a version; otherwise only look.
    pub fn backup_run(&mut self, write: bool, asked: bool) {
        if write { self.back.running = true; }
        let (p, root, keep, load, rev, known) = (self.p.clone(), self.backup_root(), self.set.backup_keep as usize, self.loads(), self.rev, self.back.list.clone());
        let (tx, ctx) = (self.tx.clone(), self.ctx.clone());
        std::thread::spawn(move || {
            static ONE: Mutex<()> = Mutex::new(()); let _g = ONE.lock().unwrap_or_else(|e| e.into_inner());
            let result = if write { make(&root, &p, keep) } else { Ok(false) };
            let _ = tx.send(Msg::Backup(Report { load, rev: write.then_some(rev), result, asked, list: look(&root, &p.uid, &known) })); ctx.request_repaint();
        });
    }
    pub fn backup_done(&mut self, r: Report) {
        if r.load != self.loads() { return; }
        self.back.list = r.list; self.back.read = true;
        let Some(rev) = r.rev else { return };
        self.back.running = false;
        match r.result {
            Ok(new) => {
                self.back.rev = Some(rev); self.back.since = Instant::now(); self.back.wrong = None;
                if r.asked { self.say(if new { "Backup saved" } else { "The newest backup is already up to date" }, false); }
            }
            Err(e) => {
                // Said once, not every minute.
                if r.asked || self.back.wrong.is_none() { self.say(&format!("The backup could not be written: {e}"), true); }
                self.back.wrong = Some(e); self.back.again = Instant::now() + Duration::from_secs(60);
            }
        }
    }
    /// Seconds until the next version is due.
    fn backup_wait(&self) -> f64 {
        let every = self.set.backup_minutes as f64 * 60.0;
        let here = self.back.since.elapsed().as_secs_f64();
        // The first one comes soon, or somebody who only ever works for a quarter of
        // an hour would never get any.
        if self.back.list.is_empty() { return (every.min(300.0) - here).max(self.back.again.saturating_duration_since(Instant::now()).as_secs_f64()); }
        // Counted across sessions: three short evenings make a version too.
        let gone = self.back.list.first().map_or(here, |v| ((Stamp::now().seconds() - v.file.at.seconds()) as f64).max(here));
        (every - gone).max(self.back.again.saturating_duration_since(Instant::now()).as_secs_f64())
    }
    pub fn backup_tick(&mut self) {
        let empty = self.p.clips.is_empty() && self.p.media.is_empty();
        if !self.set.backup_on || !self.back.read || self.back.running || empty || self.back.rev == Some(self.rev) || self.tl.drag.is_some() { return; }
        let w = self.backup_wait();
        if w <= 0.0 { self.backup_run(true, false); } else { self.ctx.request_repaint_after(Duration::from_secs_f64(w.clamp(0.05, 86400.0))); }
    }
    /// Back to an older version, as one step that can be undone.
    fn go_back(&mut self, v: &Version) {
        let l = match backups::open(&v.file.path) { Ok(l) => l, Err(e) => return self.say(&e, true) };
        // What is there now becomes a version too, so it survives closing the program.
        if self.set.backup_on && self.back.rev != Some(self.rev) { self.backup_run(true, false); }
        if self.player.playing() { self.pause(); }
        self.hist.seal();
        self.edit(None, |p| { let (uid, theme) = (p.uid.clone(), p.theme.clone()); *p = l.project; p.uid = uid; p.theme = theme; });
        self.sel.clear(); self.t = self.t.min(self.p.duration()); self.tl.fit = true; self.dialog = Dialog::None; self.check_missing(true);
        self.say(&format!("Back to: {}. Ctrl+Z returns to what you had.", when(v.file.at, Stamp::now())), false);
    }
}
fn make(root: &std::path::Path, p: &Arc<Project>, keep: usize) -> Result<bool, String> {
    // The chosen folder must exist already: a missing drive is not made up anew.
    if let Some(d) = root.parent() { if !d.is_dir() { return Err("the folder is not there. Is its drive connected?".into()); } }
    if !root.is_dir() { std::fs::create_dir(root).map_err(|e| e.to_string())?; }
    backups::write(root, &p.uid, p, keep, Stamp::now())
}

/// Settings > Backups.
pub fn settings(a: &mut App, ui: &mut Ui, frame: &eframe::Frame) {
    let p = a.pal; let on = a.set.backup_on;
    if toggle(ui, &p, on, "Back up locally", "Keeps older versions of your project on this computer, so you can go back to them") { a.set.backup_on = !on; a.save_settings(); }
    if on {
        section(ui, &p, "Make a backup every");
        let mut m = a.set.backup_minutes;
        if let Some(v) = segments(ui, &p, m, &[(5, "5 min"), (10, "10 min"), (15, "15 min"), (30, "30 min"), (60, "1 hour")], true) { m = v; }
        ui.horizontal(|ui| { hint(ui, &p, "or your own:"); ui.add(number(&mut m).range(1..=1440).suffix(" min")); });
        section(ui, &p, "Backups to keep for each project");
        let mut k = a.set.backup_keep;
        if let Some(v) = segments(ui, &p, k, &[(5, "5"), (10, "10"), (20, "20"), (50, "50")], true) { k = v; }
        ui.horizontal(|ui| { hint(ui, &p, "or your own:"); ui.add(number(&mut k).range(1..=100)); });
        if (m, k) != (a.set.backup_minutes, a.set.backup_keep) { a.set.backup_minutes = m; a.set.backup_keep = k; a.save_settings(); }
        hint(ui, &p, "After that, each new backup replaces the oldest one. If nothing has changed, none is made.");
    }
    rule(ui, &p);
    section(ui, &p, "Folder");
    let root = a.backup_root();
    ui.add(egui::Label::new(RichText::new(if a.set.backup_dir.is_some() { root.display().to_string() } else { "Kutforge’s own folder".into() }).size(13.0)).truncate()).tip(root.display().to_string());
    ui.horizontal(|ui| {
        if button(ui, &p, i::FOLDER, "Choose…", Look::Plain, true, "Another folder or drive on this computer").clicked() {
            if let Some(d) = rfd::FileDialog::new().set_parent(frame).set_title("Where to keep backups").pick_folder() {
                if safety::is_safe_path(&d) { a.set.backup_dir = Some(d); a.save_settings(); a.backup_opened(); a.say("New backups go there. Earlier ones stay where they are.", false); } else { a.say("That folder cannot be used. Choose one on a drive of this computer.", true); }
            }
        }
        if a.set.backup_dir.is_some() && button(ui, &p, "", "Back to Kutforge’s own", Look::Quiet, true, "").clicked() { a.set.backup_dir = None; a.save_settings(); a.backup_opened(); }
        if button(ui, &p, i::ARROW_SQUARE_OUT, "Show", Look::Quiet, !a.back.list.is_empty(), "Open the folder").clicked() { if let Some(v) = a.back.list.first() { crate::files::reveal(&v.file.path); } }
    });
    rule(ui, &p);
    let n = a.back.list.len(); let size: u64 = a.back.list.iter().map(|v| v.file.size).sum();
    hint(ui, &p, &if let Some(e) = &a.back.wrong { format!("The last backup failed: {e}") } else if n == 0 { "No backups of this project yet.".into() } else { format!("{n} backup{} of this project, {}. Newest: {}.", if n == 1 { "" } else { "s" }, bytes(size), when(a.back.list[0].file.at, Stamp::now())) });
    let some = !(a.p.clips.is_empty() && a.p.media.is_empty());
    ui.horizontal(|ui| {
        if button(ui, &p, i::FLOPPY_DISK, "Back up now", Look::Plain, some && !a.back.running, "").clicked() { a.backup_run(true, true); }
        if button(ui, &p, i::CLOCK_COUNTER_CLOCKWISE, "Older versions…", Look::Plain, n > 0, "Look at them and go back to one").clicked() { a.dialog = Dialog::Versions; }
    });
    hint(ui, &p, "Backups hold the project and all its edits. Your videos and music are not copied.");
}

/// File > Older versions.
pub fn versions(a: &mut App, ui: &mut Ui) {
    let p = a.pal; let mut close = false; let mut pick = None; let now = Stamp::now();
    let c = crate::dialogs::modal(p, ui, "versions", 460.0, true, |ui| {
        if crate::dialogs::title(ui, &p, "Older versions") { close = true; }
        if a.back.list.is_empty() {
            ui.add_space(6.0); ui.label(if a.back.read { "There are no backups of this project yet." } else { "Looking…" });
            hint(ui, &p, &if a.set.backup_on { if a.set.backup_minutes == 1 { "Kutforge makes one every minute while you change something.".into() } else { format!("Kutforge makes one every {} minutes while you change something.", a.set.backup_minutes) } } else { "Back up locally is turned off.".into() });
        } else {
            hint(ui, &p, "Going back is one step: Ctrl+Z returns to what you have now.");
            ui.add_space(4.0);
            egui::ScrollArea::vertical().max_height((ui.available_height() - 60.0).min(400.0)).auto_shrink([false, true]).show(ui, |ui| { ui.spacing_mut().item_spacing.y = 6.0; for v in &a.back.list {
                let (r, _) = ui.allocate_exact_size(vec2(ui.available_width() - 8.0, 48.0), Sense::hover());
                ui.painter().rect(r, 12, mix(p.panel, p.text, 0.035), Stroke::new(1.0, p.line()), StrokeKind::Inside);
                let mut u = ui.new_child(egui::UiBuilder::new().max_rect(r.shrink2(vec2(14.0, 0.0))).layout(Layout::left_to_right(Align::Center)));
                u.vertical(|ui| { ui.add_space(6.0); ui.spacing_mut().item_spacing.y = 1.0; ui.label(RichText::new(when(v.file.at, now)).font(bold(13.5))); hint(ui, &p, &format!("{} clip{}, {} long", v.clips, if v.clips == 1 { "" } else { "s" }, time(v.length))); });
                u.with_layout(Layout::right_to_left(Align::Center), |ui| if sized(ui, &p, "", "Go back to this", Look::Plain, true, "", 28.0, 0.0).clicked() { pick = Some(v.clone()); });
            } });
        }
        ui.add_space(6.0);
        ui.horizontal(|ui| if button(ui, &p, i::GEAR, "Backup settings", Look::Quiet, true, "").clicked() { a.dlg.backups(); a.dialog = Dialog::Settings; });
    });
    if let Some(v) = pick { a.go_back(&v); } else if (close || c) && a.dialog == Dialog::Versions { a.dialog = Dialog::None; }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn times_read_naturally() {
        let s = |y, m, d, h, i| Stamp { year: y, month: m, day: d, hour: h, min: i, sec: 0 }; let now = s(2026, 12, 23, 15, 0);
        assert_eq!(when(s(2026, 12, 23, 9, 5), now), "Today 9:05"); assert_eq!(when(s(2026, 12, 22, 23, 59), now), "Yesterday 23:59");
        assert_eq!(when(s(2026, 12, 20, 18, 0), now), "Sun 20 Dec, 18:00"); assert_eq!(when(s(2025, 7, 4, 8, 0), now), "Fri 4 Jul 2025, 8:00"); assert_eq!(when(s(2026, 1, 1, 0, 0), now), "Thu 1 Jan, 0:00");
    }
}
