//! Folders, first start after Kutforge 4, single instance, crash notes.
use kf_core::settings::Settings;
use std::path::{Path, PathBuf};

#[derive(Clone)]
pub struct Dirs { pub data: PathBuf, pub cache: PathBuf, pub old: PathBuf }
impl Dirs {
    pub fn new() -> Dirs {
        let env = |k: &str| std::env::var_os(k).map(PathBuf::from).filter(|p| p.is_absolute());
        let base = if cfg!(windows) { env("APPDATA") } else if cfg!(target_os = "macos") { env("HOME").map(|h| h.join("Library/Application Support")) } else { env("XDG_CONFIG_HOME").or_else(|| kf_core::safety::home().map(|h| h.join(".config"))) }.unwrap_or_else(std::env::temp_dir);
        let local = if cfg!(windows) { env("LOCALAPPDATA") } else { env("XDG_CACHE_HOME").or_else(|| kf_core::safety::home().map(|h| h.join(".cache"))) }.unwrap_or_else(|| base.clone());
        let d = Dirs { data: base.join("Kutforge 5"), cache: local.join("Kutforge 5").join("preview-copies"), old: base.join("Kutforge") };
        kf_core::safety::private_dir(&d.data); kf_core::safety::private_dir(d.cache.parent().unwrap_or(&d.cache));
        d
    }
    pub fn settings(&self) -> PathBuf { self.data.join("settings.json") }
    pub fn autosave(&self) -> PathBuf { self.data.join("autosave.kutforgeproj") }
    pub fn set_aside(&self) -> PathBuf { self.free("last session (set aside)") }
    /// A name for something that is kept: never that of something kept before.
    fn free(&self, stem: &str) -> PathBuf { let f = |n: u32| self.data.join(if n == 1 { format!("{stem}.kutforgeproj") } else { format!("{stem} {n}.kutforgeproj") }); (1..50).map(f).find(|p| std::fs::symlink_metadata(p).is_err()).unwrap_or_else(|| f(1)) }
    /// 0..=2, see `kf_engine::gpu::WAY`. "graphics.txt" holds the way that worked
    /// last, and a "?" while a start is under way.
    pub fn graphics_way(&self) -> u8 {
        let s = small(&self.data.join("graphics.txt")).unwrap_or_default();
        let way = s.trim_end_matches('?').trim().parse::<u8>().unwrap_or(0).min(2);
        let way = if s.ends_with('?') { (way + 1) % 3 } else { way };
        put(&self.data.join("graphics.txt"), &format!("{way}?"));
        way
    }
    pub fn graphics_fine(&self, way: u8) { put(&self.data.join("graphics.txt"), &way.to_string()); }
    /// Where nothing may be exported to.
    pub fn own(&self) -> Vec<PathBuf> { let mut v = vec![self.data.clone(), self.cache.clone(), self.old.clone()]; v.extend(std::env::current_exe().ok().and_then(|e| e.parent().map(Path::to_owned))); v }
}
/// A place in the queue of autosaves. On a slow disk several can wait for each
/// other, and nobody says in which order they get their go: one that comes after
/// a newer one is left out, or the older work would stay.
pub struct Turn(u64);
impl Turn {
    pub fn take() -> Turn { static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1); Turn(NEXT.fetch_add(1, std::sync::atomic::Ordering::SeqCst)) }
    pub fn write(self, f: &Path, text: impl FnOnce() -> String) -> bool {
        // One queue for each file: settings do not wait for a big project.
        static LAST: std::sync::Mutex<Vec<(PathBuf, std::sync::Arc<std::sync::Mutex<u64>>)>> = std::sync::Mutex::new(vec![]);
        let mine = { let mut l = LAST.lock().unwrap_or_else(|e| e.into_inner()); match l.iter().find(|x| x.0 == f) { Some(x) => x.1.clone(), None => { let m = std::sync::Arc::new(std::sync::Mutex::new(0)); l.push((f.to_owned(), m.clone())); m } } };
        let mut last = mine.lock().unwrap_or_else(|e| e.into_inner());
        if *last > self.0 { return true; }
        *last = self.0;
        kf_core::safety::atomic_write(f, text().as_bytes()).is_ok()
    }
}
/// The program's own little notes. Whatever lies in their place (something
/// endless, a link, a folder), a start neither fills the memory nor waits for it.
fn small(f: &Path) -> Option<String> { if !std::fs::symlink_metadata(f).ok()?.is_file() { return None; } String::from_utf8(kf_core::safety::read_limited(f, 4096).ok()?).ok() }
/// Plainly over the old one, without the wait of a safe write; a link is
/// replaced, not followed.
fn put(f: &Path, text: &str) {
    if std::fs::symlink_metadata(f).is_ok_and(|m| !m.is_file()) && std::fs::remove_file(f).is_err() { return; }
    let _ = std::fs::write(f, text);
}
/// Settings; on the very first start those of Kutforge 4 (which stay untouched).
pub fn settings(d: &Dirs) -> Settings {
    if d.settings().exists() { return Settings::load(&d.settings()); }
    let mut s = Settings::load(&d.old.join("settings.json"));
    if let Some(v) = kf_core::safety::read_limited(&d.old.join("recent-projects.json"), 1 << 20).ok().and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok()) {
        s.recent = v.as_array().into_iter().flatten().filter_map(|e| e["path"].as_str()).map(PathBuf::from).collect();
        s.sanitize();
    }
    s
}
/// The session as it is kept: the project, and which file it belongs to. Both in one, because two
/// files are never written at the same moment: after a crash or on a full disk the project of
/// yesterday once stood beside the file name of today, and saving put it there.
pub fn session(p: &kf_core::Project, at: Option<&Path>) -> String {
    let s = kf_core::legacy::to_json(p);
    format!("{{\"openFile\":{},{}", serde_json::json!(at.and_then(|f| f.to_str())), &s[1..])
}
/// The last session and its file. `open`: what the settings of a version before 5.5.8 say.
/// `Err`: there is one, but it cannot be read; it was put aside and lies there now.
pub fn autosaved(d: &Dirs, open: Option<&Path>) -> Result<Option<(kf_core::legacy::Loaded, Option<PathBuf>)>, PathBuf> {
    let Some(f) = [d.autosave(), d.old.join("autosave.kutforgeproj.json")].into_iter().find(|p| p.is_file()) else { return Ok(None) };
    // (One that cannot be read is put aside like a damaged one, not written over.)
    let b = kf_core::safety::read_limited(&f, kf_core::legacy::MAX_PROJECT_BYTES).unwrap_or_default();
    let l = kf_core::legacy::parse_bytes(&b); let told = serde_json::from_slice::<Told>(&b).ok().and_then(|t| t.open_file);
    match l { Ok(l) => { let at = match told {
        Some(t) => t.map(PathBuf::from).filter(|p| kf_core::safety::is_safe_path(p) && kf_core::safety::ext_of(p) == "kutforgeproj"),
        // Only if the file there is this very project.
        None => open.filter(|f| { let uid = || Some(kf_core::legacy::parse_bytes(&kf_core::safety::read_limited(f, kf_core::legacy::MAX_PROJECT_BYTES).ok()?).ok()?.project.uid); l.project.uid == format!("at-{}", kf_core::backups::mark(&f.to_string_lossy())) || uid().is_some_and(|u| !u.is_empty() && u == l.project.uid) }).map(Path::to_owned),
    }; Ok(Some((l, at))) } Err(_) => { let to = d.free("autosave-damaged"); let _ = if f.starts_with(&d.old) { std::fs::copy(&f, &to).map(|_| ()) } else { std::fs::rename(&f, &to) }; Err(to) } }
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct Told { #[serde(default, deserialize_with = "told")] open_file: Option<Option<String>> }
/// Told apart: not said (an older version) and said to be none.
fn told<'d, D: serde::Deserializer<'d>>(d: D) -> Result<Option<Option<String>>, D::Error> { serde::Deserialize::deserialize(d).map(Some) }

/// How often the program has come down in a row while opening the last session.
/// After the second time that session is put aside instead of being tried forever.
/// `Err`: it was, and lies there now. An earlier one that was put aside stays.
pub fn session_ok(d: &Dirs) -> Result<(), PathBuf> {
    let f = d.data.join("opening.txt");
    let n = small(&f).and_then(|s| s.trim().parse::<u32>().ok()).unwrap_or(0);
    if n >= 2 { let to = d.set_aside(); let _ = std::fs::rename(d.autosave(), &to); let _ = std::fs::remove_file(&f); return Err(to); }
    put(&f, &(n + 1).to_string());
    Ok(())
}
/// The agreement is on screen: until somebody agrees, an end says nothing about the project.
pub fn session_waits(d: &Dirs) { let f = d.data.join("opening.txt"); match small(&f).and_then(|s| s.trim().parse::<u32>().ok()).unwrap_or(0) { 0 | 1 => { let _ = std::fs::remove_file(&f); } n => put(&f, &(n - 1).to_string()) } }
pub fn session_starts(d: &Dirs) { let f = d.data.join("opening.txt"); let n = small(&f).and_then(|s| s.trim().parse::<u32>().ok()).unwrap_or(0); put(&f, &n.saturating_add(1).to_string()); }
pub fn session_opened(d: &Dirs) { let _ = std::fs::remove_file(d.data.join("opening.txt")); }

/// Two windows would overwrite each other's autosave.
/// `Err`: another one is open. Where no lock can be had at all, one window is
/// better than none.
pub fn single_instance(d: &Dirs) -> Result<Option<std::fs::File>, ()> {
    let at = d.data.join("in-use.lock");
    if std::fs::symlink_metadata(&at).is_ok_and(|m| !m.is_file()) { let _ = std::fs::remove_file(&at); let _ = std::fs::remove_dir(&at); }
    if std::fs::symlink_metadata(&at).is_ok_and(|m| !m.is_file()) { return Ok(None); }
    let Ok(f) = std::fs::File::options().create(true).truncate(false).write(true).open(at) else { return Ok(None) };
    match f.try_lock() { Err(std::fs::TryLockError::WouldBlock) => Err(()), _ => Ok(Some(f)) }
}
pub fn alert(msg: &str) {
    eprintln!("{msg}");
    // Without zenity, which draws message boxes on Linux, nobody would see anything.
    #[cfg(target_os = "linux")]
    if !on_path("zenity") {
        let boxed = on_path("kdialog") && std::process::Command::new("kdialog").args(["--title", kf_core::APP, "--sorry", msg]).status().is_ok_and(|s| s.success());
        if !boxed { kf_engine::bus::notify(kf_core::APP, msg); }
        return;
    }
    rfd::MessageDialog::new().set_title(kf_core::APP).set_description(msg).set_level(rfd::MessageLevel::Warning).show();
}
#[cfg(target_os = "linux")]
fn on_path(name: &str) -> bool { std::env::var_os("PATH").is_some_and(|p| std::env::split_paths(&p).any(|d| d.is_absolute() && d.join(name).is_file())) }

/// A crash leaves a note in the data folder (no file names, no project content).
pub fn log_crashes(d: &Dirs) {
    let f = d.data.join("last-crash.txt");
    let old = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |i| {
        let at = i.location().map(|l| format!("{}:{}", l.file(), l.line())).unwrap_or_default();
        put(&f, &format!("Kutforge {} stopped at {at}\n", env!("CARGO_PKG_VERSION")));
        old(i);
    }));
}

