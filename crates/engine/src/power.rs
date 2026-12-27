//! Windows saves power on programs without a window in front: it moves them to
//! the slow cores and lowers their clock, which can make an export take several
//! times as long, above all on laptops. An export says that it is wanted now, and
//! that the computer must not fall asleep over it. All of it ends with the export.
use std::process::Child;

pub struct Awake(());
impl Awake { pub fn new() -> Awake { imp::awake(true); Awake(()) } }
impl Default for Awake { fn default() -> Self { Self::new() } }
impl Drop for Awake { fn drop(&mut self) { imp::awake(false); } }
pub fn full_speed(c: &Child) { imp::full_speed(c); }

#[cfg(windows)]
mod imp {
    use windows_sys::Win32::Foundation::HANDLE;
    use windows_sys::Win32::System::{Power::*, Threading::*};
    /// `on`: never slowed down; otherwise Windows decides again.
    fn speed(h: HANDLE, on: bool) {
        let s = PROCESS_POWER_THROTTLING_STATE { Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION, ControlMask: if on { PROCESS_POWER_THROTTLING_EXECUTION_SPEED } else { 0 }, StateMask: 0 };
        // SAFETY: the state is a plain structure read during the call. Older Windows versions refuse it, which changes nothing.
        unsafe { SetProcessInformation(h, ProcessPowerThrottling, (&raw const s).cast(), std::mem::size_of_val(&s) as u32); }
    }
    pub fn awake(on: bool) {
        // SAFETY: no pointers; the request belongs to this thread and ends with it at the latest.
        unsafe { SetThreadExecutionState(if on { ES_CONTINUOUS | ES_SYSTEM_REQUIRED } else { ES_CONTINUOUS }); speed(GetCurrentProcess(), on); }
    }
    pub fn full_speed(c: &std::process::Child) { use std::os::windows::io::AsRawHandle; speed(c.as_raw_handle() as HANDLE, true); }
}
/// Linux does not slow a program down for being in the background, so only sleep is
/// held off. The desktop is asked on a thread of its own: an export does not wait for it.
#[cfg(target_os = "linux")]
mod imp {
    use std::sync::{mpsc, Mutex};
    static ON: Mutex<Option<mpsc::Sender<()>>> = Mutex::new(None);
    pub fn awake(on: bool) {
        let mut g = ON.lock().unwrap_or_else(|e| e.into_inner()); *g = None;
        if !on { return; }
        let (tx, rx) = mpsc::channel::<()>(); *g = Some(tx);
        let _ = std::thread::Builder::new().name("kf-awake".into()).spawn(move || { let why = "Exporting a video"; let _a = crate::bus::Awake::new(why); let _b = crate::bus::not_idle(why); let _ = rx.recv(); });
    }
    pub fn full_speed(_: &std::process::Child) {}
}
#[cfg(not(any(windows, target_os = "linux")))]
mod imp { pub fn awake(_: bool) {} pub fn full_speed(_: &std::process::Child) {} }
