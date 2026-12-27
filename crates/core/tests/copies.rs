//! A project file copied in a file manager is a project of its own. Both once wrote their backups
//! into one folder: ten new ones of the copy, and none of the original was left.
use kf_core::backups::{self, copy_id, settle, Homes, Stamp};
use kf_core::settings::Settings;
use kf_core::{legacy, Project};
use std::path::{Path, PathBuf};

fn dir(n: &str) -> PathBuf { let d = std::env::temp_dir().join(format!("kf-copies-{n}-{}", std::process::id())); let _ = std::fs::remove_dir_all(&d); std::fs::create_dir_all(d.join("backups")).unwrap(); std::fs::canonicalize(d).unwrap() }
fn film(uid: &str) -> Project { Project { uid: uid.into(), name: "Film".into(), ..Default::default() } }
fn put(f: &Path, p: &Project) { std::fs::write(f, legacy::to_file(p).unwrap()).unwrap(); }
/// What the program does when a file is opened.
fn open(f: &Path, homes: &mut Homes, recent: &[PathBuf]) -> Project { let mut p = backups::open(f).unwrap().project; if let Some(own) = copy_id(&p.uid, f, homes, recent) { p.uid = own; } settle(homes, &p.uid, f); p }

#[test]
fn a_copy_leaves_the_backups_of_the_first_alone() {
    let d = dir("two"); let (a, b, root) = (d.join("A.kutforgeproj"), d.join("A copy.kutforgeproj"), d.join("backups")); let mut homes = Homes::new();
    let work = |p: &mut Project, from: u8| for i in 0..10u8 { p.background = [from, i, 0]; backups::write(&root, &p.uid, p, 10, Stamp { year: 2026, month: 12, day: 26, hour: from as u32, min: i as u32, sec: 0 }).unwrap(); };
    put(&a, &film("first")); let mut p = open(&a, &mut homes, &[]); assert_eq!(p.uid, "first"); work(&mut p, 1); std::fs::copy(&a, &b).unwrap();
    let mut q = open(&b, &mut homes, &[]); assert_ne!(q.uid, "first"); assert!(kf_core::model::is_safe_id(&q.uid)); work(&mut q, 2);
    let of = |u: &str| backups::list(&root, u).iter().map(|e| backups::open(&e.path).unwrap().project.background[0]).collect::<Vec<_>>(); assert_eq!((of("first"), of(&q.uid)), (vec![1; 10], vec![2; 10]));
    // Closed without being saved and opened again: it finds its own, and so does the first.
    assert_eq!(open(&b, &mut homes, &[]).uid, q.uid); assert_eq!(open(&a, &mut homes, &[]).uid, "first");
    // Saved, renamed and moved, both keep theirs.
    put(&b, &q); assert_eq!(open(&b, &mut homes, &[]).uid, q.uid); let c = d.join("Other name.kutforgeproj"); std::fs::rename(&b, &c).unwrap(); assert_eq!(open(&c, &mut homes, &[]).uid, q.uid);
    let e = d.join("sub"); std::fs::create_dir(&e).unwrap(); let e = e.join("A.kutforgeproj"); std::fs::rename(&a, &e).unwrap(); assert_eq!(open(&e, &mut homes, &[]).uid, "first");
    // A copy of the copy is one more.
    let g = d.join("third.kutforgeproj"); std::fs::copy(&c, &g).unwrap(); let r = open(&g, &mut homes, &[]).uid; assert!(r != q.uid && r != "first");
    std::fs::remove_dir_all(d).unwrap();
}
/// Files from before Kutforge kept this in mind.
#[test]
fn the_one_opened_before_is_the_first() {
    let d = dir("old"); let (a, b) = (d.join("A.kutforgeproj"), d.join("B.kutforgeproj")); put(&a, &film("x")); put(&b, &film("x")); let recent = [a.clone()];
    let mut homes = Homes::new(); assert_ne!(open(&b, &mut homes, &recent).uid, "x"); assert_eq!(open(&a, &mut homes, &recent).uid, "x");
    // Nothing known of either: the first one opened keeps it. Another project in the recent files changes nothing.
    let mut homes = Homes::new(); assert_eq!(open(&b, &mut homes, &[]).uid, "x"); assert_ne!(open(&a, &mut homes, &[]).uid, "x");
    put(&a, &film("y")); let mut homes = Homes::new(); assert_eq!(open(&b, &mut homes, &recent).uid, "x");
    // Something else lies where the first one was: it was moved.
    let mut homes: Homes = vec![("x".into(), a.clone())]; assert_eq!(open(&b, &mut homes, &[]).uid, "x"); std::fs::write(&a, "{").unwrap(); let mut homes: Homes = vec![("x".into(), a.clone())]; assert_eq!(open(&b, &mut homes, &[]).uid, "x");
    std::fs::remove_dir_all(d).unwrap();
}
#[cfg(unix)]
#[test]
fn another_way_to_the_same_file_is_no_copy() {
    let d = dir("way"); let a = d.join("A.kutforgeproj"); put(&a, &film("x")); let l = d.join("L.kutforgeproj"); std::os::unix::fs::symlink(&a, &l).unwrap();
    let mut homes = Homes::new(); open(&a, &mut homes, &[]); assert_eq!(open(&l, &mut homes, &[]).uid, "x"); assert_eq!(open(&a, &mut homes, &[]).uid, "x"); std::fs::remove_dir_all(d).unwrap();
}
/// What is planted there never costs the settings, and they can always be read again.
#[test]
fn the_settings_keep_the_places_and_stay_small() {
    let mut s = Settings::default(); let base = std::env::temp_dir();
    settle(&mut s.homes, "a", &base.join("a.kutforgeproj")); settle(&mut s.homes, "b", &base.join("b.kutforgeproj")); settle(&mut s.homes, "a", &base.join("c.kutforgeproj")); assert_eq!(s.homes.len(), 2);
    assert_eq!(Settings::from_value(&serde_json::from_str(&s.text()).unwrap()).homes, s.homes);
    for i in 0..1000 { settle(&mut s.homes, &format!("p{i}"), &base.join("x".repeat(3500)).join(i.to_string())); } assert_eq!(s.homes.len(), 200); let t = s.text(); assert!(t.len() < 1 << 19, "{}", t.len()); assert_eq!(Settings::from_value(&serde_json::from_str(&t).unwrap()).homes[0].0, "p999");
    for bad in [r#"{"homes":7,"backupKeep":3}"#, r#"{"homes":[["a"]],"backupKeep":3}"#, r#"{"homes":[["../x","/tmp/x"],["ok","//evil/x"],["ok","rel"]],"backupKeep":3}"#] { let s = Settings::from_value(&serde_json::from_str(bad).unwrap()); assert!(s.homes.is_empty() && s.backup_keep == 3, "{bad}"); }
}
