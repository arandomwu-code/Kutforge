//! What Windows Search, the Start menu and a pinned button show for Kutforge.
//! They draw a shortcut: its name and its icon. The program file alone would be
//! listed as "Kutforge.exe", in the one colour that is built into it. So there is
//! an entry in the Start menu, and Kutforge's own shortcuts wear the chosen colour.
//! Linux menus work the same way: see `linux` below.
#![cfg_attr(not(windows), allow(dead_code))]
use image::{imageops, RgbaImage};
use kf_core::settings::IconTint;
use std::path::Path;

/// The picture in all sizes Windows asks for.
fn ico(rgba: &[u8]) -> Option<Vec<u8>> {
    // Colours weighted by how solid they are, so that no dark rim appears when it shrinks.
    let mut big = RgbaImage::from_raw(256, 256, rgba.to_vec())?;
    let whole = big.clone(); for p in big.pixels_mut() { let a = p.0[3] as u32; for c in &mut p.0[..3] { *c = ((*c as u32 * a + 127) / 255) as u8; } }
    let sizes = [16u32, 20, 24, 32, 40, 48, 64, 128, 256]; let mut parts = vec![];
    for n in sizes {
        if n == 256 { let mut v = std::io::Cursor::new(vec![]); whole.write_to(&mut v, image::ImageFormat::Png).ok()?; parts.push(v.into_inner()); continue; }
        let s = imageops::resize(&big, n, n, imageops::FilterType::Lanczos3);
        // The old kind of picture, which every part of Windows reads: header, rows from the bottom up, an empty mask.
        let mask = n.div_ceil(32) * 4 * n; let mut v = Vec::with_capacity((40 + n * n * 4 + mask) as usize);
        for x in [40, n, n * 2, 1 | 32 << 16, 0, n * n * 4 + mask, 0, 0, 0, 0] { v.extend(x.to_le_bytes()); }
        for y in (0..n).rev() { for x in 0..n { let [r, g, b, a] = s.get_pixel(x, y).0; let f = |c: u8| if a == 0 { 0 } else { ((c as u32 * 255 + a as u32 / 2) / a as u32).min(255) as u8 }; v.extend([f(b), f(g), f(r), a]); } }
        v.resize(v.len() + mask as usize, 0); parts.push(v);
    }
    let mut out = vec![0, 0, 1, 0, sizes.len() as u8, 0]; let mut at = 6 + 16 * sizes.len() as u32;
    for (n, p) in sizes.iter().zip(&parts) { out.extend([*n as u8, *n as u8, 0, 0, 1, 0, 32, 0]); out.extend((p.len() as u32).to_le_bytes()); out.extend(at.to_le_bytes()); at += p.len() as u32; }
    for p in parts { out.extend(p); }
    Some(out)
}
/// A name of its own for each colour: Windows remembers pictures by their name.
fn ico_name(t: &IconTint) -> String {
    let h = format!("{}/{}/{}", t.theme, t.hue, t.sat).bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ b as u64).wrapping_mul(0x100_0000_01b3)); format!("Kutforge-{h:016x}.ico")
}
fn is_ico(n: &str) -> bool { n.strip_prefix("Kutforge-").and_then(|r| r.strip_suffix(".ico")).is_some_and(|h| h.len() == 16 && h.bytes().all(|b| b.is_ascii_hexdigit())) }
fn same(a: &Path, b: &Path) -> bool { a.to_string_lossy().to_lowercase() == b.to_string_lossy().to_lowercase() }

/// Where the entry `Kutforge` in the Start menu leads now.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Now { Nowhere, /** to a program that is gone */ Gone, /** to another unzipped copy of Kutforge 5 */ Copy, /** to an installed one, to Kutforge 4 or to something else */ Other }
/// What a copy without an entry does. `had`: this very copy had one before.
#[derive(Debug, PartialEq)]
enum Do { Leave, Make, MakeNumbered }
fn decide(now: Now, had: bool, installed: bool) -> Do {
    match now {
        // Somebody threw it away: it does not come back.
        Now::Nowhere if had => Do::Leave,
        Now::Nowhere | Now::Gone | Now::Copy => Do::Make,
        // The installed one keeps the name; beside Kutforge 4 this one shows its number.
        Now::Other if installed || had => Do::Leave,
        Now::Other => Do::MakeNumbered,
    }
}

