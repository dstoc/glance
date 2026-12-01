// Glance wallpaper: Tide
// Quiet, layered currents with gentle wave-like contours.
// Port of the interactive GLSL prototype to the proposed Glance WGSL API.
// Host supplies shade(uv, resolution, time): uv is normalized with y up,
// resolution is in physical pixels, time is in seconds, scaled by host speed.
// Return RGB in the host's chosen colour space; use an unorm target or an
// equivalent colour conversion to match the browser prototype's palette.
// Recommended config: max_fps = 20, speed = 0.14
// No uniforms or entry points are declared here; the host provides those.

const BG_SCALE: f32 = 1.35;
const BG_CONTRAST: f32 = 0.95;
const BG_DETAIL: f32 = 0.35;
const BG_VIGNETTE: f32 = 0.28;

// Colours and tuning parameters can be edited here.
const BG_DARK: vec3<f32> = vec3<f32>(8.0, 14.0, 25.0) / 255.0; // #080e19
const BG_MID: vec3<f32> = vec3<f32>(25.0, 43.0, 66.0) / 255.0; // #192b42
const BG_LIGHT: vec3<f32> = vec3<f32>(64.0, 86.0, 109.0) / 255.0; // #40566d
const BG_BRIGHTNESS: f32 = 1.0;

fn bg_hash(p: vec2<f32>) -> f32 {
    var h = fract(p.xyx * 0.1031);
    h += vec3<f32>(dot(h, h.yzx + vec3<f32>(33.33)));
    return fract((h.x + h.y) * h.z);
}

fn bg_noise(p: vec2<f32>) -> f32 {
    let i = floor(p);
    var f = fract(p);
    f = f * f * (vec2<f32>(3.0) - 2.0 * f);
    return mix(
        mix(bg_hash(i), bg_hash(i + vec2<f32>(1.0, 0.0)), f.x),
        mix(bg_hash(i + vec2<f32>(0.0, 1.0)), bg_hash(i + vec2<f32>(1.0, 1.0)), f.x),
        f.y
    );
}

fn bg_fbm(position: vec2<f32>) -> f32 {
    var p = position;
    var v = 0.0;
    var a = 0.53;
    let rot = mat2x2<f32>(vec2<f32>(1.65, 1.2), vec2<f32>(-1.2, 1.65));
    for (var j = 0; j < 4; j += 1) {
        v += a * bg_noise(p);
        p = rot * p + vec2<f32>(5.2, 1.3);
        a *= 0.47;
    }
    return v;
}

fn bg_finish(value: f32, uv: vec2<f32>, resolution: vec2<f32>) -> vec3<f32> {
    let f = clamp(0.5 + (value - 0.5) * BG_CONTRAST, 0.0, 1.0);
    let col = mix(
        mix(BG_DARK, BG_MID, smoothstep(0.0, 0.55, f)),
        BG_LIGHT,
        smoothstep(0.48, 1.0, f)
    );
    let vig = 1.0 - BG_VIGNETTE * 0.64 * smoothstep(
        0.10, 0.72, length((uv - vec2<f32>(0.5)) * vec2<f32>(1.2, 1.0))
    );
    let grain = (bg_hash(floor(uv * resolution) + vec2<f32>(0.5)) - 0.5) * 0.005 * BG_DETAIL;
    return clamp(col * vig * BG_BRIGHTNESS + vec3<f32>(grain), vec3<f32>(0.0), vec3<f32>(1.0));
}

fn shade(uv: vec2<f32>, resolution: vec2<f32>, time: f32) -> vec3<f32> {
    let aspect = resolution.x / max(resolution.y, 1.0);
    let q = (uv - vec2<f32>(0.5)) * vec2<f32>(aspect, 1.0) * BG_SCALE;
    let broad = bg_fbm(q * 0.85 + vec2<f32>(time * 0.06, -time * 0.035));
    let w = bg_fbm(q * 0.8 + vec2<f32>(-time * 0.035, time * 0.045));
    let wave = sin(q.y * 6.0 + q.x * 1.4 + w * 5.0 + time * 0.17);
    let wave2 = sin(q.y * 11.0 - q.x * 0.6 + w * 4.0 - time * 0.12);
    let f = 0.28 + broad * 0.34 + wave * 0.085 + wave2 * 0.045 * BG_DETAIL;
    return bg_finish(f, uv, resolution);
}
