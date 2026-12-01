// Resolution in physical pixels and animation time in seconds.
@group(0) @binding(0) var<uniform> glance_background: vec4<f32>;

@fragment
fn fs_main(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
    let resolution = glance_background.xy;
    let pixel = position.xy / resolution;
    let uv = vec2(pixel.x, 1.0 - pixel.y);
    return vec4(shade(uv, resolution, glance_background.z), 1.0);
}
