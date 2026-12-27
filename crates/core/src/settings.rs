//! App-wide preferences and the list of recent projects.
use crate::export::ExportSettings;
use crate::safety;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CustomTheme { pub id: String, pub name: String, pub hue: f64, pub base: String }
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct IconTint { pub theme: String, pub hue: i32, pub sat: i32 }
impl Default for IconTint { fn default() -> Self { IconTint { theme: "red".into(), hue: 0, sat: 100 } } }

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PreviewQuality { #[default] Auto, Full, Half, Quarter }

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    pub default_theme: String,
    pub track_color_tint: bool,
    pub custom_themes: Vec<CustomTheme>,
    pub discord_presence_enabled: bool,
    pub preview_proxy: bool,
    pub preview_quality: PreviewQuality,
    pub hardware_decode: bool,
    pub app_icon_tint: IconTint,
    pub snapping: bool,
    pub export: ExportSettings,
    pub recent: Vec<PathBuf>,
    /// The project file the last session was working on.
    pub open_file: Option<PathBuf>,
    /// Backup versions: whether, every how many minutes, how many, and where
    /// (None = Kutforge's own folder).
    pub backup_on: bool,
    pub backup_minutes: u32,
    pub backup_keep: u32,
    pub backup_dir: Option<PathBuf>,
    /// Which file each project was last seen in: see `backups::copy_id`.
    pub homes: crate::backups::Homes,
}
impl Default for Settings {
    fn default() -> Self {
        Settings {
            default_theme: "cream".into(), track_color_tint: true, custom_themes: vec![], discord_presence_enabled: false,
            preview_proxy: true, preview_quality: PreviewQuality::Auto, hardware_decode: true, app_icon_tint: IconTint::default(), snapping: true,
            export: ExportSettings::default(), recent: vec![], open_file: None, backup_on: true, backup_minutes: 30, backup_keep: 10, backup_dir: None, homes: vec![],
        }
    }
}
pub const MAX_RECENT: usize = 8;
pub const ICON_THEMES: [&str; 10] = ["original", "blue", "teal", "green", "gold", "orange", "red", "pink", "purple", "silver"];

impl Settings {
    /// Reads settings field by field (Kutforge 4's file has the same names), so
    /// one damaged value falls back alone.
    pub fn from_value(v: &Value) -> Settings {
        let mut s = Settings::default();
        fn get<T: serde::de::DeserializeOwned>(v: &Value, k: &str, into: &mut T) { if let Some(x) = v.get(k).and_then(|x| serde_json::from_value(x.clone()).ok()) { *into = x; } }
        get(v, "defaultTheme", &mut s.default_theme);
        get(v, "trackColorTint", &mut s.track_color_tint);
        get(v, "discordPresenceEnabled", &mut s.discord_presence_enabled);
        get(v, "previewProxy", &mut s.preview_proxy);
        get(v, "previewQuality", &mut s.preview_quality);
        get(v, "hardwareDecode", &mut s.hardware_decode);
        get(v, "appIconTint", &mut s.app_icon_tint);
        get(v, "snapping", &mut s.snapping);
        get(v, "export", &mut s.export);
        get(v, "recent", &mut s.recent);
        get(v, "openFile", &mut s.open_file);
        get(v, "backupOn", &mut s.backup_on);
        get(v, "backupMinutes", &mut s.backup_minutes);
        get(v, "backupKeep", &mut s.backup_keep);
        get(v, "backupDir", &mut s.backup_dir);
        get(v, "homes", &mut s.homes);
        if let Some(a) = v["customThemes"].as_array() { s.custom_themes = a.iter().take(30).filter_map(|x| serde_json::from_value(x.clone()).ok()).collect(); }
        s.sanitize();
        s
    }
    pub fn sanitize(&mut self) {
        let ok = |s: &str| crate::model::is_safe_id(s) && s.len() <= 64;
        if !ok(&self.default_theme) { self.default_theme = "cream".into(); }
        self.custom_themes.retain(|t| ok(&t.id) && t.hue.is_finite());
        self.custom_themes.truncate(30);
        for t in &mut self.custom_themes {
            t.hue = t.hue.rem_euclid(360.0);
            if t.base != "dark" { t.base = "light".into(); }
            t.name = t.name.chars().filter(|c| !c.is_control()).take(60).collect::<String>().trim().to_owned();
            if t.name.is_empty() { t.name = "Custom theme".into(); }
        }
        let t = &mut self.app_icon_tint;
        if !ICON_THEMES.contains(&t.theme.as_str()) || !(-180..=180).contains(&t.hue) || !(0..=150).contains(&t.sat) { *t = IconTint::default(); }
        self.export.sanitize();
        self.recent.retain(|p| safety::is_safe_path(p));
        self.open_file = self.open_file.take().filter(|p| safety::is_safe_path(p) && safety::ext_of(p) == "kutforgeproj");
        self.recent.truncate(MAX_RECENT);
        // (Together never so long that the settings could not be read again.)
        let mut room = 200_000usize; self.homes.retain(|h| { room = room.saturating_sub(h.1.as_os_str().len() + 128); room > 0 && crate::model::is_safe_id(&h.0) && safety::is_safe_path(&h.1) });
        self.homes.truncate(crate::backups::MAX_HOMES);
        self.backup_minutes = self.backup_minutes.clamp(1, 1440);
        self.backup_keep = self.backup_keep.clamp(1, 100);
        self.backup_dir = self.backup_dir.take().filter(|p| safety::is_safe_path(p));
    }
    pub fn load(path: &Path) -> Settings {
        safety::read_limited(path, 1 << 20).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok()).map(|v| Settings::from_value(&v)).unwrap_or_default()
    }
    pub fn save(&self, path: &Path) -> std::io::Result<()> { safety::atomic_write(path, self.text().as_bytes()) }
    pub fn text(&self) -> String {
        // Only what can be written down and read again; one odd path must not cost all the others.
        let mut s = self.clone(); s.sanitize(); serde_json::to_string_pretty(&s).unwrap_or_default()
    }
    pub fn add_recent(&mut self, p: &Path) {
        if !safety::is_safe_path(p) { return; }
        self.recent.retain(|x| x != p); self.recent.insert(0, p.to_owned()); self.recent.truncate(MAX_RECENT); }
}