/// Brings the shortcuts in line, beside the window. Called at the start and when a colour was chosen.
#[cfg(any(windows, target_os = "linux"))]
pub fn sync(data: &Path, tint: &IconTint) {
    static ONE: std::sync::Mutex<u64> = std::sync::Mutex::new(0);
    static LAST: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let (dir, tint, turn) = (data.join("app-icon"), tint.clone(), LAST.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1);
    std::thread::spawn(move || {
        let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
        // A newer colour is already waiting.
        if LAST.load(std::sync::atomic::Ordering::SeqCst) != turn { return; }
        #[cfg(windows)] let said = win::sync(&dir, &tint);
        #[cfg(target_os = "linux")] let said = linux::sync(&dir, &tint);
         let _ = std::fs::write(dir.join("last.txt"), said);
    });
}
#[cfg(not(any(windows, target_os = "linux")))]
pub fn sync(_: &Path, _: &IconTint) {}

#[cfg(windows)]
mod win {
    use super::*;
    use std::{os::windows::ffi::OsStringExt, path::PathBuf};
    use windows::core::{Interface, GUID, HSTRING};
    use windows::Win32::System::Com::*;
    use windows::Win32::UI::Shell::*;

    fn known(id: &GUID) -> Option<PathBuf> {
        // SAFETY: the system hands out a string that ends with zero; it is copied, then given back.
        unsafe { let p = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).ok()?; let s = std::ffi::OsString::from_wide(p.as_wide()); CoTaskMemFree(Some(p.0 as _)); Some(PathBuf::from(s)).filter(|p| p.is_absolute()) }
    }
    fn text(b: &[u16]) -> PathBuf { let n = b.iter().position(|c| *c == 0).unwrap_or(b.len()); std::ffi::OsString::from_wide(&b[..n]).into() }
    struct Link(IShellLinkW);
    impl Link {
        // SAFETY for all: COM runs on this thread (see `sync`), strings and buffers outlive the calls, lengths go along.
        // Nothing here looks for the target: no disk or network is touched but the shortcut itself.
        fn new() -> windows::core::Result<Link> { unsafe { CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).map(Link) } }
        fn open(at: &Path) -> Option<Link> { let l = Self::new().ok()?; unsafe { l.0.cast::<IPersistFile>().ok()?.Load(&HSTRING::from(at), STGM_READ).ok()?; } Some(l) }
        fn target(&self) -> PathBuf { let mut b = [0u16; 2048]; unsafe { let _ = self.0.GetPath(&mut b, std::ptr::null_mut(), 0); } text(&b) }
        fn icon(&self) -> (PathBuf, i32) { let (mut b, mut n) = ([0u16; 2048], 0); unsafe { let _ = self.0.GetIconLocation(&mut b, &mut n); } (text(&b), n) }
        fn dress(&self, icon: &Path) -> windows::core::Result<()> { unsafe { self.0.SetIconLocation(&HSTRING::from(icon), 0) } }
        fn save(&self, at: &Path) -> windows::core::Result<()> {
            let s = HSTRING::from(at);
            unsafe { self.0.cast::<IPersistFile>()?.Save(&s, true)?; SHChangeNotify(SHCNE_UPDATEITEM, SHCNF_PATHW | SHCNF_FLUSHNOWAIT, Some(s.as_ptr().cast()), None); }
            Ok(())
        }
    }
    pub fn sync(dir: &Path, tint: &IconTint) -> String {
        // SAFETY: for this thread only, and ended on it.
        if unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) }.is_err() { return "no COM".into(); }
        let r = work(dir, tint); unsafe { CoUninitialize(); } r
    }
    fn work(dir: &Path, tint: &IconTint) -> String {
        let (Ok(exe), Some(start)) = (std::env::current_exe(), known(&FOLDERID_Programs)) else { return "no folders".into() };
        let _ = std::fs::create_dir_all(dir);
        // The colour that is built in needs no file.
        let plain = *tint == IconTint::default(); let mut icon = if plain { exe.clone() } else { dir.join(ico_name(tint)) };
        if !plain && !icon.is_file() && !ico(&crate::icon::picture(tint)).is_some_and(|b| kf_core::safety::atomic_write(&icon, &b).is_ok()) { icon = exe.clone(); }
        let pins = known(&FOLDERID_RoamingAppData).map(|d| d.join(r"Microsoft\Internet Explorer\Quick Launch\User Pinned"));
        let places = [Some(start.clone()), known(&FOLDERID_Desktop), pins.as_ref().map(|d| d.join("TaskBar")), pins.as_ref().map(|d| d.join("StartMenu"))];
        let (mut found, mut changed, mut failed, mut listed) = ([0; 4], 0, 0, false);
        for (i, d) in places.iter().enumerate() {
            let files = d.iter().filter_map(|d| std::fs::read_dir(d).ok()).flatten().flatten().map(|e| e.path()).filter(|p| kf_core::safety::ext_of(p) == "lnk");
            for f in files.take(300) {
                // Only those that open this very program; whatever else they hold stays.
                let Some(l) = Link::open(&f) else { continue }; if !same(&l.target(), &exe) { continue; }
                found[i] += 1; listed |= i == 0;
                let (was, n) = l.icon(); if n == 0 && (same(&was, &icon) || was.as_os_str().is_empty() && icon == exe) { continue; }
                if l.dress(&icon).and_then(|_| l.save(&f)).is_ok() { changed += 1; } else { failed += 1; }
            }
        }
        let mark = dir.join("start-menu.txt"); let me = exe.to_string_lossy().into_owned(); let mut made = "";
        if listed { if std::fs::read_to_string(&mark).ok().as_deref() != Some(&me) { let _ = std::fs::write(&mark, &me); } } else {
            let home = known(&FOLDERID_LocalAppData).map(|d| d.join(r"Programs\Kutforge 5\Kutforge.exe")); let entry = start.join("Kutforge.lnk");
            let (now, installed) = if !entry.exists() { (Now::Nowhere, false) } else { match Link::open(&entry).map(|l| l.target()) {
                Some(t) if t.is_absolute() && !kf_core::safety::is_safe_path(&t) => (Now::Other, false), // not ours, and nothing to go and look at
                Some(t) if home.as_ref().is_some_and(|h| same(h, &t)) && t.exists() => (Now::Other, true),
                Some(t) if t.is_absolute() && !t.exists() => (Now::Gone, false),
                Some(t) if t.with_file_name("avcodec-61.dll").exists() && t.file_name().is_some_and(|n| n.eq_ignore_ascii_case("kutforge.exe")) => (Now::Copy, false),
                _ => (Now::Other, false),
            } };
            let to = match decide(now, std::fs::read_to_string(&mark).is_ok_and(|s| same(Path::new(&s), &exe)), installed) { Do::Leave => None, Do::Make => Some(entry), Do::MakeNumbered => Some(start.join(format!("{}.lnk", kf_core::APP))) };
            if let Some(to) = to {
                let make = || -> windows::core::Result<()> { let l = Link::new()?; unsafe { l.0.SetPath(&HSTRING::from(exe.as_path()))?; l.0.SetDescription(&HSTRING::from("Video editor"))?; if let Some(d) = exe.parent() { l.0.SetWorkingDirectory(&HSTRING::from(d))?; } } l.dress(&icon)?; l.save(&to) };
                made = if make().is_ok() { let _ = std::fs::write(&mark, &me); "made" } else { failed += 1; "refused" };
            }
        }
        // Pictures of earlier colours, once nothing points to them any more.
        if failed == 0 { for e in std::fs::read_dir(dir).into_iter().flatten().flatten() { if is_ico(&e.file_name().to_string_lossy()) && !same(&e.path(), &icon) { let _ = std::fs::remove_file(e.path()); } } }
        format!("{} {:?} start menu {} desktop {} pinned {} {}; changed {changed}, failed {failed}, entry {made}", env!("CARGO_PKG_VERSION"), tint, found[0], found[1], found[2], found[3])
    }
}

