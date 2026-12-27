//! Requests to a Linux desktop, over D-Bus: programs on this computer only.
//! Every desktop knows some of them; one that is not known is no harm.
use std::path::Path;
use zbus::blocking::{Connection, Proxy};

/// Keeps the computer from falling asleep by itself for as long as this lives:
/// the requests end with their connections, even if the program is killed.
pub struct Awake { _on: Vec<Connection> }
impl Awake {
    pub fn new(why: &str) -> Awake {
        let mut on = vec![];
        if let Ok(c) = Connection::session() {
            // KDE, Xfce, LXQt and others.
            let a = Proxy::new(&c, "org.freedesktop.PowerManagement.Inhibit", "/org/freedesktop/PowerManagement/Inhibit", "org.freedesktop.PowerManagement.Inhibit").and_then(|p| p.call::<_, _, u32>("Inhibit", &("Kutforge", why)));
            // GNOME, Cinnamon, MATE, Budgie. 4: not to sleep. (The screen may still go dark, as on Windows.)
            let b = Proxy::new(&c, "org.gnome.SessionManager", "/org/gnome/SessionManager", "org.gnome.SessionManager").and_then(|p| p.call::<_, _, u32>("Inhibit", &("Kutforge", 0u32, why, 4u32)));
            if a.is_ok() || b.is_ok() { on.push(c); }
        }
        Awake { _on: on }
    }
}
/// The part of systemd that sends an idle computer to sleep where no desktop does.
/// The request lasts as long as the file it answers with.
pub fn not_idle(why: &str) -> Option<zbus::zvariant::OwnedFd> {
    let c = Connection::system().ok()?;
    Proxy::new(&c, "org.freedesktop.login1", "/org/freedesktop/login1", "org.freedesktop.login1.Manager").ok()?.call("Inhibit", &("idle", "Kutforge", why, "block")).ok()
}
/// `file:///...` with everything unusual written as %XX.
pub fn uri(p: &Path) -> String {
    use std::os::unix::ffi::OsStrExt;
    let mut s = String::from("file://");
    for b in p.as_os_str().as_bytes() { if b.is_ascii_alphanumeric() || b"/-._~".contains(b) { s.push(*b as char); } else { s += &format!("%{b:02X}"); } }
    s
}
/// Opens the folder of a file with the file selected. False: no file manager offers that.
pub fn show_file(p: &Path) -> bool {
    let go = || -> zbus::Result<()> { let c = Connection::session()?; Proxy::new(&c, "org.freedesktop.FileManager1", "/org/freedesktop/FileManager1", "org.freedesktop.FileManager1")?.call("ShowItems", &(vec![uri(p)], "")) };
    go().is_ok()
}
/// A message in the corner of the screen.
pub fn notify(title: &str, text: &str) -> bool {
    let go = || -> zbus::Result<u32> { let c = Connection::session()?; Proxy::new(&c, "org.freedesktop.Notifications", "/org/freedesktop/Notifications", "org.freedesktop.Notifications")?
        .call("Notify", &(title, 0u32, "com.kutforge.editor", title, text, Vec::<&str>::new(), std::collections::HashMap::<&str, zbus::zvariant::Value>::new(), -1i32)) };
    go().is_ok()
}
#[cfg(test)]
#[test]
fn addresses_of_files() { assert_eq!(uri(Path::new("/a b/é#1%?.mp4")), "file:///a%20b/%C3%A9%231%25%3F.mp4"); }
