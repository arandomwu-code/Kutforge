//! "Editing a video" on Discord, if the person turned it on. Talks to the
//! Discord app on this computer only; never sends a project or file name.
use std::io::{Read, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const CLIENT: &str = "1553980507023478795";
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct State { pub on: bool, pub exporting: bool }
pub struct Discord { tx: mpsc::Sender<State>, last: Option<State>, pub linked: Arc<AtomicBool> }

trait Pipe: Read + Write + Send {}
impl<T: Read + Write + Send> Pipe for T {}
fn connect() -> Option<Box<dyn Pipe>> {
    #[cfg(windows)]
    { use std::os::windows::fs::OpenOptionsExt;
      // Whoever is at the other end may learn who asks, never act as them (SECURITY_IDENTIFICATION).
      (0..10).find_map(|i| std::fs::File::options().read(true).write(true).security_qos_flags(0x1_0000).open(format!(r"\\?\pipe\discord-ipc-{i}")).ok()).map(|f| Box::new(f) as Box<dyn Pipe>) }
    #[cfg(unix)]
    {
        use std::os::unix::{fs::{FileTypeExt, MetadataExt}, net::UnixStream};
        let base = std::path::PathBuf::from(["XDG_RUNTIME_DIR", "TMPDIR"].iter().find_map(std::env::var_os).unwrap_or_else(|| "/tmp".into()));
        // Only a socket that belongs to this same person.
        let me = std::fs::metadata("/proc/self").map(|m| m.uid()).ok();
        [base.clone(), base.join("app/com.discordapp.Discord"), base.join("snap.discord")].iter().flat_map(|d| (0..10).map(move |i| d.join(format!("discord-ipc-{i}"))))
            .filter(|p| std::fs::metadata(p).is_ok_and(|m| m.file_type().is_socket() && me.is_none_or(|u| u == m.uid())))
            .find_map(|p| { let s = UnixStream::connect(p).ok()?; let _ = s.set_read_timeout(Some(Duration::from_secs(8))); let _ = s.set_write_timeout(Some(Duration::from_secs(3))); Some(Box::new(s) as Box<dyn Pipe>) })
    }
}
pub fn frame(op: u32, body: &serde_json::Value) -> Vec<u8> { let b = body.to_string(); let mut v = op.to_le_bytes().to_vec(); v.extend((b.len() as u32).to_le_bytes()); v.extend(b.as_bytes()); v }
fn reply(p: &mut dyn Pipe) -> Option<(u32, serde_json::Value)> {
    let mut h = [0u8; 8]; p.read_exact(&mut h).ok()?;
    let (op, n) = (u32::from_le_bytes(h[..4].try_into().unwrap()), u32::from_le_bytes(h[4..].try_into().unwrap()));
    if n > 65536 { return None; }
    let mut b = vec![0; n as usize]; p.read_exact(&mut b).ok()?;
    Some((op, serde_json::from_slice(&b).unwrap_or_default()))
}
pub fn activity(s: &State, began: u64, nonce: u64) -> serde_json::Value {
    let act = s.on.then(|| serde_json::json!({ "details": if s.exporting { "Exporting a video" } else { "Editing a video" }, "instance": false, "status_display_type": 2, "timestamps": { "start": began } }));
    let mut a = serde_json::json!({ "pid": std::process::id() });
    if let Some(x) = act { a["activity"] = x; }
    serde_json::json!({ "cmd": "SET_ACTIVITY", "args": a, "nonce": nonce.to_string() })
}
impl Discord {
    pub fn new() -> Discord {
        let (tx, rx) = mpsc::channel::<State>();
        let linked = Arc::new(AtomicBool::new(false)); let l = linked.clone();
        let _ = std::thread::Builder::new().name("kf-discord".into()).spawn(move || {
            let began = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
            let (mut want, mut pipe, mut nonce) = (State { on: false, exporting: false }, None::<Box<dyn Pipe>>, 0);
            loop {
                match rx.recv_timeout(Duration::from_secs(15)) { Ok(s) => { want = s; while let Ok(s) = rx.try_recv() { want = s; } } // Said again now and then: that is how a restarted Discord is noticed.
                    Err(mpsc::RecvTimeoutError::Timeout) => if !want.on { continue; }, Err(_) => return }
                if want.on && pipe.is_none() {
                    pipe = connect().and_then(|mut p| { p.write_all(&frame(0, &serde_json::json!({ "v": 1, "client_id": CLIENT }))).ok()?; let (op, m) = reply(&mut *p)?; (op == 1 && m["evt"] == "READY").then_some(p) });
                }
                if let Some(p) = &mut pipe { nonce += 1; let ok = p.write_all(&frame(1, &activity(&want, began, nonce))).is_ok() && reply(&mut **p).is_some_and(|r| r.0 != 2); if !ok || !want.on { pipe = None; } }
                l.store(pipe.is_some(), Ordering::Relaxed);
            }
        });
        Discord { tx, last: None, linked }
    }
    pub fn set(&mut self, s: State) { if self.last != Some(s) { self.last = Some(s); let _ = self.tx.send(s); } }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn says_only_what_it_should() {
        let v = activity(&State { on: true, exporting: false }, 1_000_000, 1);
        assert_eq!(v["args"]["activity"]["details"], "Editing a video"); assert_eq!(v["args"]["activity"]["timestamps"]["start"], 1_000_000);
        assert!(activity(&State { on: false, exporting: false }, 5, 2)["args"]["activity"].is_null());
        let f = frame(1, &v); assert_eq!(u32::from_le_bytes(f[4..8].try_into().unwrap()) as usize, f.len() - 8);
    }
}
