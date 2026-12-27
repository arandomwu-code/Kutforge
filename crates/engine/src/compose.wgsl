// Kutforge's compositor. Everything on screen and in an export goes through here.
struct U {
    out: vec4f,    // target w, h, seed, source kind
    rect: vec4f,   // centre x, y, half w, half h (pixels) of the visible part
    rot: vec4f,    // cos, sin, opacity, corner radius
    uv: vec4f,     // visible part of the source: x, y, w, h (0..1)
    src: vec4f,    // source w, h, quarter turns, flip bits
    y0: vec4f, y1: vec4f, y2: vec4f, // YUV -> RGB rows, offset in w
    a0: vec4f,     // exposure gain^(1/2.2), brightness, contrast, saturation
    a1: vec4f,     // temperature, tint, highlights, shadows
    a2: vec4f,     // cos hue, sin hue, black & white, sepia
    a3: vec4f,     // vignette, grain, sharpen, transfer (0 SDR, 1 PQ, 2 HLG)
    k0: vec4f,     // key cb, cr, similarity, softness
    k1: vec4f,     // key on, spill, sample scale (16 bit), quality (1 high, 0 normal, -1 quick)
    full: vec4f,   // offset of the visible part from the whole picture's centre, whole half size
    m0: vec4f,     // mask centre x, y, half w, half h
    m1: vec4f,     // mask cos, sin, feather, shape (1 box, 2 ellipse; negative = inverted)
    color: vec4f,  // colour of a shape; blend mode in w for the slow blends
};
// The exporter compiles a version of the shader for exactly what a layer uses;
// the preview keeps the general one, so switching an effect on never stutters.
override KIND: i32 = -1;
override GRADE: bool = true;
override KEY: bool = true;
override MASK: bool = true;
override TAPS: bool = true;    // averages or sharpens while scaling
override EXACT: bool = false;  // one source pixel per frame pixel
@group(0) @binding(0) var<uniform> u: U;
@group(0) @binding(1) var smp: sampler;
@group(0) @binding(2) var t0: texture_2d<f32>;
@group(0) @binding(3) var t1: texture_2d<f32>;
@group(0) @binding(4) var t2: texture_2d<f32>;
@group(0) @binding(5) var under: texture_2d<f32>;

struct V { @builtin(position) pos: vec4f, @location(0) p: vec2f };

// The layer's rectangle, one pixel larger so its edge can be smooth.
@vertex fn vs_layer(@builtin(vertex_index) i: u32) -> V {
    let c = vec2f(f32(i & 1u) * 2.0 - 1.0, f32(i >> 1u) * 2.0 - 1.0);
    let l = c * (u.rect.zw + 1.0);
    let q = u.rect.xy + vec2f(l.x * u.rot.x - l.y * u.rot.y, l.x * u.rot.y + l.y * u.rot.x);
    return V(vec4f(q.x / u.out.x * 2.0 - 1.0, 1.0 - q.y / u.out.y * 2.0, 0.0, 1.0), l);
}
@vertex fn vs_full(@builtin(vertex_index) i: u32) -> V {
    let c = vec2f(f32((i << 1u) & 2u), f32(i & 2u));
    return V(vec4f(c.x * 2.0 - 1.0, 1.0 - c.y * 2.0, 0.0, 1.0), c);
}

fn pq(x: vec3f) -> vec3f { let p = pow(max(x, vec3f(0.0)), vec3f(0.0126833)); return pow(max(p - 0.8359375, vec3f(0.0)) / (18.8515625 - 18.6875 * p), vec3f(6.2773946)) * 10000.0; }
fn hlg(x: vec3f) -> vec3f { let l = select((exp((x - 0.55991073) / 0.17883277) + 0.28466892) / 12.0, x * x / 3.0, x <= vec3f(0.5)); let y = dot(l, vec3f(0.2627, 0.678, 0.0593)); return l * pow(max(y, 1e-6), 0.2) * 1000.0; }
fn to_sdr(c: vec3f, kind: f32) -> vec3f {
    var l = select(hlg(c), pq(c), kind < 1.5) / 203.0;
    l = max(vec3f(dot(l, vec3f(1.6605, -0.5876, -0.0728)), dot(l, vec3f(-0.1246, 1.1329, -0.0083)), dot(l, vec3f(-0.0182, -0.1006, 1.1187))), vec3f(0.0));
    // Leaves normal brightness alone and rolls the highlights off.
    let m = max(l.r, max(l.g, l.b));
    let knee = 0.75;
    let t = select(m, knee + (1.0 - knee) * (1.0 - exp(-(m - knee) / (1.0 - knee))), m > knee);
    return pow(clamp(l * (t / max(m, 1e-6)), vec3f(0.0), vec3f(1.0)), vec3f(1.0 / 2.2));
}

