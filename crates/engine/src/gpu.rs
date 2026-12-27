//! Draws a `Scene` with the graphics card (or its software stand-in), into a
//! texture for the window or into NV12 / RGBA bytes for the encoder.
use crate::ff::{Frame, Layout, Matrix, Transfer};
use crate::scene::*;
use bytemuck::{Pod, Zeroable};
use kf_core::*;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::mpsc;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable, Default)]
struct U { out: [f32; 4], rect: [f32; 4], rot: [f32; 4], uv: [f32; 4], src: [f32; 4], y0: [f32; 4], y1: [f32; 4], y2: [f32; 4], a0: [f32; 4], a1: [f32; 4], a2: [f32; 4], a3: [f32; 4], k0: [f32; 4], k1: [f32; 4], full: [f32; 4], m0: [f32; 4], m1: [f32; 4], color: [f32; 4] }
const SLOT: u64 = 512;
const FMT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

struct Planes { id: usize, views: Vec<wgpu::TextureView>, tex: Vec<wgpu::Texture>, shape: (u32, u32, Option<Layout>), kind: f32, scale: f32, used: u64 }

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Pipe { Over, Multiply, Screen, Add, Blend, Copy, Blur, Sharpen, Transition, Luma, Chroma }

pub struct Target { pub tex: wgpu::Texture, pub view: wgpu::TextureView, pub w: u32, pub h: u32 }

pub struct Compositor {
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    pipes: HashMap<Pipe, wgpu::RenderPipeline>,
    /// Versions made to measure, by what they contain.
    fitted: HashMap<(Pipe, u32), wgpu::RenderPipeline>,
    shader: wgpu::ShaderModule,
    playout: wgpu::PipelineLayout,
    bgl: wgpu::BindGroupLayout,
    smp: wgpu::Sampler,
    ubuf: wgpu::Buffer,
    uslots: u64,
    blank: wgpu::TextureView,
    planes: HashMap<String, Planes>,
    pool: Vec<(Target, bool)>,
    pool_used: u64,
    tick: u64,
    wide: bool,
    /// Sharper upscaling, for exports.
    pub fine: bool,
    /// Without a graphics card, while something moves: fewer samples per pixel.
    pub quick: bool,
    pub software: bool,
    pub name: String,
}

/// One draw into the canvas or an intermediate texture.
struct Draw { pipe: Pipe, u: U, tex: [Tex; 3], under: bool }
#[derive(Clone)]
enum Tex { None, Plane(String, usize), Pool(usize) }

fn pipeline(device: &wgpu::Device, sh: &wgpu::ShaderModule, pl: &wgpu::PipelineLayout, pipe: Pipe, fit: Option<u32>) -> wgpu::RenderPipeline {
    use wgpu::{BlendComponent as C, BlendFactor as F, BlendOperation as O};
    let alpha = C { src_factor: F::One, dst_factor: F::OneMinusSrcAlpha, operation: O::Add };
    let c = |s, d| Some(C { src_factor: s, dst_factor: d, operation: O::Add });
    let (vs, fs, fmt, color) = match pipe {
        Pipe::Over => ("vs_layer", "fs_layer", FMT, Some(alpha)),
        Pipe::Multiply => ("vs_layer", "fs_layer", FMT, c(F::Dst, F::OneMinusSrcAlpha)),
        Pipe::Screen => ("vs_layer", "fs_layer", FMT, c(F::One, F::OneMinusSrc)),
        Pipe::Add => ("vs_layer", "fs_layer", FMT, c(F::One, F::One)),
        Pipe::Blend => ("vs_layer", "fs_layer_blend", FMT, None),
        Pipe::Copy => ("vs_full", "fs_copy", FMT, Some(alpha)),
        Pipe::Blur => ("vs_full", "fs_blur", FMT, None),
        Pipe::Sharpen => ("vs_full", "fs_sharpen", FMT, None),
        Pipe::Transition => ("vs_full", "fs_transition", FMT, None),
        Pipe::Luma => ("vs_full", "fs_luma", wgpu::TextureFormat::R8Unorm, None),
        Pipe::Chroma => ("vs_full", "fs_chroma", wgpu::TextureFormat::Rg8Unorm, None),
    };
    let on = |b: u32| fit.map_or(0.0, |f| (f >> b & 1) as f64);
    let consts = [("KIND", fit.map_or(-1.0, |f| (f >> 8) as f64)), ("GRADE", on(0)), ("KEY", on(1)), ("MASK", on(2)), ("TAPS", on(3)), ("EXACT", on(4))];
    let opts = wgpu::PipelineCompilationOptions { constants: if fit.is_some() { &consts } else { &[] }, ..Default::default() };
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(fs), layout: Some(pl), vertex: wgpu::VertexState { module: sh, entry_point: Some(vs), compilation_options: Default::default(), buffers: &[] },
        primitive: wgpu::PrimitiveState { topology: if vs == "vs_layer" { wgpu::PrimitiveTopology::TriangleStrip } else { wgpu::PrimitiveTopology::TriangleList }, ..Default::default() },
        depth_stencil: None, multisample: Default::default(), multiview_mask: None, cache: None,
        fragment: Some(wgpu::FragmentState { module: sh, entry_point: Some(fs), compilation_options: opts, targets: &[Some(wgpu::ColorTargetState { format: fmt, blend: color.map(|color| wgpu::BlendState { color, alpha }), write_mask: wgpu::ColorWrites::ALL })] }),
    })
}
/// What a layer's uniforms make use of: the key of its fitted shader.
fn fit(u: &U) -> u32 {
    let kind = u.out[3] as u32;
    let grade = u.a0 != [1.0; 4] || u.a1 != [0.0; 4] || u.a2 != [1.0, 0.0, 0.0, 0.0] || u.a3[0] != 0.0 || u.a3[1] != 0.0;
    let whole = |v: f32| (v - v.round()).abs() < 1e-3;
    let shown = [u.src[0] * u.uv[2], u.src[1] * u.uv[3]];
    let (rx, ry) = (shown[0] / (u.rect[2] * 2.0), shown[1] / (u.rect[3] * 2.0));
    let straight = u.rot[1] == 0.0 && u.src[2] == 0.0;
    let one = straight && (rx - 1.0).abs() < 1e-4 && (ry - 1.0).abs() < 1e-4;
    let exact = one && u.src[3] == 0.0 && (kind == 1 || kind == 2) && whole(u.rect[0] - u.rect[2]) && whole(u.rect[1] - u.rect[3]) && whole(u.src[0] * u.uv[0]) && whole(u.src[1] * u.uv[1]);
    grade as u32 | ((u.k1[0] != 0.0) as u32) << 1 | ((u.m1[3] != 0.0) as u32) << 2 | ((kind != 4 && !one) as u32) << 3 | (exact as u32) << 4 | kind << 8
}

