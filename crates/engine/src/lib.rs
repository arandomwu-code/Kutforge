//! Kutforge's engine: decoding, drawing, sound and export.
#[cfg(target_os = "linux")]
pub mod bus;
#[cfg(target_os = "linux")]
pub mod cards;
pub mod dsp;
pub mod export;
pub mod ff;
pub mod gpu;
pub mod jobs;
pub mod lanes;
pub mod mix;
pub mod player;
pub mod power;
pub mod preview;
pub mod scene;
pub mod stills;
pub mod sync;
pub mod text;

/// Hands memory that is free, but still set aside for this program, back to the
/// system. Worth it only after letting go of a lot: a video that was removed, a
/// reader that went to rest.
pub fn give_back() {
    // SAFETY: only asks the system's own heaps to tidy up; nothing in use moves.
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::System::{Memory::{HeapOptimizeResources, HeapSetInformation}, SystemServices::HEAP_OPTIMIZE_RESOURCES_INFORMATION};
        let i = HEAP_OPTIMIZE_RESOURCES_INFORMATION { Version: 1, Flags: 0 };
        HeapSetInformation(std::ptr::null_mut(), HeapOptimizeResources, (&raw const i).cast(), std::mem::size_of_val(&i));
    }
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    unsafe { libc::malloc_trim(0); }
}
/// Linux: every thread gets a heap of its own, up to eight for each processor core, and each of
/// them keeps up to 64 MB of pictures that are long gone. Four are enough, and they keep little.
/// Called before there are other threads.
pub fn small_heaps() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    // SAFETY: only sets three numbers of the system's own memory manager.
    unsafe { libc::mallopt(libc::M_ARENA_MAX, 4); libc::mallopt(libc::M_MMAP_THRESHOLD, 32 << 20); libc::mallopt(libc::M_TRIM_THRESHOLD, 16 << 20); }
}
/// The same in a moment, once the readers that were told to stop have done so.
pub fn give_back_soon() { let _ = std::thread::Builder::new().name("kf-tidy".into()).spawn(|| { std::thread::sleep(std::time::Duration::from_millis(1500)); give_back(); }); }