// Straight (not premultiplied) colour of the source at `p` (0..1 of the picture as shown).
fn raw(p: vec2f) -> vec4f {
    var q = p;
    if (u.src.w == 1.0 || u.src.w == 3.0) { q.x = 1.0 - q.x; }
    if (u.src.w >= 2.0) { q.y = 1.0 - q.y; }
    if (u.src.z == 1.0) { q = vec2f(q.y, 1.0 - q.x); } else if (u.src.z == 2.0) { q = 1.0 - q; } else if (u.src.z == 3.0) { q = vec2f(1.0 - q.y, q.x); }
    let kind = select(u.out.w, f32(KIND), KIND >= 0);
    if (kind == 0.0) { let c = textureSampleLevel(t0, smp, q, 0.0); return vec4f(c.rgb / max(c.a, 1e-4), c.a); }
    var y: f32;
    if (EXACT) { y = textureLoad(t0, vec2i(q * u.src.xy), 0).r; } else { y = textureSampleLevel(t0, smp, q, 0.0).r; }
    // Chroma sits on the left luma column, half a pixel left of the middle.
    let sub = f32(textureDimensions(t1).x) < u.src.x;
    let qc = vec2f(q.x + select(0.0, 0.5 / u.src.x, sub), q.y);
    var c: vec2f;
    if (kind == 2.0) { c = textureSampleLevel(t1, smp, qc, 0.0).rg; } else { c = vec2f(textureSampleLevel(t1, smp, qc, 0.0).r, textureSampleLevel(t2, smp, qc, 0.0).r); }
    let v = vec4f(vec3f(y, c) * u.k1.z, 1.0);
    var rgb = clamp(vec3f(dot(v, u.y0), dot(v, u.y1), dot(v, u.y2)), vec3f(0.0), vec3f(1.0));
    if (u.a3.w > 0.0) { rgb = to_sdr(rgb, u.a3.w); }
    return vec4f(rgb, 1.0);
}
fn premul(c: vec4f) -> vec4f { return vec4f(c.rgb * c.a, c.a); }

fn key(c: vec4f) -> vec4f {
    if (!KEY || u.k1.x == 0.0) { return c; }
    let cb = dot(c.rgb, vec3f(-0.1146, -0.3854, 0.5)); let cr = dot(c.rgb, vec3f(0.5, -0.4542, -0.0458));
    let d = distance(vec2f(cb, cr), u.k0.xy);
    let a = smoothstep(u.k0.z, u.k0.z + max(u.k0.w, 0.004), d);
    // Spill: the key colour's own direction is taken out of what is left.
    let dir = normalize(u.k0.xy + 1e-5);
    let s = max(dot(vec2f(cb, cr), dir), 0.0) * u.k1.y * (1.0 - smoothstep(u.k0.z * 1.5, u.k0.z * 3.0 + 0.1, d));
    let nb = vec2f(cb, cr) - dir * s;
    let y = dot(c.rgb, vec3f(0.2126, 0.7152, 0.0722));
    let rgb = select(c.rgb, clamp(vec3f(y + 1.5748 * nb.y, y - 0.1873 * nb.x - 0.4681 * nb.y, y + 1.8556 * nb.x), vec3f(0.0), vec3f(1.0)), s > 0.0);
    return vec4f(rgb, c.a * a);
}

