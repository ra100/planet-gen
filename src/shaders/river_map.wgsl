// The river map of an export (rivers.rs): its six faces, one after the other,
// packed as 4x8unorm; a single word on planets without rivers.
@group(0) @binding(3) var<storage, read> river_map: array<u32>;

fn river_texel(face: u32, cell: vec2<i32>, size: i32) -> vec4<f32> {
    let at = clamp(cell, vec2<i32>(0), vec2<i32>(size - 1));
    return unpack4x8unorm(river_map[(i32(face) * size + at.y) * size + at.x]);
}

// Banks, open water, glacier ice and lakes, filtered like the preview's cube map.
fn sample_river(face: u32, uv: vec2<f32>) -> vec4<f32> {
    let size = i32(round(sqrt(f32(arrayLength(&river_map) / 6u))));
    if (size == 0) { return vec4<f32>(0.0); }
    let place = uv * f32(size) - 0.5;
    let base = vec2<i32>(floor(place));
    let f = fract(place);
    return mix(
        mix(river_texel(face, base, size), river_texel(face, base + vec2<i32>(1, 0), size), f.x),
        mix(river_texel(face, base + vec2<i32>(0, 1), size), river_texel(face, base + vec2<i32>(1, 1), size), f.x),
        f.y);
}