/// The menu entry of a Linux desktop: a small text file, by a name the window
/// carries too. Docks and task bars take the picture from there, on Wayland only
/// from there. An installed Kutforge has one for everybody (made by its package,
/// in red); one's own, in one's own folder, goes before it.
#[cfg(target_os = "linux")]
mod linux {
    use super::*;
    use std::path::PathBuf;
    const ENTRY: &str = "com.kutforge.editor.desktop";
    const MINE: &str = "X-Kutforge-Program=";

    /// What starts this copy, and whether a package put it on this computer.
    fn me() -> Option<(PathBuf, bool)> {
        let exe = std::env::current_exe().ok()?;
        // Replaced by an update while it runs: Linux says so behind the name.
        let exe = match exe.to_str().and_then(|s| s.strip_suffix(" (deleted)")).map(PathBuf::from) { Some(p) if !exe.exists() => if p.is_file() { p } else { return None }, _ => exe };
        if exe == Path::new("/usr/lib/kutforge/kutforge") { return Some(("/usr/bin/kutforge".into(), true)); }
        // An AppImage unpacks itself to a place that is another one every time; the file itself is what stays.
        let img = |k: &str| std::env::var_os(k).map(PathBuf::from).filter(|p| p.is_absolute());
        if let (Some(f), Some(d)) = (img("APPIMAGE"), img("APPDIR")) { if exe.starts_with(&d) && f.is_file() { return Some((f, false)); } }
        Some((exe, false))
    }
    fn png_name(t: &IconTint) -> String { ico_name(t).replace(".ico", ".png") }
    fn is_png(n: &str) -> bool { n.strip_suffix(".png").is_some_and(|b| is_ico(&format!("{b}.ico"))) }
    /// A program with its path, as these files want it: quoted, and the quotes and
    /// signs inside made harmless, twice over (once for the file, once for the command).
    fn command(p: &str) -> String { let mut s = String::from("\""); for c in p.chars() { match c { '"' | '`' | '$' => { s += "\\\\"; s.push(c); } '\\' => s += "\\\\\\\\", '%' => s += "%%", c => s.push(c) } } s + "\"" }
    fn line(p: &str) -> String { p.replace('\\', "\\\\") }
    pub fn entry(prog: &str, icon: &str) -> String {
        // GNOME looks for the program before it has turned `%%` back into `%`, and hides the
        // entry when it finds none. `env` is always there. (It would take a name with `=` for something else.)
        let start = format!("{}{}", if prog.contains('%') && !prog.contains('=') { "env " } else { "" }, command(prog));
        format!("[Desktop Entry]\nType=Application\nName=Kutforge\nGenericName=Video Editor\nComment=Cut, layer and export videos on this computer\nExec={} %F\nTryExec={}\nIcon={}\nTerminal=false\nCategories=AudioVideo;Video;AudioVideoEditing;\nKeywords=video;editor;cut;trim;export;\nMimeType=application/x-kutforge-project;\nStartupNotify=true\nStartupWMClass=com.kutforge.editor\n{MINE}{}\n", start, line(prog), line(icon), line(prog))
    }
    fn leads_to(text: &str) -> Option<PathBuf> { let l = text.lines().find_map(|l| l.strip_prefix(MINE))?; Some(PathBuf::from(l.replace("\\\\", "\\"))).filter(|p| p.is_absolute()) }