// Averages over the area one output pixel covers, or sharpens the upscale.
fn fetch(p: vec2f) -> vec4f {
    if (!TAPS) { return key(raw(p)); }
    let shown = select(u.src.xy, u.src.yx, u.src.z == 1.0 || u.src.z == 3.0);
    let step = u.uv.zw / (u.rect.zw * 2.0);
    let ratio = step * shown;
    if (max(ratio.x, ratio.y) > 1.05) {
        let n = clamp(ceil(ratio * 0.5 - 0.02), vec2f(1.0), vec2f(select(4.0, 1.0, u.k1.w < 0.0)));
        if (n.x * n.y > 1.0) {
            var s = vec4f(0.0);
            for (var j = 0.0; j < n.y; j += 1.0) { for (var i = 0.0; i < n.x; i += 1.0) { s += premul(key(raw(p + ((vec2f(i, j) + 0.5) / n - 0.5) * step))); } }
            s /= n.x * n.y;
            return vec4f(s.rgb / max(s.a, 1e-4), s.a);
        }
    } else if (u.k1.w > 0.0 && max(ratio.x, ratio.y) < 0.95) {
        // Catmull-Rom in five samples.
        let x = p * shown; let c = floor(x - 0.5) + 0.5; let f = x - c;
        let w0 = f * (-0.5 + f * (1.0 - 0.5 * f)); let w1 = 1.0 + f * f * (-2.5 + 1.5 * f); let w2 = f * (0.5 + f * (2.0 - 1.5 * f)); let w3 = f * f * (-0.5 + 0.5 * f);
        let w12 = w1 + w2; let a = (c - 1.0) / shown; let b = (c + w2 / w12) / shown; let d = (c + 2.0) / shown;
        var s = premul(key(raw(vec2f(b.x, a.y)))) * (w12.x * w0.y) + premul(key(raw(vec2f(a.x, b.y)))) * (w0.x * w12.y) + premul(key(raw(b))) * (w12.x * w12.y) + premul(key(raw(vec2f(d.x, b.y)))) * (w3.x * w12.y) + premul(key(raw(vec2f(b.x, d.y)))) * (w12.x * w3.y);
        s /= w12.x * w0.y + w0.x * w12.y + w12.x * w12.y + w3.x * w12.y + w12.x * w3.y;
        s = clamp(s, vec4f(0.0), vec4f(1.0));
        return vec4f(s.rgb / max(s.a, 1e-4), s.a);
    }
    return key(raw(p));
}
fn hash(p: vec2f) -> f32 { var q = fract(vec3f(p.xyx) * 0.1031); q += dot(q, q.yzx + 33.33); return fract((q.x + q.y) * q.z); }
fn luma(c: vec3f) -> f32 { return dot(c, vec3f(0.2126, 0.7152, 0.0722)); }

fn grade(c0: vec3f, px: vec2f, w: vec2f) -> vec3f {
    var c = c0;
    // (c^2.2 * gain)^(1/2.2): the gain comes in with the power already taken.
    if (u.a0.x != 1.0) { c = max(c, vec3f(0.0)) * u.a0.x; }
    if (u.a1.x != 0.0 || u.a1.y != 0.0) { c *= vec3f(1.0 + u.a1.x * 0.25 + u.a1.y * 0.08, 1.0 - u.a1.y * 0.16, 1.0 - u.a1.x * 0.25 + u.a1.y * 0.08); }
    c = clamp(c * u.a0.y, vec3f(0.0), vec3f(1.0));
    c = clamp((c - 0.5) * u.a0.z + 0.5, vec3f(0.0), vec3f(1.0));
    if (u.a1.z != 0.0 || u.a1.w != 0.0) {
        let l = luma(c);
        c += u.a1.z * 0.35 * smoothstep(0.35, 1.0, l) * select(c, 1.0 - c, u.a1.z > 0.0) + u.a1.w * 0.35 * (1.0 - smoothstep(0.0, 0.6, l)) * select(c, 1.0 - c, u.a1.w > 0.0);
    }
    if (u.a2.y != 0.0 || u.a2.x != 1.0) {
        let k = vec3f(0.57735); c = c * u.a2.x + cross(k, c) * u.a2.y + k * dot(k, c) * (1.0 - u.a2.x);
    }
    if (u.a0.w != 1.0) { c = mix(vec3f(luma(c)), c, u.a0.w); }
    c = clamp(c, vec3f(0.0), vec3f(1.0));
    if (u.a2.z > 0.0) { c = mix(c, vec3f(luma(c)), u.a2.z); }
    if (u.a2.w > 0.0) { c = mix(c, min(vec3f(dot(c, vec3f(0.393, 0.769, 0.189)), dot(c, vec3f(0.349, 0.686, 0.168)), dot(c, vec3f(0.272, 0.534, 0.131))), vec3f(1.0)), u.a2.w); }
    if (u.a3.x > 0.0) { let r = max(w.x, w.y) * 1.44; c *= 1.0 - smoothstep(r * 0.25, r, length(px)) * u.a3.x * 0.85; }
    if (u.a3.y > 0.0) { c += (hash(floor(px * 1080.0 / min(u.out.x, u.out.y)) + u.out.z) - 0.5) * u.a3.y * 0.3; }
    return clamp(c, vec3f(0.0), vec3f(1.0));
}
fn box_sdf(p: vec2f, h: vec2f, r: f32) -> f32 { let q = abs(p) - h + r; return length(max(q, vec2f(0.0))) + min(max(q.x, q.y), 0.0) - r; }
fn ell_sdf(p: vec2f, h: vec2f) -> f32 { let k = length(p / h); let g = length(p / (h * h)); return select(k * (k - 1.0) / max(g, 1e-6), -min(h.x, h.y), g < 1e-6); }
fn mask(p: vec2f) -> f32 {
    if (!MASK || u.m1.w == 0.0) { return 1.0; }
    let q0 = p - u.m0.xy; let q = vec2f(q0.x * u.m1.x + q0.y * u.m1.y, -q0.x * u.m1.y + q0.y * u.m1.x);
    let d = select(ell_sdf(q, u.m0.zw), box_sdf(q, u.m0.zw, 0.0), abs(u.m1.w) < 1.5);
    let a = 1.0 - smoothstep(-u.m1.z - 0.5, u.m1.z + 0.5, d);
    return select(a, 1.0 - a, u.m1.w < 0.0);
}
fn layer(l: vec2f) -> vec4f {
    var c: vec4f;
    var edge = clamp(0.5 - box_sdf(l, u.rect.zw, u.rot.w), 0.0, 1.0);
    if (select(u.out.w, f32(KIND), KIND >= 0) == 4.0) { c = vec4f(u.color.rgb, 1.0); if (u.a3.z > 0.5) { edge = clamp(0.5 - ell_sdf(l, u.rect.zw), 0.0, 1.0); } }
    else {
        let q = clamp(l / (u.rect.zw * 2.0) + 0.5, vec2f(0.0), vec2f(1.0));
        c = fetch(u.uv.xy + q * u.uv.zw);
    }
    let a = c.a * edge * mask(l + u.full.xy) * u.rot.z;
    if (!GRADE) { return vec4f(c.rgb * a, a); }
    return vec4f(grade(c.rgb, l + u.full.xy, u.full.zw), 1.0) * a;
}
@fragment fn fs_layer(v: V) -> @location(0) vec4f { return layer(v.p); }

