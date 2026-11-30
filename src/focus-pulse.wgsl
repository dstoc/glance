// Logical output pixels. The first wave is the interrupted tail; the second is active.
struct Wave {
    rect: vec4<f32>,
    motion: vec4<f32>, // age over 300ms, tail gain
}
struct Frame {
    viewport: vec4<f32>, // logical width and height, buffer scale, straight-alpha flag
    waves: array<Wave, 2>,
}
@group(0) @binding(0) var<uniform> frame: Frame;

@vertex
fn vs_main(@builtin(vertex_index) index: u32) -> @builtin(position) vec4<f32> {
    let triangle = array(vec2(-1., -1.), vec2(3., -1.), vec2(-1., 3.));
    return vec4(triangle[index], 0., 1.);
}

fn border_distance(p: vec2<f32>, rect: vec4<f32>) -> f32 {
    let half = rect.zw * 0.5;
    let r = min(5., min(half.x, half.y));
    let q = abs(p - (rect.xy + half)) - half + vec2(r);
    return length(max(q, vec2(0.))) + min(max(q.x, q.y), 0.) - r;
}

fn pulse(d: f32, wave: Wave) -> vec4<f32> {
    if d <= 0. || wave.motion.y <= 0. { return vec4(0.); }
    let t = wave.motion.x;
    let rise = smoothstep(0., 0.1333, t);
    let core = exp2(-d*d / 2.);
    let halo_width = 12.;
    let halo = exp2(-d*d / (63. * halo_width * halo_width));
    let anchor = exp2(-d*d / 12.) * (1. - smoothstep(0.14, 0.65, t));
    let exterior = smoothstep(0., 1. / frame.viewport.z, d);
    let alpha = clamp((core*0.88 + halo*0.49 + anchor*0.32) * exterior, 0., 1.)
              * rise * (1. - smoothstep(0.35, 1., t)) * wave.motion.y;
    let blue = mix(vec3(0.08, 0.34, 1.), vec3(0.49, 0.82, 1.), core);
    return vec4(blue * alpha, alpha);
}

@fragment
fn fs_main(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
    let p = position.xy / frame.viewport.z;
    let focus = frame.waves[1];
    let d = border_distance(p, focus.rect);
    // An interrupted halo can overlap the newly focused window.
    if focus.motion.y > 0. && d <= 0. { return vec4(0.); }
    let old = frame.waves[0];
    let tail = pulse(border_distance(p, old.rect), old);
    let current = pulse(d, focus);
    let color = current + tail * (1. - current.a);
    if frame.viewport.w > 0. && color.a > 0. { return vec4(color.rgb / color.a, color.a); }
    return color;
}
