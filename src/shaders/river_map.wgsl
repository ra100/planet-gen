// The river map of an export (rivers.rs): its six faces, one after the other,
// packed as 4x8unorm; a single word on planets without rivers.
@group(0) @binding(3) var<storage, read> river_map: array<u32>;

// A texel of the map; past the edge of a face, the one on the next face.
fn river_texel(face: u32, cell: vec2<i32>, size: i32) -> vec4<f32> {
    var at = cell;
    var on = face;
    if (any(cell < vec2<i32>(0)) || any(cell >= vec2<i32>(size))) {
        let p = cube_to_sphere(face, (vec2<f32>(cell) + 0.5) / f32(size));
        let a = abs(p);
        var st: vec2<f32>;
        if (a.x >= a.y && a.x >= a.z) {
            on = select(1u, 0u, p.x > 0.0);
            st = vec2<f32>(-p.z * sign(p.x), -p.y) / a.x;
        } else if (a.y >= a.z) {
            on = select(3u, 2u, p.y > 0.0);
            st = vec2<f32>(p.x, p.z * sign(p.y)) / a.y;
        } else {
            on = select(5u, 4u, p.z > 0.0);
            st = vec2<f32>(p.x * sign(p.z), -p.y) / a.z;
        }
        at = clamp(vec2<i32>((st * 0.5 + 0.5) * f32(size)), vec2<i32>(0), vec2<i32>(size - 1));
    }
    return unpack4x8unorm(river_map[(i32(on) * size + at.y) * size + at.x]);
}

// The river map at a place, filtered like the preview's cube map.
fn sample_river(face: u32, uv: vec2<f32>) -> vec4<f32> {
    let size = i32(round(sqrt(f32(arrayLength(&river_map) / 6u))));
    if (size == 0) { return vec4<f32>(0.0); }
    let place = uv * f32(size) - 0.5;
    let base = vec2<i32>(floor(place));
    let weights = water_weights(fract(place));
    var sum = vec4<f32>(0.0);
    for (var j = 0; j < 4; j++) {
        for (var i = 0; i < 4; i++) {
            sum += weights[i].x * weights[j].y
                * river_texel(face, base + vec2<i32>(i, j) - 1, size);
        }
    }
    return clamp(sum, vec4<f32>(0.0), vec4<f32>(1.0));
}

// Angle that a pixel of an export spans.
fn map_pixel(face_resolution: u32) -> f32 {
    return 1.5707963 / f32(face_resolution);
}