fn soft(b: vec3f, s: vec3f) -> vec3f { let d = select(sqrt(b), ((16.0 * b - 12.0) * b + 4.0) * b, b <= vec3f(0.25)); return select(b + (2.0 * s - 1.0) * (d - b), b - (1.0 - 2.0 * s) * b * (1.0 - b), s <= vec3f(0.5)); }
fn hard(b: vec3f, s: vec3f) -> vec3f { return select(1.0 - 2.0 * (1.0 - b) * (1.0 - s), 2.0 * b * s, s <= vec3f(0.5)); }
// Blend modes that need to know what is underneath.
fn mixmode(s: vec4f, at: vec2f) -> vec4f {
    let b = textureLoad(under, vec2i(at), 0);
    if (s.a <= 0.0) { return b; }
    let c = s.rgb / s.a; var r: vec3f;
    switch (i32(u.color.w)) { case 3: { r = hard(c, b.rgb); } case 5: { r = min(b.rgb, c); } case 6: { r = max(b.rgb, c); } case 7: { r = soft(b.rgb, c); } case 8: { r = hard(b.rgb, c); } default: { r = abs(b.rgb - c); } }
    return vec4f(mix(b.rgb, r, s.a), 1.0);
}
@fragment fn fs_layer_blend(v: V) -> @location(0) vec4f { return mixmode(layer(v.p), v.pos.xy); }

// A finished texture (t0, premultiplied) put on the frame.
@fragment fn fs_copy(v: V) -> @location(0) vec4f { return textureSampleLevel(t0, smp, v.p, 0.0); }

// One direction of a Gaussian blur; a0.xy = direction in uv, a0.z = sigma in pixels.
@fragment fn fs_blur(v: V) -> @location(0) vec4f {
    let s = u.a0.z; let n = i32(ceil(s * 3.0));
    var c = textureSampleLevel(t0, smp, v.p, 0.0); var w = 1.0;
    for (var i = 1; i <= n; i += 2) {
        let a = f32(i); let b = a + 1.0; let wa = exp(-a * a / (2.0 * s * s)); let wb = exp(-b * b / (2.0 * s * s)); let ww = wa + wb;
        let o = u.a0.xy * (a + wb / ww);
        c += (textureSampleLevel(t0, smp, v.p + o, 0.0) + textureSampleLevel(t0, smp, v.p - o, 0.0)) * ww; w += 2.0 * ww;
    }
    return c / w;
}
// t0 sharpened against its blurred copy t1; a0.w = strength.
@fragment fn fs_sharpen(v: V) -> @location(0) vec4f {
    let c = textureSampleLevel(t0, smp, v.p, 0.0); let b = textureSampleLevel(t1, smp, v.p, 0.0);
    return vec4f(clamp(c.rgb + (c.rgb - b.rgb) * u.a0.w, vec3f(0.0), vec3f(c.a)), c.a);
}

