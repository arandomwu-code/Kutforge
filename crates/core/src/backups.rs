//! Backup versions of a project, kept beside each other in one folder per
//! project. The newest `keep` stay; a new one takes the place of the oldest.
//! Files are ordinary project files: any of them can be opened by hand.
use crate::legacy::{self, Loaded};
use crate::model::Project;
use crate::safety;
use sha2::{Digest, Sha256};
use std::fs;
use std::path::{Path, PathBuf};

/// A moment on the clock on the wall.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Stamp { pub year: i64, pub month: u32, pub day: u32, pub hour: u32, pub min: u32, pub sec: u32 }
impl Stamp {
    pub fn now() -> Stamp {
        #[cfg(windows)]
        // SAFETY: fills in a plain structure.
        unsafe { let mut t: windows_sys::Win32::Foundation::SYSTEMTIME = std::mem::zeroed(); windows_sys::Win32::System::SystemInformation::GetLocalTime(&mut t); Stamp { year: t.wYear as i64, month: t.wMonth as u32, day: t.wDay as u32, hour: t.wHour as u32, min: t.wMinute as u32, sec: t.wSecond as u32 } }
        #[cfg(unix)]
        // SAFETY: both pointers are to live local variables.
        unsafe { let s = libc::time(std::ptr::null_mut()); let mut t: libc::tm = std::mem::zeroed(); libc::localtime_r(&s, &mut t); Stamp { year: t.tm_year as i64 + 1900, month: t.tm_mon as u32 + 1, day: t.tm_mday as u32, hour: t.tm_hour as u32, min: t.tm_min as u32, sec: t.tm_sec.min(59) as u32 } }
    }
    /// Days since some fixed day.
    pub fn days(&self) -> i64 { let (y, m) = if self.month <= 2 { (self.year - 1, self.month as i64 + 9) } else { (self.year, self.month as i64 - 3) }; y * 365 + y.div_euclid(4) - y.div_euclid(100) + y.div_euclid(400) + (m * 153 + 2) / 5 + self.day as i64 }
    pub fn seconds(&self) -> i64 { self.days() * 86400 + (self.hour * 3600 + self.min * 60 + self.sec) as i64 }
    fn text(&self) -> String { format!("{:04}-{:02}-{:02} {:02}.{:02}.{:02}", self.year, self.month, self.day, self.hour, self.min, self.sec) }
    fn parse(s: &str) -> Option<Stamp> {
        let b = s.as_bytes(); if b.len() != 19 || !s.is_ascii() || b[4] != b'-' || b[7] != b'-' || b[10] != b' ' || b[13] != b'.' || b[16] != b'.' { return None; }
        let n = |a: usize, e: usize| s[a..e].bytes().all(|c| c.is_ascii_digit()).then(|| s[a..e].parse::<u32>().ok()).flatten();
        let t = Stamp { year: n(0, 4)? as i64, month: n(5, 7)?, day: n(8, 10)?, hour: n(11, 13)?, min: n(14, 16)?, sec: n(17, 19)? };
        ((1..=12).contains(&t.month) && (1..=31).contains(&t.day) && t.hour < 24 && t.min < 60 && t.sec < 60).then_some(t)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Entry { pub path: PathBuf, /** counts up; says which is newer even if the clock was changed */ pub number: u64, pub at: Stamp, pub size: u64 }

/// `Name - 2026-12-23 14.05.30 (7).kutforgeproj`. Everything else in the folder
/// belongs to somebody else and is never touched.
fn read_name(n: &str) -> Option<(u64, Stamp)> {
    let (head, num) = n.strip_suffix(").kutforgeproj")?.rsplit_once(" (")?;
    if num.is_empty() || num.len() > 12 || !num.bytes().all(|b| b.is_ascii_digit()) { return None; }
    let at = head.len().checked_sub(22)?; if !head.is_char_boundary(at) || !head[at..].starts_with(" - ") { return None; }
    // Nobody makes a thousand million versions. A planted number like that is no
    // version, or the next real one would have nowhere to go.
    Some((num.parse().ok().filter(|n| *n < TOP)?, Stamp::parse(&head[at + 3..])?))
}
const TOP: u64 = 1_000_000_000;
pub fn mark(uid: &str) -> String { Sha256::digest(uid.as_bytes()).iter().take(5).map(|b| format!("{b:02x}")).collect() }
/// The folder of one project: `Name [1a2b3c4d5e]`. The name is for people, the
/// mark is what counts, so renaming a project does not lose its versions.
pub fn folder(root: &Path, uid: &str) -> Option<PathBuf> {
    let end = format!("[{}]", mark(uid));
    fs::read_dir(root).ok()?.flatten().find(|e| e.file_name().to_string_lossy().ends_with(&end) && e.file_type().is_ok_and(|t| t.is_dir())).map(|e| e.path())
}
/// Where each project was last seen: its id and its file, the latest first.
pub type Homes = Vec<(String, PathBuf)>;
pub const MAX_HOMES: usize = 200;
/// The id in a project file, without reading the rest of it into a project.
fn id_in(f: &Path) -> Option<String> {
    #[derive(serde::Deserialize)] struct Id { uid: Option<String> }
    if !safety::is_safe_path(f) { return None; }
    serde_json::from_slice::<Id>(&safety::read_limited(f, legacy::MAX_PROJECT_BYTES).ok()?).ok()?.uid
}
/// `uid` was read from the file `f`. A file copied in a file manager still has the id of the first
/// one, and both would push each other's versions out: then this is the copy's own id. The same
/// each time, so that it finds its versions again before it is ever saved. A project that was
/// renamed or moved keeps its id: nothing is left where it was. `recent`: files opened before
/// there were `homes`.
pub fn copy_id(uid: &str, f: &Path, homes: &Homes, recent: &[PathBuf]) -> Option<String> {
    let real = |p: &Path| fs::canonicalize(p).unwrap_or_else(|_| p.to_owned()); let me = real(f);
    let own = format!("cp-{}-{}", mark(uid), mark(&me.to_string_lossy()));
    if homes.iter().any(|h| h.0 == own) { return Some(own); }
    let first = |p: &PathBuf| p != f && real(p) != me && id_in(p).as_deref() == Some(uid);
    let copy = match homes.iter().find(|h| h.0 == uid) { Some(h) => first(&h.1), None => !recent.iter().any(|r| r == f || real(r) == me) && recent.iter().any(first) };
    copy.then_some(own)
}
/// This project is at home there now.
pub fn settle(homes: &mut Homes, uid: &str, f: &Path) {
    if homes.first().is_some_and(|h| h.0 == uid && h.1 == f) { return; }
    homes.retain(|h| h.0 != uid); homes.insert(0, (uid.to_owned(), f.to_owned())); homes.truncate(MAX_HOMES);
}
/// Newest first.
pub fn list(root: &Path, uid: &str) -> Vec<Entry> {
    let Some(d) = folder(root, uid) else { return vec![] };
    let mut v: Vec<Entry> = fs::read_dir(d).into_iter().flatten().flatten().filter_map(|e| {
        let (number, at) = read_name(e.file_name().to_str()?)?;
        let m = fs::symlink_metadata(e.path()).ok()?; m.is_file().then(|| Entry { path: e.path(), number, at, size: m.len() })
    }).collect();
    v.sort_by(|a, b| b.number.cmp(&a.number));
    v
}
pub fn open(e: &Path) -> Result<Loaded, String> { legacy::parse_bytes(&safety::read_limited(e, legacy::MAX_PROJECT_BYTES).map_err(|_| "That version could not be read.".to_owned())?) }

/// Writes a new version and lets go of the oldest beyond `keep`. `Ok(false)`:
/// nothing has changed since the newest one, so no older one is given up for it.
pub fn write(root: &Path, uid: &str, p: &Project, keep: usize, now: Stamp) -> Result<bool, String> {
    let data = legacy::to_file(p)?.into_bytes();
    let old = list(root, uid);
    if let Some(e) = old.first() { if e.size == data.len() as u64 && safety::read_limited(&e.path, legacy::MAX_PROJECT_BYTES).is_ok_and(|b| b == data) { return Ok(false); } }
    let say = |e: std::io::Error| match e.kind() { std::io::ErrorKind::StorageFull => "the disk is full".to_owned(), std::io::ErrorKind::NotFound => "the folder is not there".to_owned(), std::io::ErrorKind::PermissionDenied => "the folder cannot be written to".to_owned(), _ => e.to_string() };
    let stem: String = safety::file_stem(&p.name).chars().take(40).collect(); let stem = stem.trim().to_owned();
    let d = match folder(root, uid) { Some(d) => d, None => { let d = root.join(format!("{stem} [{}]", mark(uid))); fs::create_dir(&d).map_err(say)?; d } };
    let number = old.first().map_or(1, |e| e.number + 1);
    // Said aloud rather than written where `list` would never find it again.
    if number >= TOP { return Err("a file with an impossible number is in the backup folder".into()); }
    let f = d.join(format!("{stem} - {} ({number}).kutforgeproj", now.text()));
    safety::atomic_write(&f, &data).map_err(say)?;
    // Only now that the new one is safely there.
    for e in old.iter().skip(keep.max(1) - 1) { let _ = fs::remove_file(&e.path); }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn at(h: u32, m: u32) -> Stamp { Stamp { year: 2026, month: 12, day: 23, hour: h, min: m, sec: 0 } }
    fn dir(n: &str) -> PathBuf { let d = std::env::temp_dir().join(format!("kfb-{n}-{}", std::process::id())); let _ = fs::remove_dir_all(&d); fs::create_dir_all(&d).unwrap(); d }
    #[test]
    fn the_oldest_goes_first_and_nothing_else_is_touched() {
        let d = dir("rot"); let mut p = Project { name: "Mein Film: Ä/B".into(), ..Default::default() };
        for i in 0..12 { p.background = [i, 0, 0]; assert!(write(&d, "me", &p, 5, at(10 + i as u32 / 2, i as u32 % 2 * 30)).unwrap()); }
        let v = list(&d, "me"); assert_eq!(v.iter().map(|e| e.number).collect::<Vec<_>>(), [12, 11, 10, 9, 8]);
        assert_eq!(open(&v[4].path).unwrap().project.background, [7, 0, 0]); assert_eq!(v[0].at, at(15, 30));
        // The same again: no version is given up for a twin.
        assert!(!write(&d, "me", &p, 5, at(20, 0)).unwrap()); assert_eq!(list(&d, "me"), v);
        // Other people's files, near misses included, and another project's versions stay.
        let f = folder(&d, "me").unwrap(); let mine = ["notes.txt", "Film.kutforgeproj", "x - 2026-12-23 10.00.00 (1).txt", "x - 2026-13-23 10.00.00 (1).kutforgeproj", "2026-12-23 10.00.00 (1).kutforgeproj", "ü (3).kutforgeproj"];
        for n in mine { fs::write(f.join(n), "x").unwrap(); } fs::create_dir(f.join("y - 2026-12-23 10.00.00 (0).kutforgeproj")).unwrap();
        write(&d, "you", &p, 1, at(9, 0)).unwrap();
        p.background = [99, 0, 0]; p.name = "New name".into(); assert!(write(&d, "me", &p, 2, at(8, 0)).unwrap());
        // A clock set back does not make the newest the oldest; fewer to keep takes effect now.
        assert_eq!(list(&d, "me").iter().map(|e| e.number).collect::<Vec<_>>(), [13, 12]); assert_eq!(folder(&d, "me").unwrap(), f); assert_eq!(list(&d, "you").len(), 1);
        for n in mine { assert!(f.join(n).is_file(), "{n}"); } assert!(f.join("y - 2026-12-23 10.00.00 (0).kutforgeproj").is_dir());
        fs::remove_dir_all(&d).unwrap();
    }
    #[test]
    fn planted_numbers_cannot_push_real_versions_out() {
        let d = dir("plant"); let mut p = Project::default(); for i in 0..3 { p.background = [i, 0, 0]; write(&d, "a", &p, 5, at(1, i as u32)).unwrap(); }
        let f = folder(&d, "a").unwrap(); let real = list(&d, "a");
        for n in ["999999999999", "1000000000", "18446744073709551615", "0999999999999"] { fs::write(f.join(format!("x - 2026-12-23 10.00.00 ({n}).kutforgeproj")), "x").unwrap(); }
        assert_eq!(list(&d, "a"), real);
        p.background = [9, 0, 0]; assert!(write(&d, "a", &p, 5, at(3, 0)).unwrap()); assert_eq!(list(&d, "a")[0].number, 4);
        // The very last number that counts: refused, and nothing is given up for it.
        fs::write(f.join("x - 2026-12-23 10.00.00 (999999999).kutforgeproj"), "x").unwrap(); let v = list(&d, "a");
        p.background = [8, 0, 0]; assert!(write(&d, "a", &p, 1, at(4, 0)).is_err()); assert_eq!(list(&d, "a"), v); fs::remove_dir_all(&d).unwrap();
    }
    #[cfg(unix)]
    #[test]
    fn a_link_in_place_of_a_folder_or_file_is_not_followed() {
        let d = dir("link"); let away = dir("away"); let p = Project::default();
        std::os::unix::fs::symlink(&away, d.join(format!("My Video [{}]", mark("a")))).unwrap();
        // The name is taken by the link, so nothing can be written; and nothing went through it.
        assert!(folder(&d, "a").is_none()); assert!(write(&d, "a", &p, 1, at(1, 0)).is_err()); assert_eq!(fs::read_dir(&away).unwrap().count(), 0);
        let secret = away.join("secret"); fs::write(&secret, "s").unwrap(); write(&d, "b", &p, 1, at(1, 0)).unwrap(); let f = folder(&d, "b").unwrap();
        std::os::unix::fs::symlink(&secret, f.join("x - 2026-12-23 10.00.00 (0).kutforgeproj")).unwrap(); assert_eq!(list(&d, "b").len(), 1);
        assert_eq!(fs::read(&secret).unwrap(), b"s"); fs::remove_dir_all(&d).unwrap(); fs::remove_dir_all(&away).unwrap();
    }
    #[test]
    fn a_failed_backup_costs_no_older_one() {
        let d = dir("fail"); let mut p = Project::default(); write(&d, "a", &p, 1, at(1, 0)).unwrap(); let f = folder(&d, "a").unwrap(); let v = list(&d, "a");
        // Something in the way of the next name.
        fs::create_dir(f.join(format!("My Video - {} (2).kutforgeproj", at(2, 0).text()))).unwrap(); fs::write(f.join(format!("My Video - {} (2).kutforgeproj", at(2, 0).text())).join("x"), "").unwrap();
        p.background = [1, 1, 1]; assert!(write(&d, "a", &p, 1, at(2, 0)).is_err()); assert_eq!(list(&d, "a"), v);
        assert!(write(&d.join("gone"), "a", &p, 1, at(2, 0)).unwrap_err().contains("not there")); fs::remove_dir_all(&d).unwrap();
    }
    #[test]
    fn time_is_counted_right() {
        let s = |y, m, d, h| Stamp { year: y, month: m, day: d, hour: h, min: 0, sec: 0 }.seconds();
        assert_eq!(s(2027, 1, 1, 0) - s(2026, 12, 31, 23), 3600); assert_eq!(s(2028, 3, 1, 0) - s(2028, 2, 28, 0), 2 * 86400); assert_eq!(s(2027, 3, 1, 0) - s(2027, 2, 28, 0), 86400); assert_eq!(s(2027, 1, 1, 0) - s(2026, 1, 1, 0), 365 * 86400);
        let n = Stamp::now(); assert!((2025..2100).contains(&n.year)); assert_eq!(Stamp::parse(&n.text()), Some(n));
    }
}
