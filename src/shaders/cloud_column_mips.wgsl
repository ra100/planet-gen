// Halves a level of the cloud columns' textures (preview_cubemap.wgsl), so
// that long steps toward the sun can read columns as wide as themselves.

@group(0) @binding(0) var depth_tex: texture_2d<f32>;
@group(0) @binding(1) var heights_tex: texture_2d<f32>;
@group(0) @binding(2) var linear_sampler: sampler;

struct VertexOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
}

@vertex
fn vs_main(@builtin(vertex_index) index: u32) -> VertexOutput {
    let corner = vec2<f32>(f32((index << 1u) & 2u), f32(index & 2u));
    return VertexOutput(vec4<f32>(corner * vec2<f32>(2.0, -2.0) + vec2<f32>(-1.0, 1.0), 0.0, 1.0), corner);
}

struct Columns {
    @location(0) depth: vec4<f32>,
    @location(1) heights: vec4<f32>,
}

@fragment
fn fs_main(in: VertexOutput) -> Columns {
    return Columns(
        textureSampleLevel(depth_tex, linear_sampler, in.uv, 0.0),
        textureSampleLevel(heights_tex, linear_sampler, in.uv, 0.0),
    );
}
