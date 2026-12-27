//! Files made to do harm: whatever is in them, nothing may crash, and nothing
//! may be written outside the folder that was picked. KF_ROUNDS makes it longer.
use kf_core::{settings::Settings, *};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
struct Rng(u64);
impl Rng { fn next(&mut self) -> u64 { self.0 ^= self.0 << 13; self.0 ^= self.0 >> 7; self.0 ^= self.0 << 17; self.0 } fn below(&mut self, n: usize) -> usize { (self.next() % n as u64) as usize } }
fn rounds(n: usize) -> usize { std::env::var("KF_ROUNDS").ok().and_then(|s| s.parse::<usize>().ok()).unwrap_or(1) * n }
fn dir(n: &str) -> PathBuf { let d = std::env::temp_dir().join(format!("kfh-{n}-{}", std::process::id())); let _ = std::fs::remove_dir_all(&d); std::fs::create_dir_all(&d).unwrap(); d }
fn files(d: &Path) -> Vec<PathBuf> { let mut v = vec![]; for e in std::fs::read_dir(d).unwrap().flatten() { let p = e.path(); if p.is_dir() && !p.is_symlink() { v.extend(files(&p)); } v.push(p); } v.sort(); v }
/// A package with a manifest of the attacker's choice and correct checksums.
fn package(man: &serde_json::Value, bodies: &[&[u8]]) -> Vec<u8> {
    let m = man.to_string(); let mut v = b"KFPKG\x01\x00\x00".to_vec(); v.extend((m.len() as u32).to_le_bytes()); v.extend(m.as_bytes());
    for b in bodies { v.extend(*b); v.extend(Sha256::digest(b)); }
    v.extend(b"KFPKEND\x00"); v
}
const NAMES: &[&str] = &["../../../evil.mp4", "..\\..\\evil.mp4", "/etc/evil.mp4", "C:\\Windows\\evil.mp4", "\\\\server\\share\\x.mp4", "con.mp4", "nul.mp4", "a.mp4:hidden.mp4", "a.exe\u{202e}.mp4", ".mp4", "..mp4", "x\0.mp4", "x.mp4/", "~/x.mp4", "a.lnk.mp4", "$(id).mp4", "%SystemRoot%.mp4", "a\nb.mp4", "🎬.mp4", " .mp4", "evil.exe", "evil.mp4.exe", "run.bat", "evil.mp4 ", "evil.mp4.", "project.kutforgeproj", ""];