    pub fn sync(dir: &Path, tint: &IconTint) -> String {
        let env = |k: &str| std::env::var_os(k).map(PathBuf::from).filter(|p| p.is_absolute());
        let (Some(home), Some((prog, packed))) = (env("XDG_DATA_HOME").or_else(|| kf_core::safety::home().map(|h| h.join(".local/share"))), me()) else { return "no folders".into() };
        let did = work(dir, tint, &home.join("applications"), &prog, packed, Path::new("/usr/share/applications").join(ENTRY).is_file());
        format!("{} {tint:?} {did}", env!("CARGO_PKG_VERSION"))
    }
    /// `system`: a package has an entry for everybody.
    pub fn work(dir: &Path, tint: &IconTint, menu: &Path, prog: &Path, packed: bool, system: bool) -> &'static str {
        // Names no text file can hold, or that would add lines of their own to it.
        let Some(name) = prog.to_str().filter(|p| !p.chars().any(char::is_control)) else { return "a name that cannot be written down" };
        let _ = std::fs::create_dir_all(dir);
        let at = menu.join(ENTRY); let mark = dir.join("start-menu.txt"); let plain = *tint == IconTint::default();
        // Never through a link: whatever it leads to is not ours.
        let old = match std::fs::symlink_metadata(&at) { Err(_) => None, Ok(m) if !m.is_file() => return "something else is there", Ok(_) => Some(kf_core::safety::read_limited(&at, 65536).ok().and_then(|b| String::from_utf8(b).ok()).unwrap_or_default()) };
        let to = old.as_deref().map(leads_to);
        let mine = to.as_ref().is_some_and(|t| t.as_deref() == Some(prog));
        // The package's own entry is right as long as the colour is.
        if packed && plain { if to.is_some_and(|t| t.is_some()) { let _ = std::fs::remove_file(&at); clean(dir, ""); return "the package's own"; } return "nothing to do"; }
        if !mine {
            let now = match &to { None if system && !packed => (Now::Other, true), None => (Now::Nowhere, false), Some(Some(t)) if !t.exists() => (Now::Gone, false), Some(Some(_)) => (Now::Copy, false), Some(None) => (Now::Other, false) };
            // For a package it is only the colour; there is no entry that somebody could have thrown away.
            let had = !packed && std::fs::read_to_string(&mark).is_ok_and(|s| s == name);
            if decide(now.0, had, now.1) != Do::Make { return "left alone"; }
        }
        let png = dir.join(png_name(tint));
        if !png.is_file() {
            let mut v = std::io::Cursor::new(vec![]); let ok = RgbaImage::from_raw(256, 256, crate::icon::picture(tint)).is_some_and(|i| i.write_to(&mut v, image::ImageFormat::Png).is_ok());
            if !ok || kf_core::safety::atomic_write(&png, &v.into_inner()).is_err() { return "no picture"; }
        }
        let Some(icon) = png.to_str().filter(|p| !p.chars().any(char::is_control)) else { return "no picture" };
        let text = entry(name, icon); if old.as_deref() == Some(&text) { clean(dir, &png_name(tint)); return "right already"; }
        if std::fs::create_dir_all(menu).is_err() || kf_core::safety::atomic_write(&at, text.as_bytes()).is_err() { return "refused"; }
        let _ = std::fs::write(&mark, name); clean(dir, &png_name(tint));
        if mine { "changed" } else { "made" }
    }
    /// Pictures of earlier colours.
    fn clean(dir: &Path, keep: &str) { for e in std::fs::read_dir(dir).into_iter().flatten().flatten() { let n = e.file_name().to_string_lossy().into_owned(); if is_png(&n) && n != keep { let _ = std::fs::remove_file(e.path()); } } }

    #[cfg(test)]
    #[test]
    fn one_entry_in_the_right_colour() {
        let d = std::env::temp_dir().join(format!("kf-menu-{}", std::process::id())); let _ = std::fs::remove_dir_all(&d); let (data, menu) = (d.join("app-icon"), d.join("applications")); std::fs::create_dir_all(&d).unwrap();
        let t = |s: &str| IconTint { theme: s.into(), hue: 0, sat: 100 }; let red = IconTint::default(); let at = menu.join(ENTRY); let read = || std::fs::read_to_string(&at).unwrap(); let pics = || std::fs::read_dir(&data).unwrap().flatten().filter(|e| is_png(&e.file_name().to_string_lossy())).count();
        let a = d.join("My $Kut\"forge 100%/a"); std::fs::create_dir_all(a.parent().unwrap()).unwrap(); std::fs::write(&a, "").unwrap(); let b = d.join("b"); std::fs::write(&b, "").unwrap();
        // A loose copy makes its entry once, follows the colour, and stays away when it was thrown away.
        assert_eq!(work(&data, &red, &menu, &a, false, false), "made"); assert!(read().contains("Exec=env \"") && read().contains("My \\\\$Kut\\\\\"forge 100%%/a\" %F")); assert_eq!(leads_to(&read()).unwrap(), a);
        assert_eq!(work(&data, &red, &menu, &a, false, false), "right already"); assert_eq!(work(&data, &t("blue"), &menu, &a, false, false), "changed"); assert_eq!(pics(), 1); assert!(read().contains(&png_name(&t("blue"))));
        std::fs::remove_file(&at).unwrap(); assert_eq!(work(&data, &t("blue"), &menu, &a, false, false), "left alone"); assert!(!at.exists());
        // Another copy may have it; an installed one goes before both and needs its own only for a colour.
        assert_eq!(work(&data, &red, &menu, &b, false, false), "made"); assert_eq!(work(&data, &red, &menu, &b, true, true), "the package's own"); assert!(!at.exists()); assert_eq!(pics(), 0);
        assert_eq!(work(&data, &red, &menu, &a, false, true), "left alone"); assert_eq!(work(&data, &t("teal"), &menu, &b, true, true), "made"); assert_eq!(work(&data, &red, &menu, &b, true, true), "the package's own");
        // What is not ours stays as it is.
        std::fs::write(&at, "[Desktop Entry]\nExec=other\n").unwrap(); assert_eq!(work(&data, &t("blue"), &menu, &a, false, false), "left alone"); assert_eq!(work(&data, &red, &menu, &b, true, true), "nothing to do"); assert!(read().contains("other"));
        std::fs::remove_file(&at).unwrap(); std::os::unix::fs::symlink(&b, &at).unwrap(); assert_eq!(work(&data, &t("blue"), &menu, &b, true, true), "something else is there"); assert_eq!(std::fs::read(&b).unwrap(), b"");
        assert_eq!(work(&data, &red, &menu, Path::new("/a\nExec=evil"), false, false), "a name that cannot be written down");
        // For a look by the desktop's own reader: programs in badly named folders, and the entries that lead to them.
        if let Some(k) = std::env::var_os("KF_ENTRIES").map(PathBuf::from) { for (i, n) in ["plain", "with space", "quo\"te", "dollar$HOME", "back`touch PWNED`tick", "$(touch PWNED)", "slash\\n\\s", "per%fcent%%u", "semi;touch PWNED;", "a & touch PWNED", "'single'", "tab?*[x]~#", "\u{e9}\u{65e5}\u{1f3ac}", "\\\\\"", "=a=b", "%", "trail\\", "-x", "<a>|b"].iter().enumerate() {
            let f = k.join(n).join("kutforge"); std::fs::create_dir_all(f.parent().unwrap()).unwrap(); std::fs::write(&f, "#!/bin/sh\nprintf '%s|%s\\n' \"$0\" \"$1\" >> \"$KF_OUT\"\n").unwrap(); std::process::Command::new("chmod").arg("+x").arg(&f).status().unwrap();
            let m = k.join(format!("menu-{i}")); assert_eq!(work(&k.join(format!("data-{i}")), &red, &m, &f, false, false), "made"); std::fs::write(m.join("want"), f.to_str().unwrap()).unwrap();
        } }
        std::fs::remove_dir_all(d).unwrap();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn the_icon_file_is_right_in_every_size() {
        let t = IconTint { theme: "blue".into(), hue: 0, sat: 100 }; let px = crate::icon::picture(&t); let f = ico(&px).unwrap();
        let u = |i: usize| u32::from_le_bytes(f[i..i + 4].try_into().unwrap()) as usize; assert_eq!(f[..6], [0, 0, 1, 0, 9, 0]);
        let mean = |v: &[[u8; 4]], c: usize| v.iter().map(|p| p[c] as f64 * p[3] as f64 / 255.0).sum::<f64>() / v.len() as f64;
        let full: Vec<[u8; 4]> = px.chunks(4).map(|p| p.try_into().unwrap()).collect(); let mut end = 6 + 9 * 16;
        for i in 0..9 {
            let e = 6 + i * 16; let n = if f[e] == 0 { 256 } else { f[e] as usize }; let (len, at) = (u(e + 8), u(e + 12)); assert_eq!(at, end); end += len; assert_eq!(n, [16, 20, 24, 32, 40, 48, 64, 128, 256][i]);
            let v: Vec<[u8; 4]> = if n == 256 { image::load_from_memory(&f[at..at + len]).unwrap().into_rgba8().pixels().map(|p| p.0).collect() } else {
                assert_eq!((u(at), u(at + 4), u(at + 8)), (40, n, n * 2)); assert_eq!(len, 40 + n * n * 4 + n.div_ceil(32) * 4 * n);
                f[at + 40..at + 40 + n * n * 4].chunks(4).map(|p| [p[2], p[1], p[0], p[3]]).collect() };
            for c in 0..3 { assert!((mean(&v, c) - mean(&full, c)).abs() < 4.0, "{n} {c}"); } assert!(mean(&v, 2) > mean(&v, 0) * 1.5);
        }
        assert_eq!(end, f.len()); if let Some(d) = std::env::var_os("KF_KEEP") { std::fs::write(Path::new(&d).join("blue.ico"), &f).unwrap(); }
    }
    #[test]
    fn names_and_decisions() {
        let t = |s: &str, h, z| ico_name(&IconTint { theme: s.into(), hue: h, sat: z }); let all = [t("red", 0, 100), t("blue", 0, 100), t("blue", 1, 100), t("blue", 0, 99)];
        assert!(all.iter().all(|n| is_ico(n))); assert_eq!(all.iter().collect::<std::collections::HashSet<_>>().len(), 4);
        for n in ["Kutforge.ico", "Kutforge-.ico", "Kutforge-0123456789abcdeg.ico", "mine.ico", "Kutforge-0123456789abcdef.ico.exe"] { assert!(!is_ico(n)); }
        use {Do::*, Now::*};
        assert_eq!(decide(Nowhere, false, false), Make); assert_eq!(decide(Nowhere, true, false), Leave);
        for had in [false, true] { assert_eq!(decide(Gone, had, false), Make); assert_eq!(decide(Copy, had, false), Make); assert_eq!(decide(Other, had, true), Leave); }
        assert_eq!(decide(Other, false, false), MakeNumbered); assert_eq!(decide(Other, true, false), Leave);
    }
}
