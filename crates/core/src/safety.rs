//! Which files Kutforge will read and write, and how it writes them.
use crate::model::MediaKind;
use std::fs;
use std::io::{self, Write};
use std::path::{Component, Path, PathBuf};

pub const VIDEO_EXT: &[&str] = &["mp4", "mov", "m4v", "webm", "mkv", "avi", "wmv", "flv", "f4v", "mpg", "mpeg", "m2v", "ts", "mts", "m2ts", "3gp", "3g2", "ogv", "vob", "asf", "mxf", "divx"];
pub const AUDIO_EXT: &[&str] = &["mp3", "wav", "aac", "m4a", "flac", "ogg", "wma", "opus", "aiff", "aif", "amr"];
pub const IMAGE_EXT: &[&str] = &["png", "jpg", "jpeg", "gif", "webp", "bmp"];
pub const FONT_EXT: &[&str] = &["ttf", "otf", "ttc"];
/// Everything Kutforge may create. Nothing else is ever written to a place a person picks.
pub const OUTPUT_EXT: &[&str] = &["mp4", "mov", "webm", "gif", "mp3", "wav", "m4a", "kutforgeproj", "kutforge", "srt", "png"];
pub const MAX_PATH: usize = 4096;

pub fn ext_of(p: &Path) -> String { p.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default() }
pub fn media_kind(p: &Path) -> Option<MediaKind> {
    let e = ext_of(p); let e = e.as_str();
    if VIDEO_EXT.contains(&e) { Some(MediaKind::Video) } else if AUDIO_EXT.contains(&e) { Some(MediaKind::Audio) } else if IMAGE_EXT.contains(&e) { Some(MediaKind::Image) } else { None }
}
pub fn is_font(p: &Path) -> bool { FONT_EXT.contains(&ext_of(p).as_str()) }

/// An absolute path on this computer: no network share (opening one would send
/// the account's credentials to whoever wrote the project file), no NUL.
pub fn is_safe_path(p: &Path) -> bool {
    // Linux allows names that are no text at all. They could be neither written into a
    // project nor found again.
    let Some(s) = p.to_str() else { return false };
    if s.is_empty() || s.len() > MAX_PATH || s.contains('\0') { return false; }
    let b = s.as_bytes();
    if b.len() >= 2 && (b[0] == b'\\' || b[0] == b'/') && (b[1] == b'\\' || b[1] == b'/') { return false; }
    if cfg!(windows) && !is_windows_path(s) { return false; }
    if cfg!(target_os = "linux") && !is_plain_place(p) { return false; }
    p.is_absolute()
}
/// A place on the OTHER system (`C:\Videos` on Linux, `/home/me` on Windows): nothing can be
/// there, but a project that was carried over must not lose its clips. The files count as missing
/// until somebody finds them, and going back everything is where it was.
pub fn is_foreign_path(p: &Path) -> bool {
    let Some(s) = p.to_str().filter(|s| s.len() <= MAX_PATH) else { return false };
    // (Linux allows nearly every sign in a name. Whoever opens files asks here first.)
    if cfg!(windows) { s.len() > 1 && s.starts_with('/') && !s.contains("//") && !s.chars().any(|c| c == '\\' || c.is_control()) } else { is_windows_path(s) }
}
/// The name of a file, wherever it comes from.
pub fn name_of(p: &Path) -> String {
    let s = p.to_string_lossy();
    if is_foreign_path(p) { return s.rsplit(['/', '\\']).next().unwrap_or("").to_owned(); }
    p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}
