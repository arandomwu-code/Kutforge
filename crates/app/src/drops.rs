//! Files dragged onto the window from a file manager, on Wayland. The window
//! library knows them only from X11 and Windows, so they are asked for here: over
//! the window's own connection, but with a queue and a thread of their own.
use eframe::egui::{self, pos2, Pos2};
use std::collections::HashMap;
use std::io::Read;
use std::os::{fd::{AsFd, AsRawFd, OwnedFd}, unix::ffi::OsStringExt};
use std::path::{Path, PathBuf};
use std::sync::{atomic::{AtomicBool, Ordering}, Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use wayland_client::{backend::{Backend, ObjectId}, event_created_child, protocol::{wl_data_device::{self, WlDataDevice}, wl_data_device_manager::{DndAction, WlDataDeviceManager}, wl_data_offer::{self, WlDataOffer}, wl_registry::{self, WlRegistry}, wl_seat::WlSeat}, Connection, Dispatch, EventQueue, Proxy, QueueHandle};

const LIST: &str = "text/uri-list";
const MOST: usize = 500;

/// What the window has to know, in its own measure (before egui's zoom).
#[derive(Default)]
struct News { over: Option<(f64, f64)>, left: bool, here: Option<((f64, f64), Vec<PathBuf>)> }
type Later = Arc<OnceLock<egui::Context>>;
pub struct Drops { ctx: Later, news: Arc<Mutex<News>>, stop: Arc<AtomicBool>, thread: Option<std::thread::JoinHandle<()>> }
impl Drops {
    /// None: not on Wayland. Has to come before the window and its clipboard, which asks
    /// about dragged things too and does nothing with them: KDE tells only the first one
    /// of a program that asked. GNOME tells only the last one, so there is a second, later.
    pub fn new(of: &impl raw_window_handle::HasDisplayHandle) -> Option<Drops> {
        use raw_window_handle::RawDisplayHandle;
        let RawDisplayHandle::Wayland(d) = of.display_handle().ok()?.as_raw() else { return None };
        // SAFETY: the display belongs to the window library and lives until after `stop`, which waits for the thread.
        let con = Connection::from_backend(unsafe { Backend::from_foreign_display(d.display.as_ptr().cast()) });
        let (news, stop, ctx): (Arc<Mutex<News>>, Arc<AtomicBool>, Later) = Default::default();
        let (n, s, c) = (news.clone(), stop.clone(), ctx.clone());
        let mut q: EventQueue<Desk> = con.new_event_queue(); let h = q.handle(); con.display().get_registry(&h, ());
        // Asked for right here, not a moment later beside the window: see above.
        let mut d = Desk { news: n, ctx: c, con: con.clone(), manager: None, seats: vec![], kinds: HashMap::new(), now: vec![], stop: s.clone(), reading: vec![] };
        q.roundtrip(&mut d).ok()?; q.flush().ok()?;
        let thread = std::thread::Builder::new().name("kf-drops".into()).spawn(move || { let _ = listen(q, d, &s); }).ok()?;
        Some(Drops { ctx, news, stop, thread: Some(thread) })
    }
    /// Whom to wake when there is something to tell.
    pub fn wake(&self, c: &egui::Context) { let _ = self.ctx.set(c.clone()); }
    /// Must come before the window goes.
    pub fn stop(&mut self) { self.stop.store(true, Ordering::Relaxed); if let Some(t) = self.thread.take() { let _ = t.join(); } }
    /// Tells egui what it would have heard from the window library elsewhere.
    pub fn feed(&self, zoom: f32, i: &mut egui::RawInput) {
        let mut n = self.news.lock().unwrap_or_else(|e| e.into_inner());
        let at = |(x, y): (f64, f64)| -> Pos2 { pos2(x as f32 / zoom, y as f32 / zoom) };
        if let Some(p) = n.over { i.hovered_files = vec![egui::HoveredFile::default()]; i.events.push(egui::Event::PointerMoved(at(p))); }
        else if std::mem::take(&mut n.left) { i.hovered_files.clear(); i.events.push(egui::Event::PointerGone); }
        if let Some((p, files)) = n.here.take() { i.hovered_files.clear(); i.events.push(egui::Event::PointerMoved(at(p))); i.dropped_files.extend(files.into_iter().map(|f| Arc::new(File(f)) as Arc<_>)); }
    }
}
impl Drop for Drops { fn drop(&mut self) { self.stop(); } }
#[derive(Debug)] struct File(PathBuf);
impl egui::DroppedFile for File { fn path(&self) -> &Path { &self.0 } fn bytes(&self) -> Result<Vec<u8>, String> { std::fs::read(&self.0).map_err(|e| e.to_string()) } }

struct Desk { news: Arc<Mutex<News>>, ctx: Later, con: Connection, manager: Option<WlDataDeviceManager>, seats: Vec<(u32, WlSeat, Vec<WlDataDevice>, Instant)>, /** the kinds each offer comes in */ kinds: HashMap<ObjectId, bool>, /** what is over the window now, once for each time that was asked */ now: Vec<WlDataOffer>, stop: Arc<AtomicBool>, reading: Vec<std::thread::JoinHandle<()>> }
fn listen(mut q: EventQueue<Desk>, mut d: Desk, stop: &AtomicBool) -> Result<(), Box<dyn std::error::Error>> {
    while !stop.load(Ordering::Relaxed) {
        q.dispatch_pending(&mut d)?; d.attach(&q.handle()); q.flush()?;
        // The window reads from the same connection; this makes sure that nobody takes the other's messages.
        let Some(g) = q.prepare_read() else { continue };
        let mut p = libc::pollfd { fd: g.connection_fd().as_raw_fd(), events: libc::POLLIN, revents: 0 };
        // SAFETY: one valid entry, for the time of the call.
        if unsafe { libc::poll(&mut p, 1, 150) } > 0 { g.read()?; }
    }
    // They use the connection too, and it is gone soon.
    for t in d.reading.drain(..) { let _ = t.join(); }
    for o in d.now.drain(..) { o.destroy(); }
    for (_, _, x, _) in d.seats { for x in x { if x.version() >= 2 { x.release(); } } }
    let _ = q.flush(); Ok(())
}
impl Desk {
    fn attach(&mut self, h: &QueueHandle<Desk>) { if let Some(m) = &self.manager { for s in &mut self.seats { 
            // (The clipboard asks from a thread of its own, at some moment after the window is there.)
            if self.ctx.get().is_none() { s.3 = Instant::now(); }
            while s.2.len() < if s.3.elapsed() > Duration::from_millis(1500) { 2 } else { 1 } { s.2.push(m.get_data_device(&s.1, h, ())); }
        } }
    }
    fn tell(&self, f: impl FnOnce(&mut News)) { f(&mut self.news.lock().unwrap_or_else(|e| e.into_inner())); if let Some(c) = self.ctx.get() { c.request_repaint(); } }
    fn forget(&mut self, o: &WlDataOffer) { self.kinds.remove(&o.id()); o.destroy(); }
}
impl Dispatch<WlRegistry, ()> for Desk {
    fn event(d: &mut Self, r: &WlRegistry, e: wl_registry::Event, _: &(), _: &Connection, h: &QueueHandle<Self>) {
        match e {
            wl_registry::Event::Global { name, interface, version } if interface == "wl_seat" => { d.seats.push((name, r.bind(name, version.min(2), h, ()), vec![], Instant::now())); d.attach(h); }
            wl_registry::Event::Global { name, interface, version } if interface == "wl_data_device_manager" => { d.manager = Some(r.bind(name, version.min(3), h, ())); d.attach(h); }
            wl_registry::Event::GlobalRemove { name } => d.seats.retain(|s| s.0 != name),
            _ => {}
        }
    }
}
impl Dispatch<WlDataDevice, ()> for Desk {
    event_created_child!(Desk, WlDataDevice, [wl_data_device::EVT_DATA_OFFER_OPCODE => (WlDataOffer, ())]);
    fn event(d: &mut Self, _: &WlDataDevice, e: wl_data_device::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        use wl_data_device::Event as E;
        match e {
            E::DataOffer { id } => { d.kinds.insert(id.id(), false); }
            E::Enter { serial, x, y, id: Some(o), .. } => {
                if !d.kinds.get(&o.id()).copied().unwrap_or(false) { o.accept(serial, None); d.forget(&o); return; }
                o.accept(serial, Some(LIST.into())); if o.version() >= 3 { o.set_actions(DndAction::Copy, DndAction::Copy); }
                // Neither goes before the end: sway would take that for a no to both.
                d.now.push(o); d.tell(|n| n.over = Some((x, y)));
            }
            E::Motion { x, y, .. } if !d.now.is_empty() => d.tell(|n| n.over = Some((x, y))),
            E::Leave => { let v = std::mem::take(&mut d.now); if !v.is_empty() { for o in v { d.forget(&o); } d.tell(|n| { n.over = None; n.left = true; }); } }
            E::Drop => {
                // Said twice as well; the last one counts everywhere.
                let mut spare = std::mem::take(&mut d.now); let Some(o) = spare.pop() else { return }; d.kinds.remove(&o.id()); for x in &spare { d.kinds.remove(&x.id()); }
                let mut at = None; d.tell(|n| { at = n.over.take(); n.left = true; });
                let Ok((r, w)) = std::io::pipe() else { o.destroy(); for x in spare { x.destroy(); } return };
                o.receive(LIST.into(), w.as_fd()); let _ = d.con.flush(); drop(w);
                // Not here: the other program can take its time, or never answer.
                let (con, news, ctx, stop) = (d.con.clone(), d.news.clone(), d.ctx.clone(), d.stop.clone());
                d.reading.retain(|t| !t.is_finished());
                let t = std::thread::Builder::new().name("kf-dropped".into()).spawn(move || {
                    let files = read(r.into(), &stop).map(|b| files(&b)).unwrap_or_default();
                    if o.version() >= 3 && !files.is_empty() { o.finish(); } o.destroy(); for x in spare { x.destroy(); } let _ = con.flush();
                    if let (Some(at), false) = (at, files.is_empty()) { news.lock().unwrap_or_else(|e| e.into_inner()).here = Some((at, files)); }
                    if let Some(c) = ctx.get() { c.request_repaint(); }
                });
                d.reading.extend(t.ok());
            }
            // The clipboard is somebody else's business.
            E::Selection { id: Some(o) } => d.forget(&o),
            _ => {}
        }
    }
}
impl Dispatch<WlDataOffer, ()> for Desk { fn event(d: &mut Self, o: &WlDataOffer, e: wl_data_offer::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) { if let wl_data_offer::Event::Offer { mime_type } = e { if mime_type == LIST { if let Some(k) = d.kinds.get_mut(&o.id()) { *k = true; } } } } }
wayland_client::delegate_noop!(Desk: ignore WlSeat);
wayland_client::delegate_noop!(Desk: ignore WlDataDeviceManager);

/// At most a megabyte in at most five seconds.
fn read(fd: OwnedFd, stop: &AtomicBool) -> Option<Vec<u8>> {
    let end = Instant::now() + Duration::from_secs(5); let mut f = std::fs::File::from(fd); let (mut v, mut b) = (vec![], [0u8; 4096]);
    loop {
        if stop.load(Ordering::Relaxed) || Instant::now() >= end { return None; }
        let mut p = libc::pollfd { fd: f.as_raw_fd(), events: libc::POLLIN, revents: 0 };
        // SAFETY: one valid entry, for the time of the call.
        match unsafe { libc::poll(&mut p, 1, 150) } { 0 => continue, n if n < 0 => return None, _ => {} }
        let n = f.read(&mut b).ok()?; if n == 0 { return Some(v); }
        v.extend(&b[..n]); if v.len() > 1 << 20 { return None; }
    }
}
/// The files on this computer in a list of addresses.
fn files(list: &[u8]) -> Vec<PathBuf> {
    list.split(|b| *b == b'\n').filter_map(|l| {
        let l = l.strip_suffix(b"\r").unwrap_or(l).strip_prefix(b"file://")?; let l = l.strip_prefix(b"localhost").unwrap_or(l);
        if l.first() != Some(&b'/') { return None; }
        let hex = |b: u8| (b as char).to_digit(16).map(|d| d as u8); let (mut v, mut i) = (Vec::with_capacity(l.len()), 0);
        while i < l.len() { if l[i] == b'%' { v.push(hex(*l.get(i + 1)?)? << 4 | hex(*l.get(i + 2)?)?); i += 3; } else { v.push(l[i]); i += 1; } }
        (!v.contains(&0)).then(|| PathBuf::from(std::ffi::OsString::from_vec(v)))
    }).take(MOST).collect()
}
#[cfg(test)]
#[test]
fn lists_of_files() {
    let f = |s: &str| files(s.as_bytes()).into_iter().map(|p| p.to_string_lossy().into_owned()).collect::<Vec<_>>();
    assert_eq!(f("# no\r\nfile:///a%20b/%C3%A9.mp4\r\nfile://localhost/c.mp4\nhttp://x/y.mp4\r\nfile://server/share.mp4\r\nfile:///d%00.mp4\r\nfile:///e%zz\r\nfile:///f%4\r\n\r\n"), ["/a b/é.mp4", "/c.mp4"]);
    assert_eq!(f(&"file:///a\n".repeat(9000)).len(), MOST);
    let (r, w) = std::io::pipe().unwrap(); let t = Instant::now(); assert!(read(r.into(), &AtomicBool::new(false)).is_none()); assert!(t.elapsed() < Duration::from_secs(6)); drop(w);
}
