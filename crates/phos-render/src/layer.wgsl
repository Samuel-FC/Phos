// One layer: a textured, rotated quad on a canvas.
//
// Textures hold sRGB colour with straight (not premultiplied) alpha, so
// sampling returns linear colour; the output is premultiplied for blending.
// A canvas the compositor drew (a designed slide) is premultiplied already:
// `flags.x` is 1 for those.

struct Layer {
    // x, y, width, height in canvas pixels (top-left origin).
    rect: vec4<f32>,
    // u0, v0, u1, v1: the part of the texture shown (crop).
    uv: vec4<f32>,
    // Linear colour multiplier, straight alpha.
    tint: vec4<f32>,
    // canvas width, canvas height, rotation (radians, clockwise), opacity.
    canvas_rotation_opacity: vec4<f32>,
    // x: 1 when the texture is premultiplied; y, z, w unused.
    flags: vec4<f32>,
};

@group(0) @binding(0) var<uniform> layer: Layer;
@group(1) @binding(0) var tex: texture_2d<f32>;
@group(1) @binding(1) var samp: sampler;

struct VertexOut {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) index: u32) -> VertexOut {
    var corners = array<vec2<f32>, 6>(
        vec2<f32>(0.0, 0.0), vec2<f32>(1.0, 0.0), vec2<f32>(0.0, 1.0),
        vec2<f32>(0.0, 1.0), vec2<f32>(1.0, 0.0), vec2<f32>(1.0, 1.0),
    );
    let corner = corners[index];
    let size = layer.rect.zw;
    let center = layer.rect.xy + size * 0.5;
    let local = (corner - vec2<f32>(0.5, 0.5)) * size;
    let angle = layer.canvas_rotation_opacity.z;
    let c = cos(angle);
    let s = sin(angle);
    // Clockwise on screen, because y points down.
    let rotated = vec2<f32>(local.x * c - local.y * s, local.x * s + local.y * c);
    let pos = center + rotated;
    let canvas = layer.canvas_rotation_opacity.xy;
    var out: VertexOut;
    out.position = vec4<f32>(pos.x / canvas.x * 2.0 - 1.0, 1.0 - pos.y / canvas.y * 2.0, 0.0, 1.0);
    out.uv = mix(layer.uv.xy, layer.uv.zw, corner);
    return out;
}

@fragment
fn fs_main(in: VertexOut) -> @location(0) vec4<f32> {
    let sampled = textureSample(tex, samp, in.uv);
    let opacity = layer.canvas_rotation_opacity.w;
    if (layer.flags.x > 0.5) {
        let a = layer.tint.a * opacity;
        return vec4<f32>(sampled.rgb * layer.tint.rgb * a, sampled.a * a);
    }
    let colour = sampled * layer.tint;
    let alpha = colour.a * opacity;
    return vec4<f32>(colour.rgb * alpha, alpha);
}