/// Opens the folder a file is in.
pub fn reveal(p: &Path) {
    // The path can come from somebody else's project file.
    if !kf_core::safety::is_safe_path(p) || !p.exists() { return; }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // Explorer wants the path quoted inside its own argument.
        let windows = std::env::var_os("SystemRoot").map(PathBuf::from).filter(|w| w.is_absolute()).unwrap_or_else(|| r"C:\Windows".into());
        let _ = std::process::Command::new(windows.join("explorer.exe")).raw_arg(format!("/select,\"{}\"", p.display())).spawn();
    }
    #[cfg(target_os = "macos")]
    { let _ = std::process::Command::new("open").arg("-R").arg(p).spawn(); }
    // Asked on a thread of its own: a file manager that has to start first takes a while.
    #[cfg(target_os = "linux")]
    { let p = p.to_owned(); std::thread::spawn(move || if !kf_engine::bus::show_file(&p) { if let Some(d) = p.parent() { let _ = std::process::Command::new("xdg-open").arg(d).status(); } }); }
}


/// A project opened from a downloaded folder makes that folder the current one,
/// and Windows looks there too for libraries (graphics drivers ask for optional
/// ones by bare name). A library planted beside a project must never be loaded.
pub fn leave_strange_folder() {
    if let Some(d) = std::env::current_exe().ok().and_then(|e| e.parent().map(Path::to_owned)) { let _ = std::env::set_current_dir(d); }
    #[cfg(windows)]
    // SAFETY: an empty string, ended by zero.
    unsafe { windows_sys::Win32::System::LibraryLoader::SetDllDirectoryW([0u16].as_ptr()); }
}