fn yuv_rows(f: &Frame) -> [[f32; 4]; 3] {
    let (kr, kb) = match f.matrix { Matrix::Bt601 => (0.299, 0.114), Matrix::Bt709 => (0.2126, 0.0722), Matrix::Bt2020 => (0.2627, 0.0593) };
    let kg = 1.0 - kr - kb;
    let (ys, cs, yo) = if f.full_range { (1.0, 1.0, 0.0) } else { (255.0 / 219.0, 255.0 / 224.0, 16.0 / 255.0) };
    let co = 128.0 / 255.0;
    let (rv, bu) = (2.0 * (1.0 - kr) * cs, 2.0 * (1.0 - kb) * cs);
    let (gu, gv) = (-bu * kb / kg, -rv * kr / kg);
    let row = |u: f64, v: f64| [ys as f32, u as f32, v as f32, (-ys * yo - (u + v) * co) as f32];
    [row(0.0, rv), row(gu, gv), row(bu, 0.0)]
}

/// How to reach the graphics card: 0 the best way, 1 Direct3D (on Linux: OpenGL) before Vulkan,
/// 2 without the card. Counted up when a start of the program failed.
pub static WAY: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);
fn rank(i: &wgpu::AdapterInfo, way: u8) -> i32 {
    use wgpu::{Backend::*, DeviceType::*};
    let card = match i.device_type { DiscreteGpu => 4, IntegratedGpu => 3, VirtualGpu | Other => 2, Cpu => 1 };
    let by = match (i.backend, way) { (Vulkan | Metal, 0) => 3, (Dx12, 0) => 2, (Dx12, _) => 3, (Gl, 1) if cfg!(target_os = "linux") => 3, (Vulkan | Metal, _) => 2, (Gl, _) => 1, _ => 0 };
    if way >= 2 { (card == 1) as i32 * 100 + by } else { card * 10 + by }
}

impl Compositor {
    /// A compositor of its own, for exporting and for tests.
    /// The best graphics card, for the window and for exports alike. `surface`:
    /// it must be able to show pictures there.
    pub fn choose(all: &[wgpu::Adapter], surface: Option<&wgpu::Surface<'_>>) -> Option<wgpu::Adapter> {
        let way = WAY.load(std::sync::atomic::Ordering::Relaxed);
        all.iter().filter(|a| surface.is_none_or(|s| a.is_surface_supported(s))).max_by_key(|a| rank(&a.get_info(), way)).cloned()
    }
    pub fn headless() -> Result<Compositor, String> {
        let inst = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let ad = Self::choose(&pollster::block_on(inst.enumerate_adapters(wgpu::Backends::all())), None).ok_or("No graphics driver was found that Kutforge can draw with.")?;
        let want = Self::features(&ad);
        let (device, queue) = pollster::block_on(ad.request_device(&wgpu::DeviceDescriptor { label: Some("kutforge"), required_features: want, required_limits: Self::limits(&ad), memory_hints: Self::hints(), ..Default::default() })).map_err(|e| format!("The graphics driver refused to start: {e}"))?;
        Ok(Self::new(device, queue, &ad.get_info()))
    }
    /// Graphics memory in blocks of moderate size. The library's own choice takes
    /// 128 and 64 MB at a time and never gives the last one back, so a video that
    /// was removed long ago still cost as much. Much smaller blocks would be
    /// asked for and returned with every picture.
    pub fn hints() -> wgpu::MemoryHints { wgpu::MemoryHints::Manual { suballocated_device_memory_block_size: 32 << 20..128 << 20 } }
    pub fn features(ad: &wgpu::Adapter) -> wgpu::Features { ad.features() & wgpu::Features::TEXTURE_FORMAT_16BIT_NORM }
    /// Never more than the driver has: older ones on Linux stay below the usual values in things not used here.
    pub fn limits(ad: &wgpu::Adapter) -> wgpu::Limits { let l = ad.limits(); wgpu::Limits { max_texture_dimension_2d: l.max_texture_dimension_2d.min(16384), max_buffer_size: l.max_buffer_size.min(1 << 30), ..wgpu::Limits::default() }.or_worse_values_from(&l) }

