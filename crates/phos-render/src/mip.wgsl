// Mipmap generation: each texel of a level is the alpha-weighted average of
// 2×2 texels of the level above (straight alpha, linear light), so fully
// transparent texels never darken the edges of a logo.

@group(0) @binding(0) var src: texture_2d<f32>;

@vertex
fn vs_main(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    // One triangle that covers the whole target.
    let uv = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    return vec4<f32>(uv * vec2<f32>(2.0, -2.0) + vec2<f32>(-1.0, 1.0), 0.0, 1.0);
}

@fragment
fn fs_main(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let size = vec2<i32>(textureDimensions(src));
    let base = vec2<i32>(pos.xy) * 2;
    var rgb = vec3<f32>(0.0);
    var alpha = 0.0;
    for (var dy = 0; dy < 2; dy++) {
        for (var dx = 0; dx < 2; dx++) {
            let at = min(base + vec2<i32>(dx, dy), size - vec2<i32>(1));
            let c = textureLoad(src, at, 0);
            rgb += c.rgb * c.a;
            alpha += c.a;
        }
    }
    if alpha <= 0.0 {
        return vec4<f32>(0.0);
    }
    return vec4<f32>(rgb / alpha, alpha / 4.0);
}