/// Some sessions still name a Wayland that nobody answers at, although X11 works. The
/// window library would give up. Called before there are other threads.
#[cfg(target_os = "linux")]
pub fn leave_dead_wayland() {
    let get = |k: &str| std::env::var_os(k).filter(|v| !v.is_empty());
    let (Some(w), Some(_), None) = (get("WAYLAND_DISPLAY"), get("DISPLAY"), get("WAYLAND_SOCKET")) else { return };
    // (`join` takes an absolute name as it is.)
    if std::os::unix::net::UnixStream::connect(PathBuf::from(get("XDG_RUNTIME_DIR").unwrap_or_default()).join(w)).is_err() { std::env::remove_var("WAYLAND_DISPLAY"); }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn an_older_autosave_never_replaces_a_newer_one() {
        let f = std::env::temp_dir().join(format!("kf-turn-{}.txt", std::process::id()));
        let (a, b) = (Turn::take(), Turn::take());
        assert!(b.write(&f, || "new".into())); assert!(a.write(&f, || "old".into()));
        assert_eq!(std::fs::read_to_string(&f).unwrap(), "new");
        assert!(Turn::take().write(&f, || "newest".into())); assert_eq!(std::fs::read_to_string(&f).unwrap(), "newest");
        let _ = std::fs::remove_file(f);
    }
    fn dirs(n: &str) -> Dirs { let d = std::env::temp_dir().join(format!("kf-dirs-{n}-{}", std::process::id())); let _ = std::fs::remove_dir_all(&d); std::fs::create_dir_all(d.join("data")).unwrap(); Dirs { data: d.join("data"), cache: d.join("cache"), old: d.join("old") } }
    /// The last session and the name of its file were once kept in two files. After a crash, or on
    /// a full disk, one was of today and one of yesterday, and saving put A over B.
    #[test]
    fn a_session_never_takes_the_file_of_another_project() {
        let d = dirs("pair"); let mk = |n: &str, uid: &str| kf_core::Project { name: n.into(), uid: uid.into(), ..Default::default() }; let (a, b) = (mk("A", "ua"), mk("B", "ub"));
        let (fa, fb) = (d.data.join("A.kutforgeproj"), d.data.join("B.kutforgeproj")); std::fs::write(&fa, kf_core::legacy::to_json(&a)).unwrap(); std::fs::write(&fb, kf_core::legacy::to_json(&b)).unwrap();
        let put = |t: String| std::fs::write(d.autosave(), t).unwrap(); let at = |open: Option<&Path>| { let (l, at) = autosaved(&d, open).unwrap().unwrap(); (l.project.name, at) };
        // The settings already name B, the session is still A.
        put(session(&a, Some(&fa))); assert_eq!(at(Some(&fb)), ("A".into(), Some(fa.clone())));
        put(session(&a, None)); assert_eq!(at(Some(&fb)), ("A".into(), None));
        // Sessions of older versions do not say it: only a file with this very project counts.
        put(kf_core::legacy::to_json(&a)); assert_eq!(at(Some(&fb)).1, None); assert_eq!(at(Some(&fa)).1, Some(fa.clone())); assert_eq!(at(None).1, None);
        put(kf_core::legacy::to_json(&mk("C", &format!("at-{}", kf_core::backups::mark(&fb.to_string_lossy()))))); assert_eq!(at(Some(&fb)).1, Some(fb.clone()));
        // And what somebody planted there is not followed.
        for bad in ["\"/etc/passwd\"", "\"//evil/x.kutforgeproj\"", "7", "\"x.kutforgeproj\"", "[]"] { put(format!("{{\"openFile\":{bad},{}", &kf_core::legacy::to_json(&a)[1..])); assert_eq!(at(None).1, None, "{bad}"); }
        // One that cannot be read is kept, and said to be; the next one does not replace it.
        put("{\"clips".into()); let k = autosaved(&d, None).err().unwrap(); put("no".into()); let k2 = autosaved(&d, None).err().unwrap(); assert!(k != k2 && autosaved(&d, None).unwrap().is_none()); assert_eq!((std::fs::read_to_string(k).unwrap(), std::fs::read_to_string(k2).unwrap()), ("{\"clips".into(), "no".into()));
        std::fs::remove_dir_all(d.data.parent().unwrap()).unwrap();
    }
    /// Being closed while the agreement is on screen is no crash of the project.
    #[test]
    fn only_ends_after_the_agreement_count() {
        let d = dirs("gate"); std::fs::write(d.autosave(), "one").unwrap();
        for _ in 0..5 { assert!(session_ok(&d).is_ok()); session_waits(&d); }
        // Twice in a row while the project comes on screen, once before the agreement and once after it.
        assert!(session_ok(&d).is_ok()); assert!(session_ok(&d).is_ok()); session_waits(&d); session_starts(&d);
        let kept = session_ok(&d).unwrap_err(); assert_eq!(std::fs::read_to_string(&kept).unwrap(), "one"); assert!(session_ok(&d).is_ok()); session_waits(&d); session_starts(&d); session_opened(&d);
        // The next one that has to go does not push the first out.
        std::fs::write(d.autosave(), "two").unwrap(); session_ok(&d).unwrap(); session_ok(&d).unwrap(); let k2 = session_ok(&d).unwrap_err(); assert!(k2 != kept); assert_eq!((std::fs::read_to_string(&kept).unwrap(), std::fs::read_to_string(&k2).unwrap()), ("one".into(), "two".into()));
        std::fs::remove_dir_all(d.data.parent().unwrap()).unwrap();
    }
}