// ---------- transitions: t0 = old picture, t1 = new, a0.x = progress, a0.y = kind ----------
fn inside(p: vec2f) -> f32 { return select(0.0, 1.0, all(p >= vec2f(0.0)) && all(p <= vec2f(1.0))); }
fn A(p: vec2f) -> vec4f { return textureSampleLevel(t0, smp, p, 0.0) * inside(p); }
fn B(p: vec2f) -> vec4f { return textureSampleLevel(t1, smp, p, 0.0) * inside(p); }
fn Am(p: vec2f) -> vec4f { return textureSampleLevel(t0, smp, 1.0 - abs(1.0 - (p - 2.0 * floor(p * 0.5))), 0.0); }
fn Bm(p: vec2f) -> vec4f { return textureSampleLevel(t1, smp, 1.0 - abs(1.0 - (p - 2.0 * floor(p * 0.5))), 0.0); }
// The new picture's whole frame, empty parts included, covers the old one.
fn cover(p: vec2f, q: vec2f) -> vec4f { return mix(A(p), B(q), inside(q)); }
fn wipe(p: vec2f, d: f32, soft_px: f32) -> vec4f { return mix(A(p), B(p), clamp(d / soft_px + 0.5, 0.0, 1.0)); }
@fragment fn fs_transition(v: V) -> @location(0) vec4f {
    let p = v.p; let t = u.a0.x; let e = t * t * (3.0 - 2.0 * t); let asp = u.out.x / u.out.y;
    let px = 1.0 / u.out.xy; let c = p - 0.5; let r = length(vec2f(c.x * asp, c.y)); let rmax = length(vec2f(asp, 1.0)) * 0.5;
    switch (i32(u.a0.y)) {
        case 1, 2: { let col = vec4f(vec3f(select(0.0, 1.0, u.a0.y == 2.0)), 1.0); return select(mix(col, B(p), t * 2.0 - 1.0), mix(A(p), col, t * 2.0), t < 0.5); }
        case 3: { return wipe(p, p.x - (1.0 - t), px.x); }           // wipe left: new picture enters from the right
        case 4: { return wipe(p, t - p.x, px.x); }
        case 5: { return wipe(p, p.y - (1.0 - t), px.y); }
        case 6: { return wipe(p, t - p.y, px.y); }
        case 7: { return cover(p, p - vec2f(1.0 - e, 0.0)); }   // slide left
        case 8: { return cover(p, p + vec2f(1.0 - e, 0.0)); }
        case 9: { return A(p + vec2f(e, 0.0)) + B(p - vec2f(1.0 - e, 0.0)); }
        case 10: { return A(p - vec2f(e, 0.0)) + B(p + vec2f(1.0 - e, 0.0)); }
        case 11: { return A(p + vec2f(0.0, e)) + B(p - vec2f(0.0, 1.0 - e)); }
        case 12: { return A(p - vec2f(0.0, e)) + B(p + vec2f(0.0, 1.0 - e)); }
        case 13: { return wipe(p, t * rmax - r, px.y); }
        case 14: { return wipe(p, r - (1.0 - t) * rmax, px.y); }
        case 15: { let a = fract(atan2(c.x * asp, -c.y) / 6.2831853 + 1.0); return wipe(p, t * 1.004 - 0.002 - a, px.y / max(r, 0.02) * 0.16); }
        case 16: { let d = abs(c.x * asp) + abs(c.y); return wipe(p, t * (asp + 1.0) * 0.5 - d, px.y); }
        case 17: { let k = fract(p.x * 8.0); return wipe(p, t - k, px.x * 8.0); }
        case 18: { let za = 1.0 + e * 2.0; return mix(A(c / za + 0.5), B(c / (0.35 + 0.65 * e) + 0.5), smoothstep(0.3, 0.7, t)); }
        case 19: {
            var s = vec4f(0.0); let k = sin(t * 3.14159265) * 0.35; let j = hash(v.pos.xy) / 16.0;
            for (var i = 0; i < 16; i++) { let z = 1.0 - k * (f32(i) / 16.0 + j); let q = c * z + 0.5; s += mix(Am(q), Bm(q), smoothstep(0.35, 0.65, t)); }
            return s / 16.0;
        }
        case 20: {
            let first = t < 0.5; let k = select((1.0 - t) * 2.0, t * 2.0, first); let ang = k * k * select(-1.6, 1.6, first); let z = 1.0 + k * k * 0.6;
            let q0 = vec2f(c.x * asp, c.y) / z; let q = vec2f(q0.x * cos(ang) + q0.y * sin(ang), -q0.x * sin(ang) + q0.y * cos(ang)); let q1 = vec2f(q.x / asp, q.y) + 0.5;
            return select(Bm(q1), Am(q1), first);
        }
        case 21: {
            var s = vec4f(0.0); let sp = sin(t * 3.14159265) * 0.18; let j = hash(v.pos.xy) / 16.0; let m = e * 3.0;
            for (var i = 0; i < 16; i++) { let q = vec2f(p.x + m + (f32(i) / 16.0 + j - 0.5) * sp, p.y); s += mix(Am(q), Bm(q - vec2f(3.0, 0.0)), smoothstep(0.45, 0.55, t)); }
            return s / 16.0;
        }
        case 22: {
            var s = vec4f(0.0); var w = 0.0; let k = sin(t * 3.14159265) * 0.045;
            for (var i = 0; i < 24; i++) { let a = f32(i) * 2.399963 + hash(v.pos.xy) * 6.28; let q = p + vec2f(cos(a) / asp, sin(a)) * sqrt((f32(i) + 0.5) / 24.0) * k; s += mix(Am(q), Bm(q), smoothstep(0.3, 0.7, t)); w += 1.0; }
            return s / w;
        }
        case 23: { let n = hash(floor(p * u.out.xy * 540.0 / u.out.y)); return select(A(p), B(p), n < t); }
        case 24: { let n = mix(1.0, 48.0, 1.0 - abs(t * 2.0 - 1.0)); let g = n * px * u.out.y / 540.0; let q = select((floor(p / g) + 0.5) * g, p, n < 1.5); return mix(Am(q), Bm(q), smoothstep(0.4, 0.6, t)); }
        case 25: {
            let k = sin(t * 3.14159265); let row = floor(p.y * 24.0); let step_t = floor(t * 14.0); let h = hash(vec2f(row, step_t));
            let o = (h - 0.5) * 0.16 * k * step(0.45, hash(vec2f(row, step_t + 7.0))); let s = 0.012 * k; let q = p + vec2f(o, 0.0);
            let use_b = step(hash(vec2f(step_t, row * 0.5)), t * 1.2 - 0.1);
            let r1 = mix(Am(q + vec2f(s, 0.0)), Bm(q + vec2f(s, 0.0)), use_b); let g1 = mix(Am(q), Bm(q), use_b); let b1 = mix(Am(q - vec2f(s, 0.0)), Bm(q - vec2f(s, 0.0)), use_b);
            return vec4f(r1.r, g1.g, b1.b, g1.a);
        }
        default: { return mix(A(p), B(p), t); }
    }
}

// ---------- BT.709 limited range for the encoder ----------
fn rgb_at(p: vec2f) -> vec3f { return textureSampleLevel(t0, smp, p, 0.0).rgb; }
@fragment fn fs_luma(v: V) -> @location(0) vec4f { let c = textureLoad(t0, vec2i(v.pos.xy), 0).rgb; return vec4f((16.0 + 219.0 * luma(c)) / 255.0, 0.0, 0.0, 1.0); }
@fragment fn fs_chroma(v: V) -> @location(0) vec4f {
    // Two rows, and 1-2-1 across around the left column of each pair.
    let x = floor(v.pos.x) * 2.0; let y = floor(v.pos.y) * 2.0 + 1.0;
    let c = rgb_at(vec2f(x + 0.0, y) / u.out.xy) * 0.5 + rgb_at(vec2f(x + 1.0, y) / u.out.xy) * 0.5;
    let l = luma(c);
    return vec4f((128.0 + 224.0 * (c.b - l) / 1.8556) / 255.0, (128.0 + 224.0 * (c.r - l) / 1.5748) / 255.0, 0.0, 1.0);
}