    pub fn new(device: wgpu::Device, queue: wgpu::Queue, info: &wgpu::AdapterInfo) -> Compositor {
        let sh = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("compose"), source: wgpu::ShaderSource::Wgsl(include_str!("compose.wgsl").into()) });
        let vis = wgpu::ShaderStages::VERTEX_FRAGMENT;
        let t = |b| wgpu::BindGroupLayoutEntry { binding: b, visibility: wgpu::ShaderStages::FRAGMENT, ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Float { filterable: true }, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false }, count: None };
        let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: None, entries: &[
            wgpu::BindGroupLayoutEntry { binding: 0, visibility: vis, ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: true, min_binding_size: wgpu::BufferSize::new(std::mem::size_of::<U>() as u64) }, count: None },
            wgpu::BindGroupLayoutEntry { binding: 1, visibility: vis, ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering), count: None },
            t(2), t(3), t(4), t(5),
        ] });
        let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: None, bind_group_layouts: &[Some(&bgl)], ..Default::default() });
        let pipes = [Pipe::Over, Pipe::Multiply, Pipe::Screen, Pipe::Add, Pipe::Blend, Pipe::Copy, Pipe::Blur, Pipe::Sharpen, Pipe::Transition, Pipe::Luma, Pipe::Chroma].into_iter().map(|p| (p, pipeline(&device, &sh, &pl, p, None))).collect();
        let smp = device.create_sampler(&wgpu::SamplerDescriptor { mag_filter: wgpu::FilterMode::Linear, min_filter: wgpu::FilterMode::Linear, ..Default::default() });
        let blank = device.create_texture(&wgpu::TextureDescriptor { label: None, size: wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 1 }, mip_level_count: 1, sample_count: 1, dimension: wgpu::TextureDimension::D2, format: FMT, usage: wgpu::TextureUsages::TEXTURE_BINDING, view_formats: &[] }).create_view(&Default::default());
        let uslots = 64;
        let ubuf = Self::ubuf(&device, uslots);
        let wide = device.features().contains(wgpu::Features::TEXTURE_FORMAT_16BIT_NORM);
        Compositor { device, queue, pipes, fitted: HashMap::new(), shader: sh, playout: pl, bgl, smp, ubuf, uslots, blank, planes: HashMap::new(), pool: vec![], pool_used: 0, tick: 0, wide, fine: false, quick: false, software: info.device_type == wgpu::DeviceType::Cpu, name: info.name.clone() }
    }
    fn ubuf(d: &wgpu::Device, slots: u64) -> wgpu::Buffer { d.create_buffer(&wgpu::BufferDescriptor { label: None, size: slots * SLOT, usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false }) }

    pub fn target(&self, w: u32, h: u32) -> Target { self.make(w, h, FMT) }
    fn make(&self, w: u32, h: u32, format: wgpu::TextureFormat) -> Target {
        use wgpu::TextureUsages as T;
        let tex = self.device.create_texture(&wgpu::TextureDescriptor { label: None, size: wgpu::Extent3d { width: w.max(1), height: h.max(1), depth_or_array_layers: 1 }, mip_level_count: 1, sample_count: 1, dimension: wgpu::TextureDimension::D2, format, usage: T::RENDER_ATTACHMENT | T::TEXTURE_BINDING | T::COPY_SRC | T::COPY_DST, view_formats: &[] });
        let view = tex.create_view(&Default::default());
        Target { tex, view, w: w.max(1), h: h.max(1) }
    }
    fn take(&mut self, w: u32, h: u32) -> usize {
        if let Some(i) = self.pool.iter().position(|(t, busy)| !busy && t.w == w.max(1) && t.h == h.max(1)) { self.pool[i].1 = true; return i; }
        let t = self.make(w, h, FMT);
        self.pool.push((t, true));
        self.pool.len() - 1
    }

    /// Puts a source's pixels on the card unless they are there already.
    fn upload(&mut self, key: &str, src: &Source) -> bool {
        let (id, w, h, layout, kind, scale) = match src {
            Source::Video(f) => {
                let kind = match f.layout { None => 0.0, Some(Layout::Nv12 | Layout::P010) => 2.0, _ => 1.0 };
                let scale = match f.layout { Some(Layout::I420p10) if self.wide => 65535.0 / 1023.0, Some(Layout::P010) if self.wide => 65535.0 / 65472.0, _ => 1.0 };
                (f.id(), f.w, f.h, f.layout, kind, scale)
            }
            Source::Still(s) => (s.id as usize, s.w, s.h, None, 0.0, 1.0),
            Source::Text(r) => (r.id as usize, r.w, r.h, None, 0.0, 1.0),
            Source::Shape { .. } => return true,
        };
        let max = self.device.limits().max_texture_dimension_2d;
        if w > max || h > max { return false; }
        if let Some(p) = self.planes.get_mut(key) { p.used = self.tick; if p.id == id && p.shape == (w, h, layout) { return true; } }
        use wgpu::TextureFormat as T;
        let two = |v: u32| v.div_ceil(2);
        let wide = self.wide;
        let specs: Vec<(u32, u32, T, u32)> = match layout {
            None => vec![(w, h, T::Rgba8Unorm, 4)],
            Some(Layout::I420) => vec![(w, h, T::R8Unorm, 1), (two(w), two(h), T::R8Unorm, 1), (two(w), two(h), T::R8Unorm, 1)],
            Some(Layout::I422) => vec![(w, h, T::R8Unorm, 1), (two(w), h, T::R8Unorm, 1), (two(w), h, T::R8Unorm, 1)],
            Some(Layout::I444) => vec![(w, h, T::R8Unorm, 1); 3],
            Some(Layout::Nv12) => vec![(w, h, T::R8Unorm, 1), (two(w), two(h), T::Rg8Unorm, 2)],
            Some(Layout::I420p10) if wide => vec![(w, h, T::R16Unorm, 2), (two(w), two(h), T::R16Unorm, 2), (two(w), two(h), T::R16Unorm, 2)],
            Some(Layout::P010) if wide => vec![(w, h, T::R16Unorm, 2), (two(w), two(h), T::Rg16Unorm, 4)],
            Some(Layout::I420p10) => vec![(w, h, T::R8Unorm, 1), (two(w), two(h), T::R8Unorm, 1), (two(w), two(h), T::R8Unorm, 1)],
            Some(Layout::P010) => vec![(w, h, T::R8Unorm, 1), (two(w), two(h), T::Rg8Unorm, 2)],
        };
        if self.planes.get(key).is_none_or(|p| p.shape != (w, h, layout) || p.kind != kind) {
            let tex: Vec<_> = specs.iter().map(|(w, h, f, _)| self.device.create_texture(&wgpu::TextureDescriptor { label: None, size: wgpu::Extent3d { width: *w, height: *h, depth_or_array_layers: 1 }, mip_level_count: 1, sample_count: 1, dimension: wgpu::TextureDimension::D2, format: *f, usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST, view_formats: &[] })).collect();
            let views = tex.iter().map(|t| t.create_view(&Default::default())).collect();
            self.planes.insert(key.into(), Planes { id: 0, views, tex, shape: (w, h, layout), kind, scale, used: self.tick });
        }
        let p = self.planes.get_mut(key).unwrap();
        let mut narrow = vec![];
        for (i, (pw, ph, _, bpp)) in specs.iter().enumerate() {
            let (data, stride): (&[u8], usize) = match src {
                Source::Video(f) => {
                    let (d, st) = f.plane(i);
                    if d.is_empty() { return false; }
                    if matches!(layout, Some(Layout::I420p10 | Layout::P010)) && !wide {
                        // No 16-bit textures on this card: keep the top 8 bits.
                        let n = (*pw * *bpp) as usize; let sh = if layout == Some(Layout::P010) { 8 } else { 2 };
                        narrow.clear();
                        for y in 0..*ph as usize { let r = &d[y * st..]; narrow.extend((0..n).map(|x| (u16::from_le_bytes([r[x * 2], r[x * 2 + 1]]) >> sh) as u8)); }
                        (&narrow, n)
                    } else { (d, st) }
                }
                Source::Still(s) => (&s.px, s.w as usize * 4),
                Source::Text(r) => (&r.px, r.w as usize * 4),
                Source::Shape { .. } => unreachable!(),
            };
            self.queue.write_texture(p.tex[i].as_image_copy(), data, wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(stride as u32), rows_per_image: None }, wgpu::Extent3d { width: *pw, height: *ph, depth_or_array_layers: 1 });
        }
        p.id = id; p.scale = scale; p.used = self.tick;
        true
    }

    fn uniforms(&self, l: &Layer, w: f32, h: f32, t: f64) -> U {
        let v = |p: Param| l.vals[p as usize];
        let c = l.crop.map(|x| x as f32);
        let r = &l.rect;
        let (rw, rh) = (r.w as f32, r.h as f32);
        let (vw, vh) = (rw * (1.0 - c[0] - c[2]), rh * (1.0 - c[1] - c[3]));
        let (fx, fy) = ((c[0] - c[2]) / 2.0 * rw, (c[1] - c[3]) / 2.0 * rh);
        let (cx, cy) = r.at(fx as f64, fy as f64);
        let (s, co) = r.deg.to_radians().sin_cos();
        let mut u = U { out: [w, h, ((t * 60.0).round() as i64).rem_euclid(1009) as f32, 0.0], rect: [cx as f32, cy as f32, (vw / 2.0).max(0.01), (vh / 2.0).max(0.01)], rot: [co as f32, s as f32, l.opacity as f32, v(Param::Radius) / 100.0 * vw.min(vh) / 2.0], uv: [c[0], c[1], 1.0 - c[0] - c[2], 1.0 - c[1] - c[3]], ..U::default() };
        u.full = [fx, fy, (rw / 2.0).max(0.01), (rh / 2.0).max(0.01)];
        u.k1[2] = 1.0;
        match &l.src {
            Source::Video(f) => {
                let p = &self.planes[&l.key];
                u.out[3] = p.kind; u.src = [f.w as f32, f.h as f32, f.turns as f32, 0.0];
                let y = yuv_rows(f); u.y0 = y[0]; u.y1 = y[1]; u.y2 = y[2];
                u.a3[3] = match f.transfer { Transfer::Sdr => 0.0, Transfer::Pq => 1.0, Transfer::Hlg => 2.0 };
                u.k1[2] = p.scale;
            }
            Source::Still(s) => { u.out[3] = 0.0; u.src = [s.w as f32, s.h as f32, 0.0, 0.0]; }
            Source::Text(r) => { u.out[3] = 0.0; u.src = [r.w as f32, r.h as f32, 0.0, 0.0]; }
            Source::Shape { color, ellipse } => { u.out[3] = 4.0; u.color = [color[0] as f32 / 255.0, color[1] as f32 / 255.0, color[2] as f32 / 255.0, 0.0]; u.a3[2] = *ellipse as u8 as f32; }
        }
        u.src[3] = l.flip.0 as u8 as f32 + 2.0 * l.flip.1 as u8 as f32;
        // 2^(stops), already under the 1/2.2 power the shader would have to take.
        u.a0 = [(v(Param::Exposure) / 2.2).exp2(), v(Param::Brightness) / 100.0, v(Param::Contrast) / 100.0, v(Param::Saturation) / 100.0];
        u.a1 = [v(Param::Temperature) / 100.0, v(Param::Tint) / 100.0, v(Param::Highlights) / 100.0, v(Param::Shadows) / 100.0];
        let hue = v(Param::Hue).to_radians();
        u.a2 = [if hue == 0.0 { 1.0 } else { hue.cos() }, if hue == 0.0 { 0.0 } else { hue.sin() }, v(Param::Grayscale) / 100.0, v(Param::Sepia) / 100.0];
        u.a3[0] = v(Param::Vignette) / 100.0; u.a3[1] = v(Param::Grain) / 100.0;
        if l.chroma.on && !matches!(l.src, Source::Text(_) | Source::Shape { .. }) {
            let k = l.chroma.color.map(|x| x as f32 / 255.0);
            u.k0 = [-0.1146 * k[0] - 0.3854 * k[1] + 0.5 * k[2], 0.5 * k[0] - 0.4542 * k[1] - 0.0458 * k[2], l.chroma.similarity as f32 / 100.0 * 0.45, l.chroma.softness as f32 / 100.0 * 0.35];
            u.k1[0] = 1.0; u.k1[1] = l.chroma.spill as f32 / 100.0;
        }
        u.k1[3] = if self.quick { -1.0 } else { self.fine as u8 as f32 };
        if l.mask.shape != MaskShape::None {
            let (ms, mc) = v(Param::MaskRotation).to_radians().sin_cos();
            u.m0 = [v(Param::MaskX) / 100.0 * rw, v(Param::MaskY) / 100.0 * rh, (v(Param::MaskW) / 200.0 * rw).max(0.5), (v(Param::MaskH) / 200.0 * rh).max(0.5)];
            u.m1 = [mc, ms, v(Param::MaskFeather) / 100.0 * rw.min(rh) * 0.5, if l.mask.shape == MaskShape::Rectangle { 1.0 } else { 2.0 } * if l.mask.invert { -1.0 } else { 1.0 }];
        }
        u
    }

    /// The draws for one layer. Blur and sharpen need the picture on its own first.
    fn plan(&mut self, l: &Layer, w: u32, h: u32, t: f64, pre: &mut Vec<(usize, Draw)>, into: &mut Vec<Draw>) {
        if !self.upload(&l.key, &l.src) { return; }
        let (fw, fh) = (w as f32, h as f32);
        let u = self.uniforms(l, fw, fh, t);
        let k = |i| if self.planes.get(&l.key).is_some_and(|p| i < p.views.len()) && !matches!(l.src, Source::Shape { .. }) { Tex::Plane(l.key.clone(), i) } else { Tex::None };
        let tex = [k(0), k(1), k(2)];
        let (pipe, slow) = match l.blend { Blend::Normal => (Pipe::Over, false), Blend::Multiply => (Pipe::Multiply, false), Blend::Screen => (Pipe::Screen, false), Blend::Add => (Pipe::Add, false), _ => (Pipe::Blend, true) };
        let unit = fw.min(fh) / 1080.0;
        let (sigma, sharp) = (l.vals[Param::Blur as usize] * unit, l.vals[Param::Sharpen as usize] / 100.0);
        if sigma < 0.15 && sharp <= 0.0 {
            let mut u = u; if slow { u.color[3] = l.blend as u8 as f32; }
            into.push(Draw { pipe, u, tex, under: slow });
            return;
        }
        // Alone and unturned, at its size on the frame; wide blurs at half or quarter size.
        let (vw, vh) = (u.rect[2] * 2.0, u.rect[3] * 2.0);
        let max = self.device.limits().max_texture_dimension_2d as f32;
        let mut k = if sigma > 14.0 { 0.25 } else if sigma > 6.0 { 0.5 } else { 1.0f32 };
        k = k.min(4096.0f32.min(max) / vw.max(vh)).min(1.0);
        let (tw, th) = ((vw * k).ceil().max(1.0) as u32, (vh * k).ceil().max(1.0) as u32);
        let (tfw, tfh) = (tw as f32, th as f32);
        let mut a = u;
        a.out[0] = tfw; a.out[1] = tfh;
        a.rect = [tfw / 2.0, tfh / 2.0, tfw / 2.0 + 0.5, tfh / 2.0 + 0.5];
        a.uv = [u.uv[0] - u.uv[2] * 0.5 / tfw, u.uv[1] - u.uv[3] * 0.5 / tfh, u.uv[2] * (1.0 + 1.0 / tfw), u.uv[3] * (1.0 + 1.0 / tfh)];
        a.rot = [1.0, 0.0, 1.0, 0.0]; a.m1 = [0.0; 4]; a.full = [0.0, 0.0, tfw / 2.0, tfh / 2.0];
        a.a0 = [1.0; 4]; a.a1 = [0.0; 4]; a.a2 = [1.0, 0.0, 0.0, 0.0]; a.a3 = [0.0, 0.0, u.a3[2], u.a3[3]];
        let first = self.take(tw, th);
        pre.push((first, Draw { pipe: Pipe::Over, u: a, tex, under: false }));
        let mut cur = first;
        let blur = |me: &mut Self, pre: &mut Vec<(usize, Draw)>, from: usize, s: f32| {
            let (h, v) = (me.take(tw, th), me.take(tw, th));
            pre.push((h, Draw { pipe: Pipe::Blur, u: U { a0: [1.0 / tfw, 0.0, s, 0.0], ..U::default() }, tex: [Tex::Pool(from), Tex::None, Tex::None], under: false }));
            pre.push((v, Draw { pipe: Pipe::Blur, u: U { a0: [0.0, 1.0 / tfh, s, 0.0], ..U::default() }, tex: [Tex::Pool(h), Tex::None, Tex::None], under: false }));
            v
        };
        if sigma >= 0.15 { cur = blur(self, pre, cur, (sigma * k).max(0.15)); }
        if sharp > 0.0 {
            let b = blur(self, pre, cur, (1.4 * unit * k).max(0.5));
            let o = self.take(tw, th);
            pre.push((o, Draw { pipe: Pipe::Sharpen, u: U { a0: [0.0, 0.0, 0.0, sharp * 2.5], ..U::default() }, tex: [Tex::Pool(cur), Tex::Pool(b), Tex::None], under: false }));
            cur = o;
        }
        let mut f = u;
        f.out[3] = 0.0; f.uv = [0.0, 0.0, 1.0, 1.0]; f.src = [tfw, tfh, 0.0, 0.0]; f.k1[0] = 0.0; f.k1[3] = 0.0; f.a3[3] = 0.0; f.a3[2] = 0.0;
        if slow { f.color[3] = l.blend as u8 as f32; }
        into.push(Draw { pipe, u: f, tex: [Tex::Pool(cur), Tex::None, Tex::None], under: slow });
    }

    fn view(&self, t: &Tex) -> &wgpu::TextureView { match t { Tex::None => &self.blank, Tex::Plane(k, i) => self.planes.get(k).and_then(|p| p.views.get(*i)).unwrap_or(&self.blank), Tex::Pool(i) => &self.pool[*i].0.view } }

    /// A number that is the same for two scenes that look the same.
    pub fn signature(scene: &Scene) -> u64 {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        (scene.w, scene.h, scene.bg).hash(&mut h);
        let lay = |h: &mut std::collections::hash_map::DefaultHasher, l: &Layer, moving: bool| {
            match &l.src { Source::Video(f) => f.id().hash(h), Source::Still(s) => s.id.hash(h), Source::Text(r) => r.id.hash(h), Source::Shape { color, ellipse } => (color, ellipse).hash(h) }
            for v in [l.rect.cx, l.rect.cy, l.rect.w, l.rect.h, l.rect.deg, l.opacity, l.chroma.similarity, l.chroma.softness, l.chroma.spill].into_iter().chain(l.crop) { v.to_bits().hash(h); }
            for v in l.vals { v.to_bits().hash(h); }
            (&l.key, l.flip, l.blend as u8, l.mask.shape as u8, l.mask.invert, l.chroma.on, l.chroma.color).hash(h);
            if moving || l.vals[Param::Grain as usize] > 0.0 { scene.t.to_bits().hash(h); }
        };
        for i in &scene.items { match i { Item::Layer(l) => lay(&mut h, l, false), Item::Transition { a, b, kind, p, blend } => { (*kind as u8, p.to_bits(), *blend as u8).hash(&mut h); for l in [a, b].into_iter().flatten() { lay(&mut h, l, true); } } } }
        h.finish()
    }

    /// Draws `scene` over the whole of `to`, or only the part `region` (x, y, w, h).
    pub fn draw(&mut self, scene: &Scene, to: &Target, region: Option<[u32; 4]>) {
        self.tick += 1;
        for p in &mut self.pool { p.1 = false; }
        let (w, h) = (to.w, to.h);
        let mut pre: Vec<(usize, Draw)> = vec![];
        let mut main: Vec<Draw> = vec![];
        for it in &scene.items {
            match it {
                Item::Layer(l) => self.plan(l, w, h, scene.t, &mut pre, &mut main),
                Item::Transition { a, b, kind, p, blend } => {
                    let mut side = |me: &mut Self, l: &Option<Layer>| {
                        let slot = me.take(w, h);
                        let mut d = vec![];
                        if let Some(l) = l { let l = Layer { blend: Blend::Normal, ..l.clone() }; me.plan(&l, w, h, scene.t, &mut pre, &mut d); }
                        // Nothing to draw still has to clear the texture.
                        if d.is_empty() { d.push(Draw { pipe: Pipe::Copy, u: U::default(), tex: [Tex::None, Tex::None, Tex::None], under: false }); }
                        for x in d { pre.push((slot, x)); }
                        slot
                    };
                    let (sa, sb) = (side(self, a), side(self, b));
                    let mixed = self.take(w, h);
                    let u = U { out: [w as f32, h as f32, 0.0, 0.0], a0: [*p as f32, *kind as u8 as f32, 0.0, 0.0], ..U::default() };
                    pre.push((mixed, Draw { pipe: Pipe::Transition, u, tex: [Tex::Pool(sa), Tex::Pool(sb), Tex::None], under: false }));
                    let mut u = U { out: [w as f32, h as f32, 0.0, 0.0], rect: [w as f32 / 2.0, h as f32 / 2.0, w as f32 / 2.0, h as f32 / 2.0], rot: [1.0, 0.0, 1.0, 0.0], uv: [0.0, 0.0, 1.0, 1.0], src: [w as f32, h as f32, 0.0, 0.0], a0: [1.0; 4], a2: [1.0, 0.0, 0.0, 0.0], ..U::default() };
                    u.full = [0.0, 0.0, w as f32 / 2.0, h as f32 / 2.0]; u.k1[2] = 1.0; u.color[3] = *blend as u8 as f32;
                    let (pipe, slow) = match blend { Blend::Normal => (Pipe::Over, false), Blend::Multiply => (Pipe::Multiply, false), Blend::Screen => (Pipe::Screen, false), Blend::Add => (Pipe::Add, false), _ => (Pipe::Blend, true) };
                    main.push(Draw { pipe, u, tex: [Tex::Pool(mixed), Tex::None, Tex::None], under: slow });
                }
            }
        }
        let under = main.iter().any(|d| d.under).then(|| self.take(w, h));
        let n = (pre.len() + main.len()) as u64;
        if n > self.uslots { self.uslots = n.next_power_of_two(); self.ubuf = Self::ubuf(&self.device, self.uslots); }
        let mut bytes = vec![0u8; (n * SLOT) as usize];
        for (i, d) in pre.iter().map(|x| &x.1).chain(&main).enumerate() { let o = i * SLOT as usize; bytes[o..o + std::mem::size_of::<U>()].copy_from_slice(bytemuck::bytes_of(&d.u)); }
        if n > 0 { self.queue.write_buffer(&self.ubuf, 0, &bytes); }
        if self.fine {
            for d in pre.iter().map(|x| &x.1).chain(&main) {
                if !matches!(d.pipe, Pipe::Over | Pipe::Multiply | Pipe::Screen | Pipe::Add | Pipe::Blend) { continue; }
                let k = (d.pipe, fit(&d.u));
                if !self.fitted.contains_key(&k) { let p = pipeline(&self.device, &self.shader, &self.playout, d.pipe, Some(k.1)); self.fitted.insert(k, p); }
            }
        }
        let mut enc = self.device.create_command_encoder(&Default::default());
        let clear = |c: [f64; 4]| wgpu::LoadOp::Clear(wgpu::Color { r: c[0], g: c[1], b: c[2], a: c[3] });
        // Draws into the same side texture follow each other: one pass each.
        let mut i = 0;
        while i < pre.len() {
            let slot = pre[i].0;
            let j = i + pre[i..].iter().take_while(|d| d.0 == slot).count();
            let binds: Vec<_> = pre[i..j].iter().map(|d| self.bind(&d.1, None)).collect();
            let mut rp = enc.begin_render_pass(&wgpu::RenderPassDescriptor { color_attachments: &[Some(wgpu::RenderPassColorAttachment { view: &self.pool[slot].0.view, resolve_target: None, depth_slice: None, ops: wgpu::Operations { load: clear([0.0; 4]), store: wgpu::StoreOp::Store } })], ..Default::default() });
            for (k, b) in binds.iter().enumerate() { self.put(&mut rp, &pre[i + k].1, b, (i + k) as u64); }
            i = j;
        }
        let bg = scene.bg.map(|c| c as f64 / 255.0);
        let mut load = clear([bg[0], bg[1], bg[2], 1.0]);
        let mut i = 0;
        loop {
            let j = i + main[i..].iter().enumerate().take_while(|(k, d)| !d.under || *k == 0).count();
            if main.get(i).is_some_and(|d| d.under) {
                if i == 0 { enc.begin_render_pass(&wgpu::RenderPassDescriptor { color_attachments: &[Some(wgpu::RenderPassColorAttachment { view: &to.view, resolve_target: None, depth_slice: None, ops: wgpu::Operations { load, store: wgpu::StoreOp::Store } })], ..Default::default() }); }
                enc.copy_texture_to_texture(to.tex.as_image_copy(), self.pool[under.unwrap()].0.tex.as_image_copy(), wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 });
                load = wgpu::LoadOp::Load;
            }
            let binds: Vec<_> = main[i..j].iter().map(|d| self.bind(d, under)).collect();
            let mut rp = enc.begin_render_pass(&wgpu::RenderPassDescriptor { color_attachments: &[Some(wgpu::RenderPassColorAttachment { view: &to.view, resolve_target: None, depth_slice: None, ops: wgpu::Operations { load, store: wgpu::StoreOp::Store } })], ..Default::default() });
            if let Some([x, y, pw, ph]) = region { let (x0, y0) = (x.saturating_sub(2), y.saturating_sub(2)); rp.set_scissor_rect(x0, y0, (x + pw + 2).min(w) - x0, (y + ph + 2).min(h) - y0); } // its colour is averaged across the edge
            for (k, b) in binds.iter().enumerate() { self.put(&mut rp, &main[i + k], b, (pre.len() + i + k) as u64); }
            drop(rp);
            load = wgpu::LoadOp::Load;
            i = j;
            if i >= main.len() { break; }
        }
        self.queue.submit([enc.finish()]);
        // Textures of clips long gone are let go.
        let now = self.tick;
        self.planes.retain(|_, p| now - p.used < 120);
        if self.pool.iter().any(|p| p.1) { self.pool_used = now; }
        // Side pictures of a transition that is over.
        if now - self.pool_used > 120 { self.pool.clear(); }
        if self.pool.len() > 24 { let keep: Vec<_> = self.pool.drain(..).filter(|p| p.1).collect(); self.pool = keep; }
    }
    fn bind(&self, d: &Draw, under: Option<usize>) -> wgpu::BindGroup {
        let e = |b, v| wgpu::BindGroupEntry { binding: b, resource: wgpu::BindingResource::TextureView(v) };
        self.device.create_bind_group(&wgpu::BindGroupDescriptor { label: None, layout: &self.bgl, entries: &[
            wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding { buffer: &self.ubuf, offset: 0, size: wgpu::BufferSize::new(std::mem::size_of::<U>() as u64) }) },
            wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&self.smp) },
            e(2, self.view(&d.tex[0])), e(3, self.view(&d.tex[1])), e(4, self.view(&d.tex[2])),
            e(5, under.filter(|_| d.under).map(|i| &self.pool[i].0.view).unwrap_or(&self.blank)),
        ] })
    }
    fn put(&self, rp: &mut wgpu::RenderPass, d: &Draw, b: &wgpu::BindGroup, slot: u64) {
        let own = if self.fine { self.fitted.get(&(d.pipe, fit(&d.u))) } else { None };
        rp.set_pipeline(own.unwrap_or_else(|| &self.pipes[&d.pipe]));
        rp.set_bind_group(0, b, &[(slot * SLOT) as u32]);
        if matches!(d.pipe, Pipe::Over | Pipe::Multiply | Pipe::Screen | Pipe::Add | Pipe::Blend) { rp.draw(0..4, 0..1); } else { rp.draw(0..3, 0..1); }
    }
    /// Lets go of all textures; the driver gets them back at once, not with the next picture.
    pub fn forget(&mut self) { self.planes.clear(); self.pool.clear(); let _ = self.device.poll(wgpu::PollType::Poll); }
}

