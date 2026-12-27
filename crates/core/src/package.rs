//! `.kutforge` packages: a project and all of its media in one file. The layout
//! is Kutforge 4's, so packages made by either version open here.
//!
//! magic(8) | manifest length u32 | manifest JSON | file bytes + SHA-256, per entry | end magic(8)
use crate::legacy::{self, Loaded};
use crate::model::*;
use crate::safety;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc;

const MAGIC: &[u8; 8] = b"KFPKG\x01\x00\x00";
const END: &[u8; 8] = b"KFPKEND\x00";
const MAX_MANIFEST: u64 = 64 << 20;
const MAX_FILE: u64 = 64 << 30;
const MAX_TOTAL: u64 = 256 << 30;

/// Called with (bytes done, bytes in all); returning false cancels.
pub type Progress<'a> = &'a mut dyn FnMut(u64, u64) -> bool;
struct Entry { kind: String, name: String, size: u64, refs: Vec<String> }

/// The checksum, worked out beside the reading and writing: on a processor
/// without instructions for it, it takes as long as the disk does.
struct Sums { to: mpsc::SyncSender<Option<(Vec<u8>, usize)>>, spare: mpsc::Receiver<Vec<u8>>, sums: mpsc::Receiver<[u8; 32]> }
impl Sums {
    fn new() -> std::io::Result<Sums> {
        let (to, work) = mpsc::sync_channel::<Option<(Vec<u8>, usize)>>(8);
        let ((back, spare), (say, sums)) = (mpsc::channel(), mpsc::channel());
        for _ in 0..4 { let _ = back.send(vec![0u8; 1 << 20]); }
        std::thread::Builder::new().name("kf-sums".into()).spawn(move || {
            let mut h = Sha256::new();
            for w in work { match w { Some((b, n)) => { h.update(&b[..n]); if back.send(b).is_err() { return; } } None => { let sum = std::mem::replace(&mut h, Sha256::new()).finalize(); if say.send(sum.into()).is_err() { return; } } } }
        })?;
        Ok(Sums { to, spare, sums })
    }
    fn gone<E>(_: E) -> std::io::Error { std::io::Error::other("the checksum stopped") }
    /// Moves up to a megabyte from `r` to `w`. 0: nothing came.
    fn pass(&self, r: &mut File, w: &mut File, left: u64) -> std::io::Result<usize> {
        let mut b = self.spare.recv().map_err(Self::gone)?;
        let n = r.read(&mut b[..left.min(1 << 20) as usize])?;
        w.write_all(&b[..n])?;
        self.to.send(Some((b, n))).map_err(Self::gone)?;
        Ok(n)
    }
    /// The sum of everything since the last time.
    fn sum(&self) -> std::io::Result<[u8; 32]> { self.to.send(None).map_err(Self::gone)?; self.sums.recv().map_err(Self::gone) }
}

fn e2s(e: std::io::Error) -> String { match e.kind() { std::io::ErrorKind::StorageFull => "The disk is full.".into(), _ => format!("{e}") } }