/// Linux: not where looking alone does something. In `/net` a computer of that name is
/// called over the network; `/proc`, `/sys` and `/dev` hold devices and doors to
/// open files, not files.
fn is_plain_place(p: &Path) -> bool {
    let mut v: Vec<&std::ffi::OsStr> = vec![];
    for c in p.components() { match c { Component::Normal(n) => v.push(n), Component::ParentDir => { v.pop(); } _ => {} } }
    !v.first().is_some_and(|n| ["net", "proc", "sys", "dev"].iter().any(|x| *n == *x))
}
/// `C:\...` and nothing Windows would read in another way: quotes end arguments
/// of other programs, a second colon names a hidden stream, `?` and `*` are
/// patterns, and `\\` in the middle or a device name leads somewhere else.
fn is_windows_path(s: &str) -> bool {
    let b = s.as_bytes();
    if b.len() < 3 || !b[0].is_ascii_alphabetic() || b[1] != b':' || !matches!(b[2], b'\\' | b'/') { return false; }
    // A whole drive or a folder may end in a slash.
    let rest = s[3..].trim_end_matches(['\\', '/']);
    if rest.is_empty() { return b.len() == 3; }
    if rest.chars().any(|c| c.is_control() || matches!(c, ':' | '<' | '>' | '"' | '|' | '?' | '*')) { return false; }
    rest.split(['\\', '/']).all(|c| {
        let stem = c.split('.').next().unwrap_or("").trim_end().to_ascii_lowercase();
        !c.is_empty() && !is_device(&stem)
    })
}

const RESERVED: &[&str] = &["con", "prn", "aux", "nul"];
fn plain_name(p: &Path) -> bool {
    if p.components().any(|c| matches!(c, Component::ParentDir | Component::CurDir)) { return false; }
    let Some(n) = p.file_name().and_then(|n| n.to_str()) else { return false };
    if n.starts_with('.') || n.ends_with([' ', '.']) || n.chars().any(|c| c.is_control() || matches!(c, ':' | '<' | '>' | '"' | '|' | '?' | '*' | '\\' | '/')) { return false; }
    let stem = n.split('.').next().unwrap_or("").trim_end().to_ascii_lowercase();
    !is_device(&stem)
}
fn is_device(stem: &str) -> bool {
    let port = stem.is_char_boundary(3) && stem.chars().count() == 4 && (stem.starts_with("com") || stem.starts_with("lpt")) && stem.chars().nth(3).is_some_and(|c| c.is_ascii_digit() || matches!(c, '¹' | '²' | '³'));
    port || RESERVED.contains(&stem) || matches!(stem, "conin$" | "conout$")
}

