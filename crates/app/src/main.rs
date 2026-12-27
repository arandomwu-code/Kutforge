#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
//! Kutforge: the window. What a project is lives in kf-core, how it looks and
//! sounds in kf-engine; here is only what a person sees and clicks.
mod app;
mod backup;
mod dialogs;
mod discord;
#[cfg(target_os = "linux")]
mod drops;
mod files;
mod icon;
mod inspector;
mod left;
mod shortcut;
mod stage;
mod theme;
mod timeline;
mod top;
mod widgets;

use eframe::egui;
use std::sync::Arc;

/// The same as `eframe::run_native`, but with the connection to the desktop already
/// there: `drops` has to be the first to use it.
#[cfg(target_os = "linux")]
fn linux_window(opts: eframe::NativeOptions, dirs: files::Dirs, args: Vec<std::path::PathBuf>) -> Result<(), String> {
    use winit::platform::run_on_demand::EventLoopExtRunOnDemand;
    // Started this way, eframe tells why there is no window only to the log.
    struct Why(std::sync::Mutex<Option<String>>);
    impl log::Log for Why {
        fn enabled(&self, m: &log::Metadata) -> bool { m.level() == log::Level::Error && m.target().starts_with("eframe") }
        fn log(&self, r: &log::Record) { if self.enabled(r.metadata()) { *self.0.lock().unwrap_or_else(|e| e.into_inner()) = Some(r.args().to_string()); } }
        fn flush(&self) {}
    }
    static WHY: Why = Why(std::sync::Mutex::new(None));
    if log::set_logger(&WHY).is_ok() { log::set_max_level(log::LevelFilter::Error); }
    let mut ev = winit::event_loop::EventLoop::<eframe::UserEvent>::with_user_event().build().map_err(|e| e.to_string())?;
    let drops = drops::Drops::new(&ev);
    let open = Arc::new(std::sync::atomic::AtomicBool::new(false)); let o = open.clone();
    let mut a = eframe::create_native(kf_core::APP, opts, Box::new(move |cc| { let a = app::App::new(cc, dirs, args, drops)?; o.store(true, std::sync::atomic::Ordering::Relaxed); Ok(Box::new(a)) }), &ev);
    let r = ev.run_app_on_demand(&mut a);
    // Before the connection it uses.
    drop(a); r.map_err(|e| e.to_string())?;
    if open.load(std::sync::atomic::Ordering::Relaxed) { return Ok(()); }
    let why = WHY.0.lock().unwrap_or_else(|e| e.into_inner()).take(); Err(why.unwrap_or_default().trim_start_matches("Exiting because of error: ").to_owned())
}

fn main() {
    kf_engine::small_heaps();
    // Files dropped on the icon or passed by "Open with".
    let args: Vec<std::path::PathBuf> = std::env::args_os().skip(1).map(std::path::PathBuf::from).filter(|p| p.is_file()).filter_map(|p| std::path::absolute(p).ok()).collect();
    files::leave_strange_folder();
    let dirs = files::Dirs::new();
    files::log_crashes(&dirs);
    let _lock = match files::single_instance(&dirs) { Ok(l) => l, Err(()) => { files::alert("Kutforge is already open."); return; } };
    #[cfg(target_os = "linux")] files::leave_dead_wayland();
    // Beside the graphics driver's start, which takes longest.
    std::thread::spawn(|| { kf_engine::text::installed(); kf_engine::export::sweep(); });
    let mut wgpu = egui_wgpu::WgpuSetupCreateNew::without_display_handle();
    // A driver can take the whole program down while it starts. Then the next
    // start tries another way to reach the graphics card, by itself.
    kf_engine::gpu::WAY.store(dirs.graphics_way(), std::sync::atomic::Ordering::Relaxed);
    wgpu.native_adapter_selector = Some(Arc::new(|all, surface| kf_engine::gpu::Compositor::choose(all, surface).ok_or_else(|| "No graphics driver was found that Kutforge can draw with.".to_owned())));
    wgpu.device_descriptor = Arc::new(|a| eframe::wgpu::DeviceDescriptor { label: Some("kutforge"), required_features: kf_engine::gpu::Compositor::features(a), required_limits: kf_engine::gpu::Compositor::limits(a), memory_hints: kf_engine::gpu::Compositor::hints(), ..Default::default() });
    let opts = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_title(kf_core::APP).with_decorations(false).with_maximized(true).with_app_id("com.kutforge.editor").with_inner_size([1400.0, 880.0]).with_min_inner_size([960.0, 600.0]).with_icon(icon::window(&files::settings(&dirs).app_icon_tint)).with_drag_and_drop(true),
        renderer: eframe::Renderer::Wgpu,
        wgpu_options: egui_wgpu::WgpuConfiguration { wgpu_setup: egui_wgpu::WgpuSetup::CreateNew(wgpu), ..Default::default() },
        centered: true,
        ..Default::default()
    };
    #[cfg(not(target_os = "linux"))]
    let r = eframe::run_native(kf_core::APP, opts, Box::new(move |cc| Ok(Box::new(app::App::new(cc, dirs, args)?)))).map_err(|e| e.to_string());
    #[cfg(target_os = "linux")]
    let r = linux_window(opts, dirs, args);
    if let Err(e) = r { files::alert(&format!("Kutforge could not open its window.\n\n{e}\n\nUpdating the graphics driver usually fixes this.")); }
}