/// Returns the names of files that could not be included.
pub fn write(p: &Project, out: &Path, progress: Progress) -> Result<Vec<String>, String> {
    let mut entries: Vec<(Entry, PathBuf)> = vec![];
    let mut skipped = vec![];
    let mut add = |kind: &str, id: &str, path: &Path| {
        if path == out { return Err("The package cannot replace one of its own media files.".to_owned()); }
        if let Some((e, _)) = entries.iter_mut().find(|(e, q)| e.kind == kind && q == path) { e.refs.push(id.into()); return Ok(()); }
        let name = safety::name_of(path);
        match fs::metadata(path) {
            Ok(m) if m.is_file() && m.len() <= MAX_FILE => entries.push((Entry { kind: kind.into(), name, size: m.len(), refs: vec![id.into()] }, path.into())),
            _ => skipped.push(name),
        }
        Ok(())
    };
    for m in &p.media { add("media", &m.id, &m.path)?; }
    for f in &p.fonts { add("font", &f.id, &f.path)?; }
    let mut proj: Value = serde_json::from_str(&legacy::to_json(p)).map_err(|e| e.to_string())?;
    // Paths say where files are on THIS computer: they never leave it.
    for k in ["media", "fonts"] { for x in proj[k].as_array_mut().into_iter().flatten() { let n = safety::name_of(Path::new(x["path"].as_str().unwrap_or(""))); x["path"] = json!(n); } }
    let man = json!({ "format": "kutforge-package", "version": 1, "project": proj,
        "entries": entries.iter().map(|(e, _)| json!({ "kind": e.kind, "name": e.name, "size": e.size, "refs": e.refs })).collect::<Vec<_>>() }).to_string();
    let total: u64 = entries.iter().map(|(e, _)| e.size).sum();
    if total > MAX_TOTAL || man.len() as u64 > MAX_MANIFEST { return Err("This project is too large to package.".into()); }
    let tmp = safety::temp_sibling(out);
    let r = (|| -> Result<(), String> {
        let mut w = File::options().write(true).create_new(true).open(&tmp).map_err(e2s)?;
        w.write_all(MAGIC).map_err(e2s)?;
        w.write_all(&(man.len() as u32).to_le_bytes()).map_err(e2s)?;
        w.write_all(man.as_bytes()).map_err(e2s)?;
        let sums = Sums::new().map_err(e2s)?; let mut done = 0;
        for (e, path) in &entries {
            let mut r = File::open(path).map_err(e2s)?; let mut left = e.size;
            while left > 0 {
                let n = sums.pass(&mut r, &mut w, left).map_err(e2s)?;
                if n == 0 { return Err(format!("“{}” changed while it was being packaged.", e.name)); }
                left -= n as u64; done += n as u64;
                if !progress(done, total) { return Err("Cancelled.".into()); }
            }
            w.write_all(&sums.sum().map_err(e2s)?).map_err(e2s)?;
        }
        w.write_all(END).map_err(e2s)?;
        w.sync_all().map_err(e2s)?; drop(w);
        safety::put(&tmp, out).map_err(e2s)
    })();
    if r.is_err() { let _ = fs::remove_file(&tmp); }
    r.map(|_| skipped)
}

fn bad(why: &str) -> String { format!("This is not a usable Kutforge package ({why}).") }
/// A file name from a package, made harmless.
fn safe_name(n: &str) -> String {
    let base = n.rsplit(['/', '\\']).next().unwrap_or("");
    let (stem, ext) = base.rsplit_once('.').unwrap_or((base, ""));
    let s: String = stem.chars().map(|c| if c.is_ascii_alphanumeric() || " _-".contains(c) { c } else { '_' }).take(80).collect();
    let s = s.trim().to_owned();
    format!("{}.{}", if s.is_empty() { "file" } else { &s }, ext.chars().filter(|c| c.is_ascii_alphanumeric()).collect::<String>().to_ascii_lowercase())
}

