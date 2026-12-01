@vertex
fn vs_main(@builtin(vertex_index) index: u32) -> @builtin(position) vec4<f32> {
    let triangle = array(vec2(-1., -1.), vec2(3., -1.), vec2(-1., 3.));
    return vec4(triangle[index], 0., 1.);
}