/// Reads finished frames back. Several are under way at once, so the card is
/// already drawing the next one while the last travels to memory.
pub struct Readback { w: u32, h: u32, nv12: bool, slots: Vec<Slot>, next: usize, queue: std::collections::VecDeque<usize>, ubuf: wgpu::Buffer }
struct Slot { target: Target, y: Option<(Target, Target)>, buf: wgpu::Buffer, rx: Option<mpsc::Receiver<bool>>, sent: Option<wgpu::SubmissionIndex>, part: [u32; 4] }
const ALIGN: u32 = 256;
impl Readback {
    pub fn new(c: &Compositor, w: u32, h: u32, nv12: bool, depth: usize) -> Readback {
        let row = |n: u32| n.div_ceil(ALIGN) * ALIGN;
        let size = if nv12 { row(w) as u64 * h as u64 + row(w.div_ceil(2) * 2) as u64 * h.div_ceil(2) as u64 } else { row(w * 4) as u64 * h as u64 };
        let slots = (0..depth.max(1)).map(|_| Slot {
            target: c.target(w, h),
            y: nv12.then(|| (c.make(w, h, wgpu::TextureFormat::R8Unorm), c.make(w.div_ceil(2), h.div_ceil(2), wgpu::TextureFormat::Rg8Unorm))),
            buf: c.device.create_buffer(&wgpu::BufferDescriptor { label: None, size, usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ, mapped_at_creation: false }), rx: None, sent: None, part: [0, 0, w, h],
        }).collect();
        let ubuf = Compositor::ubuf(&c.device, 1);
        c.queue.write_buffer(&ubuf, 0, bytemuck::bytes_of(&U { out: [w as f32, h as f32, 0.0, 0.0], ..U::default() }));
        Readback { w, h, nv12, slots, next: 0, queue: Default::default(), ubuf }
    }
    pub fn pending(&self) -> usize { self.queue.len() }
    pub fn full(&self) -> bool { self.queue.len() >= self.slots.len() }
    /// Draws a scene and starts its journey back. `region` (even x, y, w, h):
    /// only that part is drawn and returned.
    pub fn send(&mut self, c: &mut Compositor, scene: &Scene, region: Option<[u32; 4]>) {
        debug_assert!(!self.full());
        let i = self.next; self.next = (i + 1) % self.slots.len();
        c.draw(scene, &self.slots[i].target, region);
        let s = &mut self.slots[i];
        let part = region.unwrap_or([0, 0, self.w, self.h]);
        s.part = part;
        let [px, py, pw, ph] = part;
        let mut enc = c.device.create_command_encoder(&Default::default());
        let row = |n: u32| n.div_ceil(ALIGN) * ALIGN;
        let copy = |enc: &mut wgpu::CommandEncoder, t: &Target, off: u64, bpp: u32, [x, y, w, h]: [u32; 4]| enc.copy_texture_to_buffer(wgpu::TexelCopyTextureInfo { origin: wgpu::Origin3d { x, y, z: 0 }, ..t.tex.as_image_copy() }, wgpu::TexelCopyBufferInfo { buffer: &s.buf, layout: wgpu::TexelCopyBufferLayout { offset: off, bytes_per_row: Some(row(w * bpp)), rows_per_image: None } }, wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 });
        let half = [px / 2, py / 2, pw.div_ceil(2), ph.div_ceil(2)];
        if let Some((y, uv)) = &s.y {
            for (t, p, a) in [(y, Pipe::Luma, part), (uv, Pipe::Chroma, half)] {
                let e = |b, v| wgpu::BindGroupEntry { binding: b, resource: wgpu::BindingResource::TextureView(v) };
                let bg = c.device.create_bind_group(&wgpu::BindGroupDescriptor { label: None, layout: &c.bgl, entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding { buffer: &self.ubuf, offset: 0, size: wgpu::BufferSize::new(std::mem::size_of::<U>() as u64) }) },
                    wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&c.smp) }, e(2, &s.target.view), e(3, &c.blank), e(4, &c.blank), e(5, &c.blank),
                ] });
                let mut rp = enc.begin_render_pass(&wgpu::RenderPassDescriptor { color_attachments: &[Some(wgpu::RenderPassColorAttachment { view: &t.view, resolve_target: None, depth_slice: None, ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store } })], ..Default::default() });
                rp.set_pipeline(&c.pipes[&p]); rp.set_bind_group(0, &bg, &[0]); rp.set_scissor_rect(a[0], a[1], a[2], a[3]); rp.draw(0..3, 0..1);
            }
            copy(&mut enc, y, 0, 1, part); copy(&mut enc, uv, row(pw) as u64 * ph as u64, 2, half);
        } else { copy(&mut enc, &s.target, 0, 4, part); }
        s.sent = Some(c.queue.submit([enc.finish()]));
        let (tx, rx) = mpsc::channel();
        s.buf.slice(..).map_async(wgpu::MapMode::Read, move |r| { let _ = tx.send(r.is_ok()); });
        s.rx = Some(rx);
        self.queue.push_back(i);
    }
    /// The oldest frame (or part of one) under way, tightly packed.
    pub fn receive(&mut self, c: &Compositor, out: &mut Vec<u8>) -> Result<[u32; 4], String> {
        let i = self.queue.pop_front().ok_or("nothing under way")?;
        let s = &mut self.slots[i];
        // This frame only: waiting for the ones behind it too would leave the card idle.
        c.device.poll(wgpu::PollType::Wait { submission_index: s.sent.take(), timeout: None }).map_err(|e| format!("The graphics card stopped responding ({e})."))?;
        if !s.rx.take().and_then(|r| r.recv().ok()).unwrap_or(false) { return Err("The graphics card stopped responding.".into()); }
        let m = s.buf.slice(..).get_mapped_range().map_err(|e| format!("The picture could not be read back ({e})."))?;
        out.clear();
        let row = |n: usize| n.div_ceil(ALIGN as usize) * ALIGN as usize;
        let (w, h) = (s.part[2] as usize, s.part[3] as usize);
        if self.nv12 {
            for y in 0..h { out.extend_from_slice(&m[y * row(w)..][..w]); }
            let (o, cw) = (row(w) * h, w.div_ceil(2) * 2);
            for y in 0..h.div_ceil(2) { out.extend_from_slice(&m[o + y * row(cw)..][..cw]); }
        } else { for y in 0..h { out.extend_from_slice(&m[y * row(w * 4)..][..w * 4]); } }
        drop(m);
        s.buf.unmap();
        Ok(s.part)
    }
}