/// Unpacks into a new folder inside `parent`. Returns the project and the
/// project file saved there.
pub fn read(pkg: &Path, parent: &Path, progress: Progress) -> Result<(Loaded, PathBuf), String> {
    let mut f = File::open(pkg).map_err(e2s)?;
    let size = f.metadata().map_err(e2s)?.len();
    let mut head = [0u8; 12];
    f.read_exact(&mut head).map_err(|_| bad("too small"))?;
    if &head[..8] != MAGIC { return Err("This is not a Kutforge package.".into()); }
    let mlen = u32::from_le_bytes(head[8..12].try_into().unwrap()) as u64;
    if mlen > MAX_MANIFEST || 12 + mlen > size { return Err(bad("header")); }
    let mut m = vec![0u8; mlen as usize];
    f.read_exact(&mut m).map_err(e2s)?;
    if !legacy::reasonable(&m) { return Err(bad("header")); }
    let man: Value = serde_json::from_slice(&m).map_err(|_| bad("header"))?;
    if man["format"] != "kutforge-package" || man["version"] != 1 { return Err(bad("unknown version")); }
    let list = man["entries"].as_array().ok_or_else(|| bad("file list"))?;
    if list.len() > MAX_MEDIA + MAX_FONTS { return Err(bad("too many files")); }
    let mut entries = vec![]; let mut total: u64 = 0;
    for e in list {
        let (kind, name, size) = (e["kind"].as_str().unwrap_or(""), e["name"].as_str().unwrap_or(""), e["size"].as_u64().ok_or_else(|| bad("file size"))?);
        let ok = match kind { "media" => safety::media_kind(Path::new(name)).is_some(), "font" => safety::is_font(Path::new(name)) || ["woff", "woff2"].contains(&safety::ext_of(Path::new(name)).as_str()), _ => false };
        if !ok || size > MAX_FILE { return Err(bad("unsupported file")); }
        total = total.checked_add(size).filter(|t| *t <= MAX_TOTAL).ok_or_else(|| bad("total size"))?;
        let refs: Vec<String> = e["refs"].as_array().into_iter().flatten().filter_map(|r| r.as_str()).filter(|r| is_safe_id(r)).take(200).map(str::to_owned).collect();
        if refs.is_empty() { return Err(bad("file references")); }
        entries.push(Entry { kind: kind.into(), name: name.into(), size, refs });
    }
    if 12 + mlen + total + entries.len() as u64 * 32 + 8 != size { return Err("This package is damaged: its size does not match its contents.".into()); }
    f.seek(SeekFrom::End(-8)).map_err(e2s)?;
    let mut end = [0u8; 8]; f.read_exact(&mut end).map_err(e2s)?;
    if &end != END { return Err("This package is damaged (missing end).".into()); }
    f.seek(SeekFrom::Start(12 + mlen)).map_err(e2s)?;

    if !safety::is_safe_path(parent) || !parent.is_dir() { return Err("That folder cannot be used.".into()); }
    let mut proj = man["project"].clone();
    let name = proj["name"].as_str().or(proj["projectName"].as_str()).unwrap_or("project").to_owned();
    let label: String = safety::file_stem(&name).chars().take(40).collect();
    let dir = parent.join(format!("{} - {}", label.trim(), &new_id()[1..7].replace(['-', '_'], "x")));
    fs::create_dir(&dir).map_err(e2s)?;
    let r = (|| -> Result<(Loaded, PathBuf), String> {
        let mut paths: HashMap<(String, String), PathBuf> = HashMap::new();
        let sums = Sums::new().map_err(e2s)?; let mut done = 0;
        for (i, e) in entries.iter().enumerate() {
            let dst = dir.join(format!("{:03}_{}", i + 1, safe_name(&e.name)));
            let mut w = File::options().write(true).create_new(true).open(&dst).map_err(e2s)?;
            let mut left = e.size;
            while left > 0 {
                let n = sums.pass(&mut f, &mut w, left).map_err(e2s)?;
                if n == 0 { return Err("This package is incomplete.".into()); }
                left -= n as u64; done += n as u64;
                if !progress(done, total) { return Err("Cancelled.".into()); }
            }
            let mut want = [0u8; 32]; f.read_exact(&mut want).map_err(e2s)?;
            if sums.sum().map_err(e2s)? != want { return Err(format!("“{}” in this package is damaged.", safe_name(&e.name))); }
            for r in &e.refs { paths.insert((e.kind.clone(), r.clone()), dst.clone()); }
        }
        for (k, kind) in [("media", "media"), ("fonts", "font")] {
            if let Some(a) = proj[k].as_array_mut() {
                a.retain_mut(|x| {
                    let Some(p) = x["id"].as_str().and_then(|id| paths.get(&(kind.to_owned(), id.to_owned()))) else { return false };
                    x["path"] = json!(p.to_string_lossy()); true
                });
            }
        }
        let l = legacy::parse_value(&proj)?;
        let file = dir.join("project.kutforgeproj");
        safety::atomic_write(&file, legacy::to_json(&l.project).as_bytes()).map_err(e2s)?;
        Ok((l, file))
    })();
    // Only ever the folder made above.
    if r.is_err() { let _ = fs::remove_dir_all(&dir); }
    r
}