#[test]
fn packages_stay_in_their_folder() {
    let d = dir("pkg"); let into = d.join("into"); std::fs::create_dir(&into).unwrap(); let f = d.join("a.kutforge");
    let go = |v: &[u8]| {
        std::fs::write(&f, v).unwrap(); let before = files(&d);
        let r = package::read(&f, &into, &mut |_, _| true);
        match &r {
            Ok((l, file)) => {
                l.project.check().unwrap(); let home = file.parent().unwrap(); assert_eq!(home.parent().unwrap(), into, "unpacked somewhere else");
                for m in &l.project.media { assert!(m.path.starts_with(home) && m.path.parent() == Some(home) && m.path.is_file(), "{:?}", m.path); assert!(safety::media_kind(&m.path).is_some()); }
                for x in files(home) { let n = x.file_name().unwrap().to_str().unwrap(); assert!(n == "project.kutforgeproj" || (n.is_ascii() && n[..3].bytes().all(|b| b.is_ascii_digit()) && !n.contains([':', '\\', '\n', '\0'])), "{n:?}"); }
                std::fs::remove_dir_all(home).unwrap();
            }
            Err(_) => {}
        }
        assert_eq!(before, files(&d), "left something behind: {:?}", r.err());
        r.is_ok()
    };
    let one = |name: &str, body: &[u8], title: &str| serde_json::json!({ "format": "kutforge-package", "version": 1, "project": { "version": 5, "name": title, "media": [{ "id": "m0", "name": name, "kind": "video", "path": name, "duration": 1.0 }] }, "entries": [{ "kind": "media", "name": name, "size": body.len(), "refs": ["m0"] }] });
    assert!(go(&package(&one("fine.mp4", b"hello", "My film"), &[b"hello"])), "the harness itself must work");
    for n in NAMES { go(&package(&one(n, b"hello", "x"), &[b"hello"])); go(&package(&one("a.mp4", b"hello", n), &[b"hello"])); }
    go(&package(&one("a.mp4", b"hello", &"x".repeat(100_000)), &[b"hello"]));
    // Sizes that lie, overflow, or repeat.
    for s in [0u64, 4, 6, u64::MAX, u64::MAX - 40, 1 << 63, 64 << 30, (64 << 30) + 1] { let mut m = one("a.mp4", b"hello", "x"); m["entries"][0]["size"] = s.into(); assert!(!go(&package(&m, &[b"hello"])) , "{s}"); }
    let mut m = one("a.mp4", b"hello", "x"); let e = m["entries"][0].clone(); m["entries"] = vec![e; 20_000].into(); assert!(!go(&package(&m, &[b"hello"])));
    let mut v = package(&one("a.mp4", b"hello", "x"), &[b"hello"]); let n = v.len(); v[n - 45] ^= 1; assert!(!go(&v), "a changed byte must be noticed");
    // A path in the project that no file in the package backs must not survive.
    let mut m = one("a.mp4", b"hello", "x"); m["project"]["media"].as_array_mut().unwrap().push(serde_json::json!({ "id": "m1", "name": "s", "kind": "video", "path": "/etc/passwd.mp4", "duration": 1.0 })); assert!(go(&package(&m, &[b"hello"])));
    // Anything at all.
    let base = package(&one("a.mp4", b"hello", "x"), &[b"hello"]); let mut r = Rng(9);
    for _ in 0..rounds(4000) { let mut v = base.clone(); for _ in 0..1 + r.below(4) { let i = r.below(v.len()); match r.below(4) { 0 => v[i] = r.next() as u8, 1 => v[i] ^= 1 << r.below(8), 2 => { v.truncate(i.max(1)); } _ => { let k = r.below(20); v.splice(i..i, std::iter::repeat_n(b'9', k)); } } } go(&v); }
    std::fs::remove_dir_all(&d).unwrap();
}
#[test]
fn captions_and_settings_take_anything() {
    let mut r = Rng(77);
    let bits = ["1\n", "00:00:01,000", " --> ", "-->", "00:00:04.5", "\n\n", "\n", "\r", "WEBVTT", "NOTE", "<b>", "<", ">", "&amp;", "\u{feff}", "é🎬", "99999999999999999999:00:00", "-1:00:00", "NaN", "inf", "::", "\0", "STYLE\u{2003}", "e308"];
    for _ in 0..rounds(60_000) { let s: String = (0..r.below(30)).map(|_| bits[r.below(bits.len())]).collect(); let p = captions::parse(&s); for c in &p.cues { assert!(c.start.is_finite() && c.end.is_finite() && c.start >= 0.0 && c.end > c.start && !c.text.is_empty(), "{s:?}"); } let again = captions::parse(&captions::to_srt(&p.cues)); assert!(again.cues.len() <= p.cues.len()); }
    // A huge file made only of the slowest thing for each step.
    for s in ["<".repeat(3_000_000), "\n\n".repeat(2_000_000), "-->".repeat(1_500_000), "1\n00:00:01,000 --> 00:00:02,000\nx\n\n".repeat(120_000), "<a".repeat(1_500_000), format!("1\n00:00:01,000 --> 00:00:02,000\n{}", "<".repeat(3_000_000))] { let t = std::time::Instant::now(); captions::parse(&s); assert!(t.elapsed().as_secs() < 5, "{:?} for {:?}…", t.elapsed(), &s[..20]); }
    let vals = ["null", "-1", "1e999", "18446744073709551615", "\"\"", "\"../../x\"", "[]", "{}", "true", "[[[[]]]]", "\"\\u0000\"", "1e-320"];
    let base = serde_json::to_value(Settings::default()).unwrap(); let keys: Vec<String> = base.as_object().unwrap().keys().cloned().collect();
    let f = dir("set").join("s.json");
    for i in 0..rounds(3000) { let mut v = base.clone(); for _ in 0..1 + r.below(5) { v[&keys[r.below(keys.len())]] = serde_json::from_str(vals[r.below(vals.len())]).unwrap_or(serde_json::json!(1e308)); }
        let mut b = v.to_string().into_bytes(); if i % 3 == 0 { let k = r.below(b.len()); b[k] = r.next() as u8; } std::fs::write(&f, &b).unwrap();
        let s = Settings::load(&f); s.save(&f).unwrap(); let t = Settings::load(&f); assert_eq!(serde_json::to_string(&s).unwrap(), serde_json::to_string(&t).unwrap()); }
    std::fs::write(&f, "[".repeat(1 << 19)).unwrap(); Settings::load(&f);
    std::fs::remove_dir_all(f.parent().unwrap()).unwrap();
}
#[test]
fn deep_or_huge_projects_are_refused_quickly() {
    for s in ["[".repeat(5_000_000), "{\"a\":".repeat(1_000_000), format!("{{\"version\":5,\"clips\":[{}]}}", vec!["{}"; 2_000_000].join(",")), format!("{{\"version\":5,\"tracks\":[{}]}}", vec!["{}"; 2_000_000].join(",")), format!("{{\"version\":5,\"media\":[{}]}}", vec!["{\"id\":\"a\"}"; 1_000_000].join(","))] {
        let t = std::time::Instant::now(); if let Ok(l) = legacy::parse_bytes(s.as_bytes()) { l.project.check().unwrap(); assert!(l.project.clips.len() <= MAX_CLIPS); } assert!(t.elapsed().as_secs() < 12, "{:?} for {}…", t.elapsed(), &s[..30]);
    }
}