/// Checks a place a person chose to save to. `deny` = folders of the program itself.
pub fn check_output(p: &Path, ext: &str, deny: &[PathBuf]) -> Result<(), String> {
    if !OUTPUT_EXT.contains(&ext) || ext_of(p) != ext { return Err("Kutforge cannot save this kind of file.".into()); }
    if !is_safe_path(p) || !plain_name(p) { return Err("That file name or folder cannot be used.".into()); }
    let dir = p.parent().ok_or("That folder cannot be used.")?;
    let real = fs::canonicalize(dir).map_err(|_| "The destination folder does not exist.".to_owned())?;
    if !real.is_dir() { return Err("The destination folder does not exist.".into()); }
    for d in deny { if let Ok(d) = fs::canonicalize(d) { if real.starts_with(&d) { return Err("Kutforge cannot save into its own program or settings folder.".into()); } } }
    if let Ok(m) = fs::symlink_metadata(p) { if !m.is_file() { return Err("There is already something else with that name.".into()); } }
    Ok(())
}
/// Makes sure a chosen path ends in `.ext`. If that changes the name, an
/// existing file with the new name is not silently replaced.
pub fn with_ext(p: &Path, ext: &str) -> PathBuf {
    if ext_of(p) == ext { return p.to_owned(); }
    let base = p.as_os_str().to_string_lossy().into_owned();
    let first = PathBuf::from(format!("{base}.{ext}"));
    if !first.exists() { return first; }
    (2..1000).map(|i| PathBuf::from(format!("{base} ({i}).{ext}"))).find(|c| !c.exists()).unwrap_or(first)
}
/// A name for a file from free text (a project name).
pub fn file_stem(s: &str) -> String {
    let t: String = s.chars().map(|c| if c.is_control() || r#"\/:*?"<>|"#.contains(c) { ' ' } else { c }).take(100).collect();
    let t = t.trim().trim_matches('.').trim().to_owned();
    if t.is_empty() || !plain_name(Path::new(&t)) { "My Video".into() } else { t }
}

pub fn temp_sibling(target: &Path) -> PathBuf {
    let n: String = target.file_name().map(|n| n.to_string_lossy().chars().take(60).collect()).unwrap_or_default();
    target.with_file_name(format!(".{n}.{}.part", crate::model::new_id()))
}
/// Moves a finished file into its place. Virus scanners, players and backup programs can
/// hold the old file for a moment.
pub fn put(tmp: &Path, target: &Path) -> io::Result<()> {
    for _ in 0..5 { match fs::rename(tmp, target) { Err(e) if matches!(e.kind(), io::ErrorKind::PermissionDenied | io::ErrorKind::ResourceBusy) || e.raw_os_error() == Some(32) && cfg!(windows) => std::thread::sleep(std::time::Duration::from_millis(40)), r => return r } }
    fs::rename(tmp, target)
}
/// The same for work that took long and must not be lost: if the place cannot be taken, the
/// file gets a name of its own beside it. Returns where it is.
pub fn put_or_beside(tmp: &Path, target: &Path) -> io::Result<PathBuf> {
    let Err(e) = put(tmp, target) else { return Ok(target.to_owned()) };
    let ext = target.extension().map(|x| format!(".{}", x.to_string_lossy())).unwrap_or_default();
    let stem = target.file_stem().map(|x| x.to_string_lossy().into_owned()).unwrap_or_default();
    let free = (2..1000).map(|i| target.with_file_name(format!("{stem} ({i}){ext}"))).find(|c| fs::symlink_metadata(c).is_err());
    match free { Some(f) if fs::rename(tmp, &f).is_ok() => Ok(f), _ => Err(e) }
}
/// Writes the whole file next to its target, then swaps it in: a crash or a
/// full disk never leaves half a file where a good one was.
pub fn atomic_write(target: &Path, data: &[u8]) -> io::Result<()> {
    let tmp = temp_sibling(target);
    let r = (|| {
        let mut f = fs::OpenOptions::new().write(true).create_new(true).open(&tmp)?;
        f.write_all(data)?;
        f.sync_all()?;
        drop(f);
        put(&tmp, target)
    })();
    if r.is_err() { let _ = fs::remove_file(&tmp); }
    r
}
/// A folder that is nobody else's business. On Linux others who use the computer
/// may look into a new folder unless told otherwise; on Windows these places are private anyway.
pub fn private_dir(p: &Path) {
    let _ = fs::create_dir_all(p);
    #[cfg(unix)]
    { use std::os::unix::fs::{MetadataExt, PermissionsExt}; if let Ok(m) = fs::symlink_metadata(p) { if m.is_dir() && m.mode() & 0o077 != 0 { let _ = fs::set_permissions(p, fs::Permissions::from_mode(0o700)); } } }
}
/// The person's own folder. A program started without one in its surroundings (by a service, or
/// for an account made without it) asks the system.
pub fn home() -> Option<PathBuf> {
    let said = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from).filter(|p| p.is_absolute());
    if said.as_ref().is_some_and(|p| p.is_dir()) { return said; }
    #[cfg(unix)]
    if let Some(p) = known_home() { return Some(p); }
    said
}
#[cfg(unix)]
fn known_home() -> Option<PathBuf> {
    use std::os::unix::ffi::OsStrExt;
    let mut b = vec![0 as libc::c_char; 16384];
    // SAFETY: the texts of `p` lie in `b`, which lives until the folder has been copied out.
    unsafe {
        let mut p: libc::passwd = std::mem::zeroed(); let mut found = std::ptr::null_mut();
        if libc::getpwuid_r(libc::getuid(), &mut p, b.as_mut_ptr(), b.len(), &mut found) != 0 || found.is_null() || p.pw_dir.is_null() { return None; }
        Some(PathBuf::from(std::ffi::OsStr::from_bytes(std::ffi::CStr::from_ptr(p.pw_dir).to_bytes()))).filter(|d| d.is_absolute() && *d != Path::new("/") && d.is_dir())
    }
}
/// Can a file be made in this folder, as far as that can be told without trying?
pub fn takes_files(d: &Path) -> bool {
    if !is_safe_path(d) || !d.is_dir() { return false; }
    #[cfg(unix)]
    // SAFETY: a text that ends with a zero, alive during the call.
    { use std::os::unix::ffi::OsStrExt; std::ffi::CString::new(d.as_os_str().as_bytes()).is_ok_and(|c| unsafe { libc::access(c.as_ptr(), libc::W_OK | libc::X_OK) == 0 }) }
    #[cfg(not(unix))]
    true
}
/// Where videos go if nobody says otherwise: on Linux the folder has a name in the person's own
/// language ("Vidéos"), which the desktop keeps in a small file.
pub fn videos_dir() -> Option<PathBuf> {
    let h = home()?; let mut v = vec![];
    if cfg!(target_os = "linux") {
        let f = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).filter(|p| p.is_absolute()).unwrap_or_else(|| h.join(".config")).join("user-dirs.dirs");
        // (Not more than its first pages, and nothing that never ends.)
        if let Some(d) = read_limited(&f, 65536).ok().and_then(|b| named_dir(&String::from_utf8_lossy(&b), "XDG_VIDEOS_DIR", &h)) { v.push(d); }
    }
    v.extend([h.join(if cfg!(target_os = "macos") { "Movies" } else { "Videos" }), h.join("Documents"), h]);
    v.into_iter().find(|d| takes_files(d))
}
fn named_dir(text: &str, key: &str, home: &Path) -> Option<PathBuf> {
    let s = text.lines().rev().find_map(|l| l.trim().strip_prefix(key)?.trim_start().strip_prefix('=')?.trim().strip_prefix('"')?.strip_suffix('"'))?;
    let mut plain = String::new(); let mut c = s.chars(); while let Some(x) = c.next() { plain.push(if x == '\\' { c.next()? } else { x }); }
    // The folder itself means that there is none for videos.
    let d = match plain.strip_prefix("$HOME") { Some(r) => home.join(r.trim_start_matches('/')), None => PathBuf::from(&plain) };
    (d.is_absolute() && d != home && d != Path::new("/")).then_some(d)
}
pub fn read_limited(p: &Path, max: u64) -> io::Result<Vec<u8>> {
    if is_foreign_path(p) { return Err(io::ErrorKind::NotFound.into()); }
    let m = fs::metadata(p)?;
    if !m.is_file() || m.len() > max { return Err(io::Error::new(io::ErrorKind::InvalidData, "not usable")); }
    let mut v = Vec::with_capacity(m.len() as usize);
    io::Read::read_to_end(&mut io::Read::take(fs::File::open(p)?, max + 1), &mut v)?;
    if v.len() as u64 > max { return Err(io::Error::new(io::ErrorKind::InvalidData, "too large")); }
    Ok(v)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn the_folder_for_videos_is_found_in_any_language() {
        let h = Path::new("/home/me"); let f = |s: &str| named_dir(s, "XDG_VIDEOS_DIR", h);
        assert_eq!(f("# x\nXDG_MUSIC_DIR=\"$HOME/Musique\"\nXDG_VIDEOS_DIR=\"$HOME/Vidéos\"\n"), Some("/home/me/Vidéos".into()));
        assert_eq!(f("XDG_VIDEOS_DIR=\"/data/My \\\"best\\\" films\""), Some("/data/My \"best\" films".into()));
        // Not there, switched off, or no folder at all.
        for bad in ["", "XDG_VIDEOS_DIR=\"$HOME/\"", "XDG_VIDEOS_DIR=\"$HOME\"", "XDG_VIDEOS_DIR=\"/\"", "XDG_VIDEOS_DIR=\"\"", "XDG_VIDEOS_DIR=Vidéos", "#XDG_VIDEOS_DIR=\"/x\"", "XDG_VIDEOS_DIR=\"Videos\"", "XDG_VIDEOS_DIR=\"/x\\\""] { assert_eq!(f(bad), None, "{bad}"); }
    }
    #[cfg(unix)]
    #[test]
    fn the_system_knows_the_own_folder() { if let Some(h) = known_home() { assert!(h.is_dir() && h.is_absolute()); } assert!(home().is_some()); assert!(!takes_files(Path::new("/proc"))); assert!(!takes_files(Path::new("/nowhere"))); assert!(!takes_files(Path::new(""))); assert!(takes_files(&std::env::temp_dir())); }
    #[test]
    fn paths() {
        for bad in ["", "a.mp4", "//server/x.mp4", "\\\\server\\x.mp4", "/a\0b.mp4", "\\\\?\\C:\\x.mp4"] { assert!(!is_safe_path(Path::new(bad)), "{bad}"); }
        for bad in [r#"C:\x" ,\\evil\share.mp4"#, r"C:\a.mp4:evil", r"C:\a\\b.mp4", r"C:a.mp4", r"C:\nul.mp4", r"C:\COM1\x.mp4", r"C:\com².mp4", r"C:\a?.mp4", r"\??\UNC\evil\x.mp4", r"\\.\pipe\x.mp4", "C:\\a\n.mp4", "", r"C:\\", "C:"] { assert!(!is_windows_path(bad), "{bad}"); }
        for good in [r"C:\a.mp4", r"d:/Videos/Été 🎬/it's (1) & more, 100% #2.mp4", r"C:\Users\me\comic.mp4", r"C:\a\..\b.mp4", r"D:\", r"D:\Videos\"] { assert!(is_windows_path(good), "{good}"); }
        #[cfg(unix)]
        assert!(is_safe_path(Path::new("/a/b.mp4")));
        #[cfg(target_os = "linux")]
        { use std::os::unix::ffi::OsStrExt; let odd = |b: &[u8]| is_safe_path(Path::new(std::ffi::OsStr::from_bytes(b)));
          for bad in [&b"/home/me/caf\xe9.mp4"[..], b"/\xff\xfe/a.mp4", b"/net/evil.example/x/a.mp4", b"/./net/evil/a.mp4", b"/home/../net/evil/a.mp4", b"/a/../../../net/x.mp4", b"/dev/video0.mp4", b"/proc/self/fd/3.mp4", b"/sys/a.mp4"] { assert!(!odd(bad), "{}", String::from_utf8_lossy(bad)); }
          for good in [&b"/home/me/net/a.mp4"[..], "/home/me/Vidéos/日本 🎬.mp4".as_bytes(), b"/network/a.mp4", b"/run/media/me/USB/dev/a.mp4", b"/mnt/a.mp4"] { assert!(odd(good)); } }
        assert_eq!(media_kind(Path::new("/a/B.MP4")), Some(MediaKind::Video));
        assert_eq!(media_kind(Path::new("/a/b.m3u8")), None);
        assert_eq!(media_kind(Path::new("/a/b.exe")), None);
    }
    #[test]
    fn output_rules() {
        let d = std::env::temp_dir().join(new());
        fs::create_dir_all(d.join("own")).unwrap();
        let ok = |n: &str, e: &str| check_output(&d.join(n), e, &[d.join("own")]);
        assert!(ok("a.mp4", "mp4").is_ok());
        for (n, e) in [("a.exe", "exe"), ("a.mp4", "webm"), (".a.mp4", "mp4"), ("../a.mp4", "mp4"), ("con.mp4", "mp4"), ("COM1.mp4", "mp4"), ("a:b.mp4", "mp4"), ("own/a.mp4", "mp4"), ("nope/a.mp4", "mp4")] { assert!(ok(n, e).is_err(), "{n}"); }
        fs::create_dir(d.join("dir.mp4")).unwrap();
        assert!(ok("dir.mp4", "mp4").is_err());
        #[cfg(unix)] { std::os::unix::fs::symlink("/etc/passwd", d.join("l.mp4")).unwrap(); assert!(ok("l.mp4", "mp4").is_err()); std::os::unix::fs::symlink(d.join("own"), d.join("s")).unwrap(); assert!(ok("s/a.mp4", "mp4").is_err()); }
        atomic_write(&d.join("t.srt"), b"one").unwrap(); atomic_write(&d.join("t.srt"), b"two").unwrap();
        assert_eq!(fs::read(d.join("t.srt")).unwrap(), b"two");
        assert_eq!(fs::read_dir(&d).unwrap().filter(|e| e.as_ref().unwrap().file_name().to_string_lossy().ends_with(".part")).count(), 0);
        assert!(with_ext(&d.join("t"), "srt").ends_with("t (2).srt"));
        fs::remove_dir_all(d).unwrap();
    }
    fn new() -> String { format!("kf-{}", crate::model::new_id()) }
    #[test]
    fn stems() { assert_eq!(file_stem("a/b:c"), "a b c"); assert_eq!(file_stem("..."), "My Video"); assert_eq!(file_stem("nul"), "My Video"); assert_eq!(file_stem("Été 2026"), "Été 2026"); }
}
